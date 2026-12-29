use super::*;

fn ms(ms: u64) -> Duration {
    Duration::from_millis(ms)
}

fn summary() -> ScmSummary {
    ScmSummary {
        repo_root: "/repo".into(),
        branch: "main".into(),
        upstream: Some("origin/main".into()),
        ahead: 0,
        behind: 0,
        is_detached: false,
        is_loading: false,
        truncated: false,
        changed_count: 0,
        added: 0,
        removed: 0,
        staged_count: 0,
        unstaged_count: 0,
        local_error: None,
        last_remote_error: None,
    }
}

fn file(path: &str, staged: bool, unstaged: bool) -> ScmFile {
    ScmFile {
        path: path.into(),
        original_path: None,
        index_status: if staged { "M" } else { "." }.into(),
        worktree_status: if unstaged { "M" } else { "." }.into(),
        staged,
        unstaged,
        untracked: false,
        status_label: "modified".into(),
    }
}

#[test]
fn reconcile_publishes_only_changed_paths_and_tracks_both_groups() {
    let mut model = ScmModel::opened(summary());
    let a = file("a", true, false);
    let b = file("dir/b", false, true);
    let (_, patch) = model.reconcile(summary(), [a.clone(), b.clone()]);
    assert_eq!(patch.upsert.keys().collect::<Vec<_>>(), ["a", "dir/b"]);
    assert_eq!(model.summary.as_ref().unwrap().changed_count, 2);
    assert_eq!(model.summary.as_ref().unwrap().staged_count, 1);
    assert_eq!(model.summary.as_ref().unwrap().unstaged_count, 1);

    let both = file("a", true, true);
    let (changed, patch) = model.reconcile(summary(), [b.clone(), both.clone()]);
    assert!(changed);
    assert_eq!(patch.upsert.keys().collect::<Vec<_>>(), ["a"]);
    assert!(patch.remove.is_empty());
    assert_eq!(model.summary.as_ref().unwrap().unstaged_count, 2);

    let (changed, patch) = model.reconcile(summary(), [both.clone(), b.clone()]);
    assert!(!changed);
    assert!(patch.upsert.is_empty() && patch.remove.is_empty());

    let (_, patch) = model.reconcile(summary(), [both]);
    assert!(patch.upsert.is_empty());
    assert_eq!(patch.remove.into_iter().collect::<Vec<_>>(), ["dir/b"]);
}

#[test]
fn coalesces_one_thousand_events_and_goes_idle() {
    let mut queue = RefreshQueue::default();
    for i in 0..1000 {
        queue.request(ms(i / 10), RefreshMode::Local, true);
    }
    assert_eq!(queue.take_due(ms(199)), None);
    assert_eq!(queue.take_due(ms(200)), Some(RefreshMode::Local));
    assert_eq!(queue.take_due(ms(60_000)), None);
}

#[test]
fn continuous_watch_changes_do_not_postpone_refresh() {
    let mut queue = RefreshQueue::default();
    let mut calls = 0;
    queue.request(ms(0), RefreshMode::Local, true);
    assert_eq!(queue.take_due(ms(200)), Some(RefreshMode::Local));
    queue.completed(ms(200));
    calls += 1;
    for i in 0..20 {
        queue.request(ms(200 + i * 50), RefreshMode::Local, true);
        if queue.take_due(ms(250 + i * 50)).is_some() {
            queue.completed(ms(250 + i * 50));
            calls += 1;
        }
    }
    assert_eq!(calls, 6);
}

#[test]
fn changes_during_status_leave_one_follow_up_and_disposal_cancels_it() {
    let mut queue = RefreshQueue::default();
    queue.request(ms(0), RefreshMode::Local, false);
    assert_eq!(queue.take_due(ms(0)), Some(RefreshMode::Local));
    for _ in 0..100 {
        queue.request(ms(200), RefreshMode::Local, true);
    }
    assert_eq!(queue.take_due(ms(1000)), None);
    queue.completed(ms(1000));
    assert_eq!(queue.take_due(ms(1199)), None);
    assert_eq!(queue.take_due(ms(1200)), Some(RefreshMode::Local));
    queue.completed(ms(1200));
    assert_eq!(queue.take_due(ms(2000)), None);

    queue.request(ms(2200), RefreshMode::Local, true);
    queue.cancel_pending();
    assert_eq!(queue.take_due(ms(10000)), None);
    queue.request(ms(10001), RefreshMode::Local, false);
    assert_eq!(queue.take_due(ms(10001)), Some(RefreshMode::Local));
}

#[test]
fn upgrades_pending_refresh_and_limits_focus_and_automatic_fetch() {
    let mut queue = RefreshQueue::default();
    queue.request(ms(0), RefreshMode::Local, true);
    queue.request(ms(10), RefreshMode::Auto, false);
    queue.request(ms(20), RefreshMode::Always, false);
    assert_eq!(queue.take_due(ms(20)), Some(RefreshMode::Always));
    queue.completed(ms(10_000));

    assert!(!queue.should_fetch(ms(0), RefreshMode::Auto, false));
    assert!(queue.should_fetch(ms(0), RefreshMode::Auto, true));
    queue.fetched(ms(0));
    assert!(!queue.should_fetch(ms(299_999), RefreshMode::Auto, true));
    assert!(queue.should_fetch(ms(300_000), RefreshMode::Auto, true));
    assert!(queue.should_fetch(ms(1), RefreshMode::Always, true));
    assert!(!queue.should_fetch(ms(600_000), RefreshMode::Local, true));
}

#[test]
fn focus_debounces_then_checks_recency_and_cancels_per_window() {
    let mut queue = RefreshQueue::default();
    queue.completed(ms(10_000));
    queue.request_focus(ms(11_099), "main");
    assert_eq!(queue.take_due(ms(11_499)), None);

    queue.request_focus(ms(11_500), "main");
    queue.request_focus(ms(11_600), "main");
    queue.request_focus(ms(11_700), "other");
    queue.cancel_focus("other");
    assert_eq!(queue.take_due(ms(11_900)), None);
    assert_eq!(queue.take_due(ms(12_000)), Some(RefreshMode::Focus));
    queue.completed(ms(12_000));
    assert_eq!(queue.next_due(), None);

    queue.request_focus(ms(13_100), "main");
    assert_eq!(queue.take_due(ms(13_499)), None);
    assert_eq!(queue.take_due(ms(13_500)), Some(RefreshMode::Focus));
}

#[test]
fn upstream_and_divergence_choose_the_remote_action() {
    let mut status = summary();
    assert_eq!(status.contextual_action(), Some(RemoteAction::Fetch));
    status.behind = 2;
    assert_eq!(status.contextual_action(), Some(RemoteAction::Pull));
    status.ahead = 1;
    assert_eq!(status.contextual_action(), None);
    status.behind = 0;
    assert_eq!(status.contextual_action(), Some(RemoteAction::Push));
    status.upstream = None;
    assert_eq!(status.contextual_action(), None);
}

#[test]
fn pins_are_idempotent_and_isolated_by_space_and_workspace() {
    let mut targets = RepositoryTargets::default();
    for _ in 0..2 {
        targets.set("a".into(), "local".into(), Some("/repos/a".into()));
    }
    targets.set("a".into(), "wsl:Ubuntu".into(), Some("/repos/wsl".into()));
    targets.set("b".into(), "local".into(), Some("/repos/b".into()));
    assert_eq!(targets.get("a", "local"), Some("/repos/a"));
    assert_eq!(targets.get("a", "wsl:Ubuntu"), Some("/repos/wsl"));
    assert_eq!(targets.get("b", "local"), Some("/repos/b"));
    assert_eq!(targets.get("c", "local"), None);
    targets.set("a".into(), "local".into(), None);
    assert_eq!(targets.get("a", "local"), None);
    assert_eq!(targets.get("b", "local"), Some("/repos/b"));
}
