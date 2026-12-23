use super::*;

fn change(path: &str, status: FileStatus) -> DiffFileSummary {
    DiffFileSummary {
        path: path.into(),
        old_path: None,
        status,
        added: 0,
        removed: 0,
        binary: false,
        submodule: false,
        symlink: false,
        approximate: false,
    }
}

#[test]
fn parses_checkpoint_listing_in_turn_order() {
    let listing = "refs/terax/checkpoints/t1/10\u{0}c10\u{0}tree10\u{0}p10\u{0}1700000010\nrefs/terax/checkpoints/t1/2\u{0}c2\u{0}tree2\u{0}\u{0}1700000002\nrefs/terax/checkpoints/t1/x\u{0}bad\u{0}\u{0}\u{0}0\n";
    let infos = parse_checkpoint_list(listing.as_bytes());
    assert_eq!(infos.len(), 2);
    assert_eq!(infos[0].turn, 2);
    assert_eq!(infos[0].parent, None);
    assert_eq!(infos[1].turn, 10);
    assert_eq!(infos[1].parent.as_deref(), Some("p10"));
    assert_eq!(infos[1].created_at_secs, 1_700_000_010);
    assert_eq!(infos[1].task_id, "t1");
}

#[test]
fn restore_paths_must_stay_inside_the_worktree() {
    for ok in [
        "a.txt",
        "dir/sub/file.rs",
        "caf\u{e9}/x y.txt",
        ".github/workflows/ci.yml",
    ] {
        assert!(is_safe_restore_path(ok), "{ok}");
    }
    for bad in [
        "",
        "/etc/passwd",
        "../x",
        "a/../x",
        "a//b",
        ".git/config",
        "sub/.git/hooks/pre-commit",
        "sub/.GIT/x",
        "a\\b",
        "a\nb",
        "./a",
    ] {
        assert!(!is_safe_restore_path(bad), "{bad:?}");
    }
}

#[test]
fn plan_writes_additions_and_edits_deletes_extras_and_skips_the_rest() {
    let mut sub = change("vendor/lib", FileStatus::Modified);
    sub.submodule = true;
    let plan = plan_restore(&[
        change("only-in-checkpoint.txt", FileStatus::Added),
        change("edited.txt", FileStatus::Modified),
        change("created-since.txt", FileStatus::Deleted),
        change("swapped", FileStatus::TypeChanged),
        change("../escape", FileStatus::Added),
        change("conflict.txt", FileStatus::Unmerged),
        sub,
    ]);
    assert_eq!(
        plan.writes,
        vec!["only-in-checkpoint.txt", "edited.txt", "swapped"]
    );
    assert_eq!(plan.deletes, vec!["created-since.txt", "swapped"]);
    let reasons: Vec<_> = plan.skipped.iter().map(|s| s.reason.as_str()).collect();
    assert_eq!(
        reasons,
        vec!["unsafe-path", "unsupported-change", "submodule"]
    );
}

#[test]
fn the_vanished_file_is_read_out_of_gits_error() {
    assert_eq!(
        vanished_path("fatal: unable to stat 'dir/a b.txt': No such file or directory\n"),
        Some("dir/a b.txt".to_string())
    );
    assert_eq!(
        vanished_path("fatal: unable to stat 'it's': here.txt': No such file or directory"),
        Some("it's': here.txt".to_string())
    );
    assert_eq!(
        vanished_path("fatal: pathspec 'x' did not match any files"),
        None
    );
    assert_eq!(vanished_path(""), None);
}

#[test]
fn unreadable_files_are_read_out_of_gits_error_lines() {
    let stderr = "error: short read while indexing src/f18.txt\nerror: src/f18.txt: failed to insert into database\nerror: unable to index file 'src/f18.txt'\nerror: open(\"x\"): Permission denied\nerror: unable to index file 'x'\n";
    assert_eq!(unindexed_paths(stderr), vec!["src/f18.txt", "x"]);
    assert!(unindexed_paths("").is_empty());
    let stderr = "error: 'odd\nname/' does not have a commit checked out\nerror: unable to index file 'odd\nfile'\nwarning: x\nerror: 'lib/' does not have a commit checked out\n";
    assert_eq!(empty_repositories(stderr), ["odd\nname", "lib"]);
    assert_eq!(unindexed_paths(stderr), ["odd\nfile"]);
    assert_eq!(
        unindexed_paths("error: unable to index file 'lib/'\n"),
        ["lib"]
    );
}

const SOME_ID: &str = "0123456789abcdef0123456789abcdef";
const OTHER_ID: &str = "fedcba9876543210fedcba9876543210";

fn no_hard_links(_: &Path, _: &Path) -> std::io::Result<()> {
    Err(std::io::Error::new(
        std::io::ErrorKind::Unsupported,
        "this file system has no hard links",
    ))
}

fn names_in(dir: &Path) -> Vec<String> {
    let mut names: Vec<String> = std::fs::read_dir(dir)
        .unwrap()
        .map(|e| e.unwrap().file_name().to_string_lossy().into_owned())
        .collect();
    names.sort();
    names
}

#[test]
fn the_worktree_id_is_published_by_hard_link_when_the_file_system_has_them() {
    let dir = tempfile::tempdir().unwrap();
    publish_worktree_id(dir.path(), SOME_ID, &|from, to| {
        std::fs::hard_link(from, to)
    })
    .unwrap();
    assert_eq!(
        std::fs::read_to_string(dir.path().join(WORKTREE_ID_FILE)).unwrap(),
        SOME_ID
    );
    assert_eq!(names_in(dir.path()), vec![WORKTREE_ID_FILE.to_string()]);
}

#[test]
fn the_worktree_id_is_created_exclusively_where_hard_links_fail() {
    let dir = tempfile::tempdir().unwrap();
    publish_worktree_id(dir.path(), SOME_ID, &no_hard_links).unwrap();
    assert_eq!(
        std::fs::read_to_string(dir.path().join(WORKTREE_ID_FILE)).unwrap(),
        SOME_ID
    );
    assert_eq!(
        names_in(dir.path()),
        vec![WORKTREE_ID_FILE.to_string()],
        "the staging file is cleaned up"
    );

    // Never replaces an id another caller published first, on either path.
    publish_worktree_id(dir.path(), OTHER_ID, &no_hard_links).unwrap();
    publish_worktree_id(dir.path(), OTHER_ID, &|from, to| {
        std::fs::hard_link(from, to)
    })
    .unwrap();
    assert_eq!(
        std::fs::read_to_string(dir.path().join(WORKTREE_ID_FILE)).unwrap(),
        SOME_ID
    );
    assert_eq!(names_in(dir.path()), vec![WORKTREE_ID_FILE.to_string()]);
}

#[test]
fn publishing_the_worktree_id_reports_a_directory_it_cannot_write() {
    let dir = tempfile::tempdir().unwrap();
    let missing = dir.path().join("not-there");
    assert!(publish_worktree_id(&missing, SOME_ID, &no_hard_links).is_err());
}

#[cfg(unix)]
#[test]
fn a_read_only_index_copy_is_dated_like_the_original_and_made_owner_writable_only() {
    use std::os::unix::fs::PermissionsExt;
    let dir = tempfile::tempdir().unwrap();
    let real = dir.path().join("index");
    let copy = dir.path().join("copy");
    std::fs::write(&real, "index bytes").unwrap();
    let long_ago = std::time::SystemTime::now() - std::time::Duration::from_secs(7200);
    std::fs::OpenOptions::new()
        .write(true)
        .open(&real)
        .unwrap()
        .set_modified(long_ago)
        .unwrap();
    std::fs::set_permissions(&real, std::fs::Permissions::from_mode(0o444)).unwrap();
    std::fs::copy(&real, &copy).unwrap();
    assert_eq!(
        std::fs::metadata(&copy).unwrap().permissions().mode() & 0o777,
        0o444,
        "the copy of a read-only file is read-only"
    );

    keep_modification_time(&real, &copy).unwrap();
    assert_eq!(
        std::fs::metadata(&copy).unwrap().modified().unwrap(),
        long_ago
    );
    assert_eq!(
        std::fs::metadata(&copy).unwrap().permissions().mode() & 0o777,
        0o644,
        "only the owner's write bit was added"
    );
}

#[test]
fn dating_a_copy_after_a_missing_original_is_an_error() {
    let dir = tempfile::tempdir().unwrap();
    let copy = dir.path().join("copy");
    std::fs::write(&copy, "x").unwrap();
    assert!(keep_modification_time(&dir.path().join("index"), &copy).is_err());
}

#[test]
fn limits_serialize_as_explicit_flags() {
    let json = serde_json::to_value(&LIMITS).unwrap();
    assert_eq!(json["atomic"], false);
    assert_eq!(json["capturesIgnoredFiles"], false);
    assert_eq!(json["capturesSubmoduleContents"], false);
    assert_eq!(json["capturesIndexState"], false);
}

#[test]
fn checkpoint_info_serializes_the_ref_under_its_real_name() {
    let info = CheckpointInfo {
        ref_name: "refs/terax/checkpoints/t/1".into(),
        task_id: "t".into(),
        turn: 1,
        commit: "c".into(),
        tree: "t".into(),
        parent: None,
        created_at_secs: 5,
        worktree_id: Some("abc".into()),
    };
    let json = serde_json::to_value(&info).unwrap();
    assert_eq!(json["ref"], "refs/terax/checkpoints/t/1");
    assert_eq!(json["createdAtSecs"], 5);
    assert!(
        json.get("worktreeId").is_none(),
        "internal field stays internal"
    );
}
