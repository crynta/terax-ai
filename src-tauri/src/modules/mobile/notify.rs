//! Telegram messages from the bot to its owner: agent alerts, the connection
//! test and the sign-in button. Sending is paced to Telegram's per-chat limit,
//! the same event is sent once, and a failure stays visible in the panel until
//! a message goes through. The token is part of the API URL, so errors never
//! carry the URL and any text that could echo it is scrubbed.

use std::collections::VecDeque;
use std::time::Duration;

use serde::Serialize;
use serde_json::{json, Value};

use super::relay;

const API_ORIGIN: &str = "https://api.telegram.org";
const MAX_TEXT_CHARS: usize = 1000;
/// Telegram allows about one message a second in one chat.
const MIN_GAP_MS: u64 = 1_100;
const WINDOW_MS: u64 = 60_000;
pub const MAX_PER_MINUTE: usize = 20;
/// The same event reported again this soon is not sent again (as for web push).
const REPEAT_MS: u64 = 20_000;
const MAX_RECENT: usize = 256;
const MAX_EVENT_CHARS: usize = 64;
const SEND_TIMEOUT: Duration = Duration::from_secs(15);
const MAX_REPLY_BYTES: usize = 4 * 1024;
const MAX_DESCRIPTION_CHARS: usize = 200;
/// Tries per message; the pauses between them, unless Telegram names its own.
pub const MAX_TRIES: u32 = 3;
const RETRY_PAUSES: [Duration; 2] = [Duration::from_secs(5), Duration::from_secs(20)];
const MAX_RETRY_AFTER_SECS: u64 = 60;

pub const ALERT_BUTTON: &str = "Open Terax";
pub const SIGNIN_BUTTON: &str = "Sign in to Terax";
pub const TEST_TEXT: &str = "Terax is connected";
pub const SIGNIN_TEXT: &str = "Open Terax from this chat to pair this phone.";

pub fn cap_text(text: &str) -> Option<String> {
    let text = text.trim();
    if text.is_empty() {
        return None;
    }
    let capped: String = text.chars().take(MAX_TEXT_CHARS).collect();
    Some(capped.trim_end().to_string())
}

/// `title`, then the body on the next line when there is one.
pub fn alert_text(title: &str, body: Option<&str>) -> Option<String> {
    let body = body.map(str::trim).filter(|body| !body.is_empty());
    match body {
        Some(body) => cap_text(&format!("{}\n{body}", title.trim())),
        None => cap_text(title),
    }
}

/// The Mini App button for an alert. The leaf travels in the query because
/// Telegram puts its launch data in the fragment.
pub fn alert_url(public_url: &str, leaf: u32) -> Option<String> {
    let origin = relay::normalize_public_url(public_url)?;
    Some(format!("{origin}/?leaf={leaf}"))
}

pub fn signin_url(public_url: &str) -> Option<String> {
    let origin = relay::normalize_public_url(public_url)?;
    Some(format!("{origin}/?tg=1"))
}

/// Where a message's button opens the page.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Opens {
    /// Inside Telegram, which signs the page in through `/api/tg-pair`.
    MiniApp,
    /// In the phone's browser, which uses the pairing it already holds. Used
    /// while Telegram sign-in is off, where a Mini App could not pair.
    Browser,
}

/// Plain text (no `parse_mode`, so agent output cannot format or link), with
/// an optional button.
pub fn payload(chat_id: i64, text: &str, button: Option<(&str, &str)>, opens: Opens) -> Value {
    let mut payload = json!({ "chat_id": chat_id, "text": text });
    if let Some((label, url)) = button {
        let button = match opens {
            Opens::MiniApp => json!({ "text": label, "web_app": { "url": url } }),
            Opens::Browser => json!({ "text": label, "url": url }),
        };
        payload["reply_markup"] = json!({ "inline_keyboard": [[button]] });
    }
    payload
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Trouble {
    /// When alerts to Telegram started failing.
    pub since_ms: u64,
    pub error: String,
}

#[derive(Debug, PartialEq, Eq)]
pub enum Plan {
    /// The same event went out moments ago.
    Duplicate,
    /// Over the per-minute cap; recorded as trouble.
    Dropped,
    /// Send after this pause, which keeps messages a second apart.
    Send(Duration),
}

/// Telegram alert bookkeeping shared by every send.
#[derive(Default)]
pub struct TgAlerts {
    /// When each recent or scheduled message goes out.
    slots: VecDeque<u64>,
    recent: VecDeque<(String, u64)>,
    trouble: Option<Trouble>,
}

fn event_id(text: &str) -> bool {
    !text.is_empty()
        && text.len() <= MAX_EVENT_CHARS
        && text
            .bytes()
            .all(|byte| byte.is_ascii_alphanumeric() || matches!(byte, b'-' | b'_' | b':' | b'.'))
}

impl TgAlerts {
    /// Decides about one alert. An alert without a (valid) event id is never
    /// held back as a repeat.
    pub fn plan(&mut self, event: Option<&str>, now: u64) -> Plan {
        let event = event.filter(|event| event_id(event));
        self.recent
            .retain(|(_, at)| now.saturating_sub(*at) < REPEAT_MS);
        if let Some(event) = event {
            if self.recent.iter().any(|(seen, _)| seen == event) {
                return Plan::Duplicate;
            }
        }
        let Some(delay) = self.slot(now) else {
            self.note_failure(
                now,
                format!(
                    "More than {MAX_PER_MINUTE} alerts in a minute: some were not sent to Telegram."
                ),
            );
            return Plan::Dropped;
        };
        if let Some(event) = event {
            if self.recent.len() >= MAX_RECENT {
                self.recent.pop_front();
            }
            self.recent.push_back((event.to_string(), now));
        }
        Plan::Send(delay)
    }

    /// A time for the next message, a second after the last, or `None` past the cap.
    pub fn slot(&mut self, now: u64) -> Option<Duration> {
        while self
            .slots
            .front()
            .is_some_and(|at| now.saturating_sub(*at) >= WINDOW_MS && *at <= now)
        {
            self.slots.pop_front();
        }
        if self.slots.len() >= MAX_PER_MINUTE {
            return None;
        }
        let at = self
            .slots
            .back()
            .map_or(now, |last| now.max(last.saturating_add(MIN_GAP_MS)));
        self.slots.push_back(at);
        Some(Duration::from_millis(at - now))
    }

    /// An alert that was not delivered: its event may be reported and sent again.
    pub fn forget_event(&mut self, event: Option<&str>) {
        if let Some(event) = event {
            self.recent.retain(|(seen, _)| seen != event);
        }
    }

    /// Returns whether the visible trouble changed.
    pub fn note_failure(&mut self, now: u64, error: String) -> bool {
        let since_ms = self
            .trouble
            .as_ref()
            .map_or(now, |trouble| trouble.since_ms);
        let next = Some(Trouble { since_ms, error });
        let changed = self.trouble != next;
        self.trouble = next;
        changed
    }

    /// Returns whether there was trouble to clear.
    pub fn clear_trouble(&mut self) -> bool {
        self.trouble.take().is_some()
    }

    pub fn trouble(&self) -> Option<Trouble> {
        self.trouble.clone()
    }
}

#[derive(Debug, PartialEq, Eq)]
pub enum Failure {
    /// No answer from Telegram (offline, blocked, timed out).
    Network(String),
    Http {
        status: u16,
        description: String,
        retry_after: Option<u64>,
    },
}

impl Failure {
    pub fn message(&self) -> String {
        match self {
            Failure::Network(error) => format!("Could not reach Telegram: {error}"),
            Failure::Http {
                status,
                description,
                ..
            } => {
                let hint = match status {
                    401 | 404 => " Check the bot token.",
                    400 | 403 => {
                        " Open the bot in Telegram and press Start, and check the user ID."
                    }
                    _ => "",
                };
                let description = if description.is_empty() {
                    String::new()
                } else {
                    format!(": {description}")
                };
                format!("Telegram refused the message (HTTP {status}){description}.{hint}")
            }
        }
    }
}

/// The pause before the next try after try number `tries` (from 1) failed,
/// or `None` when it is not worth another try.
pub fn retry_delay(tries: u32, failure: &Failure) -> Option<Duration> {
    if tries >= MAX_TRIES {
        return None;
    }
    let pause = RETRY_PAUSES[(tries as usize - 1).min(RETRY_PAUSES.len() - 1)];
    match failure {
        Failure::Network(_) => Some(pause),
        Failure::Http {
            status: 429,
            retry_after,
            ..
        } => Some(
            retry_after
                .map(|secs| Duration::from_secs(secs.clamp(1, MAX_RETRY_AFTER_SECS)))
                .unwrap_or(pause),
        ),
        Failure::Http { status, .. } if *status >= 500 => Some(pause),
        Failure::Http { .. } => None,
    }
}

/// Removes the token from text that might carry it.
pub fn scrub(text: &str, token: &str) -> String {
    if token.is_empty() {
        return text.to_string();
    }
    text.replace(token, "<bot token>")
}

/// Reads Telegram's answer: `ok`, its `description` and any `retry_after`.
pub fn read_reply(status: u16, body: &[u8]) -> Result<(), Failure> {
    let reply = serde_json::from_slice::<Value>(body).unwrap_or(Value::Null);
    if (200..300).contains(&status) && reply.get("ok") == Some(&Value::Bool(true)) {
        return Ok(());
    }
    let description = reply
        .get("description")
        .and_then(Value::as_str)
        .map(|text| text.chars().take(MAX_DESCRIPTION_CHARS).collect())
        .unwrap_or_default();
    let retry_after = reply
        .get("parameters")
        .and_then(|parameters| parameters.get("retry_after"))
        .and_then(Value::as_u64);
    Err(Failure::Http {
        status: if (200..300).contains(&status) {
            502
        } else {
            status
        },
        description,
        retry_after,
    })
}

async fn read_capped(mut response: reqwest::Response, cap: usize) -> Vec<u8> {
    let mut body = Vec::new();
    while let Ok(Some(chunk)) = response.chunk().await {
        if body.len() + chunk.len() > cap {
            break;
        }
        body.extend_from_slice(&chunk);
    }
    body
}

/// One `sendMessage` call. Errors never include the URL.
pub async fn send_once(token: &str, payload: &Value) -> Result<(), Failure> {
    let _ = rustls::crypto::ring::default_provider().install_default();
    let network =
        |error: reqwest::Error| Failure::Network(scrub(&error.without_url().to_string(), token));
    let client = reqwest::Client::builder()
        .redirect(reqwest::redirect::Policy::none())
        .https_only(true)
        .timeout(SEND_TIMEOUT)
        .build()
        .map_err(network)?;
    let response = client
        .post(format!("{API_ORIGIN}/bot{token}/sendMessage"))
        .header(reqwest::header::CONTENT_TYPE, "application/json")
        .body(payload.to_string())
        .send()
        .await
        .map_err(network)?;
    let status = response.status().as_u16();
    let body = read_capped(response, MAX_REPLY_BYTES).await;
    read_reply(status, &body).map_err(|failure| match failure {
        Failure::Http {
            status,
            description,
            retry_after,
        } => Failure::Http {
            status,
            description: scrub(&description, token),
            retry_after,
        },
        other => other,
    })
}

/// Sends with retries; `keep_going` is asked before every retry, so turning
/// phone access off ends them.
pub async fn send(
    token: &str,
    payload: &Value,
    keep_going: impl Fn() -> bool,
) -> Result<(), Failure> {
    let mut tries = 0;
    loop {
        tries += 1;
        let failure = match send_once(token, payload).await {
            Ok(()) => return Ok(()),
            Err(failure) => failure,
        };
        match retry_delay(tries, &failure) {
            Some(pause) if keep_going() => tokio::time::sleep(pause).await,
            _ => return Err(failure),
        }
        if !keep_going() {
            return Err(failure);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn text_is_trimmed_and_capped_by_characters() {
        assert_eq!(cap_text("  \n "), None);
        assert_eq!(cap_text("  done\n").as_deref(), Some("done"));
        let long = "\u{44f}".repeat(1500);
        assert_eq!(cap_text(&long).expect("text").chars().count(), 1000);
        let spaced = format!("{} tail", "a".repeat(999));
        assert_eq!(cap_text(&spaced).expect("text"), "a".repeat(999));
        assert_eq!(
            alert_text("Claude needs you", Some("Bash: npm test")).as_deref(),
            Some("Claude needs you\nBash: npm test")
        );
        assert_eq!(
            alert_text(" Claude finished ", Some("  ")).as_deref(),
            Some("Claude finished")
        );
        assert_eq!(alert_text("", None), None);
    }

    #[test]
    fn buttons_point_at_the_validated_origin() {
        assert_eq!(
            alert_url("https://a-b.trycloudflare.com", 7).as_deref(),
            Some("https://a-b.trycloudflare.com/?leaf=7")
        );
        assert_eq!(
            signin_url("https://term.svvs.dev/").as_deref(),
            Some("https://term.svvs.dev/?tg=1")
        );
        for url in [
            "http://term.svvs.dev",
            "https://term.svvs.dev/path",
            "https://term.svvs.dev#x",
            "javascript:alert(1)",
            "",
        ] {
            assert_eq!(alert_url(url, 1), None, "{url:?}");
            assert_eq!(signin_url(url), None, "{url:?}");
        }
    }

    #[test]
    fn payload_is_plain_text_with_an_optional_button() {
        let plain = payload(279058397, "Claude needs input", None, Opens::MiniApp);
        assert_eq!(
            plain,
            json!({ "chat_id": 279058397, "text": "Claude needs input" })
        );
        assert!(plain.get("parse_mode").is_none());
        let with_button = payload(
            1,
            "<b>x</b>",
            Some((ALERT_BUTTON, "https://term.svvs.dev/?leaf=2")),
            Opens::MiniApp,
        );
        assert_eq!(with_button["text"], "<b>x</b>");
        assert_eq!(
            with_button["reply_markup"],
            json!({ "inline_keyboard": [[{
                "text": "Open Terax",
                "web_app": { "url": "https://term.svvs.dev/?leaf=2" }
            }]] })
        );
        let browser = payload(
            1,
            "x",
            Some((ALERT_BUTTON, "https://term.svvs.dev/?leaf=2")),
            Opens::Browser,
        );
        assert_eq!(
            browser["reply_markup"],
            json!({ "inline_keyboard": [[{
                "text": "Open Terax",
                "url": "https://term.svvs.dev/?leaf=2"
            }]] })
        );
        assert!(browser["reply_markup"]["inline_keyboard"][0][0]
            .get("web_app")
            .is_none());
    }

    #[test]
    fn messages_are_spaced_and_capped_each_minute() {
        let mut alerts = TgAlerts::default();
        assert_eq!(alerts.slot(0), Some(Duration::ZERO));
        assert_eq!(alerts.slot(100), Some(Duration::from_millis(1_000)));
        assert_eq!(alerts.slot(5_000), Some(Duration::ZERO));
        for _ in 3..MAX_PER_MINUTE {
            assert!(alerts.slot(5_000).is_some());
        }
        assert_eq!(alerts.slot(5_000), None, "past the cap");
        assert!(
            alerts.slot(60_001).is_some(),
            "the first ones left the window"
        );
    }

    #[test]
    fn the_same_event_is_sent_once_and_others_always() {
        let mut alerts = TgAlerts::default();
        assert!(matches!(alerts.plan(Some("e1"), 0), Plan::Send(_)));
        assert_eq!(alerts.plan(Some("e1"), 5_000), Plan::Duplicate);
        assert!(matches!(alerts.plan(Some("e2"), 5_000), Plan::Send(_)));
        assert!(matches!(alerts.plan(None, 5_000), Plan::Send(_)));
        assert!(matches!(alerts.plan(None, 5_000), Plan::Send(_)));
        assert!(
            matches!(alerts.plan(Some("e1"), 20_000), Plan::Send(_)),
            "after the repeat window"
        );
        assert!(
            matches!(alerts.plan(Some("bad id!"), 20_000), Plan::Send(_)),
            "an invalid id holds nothing back"
        );
        assert!(matches!(
            alerts.plan(Some("bad id!"), 20_000),
            Plan::Send(_)
        ));
        alerts.forget_event(Some("e2"));
        assert!(
            matches!(alerts.plan(Some("e2"), 6_000), Plan::Send(_)),
            "an undelivered event may go again"
        );
    }

    #[test]
    fn alerts_over_the_cap_are_dropped_visibly() {
        let mut alerts = TgAlerts::default();
        for index in 0..MAX_PER_MINUTE {
            assert!(matches!(alerts.plan(None, index as u64), Plan::Send(_)));
        }
        assert_eq!(alerts.trouble(), None);
        assert_eq!(alerts.plan(None, 100), Plan::Dropped);
        let trouble = alerts.trouble().expect("visible");
        assert_eq!(trouble.since_ms, 100);
        assert!(trouble.error.contains("not sent"));
    }

    #[test]
    fn trouble_keeps_its_start_until_a_message_goes_through() {
        let mut alerts = TgAlerts::default();
        assert!(alerts.note_failure(1_000, "a".into()));
        assert!(!alerts.note_failure(1_000, "a".into()));
        assert!(alerts.note_failure(2_000, "b".into()));
        assert_eq!(
            alerts.trouble(),
            Some(Trouble {
                since_ms: 1_000,
                error: "b".into()
            })
        );
        assert!(alerts.clear_trouble());
        assert!(!alerts.clear_trouble());
        assert_eq!(
            serde_json::to_value(Trouble {
                since_ms: 5,
                error: "x".into()
            })
            .unwrap(),
            json!({ "sinceMs": 5, "error": "x" })
        );
    }

    #[test]
    fn retries_only_what_can_succeed_later() {
        let network = Failure::Network("timed out".into());
        assert_eq!(retry_delay(1, &network), Some(Duration::from_secs(5)));
        assert_eq!(retry_delay(2, &network), Some(Duration::from_secs(20)));
        assert_eq!(retry_delay(MAX_TRIES, &network), None);
        let http = |status, retry_after| Failure::Http {
            status,
            description: String::new(),
            retry_after,
        };
        assert_eq!(
            retry_delay(1, &http(429, Some(7))),
            Some(Duration::from_secs(7))
        );
        assert_eq!(
            retry_delay(1, &http(429, Some(9_999))),
            Some(Duration::from_secs(60))
        );
        assert_eq!(
            retry_delay(1, &http(502, None)),
            Some(Duration::from_secs(5))
        );
        assert_eq!(retry_delay(1, &http(403, None)), None);
        assert_eq!(retry_delay(1, &http(401, None)), None);
    }

    #[test]
    fn replies_are_read_without_trusting_the_status_alone() {
        assert_eq!(read_reply(200, br#"{"ok":true,"result":{}}"#), Ok(()));
        assert!(matches!(
            read_reply(200, b"<html>"),
            Err(Failure::Http { status: 502, .. })
        ));
        assert_eq!(
            read_reply(
                403,
                br#"{"ok":false,"error_code":403,"description":"Forbidden: bot was blocked by the user"}"#
            ),
            Err(Failure::Http {
                status: 403,
                description: "Forbidden: bot was blocked by the user".into(),
                retry_after: None
            })
        );
        assert_eq!(
            read_reply(
                429,
                br#"{"ok":false,"description":"Too Many Requests","parameters":{"retry_after":3}}"#
            ),
            Err(Failure::Http {
                status: 429,
                description: "Too Many Requests".into(),
                retry_after: Some(3)
            })
        );
        let long = format!(r#"{{"description":"{}"}}"#, "x".repeat(500));
        match read_reply(400, long.as_bytes()) {
            Err(Failure::Http { description, .. }) => assert_eq!(description.len(), 200),
            other => panic!("{other:?}"),
        }
    }

    #[test]
    fn failure_messages_never_carry_the_token() {
        let token = "1234567890:AAHdqTcvCH1vGWJxfSeofSAs0K5PALDsawQ";
        let echoed = scrub(
            &format!(
                "error sending request for url (https://api.telegram.org/bot{token}/sendMessage)"
            ),
            token,
        );
        assert!(!echoed.contains(token));
        assert!(echoed.contains("<bot token>"));
        assert_eq!(scrub("plain", ""), "plain");
        let message = Failure::Http {
            status: 401,
            description: "Unauthorized".into(),
            retry_after: None,
        }
        .message();
        assert!(message.contains("HTTP 401"));
        assert!(message.contains("bot token"));
        assert!(Failure::Network("offline".into())
            .message()
            .starts_with("Could not reach Telegram"));
    }
}
