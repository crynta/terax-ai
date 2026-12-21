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
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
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

impl Change {
    fn retained_bytes(&self) -> usize {
        match self {
            Self::Replace(value) => retained_value_bytes(value),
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

type SharedObject = BTreeMap<String, Arc<Value>>;

#[derive(Clone)]
enum TopicValue {
    Object(Arc<SharedObject>),
    Other(Arc<Value>),
}

impl TopicValue {
    fn matches(&self, value: &Value) -> bool {
        match (self, value) {
            (Self::Object(shared), Value::Object(object)) => {
                shared.len() == object.len()
                    && object.iter().all(|(key, value)| {
                        shared.get(key).is_some_and(|entry| entry.as_ref() == value)
                    })
            }
            (Self::Other(shared), value) => shared.as_ref() == value,
            (Self::Object(_), _) => false,
        }
    }

    fn into_value(self) -> Value {
        match self {
            Self::Object(object) => Value::Object(
                object
                    .iter()
                    .map(|(id, value)| (id.clone(), value.as_ref().clone()))
                    .collect(),
            ),
            Self::Other(value) => Arc::unwrap_or_clone(value),
        }
    }
}

enum SharedChange {
    Replace(TopicValue),
    Entities {
        upsert: SharedObject,
        remove: BTreeSet<String>,
    },
}

impl SharedChange {
    fn new(change: Change) -> Self {
        match change {
            Change::Replace(Value::Object(object)) => {
                Self::Replace(TopicValue::Object(Arc::new(share_entries(object))))
            }
            Change::Replace(value) => Self::Replace(TopicValue::Other(Arc::new(value))),
            Change::Entities(Entities { upsert, remove }) => Self::Entities {
                upsert: share_entries(upsert),
                remove,
            },
        }
    }

    fn apply(self, topics: &mut HashMap<String, TopicValue>, topic: &str) {
        match self {
            Self::Replace(value) => {
                topics.insert(topic.to_owned(), value);
            }
            Self::Entities { upsert, remove } => {
                let value = topics
                    .entry(topic.to_owned())
                    .or_insert_with(|| TopicValue::Object(Arc::default()));
                if !matches!(value, TopicValue::Object(_)) {
                    *value = TopicValue::Object(Arc::default());
                }
                let TopicValue::Object(object) = value else {
                    unreachable!();
                };
                // A live snapshot shares the map. Copy its keys and handles without copying payloads.
                let object = Arc::make_mut(object);
                for id in remove {
                    object.remove(&id);
                }
                object.extend(upsert);
            }
        }
    }
}

fn share_entries(entries: impl IntoIterator<Item = (String, Value)>) -> SharedObject {
    entries
        .into_iter()
        .map(|(id, value)| (id, Arc::new(value)))
        .collect()
}

// A small object can allocate a whole B-tree node for one entry.
const ENTRY_OVERHEAD: usize = 1024;
const PENDING_TOPIC_OVERHEAD: usize = 128;

fn entry_bytes((key, value): (&String, &Value)) -> usize {
    ENTRY_OVERHEAD + key.capacity() + retained_value_bytes(value)
}

/// Conservative estimate used to bound retained state-stream payloads.
pub fn retained_value_bytes(value: &Value) -> usize {
    match value {
        Value::String(text) => text.capacity(),
        Value::Array(items) => {
            items.capacity() * size_of::<Value>()
                + items.iter().map(retained_value_bytes).sum::<usize>()
        }
        Value::Object(items) => items.iter().map(entry_bytes).sum(),
        _ => 0,
    }
}

enum PendingChange {
    Replace(Arc<Value>),
    Entries {
        entries: PendingEntries,
        replace: bool,
    },
}

#[derive(Default)]
struct PendingEntries {
    upsert: BTreeMap<String, (Arc<Value>, usize)>,
    remove: BTreeSet<String>,
    bytes: usize,
}

impl PendingEntries {
    fn new(upsert: &SharedObject, remove: BTreeSet<String>) -> Self {
        let mut bytes = remove.iter().map(|id| ENTRY_OVERHEAD + id.capacity()).sum();
        let upsert = upsert
            .iter()
            .map(|(id, value)| {
                let id = id.clone();
                let cost = entry_bytes((&id, value));
                bytes += cost;
                (id, (value.clone(), cost))
            })
            .collect();
        Self {
            upsert,
            remove,
            bytes,
        }
    }

    fn merge(&mut self, upsert: &SharedObject, remove: &BTreeSet<String>, replace: bool) {
        for id in remove {
            if let Some((_, cost)) = self.upsert.remove(id) {
                self.bytes -= cost;
            }
            if !replace && self.remove.insert(id.clone()) {
                self.bytes += ENTRY_OVERHEAD + id.len();
            }
        }
        for (id, value) in upsert {
            if let Some(id) = self.remove.take(id) {
                self.bytes -= ENTRY_OVERHEAD + id.capacity();
            }
            let cost = ENTRY_OVERHEAD + id.len() + retained_value_bytes(value);
            if let Some((_, old_cost)) = self.upsert.insert(id.clone(), (value.clone(), cost)) {
                self.bytes -= old_cost;
            }
            self.bytes += cost;
        }
    }
}

impl PendingChange {
    fn new(change: &SharedChange) -> Self {
        match change {
            SharedChange::Replace(TopicValue::Object(object)) => Self::Entries {
                entries: PendingEntries::new(object, BTreeSet::new()),
                replace: true,
            },
            SharedChange::Replace(TopicValue::Other(value)) => Self::Replace(value.clone()),
            SharedChange::Entities { upsert, remove } => Self::Entries {
                entries: PendingEntries::new(upsert, remove.clone()),
                replace: false,
            },
        }
    }

    fn merge(&mut self, next: &SharedChange) {
        match (self, next) {
            (old, replace @ SharedChange::Replace(_)) => *old = Self::new(replace),
            (Self::Entries { entries, replace }, SharedChange::Entities { upsert, remove }) => {
                entries.merge(upsert, remove, *replace);
            }
            (old, SharedChange::Entities { upsert, remove }) => {
                let mut entries = PendingEntries::default();
                entries.merge(upsert, remove, true);
                *old = Self::Entries {
                    entries,
                    replace: true,
                };
            }
        }
    }

    fn retained_bytes(&self) -> usize {
        match self {
            Self::Replace(value) => retained_value_bytes(value),
            Self::Entries { entries, .. } => entries.bytes,
        }
    }

    fn into_change(self) -> Change {
        match self {
            Self::Replace(value) => Change::Replace(Arc::unwrap_or_clone(value)),
            Self::Entries { entries, replace } => {
                let upsert = entries
                    .upsert
                    .into_iter()
                    .map(|(id, (value, _))| (id, Arc::unwrap_or_clone(value)));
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
    topics: HashMap<String, TopicValue>,
    private_topics: HashMap<String, HashMap<String, TopicValue>>,
    windows: HashMap<String, Window>,
    generation: u64,
}

impl Inner {
    fn queue_global(
        &mut self,
        topic: &str,
        change: &SharedChange,
        bytes: usize,
        wakers: &mut Vec<Waker>,
    ) {
        for (label, window) in &mut self.windows {
            if window.topics.contains(topic)
                && !self
                    .private_topics
                    .get(label)
                    .is_some_and(|owned| owned.contains_key(topic))
            {
                window.queue(topic, change, bytes);
                wakers.extend(window.waker.take());
            }
        }
    }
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

    fn queue(&mut self, topic: &str, change: &SharedChange, change_bytes: usize) {
        if self.snapshot {
            return;
        }
        if change_bytes > MAX_PENDING_BYTES {
            self.invalidate();
            return;
        }
        if let Some((_, pending, bytes)) = self.pending.iter_mut().find(|item| item.0 == topic) {
            self.pending_bytes -= *bytes;
            pending.merge(change);
            *bytes = PENDING_TOPIC_OVERHEAD + topic.len() + pending.retained_bytes();
            self.pending_bytes += *bytes;
        } else {
            let bytes = PENDING_TOPIC_OVERHEAD + topic.len() + change_bytes;
            self.pending
                .push((topic.to_owned(), PendingChange::new(change), bytes));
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
        let bytes = change.retained_bytes();
        self.publish_prepared([(topic, SharedChange::new(change), bytes)]);
    }

    /// Install related frames together so polls observe one completed refresh.
    pub fn publish_batch<'a>(&self, changes: impl IntoIterator<Item = (&'a str, Change)>) {
        let prepared: Vec<_> = changes
            .into_iter()
            .map(|(topic, change)| {
                let bytes = change.retained_bytes();
                (topic, SharedChange::new(change), bytes)
            })
            .collect();
        self.publish_prepared(prepared);
    }

    fn publish_prepared<'a>(
        &self,
        changes: impl IntoIterator<Item = (&'a str, SharedChange, usize)>,
    ) {
        let mut wakers = Vec::new();
        let mut inner = self.lock();
        for (topic, change, bytes) in changes {
            inner.queue_global(topic, &change, bytes, &mut wakers);
            change.apply(&mut inner.topics, topic);
        }
        drop(inner);
        for waker in wakers {
            waker.wake();
        }
    }

    /// Release the cached snapshot when its domain model is evicted.
    pub fn remove_topic(&self, topic: &str) {
        self.lock().topics.remove(topic);
    }

    /// Private topic snapshots survive a stream reconnect and are never queued to another window.
    pub fn publish_for<'a>(
        &self,
        label: &str,
        changes: impl IntoIterator<Item = (&'a str, Change)>,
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
                if topics
                    .get(topic)
                    .is_some_and(|current| current.matches(next))
                {
                    continue;
                }
            } else if let Some(default) =
                defaults.get(topic).filter(|_| !topics.contains_key(topic))
            {
                topics.insert(topic.to_owned(), default.clone());
            }
            let bytes = change.retained_bytes();
            let change = SharedChange::new(change);
            if let Some(window) = windows.get_mut(label).filter(|w| w.topics.contains(topic)) {
                window.queue(topic, &change, bytes);
                if waker.is_none() {
                    waker = window.waker.take();
                }
            }
            change.apply(topics, topic);
        }
        drop(inner);
        if let Some(waker) = waker {
            waker.wake();
        }
    }

    pub fn forget_private_topic(&self, label: &str, topic: &str) {
        let mut inner = self.lock();
        let Some(topics) = inner.private_topics.get_mut(label) else {
            return;
        };
        let Some(removed) = topics.remove(topic) else {
            return;
        };
        if topics.is_empty() {
            inner.private_topics.remove(label);
        }
        let waker = inner.windows.get_mut(label).and_then(|window| {
            if window.topics.contains(topic) {
                window.invalidate();
                window.waker.take()
            } else {
                None
            }
        });
        drop(inner);
        drop(removed);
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

    /// Commit related topic replacements together, including the disappearance of deleted spaces.
    pub fn replace_topics(
        &self,
        updates: impl IntoIterator<Item = (String, Option<Value>)>,
    ) -> bool {
        let mut changed = false;
        let mut wakers = Vec::new();
        let mut inner = self.lock();
        for (topic, next) in updates {
            match (inner.topics.get(&topic), &next) {
                (Some(current), Some(next)) if current.matches(next) => continue,
                (None, None) => continue,
                _ => {}
            }
            changed = true;
            let removed = next.is_none();
            let change = Change::Replace(next.unwrap_or_default());
            let bytes = change.retained_bytes();
            let change = SharedChange::new(change);
            inner.queue_global(&topic, &change, bytes, &mut wakers);
            if removed {
                inner.topics.remove(&topic);
            } else {
                change.apply(&mut inner.topics, &topic);
            }
        }
        drop(inner);
        for waker in wakers {
            waker.wake();
        }
        changed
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

pub struct CapturedResponse {
    rev: u64,
    snapshot: Option<Vec<(String, Option<TopicValue>)>>,
    pending: Vec<(String, PendingChange, usize)>,
}

impl CapturedResponse {
    pub fn into_response(self) -> Response {
        let snapshot = self.snapshot.is_some();
        let frames = if let Some(topics) = self.snapshot {
            topics
                .into_iter()
                .map(|(topic, value)| Frame {
                    topic,
                    rev: self.rev,
                    change: Change::Replace(value.map_or(Value::Null, TopicValue::into_value)),
                })
                .collect()
        } else {
            let previous_rev = self.rev - self.pending.len() as u64;
            self.pending
                .into_iter()
                .enumerate()
                .map(|(index, (topic, change, _))| Frame {
                    topic,
                    rev: previous_rev + index as u64 + 1,
                    change: change.into_change(),
                })
                .collect()
        };
        Response {
            rev: self.rev,
            snapshot,
            frames,
        }
    }
}

struct SharedTopicRef<'a>(Option<&'a TopicValue>);

impl Serialize for SharedTopicRef<'_> {
    fn serialize<S: serde::Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        use serde::ser::SerializeMap;
        match self.0 {
            None => serializer.serialize_unit(),
            Some(TopicValue::Other(value)) => value.serialize(serializer),
            Some(TopicValue::Object(object)) => {
                let mut map = serializer.serialize_map(Some(object.len()))?;
                for (key, value) in object.iter() {
                    map.serialize_entry(key, value.as_ref())?;
                }
                map.end()
            }
        }
    }
}

struct PendingObjectRef<'a>(&'a BTreeMap<String, (Arc<Value>, usize)>);

impl Serialize for PendingObjectRef<'_> {
    fn serialize<S: serde::Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        use serde::ser::SerializeMap;
        let mut map = serializer.serialize_map(Some(self.0.len()))?;
        for (key, (value, _)) in self.0.iter() {
            map.serialize_entry(key, value.as_ref())?;
        }
        map.end()
    }
}

struct PendingEntitiesRef<'a>(&'a PendingEntries);

impl Serialize for PendingEntitiesRef<'_> {
    fn serialize<S: serde::Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        use serde::ser::SerializeStruct;
        let mut state = serializer.serialize_struct("Entities", 2)?;
        state.serialize_field("upsert", &PendingObjectRef(&self.0.upsert))?;
        state.serialize_field("remove", &self.0.remove)?;
        state.end()
    }
}

struct SnapshotFrameRef<'a> {
    topic: &'a str,
    rev: u64,
    value: Option<&'a TopicValue>,
}

impl Serialize for SnapshotFrameRef<'_> {
    fn serialize<S: serde::Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        use serde::ser::SerializeMap;
        let mut map = serializer.serialize_map(Some(4))?;
        map.serialize_entry("topic", self.topic)?;
        map.serialize_entry("rev", &self.rev)?;
        map.serialize_entry("kind", "replace")?;
        map.serialize_entry("data", &SharedTopicRef(self.value))?;
        map.end()
    }
}

struct PendingFrameRef<'a> {
    topic: &'a str,
    rev: u64,
    change: &'a PendingChange,
}

impl Serialize for PendingFrameRef<'_> {
    fn serialize<S: serde::Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        use serde::ser::SerializeMap;
        let mut map = serializer.serialize_map(Some(4))?;
        map.serialize_entry("topic", self.topic)?;
        map.serialize_entry("rev", &self.rev)?;
        match self.change {
            PendingChange::Replace(value) => {
                map.serialize_entry("kind", "replace")?;
                map.serialize_entry("data", value.as_ref())?;
            }
            PendingChange::Entries {
                entries,
                replace: true,
            } => {
                map.serialize_entry("kind", "replace")?;
                map.serialize_entry("data", &PendingObjectRef(&entries.upsert))?;
            }
            PendingChange::Entries {
                entries,
                replace: false,
            } => {
                map.serialize_entry("kind", "entities")?;
                map.serialize_entry("data", &PendingEntitiesRef(entries))?;
            }
        }
        map.end()
    }
}

struct CapturedFramesRef<'a>(&'a CapturedResponse);

impl Serialize for CapturedFramesRef<'_> {
    fn serialize<S: serde::Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        use serde::ser::SerializeSeq;
        if let Some(topics) = &self.0.snapshot {
            let mut seq = serializer.serialize_seq(Some(topics.len()))?;
            for (topic, value) in topics {
                seq.serialize_element(&SnapshotFrameRef {
                    topic,
                    rev: self.0.rev,
                    value: value.as_ref(),
                })?;
            }
            seq.end()
        } else {
            let previous_rev = self.0.rev - self.0.pending.len() as u64;
            let mut seq = serializer.serialize_seq(Some(self.0.pending.len()))?;
            for (index, (topic, change, _)) in self.0.pending.iter().enumerate() {
                seq.serialize_element(&PendingFrameRef {
                    topic,
                    rev: previous_rev + index as u64 + 1,
                    change,
                })?;
            }
            seq.end()
        }
    }
}

impl Serialize for CapturedResponse {
    fn serialize<S: serde::Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        use serde::ser::SerializeStruct;
        let mut state = serializer.serialize_struct("Response", 3)?;
        state.serialize_field("rev", &self.rev)?;
        state.serialize_field("snapshot", &self.snapshot.is_some())?;
        state.serialize_field("frames", &CapturedFramesRef(self))?;
        state.end()
    }
}

impl StatePoll<'_> {
    pub async fn ready(&mut self) -> Result<Response, PollError> {
        self.ready_captured()
            .await
            .map(CapturedResponse::into_response)
    }

    pub async fn ready_captured(&mut self) -> Result<CapturedResponse, PollError> {
        poll_fn(|cx| match self.capture(Some(cx.waker())) {
            Ok(Some(response)) => Poll::Ready(Ok(response)),
            Ok(None) => Poll::Pending,
            Err(error) => Poll::Ready(Err(error)),
        })
        .await
    }

    pub fn timeout(&mut self) -> Result<Response, PollError> {
        self.timeout_captured().map(CapturedResponse::into_response)
    }

    pub fn timeout_captured(&mut self) -> Result<CapturedResponse, PollError> {
        self.capture(None)
            .map(|response| response.expect("timeout response"))
    }

    fn capture(&mut self, waker: Option<&Waker>) -> Result<Option<CapturedResponse>, PollError> {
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
        let pending = std::mem::take(&mut window.pending);
        let snapshot = if snapshot {
            window.rev += 1;
            let owned = private_topics.get(&self.label);
            Some(
                window
                    .topics
                    .iter()
                    .map(|topic| {
                        let value = owned
                            .and_then(|topics| topics.get(topic))
                            .or_else(|| topics.get(topic))
                            .cloned();
                        (topic.clone(), value)
                    })
                    .collect(),
            )
        } else {
            window.rev += pending.len() as u64;
            None
        };
        window.pending_bytes = 0;
        window.snapshot = false;
        Ok(Some(CapturedResponse {
            rev: window.rev,
            snapshot,
            pending,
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
