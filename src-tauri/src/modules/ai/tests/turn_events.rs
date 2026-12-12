use super::*;
use crate::modules::state_stream::TopicDemand;

struct Demand;

impl TopicDemand for Demand {
    fn set_demand(&self, _: &str, _: &str, _: bool) -> bool {
        true
    }

    fn close_window(&self, _: &str) {}
}

#[test]
fn turn_deltas_coalesce_without_losing_events_and_are_owner_private() {
    let stream = StateStream::default();
    stream.page_started("main", &Demand);
    let document = stream.admit_open("main").unwrap();
    let session_topic = topic("session");
    let sink = SessionSink::new(&stream, &document, "session", "turn", "attempt").unwrap();
    let hub = stream.test_hub();
    let poll = |label, since| hub.begin_poll(label, since).unwrap().timeout().unwrap();
    for label in ["main", "settings"] {
        hub.open_window(label);
        hub.set_subscribed(label, session_topic.clone(), true)
            .unwrap();
    }
    let rev = poll("main", 0).rev;
    let other = poll("settings", 0).rev;

    sink.publish(Event::Step(1));
    sink.publish(Event::Step(2));
    let delta = poll("main", rev);
    let Change::Entities(entities) = &delta.frames[0].change else {
        panic!("expected event entities");
    };
    assert_eq!(
        entities.upsert[&sequence_key(0)],
        json!({"type":"step","value":1})
    );
    assert_eq!(
        entities.upsert[&sequence_key(1)],
        json!({"type":"step","value":2})
    );
    assert_eq!(
        entities.upsert["cursor"],
        cursor("turn", "attempt", 0, 2, "running")
    );
    assert!(poll("settings", other).frames.is_empty());
    let snapshot = poll("main", 0);
    let Change::Replace(Value::Object(snapshot)) = &snapshot.frames[0].change else {
        panic!("expected retained event snapshot");
    };
    assert_eq!(snapshot.len(), 3);
    assert_eq!(
        snapshot["cursor"],
        cursor("turn", "attempt", 0, 2, "running")
    );

    stream.page_started("main", &Demand);
    let next = stream.admit_open("main").unwrap();
    let next_sink = SessionSink::new(&stream, &next, "session", "new", "attempt2").unwrap();
    sink.publish(Event::Step(3));
    drop(sink);
    hub.open_window("main");
    hub.set_subscribed("main", session_topic.clone(), true)
        .unwrap();
    assert_eq!(
        poll("main", 0).frames[0].change,
        Change::Replace(json!({"cursor": cursor("new", "attempt2", 0, 0, "running")}))
    );
    next_sink.publish(Event::Step(4));
    drop(next_sink);
    stream.forget_ai_turn(&session_topic);
    assert_eq!(
        poll("main", 0).frames[0].change,
        Change::Replace(Value::Null)
    );
}

#[test]
fn history_reports_the_retained_range_after_capacity_loss() {
    let mut history = History::default();
    for step in 0..MAX_EVENTS {
        history.record(Some((json!(step), 8)), "turn", "attempt", "running");
    }
    let last = history.record(Some((json!(MAX_EVENTS), 8)), "turn", "attempt", "running");
    let edits = last;
    assert!(edits.remove.contains(&sequence_key(0)));
    assert_eq!(
        edits.upsert["cursor"],
        cursor("turn", "attempt", 1, MAX_EVENTS as u64 + 1, "running")
    );

    let edits = history.record(None, "turn", "attempt", "running");
    let next = MAX_EVENTS as u64 + 2;
    assert_eq!(
        edits.upsert["cursor"],
        cursor("turn", "attempt", next, next, "running")
    );
    assert_eq!(edits.remove.len(), MAX_EVENTS);
    assert_eq!(history.bytes, 0);
}

#[test]
fn large_approval_survives_a_gap_by_reference_until_decision() {
    let stream = StateStream::default();
    stream.page_started("main", &Demand);
    let document = stream.admit_open("main").unwrap();
    let sink = SessionSink::new(&stream, &document, "chat", "user", "attempt").unwrap();
    let hub = stream.test_hub();
    hub.open_window("main");
    hub.set_subscribed("main", topic("chat"), true).unwrap();
    let snapshot = || {
        let response = hub.begin_poll("main", 0).unwrap().timeout().unwrap();
        let Change::Replace(value) = &response.frames[0].change else {
            panic!("expected snapshot")
        };
        value.clone()
    };
    let call =
        json!({"input":"x".repeat(MAX_BYTES), "toolCallId":"call", "approval":{"id":"approve"}});
    sink.publish(Event::Approval {
        id: "approve",
        call: &call,
    });
    assert_eq!(
        snapshot()["pendingApproval"],
        json!({"id":"approve", "toolCallId":"call"})
    );
    assert_eq!(snapshot()["cursor"]["firstSequence"], 1);
    sink.publish(Event::ToolResult(
        &json!({"toolCallId":"call","state":"output-denied"}),
    ));
    assert!(snapshot().get("pendingApproval").is_none());
    sink.publish(Event::Failed("cancelled"));
    assert_eq!(snapshot()["cursor"]["status"], "failed");
}
