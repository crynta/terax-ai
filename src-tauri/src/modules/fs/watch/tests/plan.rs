use super::*;

fn set_of(dirs: &[&str]) -> WatchSet {
    let mut set = WatchSet::default();
    for dir in dirs {
        set.add_dir((*dir).to_owned(), PathBuf::from(dir));
    }
    set
}

#[test]
fn skip_filter_matches_basename() {
    assert!(is_skipped(Path::new("/a/b/node_modules")));
    assert!(is_skipped(Path::new("/x/target")));
    assert!(is_skipped(Path::new("/p/obj")));
    assert!(!is_skipped(Path::new("/a/src")));
    assert!(!is_skipped(Path::new("/a/node_modules/pkg")));
}

#[test]
fn refcounts_release_only_on_the_last_reference() {
    let mut set = WatchSet::default();
    assert!(set.add_dir("/a".into(), "/a".into()));
    assert!(!set.add_dir("/a".into(), "/a".into()));
    assert!(!set.remove_dir("/a"));
    assert!(set.contains_dir("/a"));
    assert!(set.remove_dir("/a"));
    assert!(!set.contains_dir("/a"));
    assert!(!set.remove_dir("/a"), "unknown removals are inert");
}

#[test]
fn covering_roots_keep_only_top_level_directories() {
    let set = set_of(&[
        "/w/proj/src",
        "/w/proj",
        "/w/proj/src/ui",
        "/w/other",
        "/w/proj2",
    ]);
    assert_eq!(
        set.covering_roots(),
        vec!["/w/other", "/w/proj", "/w/proj2"],
        "a sibling that merely shares a prefix is not covered"
    );
    assert_eq!(set_of(&["/"]).covering_roots(), vec!["/"]);
    assert!(WatchSet::default().covering_roots().is_empty());
}

#[test]
fn covering_roots_are_deterministic() {
    let a = set_of(&["/b", "/a/x", "/a"]);
    let b = set_of(&["/a", "/a/x", "/b"]);
    assert_eq!(a.covering_roots(), b.covering_roots());
}

#[test]
fn exclusions_skip_heavy_children_unless_something_inside_is_watched() {
    let set = set_of(&["/w/proj", "/w/proj/src", "/w/proj/node_modules/pkg"]);
    let roots = set.covering_roots();
    let existing = ["/w/proj/node_modules", "/w/proj/target", "/w/proj/.git"];
    let out = exclusion_paths(&roots, &set, &|p| existing.contains(&p));
    assert_eq!(out, vec!["/w/proj/target", "/w/proj/.git"]);
}

#[test]
fn exclusions_are_capped_at_the_fsevents_limit() {
    let dirs: Vec<String> = (0..6).map(|i| format!("/w/p{i}")).collect();
    let set = set_of(&dirs.iter().map(String::as_str).collect::<Vec<_>>());
    let roots = set.covering_roots();
    let out = exclusion_paths(&roots, &set, &|_| true);
    assert_eq!(out.len(), MAX_EXCLUSIONS);
}

#[test]
fn directory_events_reduce_to_watched_directories_without_duplicates() {
    let dirs: DirSet = [b"/w/proj".to_vec(), b"/w/proj/src".to_vec()]
        .into_iter()
        .collect();
    let events: Vec<(&[u8], u32)> = vec![
        (b"/w/proj/node_modules/.pnpm/a/", 0),
        (b"/w/proj/node_modules/.pnpm/a/", 0),
        (b"/w/proj/src/", 0),
        (b"/w/proj/src/", 0),
        (b"/w/proj/src/", 0),
        (b"/w/proj/", 0),
        (b"/w/proj/src/", 0),
        (b"/elsewhere/", 0),
    ];
    let mut seen = Vec::new();
    let batch = reduce_directory_events(events.into_iter(), &dirs, &mut |p| {
        seen.push(String::from_utf8_lossy(p).into_owned());
    });
    let mut hit = batch.dirs.clone();
    hit.sort();
    assert_eq!(hit, vec!["/w/proj", "/w/proj/src"]);
    assert!(batch.subtrees.is_empty());
    assert_eq!(
        seen,
        vec![
            "/w/proj/node_modules/.pnpm/a",
            "/w/proj/src",
            "/w/proj",
            "/w/proj/src",
            "/elsewhere"
        ],
        "consecutive repeats collapse before the callback sees them"
    );
}

#[test]
fn dropped_event_flags_become_subtree_rescans() {
    let dirs: DirSet = [b"/w/proj/src".to_vec()].into_iter().collect();
    for flag in [
        flags::MUST_SCAN_SUBDIRS,
        flags::USER_DROPPED,
        flags::KERNEL_DROPPED,
        flags::ROOT_CHANGED,
        flags::MOUNT,
        flags::UNMOUNT,
    ] {
        let events = vec![(&b"/w/proj/"[..], flag), (&b"/w/proj/"[..], flag)];
        let batch = reduce_directory_events(events.into_iter(), &dirs, &mut |_| {});
        assert_eq!(batch.subtrees, vec!["/w/proj", "/w/proj"], "flag {flag:#x}");
        assert!(batch.dirs.is_empty());
    }
}

#[test]
fn a_rebuilt_stream_resumes_after_the_last_delivered_event() {
    assert_eq!(resume_after(Some(500), 900), 500);
    assert_eq!(resume_after(Some(900), 900), 900);
    // Nothing to resume from: start at the present, never at the beginning.
    assert_eq!(resume_after(None, 900), 900);
    assert_eq!(resume_after(Some(0), 900), 900);
    // A "since now" sentinel, or ids the system has not reached.
    assert_eq!(resume_after(Some(u64::MAX), 900), 900);
    assert_eq!(resume_after(Some(901), 900), 900);
}

#[test]
fn a_stale_resume_point_is_clamped_so_history_is_not_replayed_wholesale() {
    let current = 5_000_000;
    assert_eq!(
        resume_after(Some(current - MAX_REPLAY_IDS), current),
        current - MAX_REPLAY_IDS
    );
    assert_eq!(
        resume_after(Some(current - MAX_REPLAY_IDS - 1), current),
        current - MAX_REPLAY_IDS
    );
    assert_eq!(resume_after(Some(1), current), current - MAX_REPLAY_IDS);
    // Near the start of the id space the clamp cannot go below zero.
    assert_eq!(resume_after(Some(7), 50), 7);
    assert_eq!(resume_after(Some(7), MAX_REPLAY_IDS + 7), 7);
}

#[test]
fn history_sentinels_are_ignored() {
    let dirs: DirSet = [b"/w".to_vec()].into_iter().collect();
    let events = vec![(&b"/w/"[..], flags::HISTORY_DONE)];
    let batch = reduce_directory_events(events.into_iter(), &dirs, &mut |_| {});
    assert!(batch.is_empty());
}

#[test]
fn the_filesystem_root_keeps_its_slash() {
    let dirs: DirSet = [b"/".to_vec()].into_iter().collect();
    let events = vec![(&b"/"[..], 0)];
    let batch = reduce_directory_events(events.into_iter(), &dirs, &mut |_| {});
    assert_eq!(batch.dirs, vec!["/"]);
}

#[test]
fn entries_map_to_their_watched_directory() {
    let dirs: DirSet = [b"/w/proj".to_vec(), b"/".to_vec()].into_iter().collect();
    assert_eq!(
        owning_dir("/w/proj/a.rs", &dirs).as_deref(),
        Some("/w/proj")
    );
    assert_eq!(owning_dir("/w/proj", &dirs).as_deref(), Some("/w/proj"));
    assert_eq!(owning_dir("/w/proj/", &dirs).as_deref(), Some("/w/proj"));
    assert_eq!(owning_dir("/top.txt", &dirs).as_deref(), Some("/"));
    assert_eq!(owning_dir("/w/proj/sub/deep.rs", &dirs), None);
    assert_eq!(owning_dir("relative", &dirs), None);
}

#[test]
fn setup_rechecks_never_mask_a_backend_change() {
    let batch = |recheck| Batch {
        dirs: vec!["/w/tree".into()],
        recheck,
        ..Batch::default()
    };
    for first in [true, false] {
        let mut pending = Pending::default();
        pending.merge(batch(first));
        assert_eq!(pending.recheck_only("/w/tree"), first);
        pending.merge(batch(!first));
        assert!(!pending.recheck_only("/w/tree"));
    }
    let mut pending = Pending::default();
    pending.merge(batch(true));
    pending.merge(Batch {
        subtrees: vec!["/w".into()],
        ..Batch::default()
    });
    assert!(!pending.recheck_only("/w/tree"));
}

#[test]
fn mixed_batches_never_hide_a_possible_listing_change() {
    let content = || Batch {
        dirs: vec!["/root".into()],
        listing: ListingChange {
            content_only: true,
            forced: false,
        },
        ..Batch::default()
    };
    for first_content in [false, true] {
        let mut pending = Pending::default();
        let listing = Batch {
            dirs: vec!["/root".into()],
            listing: ListingChange {
                content_only: false,
                forced: true,
            },
            ..Batch::default()
        };
        if first_content {
            pending.merge(content());
            pending.merge(listing);
        } else {
            pending.merge(listing);
            pending.merge(content());
        }
        let check = pending.listing_change("/root");
        assert!(check.forced);
        assert!(!check.content_only);
    }
}

#[test]
fn coarse_metadata_forces_listing_scans_but_can_validate_content_events() {
    let dir = tempfile::tempdir().unwrap();
    let mut stamp = ListingStamp::of(dir.path()).unwrap();
    stamp.directory.modified = Some(SystemTime::UNIX_EPOCH);
    assert!(!stamp.can_skip(&stamp, false));
    assert!(stamp.can_skip(&stamp, true));
    stamp.change_time = None;
    assert!(!stamp.can_skip(&stamp, false));
}

#[test]
fn an_ignore_file_created_during_fingerprinting_has_no_reusable_stamp() {
    let dir = tempfile::tempdir().unwrap();
    let snapshot = ListingSnapshot::read(dir.path(), &|path| {
        let before = listing_signature(path);
        std::fs::write(path.join(".gitignore"), "ignored.txt").unwrap();
        before
    });
    assert!(snapshot.stamp.is_none());
}

#[test]
fn a_burst_collapses_and_rescans_expand_to_watched_directories() {
    let mut pending = Pending::default();
    pending.merge(Batch {
        dirs: vec!["/w/a".into()],
        subtrees: vec![],
        ..Batch::default()
    });
    pending.merge(Batch {
        dirs: vec!["/w/a".into(), "/w/b".into()],
        subtrees: vec!["/w/c".into()],
        ..Batch::default()
    });
    let watched = ["/w/a", "/w/b", "/w/c", "/w/c/sub", "/w/cx", "/other"];
    let out = pending.resolve(watched.iter().copied());
    assert_eq!(out, vec!["/w/a", "/w/b", "/w/c", "/w/c/sub"]);
}

#[test]
fn only_files_whose_stamp_moved_are_reported() {
    let dir = tempfile::tempdir().unwrap();
    let file = dir.path().join("a.txt");
    std::fs::write(&file, "one").unwrap();
    let file_key = file.to_string_lossy().into_owned();
    let dir_key = dir.path().to_string_lossy().into_owned();
    let other = dir.path().join("b.txt");
    std::fs::write(&other, "1").unwrap();
    let other_key = other.to_string_lossy().into_owned();

    let mut set = WatchSet::default();
    set.add_file(dir_key.clone(), file_key.clone(), FileStamp::of(&file));
    set.add_file(dir_key.clone(), other_key.clone(), FileStamp::of(&other));
    let stamp_of = |p: &str| FileStamp::of(Path::new(p));
    assert!(set.changed_files_in(&dir_key, &stamp_of).is_empty());

    std::fs::write(&file, "two-longer").unwrap();
    assert_eq!(
        set.changed_files_in(&dir_key, &stamp_of),
        vec![file_key.clone()]
    );
    assert!(
        set.changed_files_in(&dir_key, &stamp_of).is_empty(),
        "a reported change is not reported twice"
    );

    std::fs::remove_file(&file).unwrap();
    assert_eq!(
        set.changed_files_in(&dir_key, &stamp_of),
        vec![file_key.clone()]
    );
    assert!(set.changed_files_in("/not/watched", &stamp_of).is_empty());
}

#[test]
fn file_references_are_counted_and_released() {
    let mut set = WatchSet::default();
    set.add_file("/d".into(), "/d/f".into(), None);
    set.add_file("/d".into(), "/d/f".into(), None);
    set.remove_file("/d", "/d/f");
    assert!(!set.is_empty());
    set.remove_file("/d", "/d/f");
    assert!(set.is_empty());
    set.remove_file("/d", "/d/f");
}

#[test]
fn watches_within_counts_directories_and_file_parents() {
    let mut set = set_of(&["/w/a"]);
    set.add_file("/w/b".into(), "/w/b/f".into(), None);
    assert!(set.watches_within("/w/a"));
    assert!(set.watches_within("/w"));
    assert!(set.watches_within("/w/b"));
    assert!(!set.watches_within("/w/ab"));
    assert!(!set.watches_within("/x"));
}

#[test]
fn an_install_sized_event_flood_is_filtered_without_per_event_work() {
    let dirs: DirSet = (0..10)
        .map(|i| format!("/w/proj/src/d{i}").into_bytes())
        .collect();
    let paths: Vec<Vec<u8>> = (0..500)
        .map(|i| format!("/w/proj/node_modules/.pnpm/pkg{i}/node_modules/pkg{i}/lib/").into_bytes())
        .chain((0..10).map(|i| format!("/w/proj/src/d{i}/").into_bytes()))
        .collect();
    let started = std::time::Instant::now();
    let mut seen = 0usize;
    let mut hit_dirs = 0usize;
    for _ in 0..400 {
        let events = (0..500)
            .map(|i| (paths[i % paths.len()].as_slice(), 0u32))
            .chain((0..500).map(|i| (paths[500 + i % 10].as_slice(), 0u32)));
        let batch = reduce_directory_events(events, &dirs, &mut |_| seen += 1);
        hit_dirs += batch.dirs.len();
    }
    assert_eq!(hit_dirs, 400 * 10);
    assert!(
        seen >= 400 * 500,
        "every distinct path is offered to the index hook"
    );
    assert!(
        started.elapsed() < std::time::Duration::from_secs(5),
        "400k events took {:?}",
        started.elapsed()
    );
}

fn signature_of(entries: &[(&str, u8)]) -> u64 {
    let mut hasher = ListingHasher::default();
    for (name, kind) in entries {
        hasher.add(name, *kind, 0);
    }
    hasher.finish()
}

#[test]
fn listing_fingerprint_ignores_order_and_sees_every_kind_of_change() {
    let base = signature_of(&[("a.ts", 0), ("src", 1), ("b.ts", 0)]);
    assert_eq!(base, signature_of(&[("b.ts", 0), ("a.ts", 0), ("src", 1)]));
    assert_ne!(base, signature_of(&[("a.ts", 0), ("src", 1)]), "removed");
    assert_ne!(
        base,
        signature_of(&[("a.ts", 0), ("src", 1), ("b.ts", 0), ("c.ts", 0)]),
        "added"
    );
    assert_ne!(
        base,
        signature_of(&[("a.ts", 0), ("src", 1), ("c.ts", 0)]),
        "renamed"
    );
    assert_ne!(
        base,
        signature_of(&[("a.ts", 0), ("src", 0), ("b.ts", 0)]),
        "kind changed"
    );
    assert_ne!(
        signature_of(&[("a", 0), ("a", 0)]),
        signature_of(&[]),
        "duplicates count"
    );
}

#[test]
fn an_edit_in_place_leaves_the_listing_alone_and_a_new_entry_does_not() {
    let dir = tempfile::tempdir().unwrap();
    std::fs::write(dir.path().join("a.ts"), "one").unwrap();
    std::fs::create_dir(dir.path().join("sub")).unwrap();
    let before = listing_signature(dir.path()).unwrap();

    std::fs::write(dir.path().join("a.ts"), "a much longer second version").unwrap();
    assert_eq!(listing_signature(dir.path()), Some(before), "edit in place");

    std::fs::write(dir.path().join("b.ts"), "").unwrap();
    let added = listing_signature(dir.path()).unwrap();
    assert_ne!(added, before);

    std::fs::rename(dir.path().join("b.ts"), dir.path().join("c.ts")).unwrap();
    let renamed = listing_signature(dir.path()).unwrap();
    assert_ne!(renamed, added);

    std::fs::remove_file(dir.path().join("c.ts")).unwrap();
    assert_eq!(listing_signature(dir.path()), Some(before), "back to start");

    std::fs::remove_file(dir.path().join("a.ts")).unwrap();
    std::fs::create_dir(dir.path().join("a.ts")).unwrap();
    assert_ne!(
        listing_signature(dir.path()),
        Some(before),
        "a file replaced by a directory of the same name"
    );
}

#[test]
fn rewriting_an_ignore_file_counts_because_it_dims_other_entries() {
    let dir = tempfile::tempdir().unwrap();
    std::fs::write(dir.path().join(".gitignore"), "target\n").unwrap();
    std::fs::write(dir.path().join("a.ts"), "x").unwrap();
    let before = listing_signature(dir.path()).unwrap();
    std::fs::write(dir.path().join(".gitignore"), "target\na.ts\n").unwrap();
    assert_ne!(listing_signature(dir.path()), Some(before));
}

#[test]
fn unreadable_directories_have_no_signature() {
    assert_eq!(listing_signature(Path::new("/definitely/not/here")), None);
}

#[test]
fn only_a_moved_listing_is_reported_and_unknowns_always_are() {
    let mut set = set_of(&["/w/a", "/w/b"]);
    // Baseline unknown: the first report goes out and is remembered.
    assert!(set.listing_changed("/w/a", Some(1)));
    assert!(!set.listing_changed("/w/a", Some(1)), "same listing");
    assert!(set.listing_changed("/w/a", Some(2)), "moved");
    assert!(!set.listing_changed("/w/a", Some(2)));
    // Unreadable now: reported, and the next readable one is reported again.
    assert!(set.listing_changed("/w/a", None));
    assert!(set.listing_changed("/w/a", Some(2)));
    // A recorded baseline suppresses the first unchanged event.
    set.record_listing("/w/b", Some(7));
    assert!(!set.listing_changed("/w/b", Some(7)));
    // Directories nobody watches are never reported through here.
    assert!(!set.listing_changed("/w/zzz", Some(1)));
}

#[test]
fn releasing_a_directory_forgets_its_baseline() {
    let mut set = set_of(&["/w/a"]);
    set.record_listing("/w/a", Some(5));
    assert!(set.remove_dir("/w/a"));
    assert!(set.add_dir("/w/a".into(), "/w/a".into()));
    assert!(
        set.listing_changed("/w/a", Some(5)),
        "a re-registered directory starts unknown"
    );
}
