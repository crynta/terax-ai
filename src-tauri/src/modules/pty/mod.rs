pub(crate) mod agent_detect;
mod da_filter;
mod foreground;
mod gate;
mod hub;
mod native;
mod native_input;
#[cfg(feature = "native-vt")]
pub(crate) use native::stop_clipboard_writes;
mod output;
mod presentation;
mod protocol;
mod queue;
mod session;
pub(crate) mod shell_init;
mod terminal_colors;
#[cfg(unix)]
mod unix_reader;
mod wake;
mod wire;

use std::collections::HashMap;
use std::sync::atomic::{AtomicU32, Ordering};
use std::sync::{Arc, Mutex, OnceLock, RwLock};
use std::thread;

use portable_pty::PtySize;
use tauri::Manager;

use crate::modules::control::ControlState;
use crate::modules::workspace::{WorkspaceEnv, WorkspaceRegistry, user_spawn_cwd_or_home};
use hub::{Command, Hub};
pub use presentation::PresentationClass;
pub use protocol::stream_protocol;
use session::Session;
use terminal_colors::TerminalColors;

/// Largest `pty_set_presentation` batch accepted; a window never has more
/// terminals than this, so anything larger is a malformed request.
const MAX_PRESENTATION_BATCH: usize = 4096;

/// A live terminal resolved from a frontend pane id.
#[derive(Clone)]
pub struct PaneTarget {
    pub pty_id: u32,
    pub owner: Arc<str>,
    pub link: Arc<agent_detect::AgentLink>,
}

pub struct PtyState {
    sessions: RwLock<HashMap<u32, Arc<Session>>>,
    pending_opens: Mutex<HashMap<u32, PendingOpen>>,
    // Starts at 1 so freshly-handed-out ids are never 0, which the frontend
    // sometimes treats as "unset". Increments monotonically; never reused.
    next_id: AtomicU32,
    hub: Hub,
    /// Resolved from the app's config on the first `terax-pty` request.
    origins: OnceLock<gate::AllowedOrigins>,
}

struct PendingOpen {
    owner: Arc<str>,
    pane_id: Option<u32>,
}

impl Default for PtyState {
    fn default() -> Self {
        Self {
            sessions: RwLock::new(HashMap::new()),
            pending_opens: Mutex::new(HashMap::new()),
            next_id: AtomicU32::new(1),
            hub: Hub::new(),
            origins: OnceLock::new(),
        }
    }
}

impl PtyState {
    /// Removes a session from the registry and from the hub's delivery set.
    pub(super) fn take(&self, id: u32) -> Option<Arc<Session>> {
        let session = self.sessions.write().unwrap().remove(&id);
        if session.is_some() {
            self.hub.submit(Command::Unregister { id });
        }
        session
    }

    fn begin_open(
        &self,
        id: u32,
        owner: Arc<str>,
        pane_id: Option<u32>,
        is_live: impl FnOnce() -> bool,
    ) -> Result<(), String> {
        let mut pending = self.pending_opens.lock().unwrap();
        if !is_live() {
            return Err("PTY owner is unavailable".into());
        }
        pending.insert(id, PendingOpen { owner, pane_id });
        Ok(())
    }

    fn cancel_open(&self, id: u32) {
        self.pending_opens.lock().unwrap().remove(&id);
    }

    fn finish_open(
        &self,
        id: u32,
        session: &Arc<Session>,
        publish: impl FnOnce(),
    ) -> Result<(), String> {
        let mut pending = self.pending_opens.lock().unwrap();
        if pending.remove(&id).is_none() {
            return Err("PTY owner was destroyed during open".into());
        }
        let mut sessions = self.sessions.write().unwrap();
        publish();
        sessions.insert(id, session.clone());
        Ok(())
    }

    fn latest_pane<'a>(
        sessions: &'a HashMap<u32, Arc<Session>>,
        pane_id: u32,
        owner: Option<&str>,
    ) -> Option<(u32, &'a Arc<Session>)> {
        sessions
            .iter()
            .filter(|(_, session)| {
                session.pane_id == Some(pane_id)
                    && owner.is_none_or(|owner| session.owner.as_ref() == owner)
                    && !session.finished.load(Ordering::Acquire)
            })
            .max_by_key(|(id, _)| **id)
            .map(|(id, session)| (*id, session))
    }

    /// Validates the live terminal generation against the newest terminal in
    /// the same window and pane. Pane ids are local to their windows.
    pub fn pane_target(&self, pane_id: u32, expected_pty: Option<u32>) -> Option<PaneTarget> {
        let sessions = self.sessions.read().unwrap();
        let owner = match expected_pty {
            Some(id) => Some(sessions.get(&id)?.owner.as_ref()),
            None => None,
        };
        let (id, session) = Self::latest_pane(&sessions, pane_id, owner)?;
        expected_pty
            .is_none_or(|expected| id == expected)
            .then(|| PaneTarget {
                pty_id: id,
                owner: session.owner.clone(),
                link: session.link.clone(),
            })
    }

    pub(crate) fn pane_pty(&self, owner: &str, pane_id: u32) -> Option<u32> {
        Self::latest_pane(&self.sessions.read().unwrap(), pane_id, Some(owner)).map(|(id, _)| id)
    }

    pub(crate) fn owned_tail(
        &self,
        owner: &str,
        pane_id: u32,
        expected: Option<u32>,
    ) -> Result<Option<String>, String> {
        let sessions = self.sessions.read().unwrap();
        let terminal = Self::latest_pane(&sessions, pane_id, Some(owner))
            .filter(|(id, _)| expected.is_none_or(|expected| *id == expected));
        let Some((_, session)) = terminal else {
            return if expected.is_some() {
                Err("agent terminal is no longer available".into())
            } else {
                Ok(None)
            };
        };
        #[cfg(feature = "native-vt")]
        {
            session
                .native_intent(native::NativeIntent::Tail { lines: 300 })
                .map_err(|error| {
                    if error == "PTY uses the webview terminal" {
                        "Terminal scrollback is unavailable in the adapted terminal".into()
                    } else {
                        error
                    }
                })
        }
        #[cfg(not(feature = "native-vt"))]
        {
            let _ = session;
            Err("Terminal scrollback requires native terminal support".into())
        }
    }

    pub(crate) fn close_owned_pane(&self, owner: &str, pane_id: u32) {
        let owned: Vec<_> = {
            let mut pending = self.pending_opens.lock().unwrap();
            pending.retain(|_, open| open.owner.as_ref() != owner || open.pane_id != Some(pane_id));
            self.sessions
                .write()
                .unwrap()
                .extract_if(|_, session| {
                    session.owner.as_ref() == owner && session.pane_id == Some(pane_id)
                })
                .collect()
        };
        for (id, session) in owned {
            self.hub.submit(Command::Unregister { id });
            reap(id, session, "provisional agent closed");
        }
    }

    pub(crate) async fn write_owned(
        &self,
        owner: &str,
        pane_id: u32,
        expected_pty: u32,
        bytes: Vec<u8>,
        cancel: tokio::sync::watch::Receiver<bool>,
    ) -> Result<(), String> {
        let session = Self::latest_pane(&self.sessions.read().unwrap(), pane_id, Some(owner))
            .filter(|(id, _)| *id == expected_pty)
            .map(|(_, session)| Arc::clone(session))
            .ok_or("agent terminal is no longer available")?;
        session.queue_write(bytes, Some(cancel)).await
    }

    /// A close plan uses the newest live session for a leaf, just as the terminal view does.
    pub(crate) fn pane_has_process(&self, owner: &str, pane_id: u32) -> bool {
        let pid = Self::latest_pane(&self.sessions.read().unwrap(), pane_id, Some(owner))
            .map(|(_, session)| session.shell_pid);
        pid.is_some_and(|pid| pid != 0 && foreground::shell_has_children(pid))
    }

    /// The window's page navigated away (reload, HMR): its stream token dies
    /// and its terminals stop producing output until the new page's
    /// `pty_close_all` reaps them, exactly as when their channel went away.
    pub fn reset_webview(&self, label: &str) {
        self.hub.submit(Command::ResetWebview {
            label: Arc::from(label),
        });
        for session in self.sessions.read().unwrap().values() {
            if &*session.owner == label {
                session.close_output();
            }
        }
    }

    /// The webview is gone: close every terminal it owned.
    pub fn destroy_webview(&self, label: &str) {
        let owned: Vec<(u32, Arc<Session>)> = {
            let mut pending = self.pending_opens.lock().unwrap();
            pending.retain(|_, open| open.owner.as_ref() != label);
            self.hub.submit(Command::RemoveWebview {
                label: Arc::from(label),
            });
            let mut sessions = self.sessions.write().unwrap();
            let ids: Vec<u32> = sessions
                .iter()
                .filter(|(_, session)| &*session.owner == label)
                .map(|(id, _)| *id)
                .collect();
            ids.into_iter()
                .filter_map(|id| sessions.remove(&id).map(|session| (id, session)))
                .collect()
        };
        for (id, session) in owned {
            reap(id, session, "webview destroyed");
        }
    }

    /// Native window occlusion or system sleep: every terminal of the window
    /// drops to the occluded cadence without a frontend round trip.
    pub fn set_window_hidden(&self, label: &str, hidden: bool) {
        self.hub.submit(Command::WindowHidden {
            label: Arc::from(label),
            hidden,
        });
    }
}

fn check_presentation_batch(ids: &[u32]) -> Result<(), String> {
    if ids.len() > MAX_PRESENTATION_BATCH {
        return Err(format!(
            "pty_set_presentation: at most {MAX_PRESENTATION_BATCH} ids per call"
        ));
    }
    Ok(())
}

/// Closes output, kills the child and drops the session off the caller's
/// thread (`ClosePseudoConsole` can block until conhost drains).
fn reap(id: u32, session: Arc<Session>, reason: &str) {
    session.close_output();
    session.close_agent();
    if let Err(e) = session.killer.lock().unwrap().kill() {
        // Non-fatal: the child may already have exited on its own (e.g. the
        // user ran `exit`). Log so this isn't invisible during debugging.
        log::debug!("pty {reason}: kill id={id} returned {e}");
    }
    thread::Builder::new()
        .name(format!("terax-pty-drop-{id}"))
        .spawn(move || {
            let t0 = std::time::Instant::now();
            session::drop_session(session);
            log::info!(
                "pty session id={id} dropped in {}ms",
                t0.elapsed().as_millis()
            );
        })
        .expect("spawn pty drop thread");
}

#[derive(serde::Deserialize, specta::Type)]
#[serde(untagged, rename_all_fields = "camelCase")]
pub enum PtyOpenPresentation {
    Class(PresentationClass),
    Options {
        class: PresentationClass,
        native_vt: bool,
    },
}

/// Legacy callers pass the leaf alone. The workspace-aware shell also supplies its tab.
#[derive(serde::Deserialize, specta::Type)]
#[serde(untagged)]
pub enum PtyPane {
    Leaf(u32),
    InTab {
        #[serde(rename = "leafId")]
        leaf_id: u32,
        #[serde(rename = "tabId")]
        tab_id: u32,
    },
}

#[tauri::command]
#[specta::specta]
#[allow(clippy::too_many_arguments)]
pub async fn pty_open(
    webview: tauri::Webview,
    cols: u16,
    rows: u16,
    cwd: Option<String>,
    workspace: Option<WorkspaceEnv>,
    blocks: Option<bool>,
    shell: Option<String>,
    pane_id: Option<PtyPane>,
    presentation: Option<PtyOpenPresentation>,
    colors: Option<TerminalColors>,
) -> Result<u32, String> {
    let (pane_id, tab_id) = match pane_id {
        Some(PtyPane::Leaf(leaf_id)) => (Some(leaf_id), None),
        Some(PtyPane::InTab { leaf_id, tab_id }) => (Some(leaf_id), Some(tab_id)),
        None => (None, None),
    };
    let workspace = WorkspaceEnv::from_option(workspace);
    let blocks = blocks.unwrap_or(false);
    let state = webview
        .try_state::<PtyState>()
        .ok_or("PTY state is unavailable")?;
    let control = webview
        .try_state::<ControlState>()
        .ok_or("control state is unavailable")?;
    let app = webview.app_handle().clone();
    // A Windows helper cannot execute inside WSL without explicit path and
    // network translation. Do not inject credentials for a broken command.
    let control_env = if workspace.is_wsl() {
        None
    } else {
        pane_id.and_then(|pane_id| control.shell_env(pane_id))
    };
    let id = state.next_id.fetch_add(1, Ordering::Relaxed);
    let credential = control_env.clone();
    let pending_credential = credential.as_ref().map(|env| control.pending_shell(env));
    let control_app = app.clone();
    let owner: Arc<str> = Arc::from(webview.label());
    let begin = || {
        state.begin_open(id, owner.clone(), pane_id, || {
            app.get_webview_window(&owner).is_some()
        })
    };
    if let Some((tab, leaf)) = tab_id.zip(pane_id) {
        if owner.as_ref() != "main" {
            return Err("workspace terminals belong to the main window".into());
        }
        crate::modules::workspace_state::with_terminal_leaf(&app, tab, leaf, begin)?;
    } else {
        begin()?;
    }
    let hub = state.hub.clone();
    let (class, native_vt) = match presentation {
        Some(PtyOpenPresentation::Options { class, native_vt }) => (class, native_vt),
        Some(PtyOpenPresentation::Class(class)) => (class, false),
        None => (PresentationClass::default(), false),
    };
    let result = tauri::async_runtime::spawn_blocking(move || {
        // Authorizing the directory canonicalizes it, which touches the disk
        // (a network volume, or wsl.exe for a WSL workspace): never on a worker.
        let cwd = user_spawn_cwd_or_home(
            &app.state::<WorkspaceRegistry>(),
            cwd.as_deref(),
            &workspace,
        );
        session::spawn(
            id,
            app,
            owner,
            hub,
            class,
            cols,
            rows,
            cwd,
            workspace,
            blocks,
            shell,
            control_env,
            colors,
            pane_id,
            tab_id,
            native_vt,
        )
    })
    .await;
    state.cancel_open(id);
    result
        .map_err(|e| {
            log::error!("pty_open join failed: {e}");
            e.to_string()
        })?
        .inspect_err(|error| {
            // The webview reports this expected fallback once per pane.
            if !error.starts_with(session::NATIVE_INIT_FAILURE) {
                log::error!("pty_open failed: {error}");
            }
        })?;
    if let Some(env) = credential {
        control.activate_shell(
            &env,
            id,
            &crate::modules::agent_events::TauriAgentHost(&control_app),
        );
    }
    drop(pending_credential);
    log::info!("pty opened id={id} cols={cols} rows={rows}");
    Ok(id)
}

// Input is the latency-critical path: raw body + id header skips JSON
// serialization of every keystroke on both sides of the IPC boundary.
#[tauri::command]
pub async fn pty_write(
    state: tauri::State<'_, PtyState>,
    request: tauri::ipc::Request<'_>,
) -> Result<(), String> {
    let id: u32 = request
        .headers()
        .get("x-pty-id")
        .and_then(|v| v.to_str().ok())
        .and_then(|s| s.parse().ok())
        .ok_or_else(|| "pty_write: missing x-pty-id header".to_string())?;
    let tauri::ipc::InvokeBody::Raw(bytes) = request.body() else {
        return Err("pty_write: expected raw body".to_string());
    };
    let session = state
        .sessions
        .read()
        .unwrap()
        .get(&id)
        .cloned()
        .ok_or_else(|| {
            log::warn!("pty_write: unknown id={id}");
            "no session".to_string()
        })?;
    // One ordered queue per session feeds a dedicated writer thread: no task
    // spawn or lock per keystroke, and the result is the real pipe write's.
    session.write(bytes.clone()).await.map_err(|e| {
        log::debug!("pty_write id={id} failed: {e}");
        e
    })
}

#[tauri::command]
#[specta::specta]
pub async fn pty_resize(
    state: tauri::State<'_, PtyState>,
    id: u32,
    cols: u16,
    rows: u16,
    pixel_width: Option<u16>,
    pixel_height: Option<u16>,
) -> Result<(), String> {
    let session = state
        .sessions
        .read()
        .unwrap()
        .get(&id)
        .cloned()
        .ok_or_else(|| {
            log::warn!("pty_resize: unknown id={id}");
            "no session".to_string()
        })?;
    tauri::async_runtime::spawn_blocking(move || {
        session
            .resize(PtySize {
                rows,
                cols,
                pixel_width: pixel_width.unwrap_or(0),
                pixel_height: pixel_height.unwrap_or(0),
            })
            .map_err(|e| {
                log::warn!("pty_resize id={id} failed: {e}");
                e
            })
    })
    .await
    .map_err(|error| error.to_string())?
}

/// Pushes the terminal's theme so colour queries (`OSC 4/10/11/12`,
/// `CSI ? 996 n`) are answered by the reader without a webview round trip.
#[tauri::command]
#[specta::specta]
pub async fn pty_set_colors(
    state: tauri::State<'_, PtyState>,
    id: u32,
    colors: TerminalColors,
) -> Result<(), String> {
    let session = state
        .sessions
        .read()
        .unwrap()
        .get(&id)
        .cloned()
        .ok_or_else(|| "no session".to_string())?;
    tauri::async_runtime::spawn_blocking(move || session.set_colors(colors))
        .await
        .map_err(|error| error.to_string())?
}

#[cfg(feature = "native-vt")]
fn owned_session(state: &PtyState, owner: &str, id: u32) -> Result<Arc<Session>, String> {
    state
        .sessions
        .read()
        .unwrap()
        .get(&id)
        .filter(|session| session.owner.as_ref() == owner)
        .cloned()
        .ok_or_else(|| "no session".to_string())
}

#[tauri::command]
#[specta::specta]
pub async fn pty_native_tick(
    webview: tauri::Webview,
    state: tauri::State<'_, PtyState>,
    ids: Vec<u32>,
    refresh: Vec<u32>,
) -> Result<(), String> {
    check_presentation_batch(&ids)?;
    check_presentation_batch(&refresh)?;
    #[cfg(feature = "native-vt")]
    {
        let mut requested = std::collections::BTreeMap::new();
        requested.extend(ids.into_iter().map(|id| (id, false)));
        requested.extend(refresh.into_iter().map(|id| (id, true)));
        let targets: Vec<_> = {
            let sessions = state.sessions.read().unwrap();
            requested
                .into_iter()
                .filter_map(|(id, refresh)| {
                    let session = sessions
                        .get(&id)
                        .filter(|session| session.owner.as_ref() == webview.label())?;
                    Some((session.clone(), refresh))
                })
                .collect()
        };
        tauri::async_runtime::spawn_blocking(move || {
            for (session, refresh) in targets {
                session.native_tick(refresh);
            }
        })
        .await
        .map_err(|error| error.to_string())
    }
    #[cfg(not(feature = "native-vt"))]
    {
        let _ = (webview, state);
        Err("Native terminal support is unavailable in this build".into())
    }
}

#[tauri::command]
#[specta::specta]
pub async fn pty_native_intent(
    webview: tauri::Webview,
    state: tauri::State<'_, PtyState>,
    id: u32,
    intent: native::NativeIntent,
) -> Result<Option<String>, String> {
    #[cfg(feature = "native-vt")]
    {
        let session = owned_session(&state, webview.label(), id)?;
        tauri::async_runtime::spawn_blocking(move || session.native_intent(intent))
            .await
            .map_err(|error| error.to_string())?
    }
    #[cfg(not(feature = "native-vt"))]
    {
        let _ = (webview, state, id, intent);
        Err("Native terminal support is unavailable in this build".into())
    }
}

#[tauri::command]
#[specta::specta]
pub async fn pty_native_input(
    webview: tauri::Webview,
    state: tauri::State<'_, PtyState>,
    id: u32,
    input: native_input::NativeInput,
) -> Result<(), String> {
    #[cfg(feature = "native-vt")]
    {
        owned_session(&state, webview.label(), id)?
            .write_native(input)
            .await
    }
    #[cfg(not(feature = "native-vt"))]
    {
        let _ = (webview, state, id, input);
        Err("Native terminal support is unavailable in this build".into())
    }
}

#[tauri::command]
#[specta::specta]
pub fn pty_close(state: tauri::State<PtyState>, id: u32) -> Result<(), String> {
    // Detached drop: on Windows `ClosePseudoConsole` can block until conhost
    // drains, which would freeze this Tauri worker thread and stall IPC.
    match state.take(id) {
        Some(session) => {
            log::info!("pty closed id={id}");
            reap(id, session, "close");
        }
        None => log::debug!("pty_close: unknown id={id}"),
    }
    Ok(())
}

#[tauri::command]
#[specta::specta]
pub fn pty_has_foreground_process(state: tauri::State<PtyState>, id: u32) -> Result<bool, String> {
    let sessions = state.sessions.read().unwrap();
    let session = sessions.get(&id).ok_or_else(|| {
        log::warn!("pty_has_foreground_process: unknown session id={id}");
        "no session".to_string()
    })?;
    let shell_pid = session.shell_pid;
    if shell_pid == 0 {
        return Ok(false);
    }
    Ok(foreground::shell_has_children(shell_pid))
}

// Foreground-only check for the renderer hibernation path: true while a job
// owns the tty (tcgetpgrp != shell pgid). Stricter and cheaper than
// pty_has_foreground_process, which counts background children too.
#[tauri::command]
#[specta::specta]
pub fn pty_has_foreground_job(state: tauri::State<PtyState>, id: u32) -> Result<bool, String> {
    let sessions = state.sessions.read().unwrap();
    let session = sessions.get(&id).ok_or_else(|| {
        log::warn!("pty_has_foreground_job: unknown session id={id}");
        "no session".to_string()
    })?;
    let shell_pid = session.shell_pid;
    if shell_pid == 0 {
        return Ok(false);
    }
    #[cfg(unix)]
    {
        let leader = session
            .master
            .lock()
            .unwrap()
            .as_ref()
            .and_then(|master| master.process_group_leader());
        Ok(matches!(leader, Some(pid) if pid > 0 && pid as u32 != shell_pid))
    }
    #[cfg(windows)]
    {
        Ok(foreground::shell_has_children(shell_pid))
    }
}

// A fresh webview load orphans the previous frontend's sessions in this still
// running process; reap them on boot before any new tab spawns.
#[tauri::command]
#[specta::specta]
pub fn pty_close_all(state: tauri::State<PtyState>) -> Result<usize, String> {
    let drained: Vec<(u32, Arc<Session>)> = {
        let mut sessions = state.sessions.write().unwrap();
        sessions.drain().collect()
    };
    let count = drained.len();
    for (id, session) in drained {
        state.hub.submit(Command::Unregister { id });
        reap(id, session, "close_all");
    }
    if count > 0 {
        log::info!("pty_close_all: reaped {count} orphaned session(s)");
    }
    Ok(count)
}

/// Opens (or reopens) this webview's output stream and returns the secret
/// that authorizes its `terax-pty` requests. Only the page's own frame can
/// invoke commands, so other frames and origins cannot read terminal output
/// even though the custom protocol is reachable from any frame. Reopening
/// supersedes the previous stream and detaches its terminals.
#[tauri::command]
#[specta::specta]
pub async fn pty_stream_open(
    webview: tauri::Webview,
    state: tauri::State<'_, PtyState>,
) -> Result<String, String> {
    let (reply, token) = tokio::sync::oneshot::channel();
    state.hub.submit(Command::OpenStream {
        label: Arc::from(webview.label()),
        reply: Box::new(move |token| {
            let _ = reply.send(token);
        }),
    });
    let token = token
        .await
        .map_err(|_| "PTY stream is unavailable".to_string())?
        .map_err(|reason| {
            log::error!("pty_stream_open refused: {reason}");
            reason.to_string()
        })?;
    Ok(format!("{token:016x}"))
}

/// Reports which presentation class terminals are in. Called only when a
/// class changes; unknown ids are ignored (the terminal may have just closed).
///
/// This stays `async`, off the main thread, but async commands run on a
/// multi-threaded runtime and two reports can be applied in either order.
/// `seq` is the page's counter of reports (it only grows): a terminal ignores
/// any report not newer than the last one that named it, so the final class
/// is always the latest one sent. Making the command synchronous would order
/// arrivals only if the webview delivered separate requests in order, and
/// would put every report on the main thread for nothing.
#[tauri::command]
#[specta::specta]
pub async fn pty_set_presentation(
    webview: tauri::Webview,
    state: tauri::State<'_, PtyState>,
    ids: Vec<u32>,
    class: PresentationClass,
    seq: u64,
) -> Result<(), String> {
    check_presentation_batch(&ids)?;
    state.hub.submit(Command::SetPresentation {
        label: Arc::from(webview.label()),
        ids,
        class,
        seq,
    });
    Ok(())
}

#[derive(serde::Serialize, specta::Type)]
#[serde(rename_all = "camelCase")]
pub struct PtyDiagnostics {
    host_pid: u32,
    host_rss_bytes: Option<u64>,
    hub: hub::HubDiagnostics,
    sessions: Vec<PtySessionDiagnostics>,
}

#[derive(serde::Serialize, specta::Type)]
struct PtySessionDiagnostics {
    id: u32,
    #[serde(flatten)]
    output: session::OutputDiagnostics,
}

#[tauri::command]
#[specta::specta]
pub fn pty_diagnostics(state: tauri::State<PtyState>) -> PtyDiagnostics {
    let host_pid = std::process::id();
    let sessions = state
        .sessions
        .read()
        .unwrap()
        .iter()
        .map(|(id, session)| PtySessionDiagnostics {
            id: *id,
            output: session.diagnostics(),
        })
        .collect();
    PtyDiagnostics {
        host_pid,
        host_rss_bytes: crate::modules::proc::rss::rss_bytes(host_pid),
        hub: state.hub.diagnostics(),
        sessions,
    }
}

#[tauri::command]
#[specta::specta]
pub fn pty_session_shell(
    state: tauri::State<PtyState>,
    webview: tauri::Webview,
    id: u32,
) -> Result<String, String> {
    let sessions = state.sessions.read().unwrap();
    let session = sessions.get(&id).ok_or("no session")?;
    if session.owner.as_ref() != webview.label() {
        return Err("session belongs to another webview".into());
    }
    Ok(session.shell_program.clone())
}

#[tauri::command]
#[specta::specta]
pub fn pty_shell_name() -> String {
    shell_init::detect_shell_name()
}

#[tauri::command]
#[specta::specta]
pub fn pty_list_shells() -> Vec<shell_init::ShellInfo> {
    shell_init::list_shells()
}

#[cfg(all(test, unix))]
mod tests {
    use super::session::{Host, spawn_with};
    use super::*;
    use portable_pty::CommandBuilder;
    use std::time::{Duration, Instant};

    fn open(state: &Arc<PtyState>, id: u32, owner: &str) -> Arc<Session> {
        open_in_pane(state, id, owner, None)
    }

    fn open_in_pane(
        state: &Arc<PtyState>,
        id: u32,
        owner: &str,
        pane_id: Option<u32>,
    ) -> Arc<Session> {
        let reaper = state.clone();
        let session = spawn_with(
            Host {
                id,
                owner: Arc::from(owner),
                hub: state.hub.clone(),
                class: PresentationClass::Hidden,
                signal: Arc::new(|_| {}),
                notify: Arc::new(|_| {}),
                pane_id,
                link: agent_detect::AgentLink::new(),
                close_agent: None,
                commit_open: None,
                reap: Box::new(move || {
                    if let Some(session) = reaper.take(id) {
                        session::drop_session(session);
                    }
                }),
                colors: None,
                #[cfg(feature = "native-vt")]
                native: None,
            },
            PtySize::default(),
            || {
                let mut command = CommandBuilder::new("/bin/sh");
                command.arg("-c");
                command.arg("sleep 30");
                Ok(command)
            },
        )
        .unwrap();
        state.sessions.write().unwrap().insert(id, session.clone());
        session
    }

    fn wait_for(what: &str, condition: impl Fn() -> bool) {
        let deadline = Instant::now() + Duration::from_secs(5);
        while !condition() {
            assert!(Instant::now() < deadline, "timed out waiting for {what}");
            std::thread::sleep(Duration::from_millis(10));
        }
    }

    #[test]
    fn presentation_batches_are_bounded_at_the_boundary() {
        assert!(check_presentation_batch(&[]).is_ok());
        assert!(check_presentation_batch(&vec![1; MAX_PRESENTATION_BATCH]).is_ok());
        assert!(check_presentation_batch(&vec![1; MAX_PRESENTATION_BATCH + 1]).is_err());
    }

    #[test]
    fn reloading_a_page_stops_its_terminals_streaming_but_leaves_them_for_pty_close_all() {
        let state = Arc::new(PtyState::default());
        let main = open(&state, 1, "main");
        let other = open(&state, 2, "settings");
        state.reset_webview("main");
        wait_for("main's output to close", || main.queue_closed());
        assert!(!other.queue_closed());
        // Both sessions are still registered: only pty_close_all reaps them.
        assert_eq!(state.sessions.read().unwrap().len(), 2);
        for id in [1, 2] {
            if let Some(session) = state.take(id) {
                reap(id, session, "test cleanup");
            }
        }
    }

    #[tokio::test]
    async fn a_pane_resolves_to_its_newest_live_terminal_only() {
        let state = Arc::new(PtyState::default());
        let first = open_in_pane(&state, 1, "main", Some(7));
        let other = open_in_pane(&state, 2, "main", Some(8));
        let unbound = open(&state, 3, "main");
        assert_eq!(state.pane_target(7, Some(1)).map(|t| t.pty_id), Some(1));
        assert_eq!(state.pane_target(8, Some(2)).map(|t| t.pty_id), Some(2));
        assert!(state.pane_target(9, Some(3)).is_none());

        // A respawn in the same pane wins over the older terminal.
        let respawn = open_in_pane(&state, 4, "main", Some(7));
        let target = state.pane_target(7, Some(4)).unwrap();
        assert_eq!(target.pty_id, 4);
        assert_eq!(&*target.owner, "main");
        assert!(std::sync::Arc::ptr_eq(&target.link, &respawn.link));
        assert!(state.pane_target(7, Some(1)).is_none());

        // Window-local leaf ids can be identical.
        let second_window = open_in_pane(&state, 5, "second", Some(7));
        assert_eq!(&*state.pane_target(7, Some(4)).unwrap().owner, "main");
        assert_eq!(&*state.pane_target(7, Some(5)).unwrap().owner, "second");
        assert_eq!(state.pane_pty("main", 7), Some(4));
        assert_eq!(state.pane_pty("second", 7), Some(5));
        assert_eq!(state.pane_pty("unknown", 7), None);
        let (_stop, cancel) = tokio::sync::watch::channel(false);
        for (pane, pty) in [(7, 1), (7, 5), (8, 4)] {
            assert_eq!(
                state
                    .write_owned("main", pane, pty, Vec::new(), cancel.clone())
                    .await,
                Err("agent terminal is no longer available".into())
            );
        }

        // A closed or finished terminal is no longer reachable.
        drop(state.take(4));
        assert_eq!(state.pane_target(7, Some(1)).map(|t| t.pty_id), Some(1));
        first.finished.store(true, Ordering::Release);
        assert!(state.pane_target(7, Some(1)).is_none());
        let _ = (other, unbound, second_window);
        for id in [1, 2, 3, 5] {
            if let Some(session) = state.take(id) {
                reap(id, session, "test cleanup");
            }
        }
    }

    #[test]
    fn provisional_pane_cleanup_disarms_only_its_own_pending_opens() {
        let state = PtyState::default();
        state
            .begin_open(1, Arc::from("main"), Some(9), || true)
            .unwrap();
        state
            .begin_open(2, Arc::from("main"), Some(10), || true)
            .unwrap();
        state
            .begin_open(3, Arc::from("other"), Some(9), || true)
            .unwrap();

        state.close_owned_pane("main", 9);
        let pending = state.pending_opens.lock().unwrap();
        assert!(!pending.contains_key(&1));
        assert!(pending.contains_key(&2));
        assert!(pending.contains_key(&3));
    }

    #[test]
    fn destroying_a_webview_invalidates_its_pending_opens_before_publication() {
        let state = Arc::new(PtyState::default());
        let session = open(&state, 1, "survivor");
        state
            .begin_open(2, Arc::from("main"), None, || true)
            .unwrap();
        state
            .begin_open(3, Arc::from("survivor"), None, || true)
            .unwrap();

        state.destroy_webview("main");
        assert!(state
            .finish_open(2, &session, || panic!("published after destruction"))
            .is_err());
        assert!(state
            .begin_open(4, Arc::from("main"), None, || false)
            .is_err());
        assert!(state.pending_opens.lock().unwrap().contains_key(&3));
        assert!(!state.sessions.read().unwrap().contains_key(&2));

        if let Some(session) = state.take(1) {
            reap(1, session, "test cleanup");
        }
    }

    #[test]
    fn destroying_a_webview_closes_exactly_its_terminals() {
        let state = Arc::new(PtyState::default());
        let doomed = open(&state, 1, "main");
        let survivor = open(&state, 2, "settings");
        let pid = doomed.shell_pid as i32;
        drop(doomed);
        state.destroy_webview("main");
        assert!(state.sessions.read().unwrap().get(&1).is_none());
        assert!(state.sessions.read().unwrap().get(&2).is_some());
        wait_for("the shell to be killed", || unsafe {
            let mut status = 0;
            libc::waitpid(pid, &mut status, libc::WNOHANG) == pid || libc::kill(pid, 0) != 0
        });
        assert!(!survivor.queue_closed());
        if let Some(session) = state.take(2) {
            reap(2, session, "test cleanup");
        }
    }
}
