//! Telegram sign-in: a page opened as a Telegram Mini App proves who opened
//! it with init data that Telegram signs with the bot's token. Terax accepts
//! it only from the configured owner, once, and only while fresh, and then
//! hands out a one-time pairing key for a short pairing window. Pure: callers
//! pass the time and the token.

use std::collections::VecDeque;

use ring::hmac;
use serde::Deserialize;

pub const TOKEN_SERVICE: &str = "terax-ai";
pub const TOKEN_ACCOUNT: &str = "telegram-bot-token";
const MAX_INIT_DATA_BYTES: usize = 8 * 1024;
/// Init data older than this is refused (Telegram signs it when the Mini App opens).
pub const MAX_AGE_SECS: u64 = 10 * 60;
/// Init data dated this far ahead of our clock is still accepted.
const MAX_CLOCK_SKEW_SECS: u64 = 60;
/// Sign-in attempts accepted per minute, whatever their outcome.
pub const MAX_ATTEMPTS_PER_MINUTE: usize = 8;
const ATTEMPT_WINDOW_MS: u64 = 60_000;
/// Accepted init data remembered until it expires. The attempt limit keeps
/// fewer than this alive at once; past it sign-in is refused, never a replay let in.
const MAX_USED: usize = 128;
const HASH_LEN: usize = 32;

#[derive(Debug, PartialEq, Eq)]
pub enum TgAuthError {
    Malformed,
    MissingHash,
    BadSignature,
    Expired,
    MissingUser,
}

#[derive(Debug, PartialEq, Eq)]
pub struct Verified {
    pub user_id: i64,
    pub auth_date: u64,
    /// The signature Telegram made, which names this init data however it is encoded.
    pub hash: [u8; HASH_LEN],
}

#[derive(Deserialize)]
struct TelegramUser {
    id: i64,
}

/// The key Telegram's Mini App signatures are checked with: HMAC-SHA256 of the
/// bot token, keyed with the constant "WebAppData".
pub fn secret_key(bot_token: &str) -> [u8; HASH_LEN] {
    let tag = hmac::sign(
        &hmac::Key::new(hmac::HMAC_SHA256, b"WebAppData"),
        bot_token.as_bytes(),
    );
    let mut secret = [0u8; HASH_LEN];
    secret.copy_from_slice(tag.as_ref());
    secret
}

/// `<bot id>:<secret>` as BotFather issues it.
pub fn is_valid_bot_token(token: &str) -> bool {
    let Some((id, secret)) = token.split_once(':') else {
        return false;
    };
    (5..=12).contains(&id.len())
        && id.bytes().all(|byte| byte.is_ascii_digit())
        && (30..=64).contains(&secret.len())
        && secret
            .bytes()
            .all(|byte| byte.is_ascii_alphanumeric() || matches!(byte, b'_' | b'-'))
}

/// The owner's Telegram user id: digits only, positive.
pub fn parse_owner_id(text: &str) -> Result<i64, String> {
    let text = text.trim();
    let digits = !text.is_empty() && text.len() <= 19 && text.bytes().all(|b| b.is_ascii_digit());
    digits
        .then(|| text.parse::<i64>().ok())
        .flatten()
        .filter(|id| *id > 0)
        .ok_or_else(|| "The Telegram user ID must be digits only.".to_string())
}

/// Checks init data as Telegram documents it: every field but `hash`, sorted
/// by key and joined as `key=value` lines, signed with `secret_key(token)`.
pub fn verify_with_secret(
    init_data: &str,
    secret: &[u8; HASH_LEN],
    now_secs: u64,
    max_age_secs: u64,
) -> Result<Verified, TgAuthError> {
    if init_data.len() > MAX_INIT_DATA_BYTES {
        return Err(TgAuthError::Malformed);
    }
    let mut pairs = parse_query(init_data)?;
    let hash_index = pairs
        .iter()
        .position(|(key, _)| key == "hash")
        .ok_or(TgAuthError::MissingHash)?;
    let (_, hash) = pairs.swap_remove(hash_index);
    let hash = decode_hash(&hash).ok_or(TgAuthError::BadSignature)?;
    pairs.sort_unstable_by(|a, b| a.0.cmp(&b.0));
    let check = pairs
        .iter()
        .map(|(key, value)| format!("{key}={value}"))
        .collect::<Vec<_>>()
        .join("\n");
    hmac::verify(
        &hmac::Key::new(hmac::HMAC_SHA256, secret),
        check.as_bytes(),
        &hash,
    )
    .map_err(|_| TgAuthError::BadSignature)?;

    let value = |name: &str| {
        pairs
            .iter()
            .find(|(key, _)| key == name)
            .map(|(_, value)| value.as_str())
    };
    let auth_date = value("auth_date")
        .and_then(|date| date.parse::<u64>().ok())
        .ok_or(TgAuthError::Malformed)?;
    if auth_date > now_secs.saturating_add(MAX_CLOCK_SKEW_SECS)
        || now_secs.saturating_sub(auth_date) > max_age_secs
    {
        return Err(TgAuthError::Expired);
    }
    let user = value("user").ok_or(TgAuthError::MissingUser)?;
    let user: TelegramUser = serde_json::from_str(user).map_err(|_| TgAuthError::MissingUser)?;
    Ok(Verified {
        user_id: user.id,
        auth_date,
        hash,
    })
}

fn decode_hash(text: &str) -> Option<[u8; HASH_LEN]> {
    if text.len() != HASH_LEN * 2 {
        return None;
    }
    let mut out = [0u8; HASH_LEN];
    for (index, pair) in text.as_bytes().chunks(2).enumerate() {
        out[index] = hex_value(pair[0])? << 4 | hex_value(pair[1])?;
    }
    Some(out)
}

fn parse_query(query: &str) -> Result<Vec<(String, String)>, TgAuthError> {
    let mut pairs: Vec<(String, String)> = Vec::new();
    for segment in query.split('&').filter(|segment| !segment.is_empty()) {
        let (key, value) = segment.split_once('=').unwrap_or((segment, ""));
        let key = percent_decode(key).ok_or(TgAuthError::Malformed)?;
        if pairs.iter().any(|(existing, _)| *existing == key) {
            return Err(TgAuthError::Malformed);
        }
        let value = percent_decode(value).ok_or(TgAuthError::Malformed)?;
        pairs.push((key, value));
    }
    Ok(pairs)
}

fn percent_decode(input: &str) -> Option<String> {
    let bytes = input.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut index = 0;
    while index < bytes.len() {
        match bytes[index] {
            b'%' => {
                let high = hex_value(*bytes.get(index + 1)?)?;
                let low = hex_value(*bytes.get(index + 2)?)?;
                out.push(high << 4 | low);
                index += 3;
            }
            b'+' => {
                out.push(b' ');
                index += 1;
            }
            byte => {
                out.push(byte);
                index += 1;
            }
        }
    }
    String::from_utf8(out).ok()
}

fn hex_value(byte: u8) -> Option<u8> {
    (byte as char).to_digit(16).map(|digit| digit as u8)
}

#[derive(Debug, PartialEq, Eq)]
pub enum TgDenied {
    /// More than `MAX_ATTEMPTS_PER_MINUTE` tries in the last minute.
    RateLimited,
    /// Bad or missing signature, someone other than the owner, stale, or used before.
    Unauthorized,
}

/// Admits Telegram sign-ins: a bounded number of attempts a minute, only the
/// owner's fresh init data, and each init data once.
#[derive(Default)]
pub struct PairGate {
    attempts: VecDeque<u64>,
    /// Signatures of accepted init data with the time they stop being fresh.
    used: VecDeque<([u8; HASH_LEN], u64)>,
}

impl PairGate {
    /// `authorization` is the request's `Authorization` header (`tma <init data>`).
    pub fn admit(
        &mut self,
        now_ms: u64,
        authorization: Option<&str>,
        secret: &[u8; HASH_LEN],
        owner: i64,
    ) -> Result<Verified, TgDenied> {
        while self
            .attempts
            .front()
            .is_some_and(|at| now_ms.saturating_sub(*at) >= ATTEMPT_WINDOW_MS)
        {
            self.attempts.pop_front();
        }
        self.used.retain(|(_, until)| *until > now_ms);

        // The signature is checked first so a stranger's failures, which are all
        // that count against the limit, never lock the owner out: only the
        // owner's fresh, signed launch data passes, however often others try.
        let verified = authorization
            .and_then(|value| value.split_once(' '))
            .filter(|(scheme, _)| scheme.eq_ignore_ascii_case("tma"))
            .map(|(_, data)| data.trim())
            .and_then(|init_data| {
                verify_with_secret(init_data, secret, now_ms / 1000, MAX_AGE_SECS).ok()
            })
            .filter(|verified| {
                verified.user_id == owner
                    && !self.used.iter().any(|(hash, _)| *hash == verified.hash)
            });
        let Some(verified) = verified else {
            if self.attempts.len() >= MAX_ATTEMPTS_PER_MINUTE {
                return Err(TgDenied::RateLimited);
            }
            self.attempts.push_back(now_ms);
            return Err(TgDenied::Unauthorized);
        };
        if self.used.len() >= MAX_USED {
            return Err(TgDenied::RateLimited);
        }
        let until = verified
            .auth_date
            .saturating_add(MAX_AGE_SECS)
            .saturating_add(1)
            .saturating_mul(1000);
        self.used.push_back((verified.hash, until));
        Ok(verified)
    }
}

#[cfg(test)]
pub(super) mod tests {
    use super::*;

    pub const TOKEN: &str = "1234567890:AAHdqTcvCH1vGWJxfSeofSAs0K5PALDsawQ";
    const NOW: u64 = 1_790_000_000;
    const OWNER: i64 = 279058397;
    const USER: &str = r#"{"id":279058397,"first_name":"Vlad Ø","username":"vdkfrost","language_code":"ru","allows_write_to_pm":true}"#;

    fn hex(bytes: &[u8]) -> String {
        bytes.iter().map(|byte| format!("{byte:02x}")).collect()
    }

    fn encode(value: &str) -> String {
        value
            .bytes()
            .map(|byte| match byte {
                b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'-' | b'_' | b'.' | b'~' => {
                    (byte as char).to_string()
                }
                _ => format!("%{byte:02X}"),
            })
            .collect()
    }

    fn fields_with(user: &str, auth_date: &str) -> Vec<(&'static str, String)> {
        vec![
            ("query_id", "AAHdF6IQAAAAAN0XohDhrOrc".into()),
            ("user", user.into()),
            ("auth_date", auth_date.into()),
            (
                "signature",
                "6fbdaab833d39f54518bd5c3eb3f511d03e8de6ab3b8e4e1".into(),
            ),
        ]
    }

    fn fields(auth_date: &str) -> Vec<(&'static str, String)> {
        fields_with(USER, auth_date)
    }

    pub fn sign(fields: &[(&str, String)], token: &str) -> String {
        let mut sorted = fields.to_vec();
        sorted.sort_by(|a, b| a.0.cmp(b.0));
        let check = sorted
            .iter()
            .map(|(key, value)| format!("{key}={value}"))
            .collect::<Vec<_>>()
            .join("\n");
        let tag = hmac::sign(
            &hmac::Key::new(hmac::HMAC_SHA256, &secret_key(token)),
            check.as_bytes(),
        );
        fields
            .iter()
            .map(|(key, value)| format!("{key}={}", encode(value)))
            .chain(std::iter::once(format!("hash={}", hex(tag.as_ref()))))
            .collect::<Vec<_>>()
            .join("&")
    }

    /// Init data signed by the owner at `auth_date` (seconds).
    pub fn owner_init_data(auth_date: u64) -> String {
        sign(&fields(&auth_date.to_string()), TOKEN)
    }

    fn verify(init: &str, now: u64) -> Result<Verified, TgAuthError> {
        verify_with_secret(init, &secret_key(TOKEN), now, 24 * 3600)
    }

    #[test]
    fn hmac_matches_rfc_4231() {
        let cases: [(&[u8], &[u8], &str); 3] = [
            (
                &[0x0b; 20],
                b"Hi There",
                "b0344c61d8db38535ca8afceaf0bf12b881dc200c9833da726e9376c2e32cff7",
            ),
            (
                b"Jefe",
                b"what do ya want for nothing?",
                "5bdcc146bf60754e6a042426089575c75a003f089d2739839dec58b964ec3843",
            ),
            (
                &[0xaa; 131],
                b"Test Using Larger Than Block-Size Key - Hash Key First",
                "60e431591ee0b67f0d8a26aacbf5b77f8e0bc6213728c5140546040f0ee37f54",
            ),
        ];
        for (key, message, expected) in cases {
            let tag = hmac::sign(&hmac::Key::new(hmac::HMAC_SHA256, key), message);
            assert_eq!(hex(tag.as_ref()), expected);
        }
    }

    /// Computed independently with Python's `hmac` module from Telegram's
    /// documented algorithm, so a mistake shared by `sign` and the checker shows.
    #[test]
    fn matches_an_independently_computed_vector() {
        assert_eq!(
            hex(&secret_key(TOKEN)),
            "580476758538658b0e346e4da9c10994b0352eebae573e551a97a673fa3a88f1"
        );
        let init = "query_id=AAHdF6IQAAAAAN0XohDhrOrc&user=%7B%22id%22%3A279058397%2C%22first_name%22%3A%22Vlad%22%2C%22username%22%3A%22vdkfrost%22%7D&auth_date=1790000000&signature=abc123&hash=b53b672161b637e8b68073e220b4452efc8e43ac20fee7fb2ecf7ad9238407d5";
        let verified = verify(init, 1_790_000_100).expect("valid");
        assert_eq!(verified.user_id, OWNER);
        assert_eq!(verified.auth_date, 1_790_000_000);
        assert_eq!(
            hex(&verified.hash),
            "b53b672161b637e8b68073e220b4452efc8e43ac20fee7fb2ecf7ad9238407d5"
        );
    }

    #[test]
    fn accepts_signed_init_data_in_either_hex_case() {
        let init = sign(&fields(&(NOW - 10).to_string()), TOKEN);
        assert_eq!(verify(&init, NOW).expect("valid").user_id, OWNER);
        let (head, hash) = init.split_at(init.find("hash=").expect("hash") + 5);
        let upper = format!("{head}{}", hash.to_ascii_uppercase());
        assert!(verify(&upper, NOW).is_ok());
    }

    #[test]
    fn signature_field_is_part_of_the_check_string() {
        let init = sign(&fields(&NOW.to_string()), TOKEN);
        let without_signature = init
            .split('&')
            .filter(|pair| !pair.starts_with("signature="))
            .collect::<Vec<_>>()
            .join("&");
        assert_eq!(
            verify(&without_signature, NOW),
            Err(TgAuthError::BadSignature)
        );
    }

    #[test]
    fn rejects_tampering_and_wrong_token() {
        let init = sign(&fields(&NOW.to_string()), TOKEN);
        let tampered = init.replace("279058397", "279058398");
        assert_eq!(verify(&tampered, NOW), Err(TgAuthError::BadSignature));
        assert_eq!(
            verify(&format!("{init}&extra=1"), NOW),
            Err(TgAuthError::BadSignature)
        );
        let other = "1234567890:AAHdqTcvCH1vGWJxfSeofSAs0K5PALDsawR";
        assert_eq!(
            verify_with_secret(&init, &secret_key(other), NOW, 600),
            Err(TgAuthError::BadSignature)
        );
        let short = init.replace("hash=", "hash=0");
        assert_eq!(verify(&short, NOW), Err(TgAuthError::BadSignature));
    }

    #[test]
    fn rejects_stale_and_future_auth_dates() {
        let max = MAX_AGE_SECS;
        let check =
            |date: u64| verify_with_secret(&owner_init_data(date), &secret_key(TOKEN), NOW, max);
        assert_eq!(check(NOW - max - 1), Err(TgAuthError::Expired));
        assert!(check(NOW - max).is_ok());
        assert!(check(NOW + 60).is_ok());
        assert_eq!(check(NOW + 61), Err(TgAuthError::Expired));
        let bad_date = sign(&fields("soon"), TOKEN);
        assert_eq!(verify(&bad_date, NOW), Err(TgAuthError::Malformed));
    }

    #[test]
    fn rejects_missing_hash_user_and_malformed_queries() {
        let init = sign(&fields(&NOW.to_string()), TOKEN);
        let without_hash = &init[..init.find("&hash=").expect("hash")];
        assert_eq!(verify(without_hash, NOW), Err(TgAuthError::MissingHash));
        let no_user = sign(&[("auth_date", NOW.to_string())], TOKEN);
        assert_eq!(verify(&no_user, NOW), Err(TgAuthError::MissingUser));
        let bad_user = sign(&fields_with(r#"{"name":"x"}"#, &NOW.to_string()), TOKEN);
        assert_eq!(verify(&bad_user, NOW), Err(TgAuthError::MissingUser));
        for query in [
            "a=%zz&hash=00",
            "a=%4&hash=00",
            "a=%FF&hash=00",
            "a=1&a=2&hash=00",
        ] {
            assert_eq!(verify(query, NOW), Err(TgAuthError::Malformed), "{query}");
        }
        assert_eq!(
            verify(&"a".repeat(MAX_INIT_DATA_BYTES + 1), NOW),
            Err(TgAuthError::Malformed)
        );
    }

    #[test]
    fn plus_decodes_to_space_like_url_search_params() {
        let init = sign(
            &fields_with(r#"{"id":1,"first_name":"A B"}"#, &NOW.to_string()),
            TOKEN,
        )
        .replace("A%20B", "A+B");
        assert_eq!(verify(&init, NOW).expect("plus as space").user_id, 1);
    }

    #[test]
    fn validates_bot_token_shape() {
        assert!(is_valid_bot_token(TOKEN));
        assert!(is_valid_bot_token(&format!("12345:{}", "a".repeat(30))));
        assert!(is_valid_bot_token(&format!(
            "123456789012:{}",
            "_-".repeat(32)
        )));
        for token in [
            "",
            "1234567890",
            "1234:AAHdqTcvCH1vGWJxfSeofSAs0K5PALDsawQ",
            "1234567890123:AAHdqTcvCH1vGWJxfSeofSAs0K5PALDsawQ",
            "12345abc:AAHdqTcvCH1vGWJxfSeofSAs0K5PALDsawQ",
            "1234567890:short",
            "1234567890:AAHdqTcvCH1vGWJxfSeofSAs0K5PALDsaw=",
            " 1234567890:AAHdqTcvCH1vGWJxfSeofSAs0K5PALDsawQ",
        ] {
            assert!(!is_valid_bot_token(token), "{token:?}");
        }
        assert!(!is_valid_bot_token(&format!("12345:{}", "a".repeat(65))));
    }

    #[test]
    fn owner_ids_are_positive_digits() {
        assert_eq!(parse_owner_id(" 279058397 "), Ok(279058397));
        for text in ["", "0", "-5", "12a", "1 2", "99999999999999999999", "+7"] {
            assert!(parse_owner_id(text).is_err(), "{text:?}");
        }
    }

    fn header(init: &str) -> String {
        format!("tma {init}")
    }

    #[test]
    fn the_gate_admits_the_owner_once_and_only_fresh() {
        let secret = secret_key(TOKEN);
        let mut gate = PairGate::default();
        let now_ms = NOW * 1000;
        let init = owner_init_data(NOW - 5);
        assert_eq!(
            gate.admit(now_ms, Some(&header(&init)), &secret, OWNER)
                .map(|verified| verified.user_id),
            Ok(OWNER)
        );
        assert_eq!(
            gate.admit(now_ms + 1, Some(&header(&init)), &secret, OWNER),
            Err(TgDenied::Unauthorized),
            "the same init data never pairs twice"
        );
        let reencoded = init.replace("%20", "+");
        assert_ne!(reencoded, init);
        assert_eq!(
            gate.admit(now_ms + 2, Some(&header(&reencoded)), &secret, OWNER),
            Err(TgDenied::Unauthorized),
            "nor encoded differently"
        );
        assert_eq!(
            gate.admit(
                now_ms + 3,
                Some(&header(&owner_init_data(NOW - 601))),
                &secret,
                OWNER
            ),
            Err(TgDenied::Unauthorized),
            "older than ten minutes"
        );
        assert_eq!(
            gate.admit(
                now_ms + 4,
                Some(&header(&owner_init_data(NOW - 1))),
                &secret,
                OWNER + 1
            ),
            Err(TgDenied::Unauthorized),
            "someone other than the owner"
        );
        for authorization in [None, Some("Bearer x"), Some("tma"), Some(init.as_str())] {
            assert!(
                gate.admit(now_ms + 5, authorization, &secret, OWNER)
                    .is_err(),
                "{authorization:?}"
            );
        }
    }

    #[test]
    fn the_gate_limits_attempts_per_minute_and_recovers() {
        let secret = secret_key(TOKEN);
        let mut gate = PairGate::default();
        let start = NOW * 1000;
        for step in 0..MAX_ATTEMPTS_PER_MINUTE as u64 {
            assert_eq!(
                gate.admit(start + step, Some("tma bad"), &secret, OWNER),
                Err(TgDenied::Unauthorized)
            );
        }
        let fresh = owner_init_data(NOW);
        assert_eq!(
            gate.admit(start + 100, Some("tma bad"), &secret, OWNER),
            Err(TgDenied::RateLimited),
            "a stranger's ninth failure in a minute"
        );
        assert!(
            gate.admit(start + 101, Some(&header(&fresh)), &secret, OWNER)
                .is_ok(),
            "failures by others never lock the owner out"
        );
        assert_eq!(
            gate.admit(start + 60_000, Some("tma bad"), &secret, OWNER),
            Err(TgDenied::Unauthorized),
            "the limit recovers"
        );
    }

    #[test]
    fn used_init_data_is_forgotten_only_once_it_is_stale_anyway() {
        let secret = secret_key(TOKEN);
        let mut gate = PairGate::default();
        let init = owner_init_data(NOW);
        assert!(gate
            .admit(NOW * 1000, Some(&header(&init)), &secret, OWNER)
            .is_ok());
        let late = (NOW + MAX_AGE_SECS) * 1000;
        assert_eq!(
            gate.admit(late, Some(&header(&init)), &secret, OWNER),
            Err(TgDenied::Unauthorized),
            "still remembered while it would verify"
        );
        let stale = (NOW + MAX_AGE_SECS + 2) * 1000;
        assert!(gate.admit(stale, Some("tma x"), &secret, OWNER).is_err());
        assert!(gate.used.is_empty(), "dropped once it can no longer verify");
    }

    #[test]
    fn a_full_memory_refuses_instead_of_forgetting_a_fresh_one() {
        let secret = secret_key(TOKEN);
        let mut gate = PairGate {
            used: (0..MAX_USED)
                .map(|index| ([index as u8; HASH_LEN], u64::MAX))
                .collect(),
            ..PairGate::default()
        };
        assert_eq!(
            gate.admit(
                NOW * 1000,
                Some(&header(&owner_init_data(NOW))),
                &secret,
                OWNER
            ),
            Err(TgDenied::RateLimited)
        );
        assert_eq!(gate.used.len(), MAX_USED);
    }
}
