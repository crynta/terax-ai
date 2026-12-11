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
fn routing_uses_facts_from_the_owning_shell_and_publishes_native_history_once() {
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
    assert_eq!(summary["unreadCount"], 1);
    assert_eq!(summary["badge"], 1);
    assert_eq!(summary["history"][0]["leafId"], 3);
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
