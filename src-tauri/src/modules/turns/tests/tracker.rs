use super::*;
use Doing::{Asking, Resting, Working};

fn seen(doing: Doing, turn: u64) -> Option<Seen> {
    Some(Seen {
        agent: "claude".into(),
        name: None,
        cwd: Some("/work".into()),
        leaf: Some(1),
        doing,
        turn,
    })
}

fn story(tracker: &mut Tracker, pty: u32, steps: &[(Doing, u64)]) -> String {
    steps
        .iter()
        .flat_map(|(doing, turn)| tracker.pane(pty, seen(*doing, *turn), 0))
        .map(|edge| match edge {
            Edge::Began { .. } => 'B',
            Edge::Ended { .. } => 'E',
        })
        .collect()
}

#[test]
fn a_question_in_the_middle_is_the_same_turn() {
    let steps = [
        (Resting, 0),
        (Working, 1),
        (Asking, 1),
        (Working, 1),
        (Resting, 1),
    ];
    assert_eq!(story(&mut Tracker::default(), 1, &steps), "BE");
}

#[test]
fn waiting_for_the_next_message_is_not_a_turn() {
    let steps = [(Working, 1), (Resting, 1), (Asking, 1), (Working, 2)];
    assert_eq!(story(&mut Tracker::default(), 1, &steps), "BEB");
}

#[test]
fn a_new_message_after_an_interrupt_starts_a_new_turn() {
    let steps = [(Working, 1), (Working, 1), (Working, 2), (Resting, 2)];
    assert_eq!(story(&mut Tracker::default(), 1, &steps), "BEBE");
}

#[test]
fn closing_the_terminal_ends_the_turn_once() {
    let mut tracker = Tracker::default();
    story(&mut tracker, 1, &[(Working, 1)]);
    assert_eq!(tracker.pane(1, None, 0).len(), 1);
    assert!(tracker.pane(1, None, 0).is_empty());
}

#[test]
fn two_agents_have_two_turns() {
    let mut tracker = Tracker::default();
    assert_eq!(story(&mut tracker, 1, &[(Working, 1)]), "B");
    assert_eq!(story(&mut tracker, 2, &[(Working, 1)]), "B");
    assert_eq!(story(&mut tracker, 1, &[(Resting, 1)]), "E");
    assert_eq!(story(&mut tracker, 2, &[(Working, 1)]), "");
}

fn worker(id: &str, phase: AgentPhase, observed: Observed, pty: Option<u32>) -> OrchAgent {
    serde_json::from_value(serde_json::json!({
        "id": id, "kind": "codex", "name": "Run tests", "model": null, "effort": null,
        "parent": "lead", "root": "lead", "depth": 1, "projectRoot": "/work", "cwd": "/work",
        "taskId": null, "native": null,
        "surface": pty.map_or(serde_json::json!({ "kind": "headless" }), |pty| serde_json::json!({
            "kind": "pane", "window": "main", "tabId": 1, "leafId": 1, "ptyId": pty,
        })),
        "phase": phase, "observed": observed, "access": null, "startedAt": 0, "phaseSince": 0,
        "lastResult": null, "queuedMessages": 0, "usage": null, "error": null, "leadEnded": false,
    }))
    .unwrap()
}

#[test]
fn a_worker_is_followed_once_even_with_a_terminal() {
    let mut tracker = Tracker::default();
    let working = worker("w", AgentPhase::Working, Observed::Live, Some(7));
    assert_eq!(tracker.workers([&working].into_iter(), 0).len(), 1);
    assert_eq!(story(&mut tracker, 7, &[(Working, 1), (Resting, 1)]), "");
    let idle = worker("w", AgentPhase::Idle, Observed::Live, Some(7));
    assert_eq!(tracker.workers([&idle].into_iter(), 0).len(), 1);
}

#[test]
fn lost_contact_is_not_the_end_of_a_turn() {
    let mut tracker = Tracker::default();
    let live = worker("w", AgentPhase::Working, Observed::Live, None);
    tracker.workers([&live].into_iter(), 0);
    let stale = Observed::Stale {
        since: 0,
        reason: String::new(),
    };
    let stale = worker("w", AgentPhase::Working, stale, None);
    assert!(tracker.workers([&stale].into_iter(), 0).is_empty());
    assert_eq!(tracker.workers([].into_iter(), 0).len(), 1);
}
