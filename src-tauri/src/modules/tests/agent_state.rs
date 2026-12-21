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
fn window_snapshot_selection_expires_on_provider_and_pty_replacement() {
    use terax_control_protocol::hook::{AgentName, HookFacts, HookKind, PermissionInfo};
    use terax_state::agents::{reducer::AgentState, SessionFacts, SessionRun};

    fn capture(model: &WindowAgents, pane: &serde_json::Value) -> SessionRun {
        model
            .session_run(
                serde_json::from_value(pane["ptyId"].clone()).unwrap(),
                pane["session"]["startedAt"].as_u64().unwrap(),
            )
            .unwrap()
    }

    fn select<'a>(
        model: &'a WindowAgents,
        run: SessionRun,
        pane: &serde_json::Value,
    ) -> Option<SessionFacts<'a>> {
        model.selected_session(
            run,
            serde_json::from_value(pane["leafId"].clone()).unwrap(),
            serde_json::from_value(pane["tabId"].clone()).unwrap(),
            AgentName::parse(pane["session"]["agent"].as_str().unwrap()),
            pane["session"]["sessionId"].as_str(),
        )
    }

    let stream = StateStream::default();
    initialize(&stream);
    let hub = stream.test_hub();
    let snapshot = |label: &str| {
        hub.open_window(label);
        hub.set_subscribed(label, ENTITIES.into(), true).unwrap();
        let frame = hub
            .begin_poll(label, 0)
            .unwrap()
            .timeout()
            .unwrap()
            .frames
            .pop()
            .unwrap();
        let Change::Replace(entities) = frame.change else {
            panic!("missing agent snapshot");
        };
        entities
    };
    let mut owner = Owner::default();
    owner.agents.open(9, Some(3), Some(5));
    let publish_hook = |owner: &mut Owner, pty, session: &str, kind, at| {
        let mut facts = HookFacts::new(kind);
        facts.session_id = Some(session.into());
        if kind == HookKind::PermissionRequest {
            facts.permission = Some(PermissionInfo {
                request_id: Some("pending".into()),
                ..Default::default()
            });
        }
        let event = AgentEvent {
            pane_id: 3,
            pty_id: pty,
            agent: AgentName::Codex,
            facts,
            at,
        };
        let update = owner.agents.apply(pty, ModelEvent::Hook(&event), at);
        owner.commit(&stream, "main", update, at, NotificationSettings::default);
    };
    publish_hook(&mut owner, 9, "first", HookKind::Stop, 10);
    let initial = snapshot("main");
    let first_run = capture(&owner.agents, &initial["9"]);
    assert_eq!(snapshot("other"), serde_json::json!({}));
    assert_eq!(
        select(&owner.agents, first_run, &initial["9"])
            .unwrap()
            .last_stop,
        Some((AgentState::Done, 10))
    );
    assert!(select(&Owner::default().agents, first_run, &initial["9"]).is_none());
    publish_hook(&mut owner, 9, "second", HookKind::SessionStart, 11);
    assert!(select(&owner.agents, first_run, &initial["9"]).is_none());
    publish_hook(&mut owner, 9, "second", HookKind::PermissionRequest, 12);
    let second = snapshot("main");
    let second_run = capture(&owner.agents, &second["9"]);
    publish_hook(&mut owner, 9, "first", HookKind::Stop, 13);
    assert_eq!(snapshot("main"), second);
    assert!(select(&owner.agents, first_run, &initial["9"]).is_none());
    let waiting = select(&owner.agents, second_run, &second["9"]).unwrap();
    assert_eq!(waiting.state, AgentState::NeedsApproval);
    assert_eq!(waiting.last_hook, Some((HookKind::PermissionRequest, 12)));
    assert_eq!(waiting.last_stop, None);
    assert_eq!(waiting.pending_permissions.len(), 1);
    assert_eq!(waiting.pending_permissions[0].request_id, Some("pending"));

    owner.agents.open(10, Some(3), Some(5));
    publish_hook(&mut owner, 10, "second", HookKind::Prompt, 14);
    publish_hook(&mut owner, 9, "second", HookKind::Stop, 15);
    assert!(select(&owner.agents, second_run, &second["9"]).is_none());
    let latest = snapshot("main");
    let run = capture(&owner.agents, &latest["10"]);
    let current = select(&owner.agents, run, &latest["10"]).unwrap();
    assert_eq!(current.last_hook, Some((HookKind::Prompt, 14)));
    assert_eq!(current.last_stop, None);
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
