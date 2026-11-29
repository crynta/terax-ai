use std::collections::VecDeque;
use std::sync::Mutex;

use serde_json::{json, Value};
use terax_ai::runtime::{Event, EventSink};
use terax_state::{retained_value_bytes, Change, Entities};

use crate::modules::state_stream::{Document, StateStream};

const MAX_EVENTS: usize = 512;
const MAX_BYTES: usize = 256 * 1024;

pub(crate) fn topic(session: &str) -> String {
    format!("ai:turn:{session}")
}

pub(super) struct SessionSink<'a> {
    stream: &'a StateStream,
    document: &'a Document,
    topic: String,
    turn: &'a str,
    history: Mutex<History>,
}

#[derive(Default)]
struct History {
    events: VecDeque<(u64, usize)>,
    bytes: usize,
    next: u64,
}

impl<'a> SessionSink<'a> {
    pub(super) fn new(
        stream: &'a StateStream,
        document: &'a Document,
        session: &str,
        turn: &'a str,
    ) -> Result<Self, &'static str> {
        let topic = topic(session);
        stream.begin_ai_turn(
            document,
            &topic,
            Change::Replace(json!({"cursor": cursor(turn, 0, 0)})),
        )?;
        Ok(SessionSink {
            stream,
            document,
            topic,
            turn,
            history: Mutex::default(),
        })
    }
}

impl EventSink for SessionSink<'_> {
    fn publish(&self, event: Event<'_>) {
        let payload = serde_json::to_value(event).ok().and_then(|value| {
            let bytes = retained_value_bytes(&value);
            (bytes <= MAX_BYTES).then_some((value, bytes))
        });
        let mut history = self.history.lock().unwrap();
        let change = history.record(payload, self.turn);
        self.stream
            .publish_ai_turn(self.document, &self.topic, change);
    }
}

impl Drop for SessionSink<'_> {
    fn drop(&mut self) {
        self.stream.finish_ai_turn(self.document, &self.topic);
    }
}

impl History {
    fn record(&mut self, payload: Option<(Value, usize)>, turn: &str) -> Change {
        let sequence = self.next;
        self.next += 1;
        let mut edits = Entities::default();
        if let Some((event, bytes)) = payload {
            edits.upsert.insert(sequence_key(sequence), event);
            self.events.push_back((sequence, bytes));
            self.bytes += bytes;
        }
        // Drop the prefix through an oversized or unserializable event. The
        // retained range stays contiguous, so a lagging reader can load the journal.
        let gap = edits.upsert.is_empty();
        while gap || self.events.len() > MAX_EVENTS || self.bytes > MAX_BYTES {
            let Some((sequence, bytes)) = self.events.pop_front() else {
                break;
            };
            edits.remove.insert(sequence_key(sequence));
            self.bytes -= bytes;
        }
        let first = self
            .events
            .front()
            .map_or(self.next, |(sequence, _)| *sequence);
        edits
            .upsert
            .insert("cursor".into(), cursor(turn, first, self.next));
        Change::Entities(edits)
    }
}

// Padding preserves chronological key order in both deltas and snapshots.
fn sequence_key(sequence: u64) -> String {
    format!("{sequence:020}")
}

fn cursor(turn: &str, first: u64, next: u64) -> Value {
    json!({"turnId": turn, "firstSequence": first, "nextSequence": next})
}

#[cfg(test)]
#[path = "tests/turn_events.rs"]
mod tests;
