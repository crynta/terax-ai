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
fn selected_session_requires_the_live_tab_and_exact_provider_identity() {
    let mut model = WindowAgents::default();
    let provider = Some(AgentName::Codex);
    start(&mut model, 2);
    let run = model.session_run(2, 10).unwrap();
    assert!(model.session_run(2, 9).is_none());
    let mut other = WindowAgents::default();
    start(&mut other, 2);
    assert!(other.selected_session(run, 12, 2, provider, None).is_none());
    let facts = model.selected_session(run, 12, 2, provider, None).unwrap();
    assert_eq!(facts.provenance, reducer::Provenance::Process);
    assert_eq!(facts.session_id, None);
    assert_eq!(facts.reported_cwd, None);
    assert_eq!(facts.last_hook, None);
    assert_eq!(facts.last_stop, None);
    assert!(model.selected_session(run, 12, 1, provider, None).is_none());
    assert!(model.selected_session(run, 11, 2, provider, None).is_none());
    assert!(model.selected_session(run, 12, 2, None, None).is_none());
    assert!(model
        .selected_session(run, 12, 2, provider, Some("other"))
        .is_none());
    signal(&mut model, 2, Finished, 20);
    let facts = model.selected_session(run, 12, 2, provider, None).unwrap();
    assert_eq!(facts.provenance, reducer::Provenance::Osc);
    assert_eq!(facts.last_stop, None);
    signal(&mut model, 2, Exited, 21);
    assert!(model.selected_session(run, 12, 2, provider, None).is_none());
    // Even an identical wall-clock start on the same PTY belongs to a different run.
    signal(&mut model, 2, Started, 10);
    assert!(model.selected_session(run, 12, 2, provider, None).is_none());
    let replacement = model.session_run(2, 10).unwrap();
    assert!(model
        .selected_session(replacement, 12, 2, provider, None)
        .is_some());
}

#[test]
fn regressing_hook_time_withholds_facts_without_suppressing_an_open_request() {
    let mut model = WindowAgents::default();
    model.open(2, Some(12), Some(3));
    let mut event = AgentEvent {
        pane_id: 12,
        pty_id: 2,
        agent: AgentName::Claude,
        facts: HookFacts::new(HookKind::Prompt),
        at: 20,
    };
    event.facts.session_id = Some("session".into());
    model.apply(2, ModelEvent::Hook(&event), 10);
    let run = model.session_run(2, 20).unwrap();
    let select = |model: &WindowAgents| {
        model
            .selected_session(run, 12, 3, Some(AgentName::Claude), Some("session"))
            .is_some()
    };
    assert!(select(&model));
    event.at = 21;
    event.facts = HookFacts::new(HookKind::SessionStart);
    event.facts.reason = Some("compact".into());
    model.apply(2, ModelEvent::Hook(&event), 11);
    assert!(select(&model));
    event.facts = HookFacts::new(HookKind::PermissionRequest);
    event.facts.session_id = Some("session".into());
    event.facts.permission = Some(PermissionInfo {
        request_id: Some("request".into()),
        ..Default::default()
    });
    event.at = 19;
    let update = model.apply(2, ModelEvent::Hook(&event), 12);
    let session = &update.entities.upsert["2"]["session"];
    assert_eq!(session["pendingPermissions"][0]["requestId"], "request");
    assert_eq!(session["state"], "needs-approval");
    assert!(!select(&model));

    event.facts.kind = HookKind::PermissionResolved;
    event.facts.permission.as_mut().unwrap().outcome = Some("deny".into());
    model.apply(2, ModelEvent::Hook(&event), 13);
    assert!(!select(&model));

    event.at = 22;
    event.facts = HookFacts::new(HookKind::SessionStart);
    model.apply(2, ModelEvent::Hook(&event), 14);
    assert!(!select(&model));
    let current = model.session_run(2, 22).unwrap();
    let facts = model
        .selected_session(current, 12, 3, Some(AgentName::Claude), None)
        .unwrap();
    assert_eq!(facts.session_id, None);
    assert_eq!(facts.last_hook, Some((HookKind::SessionStart, 22)));
}

#[test]
fn selected_hook_facts_separate_local_changes_from_provider_reports() {
    use terax_control_protocol::hook::{SubagentInfo, SubagentState, ToolInfo};

    let mut model = WindowAgents::default();
    model.open(2, Some(12), Some(3));
    let mut event = AgentEvent {
        pane_id: 12,
        pty_id: 2,
        agent: AgentName::Claude,
        facts: HookFacts::new(HookKind::Prompt),
        at: 10,
    };
    event.facts.session_id = Some("provider".into());
    event.facts.cwd = Some("/project".into());
    event.facts.message = Some("private prompt".into());
    event.facts.transcript_path = Some("/private/transcript".into());
    model.apply(2, ModelEvent::Hook(&event), 10);
    let run = model.session_run(2, 10).unwrap();
    event.at = 11;
    event.facts = HookFacts::new(HookKind::ToolStart);
    event.facts.session_id = Some("provider".into());
    event.facts.tool = Some(ToolInfo {
        name: "Read".into(),
        input_preview: "private input".into(),
        ..Default::default()
    });
    model.apply(2, ModelEvent::Hook(&event), 11);
    event.at = 12;
    event.facts = HookFacts::new(HookKind::SubagentStop);
    event.facts.session_id = Some("provider".into());
    event.facts.message = Some("private result".into());
    event.facts.subagent = Some(SubagentInfo {
        id: "worker".into(),
        agent_type: "reviewer".into(),
        name: None,
        state: SubagentState::Done,
    });
    model.apply(2, ModelEvent::Hook(&event), 12);
    event.at = 13;
    event.facts = HookFacts::new(HookKind::PermissionRequest);
    event.facts.session_id = Some("provider".into());
    event.facts.permission = Some(PermissionInfo {
        request_id: Some("request".into()),
        tool: "Write".into(),
        input_preview: "private preview".into(),
        ..Default::default()
    });
    let change = model.apply(2, ModelEvent::Hook(&event), 13);
    let session = &change.entities.upsert["2"]["session"];
    assert!(session.get("lastHook").is_none());
    assert!(session.get("lastStop").is_none());
    let provider = Some(AgentName::Claude);
    let id = Some("provider");
    assert!(model.selected_session(run, 12, 3, provider, None).is_none());
    assert!(model
        .selected_session(run, 12, 3, Some(AgentName::Codex), id)
        .is_none());
    assert_eq!(
        model.selected_session(run, 12, 3, provider, id).unwrap(),
        SessionFacts {
            provider,
            session_id: id,
            provenance: reducer::Provenance::Hook,
            reported_cwd: Some("/project"),
            state: AgentState::NeedsApproval,
            waiting_reason: Some(reducer::WaitingReason::Permission),
            activity: Activity::Attention,
            state_updated_at: 13,
            last_hook: Some((HookKind::PermissionRequest, 13)),
            last_stop: None,
            current_tool: Some("Read"),
            workers: vec![("worker", reducer::SubagentState::Done)],
            pending_permissions: vec![PendingRequest {
                request_id: Some("request"),
                tool: "Write",
                at: 13,
            }],
        }
    );

    event.at = 15;
    event.facts.kind = HookKind::PermissionResolved;
    event.facts.session_id = None;
    event.facts.permission.as_mut().unwrap().outcome = Some("allow".into());
    model.apply(2, ModelEvent::Hook(&event), 15);
    let facts = model.selected_session(run, 12, 3, provider, id).unwrap();
    assert!(facts.pending_permissions.is_empty());
    assert_eq!(facts.state_updated_at, 15);
    assert_eq!(facts.last_hook, Some((HookKind::PermissionRequest, 13)));

    event.at = 16;
    event.facts = HookFacts::new(HookKind::StopFailure);
    event.facts.session_id = Some("provider".into());
    model.apply(2, ModelEvent::Hook(&event), 16);
    let facts = model.selected_session(run, 12, 3, provider, id).unwrap();
    assert_eq!(facts.state, AgentState::Error);
    assert_eq!(facts.state_updated_at, 16);
    assert_eq!(facts.last_hook, Some((HookKind::StopFailure, 16)));
    assert_eq!(facts.last_stop, Some((AgentState::Error, 16)));
    assert!(facts.current_tool.is_none() && facts.workers.is_empty());
    event.at = 18;
    event.facts = HookFacts::new(HookKind::SessionEnd);
    model.apply(2, ModelEvent::Hook(&event), 18);
    assert!(model.selected_session(run, 12, 3, provider, id).is_none());
    event.at = 19;
    event.facts = HookFacts::new(HookKind::ToolEnd);
    model.apply(2, ModelEvent::Hook(&event), 19);
    assert!(model.selected_session(run, 12, 3, provider, id).is_none());
}

#[test]
fn approvals_from_different_providers_are_never_labelled_as_one_provider() {
    let mut model = WindowAgents::default();
    model.open(2, Some(12), Some(3));
    let mut event = AgentEvent {
        pane_id: 12,
        pty_id: 2,
        agent: AgentName::Claude,
        facts: HookFacts::new(HookKind::PermissionRequest),
        at: 10,
    };
    event.facts.session_id = Some("first".into());
    event.facts.cwd = Some("/first".into());
    event.facts.permission = Some(PermissionInfo {
        request_id: Some("d1".into()),
        ..Default::default()
    });
    model.apply(2, ModelEvent::Hook(&event), 10);
    let run = model.session_run(2, 10).unwrap();

    event.agent = AgentName::Codex;
    event.at = 11;
    event.facts.session_id = Some("second".into());
    event.facts.cwd = Some("/second".into());
    event.facts.permission = Some(PermissionInfo {
        request_id: Some("d2".into()),
        ..Default::default()
    });
    let update = model.apply(2, ModelEvent::Hook(&event), 11);
    let session = &update.entities.upsert["2"]["session"];
    assert_eq!(session["agent"], "agent");
    assert!(session["sessionId"].is_null() && session["cwd"].is_null());
    assert_eq!(session["pendingPermissions"][0]["requestId"], "d1");
    assert_eq!(session["pendingPermissions"][1]["requestId"], "d2");
    assert_eq!(update.notification.unwrap().target.agent, "agent");
    assert!(model
        .selected_session(run, 12, 3, Some(AgentName::Claude), Some("first"))
        .is_none());

    event.at = 12;
    event.facts = HookFacts::new(HookKind::PermissionResolved);
    event.facts.permission = Some(PermissionInfo {
        request_id: Some("d2".into()),
        outcome: Some("deny".into()),
        ..Default::default()
    });
    let resolved = model.apply(2, ModelEvent::Hook(&event), 12);
    let session = &resolved.entities.upsert["2"]["session"];
    assert_eq!(session["agent"], "claude");
    assert_eq!(session["sessionId"], "first");
    assert_eq!(session["pendingPermissions"].as_array().unwrap().len(), 1);
    assert_eq!(session["pendingPermissions"][0]["requestId"], "d1");
}

#[test]
fn conflicting_approval_signals_attention_but_withholds_session_facts() {
    for (provider, kind) in [
        (AgentName::Claude, "permission_prompt"),
        (AgentName::Codex, "ToolPermission"),
    ] {
        let mut model = WindowAgents::default();
        model.open(2, Some(12), Some(3));
        let mut event = AgentEvent {
            pane_id: 12,
            pty_id: 2,
            agent: AgentName::Claude,
            facts: HookFacts::new(HookKind::Stop),
            at: 10,
        };
        event.facts.session_id = Some("old".into());
        model.apply(2, ModelEvent::Hook(&event), 10);
        let run = model.session_run(2, 10).unwrap();
        event.agent = provider;
        event.at = 11;
        event.facts = HookFacts::new(HookKind::Notification);
        event.facts.session_id = Some("new".into());
        event.facts.notification_type = Some(kind.into());
        let update = model.apply(2, ModelEvent::Hook(&event), 11);
        let session = &update.entities.upsert["2"]["session"];
        assert_eq!(session["state"], "needs-approval");
        assert_eq!(session["agent"], "agent");
        assert!(session["sessionId"].is_null());
        assert!(session["pendingPermissions"].as_array().unwrap().is_empty());
        let target = update.notification.unwrap().target;
        assert_eq!(target.kind, NotificationKind::Attention);
        assert_eq!(target.agent, "agent");
        for (agent, id) in [(AgentName::Claude, "old"), (provider, "new")] {
            assert!(model
                .selected_session(run, 12, 3, Some(agent), Some(id))
                .is_none());
        }
        event.agent = AgentName::Claude;
        event.at = 12;
        event.facts = HookFacts::new(HookKind::Stop);
        event.facts.session_id = Some("old".into());
        let late = model.apply(2, ModelEvent::Hook(&event), 12);
        assert!(late.entities.upsert.is_empty());
        assert!(late.notification.is_none());

        event.agent = provider;
        event.at = 13;
        event.facts = HookFacts::new(HookKind::Prompt);
        event.facts.session_id = Some("new".into());
        let next = model.apply(2, ModelEvent::Hook(&event), 13);
        let session = &next.entities.upsert["2"]["session"];
        assert_eq!(session["agent"], provider.as_str());
        assert_eq!(session["state"], "working");
        assert_eq!(session["sessionId"], "new");
    }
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
fn an_anonymous_tool_cannot_relabel_selected_session_facts() {
    let mut model = WindowAgents::default();
    model.open(2, Some(12), Some(3));
    let mut request = approval_event(HookKind::PermissionRequest, Some("live"), 10);
    request.facts.cwd = Some("/live".into());
    request.facts.permission = Some(PermissionInfo {
        request_id: Some("pending".into()),
        ..Default::default()
    });
    model.apply(2, ModelEvent::Hook(&request), 10);
    let run = model.session_run(2, 10).unwrap();
    let select = |model: &WindowAgents| {
        model
            .selected_session(run, 12, 3, Some(AgentName::Claude), Some("live"))
            .map(|facts| {
                (
                    facts.reported_cwd.map(str::to_owned),
                    facts.current_tool.map(str::to_owned),
                )
            })
    };
    assert_eq!(select(&model), Some((Some("/live".into()), None)));

    let mut tool = approval_event(HookKind::ToolStart, None, 11);
    tool.facts = terax_control_protocol::hook::normalize(
        AgentName::Claude,
        "PreToolUse",
        &serde_json::json!({"cwd": "/retired", "tool_name": "Read"}),
    )
    .unwrap();
    let update = model.apply(2, ModelEvent::Hook(&tool), 11);
    let session = &update.entities.upsert["2"]["session"];
    assert_eq!(session["pendingPermissions"][0]["requestId"], "pending");
    assert_eq!(session["state"], "needs-approval");
    assert_eq!(session["currentTool"]["name"], "Read");
    assert!(select(&model).is_none());
    request.at = 12;
    request.facts.kind = HookKind::PermissionResolved;
    request.facts.session_id = None;
    request.facts.permission.as_mut().unwrap().outcome = Some("deny".into());
    model.apply(2, ModelEvent::Hook(&request), 12);
    assert!(select(&model).is_none());
    let prompt = approval_event(HookKind::Prompt, Some("live"), 13);
    model.apply(2, ModelEvent::Hook(&prompt), 13);
    assert_eq!(select(&model), Some((None, None)));

    tool.at = 14;
    tool.facts.session_id = Some("live".into());
    tool.facts.cwd = Some("/verified".into());
    model.apply(2, ModelEvent::Hook(&tool), 14);
    assert_eq!(
        select(&model),
        Some((Some("/verified".into()), Some("Read".into())))
    );
}

#[test]
fn acquiring_identity_does_not_inherit_anonymous_session_facts() {
    let mut model = WindowAgents::default();
    model.open(2, Some(12), Some(3));
    let mut stop = approval_event(HookKind::Stop, None, 10);
    stop.facts.cwd = Some("/unassigned".into());
    model.apply(2, ModelEvent::Hook(&stop), 10);
    let run = model.session_run(2, 10).unwrap();
    let prompt = approval_event(HookKind::Prompt, Some("live"), 11);
    model.apply(2, ModelEvent::Hook(&prompt), 11);
    let facts = model
        .selected_session(run, 12, 3, Some(AgentName::Claude), Some("live"))
        .unwrap();
    assert_eq!(facts.reported_cwd, None);
    assert_eq!(facts.last_stop, None);
    assert_eq!(facts.last_hook, Some((HookKind::Prompt, 11)));
}

#[test]
fn a_named_tool_cannot_validate_an_earlier_anonymous_result() {
    let mut model = WindowAgents::default();
    model.open(2, Some(12), Some(3));
    let first = approval_event(HookKind::Prompt, Some("live"), 10);
    model.apply(2, ModelEvent::Hook(&first), 10);
    let run = model.session_run(2, 10).unwrap();
    let stop = approval_event(HookKind::Stop, None, 11);
    model.apply(2, ModelEvent::Hook(&stop), 11);
    let mut tool = approval_event(HookKind::ToolEnd, Some("live"), 12);
    tool.facts.tool = Some(terax_control_protocol::hook::ToolInfo {
        name: "Read".into(),
        ..Default::default()
    });
    model.apply(2, ModelEvent::Hook(&tool), 12);
    assert!(model
        .selected_session(run, 12, 3, Some(AgentName::Claude), Some("live"))
        .is_none());
    let prompt = approval_event(HookKind::Prompt, Some("live"), 13);
    model.apply(2, ModelEvent::Hook(&prompt), 13);
    let facts = model
        .selected_session(run, 12, 3, Some(AgentName::Claude), Some("live"))
        .unwrap();
    assert_eq!(facts.last_stop, None);
    assert_eq!(facts.last_hook, Some((HookKind::Prompt, 13)));
}

#[test]
fn acquiring_a_session_id_cannot_dismiss_an_unanswered_request() {
    for tool_first in [false, true] {
        let mut model = WindowAgents::default();
        model.open(2, Some(12), Some(3));
        let mut request = approval_event(HookKind::PermissionRequest, None, 10);
        request.facts.permission = Some(PermissionInfo {
            request_id: Some("pending".into()),
            ..Default::default()
        });
        model.apply(2, ModelEvent::Hook(&request), 10);
        if tool_first {
            let mut tool = approval_event(HookKind::ToolStart, Some("live"), 11);
            tool.facts.tool = Some(terax_control_protocol::hook::ToolInfo {
                name: "Read".into(),
                ..Default::default()
            });
            model.apply(2, ModelEvent::Hook(&tool), 11);
        }
        for kind in [
            HookKind::Prompt,
            HookKind::Stop,
            HookKind::StopFailure,
            HookKind::Interrupt,
            HookKind::SessionEnd,
        ] {
            let event = approval_event(kind, Some("live"), 12);
            let update = model.apply(2, ModelEvent::Hook(&event), 12);
            assert!(
                update.entities.upsert.is_empty(),
                "{kind:?}, tool first {tool_first}"
            );
            assert!(update.notification.is_none());
            assert!(!update.review_queued);
        }
        request.at = 13;
        request.facts.kind = HookKind::PermissionResolved;
        request.facts.permission.as_mut().unwrap().outcome = Some("deny".into());
        let reply = model.apply(2, ModelEvent::Hook(&request), 13);
        assert_eq!(reply.entities.upsert["2"]["session"]["state"], "working");
        let prompt = approval_event(HookKind::Prompt, Some("live"), 14);
        model.apply(2, ModelEvent::Hook(&prompt), 14);
        let run = model.session_run(2, 10).unwrap();
        let facts = model
            .selected_session(run, 12, 3, Some(AgentName::Claude), Some("live"))
            .unwrap();
        assert_eq!(facts.last_hook, Some((HookKind::Prompt, 14)));
        assert!(facts.pending_permissions.is_empty());
    }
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
    let mut notice = approval_event(HookKind::Notification, Some("b"), 20);
    notice.facts.notification_type = Some("permission_prompt".into());
    model.apply(2, ModelEvent::Hook(&notice), 20);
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
fn a_delayed_completion_for_the_same_session_keeps_the_new_decision() {
    let mut model = WindowAgents::default();
    model.open(2, Some(12), Some(3));
    let first = approval_event(HookKind::Prompt, Some("a"), 10);
    model.apply(2, ModelEvent::Hook(&first), 10);
    let second = approval_event(HookKind::Prompt, Some("a"), 20);
    model.apply(2, ModelEvent::Hook(&second), 20);
    let run = model.session_run(2, 10).unwrap();
    let mut request = approval_event(HookKind::PermissionRequest, Some("a"), 30);
    request.facts.permission = Some(PermissionInfo {
        request_id: Some("current".into()),
        ..Default::default()
    });
    model.apply(2, ModelEvent::Hook(&request), 30);
    for kind in [
        HookKind::Stop,
        HookKind::StopFailure,
        HookKind::Interrupt,
        HookKind::SessionEnd,
        HookKind::Prompt,
    ] {
        for at in [19, 29, 30] {
            let late = approval_event(kind, Some("a"), at);
            let update = model.apply(2, ModelEvent::Hook(&late), 31);
            assert!(update.entities.upsert.is_empty(), "{kind:?} at {at}");
            assert!(update.notification.is_none());
            assert!(!update.review_queued);
        }
    }
    let facts = model
        .selected_session(run, 12, 3, Some(AgentName::Claude), Some("a"))
        .unwrap();
    assert_eq!(facts.state, AgentState::NeedsApproval);
    assert_eq!(facts.last_stop, None);
    assert_eq!(facts.pending_permissions.len(), 1);
    assert_eq!(facts.pending_permissions[0].request_id, Some("current"));
    request.at = 32;
    request.facts.kind = HookKind::PermissionResolved;
    request.facts.permission.as_mut().unwrap().outcome = Some("deny".into());
    model.apply(2, ModelEvent::Hook(&request), 32);
    let end = approval_event(HookKind::Stop, Some("a"), 33);
    let done = model.apply(2, ModelEvent::Hook(&end), 33);
    assert_eq!(
        done.notification.unwrap().target.kind,
        NotificationKind::Finished
    );
}

#[test]
fn a_clock_regression_before_a_notice_preserves_the_last_verified_time() {
    use terax_control_protocol::hook::ToolInfo;

    for last in [20, 40] {
        let mut model = WindowAgents::default();
        model.open(2, Some(12), Some(3));
        let start = approval_event(HookKind::Prompt, Some("a"), last);
        model.apply(2, ModelEvent::Hook(&start), last);
        let run = model.session_run(2, last).unwrap();
        let selected = |model: &WindowAgents| {
            model
                .selected_session(run, 12, 3, Some(AgentName::Claude), Some("a"))
                .map(|facts| (facts.state, facts.last_hook, facts.last_stop))
        };
        let mut regressed = approval_event(HookKind::ToolStart, Some("a"), 19);
        regressed.facts.tool = Some(ToolInfo {
            name: "Read".into(),
            ..Default::default()
        });
        model.apply(2, ModelEvent::Hook(&regressed), 19);
        assert!(selected(&model).is_none());
        let mut notice = approval_event(HookKind::Notification, Some("b"), 21);
        notice.facts.notification_type = Some("permission_prompt".into());
        model.apply(2, ModelEvent::Hook(&notice), 21);
        let through = last.max(21);
        let stale = approval_event(HookKind::Prompt, Some("a"), through);
        assert!(model
            .apply(2, ModelEvent::Hook(&stale), through)
            .entities
            .upsert
            .is_empty());
        assert!(selected(&model).is_none());
        let fresh = approval_event(HookKind::Prompt, Some("a"), through + 1);
        model.apply(2, ModelEvent::Hook(&fresh), through + 1);
        assert_eq!(
            selected(&model),
            Some((
                AgentState::Working,
                Some((HookKind::Prompt, through + 1)),
                None
            ))
        );
    }
}

#[test]
fn a_fresh_matching_prompt_clears_only_notices_without_a_broker_request() {
    for kind in [HookKind::Notification, HookKind::PermissionRequest] {
        let mut model = WindowAgents::default();
        model.open(2, Some(12), Some(3));
        let stop = approval_event(HookKind::Stop, Some("a"), 10);
        model.apply(2, ModelEvent::Hook(&stop), 10);
        let run = model.session_run(2, 10).unwrap();
        let mut request = approval_event(HookKind::PermissionRequest, Some("a"), 11);
        request.facts.permission = Some(PermissionInfo {
            request_id: Some("d1".into()),
            ..Default::default()
        });
        model.apply(2, ModelEvent::Hook(&request), 11);
        let mut notice = approval_event(kind, Some("b"), 12);
        if kind == HookKind::Notification {
            notice.facts.notification_type = Some("permission_prompt".into());
        } else {
            notice.facts.permission = Some(PermissionInfo::default());
        }
        model.apply(2, ModelEvent::Hook(&notice), 12);
        let blocked = approval_event(HookKind::Prompt, Some("a"), 13);
        assert!(model
            .apply(2, ModelEvent::Hook(&blocked), 13)
            .entities
            .upsert
            .is_empty());
        request.at = 14;
        request.facts.kind = HookKind::PermissionResolved;
        request.facts.permission.as_mut().unwrap().outcome = Some("deny".into());
        let reply = model.apply(2, ModelEvent::Hook(&request), 14);
        assert_eq!(
            reply.entities.upsert["2"]["session"]["state"],
            "needs-approval"
        );
        for (at, id) in [(13, Some("a")), (14, Some("a")), (15, None)] {
            let stale = approval_event(HookKind::Prompt, id, at);
            assert!(model
                .apply(2, ModelEvent::Hook(&stale), 15)
                .entities
                .upsert
                .is_empty());
        }
        let fresh = approval_event(HookKind::Prompt, Some("a"), 16);
        let resumed = model.apply(2, ModelEvent::Hook(&fresh), 16);
        let session = &resumed.entities.upsert["2"]["session"];
        assert_eq!(session["state"], "working");
        assert_eq!(session["sessionId"], "a");
        let facts = model
            .selected_session(run, 12, 3, Some(AgentName::Claude), Some("a"))
            .unwrap();
        assert_eq!(facts.last_hook, Some((HookKind::Prompt, 16)));
        assert_eq!(facts.last_stop, None);
        assert!(facts.pending_permissions.is_empty());
    }
}

#[test]
fn resolving_a_conflict_does_not_assign_the_next_anonymous_question() {
    let mut model = WindowAgents::default();
    model.open(2, Some(12), Some(3));
    let prompt = approval_event(HookKind::Prompt, Some("a"), 10);
    model.apply(2, ModelEvent::Hook(&prompt), 10);
    let run = model.session_run(2, 10).unwrap();
    let select = |model: &WindowAgents| {
        model
            .selected_session(run, 12, 3, Some(AgentName::Claude), Some("a"))
            .map(|facts| facts.last_hook)
    };
    let decision = |model: &mut WindowAgents, session: Option<&str>, id: &str, at, kind| {
        let mut event = approval_event(kind, session, at);
        event.facts.permission = Some(PermissionInfo {
            request_id: Some(id.into()),
            outcome: (kind == HookKind::PermissionResolved).then(|| "deny".into()),
            ..Default::default()
        });
        model.apply(2, ModelEvent::Hook(&event), at)
    };
    decision(
        &mut model,
        Some("b"),
        "first",
        11,
        HookKind::PermissionRequest,
    );
    decision(
        &mut model,
        Some("b"),
        "first",
        12,
        HookKind::PermissionResolved,
    );
    decision(&mut model, None, "pending", 13, HookKind::PermissionRequest);
    let mut tool = approval_event(HookKind::ToolStart, Some("a"), 14);
    tool.facts.tool = Some(terax_control_protocol::hook::ToolInfo {
        name: "Read".into(),
        ..Default::default()
    });
    model.apply(2, ModelEvent::Hook(&tool), 14);
    assert!(select(&model).is_none());
    let stop = approval_event(HookKind::Stop, Some("a"), 15);
    assert!(model
        .apply(2, ModelEvent::Hook(&stop), 15)
        .entities
        .upsert
        .is_empty());
    let reply = decision(
        &mut model,
        None,
        "pending",
        16,
        HookKind::PermissionResolved,
    );
    assert_eq!(reply.entities.upsert["2"]["session"]["state"], "working");
    tool.at = 17;
    model.apply(2, ModelEvent::Hook(&tool), 17);
    assert_eq!(select(&model), Some(Some((HookKind::ToolStart, 17))));
}

#[test]
fn resolved_conflict_needs_a_new_matching_observation_to_restore_session_facts() {
    use terax_control_protocol::hook::ToolInfo;

    for kind in [HookKind::Prompt, HookKind::ToolStart] {
        let mut model = WindowAgents::default();
        model.open(2, Some(12), Some(3));
        let stop = approval_event(HookKind::Stop, Some("a"), 10);
        model.apply(2, ModelEvent::Hook(&stop), 10);
        let run = model.session_run(2, 10).unwrap();
        let select = |model: &WindowAgents| {
            model
                .selected_session(run, 12, 3, Some(AgentName::Claude), Some("a"))
                .map(|facts| (facts.last_hook, facts.last_stop))
        };
        let mut request = approval_event(HookKind::PermissionRequest, Some("b"), 20);
        request.facts.permission = Some(PermissionInfo {
            request_id: Some("d2".into()),
            ..Default::default()
        });
        model.apply(2, ModelEvent::Hook(&request), 20);
        for id in [Some("a"), None] {
            let prompt = approval_event(HookKind::Prompt, id, 21);
            assert!(model
                .apply(2, ModelEvent::Hook(&prompt), 21)
                .entities
                .upsert
                .is_empty());
        }
        let late = approval_event(HookKind::Stop, Some("a"), 21);
        assert!(model
            .apply(2, ModelEvent::Hook(&late), 21)
            .entities
            .upsert
            .is_empty());
        let mut tool = approval_event(HookKind::ToolStart, Some("a"), 22);
        tool.facts.tool = Some(ToolInfo {
            name: "Read".into(),
            ..Default::default()
        });
        let during = model.apply(2, ModelEvent::Hook(&tool), 22);
        let session = &during.entities.upsert["2"]["session"];
        assert_eq!(session["agent"], "agent");
        assert_eq!(session["pendingPermissions"][0]["requestId"], "d2");
        assert!(select(&model).is_none());

        request.at = 30;
        request.facts.kind = HookKind::PermissionResolved;
        request.facts.permission.as_mut().unwrap().outcome = Some("allow".into());
        model.apply(2, ModelEvent::Hook(&request), 30);
        assert!(select(&model).is_none());
        for (at, id) in [(29, Some("a")), (30, Some("a")), (31, None)] {
            let mut stale = approval_event(HookKind::Prompt, id, at);
            stale.facts.cwd = Some("/unverified".into());
            model.apply(2, ModelEvent::Hook(&stale), 31);
            assert!(select(&model).is_none());
        }
        let mut fresh = approval_event(kind, Some("a"), 32);
        if kind == HookKind::ToolStart {
            fresh.facts.tool = tool.facts.tool;
        }
        model.apply(2, ModelEvent::Hook(&fresh), 32);
        assert_eq!(select(&model), Some((Some((kind, 32)), None)));
        let restored = model
            .selected_session(run, 12, 3, Some(AgentName::Claude), Some("a"))
            .unwrap();
        assert_eq!(restored.reported_cwd, None);
    }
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
