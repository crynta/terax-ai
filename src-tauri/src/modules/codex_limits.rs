//! Codex app-server v2 read results and rolling notification params.

use std::collections::BTreeMap;
use std::sync::Arc;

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

#[derive(Clone, Copy)]
pub(super) struct Window {
    pub used_percent: u8,
    pub duration_mins: Option<i64>,
    pub resets_at_secs: Option<u64>,
    pub observed_at_ms: u64,
}

#[derive(Clone, Copy, Default)]
struct Field<T> {
    at: Option<u64>,
    value: Option<T>,
}

impl<T: Clone> Field<T> {
    fn new(at: u64, value: Option<T>) -> Self {
        Self {
            at: Some(at),
            value,
        }
    }

    fn overlay(&mut self, other: &Self, since: Option<u64>) {
        if other.at > since && other.at >= self.at {
            self.clone_from(other);
        }
    }

    fn invalidate_from<U>(&mut self, other: &Field<U>) {
        if other.at > self.at && other.value.is_none() {
            self.at = other.at;
            self.value = None;
        }
    }
}

#[derive(Clone, Copy, Default)]
struct WindowChanges {
    usage: Field<u8>,
    duration: Field<i64>,
    reset: Field<u64>,
}

impl WindowChanges {
    fn parse(value: Option<&Value>, at: u64) -> Self {
        let Some(value) = value else {
            return Self::default();
        };
        let used = value
            .get("usedPercent")
            .and_then(Value::as_u64)
            .filter(|n| *n <= 100);
        let mut next = Self {
            usage: Field::new(at, used.map(|v| v as u8)),
            ..Self::default()
        };
        let duration = used.and(value.get("windowDurationMins"));
        let reset = used.and(value.get("resetsAt"));
        if used.is_none() || duration.is_some() {
            next.duration = Field::new(at, duration.and_then(Value::as_i64).filter(|n| *n > 0));
        }
        if used.is_none() || reset.is_some() {
            let seconds = reset
                .and_then(Value::as_u64)
                .filter(|n| *n <= 253_402_300_799);
            next.reset = Field::new(at, seconds);
        }
        next
    }

    fn overlay(&mut self, other: &Self, since: Option<u64>) {
        self.usage.overlay(&other.usage, since);
        self.duration.overlay(&other.duration, since);
        self.reset.overlay(&other.reset, since);
        self.reset.invalidate_from(&self.duration);
        self.duration.invalidate_from(&self.reset);
    }

    fn apply(self, mut old: Option<Window>, same_read: bool) -> Option<Window> {
        let Some(at) = self.usage.at else { return old };
        let used_percent = self.usage.value?;
        let mut times = [self.duration.at, self.reset.at, Some(at)];
        times.sort_unstable();
        let mut last = None;
        for time in times.into_iter().flatten() {
            let stamp = Some(time);
            if stamp == last {
                continue;
            }
            last = stamp;
            let duration = self.duration.at == stamp;
            let reset = self.reset.at == stamp;
            let mut next = Window {
                used_percent,
                duration_mins: if duration { self.duration.value } else { None },
                resets_at_secs: if reset { self.reset.value } else { None },
                observed_at_ms: time,
            };
            if let Some(prior) = old {
                let compatible = if same_read {
                    prior.used_percent == used_percent
                } else {
                    prior.observed_at_ms <= time && prior.freshness(time) != Freshness::Expired
                };
                if compatible
                    && agrees(duration, next.duration_mins, prior.duration_mins, same_read)
                    && agrees(reset, next.resets_at_secs, prior.resets_at_secs, same_read)
                {
                    next.duration_mins = next.duration_mins.or(prior.duration_mins);
                    next.resets_at_secs = next.resets_at_secs.or(prior.resets_at_secs);
                }
            }
            old = Some(next);
        }
        old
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

#[derive(Clone, Default)]
struct Changes {
    name: Field<Arc<str>>,
    plan: Field<Arc<str>>,
    primary: WindowChanges,
    secondary: WindowChanges,
}

fn valid_text(text: &str) -> bool {
    !text.trim().is_empty() && !text.chars().any(char::is_control)
}

impl Changes {
    fn parse(raw: &Object, at: u64) -> Self {
        let text = |key: &str| match raw.get(key).and_then(Value::as_str) {
            Some(value) if valid_text(value) => Field::new(at, Some(Arc::<str>::from(value))),
            _ => Field::default(),
        };
        Self {
            name: text("limitName"),
            plan: text("planType"),
            primary: WindowChanges::parse(raw.get("primary"), at),
            secondary: WindowChanges::parse(raw.get("secondary"), at),
        }
    }

    fn overlay(&mut self, other: &Self, since: Option<u64>) {
        self.name.overlay(&other.name, since);
        self.plan.overlay(&other.plan, since);
        self.primary.overlay(&other.primary, since);
        self.secondary.overlay(&other.secondary, since);
    }

    fn latest(&self) -> Option<u64> {
        self.name
            .at
            .max(self.plan.at)
            .max(self.primary.usage.at)
            .max(self.secondary.usage.at)
    }

    fn text_bytes(&self) -> usize {
        self.name.value.as_deref().map_or(0, str::len)
            + self.plan.value.as_deref().map_or(0, str::len)
    }
}

#[derive(Clone, Default)]
pub(super) struct Bucket {
    pub name: Option<Arc<str>>,
    pub plan_type: Option<Arc<str>>,
    pub primary: Option<Window>,
    pub secondary: Option<Window>,
    pub observed_at_ms: u64,
    fields: Changes,
}

impl Bucket {
    fn apply(&mut self, changes: &Changes, same_read: bool) {
        if changes.name.at.is_some() {
            self.name.clone_from(&changes.name.value);
        }
        if changes.plan.at.is_some() {
            self.plan_type.clone_from(&changes.plan.value);
        }
        self.primary = changes.primary.apply(self.primary, same_read);
        self.secondary = changes.secondary.apply(self.secondary, same_read);
        self.observed_at_ms = self
            .observed_at_ms
            .max(changes.latest().unwrap_or_default());
    }

    fn read(&mut self, raw: &Object, at: u64) {
        let fields = Changes::parse(raw, at);
        self.observed_at_ms = at;
        self.fields.overlay(&fields, None);
        self.apply(&fields, true);
    }

    fn replay(&mut self, at: u64, anonymous: Option<&Changes>) {
        let mut changes = Changes::default();
        if let Some(fields) = anonymous {
            changes.overlay(fields, Some(at));
        }
        changes.overlay(&self.fields, Some(at));
        self.apply(&changes, false);
    }
}

#[derive(Clone, Default)]
pub(super) struct Generation(Arc<()>);

#[derive(Default)]
pub(super) struct Limits {
    source: Generation,
    read_at_ms: Option<u64>,
    primary_id: Option<String>,
    legacy: Option<Bucket>,
    by_id: BTreeMap<String, Bucket>,
    anonymous: Changes,
    text_bytes: usize,
}

impl Limits {
    /// Rotate on every provider or account change, before dispatching reads.
    pub fn new_source(&mut self) -> Generation {
        *self = Self::default();
        self.source.clone()
    }

    pub fn primary(&self) -> Option<&Bucket> {
        self.get(self.primary_id.as_deref())
    }

    pub fn buckets(&self) -> &BTreeMap<String, Bucket> {
        &self.by_id
    }

    fn unambiguous_primary(&self) -> bool {
        self.by_id.is_empty() || self.primary_id.is_some() && self.by_id.len() == 1
    }

    fn get(&self, id: Option<&str>) -> Option<&Bucket> {
        match id {
            Some(id) => self.by_id.get(id),
            None => self.legacy.as_ref(),
        }
    }

    pub fn observe(&mut self, source: &Generation, method: &str, at_ms: u64, body: &[u8]) -> bool {
        if !Arc::ptr_eq(&self.source.0, &source.0)
            || self.read_at_ms.is_some_and(|read| at_ms < read)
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
            return self.update(id, Changes::parse(raw, at_ms));
        }

        let mut next = Self {
            source: self.source.clone(),
            read_at_ms: Some(at_ms),
            primary_id: id.clone(),
            legacy: None,
            by_id: BTreeMap::new(),
            anonymous: Changes::default(),
            text_bytes: id.as_deref().map_or(0, str::len),
        };
        let primary = match id {
            Some(key) => next.by_id.entry(key).or_default(),
            None => next.legacy.get_or_insert_default(),
        };
        primary.read(raw, at_ms);
        for (key, raw) in payload.rate_limits_by_limit_id.unwrap_or_default() {
            let id = raw.get("limitId").filter(|v| !v.is_null());
            if !valid_text(&key) || id.is_some_and(|id| id.as_str() != Some(key.as_str())) {
                return false;
            }
            next.by_id.entry(key).or_default().read(&raw, at_ms);
        }
        if next.unambiguous_primary()
            && (self.primary_id.is_none() || self.primary_id == next.primary_id)
        {
            next.anonymous.overlay(&self.anonymous, Some(at_ms));
        }
        for (key, old) in &self.by_id {
            let observed = old.fields.latest();
            if observed > Some(at_ms) {
                if next.primary_id.as_ref() != Some(key) && observed <= next.anonymous.latest() {
                    next.anonymous = Changes::default();
                }
                next.by_id
                    .entry(key.clone())
                    .or_default()
                    .fields
                    .overlay(&old.fields, Some(at_ms));
            }
        }
        next.text_bytes += next.anonymous.text_bytes();
        for (key, bucket) in &mut next.by_id {
            let primary = next.primary_id.as_ref() == Some(key);
            bucket.replay(at_ms, primary.then_some(&next.anonymous));
            next.text_bytes += key.len() + bucket.fields.text_bytes();
        }
        if let Some(legacy) = &mut next.legacy {
            legacy.replay(at_ms, Some(&next.anonymous));
            next.text_bytes += legacy.fields.text_bytes();
        }
        if next.text_bytes > MAX_PAYLOAD_BYTES {
            return false;
        }
        *self = next;
        true
    }

    fn update(&mut self, id: Option<String>, patch: Changes) -> bool {
        let Some(at) = patch.latest() else {
            return false;
        };
        let anonymous = id.is_none();
        if anonymous && !self.unambiguous_primary() {
            return false;
        }
        let id = id.or_else(|| self.primary_id.clone());
        let old = self.get(id.as_deref());
        if old.is_some_and(|bucket| bucket.observed_at_ms > at) {
            return false;
        }

        let mut bucket = old.cloned().unwrap_or_default();
        let mut pending = self.anonymous.clone();
        let mut bytes = self.text_bytes - pending.text_bytes() - bucket.fields.text_bytes();
        if old.is_none() {
            bytes += id.as_deref().map_or(0, str::len);
        }
        if anonymous {
            pending.overlay(&patch, None);
        } else {
            bucket.fields.overlay(&patch, None);
        }
        bytes += pending.text_bytes() + bucket.fields.text_bytes();
        if bytes > MAX_PAYLOAD_BYTES {
            return false;
        }
        bucket.apply(&patch, false);
        self.text_bytes = bytes;
        self.anonymous = pending;
        if let Some(key) = id {
            self.by_id.insert(key, bucket);
        } else {
            self.legacy = Some(bucket);
        }
        true
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    const NOW: u64 = 1_730_947_200_000;

    fn feed(limits: &mut Limits, method: &str, at_ms: u64, body: &Value) -> bool {
        let source = limits.source.clone();
        limits.observe(&source, method, at_ms, &serde_json::to_vec(body).unwrap())
    }

    fn read(body: &Value) -> Limits {
        let mut limits = Limits::default();
        assert!(feed(&mut limits, READ, NOW, body));
        limits
    }

    #[test]
    fn a_sparse_percentage_preserves_a_known_duration_without_inventing_a_reset() {
        let body = |primary| json!({"rateLimits": {"limitId": "a", "primary": primary}});
        let result = body(json!({"usedPercent": 10, "windowDurationMins": 15}));
        let patch = body(json!({"usedPercent": 20}));
        for delayed in [false, true] {
            let mut limits = Limits::default();
            if !delayed {
                assert!(feed(&mut limits, READ, 1000, &result));
            }
            assert!(feed(&mut limits, UPDATED, 2000, &patch));
            if delayed {
                assert!(feed(&mut limits, READ, 1000, &result));
            }
            let primary = limits.primary().unwrap().primary.unwrap();
            assert_eq!(primary.used_percent, 20);
            assert_eq!(primary.duration_mins, Some(15));
            assert_eq!(primary.freshness(2000), Freshness::Unknown);
        }
    }

    #[test]
    fn delayed_reads_respect_intermediate_window_changes() {
        let body = |primary| json!({"rateLimits": {"limitId": "a", "primary": primary}});
        let result = body(json!({"usedPercent": 10, "windowDurationMins": 15, "resetsAt": 10}));
        for (change, restore, expected) in [
            (
                json!({"usedPercent": 20, "windowDurationMins": 30}),
                json!({"usedPercent": 21, "windowDurationMins": 15}),
                (Some(15), None),
            ),
            (
                json!({"usedPercent": 20, "resetsAt": 20}),
                json!({"usedPercent": 21, "resetsAt": 10}),
                (None, Some(10)),
            ),
        ] {
            for delayed in [false, true] {
                let mut limits = Limits::default();
                if !delayed {
                    assert!(feed(&mut limits, READ, 1000, &result));
                }
                assert!(feed(&mut limits, UPDATED, 2000, &body(change.clone())));
                assert!(feed(&mut limits, UPDATED, 3000, &body(restore.clone())));
                if delayed {
                    assert!(feed(&mut limits, READ, 1000, &result));
                }
                let primary = limits.primary().unwrap().primary.unwrap();
                assert_eq!((primary.duration_mins, primary.resets_at_secs), expected);
                assert_eq!((primary.used_percent, primary.observed_at_ms), (21, 3000));
            }
        }
    }

    #[test]
    fn rolling_updates_match_chronological_delivery_at_every_read_position() {
        let body = |primary| json!({"rateLimits": {"limitId": "a", "primary": primary}});
        let result = body(json!({"usedPercent": 1, "windowDurationMins": 15, "resetsAt": 10}));
        let events = [
            Value::Null,
            json!({"usedPercent": 2}),
            json!({"usedPercent": 3, "resetsAt": 10}),
            json!({"usedPercent": 4, "resetsAt": 20}),
            json!({"usedPercent": 5, "windowDurationMins": 15}),
            json!({"usedPercent": 6, "windowDurationMins": 30}),
            json!({"usedPercent": 7, "resetsAt": null}),
            json!({"usedPercent": 8, "windowDurationMins": null}),
        ]
        .map(body);
        for first in &events {
            for second in &events {
                for third in &events {
                    let run = |position| {
                        let mut limits = Limits::default();
                        for (i, event) in [first, second, third].into_iter().enumerate() {
                            if position == i {
                                assert!(feed(&mut limits, READ, 1000, &result));
                            }
                            assert!(feed(&mut limits, UPDATED, 2000 + i as u64, event));
                        }
                        if position == 3 {
                            assert!(feed(&mut limits, READ, 1000, &result));
                        }
                        limits.primary().unwrap().primary.map(|window| {
                            (
                                window.used_percent,
                                window.duration_mins,
                                window.resets_at_secs,
                                window.observed_at_ms,
                            )
                        })
                    };
                    let expected = run(0);
                    for position in 1..=3 {
                        assert_eq!(run(position), expected);
                    }
                }
            }
        }
    }

    #[test]
    fn restoring_a_cleared_duration_does_not_restore_the_previous_reset() {
        let body = |primary| json!({"rateLimits": {"limitId": "a", "primary": primary}});
        let result = body(json!({"usedPercent": 10, "windowDurationMins": 15, "resetsAt": 10}));
        let clear = body(json!({"usedPercent": 20, "windowDurationMins": null}));
        let restore = body(json!({"usedPercent": 21, "windowDurationMins": 15}));
        for delayed in [false, true] {
            let mut limits = Limits::default();
            if !delayed {
                assert!(feed(&mut limits, READ, 1000, &result));
            }
            assert!(feed(&mut limits, UPDATED, 2000, &clear));
            assert!(feed(&mut limits, UPDATED, 3000, &restore));
            if delayed {
                assert!(feed(&mut limits, READ, 1000, &result));
            }
            let primary = limits.primary().unwrap().primary.unwrap();
            assert_eq!(primary.used_percent, 21);
            assert_eq!(primary.duration_mins, Some(15));
            assert_eq!(primary.resets_at_secs, None);
            assert_eq!(primary.freshness(3000), Freshness::Unknown);
        }
    }

    #[test]
    fn a_future_bucket_does_not_make_an_earlier_anonymous_clear_ambiguous() {
        let result = json!({"rateLimits": {"limitId": "a", "primary": {"usedPercent": 10}}});
        let clear = json!({"rateLimits": {"primary": null}});
        let other = json!({"rateLimits": {"limitId": "b", "primary": {"usedPercent": 20}}});
        for delayed in [false, true] {
            let mut limits = read(&json!({"rateLimits": {"limitId": "a"}}));
            if !delayed {
                assert!(feed(&mut limits, READ, NOW + 2, &result));
            }
            assert!(feed(&mut limits, UPDATED, NOW + 3, &clear));
            assert!(feed(&mut limits, UPDATED, NOW + 4, &other));
            if delayed {
                assert!(feed(&mut limits, READ, NOW + 2, &result));
            }
            assert!(limits.primary().unwrap().primary.is_none());
            assert_eq!(limits.buckets()["b"].primary.unwrap().used_percent, 20);
        }
    }

    #[test]
    fn a_delayed_read_can_make_a_previously_unambiguous_update_ambiguous() {
        let mut limits = read(&json!({"rateLimits": {"limitId": "a"}}));
        let update = json!({"rateLimits": {"primary": {"usedPercent": 90}}});
        let result = json!({
            "rateLimits": {"limitId": "a", "primary": {"usedPercent": 10}},
            "rateLimitsByLimitId": {"a": {}, "b": {}}
        });
        assert!(feed(&mut limits, UPDATED, NOW + 3, &update));
        assert!(feed(&mut limits, READ, NOW + 2, &result));
        assert_eq!(limits.primary().unwrap().primary.unwrap().used_percent, 10);
    }

    #[test]
    fn two_sparse_updates_keep_supplied_metadata_when_the_read_arrives_last() {
        let mut limits = Limits::default();
        let body = |primary| json!({"rateLimits": {"limitId": "a", "primary": primary}});
        let duration = body(json!({"usedPercent": 20, "windowDurationMins": 15}));
        let usage = body(json!({"usedPercent": 21}));
        let result = body(json!({"usedPercent": 10, "resetsAt": 10}));
        assert!(feed(&mut limits, UPDATED, 2000, &duration));
        assert!(feed(&mut limits, UPDATED, 3000, &usage));
        assert!(feed(&mut limits, READ, 1000, &result));
        let primary = limits.primary().unwrap().primary.unwrap();
        assert_eq!(primary.used_percent, 21);
        assert_eq!(primary.duration_mins, Some(15));
        assert_eq!(primary.resets_at_secs, Some(10));
    }

    #[test]
    fn a_later_named_window_does_not_replace_an_unnamed_label() {
        let mut limits = Limits::default();
        let label = json!({"rateLimits": {"limitName": "Standard"}});
        let usage = json!({"rateLimits": {"limitId": "a", "primary": {"usedPercent": 20}}});
        let result = json!({"rateLimits": {"limitId": "a"}});
        assert!(feed(&mut limits, UPDATED, 3, &label));
        assert!(feed(&mut limits, UPDATED, 4, &usage));
        assert!(feed(&mut limits, READ, 2, &result));
        let bucket = limits.primary().unwrap();
        assert_eq!(bucket.name.as_deref(), Some("Standard"));
        assert_eq!(bucket.primary.unwrap().used_percent, 20);
    }

    #[test]
    fn matching_null_resets_allow_complementary_duration_in_one_read() {
        let limits = read(&json!({
            "rateLimits": {"limitId": "a", "primary": {
                "usedPercent": 5, "windowDurationMins": 15, "resetsAt": null
            }},
            "rateLimitsByLimitId": {"a": {"primary": {"usedPercent": 5, "resetsAt": null}}}
        }));
        let primary = limits.primary().unwrap().primary.unwrap();
        assert_eq!(primary.duration_mins, Some(15));
        assert_eq!(primary.resets_at_secs, None);
    }

    #[test]
    fn late_reads_fill_untouched_fields_without_reviving_clears() {
        let mut limits = Limits::default();
        let result = json!({"rateLimits": {
            "limitId": "a", "primary": {"usedPercent": 10, "resetsAt": 1730947300},
            "secondary": {"usedPercent": 30}
        }});
        let patch = json!({"rateLimits": {"limitId": "a", "primary": {"usedPercent": 80}}});
        assert!(feed(&mut limits, UPDATED, NOW + 20, &patch));
        assert!(feed(&mut limits, READ, NOW + 10, &result));
        let bucket = limits.primary().unwrap();
        let primary = bucket.primary.unwrap();
        assert_eq!(primary.used_percent, 80);
        assert_eq!(primary.resets_at_secs, Some(1_730_947_300));
        assert_eq!(bucket.secondary.unwrap().used_percent, 30);
        assert_eq!(bucket.secondary.unwrap().observed_at_ms, NOW + 10);

        let patch = json!({"rateLimits": {
            "limitId": "a", "primary": null,
            "secondary": {"usedPercent": 90, "resetsAt": 1730947400}
        }});
        assert!(feed(&mut limits, UPDATED, NOW + 40, &patch));
        assert!(feed(&mut limits, READ, NOW + 30, &result));
        let bucket = limits.primary().unwrap();
        assert!(bucket.primary.is_none());
        let secondary = bucket.secondary.unwrap();
        assert_eq!(secondary.used_percent, 90);
        assert_eq!(secondary.resets_at_secs, Some(1_730_947_400));
    }

    #[test]
    fn an_unnamed_update_cannot_choose_between_buckets_in_either_order() {
        let result = json!({
            "rateLimits": {"limitId": "a", "primary": {"usedPercent": 10}},
            "rateLimitsByLimitId": {"a": {}, "b": {"primary": {"usedPercent": 20}}}
        });
        let patch = json!({"rateLimits": {"primary": {"usedPercent": 90}}});
        let mut limits = read(&result);
        assert!(!feed(&mut limits, UPDATED, NOW + 20, &patch));
        assert_eq!(limits.primary().unwrap().primary.unwrap().used_percent, 10);

        let mut limits = Limits::default();
        assert!(feed(&mut limits, UPDATED, NOW + 20, &patch));
        assert!(feed(&mut limits, READ, NOW + 10, &result));
        assert_eq!(limits.primary().unwrap().primary.unwrap().used_percent, 10);
        assert_eq!(limits.buckets()["b"].primary.unwrap().used_percent, 20);
    }

    #[test]
    fn matching_read_views_complete_a_window_without_a_known_reset() {
        let limits = read(&json!({
            "rateLimits": {"limitId": "a", "primary": {"usedPercent": 5, "windowDurationMins": 15}},
            "rateLimitsByLimitId": {"a": {"primary": {"usedPercent": 5}}}
        }));
        let primary = limits.buckets()["a"].primary.unwrap();
        assert_eq!(primary.duration_mins, Some(15));
        assert_eq!(primary.freshness(NOW), Freshness::Unknown);
    }

    #[test]
    fn legacy_windows_keep_their_units_and_expire_at_the_reset_second() {
        let limits = read(&json!({
            "rateLimits": {
                "primary": {"usedPercent": 0, "windowDurationMins": 15, "resetsAt": 1730947201},
                "secondary": {"usedPercent": 100, "windowDurationMins": 10080}
            }
        }));
        assert!(limits.buckets().is_empty());
        let bucket = limits.primary().unwrap();
        let first = bucket.primary.unwrap();
        let second = bucket.secondary.unwrap();
        assert_eq!((first.used_percent, first.remaining_percent()), (0, 100));
        assert_eq!((second.used_percent, second.remaining_percent()), (100, 0));
        assert_eq!(first.duration_mins, Some(15));
        assert_eq!(second.duration_mins, Some(10080));
        assert_eq!(first.resets_at_secs, Some(1_730_947_201));
        assert_eq!(first.observed_at_ms, NOW);
        assert_eq!(first.freshness(NOW - 1), Freshness::Unknown);
        assert_eq!(first.freshness(NOW + 999), Freshness::Current);
        assert_eq!(first.freshness(NOW + 1000), Freshness::Expired);
        assert_eq!(first.freshness(NOW + 1001), Freshness::Expired);
        assert_eq!(second.freshness(NOW), Freshness::Unknown);
    }

    #[test]
    fn alias_and_bucket_keys_are_distinct_and_sparse_updates_are_local() {
        let mut limits = read(&json!({
            "rateLimits": {"limitId": "codex", "primary": {"usedPercent": 25}},
            "rateLimitsByLimitId": {
                "codex": {
                    "limitId": "codex", "limitName": "Standard", "planType": "plus",
                    "primary": {"usedPercent": 25, "windowDurationMins": 15, "resetsAt": 1730948100},
                    "secondary": {"usedPercent": 60}
                },
                "primary": {"primary": {"usedPercent": 42}}
            }
        }));
        assert_eq!(limits.buckets().len(), 2);
        let body = json!({"rateLimits": {
            "limitId": "codex", "limitName": null, "primary": {"usedPercent": 31},
            "future": {"usedPercent": 98}
        }});
        assert!(feed(&mut limits, UPDATED, NOW + 20, &body));
        let main = limits.primary().unwrap();
        assert!(std::ptr::eq(main, &limits.buckets()["codex"]));
        assert_eq!(main.name.as_deref(), Some("Standard"));
        assert_eq!(main.plan_type.as_deref(), Some("plus"));
        let window = main.primary.unwrap();
        assert_eq!((window.used_percent, window.remaining_percent()), (31, 69));
        assert_eq!(window.duration_mins, Some(15));
        assert_eq!(window.resets_at_secs, Some(1_730_948_100));
        assert_eq!(window.observed_at_ms, NOW + 20);
        assert_eq!(main.secondary.unwrap().observed_at_ms, NOW);
        assert_eq!(limits.buckets()["primary"].observed_at_ms, NOW);
        let body = json!({
            "rateLimits": {"limitId": "codex", "primary": {"usedPercent": 2}}
        });
        assert!(!feed(&mut limits, UPDATED, NOW + 10, &body));
        let body = json!({
            "rateLimits": {"limitId": "primary", "primary": {"usedPercent": 43}}
        });
        assert!(feed(&mut limits, UPDATED, NOW + 10, &body));
        assert_eq!(
            limits.buckets()["primary"].primary.unwrap().used_percent,
            43
        );
        assert_eq!(limits.primary().unwrap().primary.unwrap().used_percent, 31);
    }

    #[test]
    fn late_reads_protect_newer_buckets_and_source_changes_discard_late_messages() {
        let mut limits = Limits::default();
        let old = limits.new_source();
        let body = br#"{"rateLimits":{"limitId":"a","primary":{"usedPercent":80}}}"#;
        assert!(limits.observe(&old, UPDATED, NOW + 20, body));
        let result = json!({
            "rateLimits": {"limitId": "a", "limitName": "Standard", "primary": {"usedPercent": 10}},
            "rateLimitsByLimitId": {"b": {"primary": {"usedPercent": 30}}}
        });
        assert!(feed(&mut limits, READ, NOW + 10, &result));
        assert_eq!(limits.primary().unwrap().primary.unwrap().used_percent, 80);
        assert_eq!(limits.primary().unwrap().name.as_deref(), Some("Standard"));
        assert_eq!(limits.buckets()["b"].primary.unwrap().used_percent, 30);
        assert!(!limits.observe(&old, READ, NOW, body));
        let new = limits.new_source();
        assert!(limits.primary().is_none() && limits.buckets().is_empty());
        for method in [READ, UPDATED] {
            assert!(!limits.observe(&old, method, NOW + 30, body));
        }
        assert!(limits.primary().is_none() && limits.buckets().is_empty());
        assert!(limits.observe(&new, READ, NOW, body));
        assert_eq!(limits.primary().unwrap().observed_at_ms, NOW);
    }

    #[test]
    fn a_legacy_alias_never_claims_a_named_bucket_and_old_updates_cannot_revive_it() {
        let mut limits = read(&json!({
            "rateLimits": {"limitId": null, "primary": {"usedPercent": 7}},
            "rateLimitsByLimitId": {"primary": {"primary": {"usedPercent": 8}}}
        }));
        let patch = json!({"rateLimits": {"limitId": "primary", "primary": {"usedPercent": 9}}});
        assert!(feed(&mut limits, UPDATED, NOW + 1, &patch));
        assert_eq!(limits.primary().unwrap().primary.unwrap().used_percent, 7);
        assert_eq!(limits.buckets().len(), 1);
        let result = json!({"rateLimits": {}, "rateLimitsByLimitId": {}});
        assert!(feed(&mut limits, READ, NOW + 3, &result));
        assert!(!feed(&mut limits, UPDATED, NOW + 2, &patch));
        assert!(limits.buckets().is_empty());
    }

    #[test]
    fn cleared_malformed_and_expired_windows_do_not_inherit_metadata() {
        let result = json!({"rateLimits": {
            "limitId": "codex", "planType": "plus",
            "primary": {"usedPercent": 18, "windowDurationMins": 60, "resetsAt": 1730947201},
            "secondary": {"usedPercent": 12}
        }});
        for (elapsed, primary, reset) in [
            (1, json!({"usedPercent": 20, "resetsAt": null}), None),
            (2, json!({"usedPercent": 20, "resetsAt": NOW}), None),
            (
                3,
                json!({"usedPercent": 20, "windowDurationMins": "60"}),
                None,
            ),
            (
                4,
                json!({"usedPercent": 20, "resetsAt": 1730948200}),
                Some(1_730_948_200),
            ),
            (1000, json!({"usedPercent": 0}), None),
        ] {
            let mut limits = read(&result);
            let patch =
                json!({"rateLimits": {"primary": primary, "secondary": null, "planType": null}});
            assert!(feed(&mut limits, UPDATED, NOW + elapsed, &patch));
            let bucket = limits.primary().unwrap();
            assert_eq!(bucket.plan_type.as_deref(), Some("plus"));
            assert!(bucket.secondary.is_none());
            let window = bucket.primary.unwrap();
            assert_eq!((window.duration_mins, window.resets_at_secs), (None, reset));
        }
    }

    #[test]
    fn repeated_updates_share_the_read_budget_and_overflow_is_atomic() {
        let mut limits = Limits::default();
        let name = "x".repeat(MAX_PAYLOAD_BYTES / 2);
        let patch = |id| json!({"rateLimits": {"limitId": id, "limitName": name}});
        assert!(feed(&mut limits, UPDATED, NOW, &patch("a")));
        assert!(feed(&mut limits, UPDATED, NOW + 1, &patch("a")));
        assert!(!feed(&mut limits, UPDATED, NOW + 2, &patch("b")));
        assert_eq!(limits.buckets().len(), 1);
        assert_eq!(limits.buckets()["a"].observed_at_ms, NOW + 1);
    }

    #[test]
    fn missing_or_malformed_fields_do_not_become_zero_or_invent_units() {
        for used in json!([-1, 101, 1.5, "0", null, true]).as_array().unwrap() {
            let mut limits = read(&json!({
                "rateLimitsByLimitId": null,
                "rateLimits": {
                    "primary": {"usedPercent": 5},
                    "secondary": {"usedPercent": 8, "windowDurationMins": -1, "resetsAt": NOW},
                    "individualLimit": {"remainingPercent": 75},
                    "credits": {"balance": "42"}, "future": [1, 2]
                },
                "rateLimitResetCredits": {"availableCount": 2}, "future": true
            }));
            let patch = json!({"rateLimits": {"primary": {"usedPercent": used}}});
            assert!(feed(&mut limits, UPDATED, NOW + 1, &patch));
            let bucket = limits.primary().unwrap();
            assert!(bucket.primary.is_none());
            let partial = bucket.secondary.unwrap();
            assert_eq!(partial.used_percent, 8);
            assert_eq!(
                (partial.duration_mins, partial.resets_at_secs),
                (None, None)
            );
        }
        let limits = read(&json!({"rateLimits": {"primary": {"remainingPercent": 5}}}));
        let empty = limits.primary().unwrap();
        assert!(empty.primary.is_none() && empty.secondary.is_none());
    }

    #[test]
    fn only_documented_bodies_within_the_existing_byte_limit_are_accepted() {
        let mut limits = Limits::default();
        let source = limits.new_source();
        let mut body = br#"{"rateLimits":{"primary":{"usedPercent":23}}}"#.to_vec();
        for method in [
            "account/usage/read",
            "account/rateLimitResetCredit/consume",
            "other",
        ] {
            assert!(!limits.observe(&source, method, NOW, &body));
        }
        for bad in [
            "{",
            "{}",
            "[]",
            "[{}]",
            r#"{"rateLimits":null}"#,
            r#"{"rateLimits":[]}"#,
            r#"{"rateLimits":{"limitId":false}}"#,
            r#"{"rateLimits":{},"rateLimitsByLimitId":{"a":{"limitId":"b"}}}"#,
            r#"{"rateLimits":{},"rateLimitsByLimitId":{"":{}}}"#,
            r#"{"result":{"rateLimits":{}}}"#,
        ] {
            assert!(!limits.observe(&source, READ, NOW, bad.as_bytes()));
        }
        body.resize(MAX_PAYLOAD_BYTES, b' ');
        assert!(limits.observe(&source, READ, NOW, &body));
        body.push(b' ');
        assert!(!limits.observe(&source, UPDATED, NOW + 1, &body));
        assert_eq!(limits.primary().unwrap().observed_at_ms, NOW);
    }
}
