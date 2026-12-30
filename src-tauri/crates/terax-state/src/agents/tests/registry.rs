use super::*;
use reducer::SignalKind::*;
use terax_control_protocol::hook::{AgentEvent, AgentName, HookFacts, PermissionInfo};

fn signal(model: &mut WindowAgents, id: u32, kind: SignalKind, at: u64) -> Update {
    model.apply(
        id,
        ModelEvent::Signal {
            id,
            kind,
            agent: (kind == Started).then_some("codex"),
            at,
        },
        at,
    )
}

fn start(model: &mut WindowAgents, id: u32) {
    assert!(model
        .open(id, Some(id + 10), Some(2))
        .entities
        .upsert
        .is_empty());
    let change = signal(model, id, Started, 10);
    let entity = &change.entities.upsert[&id.to_string()];
    assert_eq!(entity["activity"], "idle");
    assert_eq!(entity["session"]["paneId"], id + 10);
    assert!(entity["session"]["attentionSince"].is_null());
}

#[test]
fn attention_ranking_and_latest_waiting_shortcut_follow_session_transitions() {
    let mut model = WindowAgents::default();
    assert!(signal(&mut model, 42, Working, 0)
        .entities
        .upsert
        .is_empty());
    start(&mut model, 1);
    start(&mut model, 2);
    signal(&mut model, 1, Attention, 100);
    signal(&mut model, 2, Attention, 200);
    assert_eq!(model.summary().next_waiting, Some(2));
    assert_eq!(model.summary().attention_queue, [1, 2]);
    assert_eq!(model.summary().waiting_count, 2);
    assert_eq!(model.tab_activity(&[2]), Some((Activity::Attention, None)));
    signal(&mut model, 1, Working, 300);
    assert!(signal(&mut model, 1, Working, 301)
        .entities
        .upsert
        .is_empty());
    assert_eq!(model.summary().attention_queue, [2]);
    signal(&mut model, 1, Attention, 400);
    assert_eq!(model.summary().next_waiting, Some(1));
    assert_eq!(model.summary().attention_queue, [2, 1]);
}

#[test]
fn tab_activity_selects_only_supplied_ptys_and_a_finished_turn_is_idle() {
    let mut model = WindowAgents::default();
    start(&mut model, 1);
    start(&mut model, 2);
    start(&mut model, 3);
    signal(&mut model, 1, Working, 15);
    signal(&mut model, 2, Finished, 20);
    signal(&mut model, 3, Attention, 30);
    assert_eq!(
        model.tab_activity(&[1, 2, 3]),
        Some((Activity::Attention, None))
    );
    assert_eq!(
        model.tab_activity(&[1, 2]),
        Some((Activity::Working, Some("codex")))
    );
    assert_eq!(
        model.tab_activity(&[2]),
        Some((Activity::Idle, Some("codex")))
    );
    assert!(model.tab_activity(&[4]).is_none());
    signal(&mut model, 3, Exited, 50);
    assert!(model.tab_activity(&[3]).is_none());
    assert!(model.close(3).entities.upsert.is_empty());
    assert!(signal(&mut model, 3, Started, 60)
        .entities
        .upsert
        .is_empty());
}

#[test]
fn codex_native_error_clears_work_on_its_pane_without_supplying_an_identity() {
    let mut model = WindowAgents::default();
    for id in [1, 2] {
        start(&mut model, id);
        signal(&mut model, id, Working, 15);
    }
    let update = signal(&mut model, 1, Error, 20);
    let first = &update.entities.upsert["1"];
    assert_eq!(first["activity"], "attention");
    assert_eq!(first["session"]["state"], "error");
    assert!(first["session"]["sessionId"].is_null());
    assert_eq!(
        update.notification.unwrap().target.kind,
        NotificationKind::Error
    );
    assert_eq!(
        model.tab_activity(&[2]),
        Some((Activity::Working, Some("codex")))
    );
    signal(&mut model, 1, Working, 25);
    let done = signal(&mut model, 1, CodexDone, 30);
    assert_eq!(done.entities.upsert["1"]["activity"], "idle");
    assert_eq!(done.entities.upsert["1"]["session"]["state"], "done");
}

#[test]
fn busy_pane_publishes_only_the_current_tool_and_keeps_completion_state() {
    use terax_control_protocol::hook::ToolInfo;
    let mut model = WindowAgents::default();
    model.open(1, Some(11), Some(2));
    let mut event = AgentEvent {
        pane_id: 11,
        pty_id: 1,
        agent: AgentName::Claude,
        facts: HookFacts::new(HookKind::Prompt),
        at: 1,
    };
    event.facts.message = Some("p".repeat(2048));
    event.facts.transcript_path = Some("/project/transcript.jsonl".into());
    model.apply(1, ModelEvent::Hook(&event), 1);
    event.facts = HookFacts::new(HookKind::ToolStart);
    for n in 1..=64 {
        event.at += 1;
        event.facts.tool = Some(ToolInfo {
            id: Some(format!("tool-{n}")),
            name: "mcp__terax__agent_send".into(),
            input_preview: "x".repeat(2000),
            error: false,
        });
        let update = model.apply(1, ModelEvent::Hook(&event), event.at);
        let row = &update.entities.upsert["1"]["session"];
        assert_eq!(row["currentTool"]["id"], format!("tool-{n}"));
        for field in ["runningTools", "lastPrompt", "transcriptPath"] {
            assert!(row.get(field).is_none());
        }
        assert!(serde_json::to_vec(&update.entities).unwrap().len() < 3000);
    }
    assert_eq!(
        model.session_panes().next().unwrap().0.running_tools.len(),
        64
    );
    event.facts.kind = HookKind::ToolEnd;
    let update = model.apply(1, ModelEvent::Hook(&event), 70);
    assert_eq!(
        update.entities.upsert["1"]["session"]["currentTool"]["id"],
        "tool-63"
    );
}

#[test]
fn bound_hook_and_decision_drive_the_same_entity_and_ignore_osc_repeats() {
    let mut model = WindowAgents::default();
    start(&mut model, 2);
    let mut event = AgentEvent {
        pane_id: 11,
        pty_id: 2,
        agent: AgentName::Claude,
        facts: HookFacts::new(HookKind::PermissionRequest),
        at: 30,
    };
    event.facts.permission = Some(PermissionInfo {
        request_id: Some("request".into()),
        ..Default::default()
    });
    assert!(model
        .apply(2, ModelEvent::Hook(&event), 30)
        .entities
        .upsert
        .is_empty());
    event.pane_id = 12;
    let change = model.apply(2, ModelEvent::Hook(&event), 30);
    assert_eq!(
        change.notification.unwrap().target.kind,
        NotificationKind::Attention
    );
    assert_eq!(
        change.entities.upsert["2"]["session"]["state"],
        "needs-approval"
    );
    for kind in [Finished, CodexDone, Error, Idle] {
        assert!(signal(&mut model, 2, kind, 31).entities.upsert.is_empty());
    }
    assert_eq!(model.summary().attention_queue, [2]);
    event.facts.kind = HookKind::PermissionResolved;
    event.facts.permission.as_mut().unwrap().outcome = Some("allow".into());
    event.at = 33;
    let change = model.apply(2, ModelEvent::Hook(&event), 33);
    assert_eq!(change.entities.upsert["2"]["session"]["state"], "working");
    assert!(change.notification.is_none());
    assert!(model.summary().attention_queue.is_empty());
}

#[test]
fn managed_leaf_before_spawn_is_moved_to_the_live_pty_and_survives_an_old_close() {
    let mut model = WindowAgents::default();
    let changes = model.register_managed(ManagedRegistration {
        leaf_id: 12,
        tab_id: 2,
        session_id: "chat".into(),
        task: "check".into(),
        cwd: None,
        max_rounds: None,
    });
    assert!(changes.entities.upsert.contains_key("leaf:12"));
    let changes = model.open(2, Some(12), Some(2));
    assert!(changes.entities.remove.contains("leaf:12"));
    assert_eq!(changes.entities.upsert["2"]["managed"]["phase"], "spawning");
    model.open(3, Some(12), Some(2));
    model.close(2);
    signal(&mut model, 3, Started, 100);
    let change = signal(&mut model, 3, Finished, 200);
    assert_eq!(
        change.entities.upsert["3"]["managed"]["pendingReview"],
        true
    );
    assert!(model.take_reviews("other").1.is_empty());
    assert_eq!(model.take_reviews("chat").1.len(), 1);
    assert!(model.take_reviews("chat").1.is_empty());
    assert!(model.close(3).entities.remove.contains("3"));
}

#[test]
fn local_status_counts_as_active_and_waiting() {
    let mut model = WindowAgents::default();
    model.local_status(LocalRunStatus::Thinking, None);
    assert_eq!(model.summary().active_count, 1);
    assert!(
        !model
            .local_status(LocalRunStatus::Streaming, None)
            .summary_changed
    );
    model.local_status(LocalRunStatus::AwaitingApproval, None);
    assert_eq!(model.summary().waiting_count, 1);
    model.local_status(LocalRunStatus::Idle, None);
    let summary = model.summary();
    assert_eq!((summary.active_count, summary.waiting_count), (0, 0));
}

#[test]
fn unnamed_idle_terminal_has_no_icon_and_another_working_terminal_can_supply_one() {
    let mut model = WindowAgents::default();
    model.open(1, Some(1), None);
    model.apply(
        1,
        ModelEvent::Signal {
            id: 1,
            kind: Started,
            agent: None,
            at: 0,
        },
        0,
    );
    assert_eq!(model.tab_activity(&[1]), None);
    start(&mut model, 2);
    signal(&mut model, 2, Working, 11);
    assert_eq!(
        model.tab_activity(&[1, 2]),
        Some((Activity::Working, Some("codex")))
    );
}

#[test]
fn an_idle_hook_does_not_hide_an_open_request() {
    let mut model = WindowAgents::default();
    start(&mut model, 2);
    let mut event = AgentEvent {
        pane_id: 12,
        pty_id: 2,
        agent: AgentName::Claude,
        facts: HookFacts::new(HookKind::PermissionRequest),
        at: 10,
    };
    assert!(model
        .apply(2, ModelEvent::Hook(&event), 10)
        .notification
        .is_some());
    event.at = 12;
    event.facts = HookFacts::new(HookKind::Notification);
    event.facts.notification_type = Some("idle_prompt".into());
    let update = model.apply(2, ModelEvent::Hook(&event), 12);
    assert!(update.notification.is_none());
    assert_eq!(model.tab_activity(&[2]), Some((Activity::Attention, None)));
    event.at = 13;
    event.facts = HookFacts::new(HookKind::PermissionRequest);
    let update = model.apply(2, ModelEvent::Hook(&event), 13);
    assert!(update.notification.is_some());
    assert_eq!(update.entities.upsert["2"]["activity"], "attention");
}

#[test]
fn closing_replacement_first_restores_the_previous_managed_terminal() {
    let mut model = WindowAgents::default();
    model.register_managed(ManagedRegistration {
        leaf_id: 12,
        tab_id: 2,
        session_id: "chat".into(),
        task: "check".into(),
        cwd: None,
        max_rounds: None,
    });
    model.open(2, Some(12), Some(2));
    signal(&mut model, 2, Started, 10);
    model.open(3, Some(12), Some(2));
    let change = model.close(3);
    assert!(change.entities.remove.contains("3"));
    assert_eq!(change.entities.upsert["2"]["managed"]["phase"], "spawning");
    assert!(signal(&mut model, 2, Finished, 20).review_queued);
    assert_eq!(model.take_reviews("chat").1.len(), 1);
    model.close(2);
    assert!(!model.managed.contains_key(&12));
}

#[test]
fn a_hook_admitted_before_handoff_queues_review_on_the_replacement() {
    let mut model = WindowAgents::default();
    model.register_managed(ManagedRegistration {
        leaf_id: 12,
        tab_id: 2,
        session_id: "chat".into(),
        task: "check".into(),
        cwd: None,
        max_rounds: None,
    });
    model.open(2, Some(12), Some(2));
    signal(&mut model, 2, Started, 10);
    model.open(3, Some(12), Some(2));
    assert!(!signal(&mut model, 2, Finished, 20).review_queued);

    let event = AgentEvent {
        pane_id: 12,
        pty_id: 2,
        agent: AgentName::Claude,
        facts: HookFacts::new(HookKind::Stop),
        at: 21,
    };
    let update = model.apply(2, ModelEvent::Hook(&event), 21);
    assert!(update.review_queued);
    assert_eq!(
        update.entities.upsert["3"]["managed"]["pendingReview"],
        true
    );
    assert_eq!(model.take_reviews("chat").1.len(), 1);
}

#[test]
fn native_registration_binds_the_session_to_the_current_tab_and_pty() {
    let mut model = WindowAgents::default();
    model.open(4, Some(10), Some(1));
    model.open(5, Some(10), Some(2));
    let registration = |tab_id| ManagedRegistration {
        leaf_id: 10,
        tab_id,
        session_id: "supervisor".into(),
        task: "write a test".into(),
        cwd: None,
        max_rounds: None,
    };

    assert!(model.register_running_managed(4, registration(1)).is_none());
    assert!(model.register_running_managed(5, registration(1)).is_none());
    signal(&mut model, 5, Started, 1);
    signal(&mut model, 5, Finished, 2);
    let update = model.register_running_managed(5, registration(2)).unwrap();
    assert!(update.review_queued);
    assert_eq!(
        model.managed_status(5, 10, "supervisor").unwrap().phase,
        ManagedPhase::Reviewing
    );
    assert!(model.managed_status(5, 10, "other").is_none());
    model.bump_round(10);
    assert_eq!(
        model.managed_status(5, 10, "supervisor").unwrap().phase,
        ManagedPhase::Working
    );
    model.close(5);
    assert!(model.managed_status(5, 10, "supervisor").is_none());
}

#[test]
fn title_changes_only_the_live_entity_and_ends_with_the_agent() {
    let mut model = WindowAgents::default();
    model.open(1, Some(11), Some(2));
    assert!(model
        .set_title(1, "shell".into())
        .entities
        .upsert
        .is_empty());
    let first = signal(&mut model, 1, Started, 1);
    assert_eq!(
        first.entities.upsert["1"].get("title"),
        Some(&serde_json::Value::Null)
    );
    let change = model.set_title(1, "Run tests".into());
    assert_eq!(change.entities.upsert["1"]["title"], "Run tests");
    assert_eq!(
        change.entities.upsert["1"]["session"],
        first.entities.upsert["1"]["session"]
    );
    assert!(!change.summary_changed && !change.schedule_expiry && change.notification.is_none());
    assert!(model
        .set_title(1, "Run tests".into())
        .entities
        .upsert
        .is_empty());
    assert_eq!(
        signal(&mut model, 1, Finished, 2).entities.upsert["1"]["title"],
        "Run tests"
    );
    assert!(signal(&mut model, 1, Exited, 3)
        .entities
        .remove
        .contains("1"));
    assert!(model.set_title(1, "late".into()).entities.upsert.is_empty());
    assert_eq!(
        signal(&mut model, 1, Started, 4).entities.upsert["1"]["title"],
        serde_json::Value::Null
    );
}

#[test]
fn hook_folder_is_a_fallback_filter_and_never_derived_from_the_title() {
    let mut model = WindowAgents::default();
    model.open(1, Some(11), Some(2));
    let mut event = AgentEvent {
        pane_id: 11,
        pty_id: 1,
        agent: AgentName::Claude,
        facts: HookFacts::new(HookKind::SessionStart),
        at: 1,
    };
    event.facts.cwd = Some(r"C:\work\Project".into());
    model.apply(1, ModelEvent::Hook(&event), 1);
    assert!(model
        .set_title(1, "project".into())
        .entities
        .upsert
        .is_empty());
    let change = model.set_title(1, "Fix the parser".into());
    assert_eq!(
        change.entities.upsert["1"]["session"]["cwd"],
        r"C:\work\Project"
    );
    assert_eq!(change.entities.upsert["1"]["title"], "Fix the parser");
}

#[test]
fn launch_without_evidence_settles_silently_and_never_counts_as_work() {
    for name in ["claude", "codex", "gemini", "pi", "opencode", "grok"] {
        let mut model = WindowAgents::default();
        model.open(1, Some(11), Some(2));
        let launch = model.apply(
            1,
            ModelEvent::Signal {
                id: 1,
                kind: Started,
                agent: Some(name),
                at: 100,
            },
            10,
        );
        assert_eq!(launch.entities.upsert["1"]["session"]["state"], "starting");
        assert_eq!(model.tab_activity(&[1]), Some((Activity::Idle, Some(name))));
        assert_eq!(model.summary().active_count, 0);
        assert!(launch.notification.is_none());
        let expiry = model.expire(1010);
        assert_eq!(expiry.entities.upsert["1"]["session"]["state"], "idle");
        assert_eq!(model.summary().waiting_count, 0);
        assert!(expiry.notification.is_none());
        assert_eq!(model.next_expiry(), None);
        signal(&mut model, 1, Working, 1500);
        assert_eq!(model.summary().active_count, 1);
        assert_eq!(
            model.tab_activity(&[1]),
            Some((Activity::Working, Some(name)))
        );
    }
}

#[test]
fn native_idle_and_approval_update_the_bell_without_finishing_a_turn() {
    let mut model = WindowAgents::default();
    start(&mut model, 1);
    signal(&mut model, 1, Working, 100);
    assert!(model.expire(1010).entities.upsert.is_empty());
    assert_eq!(model.summary().active_count, 1);
    let ask = signal(&mut model, 1, Approval, 1500);
    assert_eq!(
        ask.notification.unwrap().target.kind,
        NotificationKind::Attention
    );
    assert_eq!(model.summary().waiting_count, 1);
    let idle = signal(&mut model, 1, Idle, 1600);
    assert!(idle.notification.is_none());
    assert_eq!(model.summary().active_count, 0);
    assert_eq!(model.summary().waiting_count, 0);
    assert_eq!(
        model.tab_activity(&[1]),
        Some((Activity::Idle, Some("codex")))
    );
}

#[test]
fn discovery_title_wins_over_osc_without_changing_the_agent() {
    let mut model = WindowAgents::default();
    model.open(1, Some(11), Some(2));
    signal(&mut model, 1, Started, 1);
    let resolve = |_: &_| Some(("claude:session".into(), "Provider".into()));
    let updated = model.session_titles(resolve);
    assert_eq!(updated.entities.upsert["1"]["title"], "Provider");
    assert!(!updated.summary_changed && updated.notification.is_none());
    assert!(model.session_titles(resolve).entities.upsert.is_empty());
    assert_eq!(
        model.set_title(1, "OSC".into()).entities.upsert["1"]["title"],
        "Provider"
    );
    assert_eq!(
        model.session_titles(|_| None).entities.upsert["1"]["title"],
        "OSC"
    );
}

fn approval_event(kind: HookKind, session: Option<&str>, at: u64) -> AgentEvent {
    let mut facts = HookFacts::new(kind);
    facts.session_id = session.map(str::to_owned);
    AgentEvent {
        pane_id: 12,
        pty_id: 2,
        agent: AgentName::Claude,
        facts,
        at,
    }
}

#[test]
fn a_second_conflicting_notice_protects_the_pending_request_until_its_own_time() {
    let mut model = WindowAgents::default();
    model.open(2, Some(12), Some(3));
    let mut request = approval_event(HookKind::PermissionRequest, Some("a"), 10);
    request.facts.permission = Some(PermissionInfo {
        request_id: Some("d1".into()),
        ..Default::default()
    });
    model.apply(2, ModelEvent::Hook(&request), 10);
    let mut notice = approval_event(HookKind::Notification, Some("b"), 9);
    notice.facts.notification_type = Some("permission_prompt".into());
    let outdated = model.apply(2, ModelEvent::Hook(&notice), 11);
    assert!(outdated.entities.upsert.is_empty());
    assert!(outdated.notification.is_none());
    notice.at = 20;
    model.apply(2, ModelEvent::Hook(&notice), 20);
    let mut idle = approval_event(HookKind::Notification, Some("b"), 21);
    idle.facts.notification_type = Some("idle_prompt".into());
    assert!(model
        .apply(2, ModelEvent::Hook(&idle), 21)
        .notification
        .is_none());
    notice.at = 30;
    let second = model.apply(2, ModelEvent::Hook(&notice), 30);
    for kind in [HookKind::SessionStart, HookKind::Prompt] {
        for at in [25, 30] {
            let late = approval_event(kind, Some("c"), at);
            let ignored = model.apply(2, ModelEvent::Hook(&late), 31);
            assert!(ignored.entities.upsert.is_empty(), "{kind:?} at {at}");
        }
    }
    assert_eq!(
        second.notification.unwrap().target.kind,
        NotificationKind::Attention
    );
    let entity = &second.entities.upsert["2"];
    assert_eq!(entity["activity"], "attention");
    assert_eq!(
        entity["session"]["pendingPermissions"][0]["requestId"],
        "d1"
    );
    assert_eq!(entity["session"]["attentionSince"], 10);
    for at in [20, 30] {
        notice.at = at;
        assert!(model
            .apply(2, ModelEvent::Hook(&notice), 33)
            .notification
            .is_none());
    }
    assert_eq!(model.tab_activity(&[2]).unwrap().0, Activity::Attention);
    let next = approval_event(HookKind::SessionStart, Some("c"), 34);
    let resumed = model.apply(2, ModelEvent::Hook(&next), 34);
    assert_eq!(resumed.entities.upsert["2"]["session"]["sessionId"], "c");
    assert_eq!(resumed.entities.upsert["2"]["session"]["state"], "idle");
}

#[test]
fn conflicting_notice_alerts_without_repeating_a_resolved_request() {
    let mut model = WindowAgents::default();
    model.open(2, Some(12), Some(3));
    let mut request = approval_event(HookKind::PermissionRequest, Some("a"), 10);
    request.facts.permission = Some(PermissionInfo {
        request_id: Some("d1".into()),
        ..Default::default()
    });
    model.apply(2, ModelEvent::Hook(&request), 10);

    let mut notice = approval_event(HookKind::Notification, Some("a"), 12);
    notice.facts.notification_type = Some("permission_prompt".into());
    let same = model.apply(2, ModelEvent::Hook(&notice), 12);
    assert!(same.notification.is_none());
    assert_eq!(same.entities.upsert["2"]["activity"], "attention");

    notice.at = 13;
    notice.facts.session_id = Some("b".into());
    let first = model.apply(2, ModelEvent::Hook(&notice), 13);
    let target = first.notification.unwrap().target;
    assert_eq!(target.kind, NotificationKind::Attention);
    assert_eq!(target.agent, "agent");
    assert_eq!(first.entities.upsert["2"]["activity"], "attention");

    for kind in [HookKind::Prompt, HookKind::SessionStart] {
        for at in [12, 13] {
            let delayed = approval_event(kind, Some("c"), at);
            let update = model.apply(2, ModelEvent::Hook(&delayed), 14);
            assert!(update.entities.upsert.is_empty(), "{kind:?} at {at}");
            assert!(update.notification.is_none());
            assert!(!update.review_queued);
        }
    }

    let early = approval_event(HookKind::Prompt, Some("a"), 14);
    assert!(model
        .apply(2, ModelEvent::Hook(&early), 14)
        .entities
        .upsert
        .is_empty());
    request.at = 14;
    request.facts.kind = HookKind::PermissionResolved;
    request.facts.permission.as_mut().unwrap().outcome = Some("deny".into());
    let reply = model.apply(2, ModelEvent::Hook(&request), 14);
    assert!(reply.notification.is_none());
    let entity = &reply.entities.upsert["2"];
    assert_eq!(entity["activity"], "attention");
    assert_eq!(entity["session"]["agent"], "agent");
    assert_eq!(entity["session"]["state"], "needs-approval");
    assert_eq!(entity["session"]["attentionSince"], 10);

    notice.at = 16;
    let duplicate = model.apply(2, ModelEvent::Hook(&notice), 16);
    assert!(duplicate.notification.is_none());
    assert_eq!(model.tab_activity(&[2]).unwrap().0, Activity::Attention);
    let next = approval_event(HookKind::Prompt, Some("a"), 17);
    let resumed = model.apply(2, ModelEvent::Hook(&next), 17);
    assert_eq!(resumed.entities.upsert["2"]["session"]["state"], "working");
}

#[test]
fn a_delayed_stop_cannot_acknowledge_a_new_notice_without_a_request_id() {
    let mut model = WindowAgents::default();
    model.open(2, Some(12), Some(3));
    let mut notice = approval_event(HookKind::Notification, Some("a"), 30);
    notice.facts.notification_type = Some("permission_prompt".into());
    model.apply(2, ModelEvent::Hook(&notice), 30);
    for at in [29, 30] {
        let late = approval_event(HookKind::Stop, Some("a"), at);
        assert!(model
            .apply(2, ModelEvent::Hook(&late), 31)
            .entities
            .upsert
            .is_empty());
    }
    let prompt = approval_event(HookKind::Prompt, Some("a"), 32);
    let resumed = model.apply(2, ModelEvent::Hook(&prompt), 32);
    assert_eq!(resumed.entities.upsert["2"]["session"]["state"], "working");
}

#[test]
fn a_managed_stop_queues_review_without_answering_a_pending_request() {
    let mut model = WindowAgents::default();
    model.open(2, Some(12), Some(3));
    model
        .register_running_managed(
            2,
            ManagedRegistration {
                leaf_id: 12,
                tab_id: 3,
                session_id: "chat".into(),
                task: "check".into(),
                cwd: None,
                max_rounds: None,
            },
        )
        .unwrap();
    let mut request = approval_event(HookKind::PermissionRequest, Some("live"), 10);
    request.facts.permission = Some(PermissionInfo {
        request_id: Some("d1".into()),
        ..Default::default()
    });
    model.apply(2, ModelEvent::Hook(&request), 10);
    let mut notice = approval_event(HookKind::Notification, Some("other"), 20);
    notice.facts.notification_type = Some("permission_prompt".into());
    model.apply(2, ModelEvent::Hook(&notice), 20);

    let stop = approval_event(HookKind::Stop, Some("live"), 21);
    let update = model.apply(2, ModelEvent::Hook(&stop), 21);
    assert!(update.review_queued);
    assert!(update.notification.is_none());
    let session = &update.entities.upsert["2"]["session"];
    assert_eq!(session["agent"], "agent");
    assert_eq!(session["state"], "needs-approval");
    assert_eq!(session["pendingPermissions"][0]["requestId"], "d1");
    assert!(!model.accepts_claude_prompt(2, 12, 3));
    assert!(!model.apply(2, ModelEvent::Hook(&stop), 22).review_queued);

    request.at = 23;
    request.facts.kind = HookKind::PermissionResolved;
    request.facts.permission.as_mut().unwrap().outcome = Some("deny".into());
    let resolved = model.apply(2, ModelEvent::Hook(&request), 23);
    assert!(!resolved.review_queued);
    assert!(model.take_reviews("other").1.is_empty());
    assert_eq!(model.take_reviews("chat").1.len(), 1);
    assert!(model.take_reviews("chat").1.is_empty());
}

#[test]
fn only_a_newer_matching_stop_clears_an_overlapping_notice_without_a_request() {
    let mut model = WindowAgents::default();
    model.open(2, Some(12), Some(3));
    for (session, at) in [("live", 10), ("other", 20)] {
        let mut notice = approval_event(HookKind::Notification, Some(session), at);
        notice.facts.notification_type = Some("permission_prompt".into());
        model.apply(2, ModelEvent::Hook(&notice), at);
    }

    let stop = approval_event(HookKind::Stop, Some("live"), 21);
    let mut aborted = stop.clone();
    aborted.facts.reason = Some("aborted".into());
    let mut other_provider = stop.clone();
    other_provider.agent = AgentName::Codex;
    for ignored in [
        aborted,
        other_provider,
        approval_event(HookKind::Stop, None, 21),
        approval_event(HookKind::Stop, Some("other"), 21),
        approval_event(HookKind::Stop, Some("live"), 20),
    ] {
        let update = model.apply(2, ModelEvent::Hook(&ignored), 21);
        assert!(update.entities.upsert.is_empty());
        assert!(!model.accepts_claude_prompt(2, 12, 3));
    }
    let update = model.apply(2, ModelEvent::Hook(&stop), 21);
    assert!(model.accepts_claude_prompt(2, 12, 3));
    assert!(!model.accepts_claude_prompt(2, 12, 4));
    assert_eq!(update.entities.upsert["2"]["session"]["state"], "done");
    assert_eq!(
        update.notification.unwrap().target.kind,
        NotificationKind::Finished
    );
}
