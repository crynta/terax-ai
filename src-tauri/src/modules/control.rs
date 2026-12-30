use std::collections::{HashMap, HashSet, VecDeque};
use std::io::{BufRead, BufReader, Read, Write};
use std::net::TcpListener;
#[cfg(test)]
use std::net::TcpStream;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::mpsc::{self, SyncSender};
use std::sync::{Arc, Condvar, Mutex, OnceLock};
use std::thread;
use std::time::{Duration, Instant, SystemTime};
use terax_control_protocol::channel::Channel;

use serde_json::{json, Value};
use tauri::{Emitter, Manager};
use terax_control_protocol::{
    ControlDescriptor, ControlRequest, ControlResponse, FrontendRequest, FrontendResponse,
    OpenParams, MAX_MESSAGE_BYTES, METHODS, METHOD_CAPABILITIES, METHOD_HOOK, METHOD_IDENTIFY,
    METHOD_OPEN, METHOD_PING, PROTOCOL_VERSION, SERVER_RESPONSE_ID,
};

use crate::modules::agent_events::{self, AgentHost, HookState, TauriAgentHost};
use crate::modules::{fs, workspace};

const CONTROL_EVENT: &str = "terax:control-request";
const FRONTEND_TIMEOUT: Duration = Duration::from_secs(5);
const IO_TIMEOUT: Duration = Duration::from_secs(7);
const MAX_PENDING_REQUESTS: usize = 32;
const MAX_CONNECTIONS: usize = 32;
const LISTENER_STACK_BYTES: usize = 256 * 1024;
const REQUEST_STACK_BYTES: usize = 512 * 1024;
const STALE_LAUNCHER_MAX_AGE: Duration = Duration::from_secs(7 * 24 * 60 * 60);

#[derive(Clone)]
struct RuntimeInfo {
    mcp_token: String,
    instance: Option<PathBuf>,
    address: String,
    token: String,
    descriptor_path: PathBuf,
    cli_path: Option<PathBuf>,
    launcher_dir: Option<PathBuf>,
}

impl RuntimeInfo {
    /// The CLI at the path that every start of this build shares. An agent
    /// that outlives this Terax still finds it there, and through it the next.
    fn lasting_cli(&self) -> Option<PathBuf> {
        let path = self.instance.as_ref()?.with_file_name("terax");
        is_cli_candidate(&path).then_some(path)
    }
}

const RECENT_HOOK_IDS: usize = 4096;

struct PaneCredential {
    token: String,
    pty_id: u32,
    seen: HashSet<String>,
    order: VecDeque<String>,
}

enum LaunchReceipt {
    Pending {
        owner: thread::ThreadId,
        waiters: Vec<SyncSender<bool>>,
    },
    Accepted(Instant),
}

struct ControlCore {
    runtime: OnceLock<RuntimeInfo>,
    launch: OnceLock<(PathBuf, String)>,
    launches: Mutex<HashMap<String, LaunchReceipt>>,
    frontend_ready: AtomicBool,
    shutting_down: AtomicBool,
    active_connections: AtomicUsize,
    pending: Mutex<HashMap<String, SyncSender<FrontendResponse>>>,
    hooks: HookState,
    panes: Mutex<HashMap<u32, Vec<PaneCredential>>>,
    starting: Mutex<HashSet<String>>,
    started: Condvar,
}

#[derive(Clone)]
pub struct ControlState(Arc<ControlCore>);

impl Default for ControlState {
    fn default() -> Self {
        Self(Arc::new(ControlCore {
            runtime: OnceLock::new(),
            launch: OnceLock::new(),
            launches: Mutex::default(),
            frontend_ready: AtomicBool::new(false),
            shutting_down: AtomicBool::new(false),
            active_connections: AtomicUsize::new(0),
            pending: Mutex::new(HashMap::new()),
            hooks: HookState::default(),
            panes: Mutex::new(HashMap::new()),
            starting: Mutex::new(HashSet::new()),
            started: Condvar::new(),
        }))
    }
}

#[derive(Clone)]
pub struct ShellControlEnv {
    pub address: String,
    pub token: String,
    pub pane_id: u32,
    pub cli_path: Option<String>,
    pub cli_bin_dir: Option<PathBuf>,
}

pub struct PendingShell {
    state: ControlState,
    token: String,
}

impl Drop for PendingShell {
    fn drop(&mut self) {
        self.state
            .0
            .starting
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .remove(&self.token);
        self.state.0.started.notify_all();
    }
}

impl ControlState {
    #[cfg(unix)]
    pub(super) fn worker_endpoint(&self) -> Option<(String, PathBuf)> {
        let r = self.0.runtime.get()?;
        Some((
            r.address.clone(),
            r.lasting_cli().or_else(|| r.cli_path.clone())?,
        ))
    }

    pub fn shell_env(&self, pane_id: u32) -> Option<ShellControlEnv> {
        if self.0.shutting_down.load(Ordering::Acquire) {
            return None;
        }
        let runtime = self.0.runtime.get()?;
        if self.0.shutting_down.load(Ordering::Acquire) {
            return None;
        }
        Some(ShellControlEnv {
            address: runtime.address.clone(),
            token: generate_token().ok()?,
            pane_id,
            cli_path: runtime
                .lasting_cli()
                .or_else(|| {
                    let dir = runtime.launcher_dir.as_ref().filter(|_| cfg!(unix))?;
                    Some(dir.join("terax"))
                })
                .or_else(|| runtime.cli_path.clone())
                .map(fs::to_canon),
            cli_bin_dir: runtime.launcher_dir.clone(),
        })
    }

    pub fn pending_shell(&self, env: &ShellControlEnv) -> PendingShell {
        self.0
            .starting
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .insert(env.token.clone());
        PendingShell {
            state: self.clone(),
            token: env.token.clone(),
        }
    }

    pub fn activate_shell(&self, env: &ShellControlEnv, pty_id: u32, host: &dyn AgentHost) {
        let mut panes = self.0.panes.lock().unwrap_or_else(|e| e.into_inner());
        if self.0.shutting_down.load(Ordering::Acquire) {
            return;
        }
        // Pending spawns have no registered credential yet. Prune closed and
        // superseded generations when another terminal becomes live.
        panes.retain(|pane, credentials| {
            credentials.retain(|credential| host.pane(*pane, Some(credential.pty_id)).is_some());
            !credentials.is_empty()
        });
        if host.pane(env.pane_id, Some(pty_id)).is_some() {
            let credentials = panes.entry(env.pane_id).or_default();
            credentials.retain(|credential| credential.pty_id != pty_id);
            credentials.push(PaneCredential {
                token: env.token.clone(),
                pty_id,
                seen: HashSet::new(),
                order: VecDeque::new(),
            });
        }
    }

    pub fn hooks(&self) -> &HookState {
        &self.0.hooks
    }

    fn launch_once(&self, id: &str, activate: impl FnOnce() -> bool) -> bool {
        use LaunchReceipt::{Accepted, Pending};

        let mut launches = self.0.launches.lock().unwrap();
        // Keep successful receipts beyond the three-second retry window.
        launches.retain(
            |_, receipt| !matches!(receipt, Accepted(at) if at.elapsed() >= Duration::from_secs(6)),
        );
        match launches.get_mut(id) {
            Some(Accepted(_)) => return true,
            Some(Pending { owner, waiters }) => {
                if *owner == thread::current().id() || waiters.len() >= MAX_CONNECTIONS {
                    return false;
                }
                let (tx, rx) = mpsc::sync_channel(1);
                waiters.push(tx);
                drop(launches);
                // Leave time for the reply before the launcher's two-second read timeout.
                return rx
                    .recv_timeout(Duration::from_millis(1500))
                    .unwrap_or(false);
            }
            None => {}
        }
        if launches.len() >= 256 {
            return false;
        }
        launches.insert(
            id.to_owned(),
            Pending {
                owner: thread::current().id(),
                waiters: Vec::new(),
            },
        );
        drop(launches);

        // Finish the receipt before propagating a panic from the workspace.
        let result = std::panic::catch_unwind(std::panic::AssertUnwindSafe(activate));
        let accepted = matches!(result, Ok(true));
        let mut launches = self.0.launches.lock().unwrap_or_else(|e| e.into_inner());
        if let Some(Pending { waiters, .. }) = launches.remove(id) {
            for waiter in waiters {
                let _ = waiter.try_send(accepted);
            }
        }
        if accepted {
            launches.insert(id.to_owned(), Accepted(Instant::now()));
        }
        drop(launches);
        if let Err(payload) = result {
            std::panic::resume_unwind(payload);
        }
        accepted
    }

    fn launch_reply(&self, request: &ControlRequest) -> Option<&[u8]> {
        let (_, ticket) = self.0.launch.get()?;
        let (client, server) = ticket.as_bytes().split_at(32);
        (request.protocol == PROTOCOL_VERSION
            && valid_request_id(&request.id)
            && !self.0.shutting_down.load(Ordering::Acquire)
            && constant_time_eq(request.token.as_bytes(), client))
        .then_some(server)
    }

    pub fn shutdown(&self) {
        self.0.shutting_down.store(true, Ordering::Release);
        if let Some((path, token)) = self.0.launch.get() {
            remove_own_descriptor(path, token);
        }
        self.0.frontend_ready.store(false, Ordering::Release);
        self.0.hooks.broker.reset_all();
        self.0
            .panes
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .clear();
        self.0
            .starting
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .clear();
        self.0.started.notify_all();
        if let Some(runtime) = self.0.runtime.get() {
            #[cfg(any(target_os = "macos", target_os = "linux"))]
            if let Ok(address) = runtime.address.parse::<std::net::SocketAddr>() {
                let path = terax_control_protocol::channel::unix::path(address.port());
                // Wake accept; shutdown is checked before interpreting any data.
                let _ = terax_control_protocol::channel::unix::connect(
                    &path,
                    Duration::from_millis(100),
                );
            }

            remove_own_descriptor(&runtime.descriptor_path, &runtime.token);
            if let Some(path) = &runtime.instance {
                remove_own_descriptor(path, &runtime.mcp_token);
            }
            if let Some(dir) = &runtime.launcher_dir {
                remove_launcher_dir(dir);
            }
        }
    }

    fn release_connection(&self) {
        self.0.active_connections.fetch_sub(1, Ordering::AcqRel);
    }
}

pub fn start(app: tauri::AppHandle, state: ControlState) -> Result<(), String> {
    if state.0.runtime.get().is_some() {
        return Err("control server already initialized".to_string());
    }
    let listener = TcpListener::bind(("127.0.0.1", 0))
        .map_err(|error| format!("bind local control socket: {error}"))?;
    let address = listener
        .local_addr()
        .map_err(|error| format!("read local control address: {error}"))?
        .to_string();
    #[cfg(any(target_os = "macos", target_os = "linux"))]
    let local = if terax_control_protocol::channel::unix::supported() {
        Some(
            terax_control_protocol::channel::unix::Listener::bind(
                listener.local_addr().map_err(|e| e.to_string())?.port(),
            )
            .map_err(|e| e.to_string())?,
        )
    } else {
        log::warn!("OS peer lifetime verification unavailable; control uses legacy TCP rights");
        None
    };
    let token = generate_token()?;
    let mcp_token = generate_token()?;
    let descriptor_path = descriptor_path()?;
    sweep_stale_launcher_dirs(&descriptor_path);
    let cli_path = find_bundled_cli();
    let launcher_dir = cli_path.as_deref().and_then(|cli_path| {
        match prepare_cli_launcher(&descriptor_path, cli_path) {
            Ok(dir) => Some(dir),
            Err(error) => {
                log::warn!("could not prepare terax CLI launcher: {error}");
                None
            }
        }
    });

    let descriptor = ControlDescriptor {
        protocol: PROTOCOL_VERSION,
        address: address.clone(),
        token: token.clone(),
        pid: std::process::id(),
        app_version: env!("CARGO_PKG_VERSION").to_string(),
    };
    if let Err(error) = write_descriptor(&descriptor_path, &descriptor) {
        if let Some(dir) = &launcher_dir {
            remove_launcher_dir(dir);
        }
        return Err(error);
    }

    if let Some(dir) = &launcher_dir {
        let mut endpoint = descriptor.clone();
        endpoint.token = mcp_token.clone();
        if let Err(e) = write_descriptor(&dir.join("mcp.json"), &endpoint) {
            remove_own_descriptor(&descriptor_path, &token);
            remove_launcher_dir(dir);
            return Err(e);
        }
    }
    let instance = if cfg!(unix) {
        let mut endpoint = descriptor.clone();
        endpoint.token = mcp_token.clone();
        let publish = || -> Result<PathBuf, String> {
            let dir = bridge_dir(&app)?;
            std::fs::create_dir_all(&dir).map_err(|e| e.to_string())?;
            #[cfg(unix)]
            {
                use std::os::unix::fs::PermissionsExt;
                std::fs::set_permissions(&dir, std::fs::Permissions::from_mode(0o700))
                    .map_err(|e| e.to_string())?;
            }
            sweep_stale_endpoints(&dir);
            // Before any setup too: a session may start now, get its hooks
            // later and still be there after this Terax has closed.
            if let Err(e) = install_bridge(&dir) {
                log::warn!("Could not place the Terax CLI: {e}");
            }
            let path = dir.join(format!("{}.json", std::process::id()));
            write_descriptor(&path, &endpoint)?;
            Ok(path)
        };
        publish()
            .map_err(|e| log::warn!("Agent setup unavailable: {e}"))
            .ok()
    } else {
        None
    };
    if let Err(runtime) = state.0.runtime.set(RuntimeInfo {
        instance,
        mcp_token,
        address,
        token,
        descriptor_path,
        cli_path: cli_path.clone(),
        launcher_dir,
    }) {
        remove_own_descriptor(&runtime.descriptor_path, &runtime.token);
        if let Some(dir) = &runtime.launcher_dir {
            remove_launcher_dir(dir);
        }
        return Err("control server already initialized".to_string());
    }

    if cli_path.is_none() {
        log::warn!("bundled terax-cli executable not found; shell alias disabled");
    }

    #[cfg(unix)]
    if let Ok(dir) = app.path().app_data_dir() {
        let workers = dir.join("claude-workers");
        if workers.is_dir() {
            if let Err(e) =
                super::orchestration::claude::publish_endpoint(&workers, &descriptor.address)
            {
                log::warn!("Could not refresh Claude worker endpoint: {e}");
            }
        }
    }
    #[cfg(any(target_os = "macos", target_os = "linux"))]
    if let Some(local) = local {
        let app = app.clone();
        let listener_state = state.clone();
        if let Err(error) = thread::Builder::new()
            .name("terax-local-control".into())
            .stack_size(LISTENER_STACK_BYTES)
            .spawn(move || {
                let state = listener_state;
                for incoming in local.incoming() {
                    if state.0.shutting_down.load(Ordering::Acquire) {
                        break;
                    }
                    let Ok(stream) = incoming else { continue };
                    let Ok(stream) = terax_control_protocol::channel::unix::Socket::accept(stream)
                    else {
                        continue;
                    };
                    if state.0.active_connections.fetch_add(1, Ordering::AcqRel) >= MAX_CONNECTIONS
                    {
                        state.release_connection();
                        continue;
                    }
                    let app = app.clone();
                    let request_state = state.clone();
                    if thread::Builder::new()
                        .name("terax-local-request".into())
                        .stack_size(REQUEST_STACK_BYTES)
                        .spawn(move || {
                            let _guard = ConnectionGuard(request_state.clone());
                            handle_connection(stream, &app, &request_state);
                        })
                        .is_err()
                    {
                        state.release_connection();
                    }
                }
            })
        {
            state.shutdown();
            return Err(format!("spawn local control listener: {error}"));
        }
    }
    let listener_state = state.clone();
    let launch_path = app
        .path()
        .app_data_dir()
        .map_err(|e| e.to_string())?
        .join(crate::instance::ENDPOINT);
    if let Err(error) = thread::Builder::new()
        .name("terax-control-listener".into())
        .stack_size(LISTENER_STACK_BYTES)
        .spawn(move || accept_loop(listener, app, listener_state))
    {
        state.shutdown();
        return Err(format!("spawn control listener: {error}"));
    }
    if !crate::instance::owns_folder() {
        return Ok(());
    }
    // The global CLI descriptor can belong to a different profile. Neither
    // CLI nor pane credentials grant the right to open a new workspace.
    let mut launch = descriptor;
    launch.token = generate_token()?;
    let _ = state
        .0
        .launch
        .set((launch_path.clone(), launch.token.clone()));
    write_descriptor(&launch_path, &launch)?;
    Ok(())
}

fn accept_loop(listener: TcpListener, app: tauri::AppHandle, state: ControlState) {
    for incoming in listener.incoming() {
        if state.0.shutting_down.load(Ordering::Acquire) {
            break;
        }
        let stream = match incoming {
            Ok(stream) => stream,
            Err(error) => {
                if !state.0.shutting_down.load(Ordering::Acquire) {
                    log::warn!("control socket accept failed: {error}");
                }
                continue;
            }
        };

        if state.0.active_connections.fetch_add(1, Ordering::AcqRel) >= MAX_CONNECTIONS {
            state.release_connection();
            let mut stream = stream;
            let response = ControlResponse::failure(
                SERVER_RESPONSE_ID,
                "server_busy",
                "too many concurrent control requests",
            );
            let _ = write_response(&mut stream, &response);
            continue;
        }

        let app = app.clone();
        let request_state = state.clone();
        if let Err(error) = thread::Builder::new()
            .name("terax-control-request".into())
            .stack_size(REQUEST_STACK_BYTES)
            .spawn(move || {
                let _guard = ConnectionGuard(request_state.clone());
                handle_connection(stream, &app, &request_state);
            })
        {
            state.release_connection();
            log::warn!("could not spawn control request thread: {error}");
        }
    }
}

struct ConnectionGuard(ControlState);

impl Drop for ConnectionGuard {
    fn drop(&mut self) {
        self.0.release_connection();
    }
}

fn handle_connection(mut stream: impl Channel, app: &tauri::AppHandle, state: &ControlState) {
    #[cfg(unix)]
    let mut receipt = None;
    let _written = serve_connection(
        &mut stream,
        state,
        &TauriAgentHost(app),
        |request, _stream| {
            if request.method == crate::instance::METHOD {
                if let Some(target) = state
                    .launch_reply(&request)
                    .filter(|_| _stream.verify(&request).is_ok())
                    .and_then(|reply| crate::instance::receive(_stream, reply).ok())
                    .filter(|_| !state.0.shutting_down.load(Ordering::Acquire))
                {
                    if state.launch_once(&request.id, || crate::instance::activate(app, target)) {
                        return ControlResponse::success(request.id, Value::Null);
                    }
                }
                return ControlResponse::failure(request.id, "unavailable", "Launch unavailable");
            }
            #[cfg(unix)]
            if request.method == "agent_mcp"
                && request.protocol == PROTOCOL_VERSION
                && valid_request_id(&request.id)
            {
                let from_daemon = request.params["meta"]["threadId"].is_string();
                if request.params["tool"] == "models"
                    || (from_daemon || request.params["background"] == true)
                        && request.params["worker"].is_null()
                {
                    if state.0.shutting_down.load(Ordering::Acquire)
                        || !state.0.runtime.get().is_some_and(|rt| {
                            constant_time_eq(rt.mcp_token.as_bytes(), request.token.as_bytes())
                        })
                    {
                        return ControlResponse::failure(
                            request.id,
                            "caller_unknown",
                            "Unverified MCP launcher",
                        );
                    }
                    if _stream.verify(&request).is_err() {
                        return ControlResponse::failure(
                            request.id,
                            "caller_unknown",
                            "Unverified control ancestry",
                        );
                    }
                    if request.params["tool"] == "models" {
                        return super::orchestration::door::models(app, request.id);
                    }
                }
                let pty = if !from_daemon
                    && request.params["background"] != true
                    && request.caller.pane_id.is_some()
                {
                    match authenticate(&request, state, &TauriAgentHost(app)) {
                        Ok(Some(id)) => Some(id),
                        _ => {
                            return ControlResponse::failure(
                                request.id,
                                "caller_unknown",
                                "Unverified pane",
                            )
                        }
                    }
                } else {
                    None
                };
                if request.params["tool"] == "locate"
                    && from_daemon
                    && request.params["worker"].is_null()
                {
                    return super::orchestration::door::locate(app, request);
                }
                if request.params["tool"] == "pane_models" && pty.is_some() {
                    if _stream.verify(&request).is_err() {
                        return ControlResponse::failure(
                            request.id,
                            "caller_unknown",
                            "Unverified control ancestry",
                        );
                    }
                    return super::orchestration::door::models(app, request.id);
                }
                return super::orchestration::door::serve(app, request, pty, _stream, &mut receipt);
            }
            #[cfg(unix)]
            if request.method == "worker_hook"
                && request.protocol == PROTOCOL_VERSION
                && valid_request_id(&request.id)
            {
                return super::orchestration::claude::hook(app, request, _stream);
            }
            route_request(request, app, state, _stream)
        },
    );
    #[cfg(unix)]
    if let Some(receipt) = receipt {
        let delivered = _written && receipt.needs_confirmation() && output_confirmed(&mut stream);
        match receipt.finish(app, delivered) {
            Ok(()) if delivered => {
                let _ = stream.write_all(b"1");
            }
            Err(e) => log::warn!("Could not settle MCP delivery ({:?})", e.code),
            _ => {}
        }
    }
}

// Only this request's verified bridge can confirm its own flushed stdout.
// A legacy bridge closes here, leaving the result available for another read.
#[cfg(unix)]
fn output_confirmed(stream: &mut dyn Channel) -> bool {
    let mut byte = [0];
    stream.read_timeout(Some(Duration::from_secs(2))).is_ok()
        && stream.read_exact(&mut byte).is_ok()
        && byte == *b"1"
}

/// Reads one request and answers it. Hooks are served here, off the UI path,
/// because they may hold the connection while a decision is pending.
fn serve_connection(
    stream: &mut dyn Channel,
    state: &ControlState,
    host: &dyn AgentHost,
    route: impl FnOnce(ControlRequest, &mut dyn Channel) -> ControlResponse,
) -> bool {
    let _ = stream.read_timeout(Some(IO_TIMEOUT));
    let _ = stream.write_timeout(Some(IO_TIMEOUT));

    let request = match read_request(&mut BufReader::new(&mut *stream)) {
        Ok(request) => request,
        Err(error) => {
            let _ = write_response(
                stream,
                &ControlResponse::failure(error.response_id, error.code, error.message),
            );
            return false;
        }
    };
    if stream.peer_identity(&request).is_err() {
        let _ = write_response(
            stream,
            &ControlResponse::failure(request.id, "caller_unknown", "Unverified control peer"),
        );
        return false;
    }
    let response = if request.method == METHOD_HOOK && request.caller.pane_id.is_none() {
        outlived_hook(&request, state, host, stream)
    } else if request.method == METHOD_HOOK {
        match authenticate(&request, state, host) {
            Ok(Some(pty_id)) if stream.verify(&request).is_ok() => {
                match host.background_hook(&request, stream) {
                    None => {
                        agent_events::handle_bound(stream, &request, state.hooks(), host, pty_id)
                    }
                    Some(answer) => background_answer(answer, &request, state, host, stream),
                }
            }
            Ok(Some(_)) => ControlResponse::failure(
                request.id,
                "caller_unknown",
                "Control peer ended or changed",
            ),
            Ok(None) => unreachable!("hook authentication requires a pane credential"),
            Err(response) => response,
        }
    } else {
        route(request, stream)
    };
    write_response(stream, &response).is_ok()
}

/// A background session is not in the pane it was started from, but it may be
/// attached to one.
fn background_answer(
    answer: ControlResponse,
    request: &ControlRequest,
    state: &ControlState,
    host: &dyn AgentHost,
    stream: &dyn Channel,
) -> ControlResponse {
    match host.attached(request, stream).filter(|_| answer.ok) {
        Some(pane) => agent_events::handle_attached(stream, request, state.hooks(), host, pane),
        None => answer,
    }
}

/// A hook of a session that went on after its Terax, or its pane, had closed.
/// The bridge token says that the same person runs this build. It names no
/// pane, so what the hook may do rests on the verified process alone.
fn outlived_hook(
    request: &ControlRequest,
    state: &ControlState,
    host: &dyn AgentHost,
    stream: &dyn Channel,
) -> ControlResponse {
    let known =
        valid_request_id(&request.id)
            && request.protocol == PROTOCOL_VERSION
            && !state.0.shutting_down.load(Ordering::Acquire)
            && state.0.runtime.get().is_some_and(|rt| {
                constant_time_eq(rt.mcp_token.as_bytes(), request.token.as_bytes())
            });
    if !known || stream.verify(request).is_err() {
        return ControlResponse::failure(
            request.id.clone(),
            "unauthorized",
            "invalid or expired control credential",
        );
    }
    let answer = host
        .background_hook(request, stream)
        .unwrap_or_else(|| agent_events::handle_unplaced(request, state.hooks(), host));
    background_answer(answer, request, state, host, stream)
}

struct ReadRequestError {
    response_id: String,
    code: &'static str,
    message: String,
}

fn read_request(reader: &mut impl BufRead) -> Result<ControlRequest, ReadRequestError> {
    let mut bytes = Vec::new();
    reader
        .by_ref()
        .take((MAX_MESSAGE_BYTES + 1) as u64)
        .read_until(b'\n', &mut bytes)
        .map_err(|error| ReadRequestError {
            response_id: SERVER_RESPONSE_ID.to_string(),
            code: "io_error",
            message: format!("read request: {error}"),
        })?;
    if bytes.len() > MAX_MESSAGE_BYTES {
        return Err(ReadRequestError {
            response_id: SERVER_RESPONSE_ID.to_string(),
            code: "message_too_large",
            message: format!("request exceeds {MAX_MESSAGE_BYTES} bytes"),
        });
    }
    if bytes.last() != Some(&b'\n') {
        return Err(ReadRequestError {
            response_id: SERVER_RESPONSE_ID.to_string(),
            code: "invalid_request",
            message: "request must end with a newline".to_string(),
        });
    }
    let value: Value = serde_json::from_slice(&bytes).map_err(|error| ReadRequestError {
        response_id: SERVER_RESPONSE_ID.to_string(),
        code: "invalid_json",
        message: format!("invalid request JSON: {error}"),
    })?;
    let response_id = value
        .get("id")
        .and_then(Value::as_str)
        .filter(|id| valid_request_id(id))
        .unwrap_or(SERVER_RESPONSE_ID)
        .to_string();
    serde_json::from_value(value).map_err(|error| ReadRequestError {
        response_id,
        code: "invalid_json",
        message: format!("invalid request JSON: {error}"),
    })
}

fn authenticate(
    request: &ControlRequest,
    state: &ControlState,
    host: &dyn AgentHost,
) -> Result<Option<u32>, ControlResponse> {
    if !valid_request_id(&request.id) {
        return Err(ControlResponse::failure(
            SERVER_RESPONSE_ID,
            "invalid_request",
            "request id must be 1-128 safe ASCII characters",
        ));
    }
    if request.protocol != PROTOCOL_VERSION {
        return Err(ControlResponse::failure(
            request.id.clone(),
            "unsupported_protocol",
            format!(
                "protocol {} is unsupported; expected {PROTOCOL_VERSION}",
                request.protocol
            ),
        ));
    }
    let Some(runtime) = state.0.runtime.get() else {
        return Err(ControlResponse::failure(
            request.id.clone(),
            "server_unavailable",
            "control server is not initialized",
        ));
    };
    let unauthorized = || {
        ControlResponse::failure(
            request.id.clone(),
            "unauthorized",
            "invalid or expired control credential",
        )
    };
    if state.0.shutting_down.load(Ordering::Acquire) {
        return Err(unauthorized());
    }
    if constant_time_eq(request.token.as_bytes(), runtime.token.as_bytes()) {
        return if request.method == METHOD_HOOK {
            Err(unauthorized())
        } else {
            Ok(None)
        };
    }
    // Shell startup files may call the CLI before spawn returns. Wait for
    // publication (or failed-spawn cleanup), without admitting a pending token.
    let starting = state.0.starting.lock().unwrap_or_else(|e| e.into_inner());
    let (starting, timeout) = state
        .0
        .started
        .wait_timeout_while(starting, FRONTEND_TIMEOUT, |tokens| {
            tokens.contains(&request.token)
        })
        .unwrap_or_else(|e| e.into_inner());
    if timeout.timed_out() && starting.contains(&request.token) {
        return Err(ControlResponse::failure(
            request.id.clone(),
            "server_unavailable",
            "terminal is still starting",
        ));
    }
    drop(starting);
    if state.0.shutting_down.load(Ordering::Acquire) {
        return Err(unauthorized());
    }
    let pane = request.caller.pane_id.ok_or_else(unauthorized)?;
    let mut panes = state.0.panes.lock().unwrap_or_else(|e| e.into_inner());
    if request.method != "agent_mcp" && !METHODS.contains(&request.method.as_str()) {
        return Err(unauthorized());
    }
    let credentials = panes.get_mut(&pane).ok_or_else(unauthorized)?;
    let index = credentials
        .iter()
        .position(|credential| {
            constant_time_eq(request.token.as_bytes(), credential.token.as_bytes())
        })
        .ok_or_else(unauthorized)?;
    let credential = &mut credentials[index];
    if host.pane(pane, Some(credential.pty_id)).is_none() {
        credentials.swap_remove(index);
        return Err(unauthorized());
    }
    if matches!(request.method.as_str(), METHOD_HOOK | "agent_mcp") {
        if !credential.seen.insert(request.id.clone()) {
            return Err(ControlResponse::failure(
                request.id.clone(),
                "duplicate_request",
                "hook request was already handled",
            ));
        }
        credential.order.push_back(request.id.clone());
        if credential.order.len() > RECENT_HOOK_IDS {
            if let Some(oldest) = credential.order.pop_front() {
                credential.seen.remove(&oldest);
            }
        }
    }
    Ok(Some(credential.pty_id))
}

fn route_request(
    mut request: ControlRequest,
    app: &tauri::AppHandle,
    state: &ControlState,
    stream: &dyn Channel,
) -> ControlResponse {
    if let Err(response) = authenticate(&request, state, &TauriAgentHost(app)) {
        return response;
    }
    if stream.verify(&request).is_err() {
        return ControlResponse::failure(
            request.id,
            "caller_unknown",
            "Unverified control ancestry",
        );
    }

    match request.method.as_str() {
        METHOD_PING => ControlResponse::success(
            request.id,
            json!({
                "pong": true,
                "app_version": env!("CARGO_PKG_VERSION"),
                "protocol": PROTOCOL_VERSION,
            }),
        ),
        METHOD_CAPABILITIES => ControlResponse::success(
            request.id,
            json!({
                "app_version": env!("CARGO_PKG_VERSION"),
                "protocol": PROTOCOL_VERSION,
                "methods": METHODS,
            }),
        ),
        METHOD_IDENTIFY => forward_to_frontend(request, app, state),
        METHOD_OPEN => {
            let params: OpenParams = match serde_json::from_value(request.params.clone()) {
                Ok(params) => params,
                Err(error) => {
                    return ControlResponse::failure(
                        request.id,
                        "invalid_params",
                        format!("invalid open parameters: {error}"),
                    );
                }
            };
            match validate_open_params(params, app) {
                Ok(params) => match serde_json::to_value(params) {
                    Ok(params) => {
                        request.params = params;
                        forward_to_frontend(request, app, state)
                    }
                    Err(error) => ControlResponse::failure(
                        request.id,
                        "internal_error",
                        format!("serialize open parameters: {error}"),
                    ),
                },
                Err((code, message)) => ControlResponse::failure(request.id, code, message),
            }
        }
        _ => ControlResponse::failure(request.id, "unknown_method", "unknown control method"),
    }
}

fn validate_open_params(
    params: OpenParams,
    app: &tauri::AppHandle,
) -> Result<OpenParams, (&'static str, String)> {
    let (mut params, canonical) = normalize_open_target(params)?;
    let registry = app
        .try_state::<workspace::WorkspaceRegistry>()
        .ok_or_else(|| {
            (
                "internal_error",
                "workspace registry is unavailable".to_string(),
            )
        })?;
    require_authorized_open_target(&registry, &canonical)?;
    params.path = fs::to_canon(canonical);
    Ok(params)
}

fn require_authorized_open_target(
    registry: &workspace::WorkspaceRegistry,
    canonical: &Path,
) -> Result<(), (&'static str, String)> {
    if !registry.is_authorized(canonical) {
        return Err((
            "path_not_accessible",
            format!(
                "path is outside the authorized workspace: {}",
                canonical.display()
            ),
        ));
    }
    Ok(())
}

fn normalize_open_target(
    params: OpenParams,
) -> Result<(OpenParams, PathBuf), (&'static str, String)> {
    if params.path.is_empty() || params.path.len() > 16 * 1024 {
        return Err((
            "invalid_params",
            "path must contain 1-16384 bytes".to_string(),
        ));
    }
    if params.line == Some(0) || params.column == Some(0) {
        return Err((
            "invalid_params",
            "line and column are one-based and must be greater than zero".to_string(),
        ));
    }
    let canonical = std::fs::canonicalize(&params.path)
        .map_err(|error| ("path_not_found", format!("cannot open path: {error}")))?;
    let metadata = std::fs::metadata(&canonical)
        .map_err(|error| ("path_not_found", format!("cannot stat path: {error}")))?;
    if !metadata.is_file() {
        return Err((
            "not_a_file",
            format!("path is not a regular file: {}", canonical.display()),
        ));
    }
    Ok((params, canonical))
}

fn forward_to_frontend(
    request: ControlRequest,
    app: &tauri::AppHandle,
    state: &ControlState,
) -> ControlResponse {
    if !state.0.frontend_ready.load(Ordering::Acquire) {
        return ControlResponse::failure(
            request.id,
            "frontend_not_ready",
            "Terax is still restoring its workspace; try again shortly",
        );
    }

    let context =
        match crate::modules::workspace_state::control_context(app, request.caller.pane_id) {
            Ok(context) => context,
            Err(error) => return ControlResponse::failure(request.id, "frontend_not_ready", error),
        };

    let id = request.id.clone();
    let (sender, receiver) = mpsc::sync_channel(1);
    {
        let mut pending = state.0.pending.lock().expect("control pending poisoned");
        if pending.len() >= MAX_PENDING_REQUESTS {
            return ControlResponse::failure(
                id,
                "server_busy",
                "too many pending frontend requests",
            );
        }
        if pending.contains_key(&id) {
            return ControlResponse::failure(id, "duplicate_id", "request id is already pending");
        }
        pending.insert(id.clone(), sender);
    }

    #[derive(Clone, serde::Serialize)]
    struct UiRequest {
        #[serde(flatten)]
        request: FrontendRequest,
        context: crate::modules::workspace_state::ControlContext,
    }

    let frontend_request = UiRequest {
        request: FrontendRequest {
            id: id.clone(),
            method: request.method,
            params: request.params,
            caller: request.caller,
        },
        context,
    };
    if let Err(error) = app.emit_to("main", CONTROL_EVENT, frontend_request) {
        state
            .0
            .pending
            .lock()
            .expect("control pending poisoned")
            .remove(&id);
        return ControlResponse::failure(
            id,
            "frontend_unavailable",
            format!("could not reach Terax UI: {error}"),
        );
    }

    match receiver.recv_timeout(FRONTEND_TIMEOUT) {
        Ok(response) if response.ok => {
            ControlResponse::success(id, response.result.unwrap_or(Value::Null))
        }
        Ok(response) => {
            let error = response.error.unwrap_or_else(|| {
                terax_control_protocol::ControlError::new(
                    "frontend_error",
                    "frontend request failed",
                )
            });
            ControlResponse::failure(id, error.code, error.message)
        }
        Err(mpsc::RecvTimeoutError::Timeout) => {
            state
                .0
                .pending
                .lock()
                .expect("control pending poisoned")
                .remove(&id);
            ControlResponse::failure(id, "frontend_timeout", "Terax UI did not respond in time")
        }
        Err(mpsc::RecvTimeoutError::Disconnected) => ControlResponse::failure(
            id,
            "frontend_unavailable",
            "Terax UI response channel closed",
        ),
    }
}

#[tauri::command]
#[specta::specta]
pub fn control_frontend_ready(state: tauri::State<'_, ControlState>, ready: bool) {
    state.0.frontend_ready.store(ready, Ordering::Release);
}

#[tauri::command]
#[specta::specta]
pub fn control_respond(
    state: tauri::State<'_, ControlState>,
    request_id: String,
    response: FrontendResponse,
) -> bool {
    let sender = state
        .0
        .pending
        .lock()
        .expect("control pending poisoned")
        .remove(&request_id);
    sender.is_some_and(|sender| sender.send(response).is_ok())
}

fn write_response(stream: &mut dyn Channel, response: &ControlResponse) -> std::io::Result<()> {
    let mut bytes = serde_json::to_vec(response).map_err(std::io::Error::other)?;
    bytes.push(b'\n');
    stream.write_all(&bytes)
}

fn valid_request_id(id: &str) -> bool {
    !id.is_empty()
        && id.len() <= 128
        && id
            .bytes()
            .all(|byte| byte.is_ascii_alphanumeric() || b"-_.:".contains(&byte))
}

pub(crate) fn constant_time_eq(left: &[u8], right: &[u8]) -> bool {
    if left.len() != right.len() {
        return false;
    }
    left.iter()
        .zip(right)
        .fold(0_u8, |diff, (a, b)| diff | (a ^ b))
        == 0
}

pub(crate) fn generate_token() -> Result<String, String> {
    let mut bytes = [0_u8; 32];
    getrandom::fill(&mut bytes).map_err(|error| format!("generate control token: {error}"))?;
    let mut token = String::with_capacity(bytes.len() * 2);
    for byte in bytes {
        use std::fmt::Write as _;
        let _ = write!(token, "{byte:02x}");
    }
    Ok(token)
}

pub(super) fn bridge_dir(app: &tauri::AppHandle) -> Result<PathBuf, String> {
    let id = &app.config().identifier;
    let build = if cfg!(debug_assertions) {
        format!("{}-dev", id.trim_end_matches(".dev"))
    } else {
        id.clone()
    };
    Ok(dirs::data_local_dir()
        .ok_or("Cannot find local data directory")?
        .join("Terax/bridges")
        .join(build))
}

/// Keep the installed command outside the bundle. Atomic replacement leaves
/// existing stdio servers alive while new threads get the updated binary.
pub(super) fn install_bridge(dir: &Path) -> Result<(), String> {
    let source = find_bundled_cli().ok_or("Bundled Terax CLI is missing")?;
    install_bridge_from(dir, &source)
}

fn install_bridge_from(dir: &Path, source: &Path) -> Result<(), String> {
    let target = dir.join("terax");
    if dir.is_symlink() || target.is_symlink() {
        return Err("The Terax launcher location is linked; it was not replaced.".into());
    }
    if same_program(&target, source) {
        return Ok(());
    }
    let mut tmp = tempfile::NamedTempFile::new_in(dir).map_err(|e| e.to_string())?;
    std::io::copy(
        &mut std::fs::File::open(source).map_err(|e| e.to_string())?,
        &mut tmp,
    )
    .map_err(|e| e.to_string())?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        tmp.as_file()
            .set_permissions(std::fs::Permissions::from_mode(0o700))
            .map_err(|e| e.to_string())?;
    }
    tmp.as_file().sync_all().map_err(|e| e.to_string())?;
    tmp.persist(target).map_err(|e| e.error.to_string())?;
    Ok(())
}

/// Most starts find what the last one left, and a synced copy is not free.
fn same_program(target: &Path, source: &Path) -> bool {
    #[cfg(unix)]
    let runs = std::fs::metadata(target).is_ok_and(|m| {
        use std::os::unix::fs::PermissionsExt;
        m.is_file() && m.permissions().mode() & 0o777 == 0o700
    });
    #[cfg(not(unix))]
    let runs = target.is_file();
    runs && std::fs::read(target)
        .ok()
        .zip(std::fs::read(source).ok())
        .is_some_and(|(old, new)| old == new)
}

/// A Terax that did not close properly leaves its address behind.
fn sweep_stale_endpoints(dir: &Path) {
    for entry in std::fs::read_dir(dir).into_iter().flatten().flatten() {
        let name = entry.file_name();
        let pid = name
            .to_str()
            .and_then(|n| n.strip_suffix(".json"))
            .and_then(|n| n.parse::<u32>().ok());
        if pid.is_some_and(|pid| !process_is_alive(pid)) {
            let _ = std::fs::remove_file(entry.path());
        }
    }
}

fn descriptor_path() -> Result<PathBuf, String> {
    #[cfg(all(windows, feature = "bench"))]
    let cache = std::env::temp_dir();
    #[cfg(not(all(windows, feature = "bench")))]
    let cache =
        dirs::cache_dir().ok_or_else(|| "could not resolve user cache directory".to_string())?;
    let dir = cache.join("terax");
    std::fs::create_dir_all(&dir)
        .map_err(|error| format!("create control directory {}: {error}", dir.display()))?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        std::fs::set_permissions(&dir, std::fs::Permissions::from_mode(0o700))
            .map_err(|error| format!("secure control directory {}: {error}", dir.display()))?;
    }
    Ok(dir.join("control.json"))
}

fn write_descriptor(path: &Path, descriptor: &ControlDescriptor) -> Result<(), String> {
    let parent = path
        .parent()
        .ok_or_else(|| "control descriptor path has no parent".to_string())?;
    let mut temp = tempfile::NamedTempFile::new_in(parent)
        .map_err(|error| format!("create control descriptor: {error}"))?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        temp.as_file()
            .set_permissions(std::fs::Permissions::from_mode(0o600))
            .map_err(|error| format!("secure control descriptor: {error}"))?;
    }
    serde_json::to_writer(&mut temp, descriptor)
        .map_err(|error| format!("serialize control descriptor: {error}"))?;
    temp.write_all(b"\n")
        .map_err(|error| format!("write control descriptor: {error}"))?;
    temp.as_file()
        .sync_all()
        .map_err(|error| format!("sync control descriptor: {error}"))?;
    temp.persist(path)
        .map_err(|error| format!("publish control descriptor: {}", error.error))?;
    Ok(())
}

fn remove_own_descriptor(path: &Path, token: &str) {
    let owned = std::fs::read(path)
        .ok()
        .and_then(|bytes| serde_json::from_slice::<ControlDescriptor>(&bytes).ok())
        .is_some_and(|descriptor| constant_time_eq(descriptor.token.as_bytes(), token.as_bytes()));
    if owned {
        let _ = std::fs::remove_file(path);
    }
}

fn find_bundled_cli() -> Option<PathBuf> {
    let filename = if cfg!(windows) {
        "terax-cli.exe"
    } else {
        "terax-cli"
    };
    if let Some(path) = std::env::current_exe()
        .ok()
        .and_then(|exe| exe.parent().map(|parent| parent.join(filename)))
        .filter(|path| is_cli_candidate(path))
    {
        return Some(path);
    }

    if cfg!(debug_assertions) {
        let binaries = Path::new(env!("CARGO_MANIFEST_DIR")).join("binaries");
        let target = option_env!("TAURI_ENV_TARGET_TRIPLE")?;
        let candidate = binaries.join(format!(
            "terax-cli-{target}{}",
            std::env::consts::EXE_SUFFIX
        ));
        return is_cli_candidate(&candidate).then_some(candidate);
    }
    None
}

fn is_cli_candidate(path: &Path) -> bool {
    std::fs::metadata(path).is_ok_and(|metadata| metadata.is_file() && metadata.len() > 0)
}

fn sweep_stale_launcher_dirs(descriptor: &Path) {
    let Some(control_dir) = descriptor.parent() else {
        return;
    };
    let run_root = control_dir.join("run");
    let Ok(entries) = std::fs::read_dir(&run_root) else {
        return;
    };
    let now = SystemTime::now();
    for entry in entries.flatten() {
        if !entry.file_type().is_ok_and(|kind| kind.is_dir()) {
            continue;
        }
        let name = entry.file_name();
        let name = name.to_string_lossy();
        let modified = entry
            .metadata()
            .ok()
            .and_then(|metadata| metadata.modified().ok());
        if launcher_dir_is_stale(&name, modified, now, process_is_alive) {
            if let Err(error) = std::fs::remove_dir_all(entry.path()) {
                log::warn!(
                    "could not remove stale CLI launcher {}: {error}",
                    entry.path().display()
                );
            }
        }
    }
}

fn launcher_dir_is_stale(
    name: &str,
    modified: Option<SystemTime>,
    now: SystemTime,
    is_alive: impl Fn(u32) -> bool,
) -> bool {
    match name.parse::<u32>() {
        Ok(pid) => !is_alive(pid),
        Err(_) => modified
            .and_then(|modified| now.duration_since(modified).ok())
            .is_some_and(|age| age >= STALE_LAUNCHER_MAX_AGE),
    }
}

#[cfg(unix)]
fn process_is_alive(pid: u32) -> bool {
    let Ok(pid) = libc::pid_t::try_from(pid) else {
        return false;
    };
    if pid <= 0 {
        return false;
    }
    let result = unsafe { libc::kill(pid, 0) };
    result == 0 || std::io::Error::last_os_error().raw_os_error() == Some(libc::EPERM)
}

#[cfg(windows)]
fn process_is_alive(pid: u32) -> bool {
    use windows_sys::Win32::Foundation::{CloseHandle, GetLastError, ERROR_ACCESS_DENIED};
    use windows_sys::Win32::System::Threading::{OpenProcess, PROCESS_QUERY_LIMITED_INFORMATION};

    if pid == 0 {
        return false;
    }
    unsafe {
        let handle = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, 0, pid);
        if !handle.is_null() {
            CloseHandle(handle);
            true
        } else {
            GetLastError() == ERROR_ACCESS_DENIED
        }
    }
}

fn prepare_cli_launcher(descriptor: &Path, cli_path: &Path) -> Result<PathBuf, String> {
    let control_dir = descriptor
        .parent()
        .ok_or_else(|| "control descriptor path has no parent".to_string())?;
    let run_dir = control_dir.join("run").join(std::process::id().to_string());
    let bin_dir = run_dir.join("bin");
    std::fs::create_dir_all(&bin_dir)
        .map_err(|error| format!("create CLI launcher directory: {error}"))?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        std::fs::set_permissions(&run_dir, std::fs::Permissions::from_mode(0o700))
            .map_err(|error| format!("secure CLI run directory: {error}"))?;
        std::fs::set_permissions(&bin_dir, std::fs::Permissions::from_mode(0o700))
            .map_err(|error| format!("secure CLI bin directory: {error}"))?;
    }

    let launcher = bin_dir.join(if cfg!(windows) { "terax.exe" } else { "terax" });
    if std::fs::symlink_metadata(&launcher).is_ok() {
        std::fs::remove_file(&launcher)
            .map_err(|error| format!("replace stale CLI launcher: {error}"))?;
    }
    if std::fs::hard_link(cli_path, &launcher).is_err() {
        // current_exe follows symlinks. Keep the executable beside this
        // instance's private descriptor even when the bundle is on another volume.
        std::fs::copy(cli_path, &launcher)
            .map_err(|error| format!("copy CLI launcher: {error}"))?;
    }
    Ok(bin_dir)
}

fn remove_launcher_dir(bin_dir: &Path) {
    let launcher = bin_dir.join(if cfg!(windows) { "terax.exe" } else { "terax" });
    let _ = std::fs::remove_file(bin_dir.join("mcp.json"));
    let _ = std::fs::remove_file(launcher);
    let _ = std::fs::remove_dir(bin_dir);
    if let Some(run_dir) = bin_dir.parent() {
        let _ = std::fs::remove_dir(run_dir);
    }
}

#[cfg(test)]
#[path = "tests/control.rs"]
mod tests;
