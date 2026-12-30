#[cfg(not(any(target_os = "macos", target_os = "linux")))]
use std::io::Read;
use std::io::Write;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::thread;
use std::time::{Duration, Instant};

use portable_pty::{native_pty_system, ChildKiller, CommandBuilder, MasterPty, PtySize};
use tauri::{AppHandle, Emitter, Manager};
use terax_state::agents::reducer::SignalKind;
use tokio::sync::{mpsc, oneshot, watch};

use super::agent_detect::{
    AgentDetector, AgentLink, Signal, TerminalNotificationEvent, Transition,
};
use super::da_filter::DaFilter;
use super::hub::{Command, Hub};
#[cfg(feature = "native-vt")]
use super::native::{NativeFailure, NativeModel};
use super::presentation::PresentationClass;
use super::queue::{OutputQueue, QueueDiagnostics};
use super::shell_init;
use super::terminal_colors::{ColorState, TerminalColors};
use super::voice_key::VoiceEnd;
use crate::modules::agent_state;
use crate::modules::workspace::WorkspaceEnv;

pub(super) const NATIVE_INIT_FAILURE: &str = "native terminal initialization failed:";

const AGENT_EVENT: &str = "terax:agent-signal";
const NOTIFICATION_EVENT: &str = "terax:terminal-notification";

const READ_BUF: usize = 16 * 1024;
const EXIT_ACK_TIMEOUT: Duration = Duration::from_secs(30);
/// Writes queued ahead of the writer thread; a full queue applies async
/// backpressure to `pty_write` instead of growing without bound.
const INPUT_QUEUE: usize = 64;
const MAX_WRITE_BYTES: usize = 64 * 1024;
// Three small threads per PTY: keep their stacks small. The reader calls
// Tauri's event emit, so it keeps a little more than the others.
const READER_STACK: usize = 256 * 1024;
const WRITER_STACK: usize = 128 * 1024;
const WAITER_STACK: usize = 256 * 1024;

#[cfg(all(test, unix))]
#[path = "tests/agent_inputs.rs"]
mod agent_inputs_tests;

struct InputMessage {
    payload: InputPayload,
    cancel: Option<watch::Receiver<bool>>,
    /// Receives the write result; absent for fire-and-forget terminal replies.
    done: Option<oneshot::Sender<Result<(), String>>>,
}

enum InputPayload {
    Bytes(Vec<u8>),
    #[cfg(feature = "native-vt")]
    Native(super::native_input::NativeInput),
}

impl InputMessage {
    fn deliver(
        self,
        writer: &mut impl Write,
        #[cfg(feature = "native-vt")] native: Option<&NativePane>,
    ) {
        let cancelled = self.cancel.as_ref().is_some_and(|cancel| *cancel.borrow());
        let result = if cancelled {
            Err("turn cancelled".into())
        } else {
            let bytes = match self.payload {
                InputPayload::Bytes(bytes) => Ok(bytes),
                #[cfg(feature = "native-vt")]
                InputPayload::Native(input) => native
                    .ok_or_else(|| "PTY uses the webview terminal".to_string())
                    .and_then(|native| {
                        native.run("encode input", |model| {
                            super::native_input::encode(input, &mut model.terminal)
                        })
                    }),
            };
            bytes.and_then(|bytes| {
                for chunk in bytes.chunks(MAX_WRITE_BYTES) {
                    writer.write_all(chunk).map_err(|e| {
                        log::debug!("pty write failed: {e}");
                        e.to_string()
                    })?;
                }
                Ok(())
            })
        };
        if let Some(done) = self.done {
            let _ = done.send(result);
        }
    }
}

#[derive(serde::Serialize, specta::Type)]
#[serde(rename_all = "camelCase")]
pub(super) struct OutputDiagnostics {
    shell_pid: u32,
    #[serde(flatten)]
    queue: QueueDiagnostics,
}

pub struct Session {
    #[cfg(unix)]
    pub(super) tab: std::sync::OnceLock<u32>,
    #[cfg(any(target_os = "macos", target_os = "linux"))]
    pub(super) cwd: std::sync::OnceLock<super::cwd::Pane>,
    /// A key Terax holds down here for Claude's voice.
    pub(super) held: Mutex<Option<Arc<super::voice_key::Held>>>,
    #[cfg(unix)]
    gate: Mutex<PromptGate>,
    #[cfg(unix)]
    reader_control: Arc<super::unix_reader::ReaderControl>,
    // Drop the Windows job before pipe handles. The waiter retains the master
    // and closes ConPTY while the reader drains the final output through EOF.
    #[cfg(windows)]
    _job: Option<crate::modules::proc::job::ProcessJob>,
    /// PID of the shell process. 0 means unknown; callers must skip checks when 0.
    pub shell_pid: u32,
    pub shell_program: String,
    /// Frontend pane (leaf) this terminal belongs to, when it reported one.
    pub pane_id: Option<u32>,
    /// Agent state shared with the control server's structured hooks.
    pub link: Arc<AgentLink>,
    close_agent: Option<Arc<dyn Fn(bool) + Send + Sync>>,
    /// Label of the webview that opened this PTY and receives its output.
    pub owner: Arc<str>,
    pub killer: Arc<Mutex<Box<dyn ChildKiller + Send + Sync>>>,
    /// Feeds the per-session writer thread, which keeps input ordered and off
    /// every async worker.
    input: mpsc::Sender<InputMessage>,
    pub master: Arc<Mutex<Option<Box<dyn MasterPty + Send>>>>,
    output: Arc<OutputQueue>,
    /// What the reader answers colour queries from.
    colors: Arc<ColorState>,
    #[cfg(feature = "native-vt")]
    native: Option<Arc<NativePane>>,
    // Set only after output drains, so registration cannot reap a live queue.
    pub(super) finished: Arc<AtomicBool>,
}

#[cfg(feature = "native-vt")]
struct NativePane {
    id: u32,
    model: parking_lot::FairMutex<Option<NativeModel>>,
    output: Arc<OutputQueue>,
    killer: Arc<Mutex<Box<dyn ChildKiller + Send + Sync>>>,
    #[cfg(unix)]
    reader_control: Arc<super::unix_reader::ReaderControl>,
}

#[cfg(feature = "native-vt")]
impl NativePane {
    fn run<T>(
        &self,
        operation: &'static str,
        run: impl FnOnce(&mut NativeModel) -> Result<T, NativeFailure>,
    ) -> Result<T, String> {
        // Catch while holding the guard so an unwind cannot poison it. Removing
        // the model under that same guard prevents any subsequent Ghostty call.
        let mut slot = self.model.lock();
        let model = slot.as_mut().ok_or("Native terminal failed")?;
        let result = catch_native(|| run(model));
        let error = if model.terminal.callback_panicked() {
            "terminal callback panicked".into()
        } else {
            match result {
                Ok(Ok(value)) => return Ok(value),
                Ok(Err(NativeFailure::Request(error))) => return Err(error),
                Ok(Err(NativeFailure::Fault(error))) => error,
                Err(error) => error.into(),
            }
        };
        let failed = slot.take();
        self.output.fail_native();
        drop(slot);
        #[cfg(unix)]
        self.reader_control.cancel();
        log::warn!(
            "native terminal {operation} failed for PTY id={}: {error}",
            self.id
        );
        if let Err(error) = self.killer.lock().unwrap().kill() {
            log::debug!(
                "native terminal failure: kill id={} returned {error}",
                self.id
            );
        }
        // Destruction belongs to this pane too, including during recovery.
        let _ = catch_native(|| drop(failed));
        Err("Native terminal failed".into())
    }
}

#[cfg(feature = "native-vt")]
fn catch_native<T>(run: impl FnOnce() -> T) -> Result<T, &'static str> {
    std::panic::catch_unwind(std::panic::AssertUnwindSafe(run)).map_err(|_| "terminal panicked")
}

impl Drop for Session {
    fn drop(&mut self) {
        self.output.close();
        self.close_agent();
        #[cfg(unix)]
        self.reader_control.cancel();
        // If the session Arc is dropped without an explicit pty_close (e.g.
        // frontend disconnected, window crashed, dev HMR), the reader/waiter
        // threads would otherwise stay alive forever holding the child. Kill
        // the child here so the reader hits EOF and the threads unwind.
        if let Ok(mut k) = self.killer.lock() {
            let _ = k.kill();
        }
    }
}

impl Session {
    pub(super) fn diagnostics(&self) -> OutputDiagnostics {
        OutputDiagnostics {
            shell_pid: self.shell_pid,
            queue: self.output.diagnostics(),
        }
    }

    #[cfg(any(target_os = "macos", target_os = "linux", all(test, unix)))]
    pub(super) fn queue_closed(&self) -> bool {
        self.output.is_closed()
    }

    pub(super) fn close_output(&self) {
        self.let_go(VoiceEnd::Closed);
        self.output.close();
        #[cfg(unix)]
        self.reader_control.cancel();
    }

    pub(super) fn close_agent(&self) {
        if let Some(close) = &self.close_agent {
            #[cfg(unix)]
            let attach = self
                .master
                .lock()
                .ok()
                .and_then(|m| m.as_ref()?.process_group_leader())
                .and_then(|pid| u32::try_from(pid).ok())
                .is_some_and(crate::modules::attention::attach_process);
            #[cfg(not(unix))]
            let attach = false;
            close(attach);
        }
    }

    /// Installs the theme colour queries are answered from. A program that
    /// asked for scheme change reports (`CSI ? 2031 h`) hears about a flip at
    /// once, in order with every other terminal reply.
    pub(super) fn set_colors(&self, colors: TerminalColors) -> Result<(), String> {
        #[cfg(feature = "native-vt")]
        if let Some(native) = &self.native {
            return native.run("set colors", |model| {
                model.set_colors(colors).map_err(NativeFailure::Fault)?;
                self.colors.set_scheme_reports(
                    model
                        .terminal
                        .mode(2031, false)
                        .map_err(NativeFailure::fault)?,
                );
                if let Some(scheme) = self.colors.update(colors) {
                    queue_reply(&self.input, scheme.report().to_vec());
                }
                queue_reply(&self.input, model.collect_effects(&self.output));
                Ok(())
            });
        }
        if let Some(scheme) = self.colors.update(colors) {
            let queued = self.input.try_send(InputMessage {
                payload: InputPayload::Bytes(scheme.report().to_vec()),
                cancel: None,
                done: None,
            });
            if queued.is_err() {
                log::debug!("pty colour scheme report dropped: input queue is full");
            }
        }
        Ok(())
    }

    pub(super) fn resize(&self, size: PtySize) -> Result<(), String> {
        let master = self.master.lock().unwrap();
        let master = master.as_ref().ok_or("PTY has exited")?;
        #[cfg(feature = "native-vt")]
        if let Some(native) = &self.native {
            native.run("resize", |model| {
                model.resize(size.cols, size.rows, size.pixel_width, size.pixel_height)?;
                model.dirty(&self.output, Instant::now());
                Ok(())
            })?;
        }
        #[cfg(windows)]
        {
            resize_conpty(master.as_ref(), size)
        }
        #[cfg(not(windows))]
        {
            master.resize(size).map_err(|e| e.to_string())
        }
    }

    /// Ends a held key. After this returns, no press of it is queued any more.
    pub(super) fn let_go(&self, end: VoiceEnd) {
        let held = self.held.lock().unwrap().take();
        if let Some(held) = held {
            held.end(end);
        }
    }

    /// One press of a key that Terax holds. A program that does not read gets
    /// no pile of them. False when the terminal is gone.
    pub(super) fn press(&self, bytes: &[u8]) -> bool {
        if self.input.capacity() < self.input.max_capacity() {
            return true;
        }
        let sent = self.input.try_send(InputMessage {
            payload: InputPayload::Bytes(bytes.into()),
            cancel: None,
            done: None,
        });
        !matches!(sent, Err(mpsc::error::TrySendError::Closed(_)))
    }

    pub(super) fn alive(&self) -> bool {
        !self.output.is_closed() && !self.finished.load(Ordering::Acquire)
    }

    /// The program in front, where the system knows one.
    pub(super) fn front(&self) -> Option<u32> {
        #[cfg(unix)]
        {
            let master = self.master.lock().ok()?;
            u32::try_from(master.as_ref()?.process_group_leader()?).ok()
        }
        #[cfg(not(unix))]
        None
    }

    /// What Claude shows. Nothing when the webview draws this terminal.
    pub(super) fn claude_screen(&self) -> Option<super::voice_key::Screen> {
        #[cfg(feature = "native-vt")]
        {
            let native = self.native.as_ref()?;
            native.run("read", |model| model.claude_screen()).ok()
        }
        #[cfg(not(feature = "native-vt"))]
        None
    }

    /// The prompt holds words now, so nothing else may write into it.
    pub(super) fn prompt_used(&self) {
        #[cfg(unix)]
        self.gate.lock().unwrap().input(false);
    }

    /// Queues `bytes` for the writer thread and resolves with the result of
    /// the actual pipe write, so callers still see real I/O errors in order.
    pub(super) async fn write(&self, bytes: Vec<u8>) -> Result<(), String> {
        self.queue_write(bytes, None).await
    }

    #[cfg(feature = "native-vt")]
    pub(super) async fn write_native(
        &self,
        input: super::native_input::NativeInput,
    ) -> Result<(), String> {
        if self.native.is_none() {
            return Err("PTY uses the webview terminal".into());
        }
        self.enqueue(InputPayload::Native(input), None).await
    }

    #[cfg(feature = "native-vt")]
    pub(super) fn native_tick(&self, refresh: bool) {
        if let Some(native) = &self.native {
            let _ = native.run("capture", |model| {
                model
                    .capture(&self.output, refresh)
                    .map_err(NativeFailure::Fault)
            });
        }
    }

    #[cfg(feature = "native-vt")]
    pub(super) fn native_intent(
        &self,
        intent: super::native::NativeIntent,
    ) -> Result<Option<String>, String> {
        self.native
            .as_ref()
            .ok_or("PTY uses the webview terminal")?
            .run("intent", |model| {
                let result = model.intent(intent)?;
                if result.is_none() {
                    queue_reply(&self.input, model.collect_effects(&self.output));
                }
                Ok(result)
            })
    }

    pub(super) async fn queue_write(
        &self,
        bytes: Vec<u8>,
        cancel: Option<watch::Receiver<bool>>,
    ) -> Result<(), String> {
        self.enqueue(InputPayload::Bytes(bytes), cancel).await
    }

    async fn enqueue(
        &self,
        payload: InputPayload,
        mut cancel: Option<watch::Receiver<bool>>,
    ) -> Result<(), String> {
        if let Some(enter) = typed(&payload) {
            // Before the queue takes it, so nothing of the held key follows.
            self.let_go(VoiceEnd::Typed);
            #[cfg(unix)]
            self.gate.lock().unwrap().input(enter);
            #[cfg(not(unix))]
            let _ = enter;
        }
        let reserve = self.input.reserve();
        let permit = if let Some(token) = &mut cancel {
            tokio::select! {
                biased;
                Ok(_) = token.wait_for(|value| *value) => return Err("turn cancelled".into()),
                permit = reserve => permit,
            }
        } else {
            reserve.await
        }
        .map_err(|_| "PTY input is closed".to_string())?;
        let (done, result) = oneshot::channel();
        permit.send(InputMessage {
            payload,
            cancel,
            done: Some(done),
        });
        result
            .await
            .map_err(|_| "PTY input is closed".to_string())?
    }
}

fn queue_reply(input: &mpsc::Sender<InputMessage>, bytes: Vec<u8>) {
    if !bytes.is_empty()
        && input
            .try_send(InputMessage {
                payload: InputPayload::Bytes(bytes),
                cancel: None,
                done: None,
            })
            .is_err()
    {
        log::debug!("pty terminal reply dropped: input queue is full");
    }
}

#[cfg(any(windows, test))]
fn resize_conpty(master: &dyn MasterPty, size: PtySize) -> Result<(), String> {
    // The native model already has the pixels. ConPTY only uses cells, and
    // repeating the opening size while conhost starts can stall the prompt.
    if master
        .get_size()
        .is_ok_and(|current| current.cols == size.cols && current.rows == size.rows)
    {
        return Ok(());
    }
    master.resize(size).map_err(|e| e.to_string())
}

// Serializes ConPTY create and close: overlapping pseudoconsole lifecycle
// calls corrupt the new console so its shell never pumps output (issue #356).
// Holders must not wait on anything that depends on the frontend: every
// terminal opened or closed meanwhile waits behind them.
#[cfg(windows)]
static CONPTY_LIFECYCLE_LOCK: Mutex<()> = Mutex::new(());

/// A panic inside a lifecycle call must not make every later terminal panic.
#[cfg(any(windows, test))]
fn lock_lifecycle(lock: &Mutex<()>) -> std::sync::MutexGuard<'_, ()> {
    lock.lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner)
}

pub(super) fn drop_session(session: Arc<Session>) {
    #[cfg(windows)]
    let _guard = lock_lifecycle(&CONPTY_LIFECYCLE_LOCK);
    drop(session);
}

/// What conhost can still hold when its console is closed is a final frame or
/// two; a megabyte of headroom is far more than that.
#[cfg(any(windows, test))]
const CLOSE_OVERDRAFT: usize = 1024 * 1024;

/// Runs `close`, the drop of the ConPTY handle, under the lifecycle lock.
///
/// Closing a pseudoconsole blocks until conhost has written everything it
/// holds into the output pipe and the reader has taken it. A reader that is
/// waiting for credit (the frontend has not caught up on a backlog) would keep
/// `close`, and with it the lock that every `pty_open` needs, waiting for the
/// frontend for as long as the 30 second drain deadline. So the reader is made
/// unable to block on credit first, outside the lock; the lock then covers
/// only the close, which was its purpose.
#[cfg(any(windows, test))]
fn close_pseudoconsole(output: &OutputQueue, lifecycle: &Mutex<()>, close: impl FnOnce()) {
    output.allow_overdraft(CLOSE_OVERDRAFT);
    let _guard = lock_lifecycle(lifecycle);
    close();
}

struct ChildKillGuard {
    killer: Option<Box<dyn ChildKiller + Send + Sync>>,
}

impl ChildKillGuard {
    fn new(killer: Box<dyn ChildKiller + Send + Sync>) -> Self {
        Self {
            killer: Some(killer),
        }
    }

    fn disarm(&mut self) {
        self.killer = None;
    }

    fn kill(&mut self) {
        if let Some(mut k) = self.killer.take() {
            let _ = k.kill();
        }
    }
}

impl Session {
    #[cfg(any(target_os = "macos", target_os = "linux"))]
    pub(super) fn foreground_pid(&self) -> Option<i32> {
        if self.output.is_closed() || self.finished.load(Ordering::Acquire) {
            return None;
        }
        self.master.lock().ok()?.as_ref()?.process_group_leader()
    }

    pub(super) fn foreground_codex(&self) -> Option<u32> {
        #[cfg(any(target_os = "macos", target_os = "linux"))]
        {
            let pid = self.foreground_pid()?.try_into().ok()?;
            crate::modules::found::codex_executable(pid).then_some(pid)
        }
        #[cfg(not(any(target_os = "macos", target_os = "linux")))]
        None
    }
}

impl Drop for ChildKillGuard {
    fn drop(&mut self) {
        self.kill();
    }
}

type CommitOpen = Box<dyn FnOnce(&Arc<Session>) -> Result<(), String> + Send>;

/// Everything a PTY needs from the host that is not the shell itself.
pub(super) struct Host {
    pub id: u32,
    pub owner: Arc<str>,
    pub hub: Hub,
    pub class: PresentationClass,
    /// Agent detector transitions.
    pub signal: Arc<dyn Fn(Transition) + Send + Sync>,
    pub title: Box<dyn Fn(String) + Send>,
    /// Bell and OSC notifications from programs that are not known agents.
    pub notify: Arc<dyn Fn(TerminalNotificationEvent) + Send + Sync>,
    pub pane_id: Option<u32>,
    pub link: Arc<AgentLink>,
    pub close_agent: Option<Arc<dyn Fn(bool) + Send + Sync>>,
    /// Install the live session and agent projection before reading any output.
    pub commit_open: Option<CommitOpen>,
    /// Runs on the waiter thread once the exit frame was delivered.
    pub reap: Box<dyn FnOnce() + Send>,
    /// The theme colour queries are answered from; unknown until pushed.
    pub colors: Option<TerminalColors>,
    #[cfg(feature = "native-vt")]
    pub native: Option<super::native::NativeModel>,
}

fn model_signal(transition: &Transition) -> (SignalKind, Option<&str>) {
    match transition {
        Transition::Started { agent } => (SignalKind::Started, Some(agent)),
        Transition::Idle => (SignalKind::Idle, None),
        Transition::Approval => (SignalKind::Approval, None),
        Transition::Working => (SignalKind::Working, None),
        Transition::Attention => (SignalKind::Attention, None),
        Transition::Finished => (SignalKind::Finished, None),
        Transition::CodexDone => (SignalKind::CodexDone, None),
        Transition::Error => (SignalKind::Error, None),
        Transition::Exited => (SignalKind::Exited, None),
    }
}

#[allow(clippy::too_many_arguments)]
pub fn spawn(
    id: u32,
    app: AppHandle,
    owner: Arc<str>,
    hub: Hub,
    class: PresentationClass,
    cols: u16,
    rows: u16,
    cwd: Option<String>,
    workspace: WorkspaceEnv,
    blocks: bool,
    shell: Option<String>,
    control: Option<crate::modules::control::ShellControlEnv>,
    colors: Option<TerminalColors>,
    pane_id: Option<u32>,
    tab_id: Option<u32>,
    native_vt: bool,
) -> Result<Arc<Session>, String> {
    #[cfg(feature = "native-vt")]
    let native = if native_vt {
        Some(init_native(|| {
            let mut native = NativeModel::new(cols, rows, colors, blocks)?;
            let app = app.clone();
            let owner = owner.clone();
            native.terminal.set_clipboard_writer(move |text| {
                super::native::write_clipboard(&app, &owner, text)
            });
            Ok(native)
        })?)
    } else {
        None
    };
    #[cfg(not(feature = "native-vt"))]
    if native_vt {
        return Err(native_init_error("support is unavailable in this build"));
    }
    let binding = if let Some((tab, leaf)) = tab_id.zip(pane_id) {
        crate::modules::workspace_state::terminal_agent(&app, tab, leaf)?
            .map(|agent| (agent, tab, leaf))
    } else {
        None
    };
    let resume = binding
        .as_ref()
        .map(|(agent, _, _)| crate::modules::orchestration::resume(&app, agent.clone()))
        .transpose()?;
    let detach = binding.clone();
    let emitter = app.clone();
    let registrar = app.clone();
    #[cfg(any(target_os = "macos", target_os = "linux"))]
    let local = workspace == WorkspaceEnv::Local;
    let link = AgentLink::with_discovery(
        &app.state::<crate::modules::state_stream::StateStream>()
            .found,
    );
    if let Some((key, _, _)) = &binding {
        if let Some((_, key)) = key.strip_prefix("found:").and_then(|s| s.split_once(':')) {
            link.display.lock().unwrap().key = Some(key.into());
        }
    }
    let signal_link = link.clone();
    let titles = app.clone();
    let notifier = app.clone();
    let closer = app.clone();
    let closed = AtomicBool::new(false);
    let close_agent = Arc::new(move |attach| {
        if !closed.swap(true, Ordering::AcqRel) {
            #[cfg(unix)]
            crate::modules::orchestration::door::close(&closer, id);
            agent_state::pty_closed(&closer, id, attach);
            if let Some((agent, _, _)) = &detach {
                crate::modules::orchestration::surface(&closer, agent, id, None);
            }
        }
    });
    spawn_with(
        Host {
            id,
            owner,
            hub,
            class,
            title: Box::new(move |title| {
                if title.is_empty() {
                    if let Some((tab, leaf)) = tab_id.zip(pane_id) {
                        crate::modules::workspace_state::forget_found_launch(&titles, tab, leaf);
                    }
                }
                agent_state::title(&titles, id, title)
            }),
            signal: Arc::new(move |transition| {
                #[cfg(unix)]
                if transition == Transition::Exited {
                    crate::modules::orchestration::door::close(&emitter, id);
                }
                let (kind, agent) = model_signal(&transition);
                agent_state::signal(&emitter, id, kind, agent, &signal_link);
                if !matches!(
                    transition,
                    Transition::Idle | Transition::CodexDone | Transition::Error
                ) {
                    let _ = emitter.emit(AGENT_EVENT, transition.into_signal(id));
                }
            }),
            notify: Arc::new(move |notification| {
                let _ = notifier.emit(NOTIFICATION_EVENT, notification);
            }),
            pane_id,
            link,
            close_agent: Some(close_agent),
            commit_open: Some(Box::new(move |session| {
                registrar
                    .state::<super::PtyState>()
                    .finish_open(id, session, || {
                        #[cfg(unix)]
                        if let Some(tab) = tab_id {
                            let _ = session.tab.set(tab);
                            #[cfg(any(target_os = "macos", target_os = "linux"))]
                            if let Some(leaf) = pane_id.filter(|_| local) {
                                let _ =
                                    session.cwd.set(super::cwd::Pane::new(&registrar, id, leaf));
                            }
                        }
                        agent_state::pty_opened(&registrar, id, &session.owner, pane_id, tab_id);
                        if let Some((agent, tab, leaf)) = &binding {
                            crate::modules::orchestration::surface(
                                &registrar,
                                agent,
                                id,
                                Some((*tab, *leaf)),
                            );
                        }
                    })
            })),
            reap: Box::new(move || {
                if let Some(state) = app.try_state::<super::PtyState>() {
                    if let Some(s) = state.take(id) {
                        drop_session(s);
                    }
                }
            }),
            colors,
            #[cfg(feature = "native-vt")]
            native,
        },
        PtySize {
            rows,
            cols,
            pixel_width: 0,
            pixel_height: 0,
        },
        move || match resume {
            Some((argv, dir)) => shell_init::agent_command(argv, dir, control, native_vt),
            None => {
                let mut cmd = shell_init::build_command(cwd, workspace, blocks, shell, control)?;
                shell_init::direct_images(&mut cmd, native_vt);
                Ok(cmd)
            }
        },
    )
}

#[cfg(feature = "native-vt")]
fn init_native(init: impl FnOnce() -> Result<NativeModel, String>) -> Result<NativeModel, String> {
    catch_native(init)
        .map_err(native_init_error)?
        .map_err(native_init_error)
}

fn native_init_error(error: impl std::fmt::Display) -> String {
    format!("{NATIVE_INIT_FAILURE} {error}")
}

pub(super) fn spawn_with(
    host: Host,
    size: PtySize,
    build_command: impl FnOnce() -> Result<CommandBuilder, String>,
) -> Result<Arc<Session>, String> {
    #[cfg(windows)]
    let _spawn_guard = lock_lifecycle(&CONPTY_LIFECYCLE_LOCK);

    let Host {
        id,
        owner,
        hub,
        class,
        signal,
        title,
        notify,
        pane_id,
        link,
        close_agent,
        commit_open,
        reap,
        colors,
        #[cfg(feature = "native-vt")]
        native,
    } = host;
    let pty_system = native_pty_system();
    let pair = pty_system.openpty(size).map_err(|e| e.to_string())?;

    let mut cmd = build_command()?;
    let shell_program = super::shell_init::launched_shell(&mut cmd);
    let mut agent_detect = AgentDetector::with_link(link.clone());
    if let Some(cwd) = cmd.get_cwd().and_then(|cwd| cwd.to_str()) {
        agent_detect.set_cwd(cwd);
    }
    let mut child = pair.slave.spawn_command(cmd).map_err(|e| e.to_string())?;
    drop(pair.slave);

    // Kill the child if any of the pipe setup below fails so the spawned shell
    // can't outlive an aborted pty_open.
    let mut guard = ChildKillGuard::new(child.clone_killer());
    let killer = child.clone_killer();
    #[cfg(windows)]
    let mut reader = pair.master.try_clone_reader().map_err(|e| e.to_string())?;
    #[cfg(unix)]
    let (mut reader, reader_control) =
        super::unix_reader::UnixPtyReader::new(pair.master.as_ref()).map_err(|e| e.to_string())?;
    let mut writer = pair.master.take_writer().map_err(|e| e.to_string())?;
    let shell_pid = child.process_id().unwrap_or(0);

    #[cfg(windows)]
    let job = match child.process_id() {
        Some(pid) => match crate::modules::proc::job::ProcessJob::create_for(pid) {
            Ok(j) => Some(j),
            Err(e) => {
                log::warn!("pty job-object setup failed for pid={pid}: {e}");
                None
            }
        },
        None => None,
    };

    let finished = Arc::new(AtomicBool::new(false));
    let output = Arc::new(OutputQueue::new(Some(hub.wake())));
    let killer = Arc::new(Mutex::new(killer));
    #[cfg(feature = "native-vt")]
    let native = native.map(|native| {
        output.enable_native();
        Arc::new(NativePane {
            id,
            model: parking_lot::FairMutex::new(Some(native)),
            output: output.clone(),
            killer: killer.clone(),
            #[cfg(unix)]
            reader_control: reader_control.clone(),
        })
    });
    let (input, mut input_rx) = mpsc::channel::<InputMessage>(INPUT_QUEUE);
    let color_state = Arc::new(ColorState::new(colors));

    hub.submit(Command::Register {
        id,
        label: owner.clone(),
        queue: output.clone(),
        class,
    });
    // Until the threads below exist, a failure must not leave the hub holding
    // a queue nobody will ever drain.
    let registration = Registration {
        hub: hub.clone(),
        id,
        armed: true,
    };

    let session = Arc::new(Session {
        #[cfg(unix)]
        tab: Default::default(),
        #[cfg(any(target_os = "macos", target_os = "linux"))]
        cwd: Default::default(),
        held: Mutex::default(),
        #[cfg(unix)]
        gate: Default::default(),
        #[cfg(unix)]
        reader_control: reader_control.clone(),
        #[cfg(windows)]
        _job: job,
        shell_pid,
        shell_program,
        pane_id,
        link,
        close_agent: close_agent.clone(),
        owner,
        killer,
        input: input.clone(),
        master: Arc::new(Mutex::new(Some(pair.master))),
        output: output.clone(),
        colors: color_state.clone(),
        #[cfg(feature = "native-vt")]
        native: native.clone(),
        finished: finished.clone(),
    });

    // The writer thread owns the PTY input: one ordered queue for keystrokes,
    // pastes and terminal replies, with no per-write task or lock.
    let spawn_error =
        |what: &str, e: std::io::Error| format!("could not start PTY {what} thread: {e}");
    #[cfg(feature = "native-vt")]
    let native_writer = native.clone();
    thread::Builder::new()
        .name("terax-pty-writer".into())
        .stack_size(WRITER_STACK)
        .spawn(move || {
            while let Some(message) = input_rx.blocking_recv() {
                message.deliver(
                    &mut writer,
                    #[cfg(feature = "native-vt")]
                    native_writer.as_deref(),
                );
            }
        })
        .map_err(|e| {
            guard.kill();
            spawn_error("writer", e)
        })?;

    let spawn_at = Instant::now();
    let output_r = output.clone();
    let weak = Arc::downgrade(&session);
    let codex = weak.clone();
    agent_detect.foreground_codex = Box::new(move || codex.upgrade()?.foreground_codex());
    let (start_reader, reader_start) = std::sync::mpsc::channel();
    let reader_thread = thread::Builder::new()
        .name("terax-pty-reader".into())
        .stack_size(READER_STACK)
        .spawn(move || {
            if reader_start.recv().is_err() {
                output_r.finish_reading();
                return;
            }
            agent_detect.start_bound(&|t| signal(t));
            #[cfg(any(target_os = "macos", target_os = "linux"))]
            let follow = weak.upgrade().is_some_and(|s| s.cwd.get().is_some());
            let mut buf = [0u8; READ_BUF];
            // Reused for every filtered read: no per-chunk allocation.
            let mut filtered: Vec<u8> = Vec::with_capacity(READ_BUF);
            let mut da_filter = DaFilter::with_colors(color_state);
            let mut first_byte = false;
            loop {
                #[cfg(any(target_os = "macos", target_os = "linux"))]
                let result = match reader.read_until(&mut buf, agent_detect.cwd.deadline) {
                    Ok(None) => {
                        agent_detect.follow_cwd(&weak, false);
                        continue;
                    }
                    Ok(Some(n)) => Ok(n),
                    Err(error) => Err(error),
                };
                #[cfg(not(any(target_os = "macos", target_os = "linux")))]
                let result = reader.read(&mut buf);
                match result {
                    Ok(0) => break,
                    Ok(n) => {
                        if output_r.is_closed() {
                            #[cfg(windows)]
                            continue;
                            #[cfg(not(windows))]
                            break;
                        }
                        if !first_byte {
                            first_byte = true;
                            log::debug!(
                                "pty first byte after {}ms",
                                spawn_at.elapsed().as_millis()
                            );
                        }
                        let read = &buf[..n];
                        agent_detect.process(read, |event| match event {
                            Signal::Title(text) => title(text),
                            Signal::Transition(t) => signal(t),
                            Signal::Notification(n) => notify(n.into_event(id)),
                        });
                        #[cfg(any(target_os = "macos", target_os = "linux"))]
                        if follow {
                            agent_detect.follow_cwd(&weak, true);
                        }
                        #[cfg(feature = "native-vt")]
                        if let Some(native) = &native {
                            // At most one APC completion per lock acquisition. The
                            // fair lock admits queued keys before the next decode.
                            let mut remaining = read;
                            while !remaining.is_empty() {
                                let Ok(consumed) = native.run("parse output", |model| {
                                    let (n, replies) = model.feed_step(remaining, &output_r);
                                    queue_reply(&input, replies);
                                    Ok(n)
                                }) else {
                                    break;
                                };
                                remaining = &remaining[consumed..];
                            }
                            continue;
                        }
                        let chunk: &[u8] = if da_filter.passes_through(read) {
                            read
                        } else {
                            filtered.clear();
                            da_filter.process(read, &mut filtered, |reply| {
                                // Replies share the ordered input queue; a full
                                // queue drops one rather than stalling output.
                                queue_reply(&input, reply.to_vec());
                            });
                            &filtered
                        };
                        if chunk.is_empty() {
                            continue;
                        }
                        if !output_r.push(chunk) {
                            #[cfg(windows)]
                            continue;
                            #[cfg(not(windows))]
                            break;
                        }
                    }
                    Err(e) => {
                        #[cfg(unix)]
                        {
                            output_r.fail_reading();
                            log::error!("pty reader failed: {e}");
                        }
                        #[cfg(windows)]
                        log::debug!("pty reader ended: {e}");
                        break;
                    }
                }
            }
            agent_detect.finish(|event| {
                if let Signal::Transition(t) = event {
                    signal(t);
                }
            });
            output_r.finish_reading();
        })
        .map_err(|e| {
            guard.kill();
            spawn_error("reader", e)
        })?;

    let output_e = output;
    let finished_w = finished;
    #[cfg(windows)]
    let master_e = session.master.clone();
    thread::Builder::new()
        .name("terax-pty-waiter".into())
        .stack_size(WAITER_STACK)
        .spawn(move || {
            let code = match child.wait() {
                Ok(status) => status.exit_code() as i32,
                Err(e) => {
                    log::warn!("pty child wait failed: {e}");
                    -1
                }
            };
            // Arm before ConPTY close and the join: both can depend on credit.
            output_e.begin_exit(EXIT_ACK_TIMEOUT);
            #[cfg(unix)]
            reader_control.finish();
            #[cfg(windows)]
            {
                // Closing ConPTY can emit a final frame. Keep the reader alive until EOF.
                let master = master_e.lock().unwrap().take();
                close_pseudoconsole(&output_e, &CONPTY_LIFECYCLE_LOCK, move || drop(master));
            }
            if let Err(e) = reader_thread.join() {
                log::error!("pty reader thread panicked: {e:?}");
                output_e.fail_reading();
                output_e.finish_reading();
            }
            if let Some(close) = close_agent {
                close(false);
            }
            // The hub sends the exit frame once the reader drained and every
            // data frame was acknowledged (or the drain deadline passed).
            output_e.set_exit_code(code);
            output_e.wait_finished();
            finished_w.store(true, Ordering::Release);
            reap();
        })
        .map_err(|e| {
            guard.kill();
            spawn_error("waiter", e)
        })?;

    if let Some(commit) = commit_open {
        if let Err(error) = commit(&session) {
            session.close_output();
            drop(guard);
            return Err(error);
        }
    }
    registration.disarm();
    guard.disarm();
    let _ = start_reader.send(());
    Ok(session)
}

/// Unregisters a PTY from the hub unless the spawn completed.
struct Registration {
    hub: Hub,
    id: u32,
    armed: bool,
}

impl Registration {
    fn disarm(mut self) {
        self.armed = false;
    }
}

impl Drop for Registration {
    fn drop(&mut self) {
        if self.armed {
            self.hub.submit(Command::Unregister { id: self.id });
        }
    }
}

#[cfg(test)]
#[path = "tests/cancellable_input.rs"]
mod cancellable_input_tests;

#[cfg(all(test, unix))]
#[path = "tests/session.rs"]
mod tests;

#[test]
fn conpty_skips_the_initial_pixel_fit_but_applies_a_split() {
    #[cfg(windows)]
    let _guard = lock_lifecycle(&CONPTY_LIFECYCLE_LOCK);
    let initial = PtySize::default();
    let pair = native_pty_system().openpty(initial).unwrap();
    let master = pair.master.as_ref();
    // A changed pixel size in portable-pty tells us a resize reached the master.
    let fit = PtySize {
        pixel_width: 720,
        pixel_height: 432,
        ..initial
    };
    resize_conpty(master, fit).unwrap();
    assert_eq!(master.get_size().unwrap(), initial);
    let split = PtySize {
        cols: 40,
        pixel_width: 360,
        ..fit
    };
    resize_conpty(master, split).unwrap();
    assert_eq!(master.get_size().unwrap(), split);
}

#[cfg(all(test, unix))]
#[test]
fn keystrokes_invalidate_a_submitted_prompt() {
    let mut g = PromptGate::default();
    assert!(!g.ready());
    g.input(true);
    g.submitted();
    assert!(g.ready());
    g.input(false);
    assert!(!g.ready());
    g.submitted();
    assert!(!g.ready());
    g.input(true);
    g.input(false);
    g.submitted();
    assert!(!g.ready());
}

/// A key that is let go, or a modifier alone, as programs may ask to hear it.
fn quiet_key(bytes: &[u8]) -> bool {
    let Some(body) = bytes.strip_prefix(b"\x1b[") else {
        return false;
    };
    let Some((end, fields)) = body.split_last() else {
        return false;
    };
    if !matches!(end, b'u' | b'~' | b'A'..=b'S') || fields.contains(&0x1b) {
        return false;
    }
    let key = fields.split(|b| *b == b';').next().unwrap_or_default();
    let modifier = std::str::from_utf8(key)
        .ok()
        .and_then(|key| key.parse::<u32>().ok())
        .is_some_and(|key| *end == b'u' && matches!(key, 57358..=57360 | 57441..=57454));
    modifier || fields.ends_with(b":3")
}

fn mouse_report(bytes: &[u8]) -> bool {
    let Some(body) = bytes.strip_prefix(b"\x1b[<") else {
        return false;
    };
    let Some((b'M' | b'm', coords)) = body.split_last() else {
        return false;
    };
    let mut fields = coords.split(|b| *b == b';');
    (0..3).all(|_| {
        fields
            .next()
            .is_some_and(|s| !s.is_empty() && s.iter().all(u8::is_ascii_digit))
    }) && fields.next().is_none()
}

#[cfg(all(test, unix, feature = "native-vt"))]
#[test]
fn scrolling_and_focus_preserve_submission_but_pastes_and_history_do_not() {
    use super::native_input::NativeInput::*;
    let mut g = PromptGate::default();
    g.input(true);
    g.observe(&InputPayload::Native(Mouse {
        button: 64,
        col: 1,
        row: 1,
        release: false,
        modifiers: 0,
        times: 1,
    }));
    g.submitted();
    for e in [
        Arrows { up: true, times: 3 },
        Focus { focused: false },
        Key {
            key: 74,
            action: 1,
            mods: 0,
            utf8: None,
            unshifted_codepoint: None,
            fallback: None,
        },
    ] {
        g.observe(&InputPayload::Native(e));
    }
    for bytes in [
        b"\x1b[I".as_slice(),
        b"\x1b[O",
        b"\x1b[<64;1;2M",
        b"\x1b[<0;2;3m",
        b"\x1b[6~",
    ] {
        g.observe(&InputPayload::Bytes(bytes.to_vec()));
    }
    assert!(g.ready());
    for key in [51, 52, 56, 57, 59, 60, 61, 62] {
        let press = |text| {
            InputPayload::Native(Key {
                key,
                action: 1,
                mods: 1,
                utf8: text,
                unshifted_codepoint: None,
                fallback: None,
            })
        };
        g.observe(&press(None));
        assert!(g.ready());
        g.observe(&press(Some("x".into())));
        assert!(!g.ready());
        g.input(true);
        g.submitted();
    }
    for bytes in [b"\x1b[<64;1;2Mtyped".as_slice(), b"\x1b[A", b" "] {
        g.observe(&InputPayload::Bytes(bytes.to_vec()));
        assert!(!g.ready());
        g.input(true);
        g.submitted();
    }
    g.observe(&InputPayload::Native(Paste {
        text: "draft".into(),
    }));
    assert!(!g.ready());
}

/// Whether the person typed this, and if so whether it was Enter. Focus, the
/// mouse, scrolling and lone modifier keys are not typing.
fn typed(payload: &InputPayload) -> Option<bool> {
    match payload {
        // Terminal replies bypass user input via queue_reply.
        InputPayload::Bytes(bytes) => {
            if !matches!(
                bytes.as_slice(),
                b"\x1b[I" | b"\x1b[O" | b"\x1b[5~" | b"\x1b[6~"
            ) && !mouse_report(bytes)
                && !quiet_key(bytes)
            {
                return Some(bytes == b"\r");
            }
        }
        #[cfg(feature = "native-vt")]
        InputPayload::Native(input) => {
            use super::native_input::NativeInput::*;
            match input {
                // Arrows is wheel emulation. Actual history keys arrive as Key.
                Focus { .. }
                | Mouse { .. }
                | Arrows { .. }
                | Key { action: 0, .. }
                | Key {
                    key: 73 | 74 | 118 | 119,
                    ..
                } => {}
                Key {
                    key: 51 | 52 | 56 | 57 | 59..=62,
                    utf8,
                    fallback,
                    ..
                } if utf8.as_deref().unwrap_or_default().is_empty()
                    && fallback.as_deref().unwrap_or_default().is_empty() => {}
                Submit { .. }
                | Key {
                    key: 58 | 97,
                    mods: 0,
                    ..
                } => return Some(true),
                Key { fallback, utf8, .. } => {
                    return Some(fallback.as_deref() == Some("\r") || utf8.as_deref() == Some("\r"))
                }
                Paste { .. } => return Some(false),
            }
        }
    }
    None
}

#[cfg(unix)]
#[derive(Default)]
struct PromptGate {
    enter: bool,
    clean: bool,
}
#[cfg(unix)]
impl PromptGate {
    #[cfg(test)]
    fn observe(&mut self, payload: &InputPayload) {
        if let Some(enter) = typed(payload) {
            self.input(enter);
        }
    }

    fn input(&mut self, enter: bool) {
        self.enter = enter;
        self.clean = false;
    }
    fn submitted(&mut self) {
        self.clean = std::mem::take(&mut self.enter);
    }
    fn ready(&self) -> bool {
        self.clean
    }
}
#[cfg(unix)]
impl Session {
    pub(super) fn prompt_clean(&self) -> bool {
        self.gate.lock().unwrap().ready()
    }
    pub(super) fn submitted(&self) {
        self.gate.lock().unwrap().submitted();
    }
    pub(super) fn paste(&self, pid: u32, text: &str) -> bool {
        let mut gate = self.gate.lock().unwrap();
        if !gate.ready()
            || self.finished.load(Ordering::Acquire)
            || self
                .master
                .lock()
                .unwrap()
                .as_ref()
                .and_then(|m| m.process_group_leader())
                != Some(pid as i32)
        {
            return false;
        }
        if self
            .input
            .try_send(InputMessage {
                payload: InputPayload::Bytes(format!("\x1b[200~{text}\x1b[201~\r").into_bytes()),
                cancel: None,
                done: None,
            })
            .is_err()
        {
            return false;
        }
        gate.input(true);
        true
    }
}
