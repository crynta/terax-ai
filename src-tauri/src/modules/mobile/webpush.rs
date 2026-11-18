//! Web Push for the paired phone: VAPID (RFC 8292), aes128gcm payload
//! encryption (RFC 8291, RFC 8188) and delivery (RFC 8030). The endpoint comes
//! from the phone, so it is confined to known push services before any request.

use std::fmt;
use std::sync::OnceLock;
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use reqwest::Url;
use ring::rand::{SecureRandom, SystemRandom};
use ring::signature::{EcdsaKeyPair, KeyPair, ECDSA_P256_SHA256_FIXED_SIGNING};
use ring::{aead, agreement, hkdf};
use serde_json::Value;

const PUSH_HOSTS: &[&str] = &[
    "fcm.googleapis.com",
    "push.services.mozilla.com",
    "push.apple.com",
    "notify.windows.com",
];
const MAX_ENDPOINT_LEN: usize = 2048;
pub const MAX_PAYLOAD: usize = 3800;
const RECORD_SIZE: u32 = 4096;
const POINT_LEN: usize = 65;
const AUTH_LEN: usize = 16;
const SALT_LEN: usize = 16;
const JWT_LIFETIME_SECS: u64 = 12 * 60 * 60;
// Push services keep a message for at most four weeks.
const MAX_TTL_SECS: u32 = 28 * 24 * 60 * 60;
const REQUEST_TIMEOUT: Duration = Duration::from_secs(15);
const CONNECT_TIMEOUT: Duration = Duration::from_secs(10);
/// `sub` claim. Apple rejects tokens whose subject is not a mailto: or https: URL.
const VAPID_SUBJECT: &str = "https://github.com/crynta/terax-ai";

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum PushError {
    Subscription(&'static str),
    PayloadTooLarge,
    Crypto,
    Client(String),
}

impl fmt::Display for PushError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            PushError::Subscription(why) => write!(f, "invalid push subscription: {why}"),
            PushError::PayloadTooLarge => {
                write!(f, "push payload exceeds {MAX_PAYLOAD} bytes")
            }
            PushError::Crypto => write!(f, "push cryptography failed"),
            PushError::Client(why) => write!(f, "push client: {why}"),
        }
    }
}

impl std::error::Error for PushError {}

pub fn b64url_encode(bytes: &[u8]) -> String {
    const ALPHABET: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789-_";
    let mut out = String::with_capacity(bytes.len().div_ceil(3) * 4);
    for chunk in bytes.chunks(3) {
        let n = (u32::from(chunk[0]) << 16)
            | (u32::from(chunk.get(1).copied().unwrap_or(0)) << 8)
            | u32::from(chunk.get(2).copied().unwrap_or(0));
        for i in 0..=chunk.len() {
            out.push(ALPHABET[((n >> (18 - 6 * i)) & 0x3f) as usize] as char);
        }
    }
    out
}

/// Accepts base64url and standard base64, with or without padding. Rejects
/// stray characters and non-canonical trailing bits.
pub fn b64url_decode(text: &str) -> Option<Vec<u8>> {
    let body = text.trim_end_matches('=').as_bytes();
    let padding = text.len() - body.len();
    if padding > 2 || (padding > 0 && !text.len().is_multiple_of(4)) || body.len() % 4 == 1 {
        return None;
    }
    let value = |c: u8| -> Option<u32> {
        Some(match c {
            b'A'..=b'Z' => c - b'A',
            b'a'..=b'z' => c - b'a' + 26,
            b'0'..=b'9' => c - b'0' + 52,
            b'-' | b'+' => 62,
            b'_' | b'/' => 63,
            _ => return None,
        } as u32)
    };
    let mut out = Vec::with_capacity(body.len() * 3 / 4);
    for chunk in body.chunks(4) {
        let mut n = 0u32;
        for (i, &c) in chunk.iter().enumerate() {
            n |= value(c)? << (18 - 6 * i);
        }
        let bytes = n.to_be_bytes();
        let produced = chunk.len() - 1;
        if bytes[1 + produced..].iter().any(|&b| b != 0) {
            return None;
        }
        out.extend_from_slice(&bytes[1..1 + produced]);
    }
    Some(out)
}

fn host_allowed(host: &str) -> bool {
    PUSH_HOSTS.iter().any(|allowed| {
        host == *allowed
            || host
                .strip_suffix(allowed)
                .is_some_and(|prefix| prefix.len() > 1 && prefix.ends_with('.'))
    })
}

/// A push service URL that passed the allowlist. Its path is a capability, so
/// `Debug` shows only the host.
#[derive(Clone, PartialEq, Eq)]
pub struct Endpoint {
    url: Url,
    host: String,
}

impl Endpoint {
    pub fn parse(text: &str) -> Result<Self, PushError> {
        if text.len() > MAX_ENDPOINT_LEN {
            return Err(PushError::Subscription("endpoint too long"));
        }
        let url = Url::parse(text).map_err(|_| PushError::Subscription("endpoint is not a URL"))?;
        if url.scheme() != "https" {
            return Err(PushError::Subscription("endpoint is not https"));
        }
        if !url.username().is_empty() || url.password().is_some() {
            return Err(PushError::Subscription("endpoint carries credentials"));
        }
        if url.port().is_some_and(|port| port != 443) {
            return Err(PushError::Subscription("endpoint uses a non-default port"));
        }
        if url.fragment().is_some() {
            return Err(PushError::Subscription("endpoint has a fragment"));
        }
        // `domain()` is None for IP literals, including ones spelled in hex or octal.
        let host = url
            .domain()
            .ok_or(PushError::Subscription("endpoint host is not a domain"))?
            .to_ascii_lowercase();
        if !host_allowed(&host) {
            return Err(PushError::Subscription(
                "endpoint is not a known push service",
            ));
        }
        Ok(Self { url, host })
    }

    pub fn host(&self) -> &str {
        &self.host
    }

    /// The full capability URL. Tests only: it must never reach a log.
    #[cfg(test)]
    pub fn as_str(&self) -> &str {
        self.url.as_str()
    }

    fn audience(&self) -> String {
        format!("https://{}", self.host)
    }
}

impl fmt::Debug for Endpoint {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Endpoint")
            .field("host", &self.host)
            .finish()
    }
}

#[derive(Clone, PartialEq, Eq)]
pub struct Subscription {
    endpoint: Endpoint,
    p256dh: [u8; POINT_LEN],
    auth: [u8; AUTH_LEN],
}

#[cfg(test)]
impl Subscription {
    pub fn endpoint(&self) -> &Endpoint {
        &self.endpoint
    }
}

impl fmt::Debug for Subscription {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Subscription")
            .field("endpoint", &self.endpoint)
            .finish_non_exhaustive()
    }
}

/// Parses `PushSubscription.toJSON()`: `{"endpoint", "keys": {"p256dh", "auth"}}`.
pub fn parse_subscription(value: &Value) -> Result<Subscription, PushError> {
    let endpoint = value
        .get("endpoint")
        .and_then(Value::as_str)
        .ok_or(PushError::Subscription("missing endpoint"))?;
    let endpoint = Endpoint::parse(endpoint)?;
    let key = |name: &str| -> Result<Vec<u8>, PushError> {
        value
            .get("keys")
            .and_then(|keys| keys.get(name))
            .and_then(Value::as_str)
            .and_then(b64url_decode)
            .ok_or(PushError::Subscription("missing or malformed key"))
    };
    let p256dh: [u8; POINT_LEN] = key("p256dh")?
        .try_into()
        .map_err(|_| PushError::Subscription("p256dh is not an uncompressed point"))?;
    if p256dh[0] != 0x04 {
        return Err(PushError::Subscription(
            "p256dh is not an uncompressed point",
        ));
    }
    let auth: [u8; AUTH_LEN] = key("auth")?
        .try_into()
        .map_err(|_| PushError::Subscription("auth is not 16 bytes"))?;
    Ok(Subscription {
        endpoint,
        p256dh,
        auth,
    })
}

/// In-memory VAPID signing key. It is never persisted, so subscriptions made
/// against it die with the process.
pub struct VapidKey {
    pair: EcdsaKeyPair,
    rng: SystemRandom,
}

impl VapidKey {
    pub fn generate() -> Result<Self, PushError> {
        let rng = SystemRandom::new();
        let pkcs8 = EcdsaKeyPair::generate_pkcs8(&ECDSA_P256_SHA256_FIXED_SIGNING, &rng)
            .map_err(|_| PushError::Crypto)?;
        let pair = EcdsaKeyPair::from_pkcs8(&ECDSA_P256_SHA256_FIXED_SIGNING, pkcs8.as_ref(), &rng)
            .map_err(|_| PushError::Crypto)?;
        Ok(Self { pair, rng })
    }

    /// The page's `applicationServerKey`: the uncompressed point, base64url.
    pub fn public_key(&self) -> String {
        b64url_encode(self.pair.public_key().as_ref())
    }

    fn authorization(&self, endpoint: &Endpoint, now_secs: u64) -> Result<String, PushError> {
        let header = b64url_encode(br#"{"typ":"JWT","alg":"ES256"}"#);
        let claims = serde_json::json!({
            "aud": endpoint.audience(),
            "exp": now_secs + JWT_LIFETIME_SECS,
            "sub": VAPID_SUBJECT,
        });
        let claims = b64url_encode(claims.to_string().as_bytes());
        let signing_input = format!("{header}.{claims}");
        let signature = self
            .pair
            .sign(&self.rng, signing_input.as_bytes())
            .map_err(|_| PushError::Crypto)?;
        Ok(format!(
            "vapid t={signing_input}.{}, k={}",
            b64url_encode(signature.as_ref()),
            self.public_key()
        ))
    }
}

impl fmt::Debug for VapidKey {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("VapidKey")
            .field("public_key", &self.public_key())
            .finish()
    }
}

struct Len(usize);

impl hkdf::KeyType for Len {
    fn len(&self) -> usize {
        self.0
    }
}

fn hkdf_sha256<const N: usize>(salt: &[u8], ikm: &[u8], info: &[&[u8]]) -> [u8; N] {
    let mut out = [0u8; N];
    hkdf::Salt::new(hkdf::HKDF_SHA256, salt)
        .extract(ikm)
        .expand(info, Len(N))
        .and_then(|okm| okm.fill(&mut out))
        .expect("HKDF-SHA256 yields up to 32 bytes");
    out
}

/// RFC 8291 key schedule and the single aes128gcm record, given the ECDH
/// secret. Split out so the RFC's Appendix A vector can drive it.
fn encrypt_with(
    payload: &[u8],
    subscription: &Subscription,
    ecdh_secret: &[u8],
    as_public: &[u8],
    salt: &[u8; SALT_LEN],
) -> Result<Vec<u8>, PushError> {
    if payload.len() > MAX_PAYLOAD {
        return Err(PushError::PayloadTooLarge);
    }
    let ikm: [u8; 32] = hkdf_sha256(
        &subscription.auth,
        ecdh_secret,
        &[b"WebPush: info\0", &subscription.p256dh, as_public],
    );
    let cek: [u8; 16] = hkdf_sha256(salt, &ikm, &[b"Content-Encoding: aes128gcm\0"]);
    let nonce: [u8; 12] = hkdf_sha256(salt, &ikm, &[b"Content-Encoding: nonce\0"]);
    let key = aead::LessSafeKey::new(
        aead::UnboundKey::new(&aead::AES_128_GCM, &cek).map_err(|_| PushError::Crypto)?,
    );

    let id_len = u8::try_from(as_public.len()).map_err(|_| PushError::Crypto)?;
    let mut record = Vec::with_capacity(payload.len() + 1 + aead::MAX_TAG_LEN);
    record.extend_from_slice(payload);
    record.push(0x02);
    key.seal_in_place_append_tag(
        aead::Nonce::assume_unique_for_key(nonce),
        aead::Aad::empty(),
        &mut record,
    )
    .map_err(|_| PushError::Crypto)?;

    let mut body = Vec::with_capacity(SALT_LEN + 5 + as_public.len() + record.len());
    body.extend_from_slice(salt);
    body.extend_from_slice(&RECORD_SIZE.to_be_bytes());
    body.push(id_len);
    body.extend_from_slice(as_public);
    body.extend_from_slice(&record);
    Ok(body)
}

/// aes128gcm body for one subscription: fresh salt and ephemeral key per call,
/// one record of at most 4096 bytes.
pub fn encrypt(payload: &[u8], subscription: &Subscription) -> Result<Vec<u8>, PushError> {
    if payload.len() > MAX_PAYLOAD {
        return Err(PushError::PayloadTooLarge);
    }
    let rng = SystemRandom::new();
    let mut salt = [0u8; SALT_LEN];
    rng.fill(&mut salt).map_err(|_| PushError::Crypto)?;
    let private = agreement::EphemeralPrivateKey::generate(&agreement::ECDH_P256, &rng)
        .map_err(|_| PushError::Crypto)?;
    let public = private
        .compute_public_key()
        .map_err(|_| PushError::Crypto)?;
    let peer = agreement::UnparsedPublicKey::new(&agreement::ECDH_P256, subscription.p256dh);
    let secret = agreement::agree_ephemeral(private, &peer, |secret| secret.to_vec())
        .map_err(|_| PushError::Crypto)?;
    encrypt_with(payload, subscription, &secret, public.as_ref(), &salt)
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Urgency {
    Normal,
    High,
}

impl Urgency {
    fn as_str(self) -> &'static str {
        match self {
            Urgency::Normal => "normal",
            Urgency::High => "high",
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Outcome {
    Delivered,
    /// The push service no longer knows the subscription (404 or 410): drop it.
    Gone,
    Failed(String),
}

struct PushRequest {
    url: Url,
    headers: Vec<(&'static str, String)>,
    body: Vec<u8>,
}

fn build_request(
    key: &VapidKey,
    subscription: &Subscription,
    payload: &[u8],
    urgency: Urgency,
    ttl_secs: u32,
    now_secs: u64,
) -> Result<PushRequest, PushError> {
    let body = encrypt(payload, subscription)?;
    let headers = vec![
        ("Content-Encoding", "aes128gcm".to_owned()),
        ("Content-Type", "application/octet-stream".to_owned()),
        ("TTL", ttl_secs.min(MAX_TTL_SECS).to_string()),
        ("Urgency", urgency.as_str().to_owned()),
        (
            "Authorization",
            key.authorization(&subscription.endpoint, now_secs)?,
        ),
    ];
    Ok(PushRequest {
        url: subscription.endpoint.url.clone(),
        headers,
        body,
    })
}

fn classify(status: u16) -> Outcome {
    match status {
        200..=202 => Outcome::Delivered,
        404 | 410 => Outcome::Gone,
        _ => Outcome::Failed(format!("push service returned {status}")),
    }
}

static CRYPTO: OnceLock<()> = OnceLock::new();

/// The client `send` expects: no redirects (the allowlist is checked once, on
/// the endpoint), https only and bounded timeouts.
pub fn client() -> Result<reqwest::Client, PushError> {
    CRYPTO.get_or_init(|| {
        let _ = rustls::crypto::ring::default_provider().install_default();
    });
    reqwest::Client::builder()
        .redirect(reqwest::redirect::Policy::none())
        .https_only(true)
        .connect_timeout(CONNECT_TIMEOUT)
        .timeout(REQUEST_TIMEOUT)
        .build()
        .map_err(|err| PushError::Client(err.without_url().to_string()))
}

/// Sends one push. The caller's client must not follow redirects and must
/// carry a timeout; `client()` builds one.
pub async fn send(
    client: &reqwest::Client,
    key: &VapidKey,
    subscription: &Subscription,
    payload: &[u8],
    urgency: Urgency,
    ttl_secs: u32,
) -> Outcome {
    let host = subscription.endpoint.host();
    let now_secs = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |elapsed| elapsed.as_secs());
    let request = match build_request(key, subscription, payload, urgency, ttl_secs, now_secs) {
        Ok(request) => request,
        Err(err) => return Outcome::Failed(err.to_string()),
    };
    let mut builder = client
        .post(request.url)
        .timeout(REQUEST_TIMEOUT)
        .body(request.body);
    for (name, value) in request.headers {
        builder = builder.header(name, value);
    }
    match builder.send().await {
        Ok(response) => {
            let status = response.status().as_u16();
            let outcome = classify(status);
            if outcome != Outcome::Delivered {
                log::warn!("web push to {host} answered {status}");
            }
            outcome
        }
        Err(err) => {
            let err = err.without_url();
            log::warn!("web push to {host} failed: {err}");
            Outcome::Failed(err.to_string())
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use ring::signature::{UnparsedPublicKey, ECDSA_P256_SHA256_FIXED};
    use serde_json::json;

    const FCM: &str = "https://fcm.googleapis.com/fcm/send/dQw4w9WgXcQ:APA91bH-example_token";
    const MOZILLA: &str = "https://updates.push.services.mozilla.com/wpush/v2/gAAAAABexample";
    const APPLE: &str = "https://web.push.apple.com/QGuQyavXutnMbIEwfqv2sx3UZ5qzI-example";
    const WINDOWS: &str = "https://wns2-par02p.notify.windows.com/w/?token=BQYAAAexample";
    const UA_PUBLIC: &str =
        "BCVxsr7N_eNgVRqvHtD0zTZsEc6-VV-JvLexhqUzORcxaOzi6-AYWXvTBHm4bjyPjs7Vd8pZGH6SRpkNtoIAiw4";
    const AUTH: &str = "BTBZMqHH6r4Tts7J_aSIgg";

    fn subscription_json(endpoint: &str) -> Value {
        json!({ "endpoint": endpoint, "keys": { "p256dh": UA_PUBLIC, "auth": AUTH } })
    }

    fn subscription(endpoint: &str) -> Subscription {
        parse_subscription(&subscription_json(endpoint)).expect("valid subscription")
    }

    #[test]
    fn base64url_round_trips_every_length() {
        let data: Vec<u8> = (0..=255u8).collect();
        for len in 0..40 {
            let encoded = b64url_encode(&data[..len]);
            assert!(!encoded.contains(['=', '+', '/']));
            assert_eq!(b64url_decode(&encoded).unwrap(), &data[..len]);
        }
        assert_eq!(b64url_encode(b"\xfb\xff"), "-_8");
    }

    #[test]
    fn base64_decoding_tolerates_padding_and_the_standard_alphabet() {
        assert_eq!(b64url_decode("-_8").unwrap(), b"\xfb\xff");
        assert_eq!(b64url_decode("+/8=").unwrap(), b"\xfb\xff");
        assert_eq!(b64url_decode("YQ==").unwrap(), b"a");
        assert_eq!(b64url_decode("YQ").unwrap(), b"a");
        assert_eq!(b64url_decode("").unwrap(), b"");
    }

    #[test]
    fn base64_decoding_rejects_bad_input() {
        for bad in [
            "Y", "YQ=", "YQ===", "Y===", "YR", "Y Q", "YQ!x", "a=bc", "YWJj\n", "=",
        ] {
            assert_eq!(b64url_decode(bad), None, "{bad:?}");
        }
    }

    #[test]
    fn real_push_service_endpoints_are_accepted() {
        for endpoint in [FCM, MOZILLA, APPLE, WINDOWS] {
            let parsed = subscription(endpoint);
            assert_eq!(parsed.endpoint().as_str(), endpoint);
            assert_eq!(parsed.p256dh[0], 0x04);
            assert_eq!(parsed.auth.len(), 16);
        }
        let explicit_port = subscription("https://FCM.googleapis.com:443/fcm/send/x");
        assert_eq!(explicit_port.endpoint().host(), "fcm.googleapis.com");
        assert_eq!(
            explicit_port.endpoint().audience(),
            "https://fcm.googleapis.com"
        );
    }

    #[test]
    fn unsafe_or_unknown_endpoints_are_rejected() {
        let long = format!("https://fcm.googleapis.com/{}", "a".repeat(2048));
        for endpoint in [
            "http://fcm.googleapis.com/fcm/send/x",
            "https://142.250.74.106/fcm/send/x",
            "https://[2a00:1450:4001::200a]/fcm/send/x",
            "https://0x7f.1/x",
            "https://example.com/fcm/send/x",
            "https://localhost/x",
            "https://fcm.googleapis.com.evil.com/x",
            "https://evilfcm.googleapis.com/x",
            "https://notpush.apple.com/x",
            "https://googleapis.com/x",
            "https://user:pass@fcm.googleapis.com/x",
            "https://user@fcm.googleapis.com/x",
            "https://fcm.googleapis.com:8443/x",
            "https://fcm.googleapis.com/x#frag",
            "fcm.googleapis.com/x",
            long.as_str(),
        ] {
            assert!(
                parse_subscription(&subscription_json(endpoint)).is_err(),
                "{endpoint}"
            );
        }
        assert!(parse_subscription(&subscription_json("https://a.web.push.apple.com/x")).is_ok());
    }

    #[test]
    fn malformed_keys_are_rejected() {
        let compressed = b64url_encode(&[0x02; 33]);
        let wrong_prefix = b64url_encode(&[0x05; 65]);
        let short_auth = b64url_encode(&[1; 15]);
        let long_auth = b64url_encode(&[1; 17]);
        for (p256dh, auth) in [
            (compressed.as_str(), AUTH),
            (wrong_prefix.as_str(), AUTH),
            (UA_PUBLIC, short_auth.as_str()),
            (UA_PUBLIC, long_auth.as_str()),
            ("not base64!", AUTH),
        ] {
            let value = json!({ "endpoint": FCM, "keys": { "p256dh": p256dh, "auth": auth } });
            assert!(parse_subscription(&value).is_err());
        }
        assert!(parse_subscription(&json!({ "endpoint": FCM })).is_err());
        assert!(parse_subscription(&json!({ "keys": {} })).is_err());
        let padded = json!({ "endpoint": FCM, "keys": {
            "p256dh": format!("{}=", UA_PUBLIC.replace('-', "+").replace('_', "/")),
            "auth": "BTBZMqHH6r4Tts7J/aSIgg==",
        }});
        assert_eq!(parse_subscription(&padded).unwrap(), subscription(FCM));
    }

    #[test]
    fn debug_output_hides_the_endpoint_path() {
        let text = format!("{:?}", subscription(FCM));
        assert!(text.contains("fcm.googleapis.com"));
        assert!(!text.contains("example_token"));
    }

    #[test]
    fn vapid_authorization_is_a_verifiable_es256_token() {
        let key = VapidKey::generate().unwrap();
        let sub = subscription(MOZILLA);
        let now = 1_800_000_000;
        let header = key.authorization(sub.endpoint(), now).unwrap();
        let rest = header.strip_prefix("vapid t=").unwrap();
        let (token, public) = rest.split_once(", k=").unwrap();
        assert_eq!(public, key.public_key());
        let public = b64url_decode(public).unwrap();
        assert_eq!(public.len(), 65);
        assert_eq!(public[0], 0x04);

        let parts: Vec<&str> = token.split('.').collect();
        assert_eq!(parts.len(), 3);
        let jwt_header: Value = serde_json::from_slice(&b64url_decode(parts[0]).unwrap()).unwrap();
        assert_eq!(jwt_header, json!({ "typ": "JWT", "alg": "ES256" }));
        let claims: Value = serde_json::from_slice(&b64url_decode(parts[1]).unwrap()).unwrap();
        assert_eq!(claims["aud"], "https://updates.push.services.mozilla.com");
        let exp = claims["exp"].as_u64().unwrap();
        assert!(exp > now && exp <= now + 24 * 60 * 60);
        assert!(claims["sub"].as_str().unwrap().starts_with("https://"));

        let signature = b64url_decode(parts[2]).unwrap();
        assert_eq!(signature.len(), 64);
        let signed = format!("{}.{}", parts[0], parts[1]);
        UnparsedPublicKey::new(&ECDSA_P256_SHA256_FIXED, &public)
            .verify(signed.as_bytes(), &signature)
            .expect("signature verifies");
        let mut tampered = signed.into_bytes();
        tampered[0] ^= 1;
        assert!(UnparsedPublicKey::new(&ECDSA_P256_SHA256_FIXED, &public)
            .verify(&tampered, &signature)
            .is_err());
    }

    /// RFC 8291 Appendix A: the key schedule and record reproduce the RFC's
    /// message byte for byte from its ECDH secret, salt and server key.
    #[test]
    fn encryption_matches_the_rfc_8291_vector() {
        let as_public = b64url_decode(
            "BP4z9KsN6nGRTbVYI_c7VJSPQTBtkgcy27mlmlMoZIIgDll6e3vCYLocInmYWAmS6TlzAC8wEqKK6PBru3jl7A8",
        )
        .unwrap();
        let ecdh = b64url_decode("kyrL1jIIOHEzg3sM2ZWRHDRB62YACZhhSlknJ672kSs").unwrap();
        let salt: [u8; 16] = b64url_decode("DGv6ra1nlYgDCS1FRnbzlw")
            .unwrap()
            .try_into()
            .unwrap();
        let expected = b64url_decode(concat!(
            "DGv6ra1nlYgDCS1FRnbzlwAAEABBBP4z9KsN6nGRTbVYI_c7VJSPQTBtkgcy27ml",
            "mlMoZIIgDll6e3vCYLocInmYWAmS6TlzAC8wEqKK6PBru3jl7A8",
        ))
        .unwrap();
        let mut expected = expected;
        expected.extend(
            b64url_decode(concat!(
                "8pfeW0KbunFT06SuDKoJH9Ql87S1QUrdirN6GcG7sFz1y1sqLgVi1VhjVkHsUoEs",
                "bI_0LpXMuGvnzQ",
            ))
            .unwrap(),
        );
        let body = encrypt_with(
            b"When I grow up, I want to be a watermelon",
            &subscription(FCM),
            &ecdh,
            &as_public,
            &salt,
        )
        .unwrap();
        assert_eq!(body, expected);
    }

    #[test]
    fn encryption_bounds_the_payload_and_varies_per_message() {
        let sub = subscription(APPLE);
        let full = encrypt(&[7; MAX_PAYLOAD], &sub).unwrap();
        assert!(full.len() - 86 <= RECORD_SIZE as usize);
        assert_eq!(
            encrypt(&[7; MAX_PAYLOAD + 1], &sub),
            Err(PushError::PayloadTooLarge)
        );
        let a = encrypt(b"same", &sub).unwrap();
        let b = encrypt(b"same", &sub).unwrap();
        assert_ne!(a[..16], b[..16]);
        assert_ne!(a[21..86], b[21..86]);
        assert_eq!(a.len(), 86 + 4 + 1 + 16);
    }

    #[test]
    fn requests_carry_the_push_headers() {
        let key = VapidKey::generate().unwrap();
        let sub = subscription(WINDOWS);
        let request = build_request(&key, &sub, b"{}", Urgency::High, 60, 1_800_000_000).unwrap();
        assert_eq!(request.url.as_str(), WINDOWS);
        let header = |name: &str| {
            request
                .headers
                .iter()
                .find(|(n, _)| *n == name)
                .map(|(_, v)| v.as_str())
        };
        assert_eq!(header("Content-Encoding"), Some("aes128gcm"));
        assert_eq!(header("Content-Type"), Some("application/octet-stream"));
        assert_eq!(header("TTL"), Some("60"));
        assert_eq!(header("Urgency"), Some("high"));
        assert!(header("Authorization").unwrap().starts_with("vapid t="));
        assert_eq!(request.body[16..20], RECORD_SIZE.to_be_bytes());

        let normal = build_request(&key, &sub, b"", Urgency::Normal, u32::MAX, 0).unwrap();
        assert_eq!(
            normal.headers.iter().find(|(n, _)| *n == "TTL").unwrap().1,
            MAX_TTL_SECS.to_string()
        );
        assert!(normal
            .headers
            .iter()
            .any(|(n, v)| *n == "Urgency" && v == "normal"));
    }

    #[test]
    fn response_statuses_map_to_outcomes() {
        assert_eq!(classify(201), Outcome::Delivered);
        assert_eq!(classify(200), Outcome::Delivered);
        assert_eq!(classify(202), Outcome::Delivered);
        assert_eq!(classify(404), Outcome::Gone);
        assert_eq!(classify(410), Outcome::Gone);
        assert!(matches!(classify(301), Outcome::Failed(_)));
        assert!(matches!(classify(413), Outcome::Failed(_)));
        assert!(matches!(classify(429), Outcome::Failed(_)));
    }

    #[test]
    fn the_client_builds() {
        client().expect("push client");
    }

    /// Node's own ECDH, HKDF and AES-GCM decrypt what this side encrypts. The
    /// harness first checks itself against RFC 8291's example message.
    /// Skipped when Node is not installed.
    #[test]
    fn encryption_interoperates_with_node() {
        use std::io::{BufRead, BufReader, Write};
        use std::process::{Command, Stdio};

        let Ok(node) = which::which("node") else {
            eprintln!("node not found; skipping the Web Push interop test");
            return;
        };
        let harness = concat!(
            env!("CARGO_MANIFEST_DIR"),
            "/src/modules/mobile/webpush_harness.cjs"
        );
        let mut child = Command::new(node)
            .arg(harness)
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::inherit())
            .spawn()
            .expect("spawn node");
        let mut stdin = child.stdin.take().unwrap();
        let mut lines = BufReader::new(child.stdout.take().unwrap()).lines();
        let mut next = || -> Value {
            let line = lines.next().expect("harness line").unwrap();
            let message: Value = serde_json::from_str(&line).unwrap();
            if let Some(fail) = message.get("fail") {
                panic!("harness failed: {fail}");
            }
            message
        };

        assert_eq!(next()["rfc"], "ok");
        let receiver = next();
        let sub = parse_subscription(&json!({ "endpoint": FCM, "keys": receiver })).unwrap();
        let payloads: Vec<Vec<u8>> = vec![
            Vec::new(),
            br#"{"title":"Claude","body":"needs input"}"#.to_vec(),
            (0..MAX_PAYLOAD).map(|i| (i % 251) as u8).collect(),
        ];
        for payload in &payloads {
            let body = encrypt(payload, &sub).unwrap();
            writeln!(stdin, "{}", json!({ "body": b64url_encode(&body) })).unwrap();
            let reply = next();
            let plain = b64url_decode(reply["plain"].as_str().unwrap()).unwrap();
            assert_eq!(&plain, payload);
        }
        drop(stdin);
        assert!(child.wait().unwrap().success());
    }
}
