//! Codex app-server v2 read results and rolling notification params.

use std::collections::{BTreeMap, VecDeque};
use std::sync::{Arc, Weak};

use serde::Deserialize;
use serde_json::{Map, Value};
use terax_control_protocol::hook::MAX_PAYLOAD_BYTES;

const READ: &str = "account/rateLimits/read";
const UPDATED: &str = "account/rateLimits/updated";

type Object = Map<String, Value>;

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct Payload {
    rate_limits: Object,
    rate_limits_by_limit_id: Option<BTreeMap<String, Object>>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Freshness {
    Unknown,
    Current,
    Expired,
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) struct Window {
    pub used_percent: u8,
    pub duration_mins: Option<i64>,
    pub resets_at_secs: Option<u64>,
    pub observed_at_ms: u64,
}

#[derive(Clone, Copy)]
enum WindowChange {
    Absent,
    Clear,
    Report {
        window: Window,
        duration_supplied: bool,
        reset_supplied: bool,
    },
}

impl WindowChange {
    fn parse(value: Option<&Value>, at: u64) -> Self {
        let Some(value) = value else {
            return Self::Absent;
        };
        let Some(used) = value
            .get("usedPercent")
            .and_then(Value::as_u64)
            .filter(|n| *n <= 100)
        else {
            return Self::Clear;
        };
        let duration = value.get("windowDurationMins");
        let reset = value.get("resetsAt");
        Self::Report {
            window: Window {
                used_percent: used as u8,
                duration_mins: duration.and_then(Value::as_i64).filter(|n| *n > 0),
                resets_at_secs: reset
                    .and_then(Value::as_u64)
                    .filter(|n| *n <= 253_402_300_799),
                observed_at_ms: at,
            },
            duration_supplied: duration.is_some(),
            reset_supplied: reset.is_some(),
        }
    }

    fn apply(self, old: Option<Window>, same_read: bool) -> Option<Window> {
        let (mut window, duration, reset) = match self {
            Self::Absent => return old,
            Self::Clear => return None,
            Self::Report {
                window,
                duration_supplied,
                reset_supplied,
            } => (window, duration_supplied, reset_supplied),
        };
        let Some(prior) = old else {
            return Some(window);
        };
        let compatible = if same_read {
            prior.used_percent == window.used_percent
        } else {
            prior.observed_at_ms <= window.observed_at_ms
                && prior.freshness(window.observed_at_ms) != Freshness::Expired
        };
        if compatible
            && agrees(
                duration,
                window.duration_mins,
                prior.duration_mins,
                same_read,
            )
            && agrees(
                reset,
                window.resets_at_secs,
                prior.resets_at_secs,
                same_read,
            )
        {
            window.duration_mins = window.duration_mins.or(prior.duration_mins);
            window.resets_at_secs = window.resets_at_secs.or(prior.resets_at_secs);
        }
        Some(window)
    }
}

fn agrees<T: Eq>(present: bool, value: Option<T>, old: Option<T>, same_read: bool) -> bool {
    match value {
        Some(value) => old.is_none_or(|old| old == value),
        None => !present || same_read && old.is_none(),
    }
}

impl Window {
    pub fn remaining_percent(self) -> u8 {
        100 - self.used_percent
    }

    pub fn freshness(self, now_ms: u64) -> Freshness {
        match self.resets_at_secs {
            None => Freshness::Unknown,
            Some(_) if now_ms < self.observed_at_ms => Freshness::Unknown,
            Some(reset) if now_ms / 1000 >= reset => Freshness::Expired,
            Some(_) => Freshness::Current,
        }
    }
}

#[derive(Clone)]
struct Changes {
    at: u64,
    name: Option<Arc<str>>,
    plan: Option<Arc<str>>,
    primary: WindowChange,
    secondary: WindowChange,
}

fn valid_text(text: &str) -> bool {
    !text.trim().is_empty() && !text.chars().any(char::is_control)
}

impl Changes {
    fn parse(raw: &Object, at: u64) -> Self {
        let text = |key: &str| {
            raw.get(key)
                .and_then(Value::as_str)
                .filter(|s| valid_text(s))
                .map(Arc::<str>::from)
        };
        Self {
            at,
            name: text("limitName"),
            plan: text("planType"),
            primary: WindowChange::parse(raw.get("primary"), at),
            secondary: WindowChange::parse(raw.get("secondary"), at),
        }
    }

    fn is_empty(&self) -> bool {
        self.name.is_none()
            && self.plan.is_none()
            && matches!(self.primary, WindowChange::Absent)
            && matches!(self.secondary, WindowChange::Absent)
    }
}

#[derive(Clone)]
enum Target {
    Named(String),
    Primary(Option<String>),
    Unassigned,
}

#[derive(Clone)]
struct Update {
    target: Target,
    changes: Changes,
}

impl Update {
    fn id(&self) -> Option<&String> {
        match &self.target {
            Target::Named(id) => Some(id),
            Target::Primary(id) => id.as_ref(),
            Target::Unassigned => None,
        }
    }

    fn bytes(&self) -> usize {
        std::mem::size_of::<Self>()
            + self.id().map_or(0, String::len)
            + self.changes.name.as_deref().map_or(0, str::len)
            + self.changes.plan.as_deref().map_or(0, str::len)
    }
}

#[derive(Clone, Default, PartialEq, Eq)]
pub(super) struct Bucket {
    pub name: Option<Arc<str>>,
    pub plan_type: Option<Arc<str>>,
    pub primary: Option<Window>,
    pub secondary: Option<Window>,
    pub observed_at_ms: u64,
}

impl Bucket {
    fn apply(&mut self, changes: &Changes, same_read: bool) {
        if changes.name.is_some() {
            self.name.clone_from(&changes.name);
        }
        if changes.plan.is_some() {
            self.plan_type.clone_from(&changes.plan);
        }
        self.primary = changes.primary.apply(self.primary, same_read);
        self.secondary = changes.secondary.apply(self.secondary, same_read);
        self.observed_at_ms = changes.at;
    }

    fn text_bytes(&self) -> usize {
        self.name.as_deref().map_or(0, str::len) + self.plan_type.as_deref().map_or(0, str::len)
    }
}

#[derive(Clone, Default)]
pub(super) struct Generation(Arc<()>);

pub(super) struct ReadStart {
    base: Weak<Snapshot>,
    at_ms: u64,
    prior_at_ms: usize,
}

#[derive(Clone, Default, PartialEq, Eq)]
struct Snapshot {
    primary_id: Option<String>,
    legacy: Option<Bucket>,
    by_id: BTreeMap<String, Bucket>,
    text_bytes: usize,
}

impl Snapshot {
    fn unambiguous_primary(&self) -> bool {
        self.by_id.is_empty() || self.primary_id.is_some() && self.by_id.len() == 1
    }

    fn get(&self, id: Option<&str>) -> Option<&Bucket> {
        match id {
            Some(id) => self.by_id.get(id),
            None => self.legacy.as_ref(),
        }
    }

    fn bind_primary(&self, update: &mut Update, has_snapshot: bool) {
        if has_snapshot && matches!(update.target, Target::Unassigned) && self.unambiguous_primary()
        {
            update.target = Target::Primary(self.primary_id.clone());
        }
    }

    fn resolves(&self, update: &Update) -> bool {
        match &update.target {
            Target::Named(_) => true,
            Target::Primary(id) => self.unambiguous_primary() && *id == self.primary_id,
            Target::Unassigned => false,
        }
    }

    fn apply(&mut self, id: Option<String>, patch: &Changes, same_read: bool) -> bool {
        let old = self.get(id.as_deref());
        let mut bucket = old.cloned().unwrap_or_default();
        let mut bytes = self.text_bytes - bucket.text_bytes();
        if old.is_none() {
            bytes += id.as_deref().map_or(0, str::len);
        }
        bucket.apply(patch, same_read);
        bytes += bucket.text_bytes();
        if bytes > MAX_PAYLOAD_BYTES {
            return false;
        }
        self.text_bytes = bytes;
        if let Some(key) = id {
            self.by_id.insert(key, bucket);
        } else {
            self.legacy = Some(bucket);
        }
        true
    }

    fn replay(&mut self, update: &Update) -> bool {
        !self.resolves(update) || self.apply(update.id().cloned(), &update.changes, false)
    }
}

#[derive(Default)]
pub(super) struct Limits {
    source: Generation,
    read_at_ms: Option<u64>,
    current: Arc<Snapshot>,
    initial: Arc<Snapshot>,
    updates: VecDeque<Update>,
    update_bytes: usize,
    discarded_through: Option<u64>,
}

impl Limits {
    /// Rotate on every provider or account change, before dispatching reads.
    pub fn new_source(&mut self) -> Generation {
        *self = Self::default();
        self.source.clone()
    }

    pub fn primary(&self) -> Option<&Bucket> {
        self.current.get(self.current.primary_id.as_deref())
    }

    pub fn buckets(&self) -> &BTreeMap<String, Bucket> {
        &self.current.by_id
    }

    pub fn start_read(&self, at_ms: u64) -> ReadStart {
        let before = self.updates.partition_point(|u| u.changes.at < at_ms);
        let through = self.updates.partition_point(|u| u.changes.at <= at_ms);
        ReadStart {
            base: Arc::downgrade(&self.initial),
            at_ms,
            prior_at_ms: through - before,
        }
    }

    pub fn finish_read(&mut self, source: &Generation, start: &ReadStart, body: &[u8]) -> bool {
        start.base.ptr_eq(&Arc::downgrade(&self.initial))
            && self.apply_message(source, READ, start.at_ms, start.prior_at_ms, body)
    }

    pub fn observe(&mut self, source: &Generation, method: &str, at_ms: u64, body: &[u8]) -> bool {
        self.apply_message(source, method, at_ms, 0, body)
    }

    fn apply_message(
        &mut self,
        source: &Generation,
        method: &str,
        at_ms: u64,
        prior_at_ms: usize,
        body: &[u8],
    ) -> bool {
        if !Arc::ptr_eq(&self.source.0, &source.0)
            || self.read_at_ms.is_some_and(|read| at_ms < read)
            || self
                .discarded_through
                .is_some_and(|time| at_ms < time || at_ms == time && method == READ)
            || !matches!(method, READ | UPDATED)
            || body.len() > MAX_PAYLOAD_BYTES
            || !body.trim_ascii_start().starts_with(b"{")
        {
            return false;
        }
        let Ok(payload) = serde_json::from_slice::<Payload>(body) else {
            return false;
        };
        let raw = &payload.rate_limits;
        let id = match raw.get("limitId") {
            Some(Value::String(id)) if valid_text(id) => Some(id.clone()),
            Some(Value::Null) | None => None,
            _ => return false,
        };
        if method == UPDATED {
            let update = Update {
                target: id.map_or(Target::Unassigned, Target::Named),
                changes: Changes::parse(raw, at_ms),
            };
            return !update.changes.is_empty() && self.update(update).unwrap_or(false);
        }
        let mut snapshot = Snapshot {
            primary_id: id.clone(),
            text_bytes: id.as_deref().map_or(0, str::len),
            ..Snapshot::default()
        };
        if !snapshot.apply(id, &Changes::parse(raw, at_ms), true) {
            return false;
        }
        for (key, raw) in payload.rate_limits_by_limit_id.unwrap_or_default() {
            let id = raw.get("limitId").filter(|v| !v.is_null());
            if !valid_text(&key) || id.is_some_and(|id| id.as_str() != Some(key.as_str())) {
                return false;
            }
            if !snapshot.apply(Some(key), &Changes::parse(&raw, at_ms), true) {
                return false;
            }
        }
        let initial = Arc::new(snapshot);
        let mut next = Self {
            source: self.source.clone(),
            read_at_ms: Some(at_ms),
            current: initial.clone(),
            initial,
            ..Self::default()
        };
        let before = self.updates.partition_point(|u| u.changes.at < at_ms);
        for update in self.updates.iter().skip(before + prior_at_ms) {
            if next.update(update.clone()).is_none() {
                return false;
            }
        }
        *self = next;
        true
    }

    fn update(&mut self, mut update: Update) -> Option<bool> {
        let index = self
            .updates
            .partition_point(|item| item.changes.at <= update.changes.at);
        let observed = if index == self.updates.len() {
            self.current
                .bind_primary(&mut update, self.read_at_ms.is_some());
            let resolved = self.current.resolves(&update);
            if resolved
                && !Arc::make_mut(&mut self.current).apply(
                    update.id().cloned(),
                    &update.changes,
                    false,
                )
            {
                return None;
            }
            resolved || self.read_at_ms.is_none() && self.current.by_id.len() <= 1
        } else {
            let mut view = self.initial.as_ref().clone();
            if !self.updates.range(..index).all(|item| view.replay(item)) {
                return None;
            }
            // Only buckets known at the observation time can identify this update.
            view.bind_primary(&mut update, self.read_at_ms.is_some());
            if !view.replay(&update) || !self.updates.range(index..).all(|item| view.replay(item)) {
                return None;
            }
            let changed = view != *self.current;
            if changed {
                self.current = Arc::new(view);
            }
            changed
        };
        self.update_bytes += update.bytes();
        self.updates.insert(index, update);
        if self.update_bytes + self.current.text_bytes > MAX_PAYLOAD_BYTES {
            self.discarded_through = self.updates.back().map(|last| last.changes.at);
            self.initial = self.current.clone();
            self.updates.clear();
            self.update_bytes = 0;
        }
        Some(observed)
    }
}

#[cfg(test)]
mod tests;
