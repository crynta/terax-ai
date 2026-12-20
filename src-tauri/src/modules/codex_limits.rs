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

impl Window {
    fn parse(value: Option<&Value>, old: Option<Self>, observed_at_ms: u64) -> Option<Self> {
        let Some(value) = value else { return old };
        let used = value.get("usedPercent")?.as_u64().filter(|n| *n <= 100)?;
        let duration = value.get("windowDurationMins");
        let reset = value.get("resetsAt");
        let mut duration_mins = duration.and_then(Value::as_i64).filter(|n| *n > 0);
        // The last second of year 9999 excludes contemporary millisecond timestamps.
        let mut resets_at_secs = reset
            .and_then(Value::as_u64)
            .filter(|n| *n <= 253_402_300_799);
        if let Some(old) = old.filter(|old| {
            old.freshness(observed_at_ms) == Freshness::Current
                && (reset.is_none() || resets_at_secs == old.resets_at_secs)
                && (duration.is_none()
                    || duration_mins.is_some() && duration_mins == old.duration_mins)
        }) {
            duration_mins = old.duration_mins;
            resets_at_secs = old.resets_at_secs;
        }
        Some(Self {
            used_percent: used as u8,
            duration_mins,
            resets_at_secs,
            observed_at_ms,
        })
    }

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
pub(super) struct Bucket {
    pub name: Option<String>,
    pub plan_type: Option<String>,
    pub primary: Option<Window>,
    pub secondary: Option<Window>,
    pub observed_at_ms: u64,
}

fn valid_text(text: &str) -> bool {
    !text.trim().is_empty() && !text.chars().any(char::is_control)
}

impl Bucket {
    fn parse(raw: &Object, old: Option<&Self>, observed_at_ms: u64) -> Self {
        let text = |key: &str, previous: Option<&String>| match raw.get(key) {
            None | Some(Value::Null) => previous.cloned(),
            Some(value) => value.as_str().filter(|s| valid_text(s)).map(str::to_owned),
        };
        let window = |key: &str, previous| Window::parse(raw.get(key), previous, observed_at_ms);
        Self {
            name: text("limitName", old.and_then(|b| b.name.as_ref())),
            plan_type: text("planType", old.and_then(|b| b.plan_type.as_ref())),
            primary: window("primary", old.and_then(|b| b.primary)),
            secondary: window("secondary", old.and_then(|b| b.secondary)),
            observed_at_ms,
        }
    }

    fn text_bytes(&self) -> usize {
        self.name.as_ref().map_or(0, String::len) + self.plan_type.as_ref().map_or(0, String::len)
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
            let id = id.or_else(|| self.primary_id.clone());
            let old = self.get(id.as_deref());
            let changes_metadata = ["limitName", "planType"].iter().any(|key| {
                raw.get(*key)
                    .and_then(Value::as_str)
                    .is_some_and(valid_text)
            });
            if old.is_some_and(|b| b.observed_at_ms > at_ms)
                || !(raw.contains_key("primary")
                    || raw.contains_key("secondary")
                    || changes_metadata)
            {
                return false;
            }
            let bucket = Bucket::parse(raw, old, at_ms);
            return self.store(id, bucket);
        }

        let mut next = Self {
            source: self.source.clone(),
            read_at_ms: Some(at_ms),
            primary_id: id.clone(),
            text_bytes: id.as_ref().map_or(0, String::len),
            legacy: None,
            by_id: BTreeMap::new(),
        };
        if !next.store(id, Bucket::parse(raw, None, at_ms)) {
            return false;
        }
        for (key, raw) in payload.rate_limits_by_limit_id.unwrap_or_default() {
            let id = raw.get("limitId").filter(|v| !v.is_null());
            if !valid_text(&key) || id.is_some_and(|id| id.as_str() != Some(key.as_str())) {
                return false;
            }
            let bucket = Bucket::parse(&raw, next.by_id.get(&key), at_ms);
            if !next.store(Some(key), bucket) {
                return false;
            }
        }
        // A read may finish after a notification for just one of its buckets.
        let named = self.by_id.iter().map(|(key, b)| (Some(key), b));
        let legacy = self.legacy.iter().map(|b| (None, b));
        for (key, previous) in named.chain(legacy) {
            if previous.observed_at_ms <= at_ms {
                continue;
            }
            let id = key.cloned().or_else(|| next.primary_id.clone());
            let mut newer = previous.clone();
            if let Some(read) = next.get(id.as_deref()) {
                if read.observed_at_ms >= newer.observed_at_ms {
                    continue;
                }
                newer.name = newer.name.or_else(|| read.name.clone());
                newer.plan_type = newer.plan_type.or_else(|| read.plan_type.clone());
            }
            if !next.store(id, newer) {
                return false;
            }
        }
        *self = next;
        true
    }

    // Nonempty IDs charge each new bucket to the same budget as a read.
    fn store(&mut self, id: Option<String>, bucket: Bucket) -> bool {
        let bytes = self.text_bytes + bucket.text_bytes();
        let bytes = match self.get(id.as_deref()) {
            Some(old) => bytes - old.text_bytes(),
            None => bytes + id.as_ref().map_or(0, String::len),
        };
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
