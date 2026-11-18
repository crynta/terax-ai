//! Who may use phone access. The QR code carries a one-time pairing key; a
//! phone that uses it gets a device secret through a P-256 exchange, and every
//! page load opens a session from that secret the same way. The code is used
//! up when the first such device opens a session, so a pairing reply lost on
//! the way does not burn it. Requests and
//! replies are AES-GCM sealed with the session key, so a tunnel only relays
//! ciphertext and a leaked link stops working once a phone has paired. Pure
//! state: callers pass the time.

use std::collections::HashMap;

use serde::Serialize;
use serde_json::Value;

use super::crypto::{self, Key};

pub const PAIRING_TTL_MS: u64 = 10 * 60 * 1000;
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

#[derive(Debug, PartialEq, Eq)]
pub enum Denied {
    Unauthorized,
    Malformed,
    Full,
    Unavailable,
}

struct Pairing {
    key: Key,
    expires_ms: u64,
}

struct Device {
    id: String,
    secret: Key,
    label: String,
    paired_ms: u64,
    last_seen_ms: u64,
    confirmed: bool,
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
}

#[derive(Default)]
pub struct Auth {
    pairing: Option<Pairing>,
    devices: Vec<Device>,
    sessions: HashMap<String, Session>,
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

/// One sealed P-256 exchange: the client's public key arrives sealed with
/// `auth_key`, which proves it holds that key; the reply carries a fresh id
/// and our public key, and is bound to the client's key so an old reply cannot
/// be passed off as this one; both sides derive the next key from the shared
/// secret.
fn handshake(auth_key: &Key, context: &str, body: &[u8]) -> Result<(String, Key, Vec<u8>), Denied> {
    let (_, client_public) =
        crypto::open(auth_key, context.as_bytes(), body).ok_or(Denied::Unauthorized)?;
    if client_public.len() != PUBLIC_KEY_LEN {
        return Err(Denied::Malformed);
    }
    let id = crypto::hex(&crypto::random::<ID_LEN>().ok_or(Denied::Unavailable)?);
    let info = format!("{context}/{id}");
    let (server_public, derived) =
        crypto::agree(&client_public, auth_key, info.as_bytes()).ok_or(Denied::Malformed)?;
    let reply = serde_json::json!({ "id": id, "pub": crypto::hex(&server_public) }).to_string();
    let nonce = crypto::random::<{ crypto::NONCE_LEN }>().ok_or(Denied::Unavailable)?;
    let sealed = crypto::seal(
        auth_key,
        nonce,
        reply_context(context, &client_public).as_bytes(),
        reply.as_bytes(),
    );
    Ok((id, derived, sealed))
}

impl Auth {
    /// Opens a new pairing window and returns its key for the QR link. An
    /// earlier unused code stops working.
    pub fn new_pairing(&mut self, now: u64) -> Option<Key> {
        let key = crypto::random::<{ crypto::KEY_LEN }>()?;
        self.devices.retain(|device| device.confirmed);
        self.pairing = Some(Pairing {
            key,
            expires_ms: now + PAIRING_TTL_MS,
        });
        Some(key)
    }

    /// The pairing key and its expiry while a phone may still use it.
    pub fn open_pairing(&self, now: u64) -> Option<(Key, u64)> {
        self.pairing
            .as_ref()
            .filter(|pairing| now < pairing.expires_ms)
            .map(|pairing| (pairing.key, pairing.expires_ms))
    }

    pub fn pair(&mut self, now: u64, label: String, body: &[u8]) -> Result<Vec<u8>, Denied> {
        let (key, _) = self.open_pairing(now).ok_or(Denied::Unauthorized)?;
        let (id, secret, reply) = handshake(&key, PAIR_CONTEXT, body)?;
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
        self.devices.push(Device {
            id,
            secret,
            label,
            paired_ms: now,
            last_seen_ms: now,
            confirmed: false,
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
        let (id, key, reply) = handshake(&device.secret, &session_context(device_id), body)?;
        if !device.confirmed {
            device.confirmed = true;
            device.last_seen_ms = now;
            self.pairing = None;
            self.devices.retain(|device| device.confirmed);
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
        session.sent += 1;
        let reply = Reply {
            key: session.key,
            nonce: crypto::counter_nonce(DIR_RESPONSE, session.sent),
            context: format!("{context}/res/{counter}"),
        };
        let device = session.device.clone();
        if let Some(entry) = self.devices.iter_mut().find(|item| item.id == device) {
            entry.last_seen_ms = now;
        }
        Ok(Request {
            method,
            params,
            reply,
            device,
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
            })
            .collect()
    }

    fn prune(&mut self, now: u64) {
        let pairing_open = self.open_pairing(now).is_some();
        let before = self.devices.len();
        self.devices
            .retain(|device| !idle(device, now) && (device.confirmed || pairing_open));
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
    }

    pub fn client_handshake(
        auth_key: &Key,
        context: &str,
        send: impl FnOnce(Vec<u8>) -> Result<Vec<u8>, Denied>,
    ) -> Result<(String, Key), Denied> {
        let rng = SystemRandom::new();
        let private =
            agreement::EphemeralPrivateKey::generate(&agreement::ECDH_P256, &rng).unwrap();
        let public = private.compute_public_key().unwrap();
        let body = crypto::seal(
            auth_key,
            crypto::random().unwrap(),
            context.as_bytes(),
            public.as_ref(),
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
            };
            phone.reconnect(auth, now)?;
            Ok(phone)
        }

        pub fn reconnect(&mut self, auth: &mut Auth, now: u64) -> Result<(), Denied> {
            let device = self.device.clone();
            let (session, key) =
                client_handshake(&self.device_secret, &session_context(&device), |body| {
                    auth.open_session(now, &device, &body)
                })?;
            self.session = session;
            self.session_key = key;
            self.sent = 0;
            Ok(())
        }

        pub fn request(&mut self, method: &str) -> (u64, Vec<u8>) {
            self.sent += 1;
            let body = serde_json::json!({ "m": method, "p": { "leaf": 1 } }).to_string();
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
        for _ in 0..4 {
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
            let reply = match message["step"].as_str().unwrap() {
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
        assert_eq!(auth.devices(10_000_000).len(), 1);
    }
}
