use super::*;

struct RegistrationBackend(Box<dyn FnMut() + Send>);

impl Backend for RegistrationBackend {
    #[cfg(not(target_os = "macos"))]
    fn rewatch(&mut self, _: &Path) -> Replacement {
        (self.0)();
        Replacement::Watching
    }

    fn covers(&self, _: &[PathBuf]) -> bool {
        true
    }

    fn sync(&mut self, _: &WatchSet) {
        (self.0)();
    }
}

fn registration(on_sync: impl FnMut() + Send + 'static) -> (Running, mpsc::Receiver<Batch>) {
    let (tx, rx) = mpsc::channel();
    (
        Running {
            shared: Arc::new(Shared {
                set: Mutex::new(WatchSet::default()),
                dirs: Arc::new(RwLock::new(Arc::new(DirSet::new()))),
            }),
            backend: Box::new(RegistrationBackend(Box::new(on_sync))),
            tx,
        },
        rx,
    )
}

#[cfg(not(target_os = "macos"))]
#[test]
fn a_recreation_enqueued_before_git_drops_the_old_directory_is_not_lost() {
    let (mut running, _rx) = registration(|| panic!("no registration remains on the child"));
    let mut pending = Pending::default();
    {
        let mut set = running.shared.set.lock().unwrap();
        for dir in ["/repo", "/repo/child"] {
            assert!(set.add_dir(dir.into(), dir.into()));
        }
        let create =
            notify::Event::new(notify::EventKind::Create(notify::event::CreateKind::Folder))
                .add_path("/repo/child".into());
        pending.merge(portable::changes(&create, &set.snapshot()));
        assert!(set.remove_dir("/repo/child"));
    }
    running.rewatch(&mut pending);
    let changes = resolve_changes_with(pending, &running.shared, &|_| None);
    assert_eq!(changes.touched, ["/repo/child"]);
    assert_eq!(
        changes.replacements.get("/repo/child"),
        Some(&Replacement::Recheck)
    );
    assert!(changes.report.contains(&"/repo".to_owned()));
}

#[cfg(not(target_os = "macos"))]
#[test]
fn a_sibling_write_cannot_hide_a_registered_directory_removal() {
    for edit_first in [true, false] {
        let temp = tempfile::tempdir().unwrap();
        let root = temp.path().canonicalize().unwrap();
        let child = root.join("child");
        std::fs::create_dir(&child).unwrap();
        let (mut running, _rx) = registration(|| {});
        running.shared = Arc::new(shared_watching(&root));
        assert!(running
            .shared
            .set
            .lock()
            .unwrap()
            .add_dir(to_canon(&child), child.clone()));
        std::fs::remove_dir(&child).unwrap();
        let mut pending = Pending::default();
        for edit in [edit_first, !edit_first] {
            pending.merge(if edit {
                Batch {
                    dirs: vec![to_canon(&root)],
                    listing: plan::ListingChange {
                        content_only: true,
                        forced: false,
                    },
                    ..Batch::default()
                }
            } else {
                Batch {
                    subtrees: vec![to_canon(&child)],
                    ..Batch::default()
                }
            });
        }
        running.rewatch(&mut pending);
        assert!(pending.listing_change(&to_canon(&root)).forced);
        let changes = resolve_changes(pending, &running.shared);
        assert!(changes.report.contains(&to_canon(&root)));
        assert!(changes.touched.contains(&to_canon(&root)));
    }
}

#[cfg(not(target_os = "macos"))]
#[test]
fn a_missing_directory_invalidates_open_files_without_reading_a_replacement() {
    let temp = tempfile::tempdir().unwrap();
    let root = temp.path().canonicalize().unwrap();
    let dir = root.join("folder");
    let file = dir.join("tracked.txt");
    std::fs::create_dir(&dir).unwrap();
    std::fs::write(&file, "old").unwrap();
    let (mut running, _rx) = registration(|| {});
    let mut set = running.shared.set.lock().unwrap();
    assert!(set.add_dir(to_canon(&dir), dir.clone()));
    assert!(set.add_file(to_canon(&dir), to_canon(&file), FileStamp::of(&file)));
    drop(set);
    std::fs::rename(&dir, root.join("previous")).unwrap();
    let (tx, _events) = mpsc::channel();
    running.backend = Box::new(
        portable::Notify::new(Sink {
            tx,
            dirs: Default::default(),
            index: Default::default(),
        })
        .unwrap(),
    );
    let mut pending = Pending::default();
    pending.merge(Batch {
        subtrees: vec![to_canon(&dir)],
        dirs: vec![to_canon(&dir)],
        ..Batch::default()
    });
    running.rewatch(&mut pending);
    #[cfg(unix)]
    std::os::unix::fs::symlink(root.join("previous"), &dir).unwrap();
    let changes = resolve_changes_with(pending, &running.shared, &|_| {
        panic!("a retired path must not be scanned")
    });
    assert!(changes.report.contains(&to_canon(&file)));
    assert!(changes.report.contains(&to_canon(&dir)));
    assert_eq!(changes.touched, [to_canon(&dir)]);
}

#[cfg(not(target_os = "macos"))]
#[test]
fn a_parent_listing_refresh_stays_separate_from_git_touches() {
    let temp = tempfile::tempdir().unwrap();
    let root = temp.path().canonicalize().unwrap();
    let child = root.join("child");
    std::fs::create_dir(&child).unwrap();
    let (mut running, _rx) = registration(|| {});
    for path in [&root, &child] {
        assert!(running
            .shared
            .set
            .lock()
            .unwrap()
            .add_dir(to_canon(path), path.clone()));
    }
    for direct in [false, true] {
        if direct {
            std::fs::write(root.join("sibling"), "new").unwrap();
        }
        let mut pending = Pending::default();
        pending.merge(Batch {
            subtrees: vec![to_canon(&child)],
            dirs: if direct {
                vec![to_canon(&root)]
            } else {
                Vec::new()
            },
            ..Batch::default()
        });
        running.rewatch(&mut pending);
        let changes = resolve_changes(pending, &running.shared);
        assert!(changes.report.contains(&to_canon(&root)));
        assert_eq!(changes.touched.contains(&to_canon(&root)), direct);
        assert!(changes.touched.contains(&to_canon(&child)));
    }
}

#[cfg(not(target_os = "macos"))]
#[test]
fn nested_replacements_only_rearm_live_directories_once() {
    let calls = Arc::new(std::sync::atomic::AtomicUsize::new(0));
    let count = calls.clone();
    let (mut running, _rx) = registration(move || {
        count.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
    });
    let mut pending = Pending::default();
    {
        let mut set = running.shared.set.lock().unwrap();
        for path in [
            "/repo",
            "/repo/src",
            "/repo/src/lib",
            "/repo/src2",
            "/repo/src/removed",
        ] {
            assert!(set.add_dir(path.into(), PathBuf::from(path)));
        }
        assert!(!set.add_dir("/repo/src".into(), "/repo/src".into()));
        pending.merge(Batch {
            subtrees: vec!["/repo/src".into(), "/repo/src/lib".into()],
            dirs: vec!["/repo".into(), "/repo/src/removed".into()],
            ..Batch::default()
        });
        assert!(set.remove_dir("/repo/src/removed"));
    }
    running.rewatch(&mut pending);
    let mut set = running.shared.set.lock().unwrap();
    assert_eq!(calls.load(std::sync::atomic::Ordering::Relaxed), 2);
    assert_eq!(
        pending.resolve(set.dir_keys()),
        ["/repo", "/repo/src", "/repo/src/lib"]
    );
    assert!(!set.remove_dir("/repo/src"));
    assert!(set.remove_dir("/repo/src"));
}

#[cfg(unix)]
#[test]
fn teardown_keeps_the_canonical_key_when_a_child_of_an_alias_disappears() {
    let temp = tempfile::tempdir().unwrap();
    let root = temp.path().canonicalize().unwrap();
    let actual = root.join("real");
    let alias = root.join("shortcut");
    std::fs::create_dir_all(actual.join("child")).unwrap();
    std::os::unix::fs::symlink(&actual, &alias).unwrap();
    let watched = alias.join("child");
    let raw = to_canon(watched.join("file"));
    let (dir, key, _) = canonical_file(&WorkspaceEnv::Local, &raw).unwrap();
    std::fs::remove_dir(actual.join("child")).unwrap();
    let parent = canonical_or_resolved(&watched);
    assert_eq!(to_canon(&parent), dir);
    assert_eq!(to_canon(parent.join("file")), key);
}

#[test]
fn registration_reconciles_changes_without_a_backend_event() {
    for operation in ["create", "delete", "rename", "edit"] {
        let dir = tempfile::tempdir().unwrap();
        let file = dir.path().join("before.txt");
        std::fs::write(&file, "before").unwrap();
        let baseline = ListingSnapshot::read(dir.path(), &plan::listing_signature);
        let file_stamp = FileStamp::of(&file);
        let root = dir.path().to_path_buf();
        let (mut running, rx) = registration(move || {
            match operation {
                "create" => std::fs::write(root.join("after.txt"), "new").unwrap(),
                "delete" => std::fs::remove_file(root.join("before.txt")).unwrap(),
                "rename" => {
                    std::fs::rename(root.join("before.txt"), root.join("after.txt")).unwrap()
                }
                "edit" => {
                    std::fs::write(root.join("before.txt"), "changed during registration").unwrap()
                }
                _ => unreachable!(),
            }
            // The OS watch is installed only after this change; no callback is emitted.
        });
        running.add(
            [(dir.path().to_path_buf(), baseline)],
            [(to_canon(dir.path()), to_canon(&file), file_stamp)],
        );
        let mut pending = Pending::default();
        pending.merge(
            rx.try_recv()
                .expect("registration must queue a reconciliation"),
        );
        let changes = resolve_changes(pending, &running.shared);
        let expected = if operation == "edit" {
            to_canon(&file)
        } else {
            to_canon(dir.path())
        };
        assert!(
            changes.report.contains(&expected),
            "{operation}: {:?}",
            changes.report
        );
        assert_eq!(changes.touched, vec![to_canon(dir.path())]);
    }
}

#[test]
fn registration_without_changes_is_quiet_and_duplicates_do_not_rescan() {
    let dir = tempfile::tempdir().unwrap();
    let file = dir.path().join("file.txt");
    std::fs::write(&file, "unchanged").unwrap();
    let syncs = Arc::new(std::sync::atomic::AtomicUsize::new(0));
    let count = syncs.clone();
    let (mut running, rx) = registration(move || {
        count.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
    });
    for index in 0..2 {
        running.add(
            [(
                dir.path().to_path_buf(),
                ListingSnapshot::read(dir.path(), &plan::listing_signature),
            )],
            [(to_canon(dir.path()), to_canon(&file), FileStamp::of(&file))],
        );
        if index == 0 {
            let mut pending = Pending::default();
            let batch = rx.try_recv().unwrap();
            assert_eq!(
                batch.dirs.len(),
                1,
                "the file and directory share one check"
            );
            assert!(batch.listing.forced);
            pending.merge(batch);
            assert!(resolve_changes(pending, &running.shared).report.is_empty());
        }
        assert!(
            rx.try_recv().is_err(),
            "existing subscriptions need no new reconciliation"
        );
    }
    assert_eq!(syncs.load(std::sync::atomic::Ordering::SeqCst), 1);
    let mut set = running.shared.set.lock().unwrap();
    assert!(!set.remove_dir(&to_canon(dir.path())));
    set.remove_file(&to_canon(dir.path()), &to_canon(&file));
    std::fs::write(&file, "still watched after one unsubscribe").unwrap();
    assert_eq!(
        set.changed_files_in(&to_canon(dir.path()), &|path| FileStamp::of(
            std::path::Path::new(path)
        )),
        vec![to_canon(&file)]
    );
    assert!(set.remove_dir(&to_canon(dir.path())));
    set.remove_file(&to_canon(dir.path()), &to_canon(&file));
    assert!(set.is_empty());
}

#[test]
fn a_new_file_in_an_existing_directory_is_reconciled() {
    let dir = tempfile::tempdir().unwrap();
    let file = dir.path().join("file.txt");
    std::fs::write(&file, "before").unwrap();
    let syncs = Arc::new(std::sync::atomic::AtomicUsize::new(0));
    let count = syncs.clone();
    let (mut running, rx) = registration(move || {
        count.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
    });
    running.add(
        [(
            dir.path().to_path_buf(),
            ListingSnapshot::read(dir.path(), &plan::listing_signature),
        )],
        [],
    );
    let mut initial = Pending::default();
    initial.merge(rx.try_recv().unwrap());
    assert!(resolve_changes(initial, &running.shared).report.is_empty());
    let before = FileStamp::of(&file);
    // An existing watch may already have delivered this write before add_file.
    std::fs::write(&file, "changed before file registration").unwrap();
    running.add([], [(to_canon(dir.path()), to_canon(&file), before)]);
    let mut pending = Pending::default();
    pending.merge(
        rx.try_recv()
            .expect("new files need reconciliation even without a backend sync"),
    );
    assert_eq!(
        resolve_changes_with(pending, &running.shared, &|_| {
            panic!("a file-only registration must not enumerate its directory")
        })
        .report,
        vec![to_canon(&file)]
    );
    assert_eq!(syncs.load(std::sync::atomic::Ordering::SeqCst), 1);
}

fn shared_watching(dir: &std::path::Path) -> Shared {
    let key = to_canon(dir);
    let mut set = WatchSet::default();
    assert!(set.add_dir(key.clone(), dir.to_path_buf()));
    let baseline = ListingSnapshot::read(dir, &plan::listing_signature);
    set.record_listing(&key, baseline.signature);
    set.record_listing_stamp(&key, baseline.stamp);
    Shared {
        set: Mutex::new(set),
        dirs: Arc::new(RwLock::new(Arc::new(DirSet::new()))),
    }
}

fn burst(dir: &std::path::Path) -> Pending {
    let mut pending = Pending::default();
    pending.merge(Batch {
        dirs: vec![to_canon(dir)],
        subtrees: Vec::new(),
        ..Batch::default()
    });
    pending
}

#[test]
fn repeated_content_edits_do_not_enumerate_a_wide_directory() {
    let dir = tempfile::tempdir().unwrap();
    for i in 0..1000 {
        std::fs::write(dir.path().join(format!("{i}.txt")), "").unwrap();
    }
    let shared = shared_watching(dir.path());
    let reusable = shared
        .set
        .lock()
        .unwrap()
        .listing_stamp(&to_canon(dir.path()))
        .is_some_and(|stamp| stamp.can_skip(&stamp, false));
    let expected_scans = if reusable { 0 } else { 9 };
    let scans = std::cell::Cell::new(0);
    let scan = |path: &std::path::Path| {
        scans.set(scans.get() + 1);
        plan::listing_signature(path)
    };
    for i in 1..10 {
        std::fs::write(dir.path().join("0.txt"), "x".repeat(i)).unwrap();
        let changes = resolve_changes_with(burst(dir.path()), &shared, &scan);
        assert!(changes.report.is_empty());
    }
    assert_eq!(
        scans.get(),
        expected_scans,
        "only uncertain directory metadata should require a scan"
    );
    std::fs::rename(dir.path().join("0.txt"), dir.path().join("renamed.txt")).unwrap();
    let changes = resolve_changes_with(burst(dir.path()), &shared, &scan);
    assert_eq!(changes.report, vec![to_canon(dir.path())]);
    assert_eq!(scans.get(), expected_scans + 1);
}

#[test]
fn content_only_batches_skip_listing_but_still_report_registered_files() {
    let dir = tempfile::tempdir().unwrap();
    let file = dir.path().join("open.txt");
    std::fs::write(&file, "old").unwrap();
    let shared = shared_watching(dir.path());
    shared.set.lock().unwrap().add_file(
        to_canon(dir.path()),
        to_canon(&file),
        FileStamp::of(&file),
    );
    std::fs::write(&file, "new content").unwrap();
    let mut pending = Pending::default();
    pending.merge(Batch {
        dirs: vec![to_canon(dir.path())],
        listing: plan::ListingChange {
            content_only: true,
            forced: false,
        },
        ..Batch::default()
    });
    let changes = resolve_changes_with(pending, &shared, &|_| {
        panic!("content-only event must not enumerate")
    });
    assert_eq!(changes.report, vec![to_canon(&file)]);
}

#[cfg(unix)]
#[test]
fn restoring_directory_mtime_cannot_hide_a_rename() {
    let dir = tempfile::tempdir().unwrap();
    std::fs::write(dir.path().join("before.txt"), "").unwrap();
    let directory = std::fs::File::open(dir.path()).unwrap();
    let original = std::time::SystemTime::UNIX_EPOCH + std::time::Duration::new(123456, 123456789);
    directory.set_modified(original).unwrap();
    let shared = shared_watching(dir.path());
    // Give the filesystem change clock a tick; the mtime is restored below.
    std::thread::sleep(std::time::Duration::from_millis(20));
    std::fs::rename(dir.path().join("before.txt"), dir.path().join("after.txt")).unwrap();
    directory.set_modified(original).unwrap();
    let changes = resolve_changes(burst(dir.path()), &shared);
    assert_eq!(changes.report, vec![to_canon(dir.path())]);
}

#[test]
fn content_edits_through_an_ignore_alias_still_update_the_listing() {
    let dir = tempfile::tempdir().unwrap();
    let ignore = dir.path().join(".gitignore");
    let alias = dir.path().join("rules.txt");
    std::fs::write(&ignore, "old").unwrap();
    std::fs::hard_link(&ignore, &alias).unwrap();
    let shared = shared_watching(dir.path());
    std::fs::write(&alias, "a new ignore rule").unwrap();
    let mut pending = Pending::default();
    pending.merge(Batch {
        dirs: vec![to_canon(dir.path())],
        listing: plan::ListingChange {
            content_only: true,
            forced: false,
        },
        ..Batch::default()
    });
    let changes = resolve_changes(pending, &shared);
    assert_eq!(changes.report, vec![to_canon(dir.path())]);
}

#[test]
fn ignore_edits_and_uncertain_events_still_scan_the_listing() {
    let dir = tempfile::tempdir().unwrap();
    let ignore = dir.path().join(".gitignore");
    std::fs::write(&ignore, "old").unwrap();
    let shared = shared_watching(dir.path());
    let scans = std::cell::Cell::new(0);
    let scan = |path: &std::path::Path| {
        scans.set(scans.get() + 1);
        plan::listing_signature(path)
    };
    std::fs::write(&ignore, "a new ignore rule").unwrap();
    let changed = resolve_changes_with(burst(dir.path()), &shared, &scan);
    assert_eq!(changed.report, vec![to_canon(dir.path())]);
    assert_eq!(scans.get(), 1);
    let mut dropped = Pending::default();
    dropped.merge(Batch {
        subtrees: vec![to_canon(dir.path())],
        ..Batch::default()
    });
    resolve_changes_with(dropped, &shared, &scan);
    assert_eq!(
        scans.get(),
        2,
        "dropped events force a scan even with stable metadata"
    );
}

#[test]
fn taps_are_registered_and_removed_by_id_and_cost_nothing_when_absent() {
    let state = FsWatchState::default();
    assert!(state.taps.read().unwrap().is_empty());

    let seen = Arc::new(Mutex::new(Vec::<String>::new()));
    let sink = seen.clone();
    let first = state.add_tap(Arc::new(move |dirs: &[String], _| {
        sink.lock().unwrap().extend(dirs.iter().cloned());
    }));
    let second = state.add_tap(Arc::new(|_, _| {}));
    assert_ne!(first, second);
    assert_eq!(state.taps.read().unwrap().len(), 2);

    for (_, tap) in state.taps.read().unwrap().iter() {
        tap(&["/watched/dir".to_string()], &HashMap::new());
    }
    assert_eq!(*seen.lock().unwrap(), vec!["/watched/dir".to_string()]);

    state.remove_tap(first);
    state.remove_tap(first);
    let remaining = state.taps.read().unwrap();
    assert_eq!(remaining.len(), 1);
    assert_eq!(remaining[0].0, second);
}

#[test]
fn edits_in_place_reach_the_index_but_not_the_frontend() {
    let dir = tempfile::tempdir().unwrap();
    std::fs::write(dir.path().join("a.ts"), "one").unwrap();
    let shared = shared_watching(dir.path());

    std::fs::write(dir.path().join("a.ts"), "two, longer").unwrap();
    let changes = resolve_changes(burst(dir.path()), &shared);
    assert_eq!(changes.touched, vec![to_canon(dir.path())]);
    assert!(
        changes.report.is_empty(),
        "nothing the explorer shows moved"
    );

    std::fs::write(dir.path().join("b.ts"), "").unwrap();
    let changes = resolve_changes(burst(dir.path()), &shared);
    assert_eq!(changes.report, vec![to_canon(dir.path())]);

    let changes = resolve_changes(burst(dir.path()), &shared);
    assert!(changes.report.is_empty(), "the new listing is now known");

    std::fs::remove_file(dir.path().join("b.ts")).unwrap();
    let changes = resolve_changes(burst(dir.path()), &shared);
    assert_eq!(changes.report, vec![to_canon(dir.path())]);
}

#[test]
fn ignore_rule_edits_are_reported_separately_from_ordinary_listing_changes() {
    let dir = tempfile::tempdir().unwrap();
    let ignore = dir.path().join(".gitignore");
    std::fs::write(&ignore, "before\n").unwrap();
    let shared = shared_watching(dir.path());

    std::fs::write(dir.path().join("ordinary"), "").unwrap();
    let changes = resolve_changes(burst(dir.path()), &shared);
    assert_eq!(changes.report, [to_canon(dir.path())]);
    assert!(changes.ignore_rules.is_empty());

    std::fs::write(ignore, "src/*.txt\n").unwrap();
    let changes = resolve_changes(burst(dir.path()), &shared);
    assert_eq!(changes.ignore_rules, [to_canon(dir.path())]);
}

#[test]
fn a_registered_file_is_still_reported_when_only_its_contents_change() {
    let dir = tempfile::tempdir().unwrap();
    let file = dir.path().join("open.ts");
    std::fs::write(&file, "one").unwrap();
    let shared = shared_watching(dir.path());
    shared.set.lock().unwrap().add_file(
        to_canon(dir.path()),
        to_canon(&file),
        FileStamp::of(&file),
    );

    std::fs::write(&file, "two, a different length").unwrap();
    let changes = resolve_changes(burst(dir.path()), &shared);
    assert_eq!(changes.report, vec![to_canon(&file)]);
}
