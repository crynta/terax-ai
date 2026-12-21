use std::future::Future;
use std::pin::pin;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::Arc;
use std::task::{Context, Wake};

use serde_json::json;

use super::*;

fn take(hub: &StateHub, label: &str, since: u64) -> Response {
    let captured = hub
        .begin_poll(label, since)
        .unwrap()
        .timeout_captured()
        .unwrap();
    check_wire(captured)
}

fn check_wire(captured: CapturedResponse) -> Response {
    let wire = serde_json::to_vec(&captured).unwrap();
    let response = captured.into_response();
    assert_eq!(wire, serde_json::to_vec(&response).unwrap());
    response
}

fn subscribe(hub: &StateHub, label: &str, topics: &[&str]) -> u64 {
    hub.open_window(label);
    for topic in topics {
        hub.set_subscribed(label, (*topic).into(), true).unwrap();
    }
    take(hub, label, 0).rev
}

fn entities(upsert: &[(&str, Value)], remove: &[&str]) -> Change {
    Change::Entities(Entities {
        upsert: upsert
            .iter()
            .map(|(id, value)| (id.to_string(), value.clone()))
            .collect(),
        remove: remove.iter().map(|id| id.to_string()).collect(),
    })
}

#[derive(Default)]
struct CountWakes(AtomicUsize);

impl Wake for CountWakes {
    fn wake(self: Arc<Self>) {
        self.0.fetch_add(1, Ordering::Relaxed);
    }
}

#[test]
fn patch_order_and_entity_coalescing_converge_with_snapshot() {
    let hub = StateHub::default();
    let rev = subscribe(&hub, "main", &["agents", "settings"]);
    hub.publish("agents", entities(&[("a", json!(1)), ("b", json!(2))], &[]));
    hub.publish("settings", Change::Replace(json!({"theme": "dark"})));
    hub.publish("agents", entities(&[("c", json!(3))], &["b"]));
    hub.publish("agents", entities(&[("b", json!(4))], &["a"]));
    let response = take(&hub, "main", rev);
    assert_eq!(
        serde_json::to_value(&response).unwrap(),
        json!({
            "rev": rev + 2, "snapshot": false, "frames": [
                {"topic": "agents", "rev": rev + 1, "kind": "entities", "data": {
                    "upsert": {"b": 4, "c": 3}, "remove": ["a"]
                }},
                {"topic": "settings", "rev": rev + 2, "kind": "replace", "data": {"theme": "dark"}}
            ]
        })
    );
    // A skipped or lost delivery is recovered from authoritative state.
    let snapshot = take(&hub, "main", rev);
    assert_eq!(
        serde_json::to_value(&snapshot).unwrap(),
        json!({
            "rev": rev + 3, "snapshot": true, "frames": [
                {"topic": "agents", "rev": rev + 3, "kind": "replace", "data": {"b": 4, "c": 3}},
                {"topic": "settings", "rev": rev + 3, "kind": "replace", "data": {"theme": "dark"}}
            ]
        })
    );
    assert_eq!(take(&hub, "main", 0).frames.len(), 2);
}

#[test]
fn captured_snapshot_keeps_the_batched_values_and_revision_across_a_publish() {
    let hub = StateHub::default();
    let tree = json!({"old": {"text": "x".repeat(MAX_PENDING_BYTES)}});
    hub.publish_batch([
        ("tree", Change::Replace(tree.clone())),
        ("meta", Change::Replace(json!(1))),
    ]);
    hub.open_window("main");
    for topic in ["tree", "meta"] {
        hub.set_subscribed("main", topic.into(), true).unwrap();
    }
    let mut poll = hub.begin_poll("main", 0).unwrap();
    let captured = poll.capture(None).unwrap().unwrap();
    let captured_tree = &captured.snapshot.as_ref().unwrap()[1].1;
    let Some(TopicValue::Object(object)) = captured_tree else {
        panic!("the tree was not captured");
    };
    {
        let inner = hub.lock();
        let TopicValue::Object(current) = &inner.topics["tree"] else {
            panic!("the tree was not retained");
        };
        assert!(Arc::ptr_eq(object, current));
    }

    hub.publish_batch([
        ("tree", entities(&[("new", json!(true))], &["old"])),
        ("meta", Change::Replace(json!(2))),
    ]);

    let response = check_wire(captured);
    assert_eq!(
        serde_json::to_value(response).unwrap(),
        json!({
            "rev": 1, "snapshot": true, "frames": [
                {"topic": "meta", "rev": 1, "kind": "replace", "data": 1},
                {"topic": "tree", "rev": 1, "kind": "replace", "data": tree}
            ]
        })
    );
    drop(poll);
    let patch = take(&hub, "main", 1);
    assert!(!patch.snapshot);
    assert_eq!(patch.rev, 3);
    let snapshot = take(&hub, "main", 1);
    assert!(snapshot.snapshot);
    assert_eq!(snapshot.frames[0].change, Change::Replace(json!(2)));
    assert_eq!(
        snapshot.frames[1].change,
        Change::Replace(json!({"new": true}))
    );
}

#[test]
fn replace_discards_prior_deltas_but_includes_later_deltas() {
    let hub = StateHub::default();
    let rev = subscribe(&hub, "main", &["agents"]);
    hub.publish("agents", entities(&[("discarded", json!(0))], &[]));
    hub.publish("agents", Change::Replace(json!({"a": 1})));
    hub.publish("agents", entities(&[("b", json!(2))], &["a"]));
    assert_eq!(
        take(&hub, "main", rev).frames[0].change,
        Change::Replace(json!({"b": 2}))
    );
}

#[test]
fn pending_bytes_follow_changed_entries_and_reset_on_replace() {
    let hub = StateHub::default();
    let rev = subscribe(&hub, "main", &["agents", "settings"]);
    let untouched = json!({"nested": ["x".repeat(MAX_PENDING_BYTES / 2)]});
    let initial = entities(&[("keep", untouched.clone()), ("edit", json!("old"))], &[]);
    let settings = Change::Replace(json!("dark"));
    let settings_bytes = PENDING_TOPIC_OVERHEAD + "settings".len() + settings.retained_bytes();
    let assert_bytes = |expected: Change| {
        let inner = hub.lock();
        let window = &inner.windows["main"];
        let (_, pending, charged) = &window.pending[0];
        let bytes = expected.retained_bytes();
        assert!(!window.snapshot);
        assert_eq!(pending.retained_bytes(), bytes);
        assert_eq!(*charged, PENDING_TOPIC_OVERHEAD + "agents".len() + bytes);
        assert_eq!(window.pending_bytes, charged + settings_bytes);
    };

    hub.publish("agents", initial.clone());
    hub.publish("settings", settings);
    assert_bytes(initial);

    hub.publish("agents", entities(&[], &["edit", "missing"]));
    hub.publish("agents", entities(&[], &["missing"]));
    assert_bytes(entities(
        &[("keep", untouched.clone())],
        &["edit", "missing"],
    ));

    hub.publish("agents", entities(&[("edit", json!("new"))], &[]));
    hub.publish("agents", entities(&[("edit", json!("newer"))], &[]));
    assert_bytes(entities(
        &[("keep", untouched), ("edit", json!("newer"))],
        &["missing"],
    ));

    let replacement = Change::Replace(json!({"edit": "reset", "keep": ["payload"]}));
    hub.publish("agents", replacement.clone());
    assert_bytes(replacement);
    hub.publish(
        "agents",
        entities(&[("edit", json!("final"))], &["keep", "missing"]),
    );
    let expected = Change::Replace(json!({"edit": "final"}));
    assert_bytes(expected.clone());
    let response = take(&hub, "main", rev);
    assert!(!response.snapshot);
    assert_eq!(response.frames[0].change, expected);
    assert_eq!(hub.lock().windows["main"].pending_bytes, 0);
}

#[test]
fn overflow_forces_snapshot_for_both_topic_count_and_retained_bytes() {
    let hub = StateHub::default();
    let topics: Vec<_> = (0..=MAX_PENDING_TOPICS)
        .map(|index| index.to_string())
        .collect();
    let names: Vec<_> = topics.iter().map(String::as_str).collect();
    let rev = subscribe(&hub, "main", &names);
    for topic in &topics {
        hub.publish(topic, Change::Replace(json!(topic)));
    }
    let snapshot = take(&hub, "main", rev);
    assert!(snapshot.snapshot);
    assert_eq!(snapshot.rev, rev + 1);
    assert_eq!(snapshot.frames.len(), topics.len());
    assert_eq!(snapshot.frames[0].change, Change::Replace(json!("0")));

    let large = Value::String("x".repeat(MAX_PENDING_BYTES / 2));
    hub.publish("0", entities(&[("first", large.clone())], &[]));
    hub.publish("0", entities(&[("second", large.clone())], &[]));
    {
        let inner = hub.lock();
        let window = &inner.windows["main"];
        assert!(window.snapshot);
        assert_eq!(window.pending_bytes, 0);
        assert!(window.pending.is_empty());
    }
    let recovered = take(&hub, "main", snapshot.rev);
    assert!(recovered.snapshot);
    assert_eq!(recovered.rev, snapshot.rev + 1);
    assert_eq!(
        recovered.frames[0].change,
        Change::Replace(json!({"first": large, "second": large}))
    );
}

#[test]
fn subscriptions_partition_windows_and_release_hidden_topic_updates() {
    let hub = StateHub::default();
    hub.publish("agents", Change::Replace(json!([1])));
    let main_rev = subscribe(&hub, "main", &["agents"]);
    let settings_rev = subscribe(&hub, "settings", &["settings"]);
    hub.set_subscribed("main", "agents".into(), false).unwrap();
    assert_eq!(
        take(&hub, "main", main_rev),
        Response {
            rev: main_rev + 1,
            snapshot: true,
            frames: vec![]
        }
    );

    hub.publish("agents", Change::Replace(json!([2])));
    let keepalive = take(&hub, "main", main_rev + 1);
    assert_eq!(keepalive.rev, main_rev + 1);
    assert!(!keepalive.snapshot);
    assert!(keepalive.frames.is_empty());
    assert_eq!(take(&hub, "settings", settings_rev).rev, settings_rev);

    hub.set_subscribed("main", "agents".into(), true).unwrap();
    hub.set_subscribed("main", "unpublished".into(), true)
        .unwrap();
    let snapshot = take(&hub, "main", main_rev + 1);
    assert!(snapshot.snapshot);
    assert_eq!(snapshot.frames[0].change, Change::Replace(json!([2])));
    assert_eq!(snapshot.frames[1].change, Change::Replace(Value::Null));
}

#[test]
fn destroyed_windows_release_held_poll_and_cannot_affect_their_replacement() {
    let hub = StateHub::default();
    let rev = subscribe(&hub, "main", &["agents"]);
    let mut poll = hub.begin_poll("main", rev).unwrap();
    assert!(matches!(
        hub.begin_poll("main", rev),
        Err(PollError::Outstanding)
    ));
    let wakes = Arc::new(CountWakes::default());
    let waker = Waker::from(wakes.clone());
    let mut context = Context::from_waker(&waker);
    assert!(pin!(poll.ready()).poll(&mut context).is_pending());

    hub.close_window("main");
    assert_eq!(wakes.0.load(Ordering::Relaxed), 1);
    assert!(matches!(hub.begin_poll("main", 0), Err(PollError::Closed)));
    hub.open_window("main");
    let mut replacement = hub.begin_poll("main", 0).unwrap();
    assert_eq!(poll.timeout(), Err(PollError::Closed));
    drop(poll);
    assert!(matches!(
        hub.begin_poll("main", 0),
        Err(PollError::Outstanding)
    ));
    assert!(replacement.timeout().unwrap().snapshot);
}

#[test]
fn held_poll_wakes_on_a_subscription_change_but_not_unsubscribed_publishes() {
    let hub = StateHub::default();
    let rev = subscribe(&hub, "main", &[]);
    let mut poll = hub.begin_poll("main", rev).unwrap();
    let mut ready = pin!(poll.ready());
    let wakes = Arc::new(CountWakes::default());
    let waker = Waker::from(wakes.clone());
    let mut context = Context::from_waker(&waker);
    assert!(ready.as_mut().poll(&mut context).is_pending());

    hub.publish("agents", Change::Replace(json!(["latest"])));
    assert_eq!(wakes.0.load(Ordering::Relaxed), 0);
    hub.set_subscribed("main", "agents".into(), true).unwrap();
    assert_eq!(wakes.0.load(Ordering::Relaxed), 1);

    let Poll::Ready(Ok(response)) = ready.poll(&mut context) else {
        panic!("subscription did not make the poll ready");
    };
    assert!(response.snapshot);
    assert_eq!(
        response.frames[0].change,
        Change::Replace(json!(["latest"]))
    );
}

#[test]
fn ten_thousand_publishes_across_fifty_topics_keep_one_bounded_patch_each() {
    let hub = StateHub::default();
    let topics: Vec<_> = (0..50).map(|index| format!("git:{index}")).collect();
    let names: Vec<_> = topics.iter().map(String::as_str).collect();
    let rev = subscribe(&hub, "main", &names);
    for update in 0..10_000 {
        let topic = &topics[update % topics.len()];
        hub.publish(topic, entities(&[("branch", json!(update))], &[]));
    }

    {
        let inner = hub.lock();
        let window = &inner.windows["main"];
        assert_eq!(window.pending.len(), topics.len());
        assert!(window.pending_bytes < 64 * 1024, "{}", window.pending_bytes);
    }
    let response = take(&hub, "main", rev);
    assert!(!response.snapshot);
    assert_eq!(response.frames.len(), 50);
    for (index, frame) in response.frames.iter().enumerate() {
        assert_eq!(frame.topic, topics[index]);
        assert_eq!(frame.rev, rev + index as u64 + 1);
        assert_eq!(
            frame.change,
            entities(&[("branch", json!(9950 + index))], &[])
        );
    }
}

#[test]
fn batch_wakes_a_held_poll_with_the_summary_and_matching_file_changes() {
    let hub = StateHub::default();
    let rev = subscribe(&hub, "main", &["git:r", "git:r:files"]);
    let mut waiting = hub.begin_poll("main", rev).unwrap();
    let mut ready = pin!(waiting.ready());
    let wakes = Arc::new(CountWakes::default());
    let waker = Waker::from(wakes.clone());
    let mut context = Context::from_waker(&waker);
    assert!(ready.as_mut().poll(&mut context).is_pending());
    let summary = Change::Replace(json!({"changedCount": 1}));
    let files = entities(&[("a", json!({"staged":true}))], &[]);
    hub.publish_batch([("git:r", summary.clone()), ("git:r:files", files.clone())]);
    assert_eq!(wakes.0.load(Ordering::Relaxed), 1);
    let Poll::Ready(Ok(response)) = ready.poll(&mut context) else {
        panic!("poll did not receive the completed refresh");
    };
    assert_eq!(response.frames.len(), 2);
    assert_eq!(response.frames[0].change, summary);
    assert_eq!(response.frames[1].change, files);
}

#[test]
fn private_entities_and_summary_share_a_commit_and_survive_only_the_owners_reconnect() {
    let hub = StateHub::default();
    hub.publish("agents", entities(&[], &[]));
    let main = subscribe(&hub, "main", &["agents", "agents:summary"]);
    let other = subscribe(&hub, "other", &["agents", "agents:summary"]);
    hub.publish_for(
        "main",
        [
            ("agents", entities(&[("1", json!({"leafId": 1}))], &[])),
            ("agents:summary", Change::Replace(json!({"activeCount": 1}))),
        ],
    );
    let update = take(&hub, "main", main);
    assert_eq!(update.frames.len(), 2);
    hub.publish("agents:summary", Change::Replace(json!({"activeCount": 0})));
    assert!(take(&hub, "main", update.rev).frames.is_empty());
    let defaults = take(&hub, "other", other);
    assert_eq!(defaults.frames.len(), 1);
    assert_eq!(
        defaults.frames[0].change,
        Change::Replace(json!({"activeCount": 0}))
    );
    assert_eq!(
        take(&hub, "other", 0).frames[0].change,
        Change::Replace(json!({}))
    );
    hub.close_window("main");
    subscribe(&hub, "main", &["agents"]);
    assert_eq!(
        take(&hub, "main", 0).frames[0].change,
        Change::Replace(json!({"1":{"leafId":1}}))
    );
    hub.close_window("main");
    hub.forget_private_topics("main");
    subscribe(&hub, "main", &["agents"]);
    assert_eq!(
        take(&hub, "main", 0).frames[0].change,
        Change::Replace(json!({}))
    );
}

#[test]
fn forgetting_an_override_wakes_live_subscribers_with_a_global_snapshot() {
    let hub = StateHub::default();
    hub.publish("agents", Change::Replace(json!({"global": {}})));
    hub.publish_for(
        "main",
        [("agents", Change::Replace(json!({"private": {}})))],
    );
    let rev = subscribe(&hub, "main", &["agents"]);
    let mut poll = hub.begin_poll("main", rev).unwrap();
    let mut ready = pin!(poll.ready());
    let wakes = Arc::new(CountWakes::default());
    let waker = Waker::from(wakes.clone());
    let mut context = Context::from_waker(&waker);
    assert!(ready.as_mut().poll(&mut context).is_pending());

    hub.forget_private_topics("main");
    assert_eq!(wakes.0.load(Ordering::Relaxed), 1);
    let Poll::Ready(Ok(response)) = ready.poll(&mut context) else {
        panic!("removal did not make the poll ready");
    };
    assert!(response.snapshot);
    assert_eq!(
        response.frames[0].change,
        Change::Replace(json!({"global": {}}))
    );
}

#[test]
fn workspace_transaction_replaces_related_topics_and_releases_deleted_spaces() {
    let hub = StateHub::default();
    let rev = subscribe(&hub, "main", &["workspace", "space:a", "space:b"]);
    let updates = vec![
        ("workspace".into(), Some(json!({"activeId": "a"}))),
        ("space:a".into(), Some(json!({"tabs": [10]}))),
    ];
    assert!(hub.replace_topics(updates.clone()));
    assert!(!hub.replace_topics(updates));
    let batch = take(&hub, "main", rev);
    assert_eq!(batch.frames.len(), 2);
    hub.replace_topics([
        ("workspace".into(), Some(json!({"activeId": "b"}))),
        ("space:a".into(), None),
        ("space:b".into(), Some(json!({"tabs": [11]}))),
    ]);
    let next = take(&hub, "main", batch.rev);
    assert_eq!(next.frames.len(), 3);
    assert_eq!(next.frames[1].change, Change::Replace(Value::Null));
    let restored = take(&hub, "main", 0);
    assert!(restored.snapshot);
    let deleted = restored
        .frames
        .iter()
        .find(|frame| frame.topic == "space:a")
        .unwrap();
    assert_eq!(deleted.change, Change::Replace(Value::Null));
    assert!(!hub.lock().topics.contains_key("space:a"));
}

#[test]
fn workspace_removal_preserves_the_private_snapshot_and_pending_entities() {
    let hub = StateHub::default();
    hub.replace_topics([("space:a".into(), Some(json!({"global": 1})))]);
    let owner = subscribe(&hub, "main", &["space:a"]);
    let other = subscribe(&hub, "other", &["space:a"]);
    hub.publish_for(
        "main",
        [("space:a", entities(&[("private", json!(2))], &[]))],
    );
    assert!(!take(&hub, "main", owner).snapshot);

    let mut poll = hub.begin_poll("main", 0).unwrap();
    let captured = poll.capture(None).unwrap().unwrap();
    drop(poll);

    let delta = entities(&[("private", json!(3))], &[]);
    hub.publish_for("main", [("space:a", delta.clone())]);
    assert!(hub.replace_topics([("space:a".into(), None)]));

    let snapshot = check_wire(captured);
    assert_eq!(
        snapshot.frames[0].change,
        Change::Replace(json!({"global": 1, "private": 2}))
    );
    let owner_update = take(&hub, "main", snapshot.rev);
    assert_eq!(owner_update.frames.len(), 1);
    assert_eq!(owner_update.frames[0].change, delta);
    assert_eq!(
        take(&hub, "other", other).frames[0].change,
        Change::Replace(Value::Null)
    );

    hub.forget_private_topics("main");
    let fallback = take(&hub, "main", owner_update.rev);
    assert!(fallback.snapshot);
    assert_eq!(fallback.frames[0].change, Change::Replace(Value::Null));
}
