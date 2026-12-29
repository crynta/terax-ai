use super::*;
use terax_state::agents::managed::ManagedRegistration;
use terax_state::agents::policy::NotificationDelivery;

fn signal_for(
    owner: &mut Owner,
    stream: &StateStream,
    kind: SignalKind,
    at: u64,
) -> Option<NotificationEffect> {
    let update = owner.agents.apply(
        9,
        ModelEvent::Signal {
            id: 9,
            kind,
            agent: Some("codex"),
            at,
        },
        at,
    );
    owner.commit(stream, "main", update, at, NotificationSettings::default)
}

#[test]
fn routing_uses_facts_from_the_owning_shell_and_publishes_the_waiting_session_once() {
    let mut owner = Owner::default();
    let stream = StateStream::default();
    initialize(&stream);
    owner.agents.open(9, Some(3), None);
    signal_for(&mut owner, &stream, SignalKind::Started, 0);
    assert!(signal_for(&mut owner, &stream, SignalKind::Attention, 1).is_none());
    owner.focus = Some(AgentFocus {
        window_focused: true,
        visible_leaves: [3, 4].into(),
        focused_leaf: Some(4),
        assistant_visible: false,
    });
    assert!(signal_for(&mut owner, &stream, SignalKind::Attention, 2).is_none());
    owner.focus.as_mut().unwrap().window_focused = false;
    let notification = signal_for(&mut owner, &stream, SignalKind::Attention, 3).unwrap();
    assert_eq!(notification.delivery, NotificationDelivery::Native);
    assert!(signal_for(&mut owner, &stream, SignalKind::Attention, 4).is_none());
    let hub = stream.test_hub();
    hub.open_window("main");
    hub.set_subscribed("main", SUMMARY.into(), true).unwrap();
    let frame = hub
        .begin_poll("main", 0)
        .unwrap()
        .timeout()
        .unwrap()
        .frames
        .pop()
        .unwrap();
    let Change::Replace(summary) = frame.change else {
        panic!("missing summary")
    };
    assert_eq!(summary["waitingCount"], 1);
}

#[test]
fn finished_wakes_native_supervisor_once_and_session_activation_can_claim_queued_review() {
    let stream = StateStream::default();
    let mut owner = Owner::default();
    owner.agents.open(9, Some(3), Some(5));
    let mut ready = owner.watch_reviews();
    owner.agents.register_managed(ManagedRegistration {
        leaf_id: 3,
        tab_id: 5,
        session_id: "supervisor".into(),
        task: "check".into(),
        cwd: None,
        max_rounds: None,
    });
    signal_for(&mut owner, &stream, SignalKind::Started, 1);
    signal_for(&mut owner, &stream, SignalKind::Finished, 2);
    assert!(ready.has_changed().unwrap());
    ready.borrow_and_update();
    signal_for(&mut owner, &stream, SignalKind::Finished, 3);
    assert!(!ready.has_changed().unwrap());
    assert!(owner.agents.take_reviews("other").1.is_empty());
    assert_eq!(owner.agents.take_reviews("supervisor").1.len(), 1);
    assert!(owner.agents.take_reviews("supervisor").1.is_empty());
}

#[test]
fn notification_routing_reads_live_settings_for_each_effect() {
    use serde_json::{Map, Value};
    use tauri::test::{mock_builder, mock_context, noop_assets};
    use terax_state::agents::policy::{NotificationIntent, NotificationKind};
    use terax_state::settings_store::SettingsStore;

    let directory = tempfile::tempdir().unwrap();
    let store = SettingsStore::load(directory.path(), |_, _| {}).unwrap();
    let app = mock_builder()
        .manage(store)
        .build(mock_context(noop_assets()))
        .unwrap();
    let store = app.state::<SettingsStore>();
    let stream = StateStream::default();
    let mut owner = Owner {
        focus: Some(AgentFocus {
            window_focused: false,
            visible_leaves: BTreeSet::new(),
            focused_leaf: None,
            assistant_visible: false,
        }),
        ..Owner::default()
    };
    let mut route = |leaf_id| {
        let update = Update {
            notification: Some(NotificationIntent::terminal(
                "codex",
                NotificationKind::Attention,
                None,
                leaf_id,
                None,
            )),
            ..Update::default()
        };
        owner.commit(&stream, "main", update, 0, || {
            agent_notification::settings(app.handle())
        })
    };

    assert!(route(1).unwrap().sound);
    store
        .update(Map::from_iter([(
            "agentNotificationSound".into(),
            Value::Bool(false),
        )]))
        .unwrap();
    assert!(!route(2).unwrap().sound);
    store
        .update(Map::from_iter([(
            "agentNotifications".into(),
            Value::Bool(false),
        )]))
        .unwrap();
    assert!(route(3).is_none());
}

#[test]
fn title_survives_snapshot_reset_and_window_reload() {
    let stream = StateStream::default();
    initialize(&stream);
    let hub = stream.test_hub();
    let mut owner = Owner::default();
    owner.agents.open(9, Some(3), Some(5));
    signal_for(&mut owner, &stream, SignalKind::Started, 0);
    let update = owner.agents.set_title(9, "Check cache".into());
    publish(&stream, "main", &owner.agents, update);
    for _ in 0..2 {
        hub.open_window("main");
        hub.set_subscribed("main", ENTITIES.into(), true).unwrap();
        for _ in 0..2 {
            let response = hub.begin_poll("main", 0).unwrap().timeout().unwrap();
            assert!(response.snapshot);
            let Change::Replace(entities) = &response.frames[0].change else {
                panic!("expected agents snapshot");
            };
            assert_eq!(entities["9"]["title"], "Check cache");
        }
        hub.close_window("main");
    }
}

#[test]
fn only_a_person_leaving_the_agent_ends_what_can_be_continued() {
    let open = |key: Option<&str>| Some((3, key.map(str::to_owned)));
    let told = |before, after, closed, quitting| match pane_session(before, after, closed, quitting)
    {
        Some((3, PaneSession::Running(key))) => key,
        Some((3, PaneSession::Left)) => "left".into(),
        Some((3, PaneSession::Interrupted)) => "interrupted".into(),
        Some(_) => panic!("wrong pane"),
        None => "nothing".into(),
    };
    let key = Some("claude:a");
    assert_eq!(told(None, open(key), false, false), "claude:a");
    // Not proven yet, so nothing is saved for it.
    assert_eq!(told(None, open(None), false, false), "nothing");
    assert_eq!(told(open(key), None, false, false), "left");
    assert_eq!(told(open(key), None, false, true), "nothing");
    assert_eq!(told(open(key), None, true, false), "interrupted");
    assert_eq!(told(open(key), None, true, true), "interrupted");
}
