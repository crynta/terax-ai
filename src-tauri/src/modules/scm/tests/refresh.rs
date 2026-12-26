use super::*;

fn active_repo() -> Repository {
    Repository {
        topics: ScmTopics {
            repo_id: "r1".into(),
            repo_root: "/repo".into(),
            summary_topic: "git:r1".into(),
            files_topic: "git:r1:files".into(),
        },
        workspace: WorkspaceEnv::Local,
        opened: Instant::now(),
        ready: Notify::new(),
        live: Mutex::new(Live {
            topics: HashMap::from([("main".into(), 1)]),
            running: true,
            generation: 1,
            ..Live::default()
        }),
    }
}

#[test]
fn watcher_admission_and_worker_dispatch_coalesce_a_burst() {
    let repo = active_repo();
    lock(&repo.live).watch_key = Some("/repo".into());
    let mut refreshes = 0;
    let mut dispatch = |at| {
        if let Some(Work::Status(1, RefreshMode::Local)) = next_work(&repo, 1, at) {
            refreshes += 1;
            lock(&repo.live).queue.completed(at);
        }
    };
    for i in 0..1000 {
        let at = Duration::from_millis(i / 10);
        request_watched(&repo, "/repo", &["worktree"], at);
        dispatch(at);
    }
    dispatch(Duration::from_millis(199));
    dispatch(Duration::from_millis(200));
    dispatch(Duration::from_secs(60));
    assert_eq!(refreshes, 1);
}

#[test]
fn watch_retry_catches_changes_after_the_first_status_read() {
    let repo = active_repo();
    let start = Duration::ZERO;
    lock(&repo.live)
        .queue
        .request(start, RefreshMode::Local, false);
    assert!(matches!(next_work(&repo, 1, start), Some(Work::Watch(1))));
    lock(&repo.live).retry_watch(start);
    assert!(matches!(
        next_work(&repo, 1, start),
        Some(Work::Status(1, RefreshMode::Local))
    ));
    lock(&repo.live).queue.completed(start);

    let retry = Duration::from_secs(1);
    assert!(matches!(next_work(&repo, 1, retry), Some(Work::Watch(1))));
    lock(&repo.live).registered("/repo".into(), retry);
    assert!(matches!(
        next_work(&repo, 1, retry),
        Some(Work::Status(1, RefreshMode::Local))
    ));
    lock(&repo.live).queue.completed(retry);
    assert!(matches!(
        next_work(&repo, 1, Duration::from_secs(60)),
        Some(Work::Wait(None))
    ));
}

#[test]
fn first_watch_precedes_the_initial_read_and_does_not_duplicate_it() {
    let repo = active_repo();
    let now = Duration::ZERO;
    lock(&repo.live)
        .queue
        .request(now, RefreshMode::Local, false);
    assert!(matches!(next_work(&repo, 1, now), Some(Work::Watch(1))));
    lock(&repo.live).registered("/repo".into(), now);
    assert!(matches!(
        next_work(&repo, 1, now),
        Some(Work::Status(1, RefreshMode::Local))
    ));
    lock(&repo.live).queue.completed(now);
    assert!(matches!(
        next_work(&repo, 1, Duration::from_secs(60)),
        Some(Work::Wait(None))
    ));
}

#[test]
fn an_editor_save_wakes_only_the_live_wsl_checkout_containing_the_path() {
    let mut repo = active_repo();
    let workspace = WorkspaceEnv::Wsl {
        distro: "Ubuntu".into(),
    };
    repo.workspace = workspace.clone();
    let other = WorkspaceEnv::Wsl {
        distro: "Debian".into(),
    };
    assert!(!request_editor_save(&repo, &other, "/repo/file"));
    assert!(!request_editor_save(&repo, &workspace, "/repo-old/file"));
    assert!(!request_editor_save(&repo, &workspace, "/other/repo/file"));
    assert!(matches!(
        next_work(&repo, 1, Duration::ZERO),
        Some(Work::Wait(None))
    ));
    assert!(request_editor_save(&repo, &workspace, "/repo/src/file"));
    assert!(matches!(
        next_work(&repo, 1, Duration::from_secs(5)),
        Some(Work::Status(1, RefreshMode::Local))
    ));
    lock(&repo.live).topics.clear();
    assert!(!request_editor_save(&repo, &workspace, "/repo/file"));
}

#[test]
fn wsl_reads_on_activation_and_focus_without_a_local_watch() {
    let mut repo = active_repo();
    repo.workspace = WorkspaceEnv::Wsl {
        distro: "Ubuntu".into(),
    };
    let now = Duration::ZERO;
    lock(&repo.live)
        .queue
        .request(now, RefreshMode::Local, false);
    assert!(matches!(
        next_work(&repo, 1, now),
        Some(Work::Status(1, RefreshMode::Local))
    ));
    lock(&repo.live).queue.completed(now);
    assert!(matches!(
        next_work(&repo, 1, Duration::from_secs(60)),
        Some(Work::Wait(None))
    ));
    assert!(request_focus(
        &repo,
        "main",
        repo.opened + Duration::from_secs(61)
    ));
    assert!(matches!(
        next_work(&repo, 1, Duration::from_secs(65)),
        Some(Work::Status(1, RefreshMode::Focus))
    ));
    assert_eq!(lock(&repo.live).watch_attempts, 0);
}

#[test]
fn watch_failures_retry_on_a_bounded_schedule_for_the_current_generation() {
    let repo = active_repo();
    assert!(matches!(
        next_work(&repo, 1, Duration::ZERO),
        Some(Work::Watch(1))
    ));
    lock(&repo.live).retry_watch(Duration::ZERO);
    assert!(matches!(
        next_work(&repo, 1, Duration::ZERO),
        Some(Work::Wait(Some(wait))) if wait == Duration::from_secs(1)
    ));
    assert!(matches!(
        next_work(&repo, 1, Duration::from_secs(1)),
        Some(Work::Watch(1))
    ));
    lock(&repo.live).retry_watch(Duration::from_secs(1));
    assert!(matches!(
        next_work(&repo, 1, Duration::from_secs(5)),
        Some(Work::Watch(1))
    ));
    lock(&repo.live).retry_watch(Duration::from_secs(5));
    assert!(matches!(
        next_work(&repo, 1, Duration::from_secs(10)),
        Some(Work::Wait(None))
    ));
    let mut live = lock(&repo.live);
    live.generation = 3;
    live.watch_attempts = 0;
    live.watch_due = Duration::ZERO;
    drop(live);
    assert!(next_work(&repo, 1, Duration::from_secs(10)).is_none());
    assert!(matches!(
        next_work(&repo, 3, Duration::from_secs(10)),
        Some(Work::Watch(3))
    ));
    lock(&repo.live).watch_key = Some("/repo".into());
    assert!(matches!(
        next_work(&repo, 3, Duration::from_secs(60)),
        Some(Work::Wait(None))
    ));
}

#[test]
fn reopened_generation_dispatches_local_status_while_old_fetch_is_outstanding() {
    let repo = active_repo();
    let now = Duration::ZERO;
    let mut live = lock(&repo.live);
    assert!(live.claim_fetch(1, now, RefreshMode::Always));
    live.generation = 3;
    live.queue.cancel_pending();
    live.queue.request(now, RefreshMode::Local, false);
    live.watch_key = Some("/repo".into());
    assert!(!live.claim_fetch(3, now, RefreshMode::Always));
    drop(live);
    assert!(next_work(&repo, 1, now).is_none());
    assert!(matches!(
        next_work(&repo, 3, now),
        Some(Work::Status(3, RefreshMode::Local))
    ));
    assert!(lock(&repo.live).fetching);
}

#[test]
fn decoration_interest_alone_cannot_admit_fetch() {
    let repo = active_repo();
    let mut live = lock(&repo.live);
    assert!(live.can_fetch(1, Duration::ZERO, RefreshMode::Always));
    live.decorations.insert("explorer".into(), 1);
    live.topics.clear();
    assert!(live.active());
    assert!(!live.claim_fetch(1, Duration::ZERO, RefreshMode::Always));
}

#[test]
fn remote_completion_order_survives_late_delivery_and_a_later_success_clears_the_error() {
    let mut live = Live::default();
    let start = Instant::now();
    let later = start + Duration::from_secs(1);
    live.record_remote(later, Err("fetch error".into()));
    live.record_remote(start, Ok(()));
    assert_eq!(live.remote_result, Some((later, Err("fetch error".into()))));
    let last = later + Duration::from_secs(1);
    live.record_remote(last, Ok(()));
    assert_eq!(live.remote_result, Some((last, Ok(()))));
}

#[test]
fn reenabled_decorations_request_a_status_after_an_inflight_refresh() {
    let mut live = Live::default();
    live.queue
        .request(Duration::ZERO, RefreshMode::Local, false);
    assert_eq!(
        live.queue.take_due(Duration::ZERO),
        Some(RefreshMode::Local)
    );
    live.request_decorations(Duration::from_millis(10), true);
    assert!(live.decorations_pending);
    live.queue.completed(Duration::from_millis(30));
    assert_eq!(live.queue.take_due(Duration::from_millis(229)), None);
    assert_eq!(
        live.queue.take_due(Duration::from_millis(230)),
        Some(RefreshMode::Local)
    );
}
