pub mod agents;
pub mod explorer;
pub mod history;
pub mod palette;
pub mod review;
pub mod scm;
pub mod settings;
pub mod settings_store;
pub mod shortcuts;
pub mod themes;
pub mod updater;
pub mod workspace;

use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::future::poll_fn;
use std::mem::size_of;
use std::sync::{Mutex, MutexGuard, PoisonError};
use std::task::{Poll, Waker};

use serde::Serialize;
use serde_json::Value;
use specta::Type;

const MAX_TOPIC_BYTES: usize = 256;
const MAX_SUBSCRIPTIONS: usize = 256;
const MAX_PENDING_TOPICS: usize = 64;
const MAX_PENDING_BYTES: usize = 1024 * 1024;

#[derive(Clone, Debug, PartialEq, Serialize, Type)]
#[serde(tag = "kind", content = "data", rename_all = "snake_case")]
pub enum Change {
    Replace(Value),
    Entities(Entities),
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Type)]
pub struct Entities {
    pub upsert: BTreeMap<String, Value>,
    pub remove: BTreeSet<String>,
}

impl Entities {
    fn apply(self, target: &mut Value) {
        if !target.is_object() {
            *target = Value::Object(Default::default());
        }
        let target = target.as_object_mut().expect("initialized to an object");
        for id in self.remove {
            target.remove(&id);
        }
        target.extend(self.upsert);
    }
}

impl Change {
    fn apply(self, target: &mut Value) {
        match self {
            Self::Replace(value) => *target = value,
            Self::Entities(entities) => entities.apply(target),
        }
    }

    fn retained_bytes(&self) -> usize {
        match self {
            Self::Replace(value) => value_bytes(value),
            Self::Entities(entities) => {
                entities.upsert.iter().map(entry_bytes).sum::<usize>()
                    + entities
                        .remove
                        .iter()
                        .map(|id| ENTRY_OVERHEAD + id.capacity())
                        .sum::<usize>()
            }
        }
    }
}

// A small object can allocate a whole B-tree node for one entry.
const ENTRY_OVERHEAD: usize = 1024;
const PENDING_TOPIC_OVERHEAD: usize = 128;

fn entry_bytes((key, value): (&String, &Value)) -> usize {
    ENTRY_OVERHEAD + key.capacity() + value_bytes(value)
}

fn value_bytes(value: &Value) -> usize {
    match value {
        Value::String(text) => text.capacity(),
        Value::Array(items) => {
            items.capacity() * size_of::<Value>() + items.iter().map(value_bytes).sum::<usize>()
        }
        Value::Object(items) => items.iter().map(entry_bytes).sum(),
        _ => 0,
    }
}

enum PendingChange {
    Replace(Value),
    Entries {
        entries: PendingEntries,
        replace: bool,
    },
}

#[derive(Default)]
struct PendingEntries {
    upsert: BTreeMap<String, (Value, usize)>,
    remove: BTreeSet<String>,
    bytes: usize,
}

impl PendingEntries {
    fn new(upsert: impl IntoIterator<Item = (String, Value)>, remove: BTreeSet<String>) -> Self {
        let mut bytes = remove.iter().map(|id| ENTRY_OVERHEAD + id.capacity()).sum();
        let upsert = upsert
            .into_iter()
            .map(|(id, value)| {
                let cost = entry_bytes((&id, &value));
                bytes += cost;
                (id, (value, cost))
            })
            .collect();
        Self {
            upsert,
            remove,
            bytes,
        }
    }

    fn merge(&mut self, next: Entities, replace: bool) {
        for id in next.remove {
            if let Some((_, cost)) = self.upsert.remove(&id) {
                self.bytes -= cost;
            }
            let cost = ENTRY_OVERHEAD + id.capacity();
            if !replace && self.remove.insert(id) {
                self.bytes += cost;
            }
        }
        for (id, value) in next.upsert {
            if let Some(id) = self.remove.take(&id) {
                self.bytes -= ENTRY_OVERHEAD + id.capacity();
            }
            let cost = entry_bytes((&id, &value));
            if let Some((_, old_cost)) = self.upsert.insert(id, (value, cost)) {
                self.bytes -= old_cost;
            }
            self.bytes += cost;
        }
    }
}

impl PendingChange {
    fn new(change: Change) -> Self {
        match change {
            Change::Replace(Value::Object(object)) => Self::Entries {
                entries: PendingEntries::new(object, BTreeSet::new()),
                replace: true,
            },
            Change::Replace(value) => Self::Replace(value),
            Change::Entities(Entities { upsert, remove }) => Self::Entries {
                entries: PendingEntries::new(upsert, remove),
                replace: false,
            },
        }
    }

    fn merge(&mut self, next: Change) {
        match (self, next) {
            (old, replace @ Change::Replace(_)) => *old = Self::new(replace),
            (Self::Entries { entries, replace }, Change::Entities(next)) => {
                entries.merge(next, *replace);
            }
            (old, Change::Entities(next)) => {
                let mut entries = PendingEntries::default();
                entries.merge(next, true);
                *old = Self::Entries {
                    entries,
                    replace: true,
                };
            }
        }
    }

    fn retained_bytes(&self) -> usize {
        match self {
            Self::Replace(value) => value_bytes(value),
            Self::Entries { entries, .. } => entries.bytes,
        }
    }

    fn into_change(self) -> Change {
        match self {
            Self::Replace(value) => Change::Replace(value),
            Self::Entries { entries, replace } => {
                let upsert = entries
                    .upsert
                    .into_iter()
                    .map(|(id, (value, _))| (id, value));
                if replace {
                    Change::Replace(Value::Object(upsert.collect()))
                } else {
                    Change::Entities(Entities {
                        upsert: upsert.collect(),
                        remove: entries.remove,
                    })
                }
            }
        }
    }
}

#[derive(Debug, PartialEq, Serialize, Type)]
pub struct Frame {
    pub topic: String,
    pub rev: u64,
    #[serde(flatten)]
    pub change: Change,
}

#[derive(Debug, PartialEq, Serialize, Type)]
pub struct Response {
    pub rev: u64,
    pub snapshot: bool,
    pub frames: Vec<Frame>,
}

#[derive(Default)]
pub struct StateHub {
    inner: Mutex<Inner>,
}

#[derive(Default)]
struct Inner {
    topics: HashMap<String, Value>,
    private_topics: HashMap<String, HashMap<String, Value>>,
    windows: HashMap<String, Window>,
    generation: u64,
}

struct Window {
    generation: u64,
    rev: u64,
    topics: BTreeSet<String>,
    snapshot: bool,
    pending: Vec<(String, PendingChange, usize)>,
    pending_bytes: usize,
    polling: bool,
    waker: Option<Waker>,
}

impl Window {
    fn invalidate(&mut self) {
        self.snapshot = true;
        self.pending.clear();
        self.pending_bytes = 0;
    }

    fn queue(&mut self, topic: &str, change: &Change) {
        if self.snapshot {
            return;
        }
        let change_bytes = change.retained_bytes();
        if change_bytes > MAX_PENDING_BYTES {
            self.invalidate();
            return;
        }
        if let Some((_, pending, bytes)) = self.pending.iter_mut().find(|item| item.0 == topic) {
            self.pending_bytes -= *bytes;
            pending.merge(change.clone());
            *bytes = PENDING_TOPIC_OVERHEAD + topic.len() + pending.retained_bytes();
            self.pending_bytes += *bytes;
        } else {
            let bytes = PENDING_TOPIC_OVERHEAD + topic.len() + change_bytes;
            self.pending
                .push((topic.to_owned(), PendingChange::new(change.clone()), bytes));
            self.pending_bytes += bytes;
        }
        if self.pending_bytes > MAX_PENDING_BYTES || self.pending.len() > MAX_PENDING_TOPICS {
            self.invalidate();
        }
    }
}

impl StateHub {
    fn lock(&self) -> MutexGuard<'_, Inner> {
        self.inner.lock().unwrap_or_else(PoisonError::into_inner)
    }

    pub fn publish(&self, topic: &str, change: Change) {
        self.publish_batch([(topic, change)]);
    }

    /// Install related frames together so a poll or gap-recovery snapshot
    /// cannot observe a summary from one refresh and files from another.
    pub fn publish_batch<'a>(&self, changes: impl IntoIterator<Item = (&'a str, Change)>) {
        let mut wakers = Vec::new();
        let mut inner = self.lock();
        for (topic, change) in changes {
            let Inner {
                windows,
                private_topics,
                ..
            } = &mut *inner;
            for (label, window) in windows {
                if window.topics.contains(topic)
                    && !private_topics
                        .get(label)
                        .is_some_and(|owned| owned.contains_key(topic))
                {
                    window.queue(topic, &change);
                    wakers.extend(window.waker.take());
                }
            }
            change.apply(inner.topics.entry(topic.to_owned()).or_default());
        }
        drop(inner);
        for waker in wakers {
            waker.wake();
        }
    }

    /// Commit related topic replacements together, including the disappearance of deleted spaces.
    pub fn replace_topics(
        &self,
        updates: impl IntoIterator<Item = (String, Option<Value>)>,
    ) -> bool {
        let mut changed = false;
        let mut wakers = Vec::new();
        let mut inner = self.lock();
        for (topic, next) in updates {
            if inner.topics.get(&topic) == next.as_ref() {
                continue;
            }
            changed = true;
            let removed = next.is_none();
            let change = Change::Replace(next.unwrap_or_default());
            for window in inner.windows.values_mut() {
                if window.topics.contains(&topic) {
                    window.queue(&topic, &change);
                    wakers.extend(window.waker.take());
                }
            }
            if removed {
                inner.topics.remove(&topic);
            } else {
                change.apply(inner.topics.entry(topic).or_default());
            }
        }
        drop(inner);
        for waker in wakers {
            waker.wake();
        }
        changed
    }

    /// Private topic snapshots survive a stream reconnect and are never queued to another window.
    pub fn publish_for(
        &self,
        label: &str,
        changes: impl IntoIterator<Item = (&'static str, Change)>,
    ) {
        let mut inner = self.lock();
        let Inner {
            private_topics,
            windows,
            topics: defaults,
            ..
        } = &mut *inner;
        let topics = private_topics.entry(label.to_owned()).or_default();
        let mut waker = None;
        for (topic, change) in changes {
            if let Change::Replace(next) = &change {
                if topics.get(topic) == Some(next) {
                    continue;
                }
            }
            if let Some(window) = windows.get_mut(label).filter(|w| w.topics.contains(topic)) {
                window.queue(topic, &change);
                if waker.is_none() {
                    waker = window.waker.take();
                }
            }
            change.apply(
                topics
                    .entry(topic.to_owned())
                    .or_insert_with(|| defaults.get(topic).cloned().unwrap_or_default()),
            );
        }
        drop(inner);
        if let Some(waker) = waker {
            waker.wake();
        }
    }

    pub fn forget_private_topics(&self, label: &str) {
        let mut inner = self.lock();
        let Some(removed) = inner.private_topics.remove(label) else {
            return;
        };
        let waker = inner.windows.get_mut(label).and_then(|window| {
            if window
                .topics
                .iter()
                .any(|topic| removed.contains_key(topic))
            {
                window.invalidate();
                window.waker.take()
            } else {
                None
            }
        });
        drop(inner);
        if let Some(waker) = waker {
            waker.wake();
        }
    }

    /// Release the cached snapshot when its domain model is evicted.
    pub fn remove_topic(&self, topic: &str) {
        self.lock().topics.remove(topic);
    }

    pub fn open_window(&self, label: &str) -> BTreeSet<String> {
        let mut inner = self.lock();
        inner.generation += 1;
        let generation = inner.generation;
        let old = inner.windows.insert(
            label.to_owned(),
            Window {
                generation,
                rev: 0,
                topics: BTreeSet::new(),
                snapshot: true,
                pending: Vec::new(),
                pending_bytes: 0,
                polling: false,
                waker: None,
            },
        );
        drop(inner);
        detached_topics(old)
    }

    pub fn close_window(&self, label: &str) -> BTreeSet<String> {
        let old = self.lock().windows.remove(label);
        detached_topics(old)
    }

    pub fn is_subscribed(&self, label: &str, topic: &str) -> bool {
        self.lock()
            .windows
            .get(label)
            .is_some_and(|w| w.topics.contains(topic))
    }

    pub fn set_subscribed(
        &self,
        label: &str,
        topic: String,
        subscribed: bool,
    ) -> Result<bool, &'static str> {
        if topic.is_empty() || topic.len() > MAX_TOPIC_BYTES {
            return Err("invalid state topic");
        }
        let mut inner = self.lock();
        let window = inner
            .windows
            .get_mut(label)
            .ok_or("state stream is closed")?;
        let changed = if subscribed {
            if window.topics.len() == MAX_SUBSCRIPTIONS && !window.topics.contains(&topic) {
                return Err("too many state subscriptions");
            }
            window.topics.insert(topic)
        } else {
            window.topics.remove(&topic)
        };
        let waker = if changed {
            window.invalidate();
            window.waker.take()
        } else {
            None
        };
        drop(inner);
        if let Some(waker) = waker {
            waker.wake();
        }
        Ok(changed)
    }

    pub fn begin_poll(&self, label: &str, since: u64) -> Result<StatePoll<'_>, PollError> {
        let mut inner = self.lock();
        let window = inner.windows.get_mut(label).ok_or(PollError::Closed)?;
        if window.polling {
            return Err(PollError::Outstanding);
        }
        window.polling = true;
        Ok(StatePoll {
            hub: self,
            label: label.to_owned(),
            generation: window.generation,
            since,
        })
    }
}

fn detached_topics(window: Option<Window>) -> BTreeSet<String> {
    let Some(window) = window else {
        return BTreeSet::new();
    };
    if let Some(waker) = window.waker {
        waker.wake();
    }
    window.topics
}

#[derive(Debug, PartialEq, Eq)]
pub enum PollError {
    Closed,
    Outstanding,
}

pub struct StatePoll<'a> {
    hub: &'a StateHub,
    label: String,
    generation: u64,
    since: u64,
}

impl StatePoll<'_> {
    pub async fn ready(&mut self) -> Result<Response, PollError> {
        poll_fn(|cx| match self.response(Some(cx.waker())) {
            Ok(Some(response)) => Poll::Ready(Ok(response)),
            Ok(None) => Poll::Pending,
            Err(error) => Poll::Ready(Err(error)),
        })
        .await
    }

    pub fn timeout(&mut self) -> Result<Response, PollError> {
        self.response(None)
            .map(|response| response.expect("timeout response"))
    }

    fn response(&mut self, waker: Option<&Waker>) -> Result<Option<Response>, PollError> {
        let mut inner = self.hub.lock();
        let Inner {
            topics,
            private_topics,
            windows,
            ..
        } = &mut *inner;
        let window = windows
            .get_mut(&self.label)
            .filter(|window| window.generation == self.generation)
            .ok_or(PollError::Closed)?;
        let snapshot = window.snapshot || self.since != window.rev || self.since == 0;
        if !snapshot && window.pending.is_empty() {
            if let Some(waker) = waker {
                window.waker = Some(waker.clone());
                return Ok(None);
            }
        }
        window.waker = None;
        let frames = if snapshot {
            window.rev += 1;
            window.pending.clear();
            window
                .topics
                .iter()
                .map(|topic| Frame {
                    topic: topic.clone(),
                    rev: window.rev,
                    change: Change::Replace(
                        private_topics
                            .get(&self.label)
                            .and_then(|owned| owned.get(topic))
                            .or_else(|| topics.get(topic))
                            .cloned()
                            .unwrap_or(Value::Null),
                    ),
                })
                .collect()
        } else {
            window
                .pending
                .drain(..)
                .map(|(topic, change, _)| {
                    window.rev += 1;
                    Frame {
                        topic,
                        rev: window.rev,
                        change: change.into_change(),
                    }
                })
                .collect()
        };
        window.pending_bytes = 0;
        window.snapshot = false;
        Ok(Some(Response {
            rev: window.rev,
            snapshot,
            frames,
        }))
    }
}

impl Drop for StatePoll<'_> {
    fn drop(&mut self) {
        if let Some(window) = self.hub.lock().windows.get_mut(&self.label) {
            if window.generation == self.generation {
                window.waker = None;
                window.polling = false;
            }
        }
    }
}

#[cfg(test)]
#[path = "../tests/unit/hub.rs"]
mod tests;
