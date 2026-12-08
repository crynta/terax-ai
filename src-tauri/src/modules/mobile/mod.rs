//! Phone access: a loopback-only HTTP server that serves a small web client
//! and proxies a fixed set of terminal methods to the main window. Remote
//! reach is a cloudflared quick tunnel. The link's URL fragment carries a one-time
//! pairing key and every request is sealed end to end (`pairing.rs`), so the
//! tunnel relays only ciphertext.

mod alarm;
mod crypto;
mod http;
pub(crate) mod mac;
mod pairing;
pub(crate) mod process;
mod push;
mod tunnel;
mod webpush;

use std::borrow::Cow;

use std::collections::{HashMap, HashSet};
use std::io::BufReader;
use std::net::{TcpListener, TcpStream};
use std::process::Child;
use std::sync::atomic::{AtomicBool, AtomicU64, AtomicUsize, Ordering};
use std::sync::mpsc::{self, SyncSender};
use std::sync::{Arc, Mutex};
use std::thread;
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use tauri::{Emitter, Manager};

use pairing::{Auth, Denied, DeviceInfo};

const REQUEST_EVENT: &str = "terax:mobile-request";
const STATUS_EVENT: &str = "terax:mobile-status";
const MAC_HIDDEN: &str = "Sharing MenuTools data is turned off in Terax.";
const METHODS: &[&str] = &[
    "list", "screen", "send", "key", "scroll", "open", "close", "watch", "decide",
];
const FRONTEND_TIMEOUT: Duration = Duration::from_secs(5);
/// Longest a phone's `watch` may wait for a change before it is answered as unchanged.
const MAX_WATCH: Duration = Duration::from_secs(25);
const IO_TIMEOUT: Duration = Duration::from_secs(10);
const MAX_CONNECTIONS: usize = 16;
const MAX_PENDING: usize = 32;
const FAREWELL_GRACE: Duration = Duration::from_millis(300);

const INDEX_HTML: &str = include_str!("page/index.html");
const APP_JS: &str = include_str!("page/app.js");
const APP_CSS: &str = include_str!("page/app.css");
const CRYPTO_JS: &str = include_str!("page/crypto.js");
const SCREEN_JS: &str = include_str!("page/screen.js");
const CHAT_JS: &str = include_str!("page/chat.js");
const ORBIT_JS: &str = include_str!("page/orbit.js");
const DIALS_JS: &str = include_str!("page/dials.js");
const SERVICE_WORKER_JS: &str = include_str!("page/sw.js");
const MANIFEST: &str = include_str!("page/manifest.webmanifest");
/// The app icons a phone shows when the page is installed, and on notifications.
const IMAGES: &[(&str, &[u8])] = &[
    ("/icon-192.png", include_bytes!("page/icon-192.png")),
    ("/icon-512.png", include_bytes!("page/icon-512.png")),
    (
        "/icon-maskable-512.png",
        include_bytes!("page/icon-maskable-512.png"),
    ),
    (
        "/apple-touch-icon.png",
        include_bytes!("page/apple-touch-icon.png"),
    ),
    ("/badge-96.png", include_bytes!("page/badge-96.png")),
    // Agent marks for notifications; `sw.js` names them in AGENT_ICONS.
    ("/agent-claude.png", include_bytes!("page/agent-claude.png")),
    ("/agent-codex.png", include_bytes!("page/agent-codex.png")),
    (
        "/agent-antigravity.png",
        include_bytes!("page/agent-antigravity.png"),
    ),
    ("/agent-gemini.png", include_bytes!("page/agent-gemini.png")),
    (
        "/agent-opencode.png",
        include_bytes!("page/agent-opencode.png"),
    ),
    ("/agent-grok.png", include_bytes!("page/agent-grok.png")),
    ("/agent-qwen.png", include_bytes!("page/agent-qwen.png")),
    (
        "/agent-copilot.png",
        include_bytes!("page/agent-copilot.png"),
    ),
    ("/agent-kimi.png", include_bytes!("page/agent-kimi.png")),
    ("/agent-pi.png", include_bytes!("page/agent-pi.png")),
    ("/agent-cursor.png", include_bytes!("page/agent-cursor.png")),
    ("/agent-agent.png", include_bytes!("page/agent-agent.png")),
];
/// Every page file, so other methods on them get 405 rather than 404.
const PAGE_PATHS: &[&str] = &[
    "/",
    "/app.js",
    "/crypto.js",
    "/screen.js",
    "/chat.js",
    "/orbit.js",
    "/dials.js",
    "/sw.js",
    "/app.css",
    "/manifest.webmanifest",
];

#[derive(Clone, Copy, Default, PartialEq, Eq, Serialize)]
#[serde(rename_all = "lowercase")]
enum TunnelState {
    #[default]
    Off,
    Starting,
    Ready,
    Missing,
    Failed,
}

#[derive(Clone, Default, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct TunnelInfo {
    state: TunnelState,
    public_url: Option<String>,
    error: Option<String>,
}

#[derive(Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct MobileStatus {
    running: bool,
    tunnel: TunnelInfo,
    pairing: Option<PairingView>,
    devices: Vec<DeviceInfo>,
    last_client_ms: Option<u64>,
}

/// The QR link for the open pairing code. Built once per code, shown only
/// while that code can still be used.
#[derive(Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct PairingView {
    link: String,
    qr_svg: Option<String>,
    expires_ms: u64,
    #[serde(skip)]
    key: crypto::Key,
    #[serde(skip)]
    base: String,
}

#[derive(Deserialize)]
pub struct FrontendReply {
    ok: bool,
    #[serde(default)]
    result: Value,
    #[serde(default)]
    error: Option<String>,
}

struct Server {
    generation: u64,
    stop: Arc<AtomicBool>,
    port: u16,
    last_client_ms: Arc<AtomicU64>,
    tunnel: TunnelInfo,
    child: Option<Child>,
    auth: Arc<Mutex<Auth>>,
    push: Arc<Mutex<push::Push>>,
    /// Rings phones away from the page while MenuTools' Wake-me-when-done alarm sounds.
    alarm: Arc<alarm::Watch>,
    pairing: Option<PairingView>,
}

impl Server {
    /// Rebuilds the QR link when the public address or the pairing code changed.
    fn refresh_pairing(&mut self, now: u64) {
        let open = self
            .auth
            .lock()
            .expect("mobile auth poisoned")
            .open_pairing(now);
        self.pairing = match (open, self.tunnel.public_url.as_deref()) {
            (Some((key, _)), Some(url))
                if self
                    .pairing
                    .as_ref()
                    .is_some_and(|view| view.key == key && view.base == url) =>
            {
                self.pairing.take()
            }
            (Some((key, expires_ms)), Some(url)) => {
                let link = format!("{url}/#k={}", crypto::hex(&key));
                Some(PairingView {
                    qr_svg: qr_svg(&link),
                    link,
                    expires_ms,
                    key,
                    base: url.to_string(),
                })
            }
            _ => None,
        };
    }
}

/// A request waiting for the window's answer. A `watch` is a phone waiting
/// for the next change, which a goodbye can answer instead.
struct PendingReply {
    sender: SyncSender<FrontendReply>,
    watch: bool,
}

/// Why the link to phones is about to go away, told to every waiting `watch`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Farewell {
    /// The Mac is going to sleep.
    Sleep,
    /// Terax is quitting.
    Closed,
    /// Phone access was turned off.
    Off,
}

impl Farewell {
    fn as_str(self) -> &'static str {
        match self {
            Farewell::Sleep => "sleep",
            Farewell::Closed => "closed",
            Farewell::Off => "off",
        }
    }
}

#[derive(Default)]
struct Inner {
    server: Mutex<Option<Server>>,
    pending: Mutex<HashMap<u64, PendingReply>>,
    next_request: AtomicU64,
    generation: AtomicU64,
    /// The user turned off sharing MenuTools data with phones. Shared with the alarm watcher.
    mac_hidden: Arc<AtomicBool>,
    /// Panes of private tabs, as the window last reported them.
    private_panes: Mutex<HashSet<u32>>,
}

#[derive(Clone, Default)]
pub struct MobileState(Arc<Inner>);

impl MobileState {
    /// Terax is quitting: phones waiting for changes learn it before the link closes.
    pub fn shutdown(&self) {
        self.stop(Farewell::Closed);
    }

    fn stop(&self, reason: Farewell) {
        let server = self.0.server.lock().expect("mobile server poisoned").take();
        if let Some(server) = server {
            if self.farewell(reason) > 0 {
                // Lets the answers leave through the tunnel before it closes.
                thread::sleep(FAREWELL_GRACE);
            }
            stop_server(server);
        }
    }

    /// Answers every waiting `watch` with the reason the link is going away.
    /// Returns how many were answered.
    pub fn farewell(&self, reason: Farewell) -> usize {
        let watches: Vec<SyncSender<FrontendReply>> = {
            let mut pending = self.0.pending.lock().expect("mobile pending poisoned");
            let ids: Vec<u64> = pending
                .iter()
                .filter(|(_, entry)| entry.watch)
                .map(|(id, _)| *id)
                .collect();
            ids.iter()
                .filter_map(|id| pending.remove(id))
                .map(|entry| entry.sender)
                .collect()
        };
        watches
            .into_iter()
            .filter(|sender| {
                sender
                    .send(FrontendReply {
                        ok: true,
                        result: json!({ "farewell": reason.as_str() }),
                        error: None,
                    })
                    .is_ok()
            })
            .count()
    }

    fn status(&self) -> MobileStatus {
        status_of(
            self.0
                .server
                .lock()
                .expect("mobile server poisoned")
                .as_ref(),
        )
    }
}

fn status_of(server: Option<&Server>) -> MobileStatus {
    let Some(server) = server else {
        return MobileStatus {
            running: false,
            tunnel: TunnelInfo::default(),
            pairing: None,
            devices: Vec::new(),
            last_client_ms: None,
        };
    };
    let now = now_ms();
    let auth = server.auth.lock().expect("mobile auth poisoned");
    let open = auth.open_pairing(now).map(|(key, _)| key);
    let live = (server.tunnel.state == TunnelState::Ready)
        .then_some(server.tunnel.public_url.as_deref())
        .flatten();
    MobileStatus {
        running: true,
        tunnel: server.tunnel.clone(),
        pairing: server
            .pairing
            .clone()
            .filter(|view| Some(view.key) == open && Some(view.base.as_str()) == live),
        devices: auth.devices(now),
        last_client_ms: match server.last_client_ms.load(Ordering::Acquire) {
            0 => None,
            ms => Some(ms),
        },
    }
}

fn stop_server(mut server: Server) {
    server.stop.store(true, Ordering::Release);
    server.alarm.stop();
    let _ = TcpStream::connect_timeout(
        &([127, 0, 0, 1], server.port).into(),
        Duration::from_millis(200),
    );
    if let Some(mut child) = server.child.take() {
        let _ = child.kill();
        let _ = child.wait();
    }
}

fn emit_status(app: &tauri::AppHandle, state: &MobileState) {
    let _ = app.emit_to("main", STATUS_EVENT, state.status());
}

fn now_ms() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_millis() as u64)
        .unwrap_or(0)
}

fn qr_svg(text: &str) -> Option<String> {
    let code = qrcode::QrCode::new(text.as_bytes()).ok()?;
    Some(
        code.render::<qrcode::render::svg::Color<'_>>()
            .min_dimensions(232, 232)
            .quiet_zone(true)
            .build(),
    )
}

fn failed(error: String) -> TunnelInfo {
    TunnelInfo {
        state: TunnelState::Failed,
        error: Some(error),
        ..TunnelInfo::default()
    }
}

/// One start's view of the shared state; every write is dropped once a newer
/// start or a stop replaced that server.
#[derive(Clone)]
struct Reach {
    app: tauri::AppHandle,
    state: MobileState,
    generation: u64,
    port: u16,
}

impl Reach {
    fn update(&self, apply: impl FnOnce(&mut Server)) -> bool {
        {
            let mut guard = self.state.0.server.lock().expect("mobile server poisoned");
            let Some(server) = guard
                .as_mut()
                .filter(|server| server.generation == self.generation)
            else {
                return false;
            };
            apply(server);
        }
        emit_status(&self.app, &self.state);
        true
    }

    fn establish(self) {
        let Some(binary) = tunnel::find_cloudflared() else {
            self.update(|server| {
                server.tunnel = TunnelInfo {
                    state: TunnelState::Missing,
                    ..TunnelInfo::default()
                };
            });
            return;
        };
        let last_error = Arc::new(Mutex::new(None::<String>));
        let on_line = {
            let (reach, last_error) = (self.clone(), last_error.clone());
            move |line: &str| {
                if line.contains(" ERR ") {
                    *last_error.lock().expect("tunnel error poisoned") =
                        Some(line.chars().take(300).collect());
                }
                let Some(url) = tunnel::parse_quick_tunnel_url(line) else {
                    return;
                };
                let mut fresh = false;
                {
                    let mut guard = reach.state.0.server.lock().expect("mobile server poisoned");
                    if let Some(server) = guard
                        .as_mut()
                        .filter(|server| server.generation == reach.generation)
                        .filter(|server| server.tunnel.public_url.is_none())
                    {
                        server.tunnel = TunnelInfo {
                            state: TunnelState::Ready,
                            public_url: Some(url),
                            error: None,
                        };
                        server.refresh_pairing(now_ms());
                        fresh = true;
                    }
                }
                if fresh {
                    emit_status(&reach.app, &reach.state);
                }
            }
        };
        let on_exit = {
            let reach = self.clone();
            move || {
                let error = last_error.lock().expect("tunnel error poisoned").take();
                reach.update(|server| {
                    server.tunnel = failed(error.unwrap_or_else(|| "cloudflared exited".into()));
                });
            }
        };
        self.update(|server| {
            server.tunnel = TunnelInfo {
                state: TunnelState::Starting,
                ..TunnelInfo::default()
            };
        });
        match tunnel::spawn(&binary, self.port, on_line, on_exit) {
            Ok(mut child) => {
                let mut guard = self.state.0.server.lock().expect("mobile server poisoned");
                match guard
                    .as_mut()
                    .filter(|server| server.generation == self.generation)
                {
                    Some(server) => server.child = Some(child),
                    None => {
                        drop(guard);
                        let _ = child.kill();
                        let _ = child.wait();
                    }
                }
            }
            Err(error) => {
                self.update(|server| {
                    server.tunnel = failed(format!("start cloudflared: {error}"));
                });
            }
        }
    }
}

#[tauri::command]
pub fn mobile_status(state: tauri::State<'_, MobileState>) -> MobileStatus {
    state.status()
}

#[tauri::command]
pub async fn mobile_start(
    app: tauri::AppHandle,
    state: tauri::State<'_, MobileState>,
) -> Result<MobileStatus, String> {
    let state = state.inner().clone();
    if state
        .0
        .server
        .lock()
        .expect("mobile server poisoned")
        .is_some()
    {
        return Ok(state.status());
    }

    let listener = TcpListener::bind(("127.0.0.1", 0))
        .map_err(|error| format!("bind phone access socket: {error}"))?;
    let port = listener
        .local_addr()
        .map_err(|error| format!("read phone access address: {error}"))?
        .port();
    let mut auth = Auth::default();
    auth.new_pairing(now_ms())
        .ok_or("could not create a pairing code")?;
    let auth = Arc::new(Mutex::new(auth));
    let push = Arc::new(Mutex::new(push::Push::default()));
    let stop = Arc::new(AtomicBool::new(false));
    let last_client_ms = Arc::new(AtomicU64::new(0));
    let alarm_watch = Arc::new(alarm::Watch::default());
    let generation = state.0.generation.fetch_add(1, Ordering::AcqRel) + 1;
    alarm::spawn(
        alarm_watch.clone(),
        auth.clone(),
        push.clone(),
        state.0.mac_hidden.clone(),
    )
    .map_err(|error| format!("spawn alarm watcher: {error}"))?;

    {
        let ctx = ServeContext {
            app: app.clone(),
            state: state.clone(),
            auth: auth.clone(),
            push: push.clone(),
            alarm: alarm_watch.clone(),
            stop: stop.clone(),
            last_client_ms: last_client_ms.clone(),
            active: Arc::new(AtomicUsize::new(0)),
        };
        thread::Builder::new()
            .name("terax-mobile-listener".into())
            .stack_size(256 * 1024)
            .spawn(move || accept_loop(listener, ctx))
            .map_err(|error| format!("spawn phone access listener: {error}"))?;
    }

    let server = Server {
        generation,
        stop,
        port,
        last_client_ms,
        tunnel: TunnelInfo {
            state: TunnelState::Starting,
            ..TunnelInfo::default()
        },
        child: None,
        auth,
        push,
        alarm: alarm_watch,
        pairing: None,
    };

    {
        let mut guard = state.0.server.lock().expect("mobile server poisoned");
        if guard.is_some() {
            drop(guard);
            stop_server(server);
            return Ok(state.status());
        }
        *guard = Some(server);
    }

    let reach = Reach {
        app: app.clone(),
        state: state.clone(),
        generation,
        port,
    };
    let spawned = thread::Builder::new()
        .name("terax-mobile-reach".into())
        .stack_size(256 * 1024)
        .spawn({
            let reach = reach.clone();
            move || reach.establish()
        });
    if let Err(error) = spawned {
        reach.update(|server| {
            server.tunnel = TunnelInfo {
                state: TunnelState::Failed,
                error: Some(format!("start phone access link: {error}")),
                ..TunnelInfo::default()
            };
        });
    }
    let status = state.status();
    emit_status(&app, &state);
    Ok(status)
}

#[tauri::command]
pub async fn mobile_stop(
    app: tauri::AppHandle,
    state: tauri::State<'_, MobileState>,
) -> Result<(), String> {
    let state = state.inner().clone();
    let stopping = state.clone();
    tauri::async_runtime::spawn_blocking(move || stopping.stop(Farewell::Off))
        .await
        .map_err(|error| format!("stop phone access: {error}"))?;
    emit_status(&app, &state);
    Ok(())
}

#[tauri::command]
pub fn mobile_pair_new(
    app: tauri::AppHandle,
    state: tauri::State<'_, MobileState>,
) -> Result<MobileStatus, String> {
    let state = state.inner().clone();
    {
        let mut guard = state.0.server.lock().expect("mobile server poisoned");
        let server = guard.as_mut().ok_or("Phone access is off")?;
        let now = now_ms();
        server
            .auth
            .lock()
            .expect("mobile auth poisoned")
            .new_pairing(now)
            .ok_or("could not create a pairing code")?;
        server.refresh_pairing(now);
    }
    emit_status(&app, &state);
    Ok(state.status())
}

#[tauri::command]
pub fn mobile_revoke(
    app: tauri::AppHandle,
    state: tauri::State<'_, MobileState>,
    device: String,
) -> Result<MobileStatus, String> {
    let state = state.inner().clone();
    if let Some(server) = state
        .0
        .server
        .lock()
        .expect("mobile server poisoned")
        .as_ref()
    {
        server
            .auth
            .lock()
            .expect("mobile auth poisoned")
            .revoke(&device);
    }
    emit_status(&app, &state);
    Ok(state.status())
}

/// Asked by the agent alert router before it notifies or plays a sound.
#[tauri::command]
pub async fn mac_rest_active() -> bool {
    tauri::async_runtime::spawn_blocking(mac::rest_active)
        .await
        .unwrap_or(false)
}

/// Whether phones may see MenuTools' sessions, stats and power controls. Set
/// from the preference at launch and whenever it changes, so it holds before
/// any phone connects.
#[tauri::command]
pub fn mobile_set_mac_sharing(state: tauri::State<'_, MobileState>, shared: bool) {
    state.0.mac_hidden.store(!shared, Ordering::Release);
}

/// Most panes the window may report as private; more is a broken caller.
const MAX_PRIVATE_PANES: usize = 4096;

/// The panes of private tabs. The window sends the whole set whenever it
/// changes, so MenuTools sessions running in them never reach a phone.
#[tauri::command]
pub fn mobile_set_private_panes(
    state: tauri::State<'_, MobileState>,
    panes: Vec<u32>,
) -> Result<(), String> {
    if panes.len() > MAX_PRIVATE_PANES {
        return Err("too many private panes".into());
    }
    *state
        .0
        .private_panes
        .lock()
        .expect("mobile private panes poisoned") = panes.into_iter().collect();
    Ok(())
}

/// An agent alert from the window. Sent to subscribed phones that are paired
/// and away from the page; nothing happens while phone access is off.
#[tauri::command]
pub async fn mobile_push(
    state: tauri::State<'_, MobileState>,
    alert: push::Alert,
) -> Result<(), String> {
    let now = now_ms();
    let planned = {
        let guard = state.0.server.lock().expect("mobile server poisoned");
        let Some(server) = guard.as_ref() else {
            return Ok(());
        };
        let devices = lock(&server.auth).devices(now);
        let delivery = server
            .push
            .lock()
            .expect("mobile push poisoned")
            .plan(&alert, &devices, now);
        delivery.map(|delivery| (server.push.clone(), delivery))
    };
    if let Some((push, delivery)) = planned {
        push::deliver(push, delivery).await;
    }
    Ok(())
}

#[tauri::command]
pub fn mobile_respond(
    state: tauri::State<'_, MobileState>,
    request_id: u64,
    reply: FrontendReply,
) -> bool {
    let sender = state
        .0
        .pending
        .lock()
        .expect("mobile pending poisoned")
        .remove(&request_id);
    sender.is_some_and(|entry| entry.sender.send(reply).is_ok())
}

#[derive(Clone)]
struct ServeContext {
    app: tauri::AppHandle,
    state: MobileState,
    auth: Arc<Mutex<Auth>>,
    push: Arc<Mutex<push::Push>>,
    alarm: Arc<alarm::Watch>,
    stop: Arc<AtomicBool>,
    last_client_ms: Arc<AtomicU64>,
    active: Arc<AtomicUsize>,
}

struct ConnectionSlot(Arc<AtomicUsize>);

impl Drop for ConnectionSlot {
    fn drop(&mut self) {
        self.0.fetch_sub(1, Ordering::AcqRel);
    }
}

fn accept_loop(listener: TcpListener, ctx: ServeContext) {
    for incoming in listener.incoming() {
        if ctx.stop.load(Ordering::Acquire) {
            break;
        }
        let Ok(mut stream) = incoming else { continue };
        if ctx.active.fetch_add(1, Ordering::AcqRel) >= MAX_CONNECTIONS {
            ctx.active.fetch_sub(1, Ordering::AcqRel);
            let _ = http::write_response(&mut stream, 503, "text/plain", b"busy");
            continue;
        }
        let slot = ConnectionSlot(ctx.active.clone());
        let ctx = ctx.clone();
        let _ = thread::Builder::new()
            .name("terax-mobile-request".into())
            .stack_size(256 * 1024)
            .spawn(move || {
                let _slot = slot;
                handle_connection(stream, &ctx);
            });
    }
}

fn handle_connection(mut stream: TcpStream, ctx: &ServeContext) {
    let _ = stream.set_read_timeout(Some(IO_TIMEOUT));
    let _ = stream.set_write_timeout(Some(IO_TIMEOUT));
    let request = match http::read_request(&mut BufReader::new(&mut stream)) {
        Ok(request) => request,
        Err(http::HttpError::Closed) => return,
        Err(error) => {
            let _ = http::write_response(&mut stream, error.status(), "text/plain", b"bad request");
            return;
        }
    };
    let (status, content_type, body) = route(&request, ctx);
    let _ = http::write_response(&mut stream, status, content_type, &body);
}

type Reply = (u16, &'static str, Cow<'static, [u8]>);

const TEXT: &str = "text/plain";
const SEALED: &str = "application/octet-stream";

fn route(request: &http::Request, ctx: &ServeContext) -> Reply {
    let html = "text/html; charset=utf-8";
    let js = "text/javascript; charset=utf-8";
    let image = page_image(&request.path);
    if let (Some(bytes), "GET") = (image, request.method.as_str()) {
        return (200, "image/png", Cow::Borrowed(bytes));
    }
    match (request.method.as_str(), request.path.as_str()) {
        ("GET", "/") => (200, html, INDEX_HTML.as_bytes().into()),
        ("GET", "/app.js") => (200, js, APP_JS.as_bytes().into()),
        ("GET", "/crypto.js") => (200, js, CRYPTO_JS.as_bytes().into()),
        ("GET", "/screen.js") => (200, js, SCREEN_JS.as_bytes().into()),
        ("GET", "/chat.js") => (200, js, CHAT_JS.as_bytes().into()),
        ("GET", "/orbit.js") => (200, js, ORBIT_JS.as_bytes().into()),
        ("GET", "/dials.js") => (200, js, DIALS_JS.as_bytes().into()),
        ("GET", "/sw.js") => (200, js, SERVICE_WORKER_JS.as_bytes().into()),
        ("GET", "/manifest.webmanifest") => {
            (200, "application/manifest+json", MANIFEST.as_bytes().into())
        }
        ("GET", "/app.css") => (200, "text/css; charset=utf-8", APP_CSS.as_bytes().into()),
        ("POST", "/api/pair") => pair(request, ctx),
        ("POST", "/api/session") => session(request, ctx),
        ("POST", "/api/rpc") => rpc(request, ctx),
        (_, path) if path.starts_with("/api/") || PAGE_PATHS.contains(&path) || image.is_some() => {
            (405, TEXT, b"method not allowed".as_slice().into())
        }
        _ => (404, TEXT, b"not found".as_slice().into()),
    }
}

fn page_image(path: &str) -> Option<&'static [u8]> {
    IMAGES
        .iter()
        .find(|(name, _)| *name == path)
        .map(|(_, bytes)| *bytes)
}

fn denied(error: Denied) -> Reply {
    match error {
        Denied::Unauthorized => (401, TEXT, b"unauthorized".as_slice().into()),
        Denied::Malformed => (400, TEXT, b"bad request".as_slice().into()),
        Denied::Full => (409, TEXT, b"too many paired devices".as_slice().into()),
        Denied::Unavailable => (500, TEXT, b"unavailable".as_slice().into()),
    }
}

fn header_id<'a>(request: &'a http::Request, name: &str) -> Option<&'a str> {
    request.header(name).filter(|id| pairing::valid_id(id))
}

fn lock(auth: &Mutex<Auth>) -> std::sync::MutexGuard<'_, Auth> {
    auth.lock().expect("mobile auth poisoned")
}

fn pair_request(auth: &Mutex<Auth>, request: &http::Request, now: u64) -> Result<Vec<u8>, Denied> {
    let label = pairing::device_label(request.header("user-agent").unwrap_or_default());
    lock(auth).pair(now, label, &request.body)
}

fn session_request(
    auth: &Mutex<Auth>,
    request: &http::Request,
    now: u64,
) -> Result<Vec<u8>, Denied> {
    let device = header_id(request, "x-terax-device").ok_or(Denied::Unauthorized)?;
    lock(auth).open_session(now, device, &request.body)
}

fn rpc_request(
    auth: &Mutex<Auth>,
    request: &http::Request,
    now: u64,
) -> Result<pairing::Request, Denied> {
    let session = header_id(request, "x-terax-session").ok_or(Denied::Unauthorized)?;
    lock(auth).open_request(now, session, &request.body)
}

fn pair(request: &http::Request, ctx: &ServeContext) -> Reply {
    match pair_request(&ctx.auth, request, now_ms()) {
        Ok(body) => {
            ctx.last_client_ms.store(now_ms(), Ordering::Release);
            emit_status(&ctx.app, &ctx.state);
            (200, SEALED, body.into())
        }
        Err(error) => denied(error),
    }
}

fn session(request: &http::Request, ctx: &ServeContext) -> Reply {
    match session_request(&ctx.auth, request, now_ms()) {
        Ok(body) => {
            ctx.last_client_ms.store(now_ms(), Ordering::Release);
            emit_status(&ctx.app, &ctx.state);
            (200, SEALED, body.into())
        }
        Err(error) => denied(error),
    }
}

/// Replies to authenticated requests are sealed whatever the outcome, so the
/// tunnel cannot tell a failed command from a successful one.
fn rpc(request: &http::Request, ctx: &ServeContext) -> Reply {
    let request = match rpc_request(&ctx.auth, request, now_ms()) {
        Ok(request) => request,
        Err(error) => return denied(error),
    };
    ctx.last_client_ms.store(now_ms(), Ordering::Release);
    let outcome = match answer(ctx, &request.method, request.params, &request.device) {
        Ok(result) => json!({ "ok": true, "result": result }),
        Err((status, error)) => json!({ "ok": false, "status": status, "error": error }),
    };
    (
        200,
        SEALED,
        request.reply.seal(outcome.to_string().as_bytes()).into(),
    )
}

/// `mac.*` methods are answered here from MenuTools; terminal methods go to the window.
fn answer(
    ctx: &ServeContext,
    method: &str,
    params: Value,
    device: &str,
) -> Result<Value, (u16, String)> {
    if let Some(result) = answer_push(ctx, method, &params, device) {
        return result;
    }
    if mac::is_mac_method(method) && ctx.state.0.mac_hidden.load(Ordering::Acquire) {
        return Err((403, MAC_HIDDEN.into()));
    }
    if let Some(result) = mac::handle(method, &params) {
        return result
            .map(|status| {
                ctx.alarm.observe(&status);
                link_sessions(ctx, status)
            })
            .map_err(|failure| (failure.status(), failure.message()));
    }
    match METHODS.iter().copied().find(|known| *known == method) {
        Some(method) => forward(ctx, method, params),
        None => Err((404, "unknown method".into())),
    }
}

/// Notifications: the page asks for the signing key, then hands over or
/// withdraws this phone's subscription.
fn answer_push(
    ctx: &ServeContext,
    method: &str,
    params: &Value,
    device: &str,
) -> Option<Result<Value, (u16, String)>> {
    let mut push = ctx.push.lock().expect("mobile push poisoned");
    let result = match method {
        "push.key" => push
            .public_key()
            .map(|key| json!({ "key": key }))
            .map_err(|error| (500, error.to_string())),
        "push.subscribe" => push
            .subscribe(device, params)
            .map(|()| json!({ "ok": true }))
            .map_err(|error| (400, error.to_string())),
        "push.unsubscribe" => Ok(json!({ "removed": push.unsubscribe(device) })),
        "push.prefs" => push
            .set_prefs(device, params)
            .map(|()| json!({ "ok": true }))
            .map_err(|error| (400, error.to_string())),
        _ => return None,
    };
    Some(result)
}

/// Swaps each session's pid for the pane it runs in, when that is one of
/// Terax's terminals, so the phone can open it, or else for the name of the
/// app it runs in. Pids never reach the phone.
fn link_sessions(ctx: &ServeContext, status: Value) -> Value {
    let shells = ctx
        .app
        .try_state::<crate::modules::pty::PtyState>()
        .map(|state| state.shell_panes())
        .unwrap_or_default();
    let private = ctx
        .state
        .0
        .private_panes
        .lock()
        .expect("mobile private panes poisoned")
        .clone();
    link_sessions_with(
        status,
        &private,
        |pid| process::pane_of(pid, &shells, process::parent_pid),
        |pid| process::app_of(pid, process::parent_pid, process::process_path),
    )
}

/// Sessions running in a private tab are dropped: private tabs never leave the machine.
fn link_sessions_with(
    mut status: Value,
    private: &HashSet<u32>,
    pane_of: impl Fn(u32) -> Option<u32>,
    app_of: impl Fn(u32) -> Option<String>,
) -> Value {
    let Some(sessions) = status.get_mut("sessions").and_then(Value::as_array_mut) else {
        return status;
    };
    sessions.retain_mut(|session| {
        let Some(session) = session.as_object_mut() else {
            return true;
        };
        let pid = session
            .remove("pid")
            .and_then(|pid| pid.as_u64())
            .and_then(|pid| u32::try_from(pid).ok());
        let Some(pid) = pid else { return true };
        if let Some(leaf) = pane_of(pid) {
            if private.contains(&leaf) {
                return false;
            }
            session.insert("leaf".into(), leaf.into());
        } else if let Some(app) = app_of(pid) {
            session.insert("app".into(), app.into());
        }
        true
    });
    status
}

/// How long the window may take to answer: a `watch` waits for a change up
/// to its own limit (capped), everything else answers at once.
fn reply_timeout(method: &str, params: &Value) -> Duration {
    if method != "watch" {
        return FRONTEND_TIMEOUT;
    }
    let wait = params
        .get("wait")
        .and_then(Value::as_u64)
        .map_or(Duration::ZERO, Duration::from_millis)
        .min(MAX_WATCH);
    wait + FRONTEND_TIMEOUT
}

fn forward(ctx: &ServeContext, method: &str, params: Value) -> Result<Value, (u16, String)> {
    let inner = &ctx.state.0;
    let id = inner.next_request.fetch_add(1, Ordering::AcqRel);
    let (sender, receiver) = mpsc::sync_channel(1);
    let timeout = reply_timeout(method, &params);
    {
        let mut pending = inner.pending.lock().expect("mobile pending poisoned");
        if pending.len() >= MAX_PENDING {
            return Err((429, "too many pending requests".into()));
        }
        pending.insert(
            id,
            PendingReply {
                sender,
                watch: method == "watch",
            },
        );
    }
    let payload = json!({ "id": id, "method": method, "params": params });
    if ctx.app.emit_to("main", REQUEST_EVENT, payload).is_err() {
        inner
            .pending
            .lock()
            .expect("mobile pending poisoned")
            .remove(&id);
        return Err((502, "Terax window unavailable".into()));
    }
    match receiver.recv_timeout(timeout) {
        Ok(reply) if reply.ok => Ok(reply.result),
        Ok(reply) => Err((400, reply.error.unwrap_or_else(|| "request failed".into()))),
        Err(_) => {
            inner
                .pending
                .lock()
                .expect("mobile pending poisoned")
                .remove(&id);
            Err((504, "Terax window did not respond".into()))
        }
    }
}

#[cfg(all(test, unix))]
mod tests {
    use super::*;

    #[test]
    fn every_icon_the_page_names_is_served_as_a_png() {
        let manifest: Value = serde_json::from_str(MANIFEST).expect("manifest is JSON");
        let mut named: Vec<String> = manifest["icons"]
            .as_array()
            .expect("manifest icons")
            .iter()
            .map(|icon| icon["src"].as_str().expect("icon src").to_string())
            .collect();
        for page in [INDEX_HTML, SERVICE_WORKER_JS] {
            for piece in page.split('"').filter(|piece| piece.ends_with(".png")) {
                named.push(piece.to_string());
            }
        }
        assert!(named.len() >= 6, "{named:?}");
        for path in named {
            let bytes = page_image(&path).unwrap_or_else(|| panic!("{path} is not served"));
            assert!(
                bytes.starts_with(b"\x89PNG\r\n\x1a\n"),
                "{path} is not a PNG"
            );
        }
        assert!(page_image("/../icon-192.png").is_none());
    }

    #[test]
    fn every_agent_icon_the_service_worker_names_is_served() {
        let list = SERVICE_WORKER_JS
            .split("const AGENT_ICONS = [")
            .nth(1)
            .and_then(|rest| rest.split(']').next())
            .expect("sw.js lists AGENT_ICONS");
        let names: Vec<&str> = list
            .split(',')
            .map(|name| name.trim().trim_matches('"'))
            .filter(|name| !name.is_empty())
            .collect();
        assert!(names.len() >= 10, "{names:?}");
        for name in names {
            let bytes = page_image(&format!("/agent-{name}.png"))
                .unwrap_or_else(|| panic!("agent-{name}.png is not served"));
            assert!(bytes.starts_with(b"\x89PNG\r\n\x1a\n"));
        }
    }

    #[test]
    fn only_a_watch_waits_longer_and_never_past_its_cap() {
        assert_eq!(
            reply_timeout("screen", &json!({ "wait": 20_000 })),
            FRONTEND_TIMEOUT
        );
        assert_eq!(
            reply_timeout("watch", &json!({ "wait": 20_000 })),
            Duration::from_secs(20) + FRONTEND_TIMEOUT
        );
        assert_eq!(
            reply_timeout("watch", &json!({ "wait": 999_999_999 })),
            MAX_WATCH + FRONTEND_TIMEOUT
        );
        assert_eq!(
            reply_timeout("watch", &json!({ "wait": "x" })),
            FRONTEND_TIMEOUT
        );
    }

    #[test]
    fn a_farewell_answers_only_waiting_watches() {
        let state = MobileState::default();
        let (watch, watched) = mpsc::sync_channel(1);
        let (other, untouched) = mpsc::sync_channel(1);
        {
            let mut pending = state.0.pending.lock().unwrap();
            pending.insert(
                1,
                PendingReply {
                    sender: watch,
                    watch: true,
                },
            );
            pending.insert(
                2,
                PendingReply {
                    sender: other,
                    watch: false,
                },
            );
        }
        assert_eq!(state.farewell(Farewell::Sleep), 1);
        assert_eq!(
            watched.try_recv().unwrap().result,
            json!({ "farewell": "sleep" })
        );
        assert!(untouched.try_recv().is_err());
        assert_eq!(state.0.pending.lock().unwrap().len(), 1);
        assert_eq!(state.farewell(Farewell::Closed), 0);
    }

    #[test]
    fn sessions_in_private_panes_never_reach_the_phone() {
        let status = json!({ "sessions": [
            { "pid": 10, "name": "open" },
            { "pid": 20, "name": "secret", "detail": "question" },
            { "pid": 30, "name": "elsewhere" },
            { "name": "no pid" },
        ] });
        let private = HashSet::from([2]);
        let linked = link_sessions_with(
            status,
            &private,
            |pid| match pid {
                10 => Some(1),
                20 => Some(2),
                _ => None,
            },
            |pid| (pid == 30).then(|| "iTerm".to_string()),
        );
        assert_eq!(
            linked,
            json!({ "sessions": [
                { "name": "open", "leaf": 1 },
                { "name": "elsewhere", "app": "iTerm" },
                { "name": "no pid" },
            ] })
        );
    }

    fn post(path: &str, header: Option<(&str, &str)>, body: &[u8]) -> http::Request {
        let header = header
            .map(|(name, value)| format!("{name}: {value}\r\n"))
            .unwrap_or_default();
        let mut raw = format!(
            "POST {path} HTTP/1.1\r\nUser-Agent: Mozilla/5.0 (iPhone; CPU iPhone OS 18_0 like Mac OS X) Safari/604.1\r\n{header}Content-Length: {}\r\n\r\n",
            body.len()
        )
        .into_bytes();
        raw.extend_from_slice(body);
        http::read_request(&mut BufReader::new(raw.as_slice())).expect("request parses")
    }

    #[test]
    fn http_requests_pair_open_a_session_and_reach_a_method() {
        use pairing::tests::client_handshake;

        let auth = Mutex::new(Auth::default());
        let key = lock(&auth).new_pairing(1_000).unwrap();
        let (device, device_secret) = client_handshake(&key, "terax/pair/v1", |body| {
            pair_request(&auth, &post("/api/pair", None, &body), 2_000)
        })
        .unwrap();
        assert!(
            lock(&auth).devices(2_000).is_empty(),
            "listed once it opens a session"
        );

        let context = format!("terax/session/v1/{device}");
        assert_eq!(
            client_handshake(&device_secret, &context, |body| {
                session_request(&auth, &post("/api/session", None, &body), 2_000)
            })
            .err(),
            Some(Denied::Unauthorized),
            "the device header is required"
        );
        let (session, session_key) = client_handshake(&device_secret, &context, |body| {
            session_request(
                &auth,
                &post("/api/session", Some(("X-Terax-Device", &device)), &body),
                2_000,
            )
        })
        .unwrap();

        assert_eq!(lock(&auth).devices(2_000)[0].label, "iPhone \u{b7} Safari");

        let body = crypto::seal(
            &session_key,
            crypto::counter_nonce(1, 1),
            format!("terax/rpc/v1/{session}").as_bytes(),
            br#"{"m":"list","p":{}}"#,
        );
        assert!(matches!(
            rpc_request(
                &auth,
                &post("/api/rpc", Some(("X-Terax-Session", "../x")), &body),
                3_000
            ),
            Err(Denied::Unauthorized)
        ));
        let request = rpc_request(
            &auth,
            &post("/api/rpc", Some(("x-terax-session", &session)), &body),
            3_000,
        )
        .unwrap();
        assert_eq!(request.method, "list");
        assert!(
            matches!(
                rpc_request(
                    &auth,
                    &post("/api/rpc", Some(("X-Terax-Session", &session)), &body),
                    3_000
                ),
                Err(Denied::Unauthorized)
            ),
            "a replayed request is refused"
        );
    }
}
