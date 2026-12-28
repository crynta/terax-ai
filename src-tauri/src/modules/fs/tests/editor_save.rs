use super::*;

#[test]
fn checked_editor_save_detects_same_size_same_mtime_changes() {
    let workspace = tempfile::tempdir().unwrap();
    let path = workspace.path().join("example.txt");
    fs::write(&path, b"original").unwrap();
    let version = content_version(b"original");
    let original_stamp = fs::metadata(&path).unwrap();
    fs::write(&path, b"external").unwrap();
    fs::OpenOptions::new()
        .write(true)
        .open(&path)
        .unwrap()
        .set_modified(original_stamp.modified().unwrap())
        .unwrap();
    let changed_stamp = fs::metadata(&path).unwrap();
    assert_eq!(original_stamp.len(), changed_stamp.len());
    assert_eq!(mtime_millis(&original_stamp), mtime_millis(&changed_stamp));
    let (result, _) = save_editor_file(&path, b"draft", Some(&version)).unwrap();
    assert!(matches!(result, EditorSaveResult::Changed));
    assert_eq!(fs::read(&path).unwrap(), b"external");

    let (result, _) = save_editor_file(&path, b"approved", None).unwrap();
    assert!(matches!(result, EditorSaveResult::Saved { .. }));
    assert_eq!(fs::read(&path).unwrap(), b"approved");
}

#[test]
fn competing_editor_writes_commit_only_one_version() {
    let workspace = tempfile::tempdir().unwrap();
    let path = workspace.path().join("example.txt");
    fs::write(&path, b"base").unwrap();
    let version = content_version(b"base");
    let barrier = std::sync::Barrier::new(2);
    std::thread::scope(|thread| {
        let attempt = |content: &[u8]| {
            barrier.wait();
            save_editor_file(&path, content, Some(&version)).unwrap().0
        };
        let first = thread.spawn(move || attempt(b"one!"));
        let second = attempt(b"two!");
        let first = first.join().unwrap();
        let expected = match (first, second) {
            (EditorSaveResult::Saved { .. }, EditorSaveResult::Changed) => b"one!",
            (EditorSaveResult::Changed, EditorSaveResult::Saved { .. }) => b"two!",
            _ => panic!("a stale version was accepted or both saves failed"),
        };
        assert_eq!(fs::read(&path).unwrap(), expected);
    });
}

#[test]
fn save_as_stays_in_the_workspace_and_never_replaces_existing_files() {
    let workspace = tempfile::tempdir().unwrap();
    let root = fs::canonicalize(workspace.path()).unwrap();
    let outside = tempfile::tempdir().unwrap();
    let outside_target = outside.path().join("copy.txt");
    assert!(write_new_file(&outside_target, &root, b"outside").is_err());
    assert!(!outside_target.exists());

    #[cfg(unix)]
    {
        let link = root.join("outside");
        std::os::unix::fs::symlink(outside.path(), &link).unwrap();
        assert!(write_new_file(&link.join("copy.txt"), &root, b"outside").is_err());
        assert!(!outside_target.exists());
    }

    let secret = root.join(".env");
    assert!(write_new_file(&secret, &root, b"secret").is_err());
    assert!(!secret.exists());

    let copy = root.join("copy.txt");
    write_new_file(&copy, &root, b"draft\r\n").unwrap();
    assert!(write_new_file(&copy, &root, b"replacement").is_err());
    assert_eq!(fs::read(&copy).unwrap(), b"draft\r\n");
}

#[cfg(unix)]
#[test]
fn saving_through_a_link_changes_the_file_behind_it() {
    use std::os::unix::fs::PermissionsExt;
    let root = tempfile::tempdir().unwrap();
    let kept = root.path().join("dotfiles");
    std::fs::create_dir(&kept).unwrap();
    let file = kept.join("zshrc");
    std::fs::write(&file, "old").unwrap();
    std::fs::set_permissions(&file, std::fs::Permissions::from_mode(0o640)).unwrap();
    let link = root.path().join(".zshrc");
    std::os::unix::fs::symlink("dotfiles/zshrc", &link).unwrap();

    let version = content_version(b"old");
    let (result, created) = save_editor_file(&link, b"new", Some(&version)).unwrap();
    assert!(matches!(result, EditorSaveResult::Saved { .. }));
    assert!(!created);
    assert_eq!(
        std::fs::read_link(&link).unwrap(),
        std::path::Path::new("dotfiles/zshrc")
    );
    assert_eq!(std::fs::read(&file).unwrap(), b"new");
    let mode = std::fs::metadata(&file).unwrap().permissions().mode();
    assert_eq!(mode & 0o777, 0o640);

    std::fs::remove_file(&file).unwrap();
    let (result, _) = save_editor_file(&link, b"newer", Some(&version)).unwrap();
    assert!(matches!(result, EditorSaveResult::Unavailable));
    assert!(std::fs::symlink_metadata(&link).unwrap().is_symlink());
    // "Save my version" still has to keep the text somewhere.
    let (result, _) = save_editor_file(&link, b"newer", None).unwrap();
    assert!(matches!(result, EditorSaveResult::Saved { .. }));
    assert_eq!(std::fs::read(&link).unwrap(), b"newer");
}
