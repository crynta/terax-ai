//! Who may use phone access. The QR code carries a one-time pairing key; a
//! phone that uses it gets a device secret through a P-256 exchange, and every
//! page load opens a session from that secret the same way. The code is used
//! up when the first such device opens a session, so a pairing reply lost on
//! the way does not burn it. Requests and
//! replies are AES-GCM sealed with the session key, so a tunnel only relays
//! ciphertext and a leaked link stops working once a phone has paired. Pure
//! state: callers pass the time.

use std::collections::{HashMap, HashSet, VecDeque};

use serde::Serialize;
use serde_json::Value;

use super::crypto::{self, Key};

pub const PAIRING_TTL_MS: u64 = 10 * 60 * 1000;
/// The pairing window a Telegram sign-in opens: short, for the page that asked.
pub const TELEGRAM_PAIRING_TTL_MS: u64 = 2 * 60 * 1000;
pub const DEVICE_IDLE_MS: u64 = 24 * 60 * 60 * 1000;
pub const MAX_DEVICES: usize = 4;
const MAX_SESSIONS_PER_DEVICE: usize = 4;
const MAX_PENDING_DEVICES: usize = 4;
const PUBLIC_KEY_LEN: usize = 65;
const ID_LEN: usize = 16;
const MAX_METHOD_LEN: usize = 64;
const DIR_REQUEST: u8 = 1;
const DIR_RESPONSE: u8 = 2;
const PAIR_CONTEXT: &str = "terax/pair/v1";
/// Handshake keys remembered per device, so a captured handshake cannot be
/// sent again to open sessions that evict the phone's own. The handshake
/// counter refuses any replay on its own; this is a second check.
const MAX_SEEN_KEYS: usize = 64;
/// Handshakes one pairing code accepts. Every key it saw is kept for the
/// code's life, so no replay gets through however many attempts are made.
pub const MAX_PAIRING_ATTEMPTS: usize = 64;
const COUNTER_LEN: usize = 8;

#[derive(Debug, PartialEq, Eq)]
pub enum Denied {
    Unauthorized,
    Malformed,
    Full,
    Unavailable,
    /// A session handshake whose counter is not above the last one accepted:
    /// a replay, or a second tab of the page that raced this one.
    Stale,
}

/// The request a page sends when it goes to the background.
pub const AWAY_METHOD: &str = "away";
/// Ids of alerts a visible page kept on screen a moment. Earlier pages echoed
/// a push epoch instead (`pe`, `ps`), which did not name the alert; those
/// fields are ignored, so such a page always gets its push.
const ALERTS_SEEN_FIELD: &str = "pa";
/// Alert ids one request may prove, and ids kept per phone.
const MAX_PROVED_PER_REQUEST: usize = 16;
const MAX_PROVED: usize = 32;
/// Notices kept for the panel about phones unpaired for idleness.
const MAX_NOTICES: usize = MAX_DEVICES;

/// Which pairing window a phone came through: the QR code's, or the one a
/// Telegram sign-in opened. Each is used up by its own first phone.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Window {
    Qr,
    Telegram,
}

struct Pairing {
    key: Key,
    expires_ms: u64,
    /// Digests of every client key that used this code.
    seen_keys: HashSet<[u8; 32]>,
}

struct Device {
    id: String,
    secret: Key,
    label: String,
    via: Window,
    paired_ms: u64,
    last_seen_ms: u64,
    confirmed: bool,
    seen_keys: SeenKeys,
    /// Watches this phone holds open: its page is in front, waiting for changes.
    watching: u32,
    /// The newest request in the order the page sent it said it went to the
    /// background (`away`). A request that arrives late cannot clear it.
    away: bool,
    newest: Option<Order>,
    /// The highest session handshake counter accepted; 0 until the page sends one.
    counter: u64,
    /// Alerts this phone's visible page proved it showed, newest last.
    proved: VecDeque<u64>,
}

/// Where a request stands in the order the page sent it: counters grow within
/// a session, and a page opens a new session only after its old one.
#[derive(Clone, Debug, PartialEq, Eq)]
struct Order {
    session: String,
    created_ms: u64,
    counter: u64,
}

impl Order {
    fn after(&self, other: &Order) -> bool {
        if self.session == other.session {
            self.counter > other.counter
        } else {
            self.created_ms >= other.created_ms
        }
    }
}

fn key_digest(public: &[u8]) -> [u8; 32] {
    let digest = ring::digest::digest(&ring::digest::SHA256, public);
    let mut hash = [0u8; 32];
    hash.copy_from_slice(digest.as_ref());
    hash
}

/// Digests of the client public keys that opened a handshake, newest last.
/// Phones make a fresh key for every handshake, so a repeat is a replay.
#[derive(Default)]
struct SeenKeys(VecDeque<[u8; 32]>);

impl SeenKeys {
    /// False when the key was used before.
    fn insert(&mut self, public: &[u8]) -> bool {
        let hash = key_digest(public);
        if self.0.contains(&hash) {
            return false;
        }
        if self.0.len() >= MAX_SEEN_KEYS {
            self.0.pop_front();
        }
        self.0.push_back(hash);
        true
    }
}

struct Session {
    device: String,
    key: Key,
    window: crypto::ReplayWindow,
    sent: u64,
    created_ms: u64,
}

#[derive(Clone, Serialize, Debug, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct DeviceInfo {
    pub id: String,
    pub label: String,
    pub paired_ms: u64,
    pub last_seen_ms: u64,
    /// A watch is open: the page is in front and sees alerts there.
    #[serde(skip)]
    pub watching: bool,
    /// The page said it is in the background, whatever it still holds open.
    #[serde(skip)]
    pub away: bool,
}

/// A phone unpaired because its page was not opened for `DEVICE_IDLE_MS`.
#[derive(Clone, Serialize, Debug, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct ExpiredDevice {
    #[serde(skip)]
    pub device: String,
    pub label: String,
    pub at_ms: u64,
    /// The last alert telling the phone why could not be sent or never arrived.
    pub unreached: bool,
    /// That alert is still on its way (retries take about ten minutes); a new
    /// pairing code keeps the notice until it settles.
    #[serde(skip)]
    pub in_flight: bool,
}

/// Seals the reply to one request with the nonce and context reserved for it.
pub struct Reply {
    key: Key,
    nonce: crypto::Nonce,
    context: String,
}

impl Reply {
    pub fn seal(&self, plaintext: &[u8]) -> Vec<u8> {
        crypto::seal(&self.key, self.nonce, self.context.as_bytes(), plaintext)
    }
}

pub struct Request {
    pub method: String,
    pub params: Value,
    pub reply: Reply,
    /// The paired phone this session belongs to.
    pub device: String,
    /// The page's id for a state-changing request, so a retry is not run twice.
    pub request_id: Option<String>,
}

#[derive(Default)]
pub struct Auth {
    pairing: Option<Pairing>,
    /// Opened by a Telegram sign-in, beside the QR code's window and never replacing it.
    telegram: Option<Pairing>,
    devices: Vec<Device>,
    sessions: HashMap<String, Session>,
    /// Phones dropped for idleness that push has not been told about yet.
    expired: Vec<String>,
    /// The same, for the panel, until the next pairing code.
    notices: Vec<ExpiredDevice>,
}

pub fn valid_id(id: &str) -> bool {
    id.len() == ID_LEN * 2
        && id
            .bytes()
            .all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b))
}

fn session_context(device: &str) -> String {
    format!("terax/session/v1/{device}")
}

fn request_context(session: &str) -> String {
    format!("terax/rpc/v1/{session}")
}

fn reply_context(context: &str, client_public: &[u8]) -> String {
    format!("{context}/res/{}", crypto::hex(client_public))
}

/// The first half of a sealed P-256 exchange: the client's public key arrives
/// sealed with `auth_key`, which proves it holds that key. A session handshake
/// adds the device's handshake counter (8 bytes, big-endian) after the key; a
/// page from before counters sends the key alone.
fn open_handshake(
    auth_key: &Key,
    context: &str,
    body: &[u8],
) -> Result<(Vec<u8>, Option<u64>), Denied> {
    let (_, mut plain) =
        crypto::open(auth_key, context.as_bytes(), body).ok_or(Denied::Unauthorized)?;
    let counter = match plain.len() {
        PUBLIC_KEY_LEN => None,
        len if len == PUBLIC_KEY_LEN + COUNTER_LEN => {
            let mut bytes = [0u8; COUNTER_LEN];
            bytes.copy_from_slice(&plain[PUBLIC_KEY_LEN..]);
            plain.truncate(PUBLIC_KEY_LEN);
            Some(u64::from_be_bytes(bytes))
        }
        _ => return Err(Denied::Malformed),
    };
    Ok((plain, counter))
}

/// A session handshake is fresh when its counter is above the last accepted
/// one. A handshake without a counter (a page from before counters) is
/// accepted only while the device has never sent one.
fn fresh_counter(last: u64, counter: Option<u64>) -> bool {
    match counter {
        Some(counter) => counter > last,
        None => last == 0,
    }
}

/// `r`: 32 lowercase hex digits, or absent. Anything else is refused.
fn request_id(parsed: &Value) -> Result<Option<String>, Denied> {
    match parsed.get("r") {
        None | Some(Value::Null) => Ok(None),
        Some(Value::String(id)) if valid_id(id) => Ok(Some(id.clone())),
        Some(_) => Err(Denied::Malformed),
    }
}

/// The second half: the reply carries a fresh id and our public key, and is
/// bound to the client's key so an old reply cannot be passed off as this one;
/// both sides derive the next key from the shared secret.
fn answer_handshake(
    auth_key: &Key,
    context: &str,
    client_public: &[u8],
) -> Result<(String, Key, Vec<u8>), Denied> {
    let id = crypto::hex(&crypto::random::<ID_LEN>().ok_or(Denied::Unavailable)?);
    let info = format!("{context}/{id}");
    let (server_public, derived) =
        crypto::agree(client_public, auth_key, info.as_bytes()).ok_or(Denied::Malformed)?;
    let reply = serde_json::json!({ "id": id, "pub": crypto::hex(&server_public) }).to_string();
    let nonce = crypto::random::<{ crypto::NONCE_LEN }>().ok_or(Denied::Unavailable)?;
    let sealed = crypto::seal(
        auth_key,
        nonce,
        reply_context(context, client_public).as_bytes(),
        reply.as_bytes(),
    );
    Ok((id, derived, sealed))
}

impl Auth {
    /// Opens a new pairing window and returns its key for the QR link. An
    /// earlier unused code stops working.
    pub fn new_pairing(&mut self, now: u64) -> Option<Key> {
        let key = crypto::random::<{ crypto::KEY_LEN }>()?;
        self.devices
            .retain(|device| device.confirmed || device.via != Window::Qr);
        self.notices.retain(|notice| notice.in_flight);
        self.pairing = Some(Pairing {
            key,
            expires_ms: now + PAIRING_TTL_MS,
            seen_keys: HashSet::new(),
        });
        Some(key)
    }

    /// Opens the pairing window of a Telegram sign-in and returns its key. It
    /// replaces an earlier Telegram window, never the QR code's.
    pub fn new_telegram_pairing(&mut self, now: u64) -> Option<Key> {
        let key = crypto::random::<{ crypto::KEY_LEN }>()?;
        self.devices
            .retain(|device| device.confirmed || device.via != Window::Telegram);
        self.telegram = Some(Pairing {
            key,
            expires_ms: now + TELEGRAM_PAIRING_TTL_MS,
            seen_keys: HashSet::new(),
        });
        Some(key)
    }

    /// Telegram sign-in was turned off: its window closes, and phones that had
    /// not finished pairing through it are dropped.
    pub fn close_telegram_pairing(&mut self) {
        self.telegram = None;
        self.devices
            .retain(|device| device.confirmed || device.via != Window::Telegram);
    }

    /// The pairing key and its expiry while a phone may still use it.
    pub fn open_pairing(&self, now: u64) -> Option<(Key, u64)> {
        self.window(Window::Qr, now)
    }

    fn window(&self, window: Window, now: u64) -> Option<(Key, u64)> {
        match window {
            Window::Qr => self.pairing.as_ref(),
            Window::Telegram => self.telegram.as_ref(),
        }
        .filter(|pairing| now < pairing.expires_ms)
        .map(|pairing| (pairing.key, pairing.expires_ms))
    }

    fn window_mut(&mut self, window: Window) -> &mut Option<Pairing> {
        match window {
            Window::Qr => &mut self.pairing,
            Window::Telegram => &mut self.telegram,
        }
    }

    /// Pairs a phone through whichever open window's key sealed its handshake.
    pub fn pair(&mut self, now: u64, label: String, body: &[u8]) -> Result<Vec<u8>, Denied> {
        let mut opened = None;
        for window in [Window::Qr, Window::Telegram] {
            let Some((key, _)) = self.window(window, now) else {
                continue;
            };
            match open_handshake(&key, PAIR_CONTEXT, body) {
                Ok(handshake) => {
                    opened = Some((window, key, handshake));
                    break;
                }
                Err(Denied::Unauthorized) => continue,
                Err(other) => return Err(other),
            }
        }
        let (window, key, (client_public, counter)) = opened.ok_or(Denied::Unauthorized)?;
        if counter.is_some() {
            return Err(Denied::Malformed);
        }
        let Some(pairing) = self.window_mut(window).as_mut() else {
            return Err(Denied::Unauthorized);
        };
        if pairing.seen_keys.len() >= MAX_PAIRING_ATTEMPTS
            || !pairing.seen_keys.insert(key_digest(&client_public))
        {
            return Err(Denied::Unauthorized);
        }
        let (id, secret, reply) = answer_handshake(&key, PAIR_CONTEXT, &client_public)?;
        self.prune(now);
        if self
            .devices
            .iter()
            .filter(|device| device.confirmed)
            .count()
            >= MAX_DEVICES
        {
            return Err(Denied::Full);
        }
        let pending = self
            .devices
            .iter()
            .filter(|device| !device.confirmed)
            .count();
        if pending >= MAX_PENDING_DEVICES {
            if let Some(oldest) = self
                .devices
                .iter()
                .enumerate()
                .filter(|(_, device)| !device.confirmed)
                .min_by_key(|(_, device)| device.paired_ms)
                .map(|(index, _)| index)
            {
                self.devices.remove(oldest);
            }
        }
        let label = match window {
            Window::Qr => label,
            Window::Telegram => format!("Telegram \u{b7} {label}"),
        };
        self.devices.push(Device {
            id,
            secret,
            label,
            via: window,
            paired_ms: now,
            last_seen_ms: now,
            confirmed: false,
            seen_keys: SeenKeys::default(),
            watching: 0,
            away: false,
            newest: None,
            counter: 0,
            proved: VecDeque::new(),
        });
        Ok(reply)
    }

    pub fn open_session(
        &mut self,
        now: u64,
        device_id: &str,
        body: &[u8],
    ) -> Result<Vec<u8>, Denied> {
        self.prune(now);
        let device = self
            .devices
            .iter_mut()
            .find(|device| device.id == device_id)
            .ok_or(Denied::Unauthorized)?;
        let context = session_context(device_id);
        let (client_public, counter) = open_handshake(&device.secret, &context, body)?;
        if !fresh_counter(device.counter, counter) {
            return Err(Denied::Stale);
        }
        if !device.seen_keys.insert(&client_public) {
            return Err(Denied::Unauthorized);
        }
        let (id, key, reply) = answer_handshake(&device.secret, &context, &client_public)?;
        device.counter = counter.unwrap_or(device.counter);
        if !device.confirmed {
            device.confirmed = true;
            device.last_seen_ms = now;
            let via = device.via;
            *self.window_mut(via) = None;
            self.devices
                .retain(|device| device.confirmed || device.via != via);
        }
        let mut own: Vec<(String, u64)> = self
            .sessions
            .iter()
            .filter(|(_, session)| session.device == device_id)
            .map(|(id, session)| (id.clone(), session.created_ms))
            .collect();
        if own.len() >= MAX_SESSIONS_PER_DEVICE {
            own.sort_by_key(|(_, created)| *created);
            for (old, _) in own.iter().take(own.len() + 1 - MAX_SESSIONS_PER_DEVICE) {
                self.sessions.remove(old);
            }
        }
        self.sessions.insert(
            id,
            Session {
                device: device_id.to_string(),
                key,
                window: crypto::ReplayWindow::default(),
                sent: 0,
                created_ms: now,
            },
        );
        Ok(reply)
    }

    pub fn open_request(
        &mut self,
        now: u64,
        session_id: &str,
        body: &[u8],
    ) -> Result<Request, Denied> {
        self.prune(now);
        let session = self
            .sessions
            .get_mut(session_id)
            .ok_or(Denied::Unauthorized)?;
        let context = request_context(session_id);
        let (nonce, plain) =
            crypto::open(&session.key, context.as_bytes(), body).ok_or(Denied::Unauthorized)?;
        let counter = crypto::nonce_counter(&nonce, DIR_REQUEST).ok_or(Denied::Unauthorized)?;
        if !session.window.accept(counter) {
            return Err(Denied::Unauthorized);
        }
        let parsed: Value = serde_json::from_slice(&plain).map_err(|_| Denied::Malformed)?;
        let method = parsed
            .get("m")
            .and_then(Value::as_str)
            .filter(|method| !method.is_empty() && method.len() <= MAX_METHOD_LEN)
            .ok_or(Denied::Malformed)?
            .to_string();
        let params = parsed.get("p").cloned().unwrap_or(Value::Null);
        let request_id = request_id(&parsed)?;
        // Alerts the page kept on screen while visible, if it says.
        let proved: Vec<u64> = parsed
            .get(ALERTS_SEEN_FIELD)
            .and_then(Value::as_array)
            .map(|ids| {
                ids.iter()
                    .take(MAX_PROVED_PER_REQUEST)
                    .filter_map(Value::as_u64)
                    .collect()
            })
            .unwrap_or_default();
        session.sent += 1;
        let reply = Reply {
            key: session.key,
            nonce: crypto::counter_nonce(DIR_RESPONSE, session.sent),
            context: format!("{context}/res/{counter}"),
        };
        let device = session.device.clone();
        let order = Order {
            session: session_id.to_string(),
            created_ms: session.created_ms,
            counter,
        };
        if let Some(entry) = self.devices.iter_mut().find(|item| item.id == device) {
            entry.last_seen_ms = now;
            if entry
                .newest
                .as_ref()
                .is_none_or(|newest| order.after(newest))
            {
                entry.away = method == AWAY_METHOD;
                entry.newest = Some(order);
            }
            for id in proved {
                if !entry.proved.contains(&id) {
                    if entry.proved.len() >= MAX_PROVED {
                        entry.proved.pop_front();
                    }
                    entry.proved.push_back(id);
                }
            }
        }
        Ok(Request {
            method,
            params,
            reply,
            device,
            request_id,
        })
    }

    pub fn revoke(&mut self, device_id: &str) -> bool {
        let before = self.devices.len();
        self.devices.retain(|device| device.id != device_id);
        self.sessions
            .retain(|_, session| session.device != device_id);
        self.devices.len() != before
    }

    /// Paired phones, newest last. Requests keep a phone listed; opening a
    /// session alone does not, so a replayed session request cannot.
    pub fn devices(&self, now: u64) -> Vec<DeviceInfo> {
        self.devices
            .iter()
            .filter(|device| device.confirmed && !idle(device, now))
            .map(|device| DeviceInfo {
                id: device.id.clone(),
                label: device.label.clone(),
                paired_ms: device.paired_ms,
                last_seen_ms: device.last_seen_ms,
                watching: device.watching > 0,
                away: device.away,
            })
            .collect()
    }

    /// Whether this phone is still paired; a revoked one gets no sealed answers.
    pub fn is_paired(&self, device_id: &str) -> bool {
        self.devices
            .iter()
            .any(|device| device.confirmed && device.id == device_id)
    }

    /// Whether this paired phone's visible page proved it showed this alert
    /// and has not said since that it went away.
    pub fn saw_alert(&self, device_id: &str, alert: u64) -> bool {
        self.devices.iter().any(|device| {
            device.confirmed
                && device.id == device_id
                && !device.away
                && device.proved.contains(&alert)
        })
    }

    /// A watch from this phone is waiting for changes.
    pub fn begin_watch(&mut self, device_id: &str) {
        if let Some(device) = self.devices.iter_mut().find(|item| item.id == device_id) {
            device.watching += 1;
        }
    }

    /// That watch was answered; the phone counts as seen until now.
    pub fn end_watch(&mut self, device_id: &str, now: u64) {
        if let Some(device) = self.devices.iter_mut().find(|item| item.id == device_id) {
            device.watching = device.watching.saturating_sub(1);
            device.last_seen_ms = device.last_seen_ms.max(now);
        }
    }

    /// Phones unpaired for idleness since the last call, so the one holding a
    /// push subscription can be told why its alerts stop.
    pub fn take_expired(&mut self, now: u64) -> Vec<String> {
        self.prune(now);
        std::mem::take(&mut self.expired)
    }

    /// The last alert to these unpaired phones could not be sent or never
    /// arrived; their notices say so.
    pub fn farewell_missed(&mut self, devices: &[String]) {
        for notice in &mut self.notices {
            if devices.contains(&notice.device) {
                notice.unreached = true;
                notice.in_flight = false;
            }
        }
    }

    /// The last alert to these unpaired phones is on its way.
    pub fn farewell_started(&mut self, devices: &[String]) {
        for notice in &mut self.notices {
            if devices.contains(&notice.device) {
                notice.in_flight = true;
            }
        }
    }

    /// That alert settled: `missed` are the phones it did not reach.
    pub fn farewell_done(&mut self, planned: &[String], missed: &[String]) {
        for notice in &mut self.notices {
            if planned.contains(&notice.device) {
                notice.in_flight = false;
                notice.unreached |= missed.contains(&notice.device);
            }
        }
    }

    /// Phones unpaired for idleness since the last pairing code, for the panel.
    pub fn notices(&self) -> Vec<ExpiredDevice> {
        self.notices.clone()
    }

    fn prune(&mut self, now: u64) {
        let qr_open = self.window(Window::Qr, now).is_some();
        let telegram_open = self.window(Window::Telegram, now).is_some();
        let open = |via: Window| match via {
            Window::Qr => qr_open,
            Window::Telegram => telegram_open,
        };
        let before = self.devices.len();
        for device in &self.devices {
            if device.confirmed && idle(device, now) {
                self.expired.push(device.id.clone());
                if self.notices.len() >= MAX_NOTICES {
                    self.notices.remove(0);
                }
                self.notices.push(ExpiredDevice {
                    device: device.id.clone(),
                    label: device.label.clone(),
                    at_ms: now,
                    unreached: false,
                    in_flight: false,
                });
            }
        }
        self.devices
            .retain(|device| !idle(device, now) && (device.confirmed || open(device.via)));
        if self.devices.len() != before {
            let devices = &self.devices;
            self.sessions
                .retain(|_, session| devices.iter().any(|device| device.id == session.device));
        }
    }
}

fn idle(device: &Device, now: u64) -> bool {
    now.saturating_sub(device.last_seen_ms) >= DEVICE_IDLE_MS
}

/// A short name for the panel's device list, from the phone's User-Agent.
pub fn device_label(user_agent: &str) -> String {
    let ua = user_agent.to_ascii_lowercase();
    let platform = if ua.contains("iphone") {
        "iPhone"
    } else if ua.contains("ipad") {
        "iPad"
    } else if ua.contains("android") {
        "Android"
    } else if ua.contains("macintosh") || ua.contains("mac os x") {
        "Mac"
    } else if ua.contains("windows") {
        "Windows"
    } else if ua.contains("linux") {
        "Linux"
    } else {
        "Device"
    };
    let browser = if ua.contains("samsungbrowser") {
        Some("Samsung Internet")
    } else if ua.contains("miuibrowser") || ua.contains("xiaomi/miuibrowser") {
        Some("Mi Browser")
    } else if ua.contains("edga/") || ua.contains("edgios/") || ua.contains("edg/") {
        Some("Edge")
    } else if ua.contains("firefox/") || ua.contains("fxios/") {
        Some("Firefox")
    } else if ua.contains("chrome/") || ua.contains("crios/") {
        Some("Chrome")
    } else if ua.contains("safari/") {
        Some("Safari")
    } else {
        None
    };
    match browser {
        Some(browser) => format!("{platform} \u{b7} {browser}"),
        None => platform.to_string(),
    }
}

#[cfg(test)]
pub(super) mod tests {
    use super::*;
    use ring::agreement;
    use ring::rand::SystemRandom;

    /// The phone side of the protocol, mirroring `page/crypto.js`.
    pub struct Phone {
        pub device: String,
        device_secret: Key,
        pub session: String,
        session_key: Key,
        pub sent: u64,
        /// The session handshake counter, as the page keeps it in localStorage.
        pub counter: u64,
    }

    pub fn client_handshake(
        auth_key: &Key,
        context: &str,
        send: impl FnOnce(Vec<u8>) -> Result<Vec<u8>, Denied>,
    ) -> Result<(String, Key), Denied> {
        client_handshake_with(auth_key, context, None, send)
    }

    /// A handshake whose sealed payload carries `counter` after the key, as a
    /// session handshake does.
    pub fn client_handshake_with(
        auth_key: &Key,
        context: &str,
        counter: Option<u64>,
        send: impl FnOnce(Vec<u8>) -> Result<Vec<u8>, Denied>,
    ) -> Result<(String, Key), Denied> {
        let rng = SystemRandom::new();
        let private =
            agreement::EphemeralPrivateKey::generate(&agreement::ECDH_P256, &rng).unwrap();
        let public = private.compute_public_key().unwrap();
        let mut payload = public.as_ref().to_vec();
        if let Some(counter) = counter {
            payload.extend_from_slice(&counter.to_be_bytes());
        }
        let body = crypto::seal(
            auth_key,
            crypto::random().unwrap(),
            context.as_bytes(),
            &payload,
        );
        let reply = send(body)?;
        let (_, plain) = crypto::open(
            auth_key,
            reply_context(context, public.as_ref()).as_bytes(),
            &reply,
        )
        .expect("reply opens");
        let reply: Value = serde_json::from_slice(&plain).unwrap();
        let id = reply["id"].as_str().unwrap().to_string();
        let server_public: Vec<u8> = (0..reply["pub"].as_str().unwrap().len())
            .step_by(2)
            .map(|i| u8::from_str_radix(&reply["pub"].as_str().unwrap()[i..i + 2], 16).unwrap())
            .collect();
        let peer = agreement::UnparsedPublicKey::new(&agreement::ECDH_P256, server_public);
        let info = format!("{context}/{id}");
        let key = agreement::agree_ephemeral(private, &peer, |shared| {
            crypto::derive(shared, auth_key, info.as_bytes())
        })
        .unwrap();
        Ok((id, key))
    }

    impl Phone {
        pub fn pair(auth: &mut Auth, now: u64, pairing_key: &Key) -> Result<Phone, Denied> {
            let (device, device_secret) = client_handshake(pairing_key, PAIR_CONTEXT, |body| {
                auth.pair(now, "Android \u{b7} Chrome".into(), &body)
            })?;
            let mut phone = Phone {
                device,
                device_secret,
                session: String::new(),
                session_key: [0; 32],
                sent: 0,
                counter: 0,
            };
            phone.reconnect(auth, now)?;
            Ok(phone)
        }

        pub fn reconnect(&mut self, auth: &mut Auth, now: u64) -> Result<(), Denied> {
            self.counter += 1;
            let device = self.device.clone();
            let (session, key) = client_handshake_with(
                &self.device_secret,
                &session_context(&device),
                Some(self.counter),
                |body| auth.open_session(now, &device, &body),
            )?;
            self.session = session;
            self.session_key = key;
            self.sent = 0;
            Ok(())
        }

        pub fn request(&mut self, method: &str) -> (u64, Vec<u8>) {
            self.request_with(method, serde_json::json!({}))
        }

        /// A request with extra envelope fields (`r`, `ps`) beside `m` and `p`.
        pub fn request_with(&mut self, method: &str, extra: Value) -> (u64, Vec<u8>) {
            self.sent += 1;
            let mut envelope = serde_json::json!({ "m": method, "p": { "leaf": 1 } });
            if let (Some(envelope), Some(extra)) = (envelope.as_object_mut(), extra.as_object()) {
                envelope.extend(extra.clone());
            }
            let body = envelope.to_string();
            (
                self.sent,
                crypto::seal(
                    &self.session_key,
                    crypto::counter_nonce(DIR_REQUEST, self.sent),
                    request_context(&self.session).as_bytes(),
                    body.as_bytes(),
                ),
            )
        }

        pub fn open_reply(&self, counter: u64, sealed: &[u8]) -> Option<Vec<u8>> {
            let context = format!("{}/res/{counter}", request_context(&self.session));
            crypto::open(&self.session_key, context.as_bytes(), sealed).map(|(_, plain)| plain)
        }
    }

    fn opened() -> (Auth, Key) {
        let mut auth = Auth::default();
        let key = auth.new_pairing(1_000).unwrap();
        (auth, key)
    }

    #[test]
    fn a_paired_phone_exchanges_sealed_requests_and_replies() {
        let (mut auth, key) = opened();
        let mut phone = Phone::pair(&mut auth, 2_000, &key).unwrap();
        assert_eq!(auth.devices(10_000_000).len(), 1);
        assert_eq!(auth.devices(10_000_000)[0].label, "Android \u{b7} Chrome");

        let (counter, body) = phone.request("screen");
        let request = auth.open_request(3_000, &phone.session, &body).unwrap();
        assert_eq!(request.method, "screen");
        assert_eq!(request.params["leaf"], 1);
        let sealed = request.reply.seal(b"{\"ok\":true}");
        assert_eq!(
            phone.open_reply(counter, &sealed).as_deref(),
            Some(&b"{\"ok\":true}"[..])
        );
        assert!(
            phone.open_reply(counter + 1, &sealed).is_none(),
            "a reply is bound to its request"
        );
        assert_eq!(auth.devices(10_000_000)[0].last_seen_ms, 3_000);
    }

    #[test]
    fn the_pairing_code_works_once_and_expires() {
        let (mut auth, key) = opened();
        Phone::pair(&mut auth, 2_000, &key).unwrap();
        assert_eq!(auth.open_pairing(2_000), None);
        assert_eq!(
            Phone::pair(&mut auth, 2_100, &key).err(),
            Some(Denied::Unauthorized)
        );

        let fresh = auth.new_pairing(3_000).unwrap();
        assert_eq!(
            Phone::pair(&mut auth, 3_000 + PAIRING_TTL_MS, &fresh).err(),
            Some(Denied::Unauthorized)
        );
        assert_eq!(auth.devices(10_000_000).len(), 1);
    }

    #[test]
    fn a_lost_pairing_reply_does_not_burn_the_code() {
        let (mut auth, key) = opened();
        let (lost, lost_secret) = client_handshake(&key, PAIR_CONTEXT, |body| {
            auth.pair(2_000, "Lost".into(), &body)
        })
        .unwrap();
        assert!(
            auth.devices(2_000).is_empty(),
            "unconfirmed devices are not listed"
        );
        assert!(auth.open_pairing(2_000).is_some());

        let phone = Phone::pair(&mut auth, 2_100, &key).unwrap();
        assert_eq!(auth.devices(2_100).len(), 1);
        assert_eq!(auth.devices(2_100)[0].id, phone.device);
        assert_eq!(auth.open_pairing(2_100), None);
        assert_eq!(
            client_handshake(&lost_secret, &session_context(&lost), |body| {
                auth.open_session(2_200, &lost, &body)
            })
            .err(),
            Some(Denied::Unauthorized),
            "the other pending device was dropped when one confirmed"
        );
    }

    #[test]
    fn a_reply_cannot_be_reused_for_another_request() {
        let (mut auth, key) = opened();
        let mut first = None;
        let _ = client_handshake(&key, PAIR_CONTEXT, |body| {
            let reply = auth.pair(2_000, "A".into(), &body)?;
            first = Some(reply.clone());
            Ok(reply)
        })
        .unwrap();
        let stale = first.unwrap();
        let result = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
            client_handshake(&key, PAIR_CONTEXT, |_| Ok(stale.clone()))
        }));
        assert!(result.is_err(), "an old reply does not open for a new key");
    }

    #[test]
    fn a_wrong_key_never_pairs_or_burns_the_code() {
        let (mut auth, key) = opened();
        assert_eq!(
            Phone::pair(&mut auth, 2_000, &[9u8; 32]).err(),
            Some(Denied::Unauthorized)
        );
        assert!(auth.open_pairing(2_000).is_some());
        assert!(Phone::pair(&mut auth, 2_000, &key).is_ok());
    }

    #[test]
    fn replays_and_tampering_are_refused() {
        let (mut auth, key) = opened();
        let mut phone = Phone::pair(&mut auth, 2_000, &key).unwrap();
        let (_, first) = phone.request("list");
        let (_, second) = phone.request("list");
        assert!(auth.open_request(3_000, &phone.session, &second).is_ok());
        assert!(
            auth.open_request(3_000, &phone.session, &first).is_ok(),
            "reordering is fine"
        );
        assert_eq!(
            auth.open_request(3_000, &phone.session, &first)
                .err()
                .map(|_| ()),
            Some(())
        );
        let (_, mut third) = phone.request("list");
        let last = third.len() - 1;
        third[last] ^= 1;
        assert!(matches!(
            auth.open_request(3_000, &phone.session, &third),
            Err(Denied::Unauthorized)
        ));
        let (_, fourth) = phone.request("list");
        assert!(matches!(
            auth.open_request(3_000, "00000000000000000000000000000000", &fourth),
            Err(Denied::Unauthorized)
        ));
    }

    #[test]
    fn a_replayed_handshake_is_refused() {
        let (mut auth, key) = opened();
        let mut captured = None;
        let (device, secret) = client_handshake(&key, PAIR_CONTEXT, |body| {
            captured = Some(body.clone());
            auth.pair(2_000, "A".into(), &body)
        })
        .unwrap();
        assert_eq!(
            auth.pair(2_001, "A".into(), &captured.take().unwrap())
                .err(),
            Some(Denied::Unauthorized),
            "a pairing body works once"
        );

        let context = session_context(&device);
        client_handshake_with(&secret, &context, Some(1), |body| {
            captured = Some(body.clone());
            auth.open_session(2_100, &device, &body)
        })
        .unwrap();
        let body = captured.unwrap();
        for at in [2_200, 3_000] {
            assert_eq!(
                auth.open_session(at, &device, &body).err(),
                Some(Denied::Stale),
                "a session body opens one session"
            );
        }
        assert_eq!(auth.sessions.len(), 1);
        assert!(client_handshake_with(&secret, &context, Some(2), |body| {
            auth.open_session(3_100, &device, &body)
        })
        .is_ok());
    }

    #[test]
    fn session_handshakes_need_a_growing_counter_even_with_a_fresh_key() {
        let (mut auth, key) = opened();
        let (device, secret) = client_handshake(&key, PAIR_CONTEXT, |body| {
            auth.pair(2_000, "A".into(), &body)
        })
        .unwrap();
        let context = session_context(&device);
        let open = |auth: &mut Auth, counter: Option<u64>| {
            client_handshake_with(&secret, &context, counter, |body| {
                auth.open_session(2_100, &device, &body)
            })
            .map(drop)
        };
        assert_eq!(
            open(&mut auth, None),
            Ok(()),
            "a page from before counters still opens sessions"
        );
        assert_eq!(open(&mut auth, None), Ok(()));
        assert_eq!(open(&mut auth, Some(5)), Ok(()));
        for stale in [Some(5), Some(4), Some(0), None] {
            assert_eq!(
                open(&mut auth, stale),
                Err(Denied::Stale),
                "{stale:?} after 5 is refused, whatever key it carries"
            );
        }
        assert_eq!(open(&mut auth, Some(6)), Ok(()));
        assert_eq!(open(&mut auth, Some(u64::MAX)), Ok(()));
        assert_eq!(open(&mut auth, Some(u64::MAX)), Err(Denied::Stale));
    }

    #[test]
    fn a_pairing_code_remembers_every_key_and_takes_a_bounded_number_of_tries() {
        let (mut auth, key) = opened();
        let mut first = None;
        client_handshake(&key, PAIR_CONTEXT, |body| {
            first = Some(body.clone());
            auth.pair(2_000, "A".into(), &body)
        })
        .unwrap();
        for step in 1..MAX_PAIRING_ATTEMPTS as u64 {
            client_handshake(&key, PAIR_CONTEXT, |body| {
                auth.pair(2_000 + step, "B".into(), &body)
            })
            .unwrap();
        }
        assert_eq!(
            auth.pair(3_000, "A".into(), &first.unwrap()).err(),
            Some(Denied::Unauthorized),
            "the first key is still known after many others"
        );
        assert_eq!(
            client_handshake(&key, PAIR_CONTEXT, |body| auth.pair(
                3_000,
                "C".into(),
                &body
            ))
            .err(),
            Some(Denied::Unauthorized),
            "the code takes no more tries"
        );
        assert_eq!(
            client_handshake_with(&key, PAIR_CONTEXT, Some(1), |body| auth.pair(
                3_000,
                "C".into(),
                &body
            ))
            .err(),
            Some(Denied::Malformed),
            "a pairing handshake carries no counter"
        );
    }

    #[test]
    fn request_ids_are_parsed_strictly_and_optional() {
        let (mut auth, key) = opened();
        let mut phone = Phone::pair(&mut auth, 2_000, &key).unwrap();
        let (_, plain) = phone.request("send");
        assert_eq!(
            auth.open_request(3_000, &phone.session, &plain)
                .unwrap()
                .request_id,
            None
        );
        let id = "0123456789abcdef0123456789abcdef";
        let (_, with) = phone.request_with("send", serde_json::json!({ "r": id }));
        assert_eq!(
            auth.open_request(3_000, &phone.session, &with)
                .unwrap()
                .request_id
                .as_deref(),
            Some(id)
        );
        for bad in [
            serde_json::json!("0123456789ABCDEF0123456789abcdef"),
            serde_json::json!("abc"),
            serde_json::json!(7),
        ] {
            let (_, body) = phone.request_with("send", serde_json::json!({ "r": bad }));
            assert!(matches!(
                auth.open_request(3_000, &phone.session, &body),
                Err(Denied::Malformed)
            ));
        }
    }

    #[test]
    fn a_late_request_sent_before_away_does_not_clear_it() {
        let (mut auth, key) = opened();
        let mut phone = Phone::pair(&mut auth, 2_000, &key).unwrap();
        let (_, before) = phone.request("watch");
        let (_, away) = phone.request(AWAY_METHOD);
        auth.open_request(3_000, &phone.session, &away).unwrap();
        auth.open_request(3_100, &phone.session, &before).unwrap();
        assert!(auth.devices(3_100)[0].away);
        phone.reconnect(&mut auth, 4_000).unwrap();
        let (_, after) = phone.request("watch");
        auth.open_request(4_100, &phone.session, &after).unwrap();
        assert!(
            !auth.devices(4_100)[0].away,
            "a request from a newer session is newer"
        );
    }

    #[test]
    fn a_visible_page_proves_each_alert_it_showed_by_its_id() {
        let (mut auth, key) = opened();
        let mut phone = Phone::pair(&mut auth, 2_000, &key).unwrap();
        assert!(!auth.saw_alert(&phone.device, 7));
        let (_, old_page) = phone.request_with("watch", serde_json::json!({ "pe": 7, "ps": 7 }));
        auth.open_request(3_000, &phone.session, &old_page).unwrap();
        assert!(
            !auth.saw_alert(&phone.device, 7),
            "an epoch does not name the alert, so it proves nothing"
        );
        let (_, shown) = phone.request_with("watch", serde_json::json!({ "pa": [7, "x", 9] }));
        auth.open_request(3_100, &phone.session, &shown).unwrap();
        assert!(auth.saw_alert(&phone.device, 7));
        assert!(auth.saw_alert(&phone.device, 9));
        assert!(!auth.saw_alert(&phone.device, 8), "only the ids it named");
        let (_, away) = phone.request(AWAY_METHOD);
        auth.open_request(3_200, &phone.session, &away).unwrap();
        assert!(
            !auth.saw_alert(&phone.device, 7),
            "a page that went away since may not have seen it"
        );
        let many: Vec<u64> = (100..200).collect();
        let (_, flood) = phone.request_with("watch", serde_json::json!({ "pa": many }));
        auth.open_request(3_300, &phone.session, &flood).unwrap();
        assert!(auth.saw_alert(&phone.device, 115));
        assert!(
            !auth.saw_alert(&phone.device, 116),
            "at most {MAX_PROVED_PER_REQUEST} ids a request"
        );
        let more: Vec<u64> = (300..300 + MAX_PROVED_PER_REQUEST as u64).collect();
        let (_, more) = phone.request_with("watch", serde_json::json!({ "pa": more }));
        auth.open_request(3_400, &phone.session, &more).unwrap();
        assert!(
            !auth.saw_alert(&phone.device, 7),
            "past {MAX_PROVED} the oldest proofs go"
        );
        assert!(auth.saw_alert(&phone.device, 100));
        auth.revoke(&phone.device);
        assert!(!auth.saw_alert(&phone.device, 300));
    }

    #[test]
    fn away_holds_until_the_phone_asks_for_anything_else() {
        let (mut auth, key) = opened();
        let mut phone = Phone::pair(&mut auth, 2_000, &key).unwrap();
        auth.begin_watch(&phone.device);
        let (_, away) = phone.request(AWAY_METHOD);
        auth.open_request(3_000, &phone.session, &away).unwrap();
        auth.end_watch(&phone.device, 9_000);
        assert!(auth.devices(9_000)[0].away, "a watch ending is not a visit");
        let (_, watch) = phone.request("watch");
        auth.open_request(10_000, &phone.session, &watch).unwrap();
        assert!(
            !auth.devices(10_000)[0].away,
            "any other request is a visit"
        );
    }

    #[test]
    fn a_held_watch_marks_the_phone_as_looking_until_it_ends() {
        let (mut auth, key) = opened();
        let phone = Phone::pair(&mut auth, 2_000, &key).unwrap();
        assert!(!auth.devices(2_000)[0].watching);
        auth.begin_watch(&phone.device);
        auth.begin_watch(&phone.device);
        auth.end_watch(&phone.device, 5_000);
        assert!(auth.devices(30_000)[0].watching, "one watch is still open");
        auth.end_watch(&phone.device, 30_000);
        let info = &auth.devices(30_000)[0];
        assert!(!info.watching);
        assert_eq!(info.last_seen_ms, 30_000);
        auth.end_watch(&phone.device, 31_000);
        assert!(!auth.devices(31_000)[0].watching, "never below zero");
        assert!(auth.is_paired(&phone.device));
        auth.revoke(&phone.device);
        assert!(!auth.is_paired(&phone.device));
    }

    #[test]
    fn revoking_a_device_ends_its_sessions() {
        let (mut auth, key) = opened();
        let mut phone = Phone::pair(&mut auth, 2_000, &key).unwrap();
        assert!(auth.revoke(&phone.device));
        assert!(!auth.revoke(&phone.device));
        let (_, body) = phone.request("list");
        assert!(matches!(
            auth.open_request(3_000, &phone.session, &body),
            Err(Denied::Unauthorized)
        ));
        assert_eq!(phone.reconnect(&mut auth, 3_000), Err(Denied::Unauthorized));
    }

    #[test]
    fn a_reload_opens_a_new_session_and_old_ones_are_capped() {
        let (mut auth, key) = opened();
        let mut phone = Phone::pair(&mut auth, 2_000, &key).unwrap();
        let first = phone.session.clone();
        for step in 0..MAX_SESSIONS_PER_DEVICE as u64 {
            phone.reconnect(&mut auth, 3_000 + step).unwrap();
        }
        let (_, body) = phone.request("list");
        assert!(auth.open_request(4_000, &phone.session, &body).is_ok());
        assert!(
            !auth.sessions.contains_key(&first),
            "the oldest session was dropped"
        );
        assert_eq!(auth.sessions.len(), MAX_SESSIONS_PER_DEVICE);
    }

    #[test]
    fn idle_devices_expire_and_the_device_count_is_capped() {
        let (mut auth, _) = opened();
        for step in 0..MAX_DEVICES as u64 {
            let key = auth.new_pairing(2_000 + step).unwrap();
            Phone::pair(&mut auth, 2_000 + step, &key).unwrap();
        }
        let key = auth.new_pairing(3_000).unwrap();
        assert_eq!(
            Phone::pair(&mut auth, 3_000, &key).err(),
            Some(Denied::Full)
        );
        assert!(
            auth.open_pairing(3_000).is_some(),
            "a full list keeps the code for later"
        );

        let later = 2_000 + DEVICE_IDLE_MS + MAX_DEVICES as u64;
        let key = auth.new_pairing(later).unwrap();
        assert!(Phone::pair(&mut auth, later, &key).is_ok());
        assert_eq!(auth.devices(10_000_000).len(), 1);
    }

    #[test]
    fn a_phone_unpaired_for_idleness_is_reported_once_and_noted_for_the_panel() {
        let (mut auth, key) = opened();
        let phone = Phone::pair(&mut auth, 2_000, &key).unwrap();
        assert!(auth.take_expired(3_000).is_empty());
        let idle_at = 2_000 + DEVICE_IDLE_MS;
        assert_eq!(auth.take_expired(idle_at), vec![phone.device.clone()]);
        assert!(auth.take_expired(idle_at + 1).is_empty(), "told once");
        assert_eq!(
            auth.notices(),
            vec![ExpiredDevice {
                device: phone.device.clone(),
                label: "Android \u{b7} Chrome".into(),
                at_ms: idle_at,
                unreached: false,
                in_flight: false,
            }]
        );
        auth.farewell_missed(std::slice::from_ref(&phone.device));
        assert!(
            auth.notices()[0].unreached,
            "the panel says the phone was not told"
        );
        let key = auth.new_pairing(idle_at + 2).unwrap();
        assert!(
            auth.notices().is_empty(),
            "a new code clears a settled notice"
        );
        let other = Phone::pair(&mut auth, idle_at + 2, &key).unwrap();
        auth.revoke(&other.device);
        assert!(
            auth.take_expired(idle_at + 3).is_empty(),
            "a phone the user removed is not reported as idle"
        );
    }

    #[test]
    fn a_notice_whose_last_alert_is_still_on_its_way_outlives_a_new_code() {
        let (mut auth, key) = opened();
        let phone = Phone::pair(&mut auth, 2_000, &key).unwrap();
        let idle_at = 2_000 + DEVICE_IDLE_MS;
        let expired = auth.take_expired(idle_at);
        auth.farewell_started(&expired);
        auth.new_pairing(idle_at + 1).unwrap();
        assert_eq!(auth.notices().len(), 1, "kept while its alert retries");
        auth.farewell_done(&expired, &expired);
        let notices = auth.notices();
        assert!(notices[0].unreached && !notices[0].in_flight);
        assert_eq!(notices[0].device, phone.device);
        auth.new_pairing(idle_at + 2).unwrap();
        assert!(
            auth.notices().is_empty(),
            "shown, then cleared by the next code"
        );
    }

    #[test]
    fn ids_are_32_lowercase_hex_digits() {
        assert!(valid_id("0123456789abcdef0123456789abcdef"));
        assert!(!valid_id("0123456789ABCDEF0123456789abcdef"));
        assert!(!valid_id("0123456789abcdef"));
        assert!(!valid_id("../../etc/passwd/0123456789abcdef"));
    }

    #[test]
    fn device_labels_name_platform_and_browser() {
        assert_eq!(
            device_label("Mozilla/5.0 (Linux; Android 13; 22126RN91Y) AppleWebKit/537.36 (KHTML, like Gecko) Chrome/141.0.0.0 Mobile Safari/537.36"),
            "Android \u{b7} Chrome"
        );
        assert_eq!(
            device_label("Mozilla/5.0 (iPhone; CPU iPhone OS 18_0 like Mac OS X) AppleWebKit/605.1.15 (KHTML, like Gecko) Version/18.0 Mobile/15E148 Safari/604.1"),
            "iPhone \u{b7} Safari"
        );
        assert_eq!(device_label(""), "Device");
    }

    /// Drives `page/crypto.js` under Node's WebCrypto through a full pairing,
    /// session and sealed request, so both implementations must agree byte for
    /// byte. Skipped when Node is not installed.
    #[test]
    fn the_phone_page_crypto_interoperates_with_this_side() {
        use std::io::{BufRead, BufReader, Write};
        use std::process::{Command, Stdio};

        let Ok(node) = which::which("node") else {
            eprintln!("node not found; skipping the WebCrypto interop test");
            return;
        };
        let harness = concat!(
            env!("CARGO_MANIFEST_DIR"),
            "/src/modules/mobile/interop_harness.cjs"
        );
        let (mut auth, key) = opened();
        let mut child = Command::new(node)
            .arg(harness)
            .arg(crypto::hex(&key))
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::inherit())
            .spawn()
            .expect("spawn node");
        let mut stdin = child.stdin.take().unwrap();
        let mut lines = BufReader::new(child.stdout.take().unwrap()).lines();
        let unhex = |text: &str| -> Vec<u8> {
            (0..text.len())
                .step_by(2)
                .map(|i| u8::from_str_radix(&text[i..i + 2], 16).unwrap())
                .collect()
        };
        let mut outcome = None;
        for _ in 0..7 {
            let line = lines.next().expect("harness line").unwrap();
            let message: Value = serde_json::from_str(&line).unwrap();
            if let Some(fail) = message.get("fail") {
                panic!("harness failed: {fail}");
            }
            if let Some(done) = message.get("done") {
                outcome = Some(done.clone());
                break;
            }
            let body = unhex(message["body"].as_str().unwrap());
            let id = message["id"].as_str().unwrap_or_default();
            let step = message["step"].as_str().unwrap();
            if step == "replay" || step == "stale" {
                assert_eq!(
                    auth.open_session(10_000, id, &body).err(),
                    Some(Denied::Stale),
                    "{step} handshake is refused"
                );
                writeln!(stdin, "{}", serde_json::json!({ "error": "refused" })).unwrap();
                continue;
            }
            let reply = match step {
                "pair" => auth.pair(10_000, "Node".into(), &body),
                "session" => auth.open_session(10_000, id, &body),
                "rpc" => auth.open_request(10_000, id, &body).map(|request| {
                    assert_eq!(request.method, "screen");
                    assert_eq!(request.params["leaf"], 7);
                    request.reply.seal(br#"{"ok":true,"result":{"echo":7}}"#)
                }),
                step => panic!("unexpected step {step}"),
            }
            .expect("server side accepts the page's message");
            writeln!(
                stdin,
                "{}",
                serde_json::json!({ "body": crypto::hex(&reply) })
            )
            .unwrap();
        }
        assert!(child.wait().unwrap().success());
        let outcome = outcome.expect("harness finished");
        assert_eq!(outcome["ok"], true);
        assert_eq!(outcome["result"]["echo"], 7);
        assert_eq!(outcome["reopened"], true);
        assert_eq!(auth.devices(10_000_000).len(), 1);
    }

    #[test]
    fn a_telegram_window_pairs_one_phone_without_burning_the_qr_code() {
        let (mut auth, qr) = opened();
        let telegram = auth.new_telegram_pairing(1_500).unwrap();
        assert_ne!(telegram, qr);
        let phone = Phone::pair(&mut auth, 2_000, &telegram).unwrap();
        assert_eq!(
            auth.devices(2_000)[0].label,
            "Telegram \u{b7} Android \u{b7} Chrome"
        );
        assert!(auth.is_paired(&phone.device));
        assert!(
            auth.open_pairing(2_000).is_some(),
            "the QR code still works"
        );
        assert_eq!(
            Phone::pair(&mut auth, 2_100, &telegram).err(),
            Some(Denied::Unauthorized),
            "one phone per Telegram window"
        );
        let other = Phone::pair(&mut auth, 2_200, &qr).unwrap();
        assert_eq!(auth.devices(2_200)[1].label, "Android \u{b7} Chrome");
        assert!(auth.is_paired(&other.device));
        assert_eq!(auth.open_pairing(2_200), None, "the QR code is now used up");
    }

    #[test]
    fn a_telegram_window_is_short_and_replaced_by_the_next_sign_in() {
        let mut auth = Auth::default();
        let first = auth.new_telegram_pairing(1_000).unwrap();
        assert_eq!(auth.open_pairing(1_000), None, "no QR code was made");
        assert_eq!(
            Phone::pair(&mut auth, 1_000 + TELEGRAM_PAIRING_TTL_MS, &first).err(),
            Some(Denied::Unauthorized),
            "two minutes only"
        );
        let first = auth.new_telegram_pairing(2_000).unwrap();
        let second = auth.new_telegram_pairing(2_100).unwrap();
        assert_eq!(
            Phone::pair(&mut auth, 2_200, &first).err(),
            Some(Denied::Unauthorized)
        );
        assert!(Phone::pair(&mut auth, 2_200, &second).is_ok());
    }

    #[test]
    fn a_new_qr_code_keeps_a_phone_mid_way_through_telegram_pairing() {
        let mut auth = Auth::default();
        let telegram = auth.new_telegram_pairing(1_000).unwrap();
        let (device, device_secret) = client_handshake(&telegram, PAIR_CONTEXT, |body| {
            auth.pair(1_100, "iPhone \u{b7} Safari".into(), &body)
        })
        .unwrap();
        auth.new_pairing(1_200).unwrap();
        let context = session_context(&device);
        assert!(
            client_handshake_with(&device_secret, &context, Some(1), |body| {
                auth.open_session(1_300, &device, &body)
            })
            .is_ok(),
            "a new QR code drops only phones pairing through it"
        );
        assert!(auth.is_paired(&device));
        assert!(auth.open_pairing(1_300).is_some());
    }
}
