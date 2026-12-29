use super::*;

fn s(p: std::path::PathBuf) -> String {
    p.to_string_lossy().into_owned()
}

fn move_path(
    root: &Path,
    from: &Path,
    to: &Path,
    expected_conflict: Option<&str>,
) -> Result<FsMoveResult, String> {
    let root = std::fs::canonicalize(root).unwrap();
    fs_move_impl(
        &s(from.to_path_buf()),
        &s(to.to_path_buf()),
        &root,
        expected_conflict,
        &WorkspaceEnv::Local,
    )
}

fn conflict(result: FsMoveResult) -> (bool, String) {
    match result {
        FsMoveResult::Conflict { replaceable, token } => (replaceable, token),
        FsMoveResult::Moved => panic!("expected conflict"),
    }
}

#[test]
fn create_file_makes_empty_and_refuses_to_clobber() {
    let dir = tempfile::tempdir().unwrap();
    let f = dir.path().join("new.txt");
    create_file(&f).expect("create");
    assert!(f.exists());
    assert_eq!(std::fs::read(&f).unwrap(), b"");

    // A second create must error, not truncate existing content.
    std::fs::write(&f, b"data").unwrap();
    let err = create_file(&f).unwrap_err();
    assert!(err.contains("already exists"), "got: {err}");
    assert_eq!(std::fs::read(&f).unwrap(), b"data");
}

#[test]
fn create_dir_builds_nested_chain_and_refuses_existing() {
    let dir = tempfile::tempdir().unwrap();
    let nested = dir.path().join("a/b/c");
    create_dir(&nested).expect("create dir");
    assert!(nested.is_dir());
    let err = create_dir(&nested).unwrap_err();
    assert!(err.contains("already exists"), "got: {err}");
}

#[test]
fn rename_moves_and_never_overwrites() {
    let dir = tempfile::tempdir().unwrap();
    let from = dir.path().join("a.txt");
    let to = dir.path().join("b.txt");
    std::fs::write(&from, b"payload").unwrap();

    rename(&from, &to).expect("rename");
    assert!(!from.exists());
    assert_eq!(std::fs::read(&to).unwrap(), b"payload");

    // Missing source is reported, not silently ignored.
    let err = rename(&from, &dir.path().join("c.txt")).unwrap_err();
    assert!(err.contains("not found"), "got: {err}");

    // Refusing to overwrite an existing target is the data-loss guard.
    let occupied = dir.path().join("keep.txt");
    std::fs::write(&occupied, b"keep").unwrap();
    let err = rename(&to, &occupied).unwrap_err();
    assert!(err.contains("already exists"), "got: {err}");
    assert_eq!(std::fs::read(&occupied).unwrap(), b"keep");
    assert!(to.exists());
}

#[test]
fn move_reports_conflict_without_changing_either_file() {
    let dir = tempfile::tempdir().unwrap();
    let from = dir.path().join("from.txt");
    let to = dir.path().join("to.txt");
    std::fs::write(&from, b"from").unwrap();
    std::fs::write(&to, b"to").unwrap();

    let result = move_path(dir.path(), &from, &to, None).unwrap();

    assert!(conflict(result).0);
    assert_eq!(std::fs::read(from).unwrap(), b"from");
    assert_eq!(std::fs::read(to).unwrap(), b"to");
}

#[cfg(unix)]
#[test]
fn rename_and_move_treat_a_broken_destination_symlink_as_a_conflict() {
    let dir = tempfile::tempdir().unwrap();
    let from = dir.path().join("from.txt");
    let to = dir.path().join("to.txt");
    std::fs::write(&from, b"from").unwrap();
    std::os::unix::fs::symlink(dir.path().join("missing"), &to).unwrap();

    assert!(rename(&from, &to).unwrap_err().contains("already exists"));
    let result = move_path(dir.path(), &from, &to, None).unwrap();

    assert!(conflict(result).0);
    assert_eq!(std::fs::read(from).unwrap(), b"from");
    let renamed = dir.path().join("To.txt");
    rename(&to, &renamed).unwrap();
    assert_eq!(
        std::fs::read_link(renamed).unwrap(),
        dir.path().join("missing")
    );
}

#[test]
fn move_result_serializes_the_frontend_contract() {
    assert_eq!(
        serde_json::to_value(FsMoveResult::Conflict {
            replaceable: false,
            token: "opaque".into()
        })
        .unwrap(),
        serde_json::json!({
            "status": "conflict",
            "replaceable": false,
            "token": "opaque"
        })
    );
    assert_eq!(
        serde_json::to_value(FsMoveResult::Moved).unwrap(),
        serde_json::json!({ "status": "moved" })
    );
}

#[test]
fn move_replaces_a_file_after_explicit_approval() {
    let dir = tempfile::tempdir().unwrap();
    let from = dir.path().join("from.txt");
    let to = dir.path().join("to.txt");
    std::fs::write(&from, b"new").unwrap();
    std::fs::write(&to, b"old").unwrap();

    let (_, token) = conflict(move_path(dir.path(), &from, &to, None).unwrap());
    let result = move_path(dir.path(), &from, &to, Some(&token)).unwrap();

    assert_eq!(result, FsMoveResult::Moved);
    assert!(!from.exists());
    assert_eq!(std::fs::read(to).unwrap(), b"new");
}

#[test]
fn move_does_not_replace_a_conflict_that_changed_after_approval() {
    let dir = tempfile::tempdir().unwrap();
    let from = dir.path().join("from.txt");
    let to = dir.path().join("to.txt");
    std::fs::write(&from, b"new").unwrap();
    std::fs::write(&to, b"old").unwrap();
    let (_, token) = conflict(move_path(dir.path(), &from, &to, None).unwrap());
    std::fs::write(&to, b"changed after prompt").unwrap();

    let result = move_path(dir.path(), &from, &to, Some(&token)).unwrap();

    assert!(conflict(result).0);
    assert_eq!(std::fs::read(from).unwrap(), b"new");
    assert_eq!(std::fs::read(to).unwrap(), b"changed after prompt");
}

#[test]
fn move_rejects_paths_outside_the_authorized_workspace() {
    let allowed = tempfile::tempdir().unwrap();
    let outside = tempfile::tempdir().unwrap();
    let from = outside.path().join("from.txt");
    let to = allowed.path().join("to.txt");
    std::fs::write(&from, b"keep").unwrap();
    let root = std::fs::canonicalize(allowed.path()).unwrap();

    let error =
        fs_move_impl(&s(from.clone()), &s(to), &root, None, &WorkspaceEnv::Local).unwrap_err();

    assert!(error.contains("outside the authorized workspace"));
    assert_eq!(std::fs::read(from).unwrap(), b"keep");
}

#[test]
fn move_refuses_to_replace_a_directory() {
    let dir = tempfile::tempdir().unwrap();
    let from = dir.path().join("from");
    let to = dir.path().join("to");
    std::fs::create_dir(&from).unwrap();
    std::fs::create_dir(&to).unwrap();
    std::fs::write(from.join("new.txt"), b"new").unwrap();
    std::fs::write(to.join("old.txt"), b"old").unwrap();

    let result = move_path(dir.path(), &from, &to, None).unwrap();

    assert!(!conflict(result).0);
    assert_eq!(std::fs::read(from.join("new.txt")).unwrap(), b"new");
    assert_eq!(std::fs::read(to.join("old.txt")).unwrap(), b"old");
}

/// For a drive that cannot refuse an existing name, such as exFAT:
/// `TERAX_TEST_DRIVE=/Volumes/X cargo nextest run renames_and_moves_on_a_drive --run-ignored all`
#[test]
#[ignore = "needs a mounted drive"]
fn renames_and_moves_on_a_drive_without_exclusive_rename() {
    let drive = std::env::var("TERAX_TEST_DRIVE").unwrap();
    let dir = tempfile::tempdir_in(drive).unwrap();
    let at = |name: &str| dir.path().join(name);
    std::fs::write(at("a.txt"), b"a").unwrap();
    rename(&at("a.txt"), &at("b.txt")).unwrap();
    std::fs::write(at("c.txt"), b"c").unwrap();
    assert!(rename(&at("b.txt"), &at("c.txt"))
        .unwrap_err()
        .contains("already exists"));
    rename(&at("b.txt"), &at("B.txt")).unwrap();
    std::fs::create_dir(at("docs")).unwrap();
    let moved = move_path(dir.path(), &at("B.txt"), &at("docs/B.txt"), None).unwrap();
    assert_eq!(moved, FsMoveResult::Moved);
    assert_eq!(std::fs::read(at("docs/B.txt")).unwrap(), b"a");
    assert_eq!(std::fs::read(at("c.txt")).unwrap(), b"c");
}

#[cfg(not(target_os = "windows"))]
#[test]
fn the_checked_rename_keeps_what_is_there() {
    let dir = tempfile::tempdir().unwrap();
    let (from, to) = (dir.path().join("from"), dir.path().join("to"));
    std::fs::write(&from, b"from").unwrap();
    std::fs::write(&to, b"to").unwrap();
    let error = rename_checked(&from, &to).unwrap_err();
    assert_eq!(error.kind(), std::io::ErrorKind::AlreadyExists);
    assert_eq!(std::fs::read(&to).unwrap(), b"to");
    std::fs::remove_file(&to).unwrap();
    rename_checked(&from, &to).unwrap();
    assert_eq!(std::fs::read(&to).unwrap(), b"from");
}

#[test]
fn rename_changes_directory_case() {
    let dir = tempfile::tempdir().unwrap();
    let from = dir.path().join("docs");
    std::fs::create_dir(&from).unwrap();
    rename(&from, &dir.path().join("Docs")).unwrap();
    assert_eq!(
        std::fs::read_dir(dir.path())
            .unwrap()
            .next()
            .unwrap()
            .unwrap()
            .file_name(),
        "Docs"
    );
}

#[test]
fn move_keeps_distinct_hard_links() {
    let dir = tempfile::tempdir().unwrap();
    let from = dir.path().join("original");
    let to = dir.path().join("link");
    std::fs::write(&from, b"payload").unwrap();
    std::fs::hard_link(&from, &to).unwrap();
    conflict(move_path(dir.path(), &from, &to, None).unwrap());
    assert!(from.exists() && to.exists());
}

#[test]
fn move_allows_a_case_only_rename() {
    let dir = tempfile::tempdir().unwrap();
    let from = dir.path().join("notes.md");
    let to = dir.path().join("Notes.md");
    std::fs::write(&from, b"payload").unwrap();

    let result = move_path(dir.path(), &from, &to, None).unwrap();

    assert_eq!(result, FsMoveResult::Moved);
    assert_eq!(std::fs::read(&to).unwrap(), b"payload");
    let names: Vec<String> = std::fs::read_dir(dir.path())
        .unwrap()
        .map(|entry| entry.unwrap().file_name().to_string_lossy().into_owned())
        .collect();
    assert_eq!(names, ["Notes.md"]);
}

#[test]
fn delete_removes_file_then_dir_recursively() {
    let dir = tempfile::tempdir().unwrap();
    let f = dir.path().join("x.txt");
    std::fs::write(&f, b"x").unwrap();
    delete_path(&f).expect("delete file");
    assert!(!f.exists());

    let sub = dir.path().join("sub");
    std::fs::create_dir_all(sub.join("inner")).unwrap();
    std::fs::write(sub.join("inner/y.txt"), b"y").unwrap();
    delete_path(&sub).expect("delete dir");
    assert!(!sub.exists());

    let err = delete_path(&dir.path().join("missing")).unwrap_err();
    assert!(!err.is_empty());
}

#[test]
fn batch_delete_reports_each_success_and_failure() {
    let dir = tempfile::tempdir().unwrap();
    let first = dir.path().join("first.txt");
    let second = dir.path().join("second.txt");
    let missing = dir.path().join("missing.txt");
    std::fs::write(&first, b"first").unwrap();
    std::fs::write(&second, b"second").unwrap();
    let root = std::fs::canonicalize(dir.path()).unwrap();
    let paths = vec![s(first.clone()), s(missing), s(second.clone())];

    let result = fs_delete_batch_impl(paths.clone(), &root, &WorkspaceEnv::Local);

    assert_eq!(result.deleted, vec![paths[0].clone(), paths[2].clone()]);
    assert_eq!(result.failed, 1);
    assert!(!first.exists());
    assert!(!second.exists());
}

// Deleting a symlink that points at a directory must remove only the link,
// never recurse through it and wipe the target's contents.
#[cfg(unix)]
#[test]
fn delete_does_not_follow_symlink_into_target() {
    let dir = tempfile::tempdir().unwrap();
    let real = dir.path().join("real");
    std::fs::create_dir(&real).unwrap();
    std::fs::write(real.join("keep.txt"), b"keep").unwrap();

    let link = dir.path().join("link");
    std::os::unix::fs::symlink(&real, &link).unwrap();

    delete_path(&link).expect("delete symlink");
    assert!(!link.exists(), "symlink itself should be gone");
    assert!(real.is_dir(), "target dir must survive");
    assert_eq!(std::fs::read(real.join("keep.txt")).unwrap(), b"keep");
}
