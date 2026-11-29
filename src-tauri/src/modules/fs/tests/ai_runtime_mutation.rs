use super::*;

#[test]
fn denied_commit_and_create_only_conflict_leave_file_unchanged() {
    let temporary = tempfile::tempdir().unwrap();
    let directory = temporary.path().canonicalize().unwrap();
    let file = directory.join("source.txt");
    std::fs::write(&file, "original").unwrap();

    let result = write(&file, b"candidate", None, false, || Err("changed".into()));
    assert_eq!(result, Err("changed".into()));
    assert_eq!(std::fs::read_to_string(&file).unwrap(), "original");

    assert!(write(&file, b"candidate", None, true, || Ok(())).is_err());
    assert_eq!(std::fs::read_to_string(&file).unwrap(), "original");
    assert_eq!(std::fs::read_dir(&directory).unwrap().count(), 1);
}

#[test]
fn creates_missing_directories_under_the_pinned_ancestor() {
    let temporary = tempfile::tempdir().unwrap();
    let directory = temporary.path().canonicalize().unwrap();
    let target = directory.join("one").join("two");
    create_tree(&target, || Ok(())).unwrap();
    assert!(target.is_dir());
    assert!(create_tree(&target, || Ok(())).is_err());
}

#[cfg(unix)]
#[test]
fn staged_content_cannot_redirect_through_a_replaced_parent() {
    let temporary = tempfile::tempdir().unwrap();
    let directory = temporary.path().canonicalize().unwrap();
    let original = directory.join("project");
    let moved = directory.join("moved");
    let other = directory.join("other");
    std::fs::create_dir(&original).unwrap();
    std::fs::create_dir(&other).unwrap();
    let target = original.join("source.txt");
    std::fs::write(&target, "original").unwrap();
    let result = write(&target, b"candidate", None, false, || {
        std::fs::rename(&original, &moved).unwrap();
        std::os::unix::fs::symlink(&other, &original).unwrap();
        Ok(())
    });
    assert!(result.is_err());
    assert_eq!(
        std::fs::read_to_string(moved.join("source.txt")).unwrap(),
        "original"
    );
    assert_eq!(std::fs::read_dir(&moved).unwrap().count(), 1);
    assert!(std::fs::read_dir(&other).unwrap().next().is_none());
}
