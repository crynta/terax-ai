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

#[test]
fn returning_after_an_hour_preserves_the_current_approval_and_claimed_review() {
    use serde_json::json;
    use terax_control_protocol::hook::{normalize, AgentName, HookFacts, HookKind, PermissionInfo};
    use terax_state::agents::policy::NotificationKind;

    const HOUR: u64 = 3_600_000;
    let stream = StateStream::default();
    initialize(&stream);
    let mut owner = Owner {
        focus: Some(AgentFocus {
            window_focused: false,
            visible_leaves: BTreeSet::new(),
            focused_leaf: None,
            assistant_visible: false,
        }),
        ..Owner::default()
    };
    for (pty, tab) in [(1, 7), (2, 7), (3, 8), (9, 8)] {
        owner.agents.open(pty, Some(10 + pty), Some(tab));
    }
    let update = owner.agents.register_managed(ManagedRegistration {
        leaf_id: 11,
        tab_id: 7,
        session_id: "lead".into(),
        task: String::new(),
        cwd: None,
        max_rounds: None,
    });
    publish(&stream, "main", &owner.agents, update);

    let hook = |pty_id: u32, kind, at| AgentEvent {
        pane_id: 10 + pty_id,
        pty_id,
        agent: if pty_id == 9 {
            AgentName::Codex
        } else {
            AgentName::Claude
        },
        facts: HookFacts {
            session_id: (kind != HookKind::PermissionResolved).then(|| format!("worker-{pty_id}")),
            ..HookFacts::new(kind)
        },
        at,
    };
    let permission = |pty, id: &str, outcome: Option<&str>, at| {
        let kind = if outcome.is_some() {
            HookKind::PermissionResolved
        } else {
            HookKind::PermissionRequest
        };
        let mut event = hook(pty, kind, at);
        event.facts.decision_capable = outcome.is_none();
        event.facts.permission = Some(PermissionInfo {
            request_id: Some(id.into()),
            tool: "Read".into(),
            outcome: outcome.map(str::to_owned),
            ..Default::default()
        });
        event
    };
    let deliver = |owner: &mut Owner, event: &AgentEvent, now| {
        let update = owner
            .agents
            .apply(event.pty_id, ModelEvent::Hook(event), now);
        owner.commit(&stream, "main", update, now, NotificationSettings::default)
    };
    let emit = |owner: &mut Owner, event: &AgentEvent| deliver(owner, event, event.at);
    let reconnect = || {
        let hub = stream.test_hub();
        hub.open_window("main");
        hub.set_subscribed("main", ENTITIES.into(), true).unwrap();
        let mut batch = hub.begin_poll("main", 0).unwrap().timeout().unwrap();
        let Change::Replace(entities) = batch.frames.pop().unwrap().change else {
            panic!("missing agent snapshot")
        };
        entities
    };

    for pty in [1, 2, 3, 9] {
        emit(&mut owner, &hook(pty, HookKind::Prompt, 1));
    }
    let mut failure = hook(3, HookKind::StopFailure, 100);
    failure.facts = normalize(
        AgentName::Claude,
        "StopFailure",
        &json!({"session_id":"worker-3","error":"rate_limit"}),
    )
    .unwrap();
    assert_eq!(failure.facts.reason.as_deref(), Some("rate_limit"));
    failure.facts.message = None;
    let error = emit(&mut owner, &failure).unwrap();
    assert_eq!(error.notification.target.kind, NotificationKind::Error);
    assert_eq!(reconnect()["3"]["session"]["state"], "error");
    emit(&mut owner, &hook(3, HookKind::Prompt, 200));
    assert_eq!(reconnect()["3"]["session"]["state"], "working");
    emit(&mut owner, &hook(3, HookKind::Stop, 300));

    emit(&mut owner, &permission(9, "lost", None, 400));
    let gone = permission(9, "lost", Some("agent-gone"), 500);
    assert!(emit(&mut owner, &gone).is_none());
    assert_eq!(reconnect()["9"]["session"]["state"], "working");
    assert!(signal_for(&mut owner, &stream, SignalKind::Exited, 600).is_none());
    let expired = owner.agents.expire(HOUR - 10_000);
    publish(&stream, "main", &owner.agents, expired);

    let old = permission(2, "old", None, HOUR - 9_000);
    emit(&mut owner, &old);
    assert_eq!(reconnect()["2"]["session"]["turn"], 1);
    emit(&mut owner, &hook(2, HookKind::Prompt, HOUR - 5_000));
    let current = permission(2, "open", None, HOUR - 4_000);
    let effect = emit(&mut owner, &current).unwrap();
    assert_eq!(effect.delivery, NotificationDelivery::Native);
    let target = effect.notification.target;
    assert_eq!(target.kind, NotificationKind::Attention);
    assert_eq!((target.tab_id, target.leaf_id), (Some(7), 12));

    let finished = hook(1, HookKind::Stop, HOUR - 1_000);
    emit(&mut owner, &finished);
    assert!(owner.agents.take_reviews("other").1.is_empty());
    let (update, reviews) = owner.agents.take_reviews("lead");
    assert_eq!(reviews.len(), 1);
    assert_eq!(reviews[0].leaf_id, 11);
    assert_eq!(reviews[0].session_id, "lead");
    publish(&stream, "main", &owner.agents, update);

    let late = permission(2, "old", Some("deny"), HOUR);
    emit(&mut owner, &late);
    let returned = reconnect();
    let waiting = &returned["2"]["session"];
    assert_eq!(waiting["sessionId"], "worker-2");
    assert_eq!(waiting["turn"], 2);
    assert_eq!(waiting["waitingReason"], "permission");
    assert_eq!(waiting["state"], "needs-approval");
    assert_eq!(waiting["pendingPermissions"].as_array().unwrap().len(), 1);
    assert_eq!(waiting["pendingPermissions"][0]["requestId"], "open");
    assert_eq!(returned["1"]["managed"]["reviewedAtRound"], 0);
    assert_eq!(returned["1"]["managed"]["pendingReview"], false);
    assert_eq!(returned["3"]["session"]["turn"], 2);
    assert_eq!(returned["3"]["session"]["state"], "done");
    assert_eq!(returned["3"]["activity"], "idle");
    assert!(returned.get("9").is_none());

    let queue = owner.agents.summary().attention_queue;
    assert!(deliver(&mut owner, &finished, HOUR + 1).is_none());
    assert!(deliver(&mut owner, &late, HOUR + 2).is_none());
    assert!(owner.agents.take_reviews("lead").1.is_empty());
    assert_eq!(owner.agents.summary().attention_queue, queue);
    assert_eq!(reconnect(), returned);

    assert_eq!(&reconnect()["2"]["session"], waiting);
    assert!(owner.agents.summary().attention_queue.contains(&2));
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
