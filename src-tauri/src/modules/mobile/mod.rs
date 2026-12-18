//! Phone access: a loopback-only HTTP server that serves a small web client
//! and proxies a fixed set of terminal methods to the main window. Remote
//! reach is a cloudflared quick tunnel. The link's URL fragment carries a one-time
//! pairing key and every request is sealed end to end (`pairing.rs`), so the
//! tunnel relays only ciphertext.

mod alarm;
mod crypto;
mod dedupe;
mod http;
pub(crate) mod mac;
mod pairing;
pub(crate) mod process;
mod push;
mod tmux;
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
/// How long a state-changing request the window did not answer in time is
/// still waited for, so a retry of it is not run a second time meanwhile.
const LATE_REPLY: Duration = Duration::from_secs(60);
/// Longest a phone's `watch` may wait for a change before it is answered as unchanged.
const MAX_WATCH: Duration = Duration::from_secs(25);
const IO_TIMEOUT: Duration = Duration::from_secs(10);
/// Longest a client may take to send a whole request, however it paces the bytes.
const REQUEST_DEADLINE: Duration = Duration::from_secs(20);
/// After a failed accept (out of descriptors), the pause before the next try.
const ACCEPT_BACKOFF_MIN: Duration = Duration::from_millis(50);
const ACCEPT_BACKOFF_MAX: Duration = Duration::from_secs(1);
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
    /// Phones unpaired because their page was not opened for a day.
    expired: Vec<pairing::ExpiredDevice>,
    /// Paired phones alerts are not reaching, and why.
    alert_trouble: Vec<push::AlertTrouble>,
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
    /// Part of the request reached the terminal before a later part was
    /// refused: it may have run, so its id is never freed for a retry.
    #[serde(default)]
    partial: bool,
}

/// What the phone hears about a request that only partly reached the terminal.
const PARTIAL: &str = "Only part of it reached the terminal, so it may have run. Check the terminal before sending it again.";

struct Server {
    generation: u64,
    stop: Arc<AtomicBool>,
    port: u16,
    last_client_ms: Arc<AtomicU64>,
    tunnel: TunnelInfo,
    child: Option<Child>,
    auth: Arc<Mutex<Auth>>,
    push: Arc<Mutex<push::Push>>,
    dedupe: Arc<Mutex<dedupe::Dedupe>>,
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
    /// The phone that asked.
    device: String,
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

impl Default for Inner {
    fn default() -> Self {
        Self {
            server: Mutex::default(),
            pending: Mutex::default(),
            next_request: AtomicU64::default(),
            generation: AtomicU64::default(),
            // Hidden until the window reports the stored choice, so a launch never shares
            // MenuTools data the user turned off.
            mac_hidden: Arc::new(AtomicBool::new(true)),
            private_panes: Mutex::default(),
        }
    }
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

    /// A removed phone's waiting watches end now; `rpc` then answers them
    /// unsealed, as any request from an unknown phone.
    fn end_watches_of(&self, device: &str) -> usize {
        let senders: Vec<SyncSender<FrontendReply>> = {
            let mut pending = self.0.pending.lock().expect("mobile pending poisoned");
            let ids: Vec<u64> = pending
                .iter()
                .filter(|(_, entry)| entry.watch && entry.device == device)
                .map(|(id, _)| *id)
                .collect();
            ids.iter()
                .filter_map(|id| pending.remove(id))
                .map(|entry| entry.sender)
                .collect()
        };
        senders
            .into_iter()
            .filter(|sender| {
                sender
                    .send(FrontendReply {
                        ok: false,
                        result: Value::Null,
                        error: Some("this phone was removed".into()),
                        partial: false,
                    })
                    .is_ok()
            })
            .count()
    }

    /// Answers the waiting watches of these phones with a nudge, which carries
    /// the alerts their page may show and prove it showed (see `with_push_news`).
    fn nudge_watches(&self, devices: &[String]) -> usize {
        if devices.is_empty() {
            return 0;
        }
        let senders: Vec<SyncSender<FrontendReply>> = {
            let mut pending = self.0.pending.lock().expect("mobile pending poisoned");
            let ids: Vec<u64> = pending
                .iter()
                .filter(|(_, entry)| entry.watch && devices.contains(&entry.device))
                .map(|(id, _)| *id)
                .collect();
            ids.iter()
                .filter_map(|id| pending.remove(id))
                .map(|entry| entry.sender)
                .collect()
        };
        senders
            .into_iter()
            .filter(|sender| {
                sender
                    .send(FrontendReply {
                        ok: true,
                        result: json!({ "unchanged": true, "nudge": true }),
                        error: None,
                        partial: false,
                    })
                    .is_ok()
            })
            .count()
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
                        partial: false,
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
            expired: Vec::new(),
            alert_trouble: Vec::new(),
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
        alert_trouble: server
            .push
            .lock()
            .expect("mobile push poisoned")
            .troubles(&auth.devices(now)),
        devices: auth.devices(now),
        expired: auth.notices(),
        last_client_ms: match server.last_client_ms.load(Ordering::Acquire) {
            0 => None,
            ms => Some(ms),
        },
    }
}

fn stop_server(mut server: Server) {
    server.stop.store(true, Ordering::Release);
    server.alarm.stop();
    server.push.lock().expect("mobile push poisoned").stop();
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
    fn current(&self) -> bool {
        self.state
            .0
            .server
            .lock()
            .expect("mobile server poisoned")
            .as_ref()
            .is_some_and(|server| server.generation == self.generation)
    }

    /// Shows the link once the tunnel's address resolves publicly and serves the page. If that
    /// cannot be confirmed in time it is shown anyway, with a note, rather than never.
    fn confirm(self, url: String) {
        tauri::async_runtime::spawn(async move {
            let outcome = tunnel::wait_reachable(&url, || self.current()).await;
            if let Err(reason) = &outcome {
                log::warn!("phone access: could not confirm the tunnel address works: {reason}");
            }
            self.update(|server| {
                if server.tunnel.state != TunnelState::Starting
                    || server.tunnel.public_url.as_deref() != Some(url.as_str())
                {
                    return;
                }
                server.tunnel.state = TunnelState::Ready;
                server.tunnel.error = outcome.err().map(|reason| {
                    format!("Terax could not confirm this address works yet ({reason}). If the phone cannot open it, turn phone access off and on for a new one.")
                });
                server.refresh_pairing(now_ms());
            });
        });
    }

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
                        // Still starting: the link is shown only once the address works.
                        server.tunnel = TunnelInfo {
                            state: TunnelState::Starting,
                            public_url: Some(url.clone()),
                            error: None,
                        };
                        fresh = true;
                    }
                }
                if fresh {
                    emit_status(&reach.app, &reach.state);
                    reach.clone().confirm(url);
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
    {
        // The panel and the header dot follow alert trouble as it changes.
        let (app, state) = (app.clone(), state.clone());
        push.lock()
            .expect("mobile push poisoned")
            .set_notify(Arc::new(move || emit_status(&app, &state)));
    }
    let dedupe = Arc::new(Mutex::new(dedupe::Dedupe::default()));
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
    // From here on every early return must stop the alarm thread, which nothing else owns yet.

    {
        let ctx = ServeContext {
            app: app.clone(),
            state: state.clone(),
            auth: auth.clone(),
            push: push.clone(),
            dedupe: dedupe.clone(),
            alarm: alarm_watch.clone(),
            stop: stop.clone(),
            last_client_ms: last_client_ms.clone(),
            active: Arc::new(AtomicUsize::new(0)),
        };
        thread::Builder::new()
            .name("terax-mobile-listener".into())
            .stack_size(256 * 1024)
            .spawn(move || accept_loop(listener, ctx))
            .map_err(|error| {
                alarm_watch.stop();
                format!("spawn phone access listener: {error}")
            })?;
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
        dedupe,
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
            .push
            .lock()
            .expect("mobile push poisoned")
            .forget_device(&device);
        lock(&server.auth).revoke(&device);
        server
            .dedupe
            .lock()
            .expect("mobile dedupe poisoned")
            .forget_device(&device);
    }
    state.end_watches_of(&device);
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

/// An agent alert from the window. Sent to subscribed phones that are paired:
/// at once to those away from the page; to those that seem to look it is
/// offered in their replies (a waiting watch is answered at once) and pushed
/// after a short grace unless their page proves it showed that alert. Nothing
/// happens while phone access is off.
#[tauri::command]
pub async fn mobile_push(
    state: tauri::State<'_, MobileState>,
    alert: push::Alert,
) -> Result<(), String> {
    let now = now_ms();
    // Only the handles are taken under the server lock; building the push
    // client, planning and any status the change emits happen outside it.
    let (auth, push) = {
        let guard = state.0.server.lock().expect("mobile server poisoned");
        let Some(server) = guard.as_ref() else {
            return Ok(());
        };
        (server.auth.clone(), server.push.clone())
    };
    push::prepare_client(&push);
    if let Some(farewell) = push::sweep_expired(&auth, &push, now) {
        tauri::async_runtime::spawn(push::deliver_farewell(auth.clone(), push.clone(), farewell));
    }
    let devices = lock(&auth).devices(now);
    let planned = push::with_push(&push, |push| push.plan(&alert, &devices, now));
    if let Some(delivery) = planned {
        state.nudge_watches(&delivery.deferred_devices());
        push::deliver(push, delivery, move |device, alert| {
            lock(&auth).saw_alert(device, alert)
        })
        .await;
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
    dedupe: Arc<Mutex<dedupe::Dedupe>>,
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

/// The pause after `failures` accept errors in a row: short at first, then
/// longer, so running out of descriptors does not spin a core.
fn accept_backoff(failures: u32) -> Duration {
    ACCEPT_BACKOFF_MIN
        .saturating_mul(1 << failures.saturating_sub(1).min(5))
        .min(ACCEPT_BACKOFF_MAX)
}

fn accept_loop(listener: TcpListener, ctx: ServeContext) {
    let mut failures = 0u32;
    for incoming in listener.incoming() {
        if ctx.stop.load(Ordering::Acquire) {
            break;
        }
        let mut stream = match incoming {
            Ok(stream) => {
                failures = 0;
                stream
            }
            Err(error) => {
                failures = failures.saturating_add(1);
                if failures == 1 {
                    log::warn!("mobile: accept failed: {error}");
                }
                thread::sleep(accept_backoff(failures));
                continue;
            }
        };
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
    let _ = stream.set_write_timeout(Some(IO_TIMEOUT));
    let read = http::read_request(&mut BufReader::new(http::Deadline::new(
        &stream,
        REQUEST_DEADLINE,
        IO_TIMEOUT,
    )));
    let request = match read {
        Ok(request) => request,
        Err(http::HttpError::Closed | http::HttpError::TimedOut) => return,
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
        Denied::Stale => (409, TEXT, b"stale handshake".as_slice().into()),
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

/// The reply `answer` builds, plus what push has for this phone, read after
/// it ran so a watch a new alert answered carries that alert: `alerts`, the
/// alerts its page may show and then prove it showed by id, and `pg` when
/// Terax holds no subscription for it, so a page with alerts on hands one over.
fn with_push_news(push: &Mutex<push::Push>, device: &str, answer: impl FnOnce() -> Value) -> Value {
    let mut outcome = answer();
    let push = push.lock().expect("mobile push poisoned");
    let alerts = push.shown_alerts(device);
    if !alerts.is_empty() {
        outcome["alerts"] = Value::Array(alerts);
    }
    if push.needs_subscription(device) {
        outcome["pg"] = json!(true);
    }
    outcome
}

/// A refused request as the page reads it. One that only partly ran carries
/// the code the page shows as "may have run".
fn refusal(status: u16, error: &str) -> Value {
    let mut refused = json!({ "ok": false, "status": status, "error": error });
    if error == PARTIAL {
        refused["code"] = json!("unconfirmed");
    }
    refused
}

/// Replies to authenticated requests are sealed whatever the outcome, so the
/// tunnel cannot tell a failed command from a successful one.
fn rpc(request: &http::Request, ctx: &ServeContext) -> Reply {
    let request = match rpc_request(&ctx.auth, request, now_ms()) {
        Ok(request) => request,
        Err(error) => return denied(error),
    };
    ctx.last_client_ms.store(now_ms(), Ordering::Release);
    let pairing::Request {
        method,
        params,
        reply,
        device,
        request_id,
    } = request;
    let outcome = with_push_news(&ctx.push, &device, || {
        match Ticket::begin(&ctx.dedupe, &device, request_id, &method, now_ms()) {
            Err(early) => early,
            Ok(mut ticket) => {
                let watch = (method == "watch").then(|| WatchHold::new(&ctx.auth, &device));
                let result = answer(ctx, &method, params, &device, &mut ticket);
                drop(watch);
                if let Some(ticket) = ticket {
                    ticket.finish(&result, now_ms());
                }
                match result {
                    Ok(result) => json!({ "ok": true, "result": result }),
                    Err((status, error)) => refusal(status, &error),
                }
            }
        }
    });
    // Removed while it waited: the phone learns it the way any unknown phone does.
    if !lock(&ctx.auth).is_paired(&device) {
        return denied(Denied::Unauthorized);
    }
    (
        200,
        SEALED,
        reply.seal(outcome.to_string().as_bytes()).into(),
    )
}

/// A state-changing request with the page's id, held in the dedupe map from
/// before it runs until its outcome is known. One dropped unsettled (a panic
/// while answering, a waiter thread that could not start) leaves the id
/// unconfirmed: a retry is refused, never run a second time.
struct Ticket {
    dedupe: Arc<Mutex<dedupe::Dedupe>>,
    device: String,
    id: String,
    settled: bool,
}

impl Ticket {
    /// `Ok(None)` runs a request that needs no dedupe, `Ok(Some)` runs one that
    /// holds its id, `Err` is the answer to a repeat, without running it.
    fn begin(
        dedupe: &Arc<Mutex<dedupe::Dedupe>>,
        device: &str,
        id: Option<String>,
        method: &str,
        now: u64,
    ) -> Result<Option<Ticket>, Value> {
        let Some(id) = id.filter(|_| dedupe::DEDUPED.contains(&method)) else {
            return Ok(None);
        };
        let begun = dedupe
            .lock()
            .expect("mobile dedupe poisoned")
            .begin(device, &id, method, now);
        let refused = |code: &str, status: u16, error: &str| json!({ "ok": false, "status": status, "error": error, "code": code });
        match begun {
            dedupe::Begin::Run => Ok(Some(Ticket {
                dedupe: dedupe.clone(),
                device: device.to_string(),
                id,
                settled: false,
            })),
            dedupe::Begin::Done(result) => Err(json!({ "ok": true, "result": result })),
            dedupe::Begin::Running => Err(refused("sending", 409, "Still sending")),
            dedupe::Begin::Unconfirmed => Err(refused(
                "unconfirmed",
                409,
                "Terax did not confirm it ran. Check the terminal before sending it again.",
            )),
            dedupe::Begin::Mismatch => Err(refused("mismatch", 400, "request id reused")),
        }
    }

    fn dedupe(&self) -> std::sync::MutexGuard<'_, dedupe::Dedupe> {
        // A panic elsewhere must not leave this id running: settle it even then.
        self.dedupe
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
    }

    fn finish(mut self, result: &Result<Value, (u16, String)>, now: u64) {
        self.settled = true;
        self.dedupe()
            .finish(&self.device, &self.id, result.as_ref().ok(), now);
    }

    fn unconfirmed(mut self, now: u64) {
        self.settled = true;
        self.dedupe().unconfirmed(&self.device, &self.id, now);
    }
}

impl Drop for Ticket {
    fn drop(&mut self) {
        if !self.settled {
            self.dedupe().unconfirmed(&self.device, &self.id, now_ms());
        }
    }
}

/// Marks a phone as looking at its page while one of its watches waits, so
/// alerts are not pushed to a phone that shows them already.
struct WatchHold<'a> {
    auth: &'a Mutex<Auth>,
    device: &'a str,
}

impl<'a> WatchHold<'a> {
    fn new(auth: &'a Mutex<Auth>, device: &'a str) -> Self {
        lock(auth).begin_watch(device);
        Self { auth, device }
    }
}

impl Drop for WatchHold<'_> {
    fn drop(&mut self) {
        if let Ok(mut auth) = self.auth.lock() {
            auth.end_watch(self.device, now_ms());
        }
    }
}

/// `mac.*` methods are answered here from MenuTools; terminal methods go to the window.
fn answer(
    ctx: &ServeContext,
    method: &str,
    params: Value,
    device: &str,
    ticket: &mut Option<Ticket>,
) -> Result<Value, (u16, String)> {
    if let Some(result) = answer_push(ctx, method, &params, device) {
        return result;
    }
    // `open_request` already marked the phone away, in the order the page sent it.
    if method == pairing::AWAY_METHOD {
        return Ok(json!({ "ok": true }));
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
        Some(method) => forward(ctx, method, params, device, ticket),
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
    if !method.starts_with("push.") {
        return None;
    }
    // Handing over or withdrawing a subscription can clear the panel's alert trouble.
    push::with_push(&ctx.push, |push| {
        answer_push_with(push, method, params, device)
    })
}

fn answer_push_with(
    push: &mut push::Push,
    method: &str,
    params: &Value,
    device: &str,
) -> Option<Result<Value, (u16, String)>> {
    let result = match method {
        "push.key" => push
            .public_key()
            .map(|key| json!({ "key": key }))
            .map_err(|error| (500, error.to_string())),
        // `gone`: the page handed over the subscription its push service dropped; it makes a new one.
        "push.subscribe" => push
            .subscribe(device, params)
            .map(|stored| {
                if stored {
                    json!({ "ok": true })
                } else {
                    json!({ "gone": true })
                }
            })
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
    let mut resolver = tmux::Resolver::new(&shells, &private);
    link_sessions_with(status, &private, |pid| resolver.place(pid))
}

/// Sessions running in a private tab are dropped: private tabs never leave the
/// machine. A session in tmux is placed by the clients showing its tmux
/// session (`tmux::place_in`): dropped if any of them is, or ever was, in a
/// private pane, else linked to the most recently active client's pane. A tmux
/// session that cannot be shown to have stayed out of private panes (a client
/// over ssh, no answer, detached without a seen public attach) is always
/// dropped. While any private tab exists other sessions fail closed too: one
/// that leads neither to an open Terax pane nor an app's own process (another
/// multiplexer, a daemon, no pid) could be in that tab and is dropped.
fn link_sessions_with(
    mut status: Value,
    private: &HashSet<u32>,
    mut place: impl FnMut(u32) -> process::Place,
) -> Value {
    let Some(sessions) = status.get_mut("sessions").and_then(Value::as_array_mut) else {
        return status;
    };
    let unknown_kept = private.is_empty();
    sessions.retain_mut(|session| {
        let Some(session) = session.as_object_mut() else {
            return unknown_kept;
        };
        let pid = session
            .remove("pid")
            .and_then(|pid| pid.as_u64())
            .and_then(|pid| u32::try_from(pid).ok());
        let Some(pid) = pid else {
            return unknown_kept;
        };
        match place(pid) {
            process::Place::Pane(leaf) => {
                if private.contains(&leaf) {
                    return false;
                }
                session.insert("leaf".into(), leaf.into());
            }
            process::Place::App(app) => {
                session.insert("app".into(), app.into());
            }
            process::Place::Detached => {}
            process::Place::Private | process::Place::Withheld => return false,
            process::Place::Unknown => return unknown_kept,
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

fn forward(
    ctx: &ServeContext,
    method: &str,
    params: Value,
    device: &str,
    ticket: &mut Option<Ticket>,
) -> Result<Value, (u16, String)> {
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
                device: device.to_string(),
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
        Ok(reply) => window_reply(reply, ticket),
        Err(_) => {
            // The window may still run it: its id stays taken until the late answer.
            if let Some(ticket) = ticket.take() {
                let state = ctx.state.clone();
                let waiting = thread::Builder::new()
                    .name("terax-mobile-late".into())
                    .stack_size(128 * 1024)
                    .spawn(move || await_late_reply(&state, id, &receiver, ticket, LATE_REPLY));
                if waiting.is_ok() {
                    return Err((504, "Terax window did not respond yet".into()));
                }
                // The ticket went down with the failed spawn, which left its id unconfirmed.
            }
            inner
                .pending
                .lock()
                .expect("mobile pending poisoned")
                .remove(&id);
            Err((504, "Terax window did not respond".into()))
        }
    }
}

/// The window's answer in time. One that only partly ran leaves its id
/// unconfirmed, so a retry is refused instead of run again.
fn window_reply(reply: FrontendReply, ticket: &mut Option<Ticket>) -> Result<Value, (u16, String)> {
    if reply.partial {
        if let Some(ticket) = ticket.take() {
            ticket.unconfirmed(now_ms());
        }
    }
    reply_result(reply)
}

fn reply_result(reply: FrontendReply) -> Result<Value, (u16, String)> {
    if reply.partial {
        Err((409, PARTIAL.into()))
    } else if reply.ok {
        Ok(reply.result)
    } else {
        Err((400, reply.error.unwrap_or_else(|| "request failed".into())))
    }
}

/// Settles a state-changing request the window answered late: its result is
/// kept for a retry, a failure frees the id, and no answer at all marks it
/// unconfirmed so a retry is refused instead of run twice.
fn await_late_reply(
    state: &MobileState,
    id: u64,
    receiver: &mpsc::Receiver<FrontendReply>,
    ticket: Ticket,
    wait: Duration,
) {
    match receiver.recv_timeout(wait) {
        Ok(reply) if reply.partial => ticket.unconfirmed(now_ms()),
        Ok(reply) => ticket.finish(&reply_result(reply), now_ms()),
        Err(_) => {
            state
                .0
                .pending
                .lock()
                .expect("mobile pending poisoned")
                .remove(&id);
            ticket.unconfirmed(now_ms());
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
                    device: "a".into(),
                },
            );
            pending.insert(
                2,
                PendingReply {
                    sender: other,
                    watch: false,
                    device: "a".into(),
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

    fn sessions() -> Value {
        json!({ "sessions": [
            { "pid": 10, "name": "open" },
            { "pid": 20, "name": "secret", "detail": "question" },
            { "pid": 30, "name": "elsewhere" },
            { "pid": 40, "name": "unknown" },
            { "pid": 50, "name": "was private" },
            { "pid": 60, "name": "detached" },
            { "pid": 70, "name": "withheld" },
            { "name": "no pid" },
        ] })
    }

    fn link(private: &HashSet<u32>) -> Value {
        link_sessions_with(sessions(), private, |pid| match pid {
            10 => process::Place::Pane(1),
            20 => process::Place::Pane(2),
            30 => process::Place::App("iTerm".into()),
            50 => process::Place::Private,
            60 => process::Place::Detached,
            70 => process::Place::Withheld,
            _ => process::Place::Unknown,
        })
    }

    #[test]
    fn sessions_in_private_panes_never_reach_the_phone() {
        assert_eq!(
            link(&HashSet::from([2])),
            json!({ "sessions": [
                { "name": "open", "leaf": 1 },
                { "name": "elsewhere", "app": "iTerm" },
                { "name": "detached" },
            ] }),
            "with a private tab open, sessions that cannot be placed are dropped"
        );
        assert_eq!(
            link(&HashSet::new()),
            json!({ "sessions": [
                { "name": "open", "leaf": 1 },
                { "name": "secret", "detail": "question", "leaf": 2 },
                { "name": "elsewhere", "app": "iTerm" },
                { "name": "unknown" },
                { "name": "detached" },
                { "name": "no pid" },
            ] }),
            "a session once shown in a private pane, or withheld by tmux, stays dropped \
             with no private tab open"
        );
    }

    /// The real placement over a fake process tree: an agent whose binary lives
    /// in an app bundle, inside tmux, shown by a tmux client in a private pane.
    #[test]
    fn an_app_bundle_inside_tmux_does_not_place_the_session() {
        let parents = HashMap::from([
            (500, 400),
            (400, 300),
            (300, 1),
            (700, 600),
            (600, 1),
            (800, 900),
            (900, 1),
        ]);
        let paths = HashMap::from([
            (500, "/Applications/Cursor.app/Contents/Resources/bin/agent"),
            (400, "/bin/zsh"),
            (300, "/opt/homebrew/bin/tmux"),
            (700, "/opt/homebrew/bin/tmux"),
            (800, "/opt/homebrew/bin/tmux"),
            (900, "/usr/sbin/sshd"),
        ]);
        let shells = [(600, 7)];
        let walk = |pid: u32| {
            process::ancestry(
                pid,
                &shells,
                |pid| parents.get(&pid).copied(),
                |pid| paths.get(&pid).map(|path| path.to_string()),
            )
        };
        let server = tmux::ServerId {
            pid: 300,
            started: 1,
        };
        let link_with =
            |panes: &str, clients: &str, private: &HashSet<u32>, memory: &mut tmux::Memory| {
                let snapshot =
                    tmux::parse_snapshot(&format!("S 300\nP 400 $0 {panes}\n{clients}")).unwrap();
                link_sessions_with(
                    json!({ "sessions": [{ "pid": 500, "name": "agent" }] }),
                    private,
                    |pid| match walk(pid) {
                        process::Ancestry::Tmux { root, .. } => {
                            tmux::observe(&snapshot, server, private, memory, walk);
                            tmux::place_in(root, &snapshot, server, private, memory, walk)
                        }
                        other => panic!("placed outside tmux: {other:?}"),
                    },
                )
            };
        let none = json!({ "sessions": [] });
        let shown = json!({ "sessions": [{ "name": "agent" }] });
        let private = HashSet::from([7]);
        let public = HashSet::new();

        let mut memory = tmux::Memory::default();
        assert_eq!(
            link_with("100", "C 700 $0 1 100\n", &private, &mut memory),
            none
        );
        assert_eq!(
            link_with("100", "", &public, &mut memory),
            none,
            "detached after its private tab closed"
        );

        let mut memory = tmux::Memory::default();
        assert_eq!(
            link_with("100", "", &public, &mut memory),
            none,
            "started privately and detached before any status: never seen public"
        );

        let mut memory = tmux::Memory::default();
        assert_eq!(
            link_with("100", "C 800 $0 1 100\n", &private, &mut memory),
            none,
            "a client reached over ssh"
        );
        assert_eq!(
            link_with("100", "C 800 $0 1 100\n", &public, &mut memory),
            none,
            "a client reached over ssh is withheld without a private tab too"
        );

        let mut memory = tmux::Memory::default();
        assert_eq!(
            link_with("100", "C 700 $0 1 100\n", &public, &mut memory),
            json!({ "sessions": [{ "name": "agent", "leaf": 7 }] })
        );
        assert_eq!(
            link_with("100", "", &public, &mut memory),
            shown,
            "detached with no attach since the public one"
        );
        assert_eq!(link_with("100", "", &private, &mut memory), shown);
        assert_eq!(
            link_with("105", "", &public, &mut memory),
            none,
            "attached since we looked, from wherever, then detached"
        );
    }

    #[test]
    fn a_removed_phone_has_its_waiting_watch_answered() {
        let state = MobileState::default();
        let (mine, answered) = mpsc::sync_channel(1);
        let (theirs, untouched) = mpsc::sync_channel(1);
        {
            let mut pending = state.0.pending.lock().unwrap();
            pending.insert(
                1,
                PendingReply {
                    sender: mine,
                    watch: true,
                    device: "gone".into(),
                },
            );
            pending.insert(
                2,
                PendingReply {
                    sender: theirs,
                    watch: true,
                    device: "kept".into(),
                },
            );
        }
        assert_eq!(state.end_watches_of("gone"), 1);
        assert!(!answered.try_recv().unwrap().ok);
        assert!(untouched.try_recv().is_err());
        assert_eq!(state.0.pending.lock().unwrap().len(), 1);
    }

    #[test]
    fn a_deferred_alert_answers_only_the_watches_of_its_phones() {
        let state = MobileState::default();
        let mut receivers = Vec::new();
        {
            let mut pending = state.0.pending.lock().unwrap();
            for (id, device, watch) in [
                (1, "looking", true),
                (2, "looking", false),
                (3, "other", true),
            ] {
                let (sender, receiver) = mpsc::sync_channel(1);
                pending.insert(
                    id,
                    PendingReply {
                        sender,
                        watch,
                        device: device.into(),
                    },
                );
                receivers.push(receiver);
            }
        }
        assert_eq!(state.nudge_watches(&[]), 0);
        assert_eq!(state.nudge_watches(&["looking".to_string()]), 1);
        let reply = receivers[0].try_recv().unwrap();
        assert!(reply.ok);
        assert_eq!(reply.result, json!({ "unchanged": true, "nudge": true }));
        assert!(receivers[1].try_recv().is_err(), "a send is not a watch");
        assert!(receivers[2].try_recv().is_err());
        assert_eq!(state.0.pending.lock().unwrap().len(), 2);
    }

    const RID: &str = "0123456789abcdef0123456789abcdef";

    fn begin(dedupe: &Arc<Mutex<dedupe::Dedupe>>, method: &str) -> Result<Option<Ticket>, Value> {
        Ticket::begin(dedupe, "phone", Some(RID.into()), method, 1_000)
    }

    #[test]
    fn a_retried_request_never_runs_twice() {
        let dedupe = Arc::new(Mutex::new(dedupe::Dedupe::default()));
        let ticket = begin(&dedupe, "send").unwrap().expect("first try runs");
        let running = begin(&dedupe, "send").err().expect("in flight");
        assert_eq!(running["status"], 409);
        assert_eq!(running["code"], "sending");
        ticket.finish(&Ok(json!({ "ok": true })), 1_100);
        assert_eq!(
            begin(&dedupe, "send").err(),
            Some(json!({ "ok": true, "result": { "ok": true } })),
            "a completed send answers with its result"
        );
        assert!(
            Ticket::begin(&dedupe, "phone", None, "send", 1_200)
                .unwrap()
                .is_none(),
            "a page without ids is served as before"
        );
        assert!(
            Ticket::begin(&dedupe, "phone", Some(RID.into()), "watch", 1_200)
                .unwrap()
                .is_none(),
            "reads are not deduped"
        );
    }

    #[test]
    fn a_failed_request_runs_again_on_retry() {
        let dedupe = Arc::new(Mutex::new(dedupe::Dedupe::default()));
        let ticket = begin(&dedupe, "key").unwrap().unwrap();
        ticket.finish(&Err((400, "terminal is not available".into())), 1_100);
        assert!(begin(&dedupe, "key").unwrap().is_some());
    }

    #[test]
    fn a_late_window_answer_settles_the_id_and_silence_refuses_retries() {
        let state = MobileState::default();
        let dedupe = Arc::new(Mutex::new(dedupe::Dedupe::default()));

        let (sender, receiver) = mpsc::sync_channel(1);
        let ticket = begin(&dedupe, "open").unwrap().unwrap();
        sender
            .send(FrontendReply {
                ok: true,
                result: json!({ "leaf": 9 }),
                error: None,
                partial: false,
            })
            .unwrap();
        await_late_reply(&state, 1, &receiver, ticket, Duration::from_millis(10));
        assert_eq!(
            begin(&dedupe, "open").err().unwrap()["result"],
            json!({ "leaf": 9 })
        );

        let dedupe = Arc::new(Mutex::new(dedupe::Dedupe::default()));
        let (sender, receiver) = mpsc::sync_channel(1);
        state.0.pending.lock().unwrap().insert(
            2,
            PendingReply {
                sender,
                watch: false,
                device: "phone".into(),
            },
        );
        let ticket = begin(&dedupe, "send").unwrap().unwrap();
        await_late_reply(&state, 2, &receiver, ticket, Duration::from_millis(10));
        assert!(state.0.pending.lock().unwrap().is_empty());
        let refused = begin(&dedupe, "send").err().unwrap();
        assert_eq!(refused["code"], "unconfirmed");
        assert_eq!(refused["status"], 409);
    }

    #[test]
    fn a_ticket_dropped_unsettled_refuses_its_retry_instead_of_running_it() {
        let dedupe = Arc::new(Mutex::new(dedupe::Dedupe::default()));
        let ticket = begin(&dedupe, "send").unwrap().unwrap();
        let panicked = std::panic::catch_unwind(std::panic::AssertUnwindSafe(move || {
            let _held = ticket;
            panic!("answer failed half way");
        }));
        assert!(panicked.is_err());
        let refused = begin(&dedupe, "send").err().unwrap();
        assert_eq!(refused["code"], "unconfirmed");

        let dedupe = Arc::new(Mutex::new(dedupe::Dedupe::default()));
        let waiter = begin(&dedupe, "key").unwrap().unwrap();
        // What a waiter thread that never started does with the ticket it was given.
        drop(waiter);
        assert_eq!(begin(&dedupe, "key").err().unwrap()["code"], "unconfirmed");

        let dedupe = Arc::new(Mutex::new(dedupe::Dedupe::default()));
        begin(&dedupe, "open")
            .unwrap()
            .unwrap()
            .finish(&Ok(json!({ "leaf": 2 })), 1_100);
        assert_eq!(
            begin(&dedupe, "open").err().unwrap()["result"],
            json!({ "leaf": 2 }),
            "a settled ticket is not touched by its drop"
        );
    }

    #[test]
    fn a_reply_carries_the_alerts_planned_while_it_was_answered_and_asks_for_a_subscription() {
        let push = Mutex::new(push::Push::default());
        let outcome = with_push_news(&push, "phone", || json!({ "ok": true }));
        assert_eq!(outcome["pg"], true, "Terax holds no subscription for it");
        assert!(outcome.get("alerts").is_none());
        push.lock().unwrap().public_key().unwrap();
        let private = ring::agreement::EphemeralPrivateKey::generate(
            &ring::agreement::ECDH_P256,
            &ring::rand::SystemRandom::new(),
        )
        .unwrap();
        let subscription = json!({
            "endpoint": "https://fcm.googleapis.com/fcm/send/abc",
            "keys": {
                "p256dh": webpush::b64url_encode(private.compute_public_key().unwrap().as_ref()),
                "auth": webpush::b64url_encode(&[7u8; 16]),
            }
        });
        push.lock()
            .unwrap()
            .subscribe("phone", &subscription)
            .unwrap();
        let looking = pairing::DeviceInfo {
            id: "phone".into(),
            label: "Phone".into(),
            paired_ms: 0,
            last_seen_ms: 0,
            watching: true,
            away: false,
        };
        let outcome = with_push_news(&push, "phone", || {
            // The nudge that answers a waiting watch comes after the alert is planned.
            let alert: push::Alert = serde_json::from_value(json!({
                "kind": "attention", "title": "Claude needs your input", "leaf": 4,
            }))
            .unwrap();
            push.lock()
                .unwrap()
                .plan(&alert, std::slice::from_ref(&looking), 1_000)
                .expect("deferred");
            json!({ "ok": true, "result": { "unchanged": true, "nudge": true } })
        });
        assert!(outcome.get("pg").is_none());
        assert_eq!(outcome["alerts"][0]["leaf"], 4);
        assert!(outcome["alerts"][0]["id"].as_u64().is_some());
        assert!(
            with_push_news(&push, "other", || json!({}))
                .get("alerts")
                .is_none(),
            "only to the phone it was offered to"
        );
    }

    #[test]
    fn a_send_that_only_partly_reached_the_terminal_is_never_run_again() {
        let partial = || FrontendReply {
            ok: false,
            result: Value::Null,
            error: Some("terminal is not accepting input".into()),
            partial: true,
        };
        let dedupe = Arc::new(Mutex::new(dedupe::Dedupe::default()));
        let mut ticket = begin(&dedupe, "send").unwrap();
        let answer = window_reply(partial(), &mut ticket);
        assert_eq!(answer, Err((409, PARTIAL.into())));
        assert_eq!(refusal(409, PARTIAL)["code"], "unconfirmed");
        assert!(refusal(400, "terminal is not accepting input")
            .get("code")
            .is_none());
        assert_eq!(
            begin(&dedupe, "send").err().unwrap()["code"],
            "unconfirmed",
            "its retry is refused, not run"
        );

        let state = MobileState::default();
        let dedupe = Arc::new(Mutex::new(dedupe::Dedupe::default()));
        let (sender, receiver) = mpsc::sync_channel(1);
        let late = begin(&dedupe, "send").unwrap().unwrap();
        sender.send(partial()).unwrap();
        await_late_reply(&state, 3, &receiver, late, Duration::from_millis(10));
        assert_eq!(begin(&dedupe, "send").err().unwrap()["code"], "unconfirmed");

        let dedupe = Arc::new(Mutex::new(dedupe::Dedupe::default()));
        let mut refused = begin(&dedupe, "send").unwrap();
        let clean = FrontendReply {
            partial: false,
            ..partial()
        };
        assert_eq!(window_reply(clean, &mut refused).unwrap_err().0, 400);
        refused
            .unwrap()
            .finish(&Err((400, "refused".into())), now_ms());
        assert!(
            begin(&dedupe, "send").unwrap().is_some(),
            "a clean refusal with nothing written may be retried"
        );
    }

    #[test]
    fn the_page_puts_ids_on_exactly_the_methods_deduped_here() {
        let list = APP_JS
            .split("const DEDUPED_METHODS = [")
            .nth(1)
            .and_then(|rest| rest.split(']').next())
            .expect("app.js lists DEDUPED_METHODS");
        let names: Vec<&str> = list
            .split(',')
            .map(|name| name.trim().trim_matches('"'))
            .filter(|name| !name.is_empty())
            .collect();
        assert_eq!(names, dedupe::DEDUPED);
    }

    #[test]
    fn a_stale_handshake_is_a_conflict_not_an_unpaired_phone() {
        assert_eq!(denied(Denied::Stale).0, 409);
        assert_eq!(denied(Denied::Unauthorized).0, 401);
    }

    #[test]
    fn menutools_data_stays_hidden_until_the_window_reports_the_choice() {
        assert!(MobileState::default().0.mac_hidden.load(Ordering::Acquire));
    }

    #[test]
    fn accept_failures_back_off_up_to_a_second() {
        assert_eq!(accept_backoff(1), ACCEPT_BACKOFF_MIN);
        assert!(accept_backoff(2) > accept_backoff(1));
        assert_eq!(accept_backoff(40), ACCEPT_BACKOFF_MAX);
        assert_eq!(accept_backoff(u32::MAX), ACCEPT_BACKOFF_MAX);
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
