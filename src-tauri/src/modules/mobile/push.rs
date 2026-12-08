//! Phone notifications: each paired phone may hand Terax one push
//! subscription, and agent alerts go to the phones that are not looking at the
//! page right now. Everything lives in memory and ends with phone access.

use std::collections::HashMap;
use std::sync::{Arc, Mutex};

use serde::Deserialize;
use serde_json::{json, Value};

use super::pairing::DeviceInfo;
use super::webpush::{self, Outcome, PushError, Subscription, Urgency, VapidKey};

/// A phone that sent a request this recently has the page open and sees the
/// alert there.
pub const LOOKING_MS: u64 = 5_000;
/// One alert per terminal and kind in this window; agents can repeat a prompt.
const REPEAT_MS: u64 = 20_000;
const MAX_TEXT_CHARS: usize = 160;
const ATTENTION_TTL_SECS: u32 = 3600;
const FINISHED_TTL_SECS: u32 = 900;
/// MenuTools rings for three minutes; a push that arrives later would be noise.
const ALARM_TTL_SECS: u32 = 180;

#[derive(Debug, Deserialize)]
pub struct Alert {
    pub kind: String,
    pub title: String,
    #[serde(default)]
    pub body: Option<String>,
    pub leaf: u32,
    /// The agent's id (`claude`, `codex`, ...), so a phone can pick its icon and filter.
    #[serde(default)]
    pub agent: Option<String>,
}

const MAX_MUTED: usize = 32;
const MAX_AGENT_CHARS: usize = 32;

/// Which alerts one phone wants. MenuTools' alarm always rings.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct AlertPrefs {
    pub attention: bool,
    pub finished: bool,
    pub muted: Vec<String>,
}

impl Default for AlertPrefs {
    fn default() -> Self {
        Self {
            attention: true,
            finished: true,
            muted: Vec::new(),
        }
    }
}

impl AlertPrefs {
    fn allows(&self, alert: &Alert) -> bool {
        let kind = match alert.kind.as_str() {
            "attention" => self.attention,
            "finished" => self.finished,
            _ => true,
        };
        kind && alert
            .agent
            .as_deref()
            .is_none_or(|agent| !self.muted.iter().any(|muted| muted == agent))
    }
}

fn agent_id(text: &str) -> bool {
    !text.is_empty()
        && text.len() <= MAX_AGENT_CHARS
        && text
            .bytes()
            .all(|byte| byte.is_ascii_lowercase() || byte.is_ascii_digit() || byte == b'-')
}

/// `{ attention?: bool, finished?: bool, muted?: [agent id] }`; anything else is refused.
pub fn parse_prefs(value: &Value) -> Result<AlertPrefs, PushError> {
    let object = value
        .as_object()
        .ok_or(PushError::Subscription("preferences must be an object"))?;
    let flag = |name: &str| match object.get(name) {
        None => Ok(true),
        Some(Value::Bool(on)) => Ok(*on),
        Some(_) => Err(PushError::Subscription("preference must be true or false")),
    };
    let muted = match object.get("muted") {
        None => Vec::new(),
        Some(Value::Array(items)) if items.len() <= MAX_MUTED => items
            .iter()
            .map(|item| {
                item.as_str()
                    .filter(|agent| agent_id(agent))
                    .map(str::to_string)
                    .ok_or(PushError::Subscription("muted agents must be agent ids"))
            })
            .collect::<Result<_, _>>()?,
        Some(_) => return Err(PushError::Subscription("muted agents must be a short list")),
    };
    Ok(AlertPrefs {
        attention: flag("attention")?,
        finished: flag("finished")?,
        muted,
    })
}

#[derive(Default)]
pub struct Push {
    key: Option<Arc<VapidKey>>,
    client: Option<reqwest::Client>,
    subscriptions: HashMap<String, Subscription>,
    prefs: HashMap<String, AlertPrefs>,
    recent: HashMap<(u32, bool), u64>,
}

pub struct Delivery {
    key: Arc<VapidKey>,
    client: reqwest::Client,
    targets: Vec<(String, Subscription)>,
    payload: Vec<u8>,
    urgency: Urgency,
    ttl_secs: u32,
}

impl Push {
    /// The page's `applicationServerKey`, made on first use.
    pub fn public_key(&mut self) -> Result<String, PushError> {
        if self.key.is_none() {
            self.key = Some(Arc::new(VapidKey::generate()?));
        }
        Ok(self.key.as_ref().expect("key just set").public_key())
    }

    /// Replaces the phone's subscription. The endpoint must belong to a known
    /// push service; see `webpush::parse_subscription`.
    pub fn subscribe(&mut self, device: &str, params: &Value) -> Result<(), PushError> {
        let subscription = webpush::parse_subscription(params)?;
        let prefs = params.get("prefs").map(parse_prefs).transpose()?;
        self.subscriptions.insert(device.to_string(), subscription);
        if let Some(prefs) = prefs {
            self.prefs.insert(device.to_string(), prefs);
        }
        Ok(())
    }

    /// Changes which alerts this phone wants, with or without a subscription yet.
    pub fn set_prefs(&mut self, device: &str, params: &Value) -> Result<(), PushError> {
        let prefs = parse_prefs(params)?;
        self.prefs.insert(device.to_string(), prefs);
        Ok(())
    }

    /// Whether any phone can be reached while away from the page.
    pub fn has_subscriptions(&self) -> bool {
        !self.subscriptions.is_empty()
    }

    pub fn unsubscribe(&mut self, device: &str) -> bool {
        self.subscriptions.remove(device).is_some()
    }

    /// Who gets this alert, if anyone: subscribed phones that are still paired
    /// and not looking at the page.
    pub fn plan(&mut self, alert: &Alert, devices: &[DeviceInfo], now: u64) -> Option<Delivery> {
        let (attention, ttl_secs) = match alert.kind.as_str() {
            "attention" => (true, ATTENTION_TTL_SECS),
            "finished" => (false, FINISHED_TTL_SECS),
            // MenuTools' Wake-me-when-done alarm: urgent, and repeated while it rings.
            "alarm" => (true, ALARM_TTL_SECS),
            _ => return None,
        };
        self.subscriptions
            .retain(|device, _| devices.iter().any(|known| known.id == *device));
        self.prefs
            .retain(|device, _| devices.iter().any(|known| known.id == *device));
        let prefs = &self.prefs;
        let targets: Vec<(String, Subscription)> = self
            .subscriptions
            .iter()
            .filter(|(device, _)| {
                devices.iter().any(|known| {
                    known.id == **device && now.saturating_sub(known.last_seen_ms) >= LOOKING_MS
                })
            })
            .filter(|(device, _)| prefs.get(*device).is_none_or(|prefs| prefs.allows(alert)))
            .map(|(device, subscription)| (device.clone(), subscription.clone()))
            .collect();
        if targets.is_empty() {
            return None;
        }
        self.recent
            .retain(|_, sent| now.saturating_sub(*sent) < REPEAT_MS);
        if self.recent.contains_key(&(alert.leaf, attention)) {
            return None;
        }
        let key = self.key.clone()?;
        if self.client.is_none() {
            self.client = webpush::client()
                .map_err(|error| log::warn!("mobile: push client: {error}"))
                .ok();
        }
        let client = self.client.clone()?;
        self.recent.insert((alert.leaf, attention), now);
        Some(Delivery {
            key,
            client,
            targets,
            payload: payload(alert),
            urgency: if attention {
                Urgency::High
            } else {
                Urgency::Normal
            },
            ttl_secs,
        })
    }

    /// A push service said this subscription is gone; drop it unless the
    /// phone has replaced it meanwhile.
    fn forget(&mut self, device: &str, subscription: &Subscription) {
        if self.subscriptions.get(device) == Some(subscription) {
            self.subscriptions.remove(device);
        }
    }
}

fn clip(text: &str) -> String {
    text.chars().take(MAX_TEXT_CHARS).collect()
}

fn payload(alert: &Alert) -> Vec<u8> {
    let mut value = json!({
        "kind": alert.kind,
        "title": clip(&alert.title),
        "body": alert.body.as_deref().map(clip).unwrap_or_default(),
        "leaf": alert.leaf,
    });
    if let Some(agent) = alert.agent.as_deref().filter(|agent| agent_id(agent)) {
        value["agent"] = json!(agent);
    }
    value.to_string().into_bytes()
}

pub async fn deliver(push: Arc<Mutex<Push>>, delivery: Delivery) {
    for (device, subscription) in &delivery.targets {
        let outcome = webpush::send(
            &delivery.client,
            &delivery.key,
            subscription,
            &delivery.payload,
            delivery.urgency,
            delivery.ttl_secs,
        )
        .await;
        match outcome {
            Outcome::Delivered => {}
            Outcome::Gone => push
                .lock()
                .expect("mobile push poisoned")
                .forget(device, subscription),
            Outcome::Failed(error) => log::warn!("mobile: push failed: {error}"),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use ring::agreement::{EphemeralPrivateKey, ECDH_P256};
    use ring::rand::SystemRandom;

    fn subscription_json(endpoint: &str) -> Value {
        let private = EphemeralPrivateKey::generate(&ECDH_P256, &SystemRandom::new()).unwrap();
        let public = private.compute_public_key().unwrap();
        json!({
            "endpoint": endpoint,
            "keys": {
                "p256dh": webpush::b64url_encode(public.as_ref()),
                "auth": webpush::b64url_encode(&[7u8; 16]),
            }
        })
    }

    fn device(id: &str, last_seen_ms: u64) -> DeviceInfo {
        DeviceInfo {
            id: id.into(),
            label: "Phone".into(),
            paired_ms: 0,
            last_seen_ms,
        }
    }

    fn alert(kind: &str, leaf: u32) -> Alert {
        Alert {
            kind: kind.into(),
            title: "Claude needs your input".into(),
            body: Some("terax-ai".into()),
            leaf,
            agent: Some("claude".into()),
        }
    }

    fn subscribed() -> Push {
        let mut push = Push::default();
        push.public_key().unwrap();
        push.subscribe(
            "phone",
            &subscription_json("https://fcm.googleapis.com/fcm/send/abc"),
        )
        .unwrap();
        push
    }

    #[test]
    fn refuses_unknown_push_services() {
        let mut push = Push::default();
        assert!(push
            .subscribe("phone", &subscription_json("https://example.com/push"))
            .is_err());
        assert!(push.subscriptions.is_empty());
    }

    #[test]
    fn alerts_go_only_to_paired_phones_that_are_away() {
        let now = 100_000;
        let mut push = subscribed();
        assert!(push
            .plan(&alert("attention", 1), &[device("phone", now - 1_000)], now)
            .is_none());
        let delivery = push
            .plan(
                &alert("attention", 1),
                &[device("phone", now - 60_000)],
                now,
            )
            .expect("away phone gets it");
        assert_eq!(delivery.targets.len(), 1);
        let sent: Value = serde_json::from_slice(&delivery.payload).unwrap();
        assert_eq!(sent["leaf"], 1);
        assert_eq!(sent["kind"], "attention");
        assert!(push.plan(&alert("attention", 2), &[], now).is_none());
        assert!(
            push.subscriptions.is_empty(),
            "an unpaired phone's subscription is dropped"
        );
    }

    #[test]
    fn repeats_wait_and_unknown_kinds_are_ignored() {
        let now = 100_000;
        let away = [device("phone", 0)];
        let mut push = subscribed();
        assert!(push.plan(&alert("attention", 1), &away, now).is_some());
        assert!(push
            .plan(&alert("attention", 1), &away, now + 1_000)
            .is_none());
        assert!(push
            .plan(&alert("finished", 1), &away, now + 1_000)
            .is_some());
        assert!(push
            .plan(&alert("attention", 1), &away, now + REPEAT_MS)
            .is_some());
        assert!(push.plan(&alert("exited", 3), &away, now).is_none());
    }

    #[test]
    fn each_phone_gets_only_the_alerts_it_asked_for() {
        let now = 100_000;
        let away = [device("phone", 0)];
        let mut push = subscribed();
        push.set_prefs("phone", &json!({ "finished": false, "muted": ["codex"] }))
            .unwrap();
        assert!(push.plan(&alert("finished", 1), &away, now).is_none());
        let mut codex = alert("attention", 2);
        codex.agent = Some("codex".into());
        assert!(push.plan(&codex, &away, now).is_none());
        let delivery = push.plan(&alert("attention", 3), &away, now).unwrap();
        let sent: Value = serde_json::from_slice(&delivery.payload).unwrap();
        assert_eq!(sent["agent"], "claude");
        push.set_prefs("phone", &json!({ "attention": false }))
            .unwrap();
        assert!(push.plan(&alert("attention", 4), &away, now).is_none());
        assert!(
            push.plan(&alert("alarm", u32::MAX), &away, now).is_some(),
            "the alarm always rings"
        );
    }

    #[test]
    fn preferences_are_validated() {
        assert_eq!(parse_prefs(&json!({})).unwrap(), AlertPrefs::default());
        for bad in [
            json!(null),
            json!({ "attention": "yes" }),
            json!({ "muted": "codex" }),
            json!({ "muted": ["Codex"] }),
            json!({ "muted": ["../x"] }),
            json!({ "muted": vec!["a"; MAX_MUTED + 1] }),
        ] {
            assert!(parse_prefs(&bad).is_err(), "{bad}");
        }
        let mut subscription = subscription_json("https://fcm.googleapis.com/fcm/send/abc");
        subscription["prefs"] = json!({ "attention": 1 });
        let mut push = Push::default();
        assert!(push.subscribe("phone", &subscription).is_err());
        assert!(
            push.subscriptions.is_empty(),
            "nothing is kept from a bad request"
        );
    }

    #[test]
    fn an_odd_agent_name_never_reaches_the_payload() {
        let mut odd = alert("attention", 1);
        odd.agent = Some("<b>x</b>".into());
        let sent: Value = serde_json::from_slice(&payload(&odd)).unwrap();
        assert!(sent.get("agent").is_none());
    }

    #[test]
    fn long_text_is_clipped() {
        let mut long = alert("finished", 4);
        long.title = "x".repeat(1000);
        let sent: Value = serde_json::from_slice(&payload(&long)).unwrap();
        assert_eq!(sent["title"].as_str().unwrap().len(), MAX_TEXT_CHARS);
    }

    #[test]
    fn a_gone_subscription_is_dropped_unless_replaced() {
        let mut push = subscribed();
        let old = push.subscriptions["phone"].clone();
        push.subscribe(
            "phone",
            &subscription_json("https://fcm.googleapis.com/fcm/send/new"),
        )
        .unwrap();
        push.forget("phone", &old);
        assert!(push.subscriptions.contains_key("phone"));
        let current = push.subscriptions["phone"].clone();
        push.forget("phone", &current);
        assert!(push.subscriptions.is_empty());
    }
}
