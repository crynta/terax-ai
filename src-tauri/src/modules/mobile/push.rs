//! Phone notifications: each paired phone may hand Terax one push
//! subscription, and agent alerts go to the phones that are not looking at the
//! page right now. Everything lives in memory and ends with phone access.
//!
//! Looking is never assumed: a phone that seems to look (a watch held open, a
//! recent request) gets the alert in its sealed replies, and its push after a
//! short grace unless its visible page proves it showed that very alert, by
//! echoing the alert's id once it has kept it on screen a moment. A locked page
//! cannot, so at worst a phone that was looking gets a duplicate notification,
//! never none.

use std::collections::{HashMap, HashSet, VecDeque};
use std::future::Future;
use std::sync::{Arc, Mutex};
use std::time::Duration;

use serde::{Deserialize, Serialize};
use serde_json::{json, Value};

use super::pairing::{Auth, DeviceInfo};
use super::webpush::{self, Outcome, PushError, Subscription, Urgency, VapidKey};

/// A phone that sent a request, or had a watch answered, this recently may
/// have the page open. So may one holding a watch open. Either is only a
/// reason to wait `CONFIRM_GRACE` for proof before pushing.
pub const LOOKING_MS: u64 = 5_000;
/// How long a phone that seems to look has to prove it saw the alert: one
/// round trip for the nudged watch, the page's short dwell, one more request.
pub const CONFIRM_GRACE: Duration = Duration::from_secs(3);
/// An alert with the same event id as one sent to a phone in this window is not
/// sent to it again: the window reported the same event twice. Alerts without
/// an event id, or with a new one, are always sent, whatever their text.
const REPEAT_MS: u64 = 20_000;
/// Marks of recent alerts kept; past it the oldest go, which can only let a
/// duplicate through.
const MAX_RECENT: usize = 256;
const MAX_EVENT_CHARS: usize = 64;
/// Alerts a looking phone's page may still have to prove it showed; past it
/// the oldest is no longer offered, so that phone gets its push.
const MAX_SHOWN: usize = 8;
const MAX_TEXT_CHARS: usize = 160;
const ATTENTION_TTL_SECS: u32 = 3600;
const FINISHED_TTL_SECS: u32 = 900;
/// MenuTools rings for three minutes; a push that arrives later would be noise.
const ALARM_TTL_SECS: u32 = 180;
/// The last alert to a phone unpaired for idleness may wait for it a day.
const UNPAIRED_TTL_SECS: u32 = 24 * 3600;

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
    /// Names the event (one agent transition) the alert reports, unique per
    /// event. Only the same event is held back; without one nothing is.
    #[serde(default)]
    pub event: Option<String>,
}

fn event_id(text: &str) -> bool {
    !text.is_empty()
        && text.len() <= MAX_EVENT_CHARS
        && text
            .bytes()
            .all(|byte| byte.is_ascii_alphanumeric() || matches!(byte, b'-' | b'_' | b':' | b'.'))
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
    /// When each phone was sent, or is being sent, each recent alert event.
    recent: HashMap<(String, String), u64>,
    /// The id of the newest alert offered to a page. It follows the clock, so
    /// an id from an earlier run of phone access is never handed out again.
    last_alert: u64,
    /// Alerts each looking phone's page may prove it showed, oldest first,
    /// carried in that phone's sealed replies until its grace ends.
    shown: HashMap<String, VecDeque<(u64, Value)>>,
    /// Why alerts are not reaching a phone, at most one per subscribed phone.
    troubles: HashMap<String, Trouble>,
    /// Phone access was turned off: deliveries on their way send nothing more.
    stopped: bool,
    /// Tells the window the panel's status changed; called with no lock held.
    notify: Option<Notify>,
}

/// Emits the phone access status to the window.
pub type Notify = Arc<dyn Fn() + Send + Sync>;

/// Why alerts stopped reaching a phone, shown in the panel until it is fixed.
#[derive(Clone, Debug, PartialEq)]
enum Trouble {
    /// The push service no longer knows this subscription (404 or 410); it
    /// was dropped. Cleared when the phone hands over another one.
    Gone {
        at_ms: u64,
        subscription: Subscription,
    },
    /// Every try of an alert failed for a passing reason. Cleared by the next
    /// push that arrives.
    Failing { since_ms: u64 },
    /// Terax could not set up sending (no signing key, or no HTTP client), so
    /// alerts were not sent at all. Cleared by the next push that arrives.
    Unsent { since_ms: u64 },
}

/// A phone's alert trouble for the panel.
#[derive(Clone, Serialize, Debug, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct AlertTrouble {
    #[serde(skip)]
    pub device: String,
    pub label: String,
    /// `gone`: the phone must open the page to turn alerts on again.
    /// `failing`: alerts have failed since `since_ms`, each after every retry.
    /// `unsent`: Terax could not send alerts at all since `since_ms`.
    pub kind: &'static str,
    pub since_ms: u64,
}

pub struct Delivery {
    /// None when Terax could not set up sending: the alert is still offered to
    /// looking pages, and the panel says why nothing was pushed.
    sender: Option<(Arc<VapidKey>, reqwest::Client)>,
    /// Phones not looking, or away: sent at once.
    targets: Vec<(String, Subscription)>,
    /// Phones that seem to look: offered the alert in their replies as
    /// `alert_id`, and sent it after `CONFIRM_GRACE`, to the subscription each
    /// holds then, unless their page proved it showed that alert.
    deferred: Vec<String>,
    alert_id: u64,
    payload: Vec<u8>,
    urgency: Urgency,
    ttl_secs: u32,
    /// The alert's event, held per phone since `reserved_ms`; none for an
    /// alert without one and for a farewell.
    event: Option<String>,
    reserved_ms: u64,
    /// Agent alerts are sent once; a phone whose push failed for a passing
    /// reason gets them again after these pauses. The alarm repeats on its own.
    retries: &'static [Duration],
    /// A retry goes to the phone's current subscription. A farewell goes to the
    /// subscription it was planned with, which is no longer kept.
    follow: bool,
}

/// Pauses before sending a failed agent alert again: seven tries over about
/// ten and a half minutes, inside every agent alert's time to live.
const RETRY_PAUSES: &[Duration] = &[
    Duration::from_secs(5),
    Duration::from_secs(20),
    Duration::from_secs(60),
    Duration::from_secs(120),
    Duration::from_secs(180),
    Duration::from_secs(240),
];

fn looking(device: &DeviceInfo, now: u64) -> bool {
    !device.away && (device.watching || now.saturating_sub(device.last_seen_ms) < LOOKING_MS)
}

impl Delivery {
    /// Phones whose page must re-poll to skip this push; their waiting
    /// watches are answered at once so they can.
    pub fn deferred_devices(&self) -> Vec<String> {
        self.deferred.clone()
    }

    /// Every phone this alert is for.
    fn planned(&self) -> Vec<String> {
        self.targets
            .iter()
            .map(|(device, _)| device.clone())
            .chain(self.deferred.iter().cloned())
            .collect()
    }
}

/// Runs `change` on push and, when it changed what the panel shows about a
/// phone's alerts, tells the window after the lock is released. Callers must
/// hold no other phone access lock, since the status reads them all.
pub fn with_push<R>(push: &Mutex<Push>, change: impl FnOnce(&mut Push) -> R) -> R {
    let (result, notify) = {
        let mut push = push.lock().expect("mobile push poisoned");
        let before = push.troubles.clone();
        let result = change(&mut push);
        let notify = if push.troubles == before {
            None
        } else {
            push.notify.clone()
        };
        (result, notify)
    };
    if let Some(notify) = notify {
        notify();
    }
    result
}

/// Tells the window the status changed (a notice about an unpaired phone).
fn notify_status(push: &Mutex<Push>) {
    let notify = push.lock().expect("mobile push poisoned").notify.clone();
    if let Some(notify) = notify {
        notify();
    }
}

/// Builds the HTTP client pushes go through, outside the push lock, so the
/// status, start and stop never wait on it. A failure is logged here and
/// shown in the panel by the alert that then cannot be sent.
pub fn prepare_client(push: &Mutex<Push>) {
    if push.lock().expect("mobile push poisoned").client.is_some() {
        return;
    }
    match webpush::client() {
        Ok(client) => {
            let mut push = push.lock().expect("mobile push poisoned");
            if push.client.is_none() {
                push.client = Some(client);
            }
        }
        Err(error) => log::warn!("mobile: push client: {error}"),
    }
}

impl Push {
    /// Alerts this phone's page may prove it showed, for its sealed replies.
    pub fn shown_alerts(&self, device: &str) -> Vec<Value> {
        self.shown.get(device).map_or_else(Vec::new, |alerts| {
            alerts.iter().map(|(_, alert)| alert.clone()).collect()
        })
    }

    /// Whether Terax holds no subscription for this phone, so a page that has
    /// alerts on should hand over one again (its push service dropped the old
    /// one, or the phone turned alerts on elsewhere).
    pub fn needs_subscription(&self, device: &str) -> bool {
        !self.stopped && !self.subscriptions.contains_key(device)
    }

    /// Phone access was turned off: nothing more is sent, and deliveries on
    /// their way stop before their next try.
    pub fn stop(&mut self) {
        self.stopped = true;
        self.notify = None;
        self.subscriptions.clear();
        self.shown.clear();
        self.troubles.clear();
        self.recent.clear();
    }

    pub fn set_notify(&mut self, notify: Notify) {
        self.notify = Some(notify);
    }

    /// The page's `applicationServerKey`, made on first use.
    pub fn public_key(&mut self) -> Result<String, PushError> {
        if self.key.is_none() {
            self.key = Some(Arc::new(VapidKey::generate()?));
        }
        Ok(self.key.as_ref().expect("key just set").public_key())
    }

    /// Replaces the phone's subscription. The endpoint must belong to a known
    /// push service; see `webpush::parse_subscription`. `Ok(false)` refuses
    /// the very subscription its push service said is gone, so the page makes
    /// a new one instead of handing over a dead one again.
    pub fn subscribe(&mut self, device: &str, params: &Value) -> Result<bool, PushError> {
        let subscription = webpush::parse_subscription(params)?;
        let prefs = params.get("prefs").map(parse_prefs).transpose()?;
        if let Some(Trouble::Gone {
            subscription: gone, ..
        }) = self.troubles.get(device)
        {
            if *gone == subscription {
                return Ok(false);
            }
            self.troubles.remove(device);
        }
        self.subscriptions.insert(device.to_string(), subscription);
        if let Some(prefs) = prefs {
            self.prefs.insert(device.to_string(), prefs);
        }
        Ok(true)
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

    /// The phone turned its alerts off: nothing is expected to reach it.
    pub fn unsubscribe(&mut self, device: &str) -> bool {
        self.troubles.remove(device);
        self.subscriptions.remove(device).is_some()
    }

    /// A phone was removed: it gets no further alerts.
    pub fn forget_device(&mut self, device: &str) {
        self.subscriptions.remove(device);
        self.prefs.remove(device);
        self.troubles.remove(device);
        self.shown.remove(device);
        self.recent.retain(|(known, _), _| known != device);
    }

    /// Alert troubles of the listed phones, named by their label, for the panel.
    pub fn troubles(&self, devices: &[DeviceInfo]) -> Vec<AlertTrouble> {
        devices
            .iter()
            .filter_map(|device| {
                let (kind, since_ms) = match self.troubles.get(&device.id)? {
                    Trouble::Gone { at_ms, .. } => ("gone", *at_ms),
                    Trouble::Failing { since_ms } => ("failing", *since_ms),
                    Trouble::Unsent { since_ms } => ("unsent", *since_ms),
                };
                Some(AlertTrouble {
                    device: device.id.clone(),
                    label: device.label.clone(),
                    kind,
                    since_ms,
                })
            })
            .collect()
    }

    /// A push reached the phone: whatever failed before is over.
    fn delivered(&mut self, device: &str) {
        if matches!(
            self.troubles.get(device),
            Some(Trouble::Failing { .. } | Trouble::Unsent { .. })
        ) {
            self.troubles.remove(device);
        }
    }

    /// Every try failed for a passing reason; the earliest start is kept.
    fn failing(&mut self, device: &str, since_ms: u64) {
        self.trouble(device, Trouble::Failing { since_ms });
    }

    /// Records why alerts are not reaching a subscribed phone. A gone
    /// subscription says more and stays; the same reason keeps its earliest
    /// start, and another reason replaces it.
    fn trouble(&mut self, device: &str, trouble: Trouble) {
        if self.stopped || !self.subscriptions.contains_key(device) {
            return;
        }
        let merged = match (self.troubles.get(device), trouble) {
            (Some(Trouble::Gone { .. }), _) => return,
            (Some(Trouble::Failing { since_ms: old }), Trouble::Failing { since_ms }) => {
                Trouble::Failing {
                    since_ms: since_ms.min(*old),
                }
            }
            (Some(Trouble::Unsent { since_ms: old }), Trouble::Unsent { since_ms }) => {
                Trouble::Unsent {
                    since_ms: since_ms.min(*old),
                }
            }
            (_, trouble) => trouble,
        };
        self.troubles.insert(device.to_string(), merged);
    }

    /// The signing key and the client `prepare_client` built, if both exist.
    fn sender(&self) -> Option<(Arc<VapidKey>, reqwest::Client)> {
        Some((self.key.clone()?, self.client.clone()?))
    }

    fn mark(&mut self, device: &str, event: &str, now: u64) {
        if self.recent.len() >= MAX_RECENT {
            let oldest = self
                .recent
                .iter()
                .min_by_key(|(_, at)| **at)
                .map(|(key, _)| key.clone());
            if let Some(oldest) = oldest {
                self.recent.remove(&oldest);
            }
        }
        self.recent
            .insert((device.to_string(), event.to_string()), now);
    }

    /// Offers the alert to a looking phone's page, which may prove it showed it.
    fn offer(&mut self, device: &str, id: u64, alert: Value) {
        let shown = self.shown.entry(device.to_string()).or_default();
        if shown.len() >= MAX_SHOWN {
            shown.pop_front();
        }
        shown.push_back((id, alert));
    }

    /// The alert's grace ended: its page no longer needs it to prove anything.
    fn retire(&mut self, devices: &[String], id: u64) {
        for device in devices {
            if let Some(shown) = self.shown.get_mut(device) {
                shown.retain(|(known, _)| *known != id);
                if shown.is_empty() {
                    self.shown.remove(device);
                }
            }
        }
    }

    /// Who gets this alert, if anyone: subscribed phones that are paired, want
    /// it and were not sent this same event in the last `REPEAT_MS`; those that
    /// seem to look at the page are deferred, except for the alarm, which a
    /// page may be unable to ring (no sound before a tap, no vibration on iOS).
    pub fn plan(&mut self, alert: &Alert, devices: &[DeviceInfo], now: u64) -> Option<Delivery> {
        let (attention, ttl_secs) = match alert.kind.as_str() {
            "attention" => (true, ATTENTION_TTL_SECS),
            "finished" => (false, FINISHED_TTL_SECS),
            // MenuTools' Wake-me-when-done alarm: urgent, and repeated while it rings.
            "alarm" => (true, ALARM_TTL_SECS),
            _ => return None,
        };
        if self.stopped {
            return None;
        }
        let alarm = alert.kind == "alarm";
        let event = alert
            .event
            .as_deref()
            .filter(|event| event_id(event))
            .map(str::to_string);
        self.recent
            .retain(|_, sent| now.saturating_sub(*sent) < REPEAT_MS);
        let (prefs, recent) = (&self.prefs, &self.recent);
        let (deferred, targets): (Vec<_>, Vec<_>) = self
            .subscriptions
            .iter()
            .filter(|(device, _)| prefs.get(*device).is_none_or(|prefs| prefs.allows(alert)))
            .filter(|(device, _)| {
                event
                    .as_ref()
                    .is_none_or(|event| !recent.contains_key(&((*device).clone(), event.clone())))
            })
            .filter_map(|(device, subscription)| {
                let known = devices.iter().find(|known| known.id == *device)?;
                Some((
                    !alarm && looking(known, now),
                    (device.clone(), subscription.clone()),
                ))
            })
            .partition(|(looking, _)| *looking);
        let deferred: Vec<String> = deferred
            .into_iter()
            .map(|(_, (device, _))| device)
            .collect();
        let targets: Vec<(String, Subscription)> =
            targets.into_iter().map(|(_, target)| target).collect();
        if targets.is_empty() && deferred.is_empty() {
            return None;
        }
        let planned: Vec<String> = targets
            .iter()
            .map(|(device, _)| device.clone())
            .chain(deferred.iter().cloned())
            .collect();
        let sender = self.sender();
        if sender.is_none() {
            for device in &planned {
                self.trouble(device, Trouble::Unsent { since_ms: now });
            }
        }
        // Taken now so the same event planned again while this one is sent stays
        // quiet; `settle` gives it back for each phone that did not get it.
        if let Some(event) = &event {
            for device in &planned {
                self.mark(device, event, now);
            }
        }
        let alert_id = if deferred.is_empty() {
            0
        } else {
            self.last_alert = (self.last_alert + 1).max(now);
            let mut shown = alert_json(alert);
            shown["id"] = json!(self.last_alert);
            for device in &deferred {
                self.offer(device, self.last_alert, shown.clone());
            }
            self.last_alert
        };
        Some(Delivery {
            sender,
            targets,
            deferred,
            alert_id,
            payload: alert_json(alert).to_string().into_bytes(),
            urgency: if attention {
                Urgency::High
            } else {
                Urgency::Normal
            },
            ttl_secs,
            event,
            reserved_ms: now,
            retries: if alarm { &[] } else { RETRY_PAUSES },
            follow: true,
        })
    }

    /// Phones unpaired for idleness lose their subscription, but each first
    /// gets one last alert saying why, so its alerts never stop without a word.
    /// `Err` names the phones that cannot be told because Terax could not set
    /// up sending.
    pub fn farewell(&mut self, expired: &[String]) -> Result<Option<Delivery>, Vec<String>> {
        let mut targets = Vec::new();
        for device in expired {
            if let Some(subscription) = self.subscriptions.get(device).cloned() {
                targets.push((device.clone(), subscription));
            }
            self.forget_device(device);
        }
        if targets.is_empty() || self.stopped {
            return Ok(None);
        }
        let Some(sender) = self.sender() else {
            return Err(targets.into_iter().map(|(device, _)| device).collect());
        };
        Ok(Some(Delivery {
            sender: Some(sender),
            targets,
            deferred: Vec::new(),
            alert_id: 0,
            payload: unpaired_payload(),
            urgency: Urgency::High,
            ttl_secs: UNPAIRED_TTL_SECS,
            event: None,
            reserved_ms: 0,
            retries: RETRY_PAUSES,
            follow: false,
        }))
    }

    /// After a delivery: each phone that did not get the alert has its event
    /// mark freed, so the same event planned again is sent instead of waiting
    /// out the window. A mark a newer plan took is left alone.
    fn settle(&mut self, event: &str, reserved_ms: u64, planned: &[String], got: &HashSet<String>) {
        for device in planned.iter().filter(|device| !got.contains(*device)) {
            let key = (device.clone(), event.to_string());
            if self.recent.get(&key) == Some(&reserved_ms) {
                self.recent.remove(&key);
            }
        }
    }

    /// A push service said this subscription is gone; drop it unless the
    /// phone has replaced it meanwhile, and tell the panel and the page.
    fn forget(&mut self, device: &str, subscription: &Subscription, now: u64) {
        if self.subscriptions.get(device) == Some(subscription) {
            self.subscriptions.remove(device);
            self.troubles.insert(
                device.to_string(),
                Trouble::Gone {
                    at_ms: now,
                    subscription: subscription.clone(),
                },
            );
        }
    }
}

/// Takes the phones pairing dropped for idleness and plans the alert telling
/// each subscribed one why. Locks auth, then push, then auth again, one after
/// the other. Phones that cannot be told are noted in the panel's notice.
pub fn sweep_expired(auth: &Mutex<Auth>, push: &Mutex<Push>, now: u64) -> Option<Delivery> {
    let expired = auth.lock().expect("mobile auth poisoned").take_expired(now);
    if expired.is_empty() {
        return None;
    }
    prepare_client(push);
    let planned = with_push(push, |push| push.farewell(&expired));
    let delivery = match planned {
        Ok(Some(delivery)) => {
            auth.lock()
                .expect("mobile auth poisoned")
                .farewell_started(&delivery.planned());
            Some(delivery)
        }
        Ok(None) => None,
        Err(untold) => {
            auth.lock()
                .expect("mobile auth poisoned")
                .farewell_missed(&untold);
            None
        }
    };
    notify_status(push);
    delivery
}

fn clip(text: &str) -> String {
    text.chars().take(MAX_TEXT_CHARS).collect()
}

fn alert_json(alert: &Alert) -> Value {
    let mut value = json!({
        "kind": alert.kind,
        "title": clip(&alert.title),
        "body": alert.body.as_deref().map(clip).unwrap_or_default(),
        "leaf": alert.leaf,
    });
    if let Some(agent) = alert.agent.as_deref().filter(|agent| agent_id(agent)) {
        value["agent"] = json!(agent);
    }
    value
}

fn unpaired_payload() -> Vec<u8> {
    json!({
        "kind": "unpaired",
        "title": "Terax unpaired this phone",
        "body": "It was not opened for 24 hours. Scan a new code on the Mac to get alerts again.",
    })
    .to_string()
    .into_bytes()
}

/// Sends a planned alert and returns the planned phones that neither got it
/// nor showed it. `saw` tells whether a deferred phone's visible page proved
/// it showed this alert (by id) when its grace ends; it must not be called
/// with the push lock held, and it is not.
pub async fn deliver(
    push: Arc<Mutex<Push>>,
    delivery: Delivery,
    saw: impl Fn(&str, u64) -> bool + Send + Sync,
) -> Vec<String> {
    let (sender, payload) = (delivery.sender.clone(), Arc::new(delivery.payload.clone()));
    let (urgency, ttl_secs) = (delivery.urgency, delivery.ttl_secs);
    let send = move |_device: String, subscription: Subscription| {
        let (sender, payload) = (sender.clone(), payload.clone());
        async move {
            match sender {
                Some((key, client)) => {
                    webpush::send(&client, &key, &subscription, &payload, urgency, ttl_secs).await
                }
                None => Outcome::Failed("push sending is not set up".into()),
            }
        }
    };
    run(push, delivery, saw, send, CONFIRM_GRACE, &wall_clock).await
}

/// Sends the farewell to phones unpaired for idleness; the panel's notice
/// says so for each one it did not reach.
pub async fn deliver_farewell(auth: Arc<Mutex<Auth>>, push: Arc<Mutex<Push>>, delivery: Delivery) {
    let planned = delivery.planned();
    let missed = deliver(push.clone(), delivery, |_, _| false).await;
    auth.lock()
        .expect("mobile auth poisoned")
        .farewell_done(&planned, &missed);
    notify_status(&push);
}

fn wall_clock() -> u64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_millis() as u64)
        .unwrap_or(0)
}

/// Whether phone access was turned off since this delivery was planned.
fn stopped(push: &Mutex<Push>) -> bool {
    push.lock().expect("mobile push poisoned").stopped
}

async fn run<S, F>(
    push: Arc<Mutex<Push>>,
    delivery: Delivery,
    saw: impl Fn(&str, u64) -> bool,
    send: S,
    grace: Duration,
    clock: &(dyn Fn() -> u64 + Sync),
) -> Vec<String>
where
    S: Fn(String, Subscription) -> F,
    F: Future<Output = Outcome>,
{
    let planned = delivery.planned();
    let Delivery {
        sender,
        targets,
        deferred,
        alert_id,
        event,
        reserved_ms,
        retries,
        follow,
        ..
    } = delivery;
    // Without a sender only the offer to looking pages runs; the panel already says why.
    let sending = sender.is_some();
    let targets = if sending { targets } else { Vec::new() };
    let now = send_with_retries(&push, &send, targets, retries, follow, clock);
    let later = async {
        if deferred.is_empty() {
            return Vec::new();
        }
        tokio::time::sleep(grace).await;
        let (shown, pending): (Vec<String>, Vec<String>) = deferred
            .iter()
            .cloned()
            .partition(|device| saw(device, alert_id));
        push.lock()
            .expect("mobile push poisoned")
            .retire(&deferred, alert_id);
        let pending = if sending {
            current_subscriptions(&push, pending)
        } else {
            Vec::new()
        };
        let mut got = send_with_retries(&push, &send, pending, retries, true, clock).await;
        got.extend(shown);
        got
    };
    let (sent_now, sent_later) = tokio::join!(now, later);
    let got: HashSet<String> = sent_now.into_iter().chain(sent_later).collect();
    if let Some(event) = event {
        push.lock()
            .expect("mobile push poisoned")
            .settle(&event, reserved_ms, &planned, &got);
    }
    planned
        .into_iter()
        .filter(|device| !got.contains(device))
        .collect()
}

/// Each phone's subscription as it is now, which may have been replaced since
/// the alert was planned; a phone that unsubscribed or was removed is dropped.
fn current_subscriptions(push: &Mutex<Push>, devices: Vec<String>) -> Vec<(String, Subscription)> {
    let current = push.lock().expect("mobile push poisoned");
    devices
        .into_iter()
        .filter_map(|device| {
            let subscription = current.subscriptions.get(&device)?.clone();
            Some((device, subscription))
        })
        .collect()
}

/// Sends to every phone in `pending`; one whose push failed for a passing
/// reason gets it again after each of `retries`, at its current subscription
/// when `follow`. Returns the phones that got it. Nothing ends in a log line
/// alone: a gone subscription is dropped and shown in the panel (and refused
/// when the page hands it over again), and a phone every try failed for is
/// shown as failing since its first failure, until a push reaches it. Once
/// phone access is turned off nothing more is sent.
async fn send_with_retries<S, F>(
    push: &Mutex<Push>,
    send: &S,
    mut pending: Vec<(String, Subscription)>,
    retries: &[Duration],
    follow: bool,
    clock: &(dyn Fn() -> u64 + Sync),
) -> Vec<String>
where
    S: Fn(String, Subscription) -> F,
    F: Future<Output = Outcome>,
{
    let mut delivered = Vec::new();
    let mut first_failure: HashMap<String, u64> = HashMap::new();
    let mut pauses = retries.iter();
    loop {
        let mut failed = Vec::new();
        for (device, subscription) in pending {
            if stopped(push) {
                return delivered;
            }
            match send(device.clone(), subscription.clone()).await {
                Outcome::Delivered => {
                    with_push(push, |push| push.delivered(&device));
                    delivered.push(device);
                }
                Outcome::Gone => {
                    let now = clock();
                    with_push(push, |push| push.forget(&device, &subscription, now));
                }
                Outcome::Failed(error) => {
                    log::warn!("mobile: push failed: {error}");
                    first_failure.entry(device.clone()).or_insert_with(clock);
                    failed.push((device, subscription));
                }
            }
        }
        let Some(pause) = pauses.next().filter(|_| !failed.is_empty()) else {
            if follow && !failed.is_empty() {
                with_push(push, |push| {
                    for (device, _) in &failed {
                        push.failing(device, first_failure[device]);
                    }
                });
            }
            break;
        };
        tokio::time::sleep(*pause).await;
        pending = if follow {
            current_subscriptions(push, failed.into_iter().map(|(device, _)| device).collect())
        } else {
            failed
        };
        if pending.is_empty() {
            break;
        }
    }
    delivered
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
            watching: false,
            away: false,
        }
    }

    fn alert(kind: &str, leaf: u32) -> Alert {
        Alert {
            kind: kind.into(),
            title: "Claude needs your input".into(),
            body: Some("terax-ai".into()),
            leaf,
            agent: Some("claude".into()),
            event: None,
        }
    }

    fn event(kind: &str, leaf: u32, event: &str) -> Alert {
        let mut alert = alert(kind, leaf);
        alert.event = Some(event.into());
        alert
    }

    /// A signing key and a client, as `public_key` and `prepare_client` make them.
    fn ready(push: &mut Push) {
        push.public_key().unwrap();
        push.client = Some(webpush::client().unwrap());
    }

    fn subscribed() -> Push {
        let mut push = Push::default();
        ready(&mut push);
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
    fn alerts_go_at_once_to_phones_away_and_wait_for_proof_from_looking_ones() {
        let now = 100_000;
        let mut push = subscribed();
        let looking = push
            .plan(&alert("attention", 9), &[device("phone", now - 1_000)], now)
            .expect("a phone that seems to look is not dropped");
        assert!(looking.targets.is_empty());
        assert_eq!(looking.deferred_devices(), vec!["phone".to_string()]);
        assert!(looking.alert_id >= now, "ids follow the clock");
        let shown = push.shown_alerts("phone");
        assert_eq!(shown.len(), 1, "offered to the looking page");
        assert_eq!(shown[0]["id"], looking.alert_id);
        assert_eq!(shown[0]["leaf"], 9);
        assert_eq!(shown[0]["title"], "Claude needs your input");
        let delivery = push
            .plan(
                &alert("attention", 1),
                &[device("phone", now - 60_000)],
                now,
            )
            .expect("away phone gets it");
        assert_eq!(delivery.targets.len(), 1);
        assert!(delivery.deferred.is_empty());
        assert_eq!(
            push.shown_alerts("phone").len(),
            1,
            "an alert pushed at once is not offered to the page"
        );
        let sent: Value = serde_json::from_slice(&delivery.payload).unwrap();
        assert_eq!(sent["leaf"], 1);
        assert_eq!(sent["kind"], "attention");
        assert!(push.plan(&alert("attention", 2), &[], now).is_none());
        assert!(
            push.has_subscriptions(),
            "only a farewell drops the subscription of a phone no longer listed"
        );
    }

    #[test]
    fn a_phone_holding_a_watch_open_is_looking() {
        let now = 100_000;
        let mut push = subscribed();
        let mut watching = device("phone", 0);
        watching.watching = true;
        let held = push.plan(&alert("attention", 1), &[watching], now).unwrap();
        assert!(held.targets.is_empty());
        assert_eq!(held.deferred.len(), 1);
        let away = push
            .plan(&alert("attention", 2), &[device("phone", 0)], now)
            .unwrap();
        assert_eq!(away.targets.len(), 1);
        assert!(away.deferred.is_empty());
    }

    #[test]
    fn the_alarm_is_pushed_at_once_even_to_a_looking_phone() {
        let now = 100_000;
        let mut push = subscribed();
        let mut watching = device("phone", now - 100);
        watching.watching = true;
        let alarm = push
            .plan(&alert("alarm", u32::MAX), &[watching], now)
            .unwrap();
        assert_eq!(alarm.targets.len(), 1, "a page may be unable to ring");
        assert!(alarm.deferred.is_empty());
        assert!(push.shown_alerts("phone").is_empty());
    }

    #[test]
    fn agent_alerts_are_retried_and_the_alarm_rings_again_instead() {
        let now = 100_000;
        let away = [device("phone", 0)];
        let mut push = subscribed();
        let attention = push.plan(&alert("attention", 1), &away, now).unwrap();
        assert_eq!(attention.retries, RETRY_PAUSES);
        let alarm = push.plan(&alert("alarm", 2), &away, now).unwrap();
        assert!(alarm.retries.is_empty());
    }

    #[test]
    fn a_phone_that_went_to_the_background_gets_alerts_despite_its_open_watch() {
        let now = 100_000;
        let mut push = subscribed();
        let mut locked = device("phone", now - 1_000);
        locked.watching = true;
        locked.away = true;
        let delivery = push.plan(&alert("attention", 1), &[locked], now).unwrap();
        assert_eq!(delivery.targets.len(), 1, "sent at once");
        assert!(delivery.deferred.is_empty());
    }

    thread_local! {
        static CLOCK_BASE: tokio::time::Instant = tokio::time::Instant::now();
    }

    /// Wall time on tokio's paused clock: 1_000_000 ms when the test began.
    fn test_clock() -> u64 {
        let elapsed =
            CLOCK_BASE.with(|base| tokio::time::Instant::now().saturating_duration_since(*base));
        1_000_000 + elapsed.as_millis() as u64
    }

    type Sent = Arc<Mutex<Vec<(String, u64)>>>;

    /// Runs a delivery with a recording sender on tokio's paused clock, so the
    /// grace and retry pauses pass instantly; records who got it and when.
    async fn run_recorded(
        push: &Arc<Mutex<Push>>,
        delivery: Delivery,
        saw: impl Fn(&str, u64) -> bool,
        outcome: impl Fn(&str) -> Outcome,
    ) -> Vec<(String, u64)> {
        let sent: Sent = Arc::default();
        let start = tokio::time::Instant::now();
        let record = sent.clone();
        let send = move |device: String, _subscription: Subscription| {
            let result = outcome(&device);
            if result == Outcome::Delivered {
                record
                    .lock()
                    .unwrap()
                    .push((device, start.elapsed().as_millis() as u64));
            }
            async move { result }
        };
        run(
            push.clone(),
            delivery,
            saw,
            send,
            CONFIRM_GRACE,
            &test_clock,
        )
        .await;
        let sent = sent.lock().unwrap().clone();
        sent
    }

    fn never(_: &str, _: u64) -> bool {
        false
    }

    fn two_phones() -> Push {
        let mut push = subscribed();
        push.subscribe(
            "other",
            &subscription_json("https://fcm.googleapis.com/fcm/send/other"),
        )
        .unwrap();
        push
    }

    #[tokio::test(start_paused = true)]
    async fn a_looking_phone_that_showed_the_alert_gets_no_push() {
        let now = 100_000;
        let push = Arc::new(Mutex::new(subscribed()));
        let delivery = push
            .lock()
            .unwrap()
            .plan(
                &event("attention", 1, "e1"),
                &[device("phone", now - 500)],
                now,
            )
            .unwrap();
        let id = delivery.alert_id;
        let sent = run_recorded(
            &push,
            delivery,
            move |_, shown| shown == id,
            |_| Outcome::Delivered,
        )
        .await;
        assert!(sent.is_empty(), "{sent:?}");
        let mut push = push.lock().unwrap();
        assert!(
            push.shown_alerts("phone").is_empty(),
            "no longer offered once its grace ended"
        );
        assert!(
            push.plan(&event("attention", 1, "e1"), &[device("phone", 0)], now + 1)
                .is_none(),
            "the page showed this event, so it counts as received"
        );
    }

    #[tokio::test(start_paused = true)]
    async fn showing_another_alert_proves_nothing_about_this_one() {
        let now = 100_000;
        let push = Arc::new(Mutex::new(subscribed()));
        let looking = [device("phone", now - 500)];
        let earlier = push
            .lock()
            .unwrap()
            .plan(&alert("attention", 1), &looking, now)
            .unwrap();
        let delivery = push
            .lock()
            .unwrap()
            .plan(&alert("attention", 2), &looking, now + 10)
            .unwrap();
        assert_ne!(earlier.alert_id, delivery.alert_id);
        let other = earlier.alert_id;
        let sent = run_recorded(
            &push,
            delivery,
            move |_, shown| shown == other,
            |_| Outcome::Delivered,
        )
        .await;
        assert_eq!(sent.len(), 1, "pushed: its own id was never proved");
    }

    #[tokio::test(start_paused = true)]
    async fn a_looking_phone_that_does_not_re_poll_gets_the_push_after_the_grace() {
        let now = 100_000;
        let push = Arc::new(Mutex::new(two_phones()));
        let delivery = push
            .lock()
            .unwrap()
            .plan(
                &alert("attention", 1),
                &[device("phone", now - 500), device("other", 0)],
                now,
            )
            .unwrap();
        let sent = run_recorded(&push, delivery, never, |_| Outcome::Delivered).await;
        let grace = CONFIRM_GRACE.as_millis() as u64;
        assert_eq!(
            sent,
            vec![("other".to_string(), 0), ("phone".to_string(), grace)],
            "the away phone at once, the silent one after the grace"
        );
    }

    #[tokio::test(start_paused = true)]
    async fn a_deferred_phone_that_unsubscribed_meanwhile_gets_nothing() {
        let now = 100_000;
        let push = Arc::new(Mutex::new(subscribed()));
        let delivery = push
            .lock()
            .unwrap()
            .plan(&alert("attention", 1), &[device("phone", now - 500)], now)
            .unwrap();
        push.lock().unwrap().forget_device("phone");
        let sent = run_recorded(&push, delivery, never, |_| Outcome::Delivered).await;
        assert!(sent.is_empty());
    }

    #[tokio::test(start_paused = true)]
    async fn a_deferred_push_that_fails_is_retried_and_frees_the_slot_if_it_never_lands() {
        let now = 100_000;
        let push = Arc::new(Mutex::new(subscribed()));
        let delivery = push
            .lock()
            .unwrap()
            .plan(&alert("attention", 1), &[device("phone", now - 500)], now)
            .unwrap();
        let tries = Arc::new(Mutex::new(Vec::new()));
        let counted = tries.clone();
        let start = tokio::time::Instant::now();
        let sent = run_recorded(&push, delivery, never, move |_| {
            counted
                .lock()
                .unwrap()
                .push(start.elapsed().as_millis() as u64);
            Outcome::Failed("busy".into())
        })
        .await;
        assert!(sent.is_empty());
        assert_eq!(
            *tries.lock().unwrap(),
            vec![3_000, 8_000, 28_000, 88_000, 208_000, 388_000, 628_000],
            "seven tries over about ten and a half minutes"
        );
        assert!(push
            .lock()
            .unwrap()
            .plan(&alert("attention", 1), &[device("phone", 0)], now + 1)
            .is_some());
    }

    #[test]
    fn an_event_nobody_received_does_not_hold_back_its_next_report() {
        let now = 100_000;
        let away = [device("phone", 0)];
        let mut push = subscribed();
        let failed = push.plan(&event("attention", 7, "e7"), &away, now).unwrap();
        settle(&mut push, &failed, &[]);
        let sent = push
            .plan(&event("attention", 7, "e7"), &away, now + 5_000)
            .expect("the failed event is sent again");
        settle(&mut push, &sent, &["phone"]);
        assert!(push
            .plan(&event("attention", 7, "e7"), &away, now + 10_000)
            .is_none());
        assert!(push
            .plan(&event("attention", 7, "e7"), &away, now + 5_000 + REPEAT_MS)
            .is_some());
    }

    #[test]
    fn a_late_failure_does_not_free_a_newer_report_of_the_event() {
        let now = 100_000;
        let away = [device("phone", 0)];
        let mut push = subscribed();
        let old = push.plan(&event("attention", 1, "e1"), &away, now).unwrap();
        let newer = push
            .plan(&event("attention", 1, "e1"), &away, now + REPEAT_MS)
            .unwrap();
        settle(&mut push, &old, &[]);
        assert!(push
            .plan(&event("attention", 1, "e1"), &away, now + REPEAT_MS + 1)
            .is_none());
        settle(&mut push, &newer, &["phone"]);
    }

    fn settle(push: &mut Push, delivery: &Delivery, got: &[&str]) {
        let planned: Vec<String> = delivery
            .targets
            .iter()
            .map(|(device, _)| device.clone())
            .chain(delivery.deferred.iter().cloned())
            .collect();
        let got: HashSet<String> = got.iter().map(|device| device.to_string()).collect();
        push.settle(
            delivery.event.as_deref().unwrap(),
            delivery.reserved_ms,
            &planned,
            &got,
        );
    }

    fn with_text(kind: &str, leaf: u32, body: &str, id: &str) -> Alert {
        let mut alert = event(kind, leaf, id);
        alert.body = Some(body.into());
        alert
    }

    #[test]
    fn only_the_same_event_is_held_back_and_a_new_one_always_goes() {
        let now = 100_000;
        let away = [device("phone", 0)];
        let mut push = subscribed();
        let asked = with_text("attention", 1, "Bash: npm test", "1-attention-1");
        assert!(push.plan(&asked, &away, now).is_some());
        assert!(
            push.plan(&asked, &away, now + 1_000).is_none(),
            "the same event reported twice"
        );
        assert!(
            push.plan(
                &with_text("attention", 1, "Bash: npm test", "1-attention-2"),
                &away,
                now + 1_000
            )
            .is_some(),
            "the same permission asked again after it was answered is a new event"
        );
        let mut unnamed = alert("finished", 1);
        assert!(push.plan(&unnamed, &away, now + 2_000).is_some());
        assert!(
            push.plan(&unnamed, &away, now + 2_001).is_some(),
            "without an event id nothing is held back"
        );
        unnamed.event = Some("bad id with spaces".into());
        assert!(push.plan(&unnamed, &away, now + 2_002).is_some());
        assert!(
            push.plan(&unnamed, &away, now + 2_003).is_some(),
            "an id that is not a plain token counts as none"
        );
    }

    #[test]
    fn an_alert_planned_while_another_waits_for_proof_gets_its_own_delivery() {
        let now = 100_000;
        let looking = [device("phone", now - 500)];
        let mut push = subscribed();
        let first = push
            .plan(&with_text("attention", 1, "Bash: ls", "a"), &looking, now)
            .unwrap();
        let second = push
            .plan(
                &with_text("attention", 1, "Bash: rm x", "b"),
                &looking,
                now + 100,
            )
            .expect("not swallowed by the one still in its grace");
        assert_eq!(second.deferred_devices(), vec!["phone".to_string()]);
        assert!(second.alert_id > first.alert_id, "each needs its own proof");
        let ids: Vec<Value> = push
            .shown_alerts("phone")
            .iter()
            .map(|alert| alert["id"].clone())
            .collect();
        assert_eq!(ids, vec![json!(first.alert_id), json!(second.alert_id)]);
    }

    #[test]
    fn alerts_offered_to_a_page_stay_bounded_and_go_when_their_grace_ends() {
        let now = 100_000;
        let looking = [device("phone", now - 500)];
        let mut push = subscribed();
        let ids: Vec<u64> = (0..(MAX_SHOWN as u32 + 3))
            .map(|leaf| {
                push.plan(&alert("attention", leaf), &looking, now)
                    .unwrap()
                    .alert_id
            })
            .collect();
        let shown = push.shown_alerts("phone");
        assert_eq!(shown.len(), MAX_SHOWN);
        assert_eq!(
            shown[0]["id"], ids[3],
            "the oldest went; that phone gets its push"
        );
        push.retire(&["phone".to_string()], ids[5]);
        assert_eq!(push.shown_alerts("phone").len(), MAX_SHOWN - 1);
        push.forget_device("phone");
        assert!(push.shown_alerts("phone").is_empty());
    }

    #[test]
    fn a_repeat_is_held_back_only_for_the_phones_that_got_it() {
        let now = 100_000;
        let mut push = subscribed();
        let first = push
            .plan(&event("attention", 1, "e1"), &[device("phone", 0)], now)
            .unwrap();
        settle(&mut push, &first, &["phone"]);
        push.subscribe(
            "other",
            &subscription_json("https://fcm.googleapis.com/fcm/send/other"),
        )
        .unwrap();
        let again = push
            .plan(
                &event("attention", 1, "e1"),
                &[device("phone", 0), device("other", 0)],
                now + 1_000,
            )
            .unwrap();
        let to: Vec<&str> = again
            .targets
            .iter()
            .map(|(device, _)| device.as_str())
            .collect();
        assert_eq!(to, vec!["other"]);
    }

    #[test]
    fn repeat_marks_stay_bounded() {
        let now = 100_000;
        let away = [device("phone", 0)];
        let mut push = subscribed();
        for n in 0..(MAX_RECENT as u32 + 50) {
            push.plan(&event("attention", n, &format!("e{n}")), &away, now)
                .unwrap();
        }
        assert_eq!(push.recent.len(), MAX_RECENT);
    }

    #[tokio::test(start_paused = true)]
    async fn a_deferred_phone_gets_the_push_at_the_subscription_it_holds_then() {
        let now = 100_000;
        let push = Arc::new(Mutex::new(subscribed()));
        let delivery = push
            .lock()
            .unwrap()
            .plan(&alert("attention", 1), &[device("phone", now - 500)], now)
            .unwrap();
        push.lock()
            .unwrap()
            .subscribe(
                "phone",
                &subscription_json("https://fcm.googleapis.com/fcm/send/renewed"),
            )
            .unwrap();
        let endpoints = Arc::new(Mutex::new(Vec::new()));
        let seen = endpoints.clone();
        let send = move |_device: String, subscription: Subscription| {
            seen.lock()
                .unwrap()
                .push(subscription.endpoint().as_str().to_string());
            async { Outcome::Delivered }
        };
        run(
            push.clone(),
            delivery,
            never,
            send,
            CONFIRM_GRACE,
            &test_clock,
        )
        .await;
        assert_eq!(
            *endpoints.lock().unwrap(),
            vec!["https://fcm.googleapis.com/fcm/send/renewed".to_string()]
        );
    }

    #[tokio::test(start_paused = true)]
    async fn a_phone_unpaired_for_idleness_hears_why_once_and_loses_its_subscription() {
        use super::super::pairing::{tests::Phone, DEVICE_IDLE_MS};

        let auth = Mutex::new(Auth::default());
        let key = auth.lock().unwrap().new_pairing(1_000).unwrap();
        let phone = Phone::pair(&mut auth.lock().unwrap(), 1_000, &key).unwrap();
        let mut subscriptions = Push::default();
        ready(&mut subscriptions);
        subscriptions
            .subscribe(
                &phone.device,
                &subscription_json("https://fcm.googleapis.com/fcm/send/abc"),
            )
            .unwrap();
        let push = Arc::new(Mutex::new(subscriptions));
        assert!(sweep_expired(&auth, &push, 2_000).is_none());
        let idle_at = 1_000 + DEVICE_IDLE_MS;
        let farewell = sweep_expired(&auth, &push, idle_at).expect("the phone is told");
        assert!(!push.lock().unwrap().has_subscriptions());
        assert!(sweep_expired(&auth, &push, idle_at + 1).is_none(), "once");
        let sent: Value = serde_json::from_slice(&farewell.payload).unwrap();
        assert_eq!(sent["kind"], "unpaired");
        assert!(sent.get("leaf").is_none());
        assert!(sent["body"].as_str().unwrap().contains("24 hours"));

        let tries = Arc::new(Mutex::new(0));
        let counted = tries.clone();
        let sent = run_recorded(&push, farewell, never, move |_| {
            let mut tries = counted.lock().unwrap();
            *tries += 1;
            if *tries == 1 {
                Outcome::Failed("busy".into())
            } else {
                Outcome::Delivered
            }
        })
        .await;
        assert_eq!(
            sent.len(),
            1,
            "retried at the subscription it was planned with, though no longer kept"
        );
    }

    #[tokio::test(start_paused = true)]
    async fn a_farewell_that_cannot_be_sent_or_never_arrives_is_noted_for_the_panel() {
        use super::super::pairing::{tests::Phone, DEVICE_IDLE_MS};

        let auth = Arc::new(Mutex::new(Auth::default()));
        let key = auth.lock().unwrap().new_pairing(1_000).unwrap();
        let first = Phone::pair(&mut auth.lock().unwrap(), 1_000, &key).unwrap();
        let mut keyless = Push::default();
        keyless
            .subscribe(
                &first.device,
                &subscription_json("https://fcm.googleapis.com/fcm/send/abc"),
            )
            .unwrap();
        let keyless = Arc::new(Mutex::new(keyless));
        let idle_at = 1_000 + DEVICE_IDLE_MS;
        assert!(
            sweep_expired(&auth, &keyless, idle_at).is_none(),
            "no signing key: nothing can be sent"
        );
        let missed = |auth: &Mutex<Auth>| {
            auth.lock()
                .unwrap()
                .notices()
                .iter()
                .filter(|notice| notice.unreached)
                .count()
        };
        assert_eq!(missed(&auth), 1);

        let key = auth.lock().unwrap().new_pairing(idle_at).unwrap();
        let third = Phone::pair(&mut auth.lock().unwrap(), idle_at, &key).unwrap();
        let push = Arc::new(Mutex::new(subscribed()));
        push.lock()
            .unwrap()
            .subscribe(
                &third.device,
                &subscription_json("https://fcm.googleapis.com/fcm/send/third"),
            )
            .unwrap();
        let later = idle_at + DEVICE_IDLE_MS;
        let farewell = sweep_expired(&auth, &push, later).expect("planned");
        let tries = Arc::new(Mutex::new(0));
        let counted = tries.clone();
        let send = move |_device: String, _subscription: Subscription| {
            *counted.lock().unwrap() += 1;
            async { Outcome::Failed("503".into()) }
        };
        let missed_now = run(push, farewell, never, send, CONFIRM_GRACE, &test_clock).await;
        assert_eq!(missed_now, vec![third.device.clone()]);
        assert_eq!(*tries.lock().unwrap(), RETRY_PAUSES.len() + 1);
        auth.lock().unwrap().farewell_missed(&missed_now);
        assert_eq!(missed(&auth), 1, "a new code cleared the old notices");
    }

    #[test]
    fn a_phone_unpaired_without_a_subscription_needs_no_farewell() {
        let mut push = Push::default();
        ready(&mut push);
        assert!(push.farewell(&["phone".to_string()]).unwrap().is_none());
    }

    #[tokio::test(start_paused = true)]
    async fn alerts_that_cannot_be_pushed_still_reach_looking_pages_and_are_shown_in_the_panel() {
        let now = 100_000;
        let mut unready = Push::default();
        unready.public_key().unwrap();
        for (device, endpoint) in [("phone", "abc"), ("other", "other")] {
            unready
                .subscribe(
                    device,
                    &subscription_json(&format!("https://fcm.googleapis.com/fcm/send/{endpoint}")),
                )
                .unwrap();
        }
        let devices = [device("phone", now - 100), device("other", 0)];
        let delivery = unready
            .plan(&alert("attention", 1), &devices, now)
            .expect("planned without a client");
        assert!(delivery.sender.is_none(), "plan never builds the client");
        assert_eq!(
            unready.shown_alerts("phone").len(),
            1,
            "the looking page still gets its banner"
        );
        let trouble = unready.troubles(&devices);
        assert_eq!(trouble.len(), 2);
        assert!(trouble
            .iter()
            .all(|trouble| trouble.kind == "unsent" && trouble.since_ms == now));
        let push = Arc::new(Mutex::new(unready));
        let sent = run_recorded(&push, delivery, never, |_| Outcome::Delivered).await;
        assert!(sent.is_empty(), "nothing can be pushed");
        assert!(
            push.lock().unwrap().shown_alerts("phone").is_empty(),
            "retired"
        );

        prepare_client(&push);
        assert!(push.lock().unwrap().client.is_some());
        push.lock().unwrap().delivered("phone");
        assert_eq!(
            push.lock().unwrap().troubles(&devices).len(),
            1,
            "an arrived alert clears it"
        );
    }

    #[test]
    fn the_window_hears_of_trouble_changes_after_the_lock_is_released() {
        let push = Arc::new(Mutex::new(subscribed()));
        let calls = Arc::new(Mutex::new(Vec::new()));
        let (seen, probe) = (calls.clone(), push.clone());
        push.lock().unwrap().set_notify(Arc::new(move || {
            seen.lock().unwrap().push(probe.try_lock().is_ok());
        }));
        with_push(&push, |push| push.delivered("phone"));
        assert!(calls.lock().unwrap().is_empty(), "nothing changed");
        with_push(&push, |push| push.failing("phone", 5));
        with_push(&push, |push| push.failing("phone", 3));
        with_push(&push, |push| push.delivered("phone"));
        assert_eq!(
            *calls.lock().unwrap(),
            vec![true, true, true],
            "each change, never while push is locked"
        );
        push.lock().unwrap().stop();
        with_push(&push, |push| push.failing("phone", 1));
        assert_eq!(calls.lock().unwrap().len(), 3, "silent once stopped");
    }

    #[tokio::test(start_paused = true)]
    async fn turning_phone_access_off_stops_alerts_on_their_way() {
        let now = 100_000;
        let push = Arc::new(Mutex::new(subscribed()));
        let delivery = push
            .lock()
            .unwrap()
            .plan(&alert("attention", 1), &listed(), now)
            .unwrap();
        let tries = Arc::new(Mutex::new(0));
        let counted = tries.clone();
        let stopping = push.clone();
        let sent = run_recorded(&push, delivery, never, move |_| {
            *counted.lock().unwrap() += 1;
            stopping.lock().unwrap().stop();
            Outcome::Failed("503".into())
        })
        .await;
        assert!(sent.is_empty());
        assert_eq!(*tries.lock().unwrap(), 1, "no retry after the stop");
        {
            let mut stopped = push.lock().unwrap();
            assert!(!stopped.has_subscriptions());
            assert!(stopped.troubles.is_empty());
            assert!(!stopped.needs_subscription("phone"));
            assert!(stopped
                .plan(&alert("attention", 2), &listed(), now)
                .is_none());
        }

        let mut looking = subscribed();
        let deferred = looking
            .plan(&alert("attention", 1), &[device("phone", now - 100)], now)
            .unwrap();
        let looking = Arc::new(Mutex::new(looking));
        let stop_now = looking.clone();
        let sent = run_recorded(
            &looking,
            deferred,
            move |_, _| {
                stop_now.lock().unwrap().stop();
                false
            },
            |_| Outcome::Delivered,
        )
        .await;
        assert!(sent.is_empty(), "nothing after the grace once stopped");
    }

    #[test]
    fn a_phone_without_a_subscription_is_asked_for_one() {
        let mut push = subscribed();
        assert!(!push.needs_subscription("phone"));
        assert!(push.needs_subscription("other"));
        push.forget("phone", &push.subscriptions["phone"].clone(), 0);
        assert!(
            push.needs_subscription("phone"),
            "its push service dropped it"
        );
    }

    fn listed() -> Vec<DeviceInfo> {
        vec![device("phone", 0)]
    }

    #[tokio::test(start_paused = true)]
    async fn a_gone_subscription_is_dropped_shown_and_refused_until_the_page_makes_a_new_one() {
        let now = 100_000;
        let dead = subscription_json("https://fcm.googleapis.com/fcm/send/abc");
        let mut phone = Push::default();
        ready(&mut phone);
        assert!(phone.subscribe("phone", &dead).unwrap());
        let push = Arc::new(Mutex::new(phone));
        let delivery = push
            .lock()
            .unwrap()
            .plan(&alert("attention", 1), &listed(), now)
            .unwrap();
        let tries = Arc::new(Mutex::new(0));
        let counted = tries.clone();
        run_recorded(&push, delivery, never, move |_| {
            *counted.lock().unwrap() += 1;
            Outcome::Gone
        })
        .await;
        assert_eq!(
            *tries.lock().unwrap(),
            1,
            "a gone subscription is not retried"
        );
        let mut push = push.lock().unwrap();
        assert!(!push.has_subscriptions());
        let trouble = push.troubles(&listed());
        assert_eq!(trouble.len(), 1);
        assert_eq!(trouble[0].kind, "gone");
        assert_eq!(trouble[0].label, "Phone");
        assert_eq!(trouble[0].since_ms, 1_000_000);
        assert!(
            !push.subscribe("phone", &dead).unwrap(),
            "the dead subscription handed over again is refused"
        );
        assert!(!push.has_subscriptions());
        assert!(push
            .subscribe(
                "phone",
                &subscription_json("https://fcm.googleapis.com/fcm/send/fresh")
            )
            .unwrap());
        assert!(push.troubles(&listed()).is_empty(), "a new one clears it");
    }

    #[tokio::test(start_paused = true)]
    async fn alerts_that_fail_every_try_show_since_when_until_one_arrives() {
        let now = 100_000;
        let push = Arc::new(Mutex::new(subscribed()));
        let failing = push
            .lock()
            .unwrap()
            .plan(&alert("attention", 1), &listed(), now)
            .unwrap();
        let sent = run_recorded(&push, failing, never, |_| Outcome::Failed("503".into())).await;
        assert!(sent.is_empty());
        let trouble = push.lock().unwrap().troubles(&listed());
        assert_eq!(trouble.len(), 1);
        assert_eq!(trouble[0].kind, "failing");
        assert_eq!(trouble[0].since_ms, 1_000_000, "since the first failed try");
        assert!(
            push.lock().unwrap().has_subscriptions(),
            "kept: it may recover"
        );

        let next = push
            .lock()
            .unwrap()
            .plan(&alert("finished", 1), &listed(), now + 1)
            .unwrap();
        run_recorded(&push, next, never, |_| Outcome::Delivered).await;
        assert!(push.lock().unwrap().troubles(&listed()).is_empty());
    }

    #[tokio::test(start_paused = true)]
    async fn an_identical_alert_held_back_behind_one_that_then_fails_is_not_lost() {
        let now = 100_000;
        let push = Arc::new(Mutex::new(subscribed()));
        let first = push
            .lock()
            .unwrap()
            .plan(&event("attention", 1, "e1"), &listed(), now)
            .unwrap();
        assert!(
            push.lock()
                .unwrap()
                .plan(&event("attention", 1, "e1"), &listed(), now + 1_000)
                .is_none(),
            "held back while the first is still being sent"
        );
        let tries = Arc::new(Mutex::new(0));
        let counted = tries.clone();
        run_recorded(&push, first, never, move |_| {
            *counted.lock().unwrap() += 1;
            Outcome::Failed("timeout".into())
        })
        .await;
        assert_eq!(
            *tries.lock().unwrap(),
            RETRY_PAUSES.len() + 1,
            "the same event kept being tried"
        );
        assert_eq!(push.lock().unwrap().troubles(&listed())[0].kind, "failing");
        assert!(
            push.lock()
                .unwrap()
                .plan(&event("attention", 1, "e1"), &listed(), now + 2_000)
                .is_some(),
            "the phone that never got it gets the event when it is reported again"
        );
    }

    #[tokio::test(start_paused = true)]
    async fn a_farewell_that_fails_leaves_no_trouble_behind() {
        let mut subscriptions = subscribed();
        let farewell = subscriptions
            .farewell(&["phone".to_string()])
            .unwrap()
            .unwrap();
        let push = Arc::new(Mutex::new(subscriptions));
        run_recorded(&push, farewell, never, |_| Outcome::Failed("503".into())).await;
        assert!(push.lock().unwrap().troubles.is_empty());
    }

    #[test]
    fn turning_alerts_off_or_removing_the_phone_clears_its_trouble() {
        let mut push = subscribed();
        push.failing("phone", 5);
        assert_eq!(push.troubles(&listed()).len(), 1);
        push.unsubscribe("phone");
        assert!(push.troubles(&listed()).is_empty());
        push.failing("phone", 5);
        assert!(
            push.troubles(&listed()).is_empty(),
            "no trouble for a phone without a subscription"
        );
    }

    #[test]
    fn a_removed_phone_loses_its_subscription_and_preferences() {
        let mut push = subscribed();
        push.set_prefs("phone", &json!({ "finished": false }))
            .unwrap();
        push.forget_device("phone");
        assert!(!push.has_subscriptions());
        assert!(push.prefs.is_empty());
    }

    #[test]
    fn repeats_wait_and_unknown_kinds_are_ignored() {
        let now = 100_000;
        let away = [device("phone", 0)];
        let mut push = subscribed();
        assert!(push.plan(&event("attention", 1, "x"), &away, now).is_some());
        assert!(push
            .plan(&event("attention", 1, "x"), &away, now + 1_000)
            .is_none());
        assert!(push
            .plan(&event("finished", 1, "y"), &away, now + 1_000)
            .is_some());
        assert!(push
            .plan(&event("attention", 1, "x"), &away, now + REPEAT_MS)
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
        let sent: Value = alert_json(&odd);
        assert!(sent.get("agent").is_none());
    }

    #[test]
    fn long_text_is_clipped() {
        let mut long = alert("finished", 4);
        long.title = "x".repeat(1000);
        let sent: Value = alert_json(&long);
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
        push.forget("phone", &old, 0);
        assert!(push.subscriptions.contains_key("phone"));
        let current = push.subscriptions["phone"].clone();
        push.forget("phone", &current, 0);
        assert!(push.subscriptions.is_empty());
    }
}
