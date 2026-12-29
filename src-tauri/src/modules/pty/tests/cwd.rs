use super::*;

const JOB: Leader = Leader { pid: 7, start: 20 };

#[test]
fn command_needs_a_stable_leader_and_one_last_check_then_sleeps() {
    let now = Instant::now();
    let mut t = Tracker::default();
    t.marker(b"A");
    t.marker(b"B");
    assert!(!t.due(now, true));
    assert_eq!(t.deadline, None);
    t.marker(b"C;ssh remote");
    assert!(!t.due(now, true));
    let first = now + SETTLE;
    assert!(t.due(first, false));
    assert_eq!(t.observe(first, Some(JOB)), None);
    let next = first + INTERVAL;
    assert!(!t.due(next - Duration::from_millis(1), true));
    assert!(t.due(next, false));
    assert_eq!(t.observe(next, Some(JOB)), Some(JOB));
    assert_eq!(t.deadline, None);
    assert!(!t.due(next + INTERVAL, false));
    assert!(!t.due(next, true));
    assert_eq!(t.deadline, Some(next + INTERVAL));
    t.marker(b"D;0");
    assert!(!t.due(next + INTERVAL, true));
    assert_eq!(t.deadline, None);
}

#[test]
fn exit_reuse_or_a_different_job_cannot_inherit_stability_or_keep_polling() {
    let start = Instant::now();
    assert_eq!(
        stable_leader(Some((JOB, start)), Some(JOB), start + SETTLE),
        None
    );
    for changed in [
        None,
        Some(Leader { pid: 8, ..JOB }),
        Some(Leader { start: 21, ..JOB }),
    ] {
        let now = Instant::now();
        let mut t = Tracker::default();
        t.marker(b"C;tmux");
        t.due(now, true);
        assert_eq!(t.observe(now + SETTLE, Some(JOB)), None);
        let last = now + SETTLE + INTERVAL;
        assert!(t.due(last, false));
        assert_eq!(t.observe(last, changed), None);
        assert_eq!(t.deadline, None);
    }
}

#[test]
fn non_utf8_directory_is_never_displayed_lossily() {
    let path = std::ffi::OsString::from_vec(b"/tmp/\xff".to_vec());
    assert_eq!(candidate_path(path.into(), Some("/current")), None);
    assert_eq!(candidate_path("relative".into(), None), None);
    assert_eq!(candidate_path("/current".into(), Some("/current")), None);
}

#[test]
fn nested_prompt_cancels_the_sample_and_only_the_previous_folder_can_be_restored() {
    let now = Instant::now();
    let mut t = Tracker {
        restore: Some(("/old path".into(), "/foreground".into())),
        ..Tracker::default()
    };
    t.marker(b"C;bash");
    t.due(now, true);
    assert!(!t.prompt(b"file://remote/old%20path"));
    assert_eq!(t.reported, None);
    t.marker(b"D");
    assert_eq!(t.deadline, None);
    assert_eq!(t.reported.take(), Some(Prompt::Boundary));
    assert!(t.prompt(b"file://host/old%20path"));
    t.marker(b"A");
    t.marker(b"B");
    assert_eq!(t.reported.take(), Some(Prompt::Repeated));
    assert!(!t.due(now + INTERVAL, true));
    assert_eq!(t.deadline, None);
    t.marker(b"D;0");
    assert!(t.prompt(b"file:///new"));
    assert_eq!(t.reported, Some(Prompt::Changed));
}

#[test]
fn linux_start_time_and_process_group_survive_awkward_command_names() {
    let stat = b"7 (a) b\xff) S 6 7 6 0 7 0 0 0 0 0 0 0 0 0 0 0 1 0 12345 0";
    assert_eq!(stat_start(stat, 7), Some(12345));
    assert_eq!(stat_start(stat, 6), None);
    assert_eq!(stat_start(b"7 (gone) Z", 7), None);
}

#[test]
fn keep_symlink_spelling_and_ignore_deleted_or_replaced_directories() {
    let root = tempfile::tempdir().unwrap();
    let dir = root.path().join("target");
    let alias = root.path().join("logical");
    std::fs::create_dir(&dir).unwrap();
    std::os::unix::fs::symlink(&dir, &alias).unwrap();
    let stat = dir.metadata().unwrap();
    let path = dir.to_str().unwrap();
    let check = |old| changed_directory(path.into(), old, stat.dev(), stat.ino());
    assert_eq!(check(None).as_deref(), Some(path));
    assert_eq!(check(Some(path)), None);
    assert_eq!(check(alias.to_str()), None);
    std::fs::rename(&dir, root.path().join("moved")).unwrap();
    assert_eq!(check(None), None);
    std::fs::create_dir(&dir).unwrap();
    assert_eq!(check(None), None);
    assert_eq!(directory(i32::MAX, None), None);
}
