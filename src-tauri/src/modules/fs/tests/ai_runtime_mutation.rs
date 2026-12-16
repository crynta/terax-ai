use super::*;

#[test]
fn denied_commit_and_create_only_conflict_leave_file_unchanged() {
    let temporary = tempfile::tempdir().unwrap();
    let directory = temporary.path().canonicalize().unwrap();
    let file = directory.join("source.txt");
    std::fs::write(&file, "original").unwrap();

    let result = write(&file, b"candidate", None, false, None, || {
        Err("changed".into())
    });
    assert_eq!(result, Err("changed".into()));
    assert_eq!(std::fs::read_to_string(&file).unwrap(), "original");

    assert!(write(&file, b"candidate", None, true, None, || Ok(())).is_err());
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
    let result = write(&target, b"candidate", None, false, None, || {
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

#[test]
fn reviewed_write_preserves_a_displaced_concurrent_save_and_reports_conflict() {
    let temporary = tempfile::tempdir().unwrap();
    let directory = temporary.path().canonicalize().unwrap();
    let target = directory.join("reviewed.txt");
    std::fs::write(&target, "reviewed").unwrap();

    let error = write(
        &target,
        b"candidate",
        None,
        false,
        Some(b"reviewed"),
        || {
            assert_eq!(std::fs::read_to_string(&target).unwrap(), "reviewed");
            std::fs::write(&target, "newer editor save").unwrap();
            Ok(())
        },
    )
    .unwrap_err();
    let recovered = error
        .strip_prefix("file changed during AI write; displaced version saved at ")
        .unwrap_or_else(|| panic!("{error}"));
    assert_eq!(
        std::fs::read_to_string(recovered).unwrap(),
        "newer editor save"
    );
    assert_eq!(std::fs::read_to_string(&target).unwrap(), "candidate");
}

#[test]
fn reviewed_write_releases_the_matching_displaced_version() {
    let temporary = tempfile::tempdir().unwrap();
    let directory = temporary.path().canonicalize().unwrap();
    let target = directory.join("reviewed.txt");
    std::fs::write(&target, "reviewed").unwrap();
    write(
        &target,
        b"candidate",
        None,
        false,
        Some(b"reviewed"),
        || Ok(()),
    )
    .unwrap();
    assert_eq!(std::fs::read_to_string(&target).unwrap(), "candidate");
    assert_eq!(std::fs::read_dir(directory).unwrap().count(), 1);
}

#[cfg(windows)]
#[test]
fn reviewed_write_cleans_up_when_an_open_target_denies_delete_sharing() {
    use std::os::windows::fs::OpenOptionsExt;
    use windows_sys::Win32::Storage::FileSystem::{FILE_SHARE_READ, FILE_SHARE_WRITE};

    let temporary = tempfile::tempdir().unwrap();
    let directory = temporary.path().canonicalize().unwrap();
    let target = directory.join("reviewed.txt");
    std::fs::write(&target, "reviewed").unwrap();
    let reader = std::fs::OpenOptions::new()
        .read(true)
        .share_mode(FILE_SHARE_READ | FILE_SHARE_WRITE)
        .open(&target)
        .unwrap();

    let result = write(
        &target,
        b"candidate",
        None,
        false,
        Some(b"reviewed"),
        || Ok(()),
    );
    drop(reader);
    assert!(result.is_err());
    assert_eq!(std::fs::read_to_string(&target).unwrap(), "reviewed");
    assert_eq!(std::fs::read_dir(directory).unwrap().count(), 1);
}

#[cfg(unix)]
#[test]
fn publication_uses_the_pinned_private_staging_directory() {
    let temporary = tempfile::tempdir().unwrap();
    let directory = temporary.path().canonicalize().unwrap();
    for create_only in [false, true] {
        let workspace = directory.join(format!("work-{create_only}"));
        std::fs::create_dir(&workspace).unwrap();
        let target = workspace.join("target");
        let moved = workspace.join("moved");
        write(&target, b"staged", None, create_only, None, || {
            let staged = std::fs::read_dir(&workspace)
                .unwrap()
                .next()
                .unwrap()
                .unwrap()
                .path();
            std::fs::rename(&staged, &moved).unwrap();
            std::fs::create_dir(&staged).unwrap();
            std::fs::write(staged.join("content"), "other file").unwrap();
            Ok(())
        })
        .unwrap();
        assert_eq!(std::fs::read_to_string(target).unwrap(), "staged");
    }
}

#[cfg(unix)]
#[test]
fn directory_creation_supports_write_and_search_without_read_permission() {
    use std::os::unix::fs::PermissionsExt;
    let temporary = tempfile::tempdir().unwrap();
    let directory = temporary.path().canonicalize().unwrap();
    let intermediate = directory.join("intermediate");
    let leaf = intermediate.join("leaf");
    unix::create_tree_with_mode(&leaf, || Ok(()), 0o333).unwrap();
    assert!(leaf.is_dir());
    assert_eq!(
        std::fs::metadata(&leaf).unwrap().permissions().mode() & 0o444,
        0
    );
    for directory in [leaf, intermediate] {
        std::fs::set_permissions(directory, std::fs::Permissions::from_mode(0o700)).unwrap();
    }
}

#[test]
fn unconditional_write_publishes_the_staged_file_for_new_and_existing_targets() {
    let temporary = tempfile::tempdir().unwrap();
    let directory = temporary.path().canonicalize().unwrap();
    let target = directory.join("created.txt");
    write(&target, b"create", None, true, None, || Ok(())).unwrap();
    assert_eq!(std::fs::read_to_string(&target).unwrap(), "create");
    write(&target, b"replace", None, false, None, || Ok(())).unwrap();
    assert_eq!(std::fs::read_to_string(&target).unwrap(), "replace");
    assert_eq!(std::fs::read_dir(directory).unwrap().count(), 1);
}

#[cfg(windows)]
#[test]
fn direct_write_keeps_the_staged_file_pinned_until_publication() {
    let temporary = tempfile::tempdir().unwrap();
    let directory = temporary.path().canonicalize().unwrap();
    let target = directory.join("created.txt");
    let redirected = directory.join("redirected.txt");
    write(&target, b"candidate", None, true, None, || {
        let staged = std::fs::read_dir(&directory)
            .unwrap()
            .next()
            .unwrap()
            .unwrap()
            .path();
        assert_ne!(staged, target);
        assert_eq!(std::fs::read(&staged).unwrap(), b"candidate");
        assert!(std::fs::rename(&staged, &redirected).is_err());
        Ok(())
    })
    .unwrap();
    assert_eq!(std::fs::read(&target).unwrap(), b"candidate");
    assert_eq!(std::fs::read_dir(directory).unwrap().count(), 1);
}
