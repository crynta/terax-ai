use super::*;

const FOCUSED_VISIBLE: NotificationFocus = NotificationFocus {
    focused: true,
    visible: true,
};
const FOCUSED_HIDDEN: NotificationFocus = NotificationFocus {
    focused: true,
    visible: false,
};
const UNFOCUSED: NotificationFocus = NotificationFocus {
    focused: false,
    visible: true,
};

fn attention(leaf_id: u32) -> NotificationIntent {
    NotificationIntent::terminal("codex", NotificationKind::Attention, Some(7), leaf_id, None)
}

fn route(
    state: &mut NotificationState,
    intent: NotificationIntent,
    focus: NotificationFocus,
    now: u64,
) -> Option<NotificationEffect> {
    state.route(intent, focus, NotificationSettings::default(), now)
}

#[test]
fn routes_visible_hidden_and_unfocused_notifications() {
    let mut state = NotificationState::default();
    assert!(route(&mut state, attention(11), FOCUSED_VISIBLE, 1_000).is_none());

    let toast = route(&mut state, attention(11), FOCUSED_HIDDEN, 1_000).unwrap();
    assert_eq!(toast.delivery, NotificationDelivery::Toast);
    assert_eq!(toast.notification.title, "Codex needs your input");
    assert!(toast.play_sound(false));
    let native = route(&mut state, attention(12), UNFOCUSED, 1_000).unwrap();
    assert_eq!(native.delivery, NotificationDelivery::Native);
    assert_eq!(native.native_body(), "codex");
    assert!(!native.play_sound(false));
    assert!(native.play_sound(true));
    let finished = NotificationIntent::terminal(
        "claude",
        NotificationKind::Finished,
        Some(7),
        11,
        Some("Terminal title"),
    );
    assert!(route(&mut state, finished.clone(), FOCUSED_HIDDEN, 1_000).is_none());
    let away = route(&mut state, finished, UNFOCUSED, 1_000).unwrap();
    assert_eq!(away.notification.title, "Claude Code finished");
    assert_eq!(away.native_body(), "Terminal title");
}

#[test]
fn respects_disabled_notifications_and_sound() {
    let mut state = NotificationState::default();
    assert!(state
        .route(
            attention(11),
            UNFOCUSED,
            NotificationSettings {
                enabled: false,
                sound: true,
            },
            1_000,
        )
        .is_none());
    let silent = NotificationSettings {
        enabled: true,
        sound: false,
    };
    let native = state
        .route(attention(11), UNFOCUSED, silent, 1_000)
        .unwrap();
    assert_eq!(native.delivery, NotificationDelivery::Native);
    assert!(!native.play_sound(true));
    let toast = state
        .route(attention(12), FOCUSED_HIDDEN, silent, 1_000)
        .unwrap();
    assert_eq!(toast.delivery, NotificationDelivery::Toast);
    assert!(!toast.play_sound(true));
}

#[test]
fn suppresses_duplicates_for_the_cooldown_and_admits_clock_rollback() {
    let mut state = NotificationState::default();
    assert!(route(&mut state, attention(11), UNFOCUSED, 1_000).is_some());
    assert!(route(&mut state, attention(11), UNFOCUSED, 2_999).is_none());
    assert!(route(&mut state, attention(11), UNFOCUSED, 3_000).is_some());
    assert!(route(&mut state, attention(11), UNFOCUSED, 2_500).is_some());
}

#[test]
fn keeps_targets_and_kinds_independent_and_bounds_recent_keys() {
    let mut state = NotificationState::default();
    assert!(route(&mut state, attention(11), UNFOCUSED, 1_000).is_some());
    assert!(route(&mut state, attention(12), UNFOCUSED, 1_001).is_some());
    let done = NotificationIntent::terminal("codex", NotificationKind::Finished, Some(7), 11, None);
    assert!(route(&mut state, done, UNFOCUSED, 1_002).is_some());
    for leaf in 13..(11 + MAX_RECENT as u32) {
        assert!(route(&mut state, attention(leaf), UNFOCUSED, 1_003).is_some());
    }
    assert_eq!(state.recent.len(), MAX_RECENT);
    assert!(route(&mut state, attention(11), UNFOCUSED, 1_004).is_some());
    assert!(route(&mut state, attention(11), UNFOCUSED, 1_005).is_none());
}

#[test]
fn formats_agent_labels_case_insensitively_with_fallback() {
    for (name, label) in [
        ("claude", "Claude Code"),
        ("CLAUDE", "Claude Code"),
        ("gEmInI", "Gemini"),
        ("codex", "Codex"),
        ("pi", "Pi"),
        ("opencode", "OpenCode"),
        ("grok", "Grok"),
        ("agy", "Antigravity"),
        ("terax", "Terax"),
        ("foobar", "Foobar"),
        ("", "Agent"),
    ] {
        assert_eq!(display_agent(name), label);
    }
}

#[test]
fn local_status_updates_badges_and_only_notifies_for_transitions() {
    let mut run = LocalRunState::default();
    assert!(run.update(LocalRunStatus::Idle, None).is_none());
    assert!(run.update(LocalRunStatus::Thinking, None).is_none());
    assert_eq!(run.live_status(), Some(LocalAgentStatus::Working));
    assert!(run.update(LocalRunStatus::Streaming, None).is_none());
    assert_eq!(run.live_status(), Some(LocalAgentStatus::Working));

    let approval = run.update(LocalRunStatus::AwaitingApproval, None).unwrap();
    assert_eq!(run.live_status(), Some(LocalAgentStatus::Waiting));
    assert_eq!(approval.target.source, AgentSource::Local);
    assert_eq!(approval.target.kind, NotificationKind::Attention);
    assert_eq!(approval.title, "Terax needs your approval");
    assert_eq!(approval.body.as_deref(), Some("Approve a tool to continue"));
    assert!(run.update(LocalRunStatus::AwaitingApproval, None).is_none());

    let finished = run.update(LocalRunStatus::Idle, None).unwrap();
    assert_eq!(finished.target.kind, NotificationKind::Finished);
    assert_eq!(finished.title, "Terax finished");
    assert_eq!(run.live_status(), None);
    let mut notifications = NotificationState::default();
    assert_eq!(
        route(&mut notifications, finished, FOCUSED_HIDDEN, 1_000)
            .unwrap()
            .delivery,
        NotificationDelivery::Toast
    );
    let error = run
        .update(LocalRunStatus::Error, Some("timeout".into()))
        .unwrap();
    assert_eq!(error.target.kind, NotificationKind::Error);
    assert_eq!(error.title, "Terax run failed");
    assert_eq!(error.body.as_deref(), Some("timeout"));
    assert_eq!(run.live_status(), None);
    assert!(run
        .update(LocalRunStatus::Error, Some("new error".into()))
        .is_none());
    assert!(run.update(LocalRunStatus::Idle, None).is_none());
}
