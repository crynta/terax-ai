use super::*;
use std::sync::atomic::{AtomicUsize, Ordering};

#[test]
fn unrelated_cold_roots_build_without_waiting_for_each_other() {
    let state = FileIndexState::default();
    let a = tree();
    let b = tree();
    let (entered_tx, entered_rx) = std::sync::mpsc::channel();
    let (release_tx, release_rx) = std::sync::mpsc::channel();
    let (done_tx, done_rx) = std::sync::mpsc::channel();
    std::thread::scope(|scope| {
        let state = &state;
        scope.spawn(move || {
            state.get_or_build_with(&key(a.path()), Instant::now(), || {
                entered_tx.send(()).unwrap();
                release_rx.recv().unwrap();
                build_index(&key(a.path()))
            })
        });
        entered_rx.recv().unwrap();
        scope.spawn(move || {
            state.get_or_build(&key(b.path()));
            done_tx.send(()).unwrap();
        });
        let completed = done_rx.recv_timeout(Duration::from_secs(2));
        release_tx.send(()).unwrap();
        assert!(completed.is_ok(), "B must finish while A is paused");
    });
}

#[test]
fn a_live_same_key_waiter_keeps_a_superseded_build_alive() {
    let state = FileIndexState::default();
    let dir = tree();
    let k = key(dir.path());
    let cancelled = std::sync::atomic::AtomicBool::new(false);
    let (entered_tx, entered_rx) = std::sync::mpsc::channel();
    let (release_tx, release_rx) = std::sync::mpsc::channel();
    let (joined_tx, joined_rx) = std::sync::mpsc::channel();
    std::thread::scope(|scope| {
        let state = &state;
        let k = &k;
        let cancelled = &cancelled;
        let first = scope.spawn(move || {
            state.get_or_build_cancellable_with(
                k,
                Instant::now(),
                &|| cancelled.load(Ordering::SeqCst),
                |stop| {
                    entered_tx.send(()).unwrap();
                    release_rx.recv().unwrap();
                    assert!(!stop(), "the other consumer still needs the walk");
                    Some(build_index(k))
                },
            )
        });
        entered_rx.recv().unwrap();
        let second = scope.spawn(move || {
            let checks = std::cell::Cell::new(0);
            state.get_or_build_cancellable_with(
                k,
                Instant::now(),
                &|| {
                    checks.set(checks.get() + 1);
                    if checks.get() == 2 {
                        joined_tx.send(()).unwrap();
                    }
                    false
                },
                |_| panic!("same key must share the build"),
            )
        });
        joined_rx.recv_timeout(Duration::from_secs(2)).unwrap();
        cancelled.store(true, Ordering::SeqCst);
        release_tx.send(()).unwrap();
        assert!(first.join().unwrap().is_none());
        assert!(!second.join().unwrap().unwrap().entries.is_empty());
    });
    assert_eq!(state.slot_count(), 1);
}

#[test]
fn a_waiter_rebuilds_when_the_shared_walk_was_invalidated() {
    let state = FileIndexState::default();
    let dir = tree();
    let k = key(dir.path());
    let (entered_tx, entered_rx) = std::sync::mpsc::channel();
    let (release_tx, release_rx) = std::sync::mpsc::channel();
    let (joined_tx, joined_rx) = std::sync::mpsc::channel();
    std::thread::scope(|scope| {
        let state = &state;
        let k = &k;
        let owner = scope.spawn(move || {
            state.get_or_build_with(k, Instant::now(), || {
                let old = build_index(k);
                entered_tx.send(()).unwrap();
                release_rx.recv().unwrap();
                old
            })
        });
        entered_rx.recv().unwrap();
        std::fs::write(k.root.join("late.rs"), "").unwrap();
        state.note_change(&to_canon(
            std::fs::canonicalize(k.root.join("late.rs")).unwrap(),
        ));
        let waiter = scope.spawn(move || {
            let checks = std::cell::Cell::new(0);
            state
                .get_or_build_cancellable_with(
                    k,
                    Instant::now(),
                    &|| {
                        checks.set(checks.get() + 1);
                        if checks.get() == 2 {
                            joined_tx.send(()).unwrap();
                        }
                        false
                    },
                    |_| Some(build_index(k)),
                )
                .unwrap()
        });
        joined_rx.recv_timeout(Duration::from_secs(2)).unwrap();
        release_tx.send(()).unwrap();
        assert!(owner
            .join()
            .unwrap()
            .entries
            .iter()
            .all(|(rel, _)| rel != "late.rs"));
        assert!(waiter
            .join()
            .unwrap()
            .entries
            .iter()
            .any(|(rel, _)| rel == "late.rs"));
    });
    assert_eq!(state.slot_count(), 1);
}

#[test]
fn an_obsolete_waiter_leaves_without_building_or_cancelling_the_owner() {
    let state = FileIndexState::default();
    let dir = tree();
    let k = key(dir.path());
    let cancelled = std::sync::atomic::AtomicBool::new(false);
    let (entered_tx, entered_rx) = std::sync::mpsc::channel();
    let (release_tx, release_rx) = std::sync::mpsc::channel();
    let (joined_tx, joined_rx) = std::sync::mpsc::channel();
    let (done_tx, done_rx) = std::sync::mpsc::channel();
    std::thread::scope(|scope| {
        let state = &state;
        let k = &k;
        let cancelled = &cancelled;
        scope.spawn(move || {
            state.get_or_build_with(k, Instant::now(), || {
                entered_tx.send(()).unwrap();
                release_rx.recv().unwrap();
                build_index(k)
            })
        });
        entered_rx.recv().unwrap();
        scope.spawn(move || {
            let checks = std::cell::Cell::new(0);
            let result = state.get_or_build_cancellable_with(
                k,
                Instant::now(),
                &|| {
                    checks.set(checks.get() + 1);
                    if checks.get() == 2 {
                        joined_tx.send(()).unwrap();
                    }
                    cancelled.load(Ordering::SeqCst)
                },
                |_| panic!("obsolete waiter must not build"),
            );
            done_tx.send(result.is_none()).unwrap();
        });
        joined_rx.recv_timeout(Duration::from_secs(2)).unwrap();
        cancelled.store(true, Ordering::SeqCst);
        let done = done_rx.recv_timeout(Duration::from_secs(2));
        release_tx.send(()).unwrap();
        assert!(done.unwrap());
    });
    assert_eq!(state.slot_count(), 1);
}

#[test]
fn only_two_roots_walk_and_queued_cancellation_never_starts_a_third() {
    let state = FileIndexState::default();
    let dirs = [tree(), tree(), tree()];
    let (entered_tx, entered_rx) = std::sync::mpsc::channel();
    let (release_a_tx, release_a_rx) = std::sync::mpsc::channel();
    let (release_b_tx, release_b_rx) = std::sync::mpsc::channel();
    let (queued_tx, queued_rx) = std::sync::mpsc::channel();
    let (done_tx, done_rx) = std::sync::mpsc::channel();
    let cancelled = std::sync::atomic::AtomicBool::new(false);
    std::thread::scope(|scope| {
        for (dir, release) in dirs.iter().zip([release_a_rx, release_b_rx]) {
            let state = &state;
            let entered = entered_tx.clone();
            scope.spawn(move || {
                state.get_or_build_with(&key(dir.path()), Instant::now(), || {
                    entered.send(()).unwrap();
                    release.recv().unwrap();
                    build_index(&key(dir.path()))
                })
            });
        }
        entered_rx.recv().unwrap();
        entered_rx.recv().unwrap();
        scope.spawn(|| {
            let result = state.get_or_build_cancellable_with(
                &key(dirs[2].path()),
                Instant::now(),
                &|| {
                    let _ = queued_tx.send(());
                    cancelled.load(Ordering::SeqCst)
                },
                |_| panic!("third root must not walk"),
            );
            done_tx.send(result.is_none()).unwrap();
        });
        queued_rx.recv().unwrap();
        assert_eq!(state.walks_in_flight(), MAX_BUILDS);
        cancelled.store(true, Ordering::SeqCst);
        let done = done_rx.recv_timeout(Duration::from_secs(2));
        release_a_tx.send(()).unwrap();
        release_b_tx.send(()).unwrap();
        assert!(done.unwrap());
    });
}

#[test]
fn abandoned_walks_stop_without_caching_a_partial_index() {
    let dir = tree();
    let state = FileIndexState::default();
    let checks = std::cell::Cell::new(0);
    let result = state.get_or_build_cancelled(&key(dir.path()), &|| {
        checks.set(checks.get() + 1);
        checks.get() > 4
    });
    assert!(result.is_none());
    assert_eq!(state.slot_count(), 0);
    assert_eq!(state.walks_in_flight(), 0);
    assert!(!state.get_or_build(&key(dir.path())).entries.is_empty());
}

fn key(root: &Path) -> IndexKey {
    IndexKey {
        root: root.to_path_buf(),
        show_hidden: false,
        max_depth: None,
    }
}

fn tree() -> tempfile::TempDir {
    let dir = tempfile::tempdir().unwrap();
    std::fs::create_dir_all(dir.path().join("src/deep")).unwrap();
    std::fs::create_dir_all(dir.path().join("node_modules/pkg")).unwrap();
    std::fs::write(dir.path().join("src/a.rs"), "").unwrap();
    std::fs::write(dir.path().join("src/deep/b.rs"), "").unwrap();
    std::fs::write(dir.path().join("node_modules/pkg/index.js"), "").unwrap();
    dir
}

#[test]
fn packed_round_trips_entries_and_directory_flags() {
    let mut packed = Packed::default();
    assert!(packed.push("src", true));
    assert!(packed.push("src/a.rs", false));
    assert!(packed.push("", false));
    assert_eq!(packed.len(), 3);
    assert_eq!(packed.get(0), ("src", true));
    assert_eq!(packed.get(1), ("src/a.rs", false));
    assert_eq!(packed.get(2), ("", false));
    assert_eq!(packed.iter().count(), 3);
}

#[test]
fn packed_refuses_entries_past_its_budgets() {
    let mut packed = Packed::default();
    for i in 0..MAX_SCANNED {
        assert!(packed.push(&i.to_string(), false));
    }
    assert!(!packed.push("one-too-many", false));
    let mut huge = Packed::default();
    assert!(!huge.push(&"x".repeat(MAX_PACKED_BYTES + 1), false));
}

#[test]
fn walk_lists_files_and_dirs_and_prunes_heavy_directories() {
    let dir = tree();
    let index = build_index(&key(dir.path()));
    let mut rels: Vec<_> = index
        .entries
        .iter()
        .map(|(r, d)| (r.to_string(), d))
        .collect();
    rels.sort();
    assert_eq!(
        rels,
        vec![
            ("src".to_string(), true),
            ("src/a.rs".to_string(), false),
            ("src/deep".to_string(), true),
            ("src/deep/b.rs".to_string(), false),
        ]
    );
    assert!(!index.truncated);
}

#[test]
fn depth_limit_is_part_of_the_walk() {
    let dir = tree();
    let mut shallow = key(dir.path());
    shallow.max_depth = Some(1);
    let index = build_index(&shallow);
    assert!(index.entries.iter().all(|(rel, _)| !rel.contains("deep/")));
}

#[test]
fn a_fresh_index_is_reused_until_a_change_arrives() {
    let dir = tree();
    let state = FileIndexState::default();
    let builds = AtomicUsize::new(0);
    let now = Instant::now();
    let k = key(dir.path());
    let get = |at: Instant| {
        state.get_or_build_with(&k, at, || {
            builds.fetch_add(1, Ordering::SeqCst);
            build_index(&k)
        })
    };
    get(now);
    get(now + Duration::from_secs(1));
    assert_eq!(builds.load(Ordering::SeqCst), 1);

    let canonical = std::fs::canonicalize(dir.path()).unwrap();
    state.note_change(&to_canon(canonical.join("src")));
    assert_eq!(
        state.slot_count(),
        0,
        "changed index is dropped, not kept stale"
    );
    get(now + Duration::from_secs(2));
    assert_eq!(builds.load(Ordering::SeqCst), 2);
}

#[test]
fn changes_inside_pruned_directories_do_not_invalidate() {
    let dir = tree();
    let state = FileIndexState::default();
    let k = key(dir.path());
    let now = Instant::now();
    state.get_or_build_with(&k, now, || build_index(&k));
    let canonical = std::fs::canonicalize(dir.path()).unwrap();
    state.note_change(&to_canon(canonical.join("node_modules/pkg")));
    state.note_change(&to_canon(canonical.join("target")));
    state.note_change("/somewhere/else");
    assert_eq!(state.slot_count(), 1);
    state.note_change(&to_canon(&canonical));
    assert_eq!(state.slot_count(), 0, "a change at the root itself counts");
}

#[test]
fn a_renamed_ancestor_invalidates_the_index() {
    let dir = tree();
    let state = FileIndexState::default();
    let k = key(&dir.path().join("src"));
    state.get_or_build_with(&k, Instant::now(), || build_index(&k));
    let canonical = std::fs::canonicalize(dir.path()).unwrap();
    state.note_change(&to_canon(&canonical));
    assert_eq!(state.slot_count(), 0);
}

#[test]
fn entries_expire_after_the_ttl() {
    let dir = tree();
    let state = FileIndexState::default();
    let builds = AtomicUsize::new(0);
    let k = key(dir.path());
    let now = Instant::now();
    let get = |at: Instant| {
        state.get_or_build_with(&k, at, || {
            builds.fetch_add(1, Ordering::SeqCst);
            build_index(&k)
        })
    };
    get(now);
    get(now + TTL - Duration::from_secs(1));
    assert_eq!(builds.load(Ordering::SeqCst), 1);
    get(now + TTL + Duration::from_secs(1));
    assert_eq!(builds.load(Ordering::SeqCst), 2);
}

#[test]
fn memory_is_bounded_by_evicting_the_least_recently_used_root() {
    let state = FileIndexState::default();
    let dirs: Vec<_> = (0..3).map(|_| tree()).collect();
    let now = Instant::now();
    for (i, dir) in dirs.iter().enumerate() {
        let k = key(dir.path());
        state.get_or_build_with(&k, now + Duration::from_secs(i as u64), || build_index(&k));
    }
    assert_eq!(state.slot_count(), MAX_SLOTS);
    assert!(state.cached_bytes() < 64 * 1024);
    let table = state.0.table.lock().unwrap();
    assert!(table
        .slots
        .iter()
        .all(|slot| slot.key.root != dirs[0].path()));
}

#[test]
fn a_change_during_a_cold_walk_is_returned_but_never_cached() {
    let dir = tree();
    let state = FileIndexState::default();
    let k = key(dir.path());
    let canonical = std::fs::canonicalize(dir.path()).unwrap();
    let builds = AtomicUsize::new(0);
    let now = Instant::now();
    let first = state.get_or_build_with(&k, now, || {
        builds.fetch_add(1, Ordering::SeqCst);
        let listing = build_index(&k);
        // Created after the walker passed this directory, reported before
        // the walk returns: the listing above does not have it.
        std::fs::write(dir.path().join("src/late.rs"), "").unwrap();
        state.note_change(&to_canon(canonical.join("src/late.rs")));
        listing
    });
    assert!(first.entries.iter().all(|(rel, _)| rel != "src/late.rs"));
    assert_eq!(state.slot_count(), 0, "a stale listing must not be cached");
    assert_eq!(state.walks_in_flight(), 0);

    let second = state.get_or_build_with(&k, now, || {
        builds.fetch_add(1, Ordering::SeqCst);
        build_index(&k)
    });
    assert_eq!(builds.load(Ordering::SeqCst), 2);
    assert!(second.entries.iter().any(|(rel, _)| rel == "src/late.rs"));
    assert_eq!(state.slot_count(), 1, "a clean walk is cached");
}

#[test]
fn only_changes_that_can_alter_the_walked_root_taint_it() {
    let dir = tree();
    let state = FileIndexState::default();
    let k = key(dir.path());
    let canonical = std::fs::canonicalize(dir.path()).unwrap();
    let now = Instant::now();
    state.get_or_build_with(&k, now, || {
        state.note_change("/somewhere/else");
        state.note_change(&to_canon(canonical.join("node_modules/pkg")));
        state.note_change(&to_canon(canonical.join("target/debug")));
        build_index(&k)
    });
    assert_eq!(state.slot_count(), 1);

    for path in [
        to_canon(&canonical),
        to_canon(canonical.join("src/new.rs")),
        to_canon(canonical.parent().unwrap()),
    ] {
        let state = FileIndexState::default();
        state.get_or_build_with(&k, now, || {
            state.note_change(&path);
            build_index(&k)
        });
        assert_eq!(state.slot_count(), 0, "{path} must taint the walk");
    }
}

#[test]
fn a_walk_that_panics_leaves_no_registration_behind() {
    let dir = tree();
    let state = FileIndexState::default();
    let k = key(dir.path());
    let attempt = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
        state.get_or_build_with(&k, Instant::now(), || panic!("walker failed"));
    }));
    assert!(attempt.is_err());
    assert_eq!(state.walks_in_flight(), 0);
    assert_eq!(state.slot_count(), 0);
    state.get_or_build_with(&k, Instant::now(), || build_index(&k));
    assert_eq!(state.slot_count(), 1);
}

#[test]
fn different_visibility_or_depth_are_separate_entries() {
    let dir = tree();
    let state = FileIndexState::default();
    let now = Instant::now();
    let mut hidden = key(dir.path());
    hidden.show_hidden = true;
    let shown = key(dir.path());
    let builds = AtomicUsize::new(0);
    for k in [&hidden, &shown, &hidden, &shown] {
        state.get_or_build_with(k, now, || {
            builds.fetch_add(1, Ordering::SeqCst);
            build_index(k)
        });
    }
    assert_eq!(builds.load(Ordering::SeqCst), 2);
}
