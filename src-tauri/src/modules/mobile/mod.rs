//! Phone access: a loopback-only HTTP server that serves a small web client
//! and proxies a fixed set of terminal methods to the main window. Remote
//! reach is a supervised cloudflared quick tunnel (`quick.rs`) or an SSH
//! reverse tunnel to the user's own server (`relay.rs`). The link's URL
//! fragment carries a one-time pairing key, or a Telegram sign-in opens a
//! short pairing window of its own (`telegram.rs`), and every request is
//! sealed end to end (`pairing.rs`), so the tunnel relays only ciphertext.

mod alarm;
mod crypto;
mod dedupe;
mod http;
#[cfg(test)]
mod live_tests;
pub(crate) mod mac;
mod notify;
mod pairing;
pub(crate) mod process;
mod push;
mod quick;
mod relay;
mod telegram;
mod tmux;
mod tunnel;
mod webpush;

use std::borrow::Cow;

use std::collections::{HashMap, HashSet};
use std::io::BufReader;
use std::net::{TcpListener, TcpStream};
use std::sync::atomic::{AtomicBool, AtomicU64, AtomicUsize, Ordering};
use std::sync::mpsc::{self, Sender, SyncSender};
use std::sync::{Arc, Mutex};
use std::thread;
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use shared_child::SharedChild;
use tauri::{Emitter, Manager};

use crate::modules::secrets;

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
/// The chat's JetBrains Mono (OFL-1.1, the Mac terminal's font; latin subset from
/// @fontsource/jetbrains-mono). Fetched only when a phone picks it; a changed file needs a new name,
/// since phones cache these.
const FONTS: &[(&str, &[u8])] = &[
    (
        "/fonts/jetbrains-mono-400.woff2",
        include_bytes!("page/fonts/jetbrains-mono-400.woff2"),
    ),
    (
        "/fonts/jetbrains-mono-700.woff2",
        include_bytes!("page/fonts/jetbrains-mono-700.woff2"),
    ),
];
/// The font's licence, which the OFL asks to travel with it.
const FONT_LICENSE: &str = include_str!("page/fonts/OFL.txt");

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

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize)]
#[serde(rename_all = "lowercase")]
enum TunnelKind {
    #[default]
    Quick,
    Relay,
}

#[derive(Clone, Default, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct TunnelInfo {
    state: TunnelState,
    kind: TunnelKind,
    public_url: Option<String>,
    error: Option<String>,
    /// What the link is doing right now ("Connecting to Cloudflare", "Retrying in 6 s").
    detail: Option<String>,
}

/// Telegram, as the panel shows it. The bot token itself never leaves the keychain.
#[derive(Clone, Default, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct TelegramView {
    token_set: bool,
    owner_set: bool,
    sign_in: bool,
    /// Alerts to Telegram are failing, since when and why.
    alert_trouble: Option<notify::Trouble>,
}

/// Where agent alerts go: web push to paired phones, Telegram, or both.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
pub struct AlertChannels {
    app: bool,
    telegram: bool,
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
    telegram: TelegramView,
    alerts: AlertChannels,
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
    /// The cloudflared or ssh process the supervisor runs now.
    tunnel_child: Option<Arc<SharedChild>>,
    /// Dropped to end the supervisor; a message only cuts its current backoff pause short.
    supervisor_stop: Option<Sender<()>>,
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
    /// Set once QUIC to Cloudflare failed; later quick tunnels this run use HTTP/2.
    quick_http2: AtomicBool,
    /// Telegram sign-in may open pairing windows, and Telegram Web may frame the page.
    tg_sign_in: AtomicBool,
    tg_owner: Mutex<Option<i64>>,
    /// The keychain's bot token, read once; the epoch keeps a read that raced a
    /// change from caching the replaced value.
    tg_token: Mutex<TokenSlot>,
    tg_token_epoch: AtomicU64,
    tg_gate: Mutex<telegram::PairGate>,
    tg_alerts: Mutex<notify::TgAlerts>,
    alerts_app: AtomicBool,
    alerts_telegram: AtomicBool,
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
            quick_http2: AtomicBool::new(false),
            // Off until the window reports the stored choices.
            tg_sign_in: AtomicBool::new(false),
            tg_owner: Mutex::default(),
            tg_token: Mutex::default(),
            tg_token_epoch: AtomicU64::default(),
            tg_gate: Mutex::default(),
            tg_alerts: Mutex::default(),
            alerts_app: AtomicBool::new(true),
            alerts_telegram: AtomicBool::new(false),
        }
    }
}

#[derive(Clone, Default)]
enum TokenSlot {
    /// Not read from the keychain yet, or a read failed.
    #[default]
    Unknown,
    Absent,
    Present(Arc<str>),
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
        let mut status = status_of(
            self.0
                .server
                .lock()
                .expect("mobile server poisoned")
                .as_ref(),
        );
        status.telegram = self.telegram_view();
        status.alerts = self.alert_channels();
        status
    }

    fn telegram_view(&self) -> TelegramView {
        let inner = &self.0;
        TelegramView {
            token_set: matches!(
                *inner.tg_token.lock().expect("telegram token poisoned"),
                TokenSlot::Present(_)
            ),
            owner_set: inner
                .tg_owner
                .lock()
                .expect("telegram owner poisoned")
                .is_some(),
            sign_in: inner.tg_sign_in.load(Ordering::Acquire),
            alert_trouble: inner
                .tg_alerts
                .lock()
                .expect("telegram alerts poisoned")
                .trouble(),
        }
    }

    fn alert_channels(&self) -> AlertChannels {
        AlertChannels {
            app: self.0.alerts_app.load(Ordering::Acquire),
            telegram: self.0.alerts_telegram.load(Ordering::Acquire),
        }
    }

    fn framing(&self) -> http::Framing {
        if self.0.tg_sign_in.load(Ordering::Acquire) {
            http::Framing::Telegram
        } else {
            http::Framing::Deny
        }
    }

    /// The public address while the link is ready, and the server's generation.
    fn live_link(&self) -> Option<(u64, Option<String>)> {
        let guard = self.0.server.lock().expect("mobile server poisoned");
        let server = guard.as_ref()?;
        let url = (server.tunnel.state == TunnelState::Ready)
            .then(|| server.tunnel.public_url.clone())
            .flatten();
        Some((server.generation, url))
    }

    fn running(&self, generation: u64) -> bool {
        self.0
            .server
            .lock()
            .expect("mobile server poisoned")
            .as_ref()
            .is_some_and(|server| server.generation == generation)
    }

    fn with_tg_alerts<R>(&self, change: impl FnOnce(&mut notify::TgAlerts) -> R) -> R {
        change(&mut self.0.tg_alerts.lock().expect("telegram alerts poisoned"))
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
            telegram: TelegramView::default(),
            alerts: AlertChannels {
                app: true,
                telegram: false,
            },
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
        telegram: TelegramView::default(),
        alerts: AlertChannels {
            app: true,
            telegram: false,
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
    drop(server.supervisor_stop.take());
    // The supervisor reaps it; killing is enough to end it now, whichever kind it is.
    if let Some(child) = server.tunnel_child.take() {
        let _ = child.kill();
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
        self.state.running(self.generation)
    }

    /// Applies `apply` and tells the window, unless this server was replaced.
    fn update(&self, apply: impl FnOnce(&mut Server)) -> bool {
        let updated = self.update_quiet(apply);
        if updated {
            emit_status(&self.app, &self.state);
        }
        updated
    }

    fn update_quiet(&self, apply: impl FnOnce(&mut Server)) -> bool {
        let mut guard = self.state.0.server.lock().expect("mobile server poisoned");
        match guard
            .as_mut()
            .filter(|server| server.generation == self.generation)
        {
            Some(server) => {
                apply(server);
                true
            }
            None => false,
        }
    }
}

#[tauri::command]
pub fn mobile_status(state: tauri::State<'_, MobileState>) -> MobileStatus {
    state.status()
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Transport {
    #[default]
    Cloudflare,
    Relay,
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct RelayOptions {
    host: String,
    #[serde(default)]
    ssh_port: Option<u16>,
    remote_port: u16,
    public_url: String,
}

/// How phone access reaches the internet; absent means the quick tunnel.
#[derive(Debug, Default, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct StartConfig {
    #[serde(default)]
    transport: Transport,
    #[serde(default)]
    relay: Option<RelayOptions>,
}

/// The relay to use, `None` for the quick tunnel; a relay start without valid
/// settings is refused before anything starts.
fn relay_config(config: Option<StartConfig>) -> Result<Option<relay::RelayConfig>, String> {
    let config = config.unwrap_or_default();
    match config.transport {
        Transport::Cloudflare => Ok(None),
        Transport::Relay => {
            let options = config
                .relay
                .ok_or("Fill in the Own server settings first.")?;
            relay::validate(
                options.host.trim(),
                options.ssh_port,
                options.remote_port,
                options.public_url.trim(),
            )
            .map(Some)
        }
    }
}

#[tauri::command]
pub async fn mobile_start(
    app: tauri::AppHandle,
    state: tauri::State<'_, MobileState>,
    config: Option<StartConfig>,
) -> Result<MobileStatus, String> {
    let relay = relay_config(config)?;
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

    let (supervisor_stop, stop_signal) = mpsc::channel::<()>();
    let tunnel = match &relay {
        None => quick::starting(quick::DETAIL_CONNECTING),
        Some(config) => TunnelInfo {
            state: TunnelState::Starting,
            kind: TunnelKind::Relay,
            public_url: Some(config.public_url.clone()),
            error: None,
            detail: None,
        },
    };
    let kind = tunnel.kind;
    let server = Server {
        generation,
        stop,
        port,
        last_client_ms,
        tunnel,
        tunnel_child: None,
        supervisor_stop: Some(supervisor_stop),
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
    // Finding the binary can read the login shell's environment, so it runs on
    // the supervisor's thread too.
    let spawned = thread::Builder::new()
        .name("terax-mobile-reach".into())
        .stack_size(256 * 1024)
        .spawn({
            let reach = reach.clone();
            move || match relay {
                None => quick::QuickRun {
                    reach,
                    stop: stop_signal,
                }
                .run(),
                Some(config) => {
                    let Some(ssh) = relay::find_ssh() else {
                        reach.update(|server| {
                            server.tunnel.state = TunnelState::Missing;
                            server.tunnel.error = Some("ssh was not found on this Mac.".into());
                        });
                        return;
                    };
                    let run = relay::RelayRun {
                        reach,
                        ssh,
                        config,
                        stop: stop_signal,
                    };
                    let starting = run.starting();
                    if run.reach.update(|server| server.tunnel = starting) {
                        run.run();
                    }
                }
            }
        });
    if let Err(error) = spawned {
        reach.update(|server| {
            server.tunnel = TunnelInfo {
                state: TunnelState::Failed,
                kind,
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

/// Ends the supervisor's backoff pause after a failed link so it tries again now.
/// The server, its pairings and its phones stay as they are; only a failed link
/// is retried, so a press that lands while it is already starting does nothing.
#[tauri::command]
pub fn mobile_retry_tunnel(
    app: tauri::AppHandle,
    state: tauri::State<'_, MobileState>,
) -> Result<MobileStatus, String> {
    let state = state.inner().clone();
    {
        let guard = state.0.server.lock().expect("mobile server poisoned");
        let server = guard.as_ref().ok_or("Phone access is off")?;
        if server.tunnel.state == TunnelState::Failed {
            if let Some(signal) = &server.supervisor_stop {
                let _ = signal.send(());
            }
        }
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

/// The keychain's bot token, read once and cached. `Err` is a keychain failure
/// (its text never holds the token); a malformed stored value reads as none.
async fn bot_token(
    app: &tauri::AppHandle,
    state: &MobileState,
) -> Result<Option<Arc<str>>, String> {
    let epoch = {
        let slot = state.0.tg_token.lock().expect("telegram token poisoned");
        match &*slot {
            TokenSlot::Present(token) => return Ok(Some(token.clone())),
            TokenSlot::Absent => return Ok(None),
            TokenSlot::Unknown => state.0.tg_token_epoch.load(Ordering::Acquire),
        }
    };
    let stored = secrets::secrets_get(
        app.clone(),
        telegram::TOKEN_SERVICE.into(),
        telegram::TOKEN_ACCOUNT.into(),
    )
    .await?;
    let token: Option<Arc<str>> = stored
        .filter(|token| telegram::is_valid_bot_token(token))
        .map(Arc::from);
    let mut slot = state.0.tg_token.lock().expect("telegram token poisoned");
    if state.0.tg_token_epoch.load(Ordering::Acquire) == epoch {
        *slot = match &token {
            Some(token) => TokenSlot::Present(token.clone()),
            None => TokenSlot::Absent,
        };
    }
    Ok(token)
}

fn set_token_slot(state: &MobileState, slot: TokenSlot) {
    let mut current = state.0.tg_token.lock().expect("telegram token poisoned");
    state.0.tg_token_epoch.fetch_add(1, Ordering::AcqRel);
    *current = slot;
}

/// Stores or removes the Telegram bot token in the keychain. It is never sent back.
#[tauri::command]
pub async fn mobile_telegram_set_token(
    app: tauri::AppHandle,
    state: tauri::State<'_, MobileState>,
    token: Option<String>,
) -> Result<(), String> {
    let state = state.inner().clone();
    let service = telegram::TOKEN_SERVICE.to_string();
    let account = telegram::TOKEN_ACCOUNT.to_string();
    let token = token
        .map(|token| token.trim().to_string())
        .filter(|token| !token.is_empty());
    let result = match &token {
        None => secrets::secrets_delete(app.clone(), service, account).await,
        Some(token) => {
            if !telegram::is_valid_bot_token(token) {
                return Err(
                    "That is not a Telegram bot token (it looks like 123456789:AA...).".into(),
                );
            }
            secrets::secrets_set(app.clone(), service, account, token.clone()).await
        }
    };
    // Read back what the keychain holds now: two saves racing may finish in
    // either order, and the cache must match the one that landed last.
    set_token_slot(&state, TokenSlot::Unknown);
    if let Err(error) = bot_token(&app, &state).await {
        log::warn!("phone access: read Telegram bot token back: {error}");
    }
    state.with_tg_alerts(notify::TgAlerts::clear_trouble);
    emit_status(&app, &state);
    result.map_err(|error| format!("Could not save the bot token in the Keychain: {error}"))
}

#[tauri::command]
pub async fn mobile_telegram_has_token(
    app: tauri::AppHandle,
    state: tauri::State<'_, MobileState>,
) -> Result<bool, String> {
    let state = state.inner().clone();
    let token = bot_token(&app, &state).await;
    emit_status(&app, &state);
    token
        .map(|token| token.is_some())
        .map_err(|error| format!("Could not read the bot token from the Keychain: {error}"))
}

/// The owner's Telegram id and whether Telegram sign-in may open pairing
/// windows. Set from the preferences at launch and on every change.
#[tauri::command]
pub fn mobile_set_telegram(
    app: tauri::AppHandle,
    state: tauri::State<'_, MobileState>,
    owner_id: Option<String>,
    sign_in: bool,
) -> Result<(), String> {
    let state = state.inner().clone();
    let owner = owner_id
        .as_deref()
        .map(str::trim)
        .filter(|text| !text.is_empty())
        .map(telegram::parse_owner_id)
        .transpose()?;
    let changed = {
        let mut current = state.0.tg_owner.lock().expect("telegram owner poisoned");
        let changed = *current != owner;
        *current = owner;
        changed
    };
    if changed {
        state.with_tg_alerts(notify::TgAlerts::clear_trouble);
    }
    state.0.tg_sign_in.store(sign_in, Ordering::Release);
    if !sign_in {
        if let Some(server) = state
            .0
            .server
            .lock()
            .expect("mobile server poisoned")
            .as_ref()
        {
            lock(&server.auth).close_telegram_pairing();
        }
    }
    if matches!(
        *state.0.tg_token.lock().expect("telegram token poisoned"),
        TokenSlot::Unknown
    ) {
        let (app, state) = (app.clone(), state.clone());
        tauri::async_runtime::spawn(async move {
            if let Err(error) = bot_token(&app, &state).await {
                log::warn!("phone access: read Telegram bot token: {error}");
            }
            emit_status(&app, &state);
        });
    }
    emit_status(&app, &state);
    Ok(())
}

/// Where agent alerts go. Set from the preferences at launch and on every change.
#[tauri::command]
pub fn mobile_set_alert_channels(
    handle: tauri::AppHandle,
    state: tauri::State<'_, MobileState>,
    app: bool,
    telegram: bool,
) {
    let state = state.inner().clone();
    state.0.alerts_app.store(app, Ordering::Release);
    state.0.alerts_telegram.store(telegram, Ordering::Release);
    if !telegram {
        state.with_tg_alerts(notify::TgAlerts::clear_trouble);
    }
    emit_status(&handle, &state);
}

/// The owner and token, or why Telegram cannot be used yet.
async fn telegram_target(
    app: &tauri::AppHandle,
    state: &MobileState,
) -> Result<(i64, Arc<str>), String> {
    let owner = state
        .0
        .tg_owner
        .lock()
        .expect("telegram owner poisoned")
        .ok_or("Set your Telegram user ID first.")?;
    let token = bot_token(app, state)
        .await
        .map_err(|error| format!("Could not read the bot token from the Keychain: {error}"))?
        .ok_or("Set the bot token first.")?;
    Ok((owner, token))
}

/// Sends "Terax is connected" to the owner, so the setup can be checked.
#[tauri::command]
pub async fn mobile_telegram_test(
    app: tauri::AppHandle,
    state: tauri::State<'_, MobileState>,
) -> Result<(), String> {
    let state = state.inner().clone();
    let (owner, token) = telegram_target(&app, &state).await?;
    notify::send_once(
        &token,
        &notify::payload(owner, notify::TEST_TEXT, None, notify::Opens::Browser),
    )
    .await
    .map_err(|failure| failure.message())?;
    if state.with_tg_alerts(notify::TgAlerts::clear_trouble) {
        emit_status(&app, &state);
    }
    Ok(())
}

/// Sends the owner a message whose button opens the page in Telegram, where
/// it pairs through `/api/tg-pair`.
#[tauri::command]
pub async fn mobile_telegram_send_signin(
    app: tauri::AppHandle,
    state: tauri::State<'_, MobileState>,
) -> Result<(), String> {
    let state = state.inner().clone();
    if !state.0.tg_sign_in.load(Ordering::Acquire) {
        return Err("Turn on Telegram sign-in first.".into());
    }
    let (_, url) = state.live_link().ok_or("Phone access is off.")?;
    let url = url.ok_or("The phone access link is not ready yet.")?;
    let button =
        notify::signin_url(&url).ok_or("The phone access link is not an https address.")?;
    let (owner, token) = telegram_target(&app, &state).await?;
    let payload = notify::payload(
        owner,
        notify::SIGNIN_TEXT,
        Some((notify::SIGNIN_BUTTON, &button)),
        notify::Opens::MiniApp,
    );
    notify::send_once(&token, &payload)
        .await
        .map_err(|failure| failure.message())?;
    if state.with_tg_alerts(notify::TgAlerts::clear_trouble) {
        emit_status(&app, &state);
    }
    Ok(())
}

/// Sends an agent alert to the owner's Telegram chat, with a button that
/// opens that terminal while the link is up. Not configured means not sent and
/// nothing noted (the panel shows what is missing); a failed send is noted as
/// trouble until a message goes through.
fn telegram_alert(
    app: &tauri::AppHandle,
    state: &MobileState,
    alert: &push::Alert,
    generation: u64,
    public_url: Option<String>,
    now: u64,
) {
    // The window already leaves private tabs out; this keeps a stale or wrong
    // caller from sending one to a third party in plain text.
    if state
        .0
        .private_panes
        .lock()
        .expect("mobile private panes poisoned")
        .contains(&alert.leaf)
    {
        return;
    }
    let Some(owner) = *state.0.tg_owner.lock().expect("telegram owner poisoned") else {
        return;
    };
    let Some(text) = notify::alert_text(&alert.title, alert.body.as_deref()) else {
        return;
    };
    let delay = match state.with_tg_alerts(|alerts| alerts.plan(alert.event.as_deref(), now)) {
        notify::Plan::Duplicate => return,
        notify::Plan::Dropped => {
            log::warn!("phone access: Telegram alert dropped over the per-minute cap");
            emit_status(app, state);
            return;
        }
        notify::Plan::Send(delay) => delay,
    };
    let button = public_url.and_then(|url| notify::alert_url(&url, alert.leaf));
    let opens = if state.0.tg_sign_in.load(Ordering::Acquire) {
        notify::Opens::MiniApp
    } else {
        notify::Opens::Browser
    };
    let payload = notify::payload(
        owner,
        &text,
        button.as_deref().map(|url| (notify::ALERT_BUTTON, url)),
        opens,
    );
    let event = alert.event.clone();
    let (app, state) = (app.clone(), state.clone());
    tauri::async_runtime::spawn(async move {
        tokio::time::sleep(delay).await;
        let keep_going =
            || state.running(generation) && state.0.alerts_telegram.load(Ordering::Acquire);
        if !keep_going() {
            return;
        }
        let token = match bot_token(&app, &state).await {
            Ok(Some(token)) => token,
            Ok(None) => return,
            Err(error) => {
                let message = format!("Could not read the bot token from the Keychain: {error}");
                state.with_tg_alerts(|alerts| {
                    alerts.forget_event(event.as_deref());
                    alerts.note_failure(now_ms(), message)
                });
                emit_status(&app, &state);
                return;
            }
        };
        let outcome = notify::send(&token, &payload, keep_going).await;
        let changed = match outcome {
            Ok(()) => state.with_tg_alerts(notify::TgAlerts::clear_trouble),
            Err(failure) => {
                log::warn!("phone access: Telegram alert failed: {}", failure.message());
                state.with_tg_alerts(|alerts| {
                    alerts.forget_event(event.as_deref());
                    alerts.note_failure(now_ms(), failure.message())
                })
            }
        };
        if changed {
            emit_status(&app, &state);
        }
    });
}

/// An agent alert from the window. Sent to subscribed phones that are paired:
/// at once to those away from the page; to those that seem to look it is
/// offered in their replies (a waiting watch is answered at once) and pushed
/// after a short grace unless their page proves it showed that alert. With
/// the Telegram channel on it also goes to the owner's chat. Nothing happens
/// while phone access is off.
#[tauri::command]
pub async fn mobile_push(
    app: tauri::AppHandle,
    state: tauri::State<'_, MobileState>,
    alert: push::Alert,
) -> Result<(), String> {
    let now = now_ms();
    let Some((generation, public_url)) = state.live_link() else {
        return Ok(());
    };
    if state.0.alerts_telegram.load(Ordering::Acquire) {
        telegram_alert(&app, &state, &alert, generation, public_url, now);
    }
    if !state.0.alerts_app.load(Ordering::Acquire) {
        return Ok(());
    }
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
            let framing = ctx.state.framing();
            let _ = http::write_response(&mut stream, 503, "text/plain", b"busy", framing);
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
            let framing = ctx.state.framing();
            let _ = http::write_response(
                &mut stream,
                error.status(),
                "text/plain",
                b"bad request",
                framing,
            );
            return;
        }
    };
    let (status, content_type, body) = route(&request, ctx);
    let framing = ctx.state.framing();
    let _ = http::write_response(&mut stream, status, content_type, &body, framing);
}

type Reply = (u16, &'static str, Cow<'static, [u8]>);

const TEXT: &str = "text/plain";
const JSON: &str = "application/json";
const SEALED: &str = "application/octet-stream";

fn route(request: &http::Request, ctx: &ServeContext) -> Reply {
    if let Some(reply) = page_reply(&request.method, &request.path) {
        return reply;
    }
    match (request.method.as_str(), request.path.as_str()) {
        ("POST", "/api/pair") => pair(request, ctx),
        ("POST", "/api/tg-pair") => tg_pair(request, ctx),
        ("POST", "/api/session") => session(request, ctx),
        ("POST", "/api/rpc") => rpc(request, ctx),
        (_, path) if path.starts_with("/api/") => {
            (405, TEXT, b"method not allowed".as_slice().into())
        }
        _ => (404, TEXT, b"not found".as_slice().into()),
    }
}

/// A page file: GET serves it, any other method gets 405. None when the path names no page file.
fn page_reply(method: &str, path: &str) -> Option<Reply> {
    let (content_type, bytes) = page_file(path)?;
    Some(match method {
        "GET" => (200, content_type, Cow::Borrowed(bytes)),
        _ => (405, TEXT, b"method not allowed".as_slice().into()),
    })
}

fn page_file(path: &str) -> Option<(&'static str, &'static [u8])> {
    let js = "text/javascript; charset=utf-8";
    Some(match path {
        "/" => ("text/html; charset=utf-8", INDEX_HTML.as_bytes()),
        "/app.js" => (js, APP_JS.as_bytes()),
        "/crypto.js" => (js, CRYPTO_JS.as_bytes()),
        "/screen.js" => (js, SCREEN_JS.as_bytes()),
        "/chat.js" => (js, CHAT_JS.as_bytes()),
        "/orbit.js" => (js, ORBIT_JS.as_bytes()),
        "/dials.js" => (js, DIALS_JS.as_bytes()),
        "/sw.js" => (js, SERVICE_WORKER_JS.as_bytes()),
        "/manifest.webmanifest" => ("application/manifest+json", MANIFEST.as_bytes()),
        "/app.css" => ("text/css; charset=utf-8", APP_CSS.as_bytes()),
        "/fonts/OFL.txt" => ("text/plain; charset=utf-8", FONT_LICENSE.as_bytes()),
        _ => {
            return page_image(path)
                .map(|bytes| ("image/png", bytes))
                .or_else(|| page_font(path).map(|bytes| (http::WOFF2, bytes)));
        }
    })
}

fn page_image(path: &str) -> Option<&'static [u8]> {
    IMAGES
        .iter()
        .find(|(name, _)| *name == path)
        .map(|(_, bytes)| *bytes)
}

fn page_font(path: &str) -> Option<&'static [u8]> {
    FONTS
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

/// What `/api/tg-pair` needs to decide, gathered by the caller.
struct TgPairInput<'a> {
    sign_in: bool,
    owner: Option<i64>,
    token: Result<Option<Arc<str>>, String>,
    authorization: Option<&'a str>,
}

fn json_error(status: u16, error: &str) -> Reply {
    (
        status,
        JSON,
        json!({ "error": error }).to_string().into_bytes().into(),
    )
}

/// A Telegram Mini App asks for a pairing key with its signed init data. The
/// key opens a short pairing window of its own, beside the QR code's.
fn tg_pair_with(
    input: TgPairInput<'_>,
    gate: &Mutex<telegram::PairGate>,
    auth: &Mutex<Auth>,
    now: u64,
) -> Reply {
    if !input.sign_in {
        return json_error(404, "Telegram sign-in is off in Terax.");
    }
    let Some(owner) = input.owner else {
        return json_error(404, "No Telegram user ID is set in Terax.");
    };
    let token = match input.token {
        Ok(Some(token)) => token,
        Ok(None) => return json_error(404, "No Telegram bot token is set in Terax."),
        Err(_) => return json_error(503, "Terax could not read the bot token."),
    };
    let secret = telegram::secret_key(&token);
    let admitted = gate.lock().expect("telegram gate poisoned").admit(
        now,
        input.authorization,
        &secret,
        owner,
    );
    match admitted {
        Err(telegram::TgDenied::RateLimited) => (429, TEXT, b"too many attempts".as_slice().into()),
        Err(telegram::TgDenied::Unauthorized) => denied(Denied::Unauthorized),
        Ok(_) => match lock(auth).new_telegram_pairing(now) {
            Some(key) => (
                200,
                JSON,
                json!({ "k": crypto::hex(&key), "ttl": pairing::TELEGRAM_PAIRING_TTL_MS })
                    .to_string()
                    .into_bytes()
                    .into(),
            ),
            None => denied(Denied::Unavailable),
        },
    }
}

fn tg_pair(request: &http::Request, ctx: &ServeContext) -> Reply {
    let inner = &ctx.state.0;
    let sign_in = inner.tg_sign_in.load(Ordering::Acquire);
    let owner = *inner.tg_owner.lock().expect("telegram owner poisoned");
    // Read only when it can matter; this thread is not on the async runtime.
    let token = if sign_in && owner.is_some() {
        tauri::async_runtime::block_on(bot_token(&ctx.app, &ctx.state))
    } else {
        Ok(None)
    };
    let reply = tg_pair_with(
        TgPairInput {
            sign_in,
            owner,
            token,
            authorization: request.header("authorization"),
        },
        &inner.tg_gate,
        &ctx.auth,
        now_ms(),
    );
    if reply.0 == 200 {
        ctx.last_client_ms.store(now_ms(), Ordering::Release);
        emit_status(&ctx.app, &ctx.state);
    }
    reply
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
    if method == "mac.action" && params.get("name").and_then(Value::as_str) == Some("seen") {
        return mark_session_seen(ctx, &params);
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
fn link_sessions(ctx: &ServeContext, mut status: Value) -> Value {
    add_session_refs(&mut status, |pid| {
        session_ref_key().map(|key| session_ref_with(key, pid))
    });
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

/// The key behind `session_ref`, made once per run of Terax; `None` without randomness, and then no
/// session carries a ref.
fn session_ref_key() -> Option<&'static ring::hmac::Key> {
    static KEY: std::sync::OnceLock<Option<ring::hmac::Key>> = std::sync::OnceLock::new();
    KEY.get_or_init(|| {
        ring::hmac::Key::generate(ring::hmac::HMAC_SHA256, &ring::rand::SystemRandom::new()).ok()
    })
    .as_ref()
}

/// An opaque name for the MenuTools session whose agent process is `pid`, so the phone can say it
/// checked that session without ever holding the pid: 32 hex characters, stable for this run of
/// Terax and meaningless to anyone without its key.
fn session_ref_with(key: &ring::hmac::Key, pid: u32) -> String {
    ring::hmac::sign(key, &pid.to_be_bytes()).as_ref()[..16]
        .iter()
        .map(|byte| format!("{byte:02x}"))
        .collect()
}

/// Gives every session that has a pid its `ref`, before `link_sessions_with` takes the pid away.
fn add_session_refs(status: &mut Value, refer: impl Fn(u32) -> Option<String>) {
    let Some(sessions) = status.get_mut("sessions").and_then(Value::as_array_mut) else {
        return;
    };
    for session in sessions.iter_mut().filter_map(Value::as_object_mut) {
        let pid = session
            .get("pid")
            .and_then(Value::as_u64)
            .and_then(|pid| u32::try_from(pid).ok());
        if let Some(reference) = pid.and_then(&refer) {
            session.insert("ref".into(), reference.into());
        }
    }
}

/// The `ref` of a `mac.action` `seen`: 32 lowercase hex characters.
fn parse_session_ref(params: &Value) -> Option<&str> {
    params
        .get("ref")
        .and_then(Value::as_str)
        .filter(|reference| {
            reference.len() == 32
                && reference
                    .bytes()
                    .all(|byte| byte.is_ascii_digit() || (b'a'..=b'f').contains(&byte))
        })
}

/// The agent pid of the session `wanted` names, only if that session is one the phone may see
/// now (`linked` is the status as the phone gets it, `status` the same status with its pids).
fn shown_session_pid(status: &Value, linked: &Value, wanted: &str) -> Option<u32> {
    let listed = |value: &Value| -> Vec<Value> {
        value
            .get("sessions")
            .and_then(Value::as_array)
            .cloned()
            .unwrap_or_default()
    };
    let has_ref = |session: &Value| session.get("ref").and_then(Value::as_str) == Some(wanted);
    if !listed(linked).iter().any(has_ref) {
        return None;
    }
    listed(status)
        .iter()
        .find(|session| has_ref(session))
        .and_then(|session| session.get("pid"))
        .and_then(Value::as_u64)
        .and_then(|pid| u32::try_from(pid).ok())
}

/// `mac.action` `seen`: the phone checked a finished session that runs outside this Terax. Terax
/// finds the session its ref names among those the phone may see now and tells MenuTools that its
/// finish was seen, as it does for a pane (`paneSeen` names the agent itself, which counts as
/// running under itself).
fn mark_session_seen(ctx: &ServeContext, params: &Value) -> Result<Value, (u16, String)> {
    let failed = |failure: mac::Failure| (failure.status(), failure.message());
    let wanted = parse_session_ref(params).ok_or((400, "a session ref is required".to_string()))?;
    let mut status = mac::status_now().map_err(failed)?;
    add_session_refs(&mut status, |pid| {
        session_ref_key().map(|key| session_ref_with(key, pid))
    });
    let linked = link_sessions(ctx, status.clone());
    let pid = shown_session_pid(&status, &linked, wanted)
        .ok_or((404, "That session is no longer shown".to_string()))?;
    let path = mac::socket_path().ok_or((503, "MenuTools is not running".to_string()))?;
    let request = json!({ "method": "action", "params": { "name": "paneSeen", "pid": pid } });
    mac::call(&path, &request, SEEN_TIMEOUT).map_err(failed)?;
    Ok(json!({ "ok": true }))
}

const SEEN_TIMEOUT: Duration = Duration::from_secs(2);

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
                    return Err((504, "Terax is busy and did not answer. Try again.".into()));
                }
                // The ticket went down with the failed spawn, which left its id unconfirmed.
            }
            inner
                .pending
                .lock()
                .expect("mobile pending poisoned")
                .remove(&id);
            Err((504, "Terax is busy and did not answer. Try again.".into()))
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
    fn page_files_are_served_by_type_and_fonts_named_by_the_css_exist() {
        let css_fonts: Vec<&str> = APP_CSS
            .split("url(\"")
            .skip(1)
            .filter_map(|rest| rest.split('"').next())
            .collect();
        assert_eq!(css_fonts.len(), 2, "{css_fonts:?}");
        for path in css_fonts {
            let (status, content_type, body) = page_reply("GET", path).expect("served");
            assert_eq!((status, content_type), (200, "font/woff2"), "{path}");
            assert!(body.starts_with(b"wOF2"), "{path} is not WOFF2");
            assert_eq!(page_reply("POST", path).map(|reply| reply.0), Some(405));
        }
        assert_eq!(
            page_reply("GET", "/chat.js").map(|reply| reply.1),
            Some("text/javascript; charset=utf-8")
        );
        assert_eq!(
            page_reply("GET", "/").map(|reply| reply.1),
            Some("text/html; charset=utf-8")
        );
        assert_eq!(
            page_reply("GET", "/icon-192.png").map(|reply| reply.1),
            Some("image/png")
        );
        assert_eq!(page_reply("HEAD", "/").map(|reply| reply.0), Some(405));
        let license = page_reply("GET", "/fonts/OFL.txt").expect("licence served");
        assert_eq!(license.1, "text/plain; charset=utf-8");
        assert!(String::from_utf8_lossy(&license.2).contains("SIL Open Font License"));
        assert!(APP_CSS.contains("/fonts/OFL.txt"));
        for unknown in [
            "/fonts/",
            "/fonts/jetbrains-mono-500.woff2",
            "/fonts/../app.js",
            "/page/fonts/jetbrains-mono-400.woff2",
            "/index.html",
            "/api/rpc",
            "/nope",
        ] {
            assert!(page_reply("GET", unknown).is_none(), "{unknown}");
        }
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
    fn session_refs_are_opaque_stable_and_survive_linking_without_the_pid() {
        let rng = ring::rand::SystemRandom::new();
        let key = ring::hmac::Key::generate(ring::hmac::HMAC_SHA256, &rng).unwrap();
        let other = ring::hmac::Key::generate(ring::hmac::HMAC_SHA256, &rng).unwrap();
        let first = session_ref_with(&key, 30);
        assert_eq!(first.len(), 32);
        assert_eq!(first, session_ref_with(&key, 30));
        assert_ne!(first, session_ref_with(&key, 31));
        assert_ne!(first, session_ref_with(&other, 30));
        assert_eq!(
            parse_session_ref(&json!({ "ref": first })),
            Some(first.as_str())
        );

        let mut status = sessions();
        add_session_refs(&mut status, |pid| Some(session_ref_with(&key, pid)));
        let linked = link_sessions_with(status.clone(), &HashSet::new(), |pid| match pid {
            30 => process::Place::App("iTerm".into()),
            50 => process::Place::Private,
            _ => process::Place::Unknown,
        });
        let elsewhere = linked["sessions"]
            .as_array()
            .unwrap()
            .iter()
            .find(|session| session["name"] == "elsewhere")
            .unwrap();
        assert_eq!(elsewhere["ref"], first.as_str());
        assert!(elsewhere.get("pid").is_none());
        assert_eq!(shown_session_pid(&status, &linked, &first), Some(30));
        // A session the phone may not see is never marked, even with its ref.
        let private = session_ref_with(&key, 50);
        assert_eq!(shown_session_pid(&status, &linked, &private), None);
        assert_eq!(
            shown_session_pid(&status, &linked, &session_ref_with(&key, 99)),
            None
        );
    }

    #[test]
    fn session_refs_must_be_plain_lowercase_hex_of_the_right_length() {
        for bad in [
            json!({}),
            json!({ "ref": 5 }),
            json!({ "ref": "ab" }),
            json!({ "ref": "A".repeat(32) }),
            json!({ "ref": "g".repeat(32) }),
            json!({ "ref": "a".repeat(33) }),
        ] {
            assert_eq!(parse_session_ref(&bad), None, "{bad}");
        }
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

    fn tg_input(authorization: Option<&str>) -> TgPairInput<'_> {
        TgPairInput {
            sign_in: true,
            owner: Some(279058397),
            token: Ok(Some(telegram::tests::TOKEN.into())),
            authorization,
        }
    }

    fn body(reply: &Reply) -> Value {
        serde_json::from_slice(&reply.2).unwrap_or(Value::Null)
    }

    #[test]
    fn telegram_sign_in_hands_out_a_one_time_key_beside_the_qr_code() {
        let gate = Mutex::new(telegram::PairGate::default());
        let auth = Mutex::new(Auth::default());
        let now_secs = 1_790_000_000;
        let now = now_secs * 1000;
        let qr = lock(&auth).new_pairing(now).unwrap();
        let header = format!("tma {}", telegram::tests::owner_init_data(now_secs - 3));

        let reply = tg_pair_with(tg_input(Some(&header)), &gate, &auth, now);
        assert_eq!(reply.0, 200);
        assert_eq!(reply.1, JSON);
        let answer = body(&reply);
        assert_eq!(answer["ttl"], 120_000);
        let hex = answer["k"].as_str().unwrap();
        assert!(
            hex.len() == 64
                && hex
                    .bytes()
                    .all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b))
        );
        let key: Vec<u8> = (0..64)
            .step_by(2)
            .map(|i| u8::from_str_radix(&hex[i..i + 2], 16).unwrap())
            .collect();
        let key: crypto::Key = key.try_into().unwrap();
        assert_ne!(key, qr);
        let phone = pairing::tests::Phone::pair(&mut lock(&auth), now + 1, &key).unwrap();
        assert!(lock(&auth).is_paired(&phone.device));
        assert!(
            lock(&auth).open_pairing(now + 1).is_some(),
            "the QR code still works"
        );

        assert_eq!(
            tg_pair_with(tg_input(Some(&header)), &gate, &auth, now + 2).0,
            401,
            "the same init data never pairs twice"
        );
    }

    #[test]
    fn telegram_sign_in_refusals_follow_the_contract() {
        let gate = Mutex::new(telegram::PairGate::default());
        let auth = Mutex::new(Auth::default());
        let now = 1_790_000_000_000;
        let off = TgPairInput {
            sign_in: false,
            ..tg_input(None)
        };
        let reply = tg_pair_with(off, &gate, &auth, now);
        assert_eq!(reply.0, 404);
        assert!(body(&reply)["error"].is_string());
        let no_owner = TgPairInput {
            owner: None,
            ..tg_input(None)
        };
        assert_eq!(tg_pair_with(no_owner, &gate, &auth, now).0, 404);
        let no_token = TgPairInput {
            token: Ok(None),
            ..tg_input(None)
        };
        assert_eq!(tg_pair_with(no_token, &gate, &auth, now).0, 404);
        let keychain = TgPairInput {
            token: Err("locked".into()),
            ..tg_input(None)
        };
        let reply = tg_pair_with(keychain, &gate, &auth, now);
        assert_eq!(reply.0, 503);
        assert!(!body(&reply)["error"].as_str().unwrap().contains("locked"));

        let stranger = TgPairInput {
            owner: Some(1),
            ..tg_input(None)
        };
        let header = format!("tma {}", telegram::tests::owner_init_data(now / 1000));
        let refused = tg_pair_with(
            TgPairInput {
                authorization: Some(&header),
                ..stranger
            },
            &gate,
            &auth,
            now,
        );
        assert_eq!((refused.0, &*refused.2), (401, b"unauthorized".as_slice()));
        for _ in 1..telegram::MAX_ATTEMPTS_PER_MINUTE {
            assert_eq!(
                tg_pair_with(tg_input(Some("tma x")), &gate, &auth, now).0,
                401
            );
        }
        assert_eq!(
            tg_pair_with(tg_input(Some("tma x")), &gate, &auth, now).0,
            429,
            "a stranger past the limit"
        );
        assert_eq!(lock(&auth).open_pairing(now), None, "no window was opened");
        assert_eq!(
            tg_pair_with(tg_input(Some(&header)), &gate, &auth, now).0,
            200,
            "strangers' failures never lock the owner out"
        );
    }

    #[test]
    fn a_start_without_settings_uses_the_quick_tunnel_and_a_bad_relay_is_refused() {
        assert_eq!(relay_config(None), Ok(None));
        let parse = |value: Value| relay_config(Some(serde_json::from_value(value).unwrap()));
        assert_eq!(
            parse(json!({ "transport": "cloudflare", "relay": null })),
            Ok(None)
        );
        assert_eq!(
            parse(
                json!({ "transport": "cloudflare", "relay": { "host": "-x", "remotePort": 1, "publicUrl": "" } })
            ),
            Ok(None),
            "relay settings are ignored for the quick tunnel"
        );
        assert!(parse(json!({ "transport": "relay", "relay": null })).is_err());
        assert!(parse(json!({ "transport": "relay", "relay": {
            "host": "-oProxyCommand=x", "sshPort": null, "remotePort": 18022, "publicUrl": "https://x.dev"
        } })).is_err());
        assert_eq!(
            parse(json!({ "transport": "relay", "relay": {
                "host": " oracle ", "sshPort": 2222, "remotePort": 18022, "publicUrl": "https://x.dev/"
            } })),
            Ok(Some(relay::RelayConfig {
                host: "oracle".into(),
                ssh_port: Some(2222),
                remote_port: 18022,
                public_url: "https://x.dev".into(),
            }))
        );
        assert!(serde_json::from_value::<StartConfig>(json!({ "transport": "ftp" })).is_err());
        assert!(
            serde_json::from_value::<StartConfig>(json!({ "transport": "relay", "relay": {
            "host": "a", "sshPort": 70000, "remotePort": 18022, "publicUrl": "https://x.dev"
        } }))
            .is_err()
        );
    }

    #[test]
    fn status_reports_telegram_and_alert_channels_with_safe_defaults() {
        let state = MobileState::default();
        let status = serde_json::to_value(state.status()).unwrap();
        assert_eq!(status["running"], false);
        assert_eq!(status["tunnel"]["kind"], "quick");
        assert_eq!(status["tunnel"]["detail"], Value::Null);
        assert_eq!(
            status["telegram"],
            json!({ "tokenSet": false, "ownerSet": false, "signIn": false, "alertTrouble": null })
        );
        assert_eq!(status["alerts"], json!({ "app": true, "telegram": false }));
        assert_eq!(state.framing(), http::Framing::Deny);

        state.0.tg_sign_in.store(true, Ordering::Release);
        *state.0.tg_owner.lock().unwrap() = Some(7);
        set_token_slot(&state, TokenSlot::Present("1:x".into()));
        state.with_tg_alerts(|alerts| alerts.note_failure(5, "Telegram refused".into()));
        let status = serde_json::to_value(state.status()).unwrap();
        assert_eq!(
            status["telegram"],
            json!({
                "tokenSet": true,
                "ownerSet": true,
                "signIn": true,
                "alertTrouble": { "sinceMs": 5, "error": "Telegram refused" }
            })
        );
        assert_eq!(state.framing(), http::Framing::Telegram);
        assert!(
            !status.to_string().contains("1:x"),
            "the token never leaves"
        );
    }

    #[test]
    fn a_token_read_that_raced_a_change_is_not_cached() {
        let state = MobileState::default();
        let epoch = state.0.tg_token_epoch.load(Ordering::Acquire);
        set_token_slot(&state, TokenSlot::Absent);
        assert_ne!(state.0.tg_token_epoch.load(Ordering::Acquire), epoch);
    }
}
