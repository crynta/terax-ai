use super::*;

fn agent(max_rounds: Option<u32>) -> ManagedAgent {
    ManagedAgent::new(ManagedRegistration {
        leaf_id: 7,
        tab_id: 1,
        session_id: "session-1".into(),
        task: "fix the flake".into(),
        cwd: Some("/repo".into()),
        max_rounds,
    })
}

#[test]
fn registration_and_follow_up_track_the_managed_lifecycle() {
    let mut managed = agent(None);
    assert_eq!(managed.phase, ManagedPhase::Spawning);
    assert_eq!(managed.rounds, 0);
    assert_eq!(managed.max_rounds, 3);
    managed.bump_round();
    assert_eq!(managed.phase, ManagedPhase::Working);
    assert_eq!(managed.rounds, 1);
}

#[test]
fn reviews_the_active_session_once_per_round() {
    let mut managed = agent(None);
    let review = managed.on_finished(Some("session-1")).unwrap();
    assert_eq!(review.session_id, "session-1");
    assert_eq!(review.leaf_id, 7);
    assert_eq!(managed.phase, ManagedPhase::Reviewing);
    assert_eq!(managed.reviewed_at_round, Some(0));
    assert!(review.directive.contains("fix the flake"));
    assert!(review.directive.contains("read_agent_output"));
    assert!(!review.directive.contains("last automatic review round"));
    assert!(managed.on_finished(Some("session-1")).is_none());

    managed.bump_round();
    assert!(managed.on_finished(Some("session-1")).is_some());
    managed.bump_round();
    let last = managed.on_finished(Some("session-1")).unwrap();
    assert!(last.directive.contains("last automatic review round"));
    managed.bump_round();
    assert!(managed.on_finished(Some("session-1")).is_none());
}

#[test]
fn skips_agents_that_are_done() {
    let mut managed = agent(None);
    managed.phase = ManagedPhase::Done;
    assert!(managed.on_finished(Some("session-1")).is_none());
    assert!(managed.on_finished(Some("unrelated")).is_none());
    assert!(!managed.pending_review);
    assert_eq!(managed.reviewed_at_round, None);
}

#[test]
fn queues_inactive_sessions_and_fires_when_the_session_is_activated() {
    let mut managed = agent(None);
    assert!(managed.on_finished(Some("session-2")).is_none());
    assert!(managed.pending_review);
    assert_eq!(managed.reviewed_at_round, None);
    assert!(managed.take_pending_review("session-2").is_none());
    assert!(managed.pending_review);
    let review = managed.take_pending_review("session-1").unwrap();
    assert_eq!(review.session_id, "session-1");
    assert!(review.directive.contains("fix the flake"));
    assert!(!managed.pending_review);
    assert_eq!(managed.reviewed_at_round, Some(0));
    assert!(managed.take_pending_review("session-1").is_none());
}

#[test]
fn clears_stale_pending_review_at_the_round_cap() {
    let mut managed = agent(Some(1));
    assert!(managed.on_finished(None).is_none());
    assert!(managed.pending_review);
    managed.bump_round();
    assert!(managed.take_pending_review("session-1").is_none());
    assert!(!managed.pending_review);
}

#[test]
fn round_advance_drops_the_old_queue_and_accepts_the_next_finish() {
    let mut managed = agent(Some(4));
    managed.on_finished(None);
    managed.bump_round();
    assert!(managed.take_pending_review("session-1").is_none());
    managed.on_finished(None);
    assert!(managed.take_pending_review("session-1").is_some());
}
