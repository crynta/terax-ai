//! Request ids the phone page puts on state-changing requests, so a send the
//! page retried after a timeout runs once. Per phone, a bounded map of recent
//! ids: one still running answers "still sending", one that succeeded answers
//! with its stored result, one that failed is forgotten so a retry runs. Pure
//! state: callers pass the time.
//!
//! The bound the page relies on: an id is remembered for `KEEP_MS` after its
//! last change and through the next `MAX_PER_DEVICE - 1` ids of that phone
//! (the oldest finished id goes first, a running one never). The page stops
//! reusing an id well inside both (`RETRY_ID_MAX_AGE_MS`, `RETRY_ID_MAX_LATER`
//! in `page/app.js`), so a retry it sends is always recognised.

use std::collections::HashMap;

use serde_json::Value;

pub const MAX_PER_DEVICE: usize = 1024;
pub const KEEP_MS: u64 = 24 * 60 * 60 * 1000;
/// A result larger than this is not kept; a retry of its id is answered with
/// `null` instead, which says it ran without repeating what it returned.
const MAX_KEPT_RESULT: usize = 256;
/// Methods that change something on the Mac. Others ignore a request id.
pub const DEDUPED: &[&str] = &[
    "send",
    "key",
    "scroll",
    "open",
    "close",
    "decide",
    "mac.action",
];

#[derive(Clone, Debug, PartialEq)]
enum State {
    Running,
    Done(Value),
    /// The window never answered: it may or may not have run.
    Unconfirmed,
}

struct Entry {
    method: &'static str,
    state: State,
    at_ms: u64,
    /// The order ids arrived in; the oldest finished one is evicted first.
    seq: u64,
}

#[derive(Debug, PartialEq)]
pub enum Begin {
    /// New id: run the request, then `finish` it.
    Run,
    /// The same id is still running: answer without running it again.
    Running,
    /// It ran and succeeded: answer with this result again.
    Done(Value),
    /// Terax could not learn whether it ran.
    Unconfirmed,
    /// The id came back with another method; refused.
    Mismatch,
}

#[derive(Default)]
struct Ids {
    entries: HashMap<String, Entry>,
    next_seq: u64,
}

#[derive(Default)]
pub struct Dedupe {
    devices: HashMap<String, Ids>,
}

fn kept(result: &Value) -> Value {
    if serde_json::to_vec(result).map_or(true, |bytes| bytes.len() > MAX_KEPT_RESULT) {
        Value::Null
    } else {
        result.clone()
    }
}

impl Dedupe {
    pub fn begin(&mut self, device: &str, id: &str, method: &str, now: u64) -> Begin {
        let Some(method) = DEDUPED.iter().copied().find(|known| *known == method) else {
            return Begin::Mismatch;
        };
        let ids = self.devices.entry(device.to_string()).or_default();
        ids.entries
            .retain(|_, entry| now.saturating_sub(entry.at_ms) < KEEP_MS);
        if let Some(entry) = ids.entries.get(id) {
            if entry.method != method {
                return Begin::Mismatch;
            }
            return match &entry.state {
                State::Running => Begin::Running,
                State::Done(result) => Begin::Done(result.clone()),
                State::Unconfirmed => Begin::Unconfirmed,
            };
        }
        while ids.entries.len() >= MAX_PER_DEVICE {
            let oldest = ids
                .entries
                .iter()
                .min_by_key(|(_, entry)| (entry.state == State::Running, entry.seq))
                .map(|(id, _)| id.clone());
            match oldest {
                Some(oldest) => ids.entries.remove(&oldest),
                None => break,
            };
        }
        let seq = ids.next_seq;
        ids.next_seq += 1;
        ids.entries.insert(
            id.to_string(),
            Entry {
                method,
                state: State::Running,
                at_ms: now,
                seq,
            },
        );
        Begin::Run
    }

    /// A success is kept for retries; a failure is forgotten so a retry runs.
    pub fn finish(&mut self, device: &str, id: &str, result: Option<&Value>, now: u64) {
        let Some(ids) = self.devices.get_mut(device) else {
            return;
        };
        match result {
            Some(result) => {
                if let Some(entry) = ids.entries.get_mut(id) {
                    entry.state = State::Done(kept(result));
                    entry.at_ms = now;
                }
            }
            None => {
                ids.entries.remove(id);
            }
        }
    }

    /// No answer came at all; a retry of this id is refused rather than risk
    /// running it twice.
    pub fn unconfirmed(&mut self, device: &str, id: &str, now: u64) {
        if let Some(entry) = self
            .devices
            .get_mut(device)
            .and_then(|ids| ids.entries.get_mut(id))
        {
            entry.state = State::Unconfirmed;
            entry.at_ms = now;
        }
    }

    pub fn forget_device(&mut self, device: &str) {
        self.devices.remove(device);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    const ID: &str = "0123456789abcdef0123456789abcdef";

    #[test]
    fn a_running_request_is_not_run_again() {
        let mut dedupe = Dedupe::default();
        assert_eq!(dedupe.begin("phone", ID, "send", 0), Begin::Run);
        assert_eq!(dedupe.begin("phone", ID, "send", 10), Begin::Running);
        assert_eq!(
            dedupe.begin("other", ID, "send", 10),
            Begin::Run,
            "ids are per phone"
        );
    }

    #[test]
    fn a_completed_request_answers_with_its_result() {
        let mut dedupe = Dedupe::default();
        dedupe.begin("phone", ID, "open", 0);
        dedupe.finish("phone", ID, Some(&json!({ "leaf": 4 })), 100);
        assert_eq!(
            dedupe.begin("phone", ID, "open", 200),
            Begin::Done(json!({ "leaf": 4 }))
        );
        assert_eq!(dedupe.begin("phone", ID, "send", 200), Begin::Mismatch);
        assert_eq!(
            dedupe.begin("phone", ID, "open", 100 + KEEP_MS),
            Begin::Run,
            "kept for a few minutes"
        );
    }

    #[test]
    fn a_failed_request_is_forgotten_so_a_retry_runs() {
        let mut dedupe = Dedupe::default();
        dedupe.begin("phone", ID, "send", 0);
        dedupe.finish("phone", ID, None, 100);
        assert_eq!(dedupe.begin("phone", ID, "send", 200), Begin::Run);
    }

    #[test]
    fn an_unconfirmed_request_is_never_run_again() {
        let mut dedupe = Dedupe::default();
        dedupe.begin("phone", ID, "send", 0);
        dedupe.unconfirmed("phone", ID, 60_000);
        assert_eq!(
            dedupe.begin("phone", ID, "send", 61_000),
            Begin::Unconfirmed
        );
    }

    #[test]
    fn each_phone_keeps_a_bounded_number_and_drops_the_oldest_finished_first() {
        let mut dedupe = Dedupe::default();
        dedupe.begin("phone", ID, "send", 0);
        for n in 0..MAX_PER_DEVICE as u64 {
            let id = format!("{n:032x}");
            dedupe.begin("phone", &id, "key", 1 + n);
            dedupe.finish("phone", &id, Some(&json!(true)), 1 + n);
        }
        assert_eq!(dedupe.devices["phone"].entries.len(), MAX_PER_DEVICE);
        assert_eq!(
            dedupe.begin("phone", ID, "send", 5_000),
            Begin::Running,
            "a running request outlives finished ones"
        );
        assert_eq!(
            dedupe.begin("phone", &format!("{:032x}", 0), "key", 5_000),
            Begin::Run,
            "the oldest finished one went"
        );
        dedupe.forget_device("phone");
        assert!(dedupe.devices.is_empty());
    }

    #[test]
    fn an_id_is_remembered_for_a_day_and_through_the_next_ids() {
        let mut dedupe = Dedupe::default();
        dedupe.begin("phone", ID, "send", 0);
        dedupe.finish("phone", ID, Some(&json!(true)), 10);
        for n in 0..(MAX_PER_DEVICE - 1) as u64 {
            let id = format!("{:032x}", n + 1);
            dedupe.begin("phone", &id, "key", 20 + n);
            dedupe.finish("phone", &id, Some(&json!(true)), 20 + n);
        }
        assert_eq!(
            dedupe.begin("phone", ID, "send", 10 + KEEP_MS - 1),
            Begin::Done(json!(true)),
            "still known a day later, after MAX_PER_DEVICE - 1 newer ids"
        );
        assert_eq!(dedupe.begin("phone", ID, "send", 10 + KEEP_MS), Begin::Run);
    }

    #[test]
    fn a_large_result_is_not_kept_but_the_id_still_answers_done() {
        let mut dedupe = Dedupe::default();
        dedupe.begin("phone", ID, "mac.action", 0);
        let big = json!({ "sessions": "x".repeat(4 * MAX_KEPT_RESULT) });
        dedupe.finish("phone", ID, Some(&big), 1);
        assert_eq!(
            dedupe.begin("phone", ID, "mac.action", 2),
            Begin::Done(Value::Null)
        );
    }
}
