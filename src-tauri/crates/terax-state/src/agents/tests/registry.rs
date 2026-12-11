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
    assert_eq!(entity["activity"], "working");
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
fn tab_activity_selects_only_supplied_ptys_and_retains_acknowledged_agent_identity() {
    let mut model = WindowAgents::default();
    start(&mut model, 1);
    start(&mut model, 2);
    start(&mut model, 3);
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
    assert_eq!(model.tab_activity(&[2]), Some((Activity::Finished, None)));
    assert!(model.tab_activity(&[4]).is_none());
    let changes = model.acknowledge(&[1, 3, 3, 999], 40);
    assert_eq!(changes.entities.upsert.len(), 1);
    assert!(changes.entities.upsert.contains_key("3"));
    assert_eq!(
        model.tab_activity(&[3]),
        Some((Activity::Idle, Some("codex")))
    );
    // A visual acknowledgement cannot grant a permission or answer a prompt.
    assert_eq!(model.summary().waiting_count, 2);
    assert!(model
        .apply(3, ModelEvent::Acknowledge { at: 41 }, 41)
        .entities
        .upsert
        .is_empty());
    signal(&mut model, 3, Exited, 50);
    assert!(model.tab_activity(&[3]).is_none());
    assert!(model.close(3).entities.upsert.is_empty());
    assert!(signal(&mut model, 3, Started, 60)
        .entities
        .upsert
        .is_empty());
}

#[test]
fn finished_badge_expiry_never_overwrites_a_newer_turn_or_acknowledgement() {
    let mut model = WindowAgents::default();
    start(&mut model, 1);
    signal(&mut model, 1, Finished, 100);
    assert_eq!(model.next_expiry(), Some(6100));
    assert!(model.expire(6099).entities.upsert.is_empty());
    signal(&mut model, 1, Working, 6099);
    assert!(model.expire(6100).entities.upsert.is_empty());
    signal(&mut model, 1, Finished, 7000);
    let expiry = model.expire(13000);
    assert_eq!(expiry.entities.upsert["1"]["activity"], "idle");
    assert_eq!(expiry.entities.upsert["1"]["session"]["state"], "done");
    assert!(model.next_expiry().is_none());
    model.apply(1, ModelEvent::Acknowledge { at: 13001 }, 13001);
    assert!(model.summary().attention_queue.is_empty());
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
    assert!(signal(&mut model, 2, Finished, 31)
        .entities
        .upsert
        .is_empty());
    model.apply(2, ModelEvent::Acknowledge { at: 32 }, 32);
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
fn local_status_contributes_to_the_bell_and_finished_adds_one_unread_badge() {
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
    let update = model.local_status(LocalRunStatus::Idle, None);
    model.notifications.route(
        update.notification.unwrap(),
        Default::default(),
        Default::default(),
        100,
    );
    let summary = model.summary();
    assert_eq!(
        (
            summary.active_count,
            summary.waiting_count,
            summary.unread_count,
            summary.badge
        ),
        (0, 0, 1, 1)
    );
    model.notifications.mark_all_read();
    assert_eq!(model.summary().badge, 0);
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
    assert_eq!(model.tab_activity(&[1]), Some((Activity::Working, None)));
    start(&mut model, 2);
    assert_eq!(
        model.tab_activity(&[1, 2]),
        Some((Activity::Working, Some("codex")))
    );
    signal(&mut model, 1, Attention, 2);
    model.apply(1, ModelEvent::Acknowledge { at: 3 }, 3);
    assert!(model.tab_activity(&[1]).is_none());
}

#[test]
fn an_ignored_idle_hook_preserves_visual_acknowledgement() {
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
    model.acknowledge(&[2], 11);
    event.at = 12;
    event.facts = HookFacts::new(HookKind::Notification);
    event.facts.notification_type = Some("idle_prompt".into());
    let update = model.apply(2, ModelEvent::Hook(&event), 12);
    assert!(update.notification.is_none());
    assert_eq!(update.entities.upsert["2"]["activity"], "idle");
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
