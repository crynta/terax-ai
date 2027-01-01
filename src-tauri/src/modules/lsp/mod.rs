pub(crate) mod env;
mod framing;
mod session;

use std::collections::HashMap;
use std::sync::atomic::{AtomicU32, Ordering};
use std::sync::{Arc, Mutex, RwLock};

use tauri::ipc::{Channel, Response};
use tauri::Manager;
use terax_state::settings_store::SettingsStore;

use crate::modules::workspace::{authorize_spawn_cwd, WorkspaceEnv, WorkspaceRegistry};
use session::LspSession;

/// Clears every cached binary probe so a shell change is picked up even when
/// another entry point (`pty_open`, `lsp_detect`, `lsp_spawn`) changed the
/// shell first.
pub(crate) fn clear_binary_probes(app: &tauri::AppHandle) {
    if let Some(state) = app.try_state::<LspState>() {
        state.clear_binary_probes();
    }
}

/// Asks the environment probes the shell Terax is configured to open, so a
/// server installed only in that shell's startup files is found. Returns
/// whether the shell changed, meaning cached probe results are stale.
fn apply_settings_shell(app: &tauri::AppHandle) -> bool {
    let Some(store) = app.try_state::<SettingsStore>() else {
        return false;
    };
    let shell = store.read_settings(|settings| settings.terminal_shell.clone());
    let changed = env::set_configured_shell(&shell);
    if changed {
        clear_binary_probes(app);
    }
    changed
}

const MAX_SESSIONS_PER_PRESET: usize = 4;

struct Identity {
    preset: String,
    root: std::path::PathBuf,
    // Files share slot zero. Divergent drafts of one URI need separate servers.
    slot: usize,
}

struct Slot {
    owner: String,
    closed: bool,
    identity: Option<Identity>,
    session: Option<Arc<LspSession>>,
}

type BinaryProbe = Arc<Mutex<Option<Option<String>>>>;

pub struct LspState {
    sessions: RwLock<HashMap<u32, Slot>>,
    binary_probes: Mutex<HashMap<String, BinaryProbe>>,
    next_id: AtomicU32,
}

impl Default for LspState {
    fn default() -> Self {
        Self {
            sessions: RwLock::new(HashMap::new()),
            binary_probes: Mutex::new(HashMap::new()),
            next_id: AtomicU32::new(1),
        }
    }
}

impl LspState {
    fn clear_binary_probes(&self) {
        self.binary_probes
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .clear();
    }

    fn reserve(&self, id: u32, owner: String, identity: Option<Identity>) -> Result<(), String> {
        let mut sessions = self.sessions.write().unwrap();
        if let Some(identity) = &identity {
            if identity.slot >= MAX_SESSIONS_PER_PRESET {
                return Err("lsp: invalid language server slot".into());
            }
            let same_preset = sessions
                .values()
                .filter(|slot| !slot.closed && slot.owner == owner)
                .filter_map(|slot| slot.identity.as_ref())
                .filter(|active| active.preset == identity.preset);
            let mut count = 0;
            for active in same_preset {
                if active.root == identity.root && active.slot == identity.slot {
                    return Err("lsp: server already reserved for this project".into());
                }
                count += 1;
            }
            if count >= MAX_SESSIONS_PER_PRESET {
                return Err("lsp: same-server project limit reached".into());
            }
        }
        sessions.insert(
            id,
            Slot {
                owner,
                closed: false,
                identity,
                session: None,
            },
        );
        Ok(())
    }

    fn publish(&self, id: u32, session: Arc<LspSession>) {
        let mut sessions = self.sessions.write().unwrap();
        if let Some(slot) = sessions.get_mut(&id) {
            slot.session = Some(session);
            return;
        }
        drop(sessions);
        // The owner closed or the child exited before spawning returned.
        session.kill();
    }

    fn session(&self, owner: &str, id: u32) -> Result<Option<Arc<LspSession>>, String> {
        let sessions = self.sessions.read().unwrap();
        match sessions.get(&id) {
            Some(slot) if slot.closed => Ok(None),
            Some(slot) if slot.owner != owner => Err(format!("lsp: unknown id={id}")),
            Some(slot) => Ok(slot.session.clone()),
            None => Ok(None),
        }
    }

    pub(super) fn take(&self, id: u32) -> Option<Arc<LspSession>> {
        self.sessions.write().unwrap().remove(&id)?.session
    }

    pub fn close_window(&self, window: &str) {
        let mut drained = Vec::new();
        self.sessions.write().unwrap().retain(|_, slot| {
            if slot.closed || slot.owner != window {
                return true;
            }
            let Some(session) = &slot.session else {
                return false;
            };
            // Keep the child reachable by app shutdown until the waiter reaps it.
            slot.closed = true;
            drained.push(session.clone());
            true
        });
        if !drained.is_empty() {
            tauri::async_runtime::spawn_blocking(move || {
                for session in drained {
                    session.kill();
                }
            });
        }
    }

    pub fn kill_all(&self) {
        let drained: Vec<_> = self
            .sessions
            .write()
            .unwrap()
            .drain()
            .filter_map(|(_, slot)| slot.session)
            .collect();
        for session in drained {
            session.kill();
        }
    }
}

#[tauri::command]
#[specta::specta]
pub fn lsp_host_pid() -> u32 {
    std::process::id()
}

#[tauri::command]
#[specta::specta]
pub async fn lsp_detect(app: tauri::AppHandle, command: String) -> Option<String> {
    apply_settings_shell(&app);
    tauri::async_runtime::spawn_blocking(move || resolve_binary_path(&command))
        .await
        .ok()
        .flatten()
}

fn resolve_binary_path(command: &str) -> Option<String> {
    env::resolve_binary(command).map(|path| path.to_string_lossy().into_owned())
}

#[tauri::command]
#[specta::specta]
pub async fn lsp_probe(app: tauri::AppHandle, command: String, refresh: bool) -> Option<String> {
    apply_settings_shell(&app);
    let probe = app
        .state::<LspState>()
        .binary_probes
        .lock()
        .unwrap()
        .entry(command.clone())
        .or_default()
        .clone();
    tauri::async_runtime::spawn_blocking(move || {
        let mut value = probe.lock().unwrap();
        if refresh || value.is_none() {
            *value = Some(resolve_binary_path(&command));
        }
        value.clone().flatten()
    })
    .await
    .ok()
    .flatten()
}

#[tauri::command]
#[allow(clippy::too_many_arguments)]
pub async fn lsp_spawn(
    app: tauri::AppHandle,
    window: tauri::WebviewWindow,
    state: tauri::State<'_, LspState>,
    registry: tauri::State<'_, WorkspaceRegistry>,
    command: String,
    args: Vec<String>,
    env: Option<HashMap<String, String>>,
    root: String,
    preset_id: Option<String>,
    session_slot: Option<usize>,
    max_rss_mb: Option<u64>,
    workspace: Option<WorkspaceEnv>,
    on_message: Channel<Response>,
    on_exit: Channel<session::LspExit>,
) -> Result<u32, String> {
    let workspace = WorkspaceEnv::from_option(workspace);
    if workspace.is_wsl() {
        return Err("lsp: WSL workspaces are not supported yet".into());
    }
    apply_settings_shell(&app);
    let root = authorize_spawn_cwd(&registry, Some(root.as_str()), &workspace)?
        .ok_or("lsp: workspace root is required")?;

    let id = state.next_id.fetch_add(1, Ordering::Relaxed);
    let identity = preset_id.map(|preset| Identity {
        preset,
        root: root.clone(),
        slot: session_slot.unwrap_or_default(),
    });
    state.reserve(id, window.label().to_owned(), identity)?;
    let spawn_log = format!("cmd={command} root={}", root.display());
    let result = tauri::async_runtime::spawn_blocking(move || {
        let binary = env::resolve_binary(&command)
            .ok_or_else(|| format!("lsp: binary not found: {command}"))?;
        let extra_env = env.unwrap_or_default();
        let session = session::spawn(
            id,
            app.clone(),
            &binary,
            &args,
            &extra_env,
            &root,
            max_rss_mb,
            on_message,
            on_exit,
        )?;
        app.state::<LspState>().publish(id, session);
        Ok(())
    })
    .await
    .map_err(|e| e.to_string())
    .and_then(|result| result);
    if let Err(error) = result {
        state.take(id);
        return Err(error);
    }
    log::info!("lsp spawned id={id} {spawn_log}");
    Ok(id)
}

#[tauri::command]
#[specta::specta]
pub async fn lsp_resolve_root(path: String, markers: Vec<String>) -> Option<String> {
    tauri::async_runtime::spawn_blocking(move || resolve_root(&path, &markers))
        .await
        .ok()
        .flatten()
}

// Stops below the home directory: a stray ~/package.json must not make a
// server index the entire home dir.
fn resolve_root(path: &str, markers: &[String]) -> Option<String> {
    let home = dirs::home_dir();
    let start = std::path::PathBuf::from(path);
    let mut dir = if start.is_dir() {
        start.as_path()
    } else {
        start.parent()?
    };
    loop {
        if home.as_deref() == Some(dir) {
            return None;
        }
        if markers.iter().any(|m| dir.join(m).exists()) {
            return Some(dir.to_string_lossy().into_owned());
        }
        dir = dir.parent()?;
    }
}

// Async so a stalled server with a full stdin pipe blocks a worker
// thread, never the main thread.
#[tauri::command]
#[specta::specta]
pub async fn lsp_send(
    window: tauri::WebviewWindow,
    state: tauri::State<'_, LspState>,
    id: u32,
    message: String,
) -> Result<(), String> {
    let session = state
        .session(window.label(), id)?
        .ok_or_else(|| format!("lsp_send: unknown id={id}"))?;
    tauri::async_runtime::spawn_blocking(move || session.write_message(&message))
        .await
        .map_err(|e| e.to_string())?
}

#[tauri::command]
#[specta::specta]
pub async fn lsp_kill(
    window: tauri::WebviewWindow,
    state: tauri::State<'_, LspState>,
    id: u32,
) -> Result<(), String> {
    let session = state.session(window.label(), id)?;
    if let Some(session) = session {
        tauri::async_runtime::spawn_blocking(move || session.kill_and_wait())
            .await
            .map_err(|e| e.to_string())??;
        state.take(id);
        log::info!("lsp killed id={id}");
    }
    Ok(())
}

#[cfg(test)]
#[path = "tests/ownership.rs"]
mod ownership_tests;

#[cfg(all(test, unix))]
mod tests {
    use super::*;

    #[test]
    fn clearing_binary_probes_drops_cached_results() {
        let state = LspState::default();
        let probe: BinaryProbe = Arc::new(Mutex::new(Some(None)));
        state
            .binary_probes
            .lock()
            .unwrap()
            .insert("gopls".to_owned(), probe);
        state.clear_binary_probes();
        assert!(state.binary_probes.lock().unwrap().is_empty());
    }

    #[test]
    fn resolve_root_finds_nearest_marker() {
        let tmp = tempfile::tempdir().expect("tempdir");
        let root = tmp.path().join("proj");
        let nested = root.join("src").join("deep");
        std::fs::create_dir_all(&nested).unwrap();
        std::fs::write(root.join("Cargo.toml"), "").unwrap();
        std::fs::write(nested.join("main.rs"), "").unwrap();

        let found = resolve_root(
            nested.join("main.rs").to_str().unwrap(),
            &["Cargo.toml".to_string()],
        );
        assert_eq!(found, Some(root.to_string_lossy().into_owned()));
    }

    #[test]
    fn resolve_root_returns_none_without_marker() {
        let tmp = tempfile::tempdir().expect("tempdir");
        let nested = tmp.path().join("a").join("b");
        std::fs::create_dir_all(&nested).unwrap();
        std::fs::write(nested.join("f.rs"), "").unwrap();

        let found = resolve_root(
            nested.join("f.rs").to_str().unwrap(),
            &["Cargo.toml".to_string()],
        );
        assert_eq!(found, None);
    }

    #[test]
    fn resolve_root_stops_at_home() {
        let home = dirs::home_dir().expect("home");
        let found = resolve_root(
            home.join("somefile.ts").to_str().unwrap(),
            &["nonexistent-marker-xyz".to_string()],
        );
        assert_eq!(found, None);
    }
}
