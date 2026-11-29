use std::sync::Barrier;
use std::thread;

use tempfile::tempdir;

use super::*;

fn legacy_recent(entries: IndexMap<&str, Vec<&str>>) -> LegacyHistory {
    LegacyHistory {
        recent_files: Some(serde_json::to_string(&entries).unwrap()),
        ..Default::default()
    }
}

#[test]
fn empty_store_records_mru_and_returns_zero_for_unknown_ids() {
    let dir = tempdir().unwrap();
    let path = dir.path().join("history.json");
    let store = HistoryStore::open(&path).unwrap();
    assert_eq!(store.snapshot().mru_rank("anything"), 0);
    assert!(store.snapshot().recent_files("/a", "local").is_empty());
    store.record_use("a", 5).unwrap();
    store.record_use("b", 9).unwrap();
    store.record_use("b", 6).unwrap();
    drop(store);

    let snapshot = HistoryStore::open(path).unwrap().snapshot();
    assert_eq!(snapshot.mru_rank("a"), 5);
    assert_eq!(snapshot.mru_rank("b"), 9);
    assert_eq!(snapshot.mru_rank("missing"), 0);
}

#[test]
fn mru_prunes_oldest_timestamp_then_oldest_key() {
    let mut snapshot = HistorySnapshot::default();
    snapshot.mru.insert("first".into(), 3);
    snapshot.mru.insert("older-timestamp".into(), 1);
    snapshot.mru.insert("second".into(), 3);
    snapshot
        .mru
        .extend((0..MAX_MRU - 1).map(|index| (index.to_string(), 4)));
    snapshot.prune_mru();
    assert_eq!(snapshot.mru.len(), MAX_MRU);
    assert_eq!(snapshot.mru_rank("first"), 0);
    assert_eq!(snapshot.mru_rank("older-timestamp"), 0);
    assert_eq!(snapshot.mru_rank("second"), 3);
}

#[test]
fn recent_touch_moves_path_to_front_and_caps_files() {
    let key = recent_key("/a", "local");
    let mut recent = RecentFiles::default();
    for index in (0..MAX_RECENT_FILES).rev() {
        recent.touch(key.clone(), &format!("f{index}"));
    }
    let original = recent.clone();
    recent.touch(key.clone(), "f1");
    assert_eq!(recent.roots[&key][..3], ["f1", "f0", "f2"]);
    assert_eq!(original.roots[&key][..3], ["f0", "f1", "f2"]);
    recent.touch(key.clone(), "new");
    assert_eq!(recent.roots[&key].len(), MAX_RECENT_FILES);
    assert_eq!(recent.roots[&key][0], "new");
    assert!(!recent.roots[&key].contains(&format!("f{}", MAX_RECENT_FILES - 1)));
}

#[test]
fn recent_touch_keeps_scopes_apart_and_prunes_the_oldest_scope() {
    let mut recent = RecentFiles::default();
    let a = recent_key("/a", "local");
    let b = recent_key("/b", "local");
    recent.touch(a.clone(), "/a/1");
    recent.touch(b.clone(), "/b/1");
    for index in 2..MAX_RECENT_ROOTS {
        recent.touch(recent_key("/repo", &format!("wsl:{index}")), "/repo/1");
    }
    recent.touch(a.clone(), "/a/2");
    let c = recent_key("/c", "local");
    recent.touch(c.clone(), "/c/1");
    assert_eq!(recent.roots.len(), MAX_RECENT_ROOTS);
    assert_eq!(recent.roots[&a], ["/a/2", "/a/1"]);
    assert_eq!(recent.roots[&c], ["/c/1"]);
    assert!(!recent.roots.contains_key(&b));
}

#[test]
fn migrates_only_unambiguously_local_root_only_entries() {
    let dir = tempdir().unwrap();
    let unix = "/home/me/repo";
    let drive = "C:/repo";
    let extended_drive = r"\\?\C:\repo";
    let share = "//server/share";
    let wsl = "//WSL.LOCALHOST/Ubuntu/repo";
    let wsl_unc = r"\\?\UNC\wsl$\Debian\repo";
    let entries = IndexMap::from([
        (unix, vec!["/home/me/repo/old.ts"]),
        (
            drive,
            vec!["//WSL.LOCALHOST/Ubuntu/repo/old.ts", "C:/repo/old.ts"],
        ),
        (extended_drive, vec![r"\\?\C:\repo\old.ts"]),
        (share, vec!["//server/share/old.ts"]),
        (wsl, vec!["//WSL.LOCALHOST/Ubuntu/repo/old.ts"]),
        (wsl_unc, vec![r"\\?\UNC\wsl$\Debian\repo\old.ts"]),
    ]);

    let posix = HistoryStore::open(dir.path().join("posix.json")).unwrap();
    posix
        .migrate(legacy_recent(entries.clone()), false, sync_directory)
        .unwrap();
    assert_eq!(
        posix.snapshot().recent_files(unix, "local"),
        ["/home/me/repo/old.ts"]
    );

    let windows = HistoryStore::open(dir.path().join("windows.json")).unwrap();
    windows
        .migrate(legacy_recent(entries), true, sync_directory)
        .unwrap();
    let snapshot = windows.snapshot();
    assert_eq!(snapshot.recent_files(drive, "local"), ["C:/repo/old.ts"]);
    assert_eq!(
        snapshot.recent_files(extended_drive, "local"),
        [r"\\?\C:\repo\old.ts"]
    );
    assert_eq!(
        snapshot.recent_files(share, "local"),
        ["//server/share/old.ts"]
    );
    assert!(snapshot.recent_files(unix, "local").is_empty());
    assert!(snapshot.recent_files(unix, "wsl:Ubuntu").is_empty());
    assert!(snapshot.recent_files(wsl, "local").is_empty());
    assert!(snapshot.recent_files(wsl_unc, "local").is_empty());
    windows
        .record_recent_file(unix, "/home/me/repo/new-local.ts", "local")
        .unwrap();
    windows
        .record_recent_file(unix, "/home/me/repo/new-wsl.ts", "wsl:Ubuntu")
        .unwrap();
    let snapshot = windows.snapshot();
    assert_eq!(
        snapshot.recent_files(unix, "local"),
        ["/home/me/repo/new-local.ts"]
    );
    assert_eq!(
        snapshot.recent_files(unix, "wsl:Ubuntu"),
        ["/home/me/repo/new-wsl.ts"]
    );
    assert_eq!(snapshot.recent_files(drive, "local"), ["C:/repo/old.ts"]);
}

#[test]
fn migration_merges_live_writes_preserves_order_and_survives_restart() {
    let dir = tempdir().unwrap();
    let path = dir.path().join("history.json");
    let store = HistoryStore::open(&path).unwrap();
    store.record_use("other", 5).unwrap();
    store.record_use("reopened", 15).unwrap();
    store
        .record_recent_file("/repo", "/repo/reopened.ts", "local")
        .unwrap();
    store.set_last_check(100).unwrap();
    let before = store.snapshot();

    store.migrate(
        LegacyHistory {
            mru: Some(r#"{"legacy":20,"other":8,"reopened":9}"#.into()),
            recent_files: Some(
                r#"{"/repo":["/repo/ignored.ts"],"local\u0000/z":["/z/first.ts"],"wsl:Ubuntu\u0000/repo":["/repo/ubuntu.ts"],"wsl:Debian\u0000/repo":["/repo/debian.ts"],"local\u0000/repo":["/repo/first.ts","/repo/reopened.ts","/repo/last.ts"]}"#.into(),
            ),
            last_check: Some("50".into()),
        },
        false,
        sync_directory,
    ).unwrap();
    assert!(!before.is_migrated());
    assert_eq!(before.recent_files("/repo", "local"), ["/repo/reopened.ts"]);
    drop(store);

    let store = HistoryStore::open(path).unwrap();
    let snapshot = store.snapshot();
    assert!(snapshot.is_migrated());
    assert_eq!(snapshot.mru_rank("legacy"), 20);
    assert_eq!(snapshot.mru_rank("other"), 8);
    assert_eq!(snapshot.mru_rank("reopened"), 15);
    assert_eq!(snapshot.last_check(), Some(100));
    assert_eq!(
        snapshot.recent_files("/repo", "local"),
        ["/repo/reopened.ts", "/repo/first.ts", "/repo/last.ts"]
    );
    assert_eq!(
        snapshot.recent_files("/repo", "wsl:Ubuntu"),
        ["/repo/ubuntu.ts"]
    );
    assert_eq!(
        snapshot.recent_files("/repo", "wsl:Debian"),
        ["/repo/debian.ts"]
    );
    assert_eq!(
        snapshot
            .recent
            .roots
            .keys()
            .map(String::as_str)
            .collect::<Vec<_>>(),
        [
            "local\0/z",
            "wsl:Ubuntu\0/repo",
            "wsl:Debian\0/repo",
            "local\0/repo"
        ]
    );
}

#[test]
fn failed_commit_keeps_previous_snapshot_and_migration_is_retryable() {
    let dir = tempdir().unwrap();
    let path = dir.path().join("history.json");
    let store = HistoryStore::open(&path).unwrap();
    store.record_use("kept", 5).unwrap();
    let before = store.snapshot();
    let backup = path.with_extension("backup");
    fs::rename(&path, &backup).unwrap();
    fs::create_dir(&path).unwrap();

    let payload = || LegacyHistory {
        mru: Some(r#"{"imported":9}"#.into()),
        last_check: Some("200".into()),
        ..Default::default()
    };
    assert!(store.record_use("lost", 11).is_err());
    assert!(store.migrate_legacy(payload()).is_err());
    assert!(Arc::ptr_eq(&before, &store.snapshot()));
    assert!(!HistoryStore::open(&backup)
        .unwrap()
        .snapshot()
        .is_migrated());

    fs::remove_dir(&path).unwrap();
    fs::rename(&backup, &path).unwrap();
    store.migrate_legacy(payload()).unwrap();
    let snapshot = HistoryStore::open(path).unwrap().snapshot();
    assert!(snapshot.is_migrated());
    assert_eq!(snapshot.mru_rank("kept"), 5);
    assert_eq!(snapshot.mru_rank("lost"), 0);
    assert_eq!(snapshot.mru_rank("imported"), 9);
    assert_eq!(snapshot.last_check(), Some(200));
}

#[test]
fn migration_retries_directory_sync_after_replacement_and_restart() {
    let dir = tempdir().unwrap();
    let path = dir.path().join("history.json");
    let store = HistoryStore::open(&path).unwrap();
    let input = || LegacyHistory {
        mru: Some(r#"{"imported":9}"#.into()),
        ..Default::default()
    };
    let fail_sync = |_: &Path| Err(io::Error::other("directory sync failed"));
    assert!(store.migrate(input(), false, fail_sync).is_err());
    assert_eq!(store.snapshot().mru_rank("imported"), 9);
    assert!(store.migrate(input(), false, fail_sync).is_err());
    drop(store);

    let reopened = HistoryStore::open(path).unwrap();
    assert_eq!(reopened.snapshot().mru_rank("imported"), 9);
    assert!(reopened.migrate(input(), false, fail_sync).is_err());
    let before = reopened.snapshot();
    let mut synced = false;
    reopened
        .migrate(input(), false, |parent| {
            synced = true;
            assert_eq!(parent, dir.path());
            sync_directory(parent)
        })
        .unwrap();
    assert!(synced);
    assert!(Arc::ptr_eq(&before, &reopened.snapshot()));
    assert!(reopened.snapshot().is_migrated());
    assert_eq!(reopened.snapshot().mru_rank("imported"), 9);
}

#[test]
fn changed_legacy_values_merge_after_restart_without_replaying_unchanged_values() {
    let dir = tempdir().unwrap();
    let path = dir.path().join("history.json");
    let store = HistoryStore::open(&path).unwrap();
    let recent = || Some(r#"{"local\u0000/repo":["/repo/old.ts"]}"#.into());
    store
        .migrate_legacy(LegacyHistory {
            mru: Some(r#"{"changed":10,"live":11}"#.into()),
            recent_files: recent(),
            last_check: Some("200".into()),
        })
        .unwrap();
    store.record_use("live", 25).unwrap();
    for index in 0..MAX_RECENT_FILES {
        store
            .record_recent_file("/repo", &format!("/repo/{index}.ts"), "local")
            .unwrap();
    }
    let before = store.snapshot().recent_files("/repo", "local").to_vec();
    drop(store);

    let store = HistoryStore::open(&path).unwrap();
    store
        .migrate_legacy(LegacyHistory {
            mru: Some(r#"{"changed":20,"live":12}"#.into()),
            recent_files: recent(),
            last_check: Some("300".into()),
        })
        .unwrap();
    store
        .migrate_legacy(LegacyHistory {
            recent_files: Some(r#"{"wsl:Ubuntu\u0000/repo":["/repo/changed.ts"]}"#.into()),
            ..Default::default()
        })
        .unwrap();
    let snapshot = HistoryStore::open(path).unwrap().snapshot();
    assert_eq!(snapshot.mru_rank("changed"), 20);
    assert_eq!(snapshot.mru_rank("live"), 25);
    assert_eq!(snapshot.last_check(), Some(300));
    assert_eq!(snapshot.recent_files("/repo", "local"), before);
    assert_eq!(
        snapshot.recent_files("/repo", "wsl:Ubuntu"),
        ["/repo/changed.ts"]
    );
}

#[test]
fn malformed_migration_and_store_open_fail_explicitly() {
    let dir = tempdir().unwrap();
    let path = dir.path().join("history.json");
    let store = HistoryStore::open(&path).unwrap();
    let input = LegacyHistory {
        recent_files: Some("{".into()),
        ..Default::default()
    };
    assert_eq!(
        store.migrate_legacy(input).unwrap_err().kind(),
        io::ErrorKind::InvalidData
    );
    assert!(!store.snapshot().is_migrated());
    assert!(!path.exists());
    fs::write(&path, "{").unwrap();
    assert_eq!(
        HistoryStore::open(&path).err().unwrap().kind(),
        io::ErrorKind::InvalidData
    );
    assert_eq!(fs::read_to_string(&path).unwrap(), "{");
}

#[test]
fn concurrent_writes_serialize_without_losing_updates() {
    let dir = tempdir().unwrap();
    let path = dir.path().join("history.json");
    let store = HistoryStore::open(&path).unwrap();
    let start = Barrier::new(3);
    thread::scope(|scope| {
        scope.spawn(|| {
            start.wait();
            store.record_use("a", 17).unwrap();
        });
        scope.spawn(|| {
            start.wait();
            store
                .record_recent_file("/repo", "/repo/new.ts", "local")
                .unwrap();
        });
        start.wait();
        store.set_last_check(123).unwrap();
    });
    let snapshot = HistoryStore::open(path).unwrap().snapshot();
    assert_eq!(snapshot.mru_rank("a"), 17);
    assert_eq!(snapshot.recent_files("/repo", "local"), ["/repo/new.ts"]);
    assert_eq!(snapshot.last_check(), Some(123));
}

#[test]
fn loads_storage_captured_from_the_release_and_main_writers() {
    for (fixture, has_recents) in [
        (include_str!("fixtures/v0.9.0.json"), false),
        (include_str!("fixtures/main-b10f606a.json"), true),
    ] {
        let mut values: IndexMap<String, String> = serde_json::from_str(fixture).unwrap();
        let dir = tempdir().unwrap();
        let path = dir.path().join("palette.json");
        HistoryStore::open(&path)
            .unwrap()
            .migrate_legacy(LegacyHistory {
                mru: values.shift_remove("terax-palette-mru"),
                recent_files: values.shift_remove("terax-palette-recent-files"),
                last_check: values.shift_remove("terax:updater:last-check"),
            })
            .unwrap();
        assert!(values.is_empty());
        let snapshot = HistoryStore::open(path).unwrap().snapshot();
        assert_eq!(snapshot.mru_rank("tab.new"), 1_800_000_000_000);
        assert_eq!(snapshot.mru_rank("spaces.new"), 1_800_000_000_001);
        assert_eq!(snapshot.last_check(), Some(1_800_000_000_002));
        if has_recents {
            assert_eq!(snapshot.recent_files("/work", "local"), ["/work/main.rs"]);
            assert_eq!(
                snapshot.recent_files("/work", "wsl:Ubuntu"),
                ["/work/linux.rs"]
            );
        } else {
            assert!(snapshot.recent_files("/work", "local").is_empty());
        }
    }
}
