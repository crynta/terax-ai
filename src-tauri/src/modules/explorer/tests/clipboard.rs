use super::*;

#[test]
fn native_clipboard_requires_host_paths() {
    let host = std::env::temp_dir()
        .join("host.txt")
        .to_string_lossy()
        .into_owned();
    let paths = vec![
        host.clone(),
        "relative.txt".into(),
        #[cfg(windows)]
        "/mnt/c/workspace.txt".into(),
    ];
    let (sources, failed) = native_clipboard(paths.clone()).unwrap();
    assert_eq!(sources, [host]);
    let failures = failed.iter().map(|f| f.source.as_str()).collect::<Vec<_>>();
    assert_eq!(failures, paths[1..]);
    assert!(native_clipboard(vec![String::new(); MAX_COPY_SOURCES + 1]).is_err());
}

#[test]
fn paste_reads_current_contents_and_keeps_valid_items_in_a_partial_batch() {
    let temp = tempfile::tempdir().unwrap();
    let root = temp.path().canonicalize().unwrap();
    let source = root.join("a.txt");
    let dest = root.join("dest");
    std::fs::create_dir(&dest).unwrap();
    std::fs::write(&source, "before").unwrap();
    let selection = Clipboard {
        root: root.clone(),
        entries: vec![source.clone(), root.join("gone")],
    };
    std::fs::write(&source, "after").unwrap();
    let (paths, errors) = selection.resolve();
    assert!(errors.is_empty());
    let copied = copy_to_directory(
        paths,
        &to_canon(&dest),
        &dest,
        &WorkspaceEnv::Local,
        Some(&selection.root),
        &FileIndexState::default(),
        true,
    )
    .unwrap();
    assert_eq!(copied.created, [to_canon(dest.join("a.txt"))]);
    assert_eq!(copied.failed.len(), 1);
    assert_eq!(
        std::fs::read_to_string(dest.join("a.txt")).unwrap(),
        "after"
    );
}

#[test]
fn pasting_a_project_keeps_git_metadata_and_env_files() {
    let temp = tempfile::tempdir().unwrap();
    let root = temp.path().canonicalize().unwrap();
    let project = root.join("project");
    let dest = root.join("dest");
    std::fs::create_dir_all(project.join(".git")).unwrap();
    std::fs::create_dir(&dest).unwrap();
    let files = [
        "README.md",
        ".git/HEAD",
        ".env",
        #[cfg(unix)]
        r".ssh\key",
    ];
    for file in files {
        std::fs::write(project.join(file), b"").unwrap();
    }
    let selection = Clipboard {
        root,
        entries: vec![project.clone()],
    };
    let (paths, errors) = selection.resolve();
    assert!(errors.is_empty());
    let copied = copy_to_directory(
        paths,
        &to_canon(&dest),
        &dest,
        &WorkspaceEnv::Local,
        Some(&selection.root),
        &FileIndexState::default(),
        true,
    )
    .unwrap();
    assert!(copied.failed.is_empty());
    assert_eq!(copied.created, [to_canon(dest.join("project"))]);
    for file in files {
        assert!(project.join(file).is_file());
        assert!(dest.join("project").join(file).is_file());
    }
}

#[cfg(unix)]
#[test]
fn paste_rechecks_the_parent_but_preserves_the_selected_link_itself() {
    let temp = tempfile::tempdir().unwrap();
    let root = temp.path().canonicalize().unwrap();
    let outside = tempfile::tempdir().unwrap();
    let link = root.join("link");
    std::os::unix::fs::symlink(outside.path(), &link).unwrap();
    let selection = Clipboard {
        root,
        entries: vec![link.clone(), link.join("private")],
    };
    let (paths, errors) = selection.resolve();
    assert_eq!(paths, [to_canon(&link)]);
    assert_eq!(errors.len(), 1);
    assert_eq!(errors[0].source, to_canon(link.join("private")));
}

#[test]
fn explorer_rejects_protected_sources_and_nested_credentials_without_partial_copies() {
    let temp = tempfile::tempdir().unwrap();
    let base = temp.path().canonicalize().unwrap();
    let root = base.join("workspace");
    let dest = root.join("dest");
    let outside = base.join("outside");
    let project = root.join("project");
    let nested = root.join("nested");
    std::fs::create_dir_all(&dest).unwrap();
    std::fs::write(root.join(".env"), b"").unwrap();
    std::fs::create_dir_all(outside.join(".git")).unwrap();
    std::fs::create_dir_all(project.join(".git/.ssh")).unwrap();
    std::fs::create_dir_all(nested.join("src")).unwrap();
    std::fs::write(nested.join("src/credentials"), b"").unwrap();
    std::fs::write(outside.join("README.md"), b"").unwrap();
    let copied = copy_to_directory(
        vec![
            to_canon(root.join(".env")),
            to_canon(project.join(".git")),
            to_canon(outside),
            to_canon(project),
            to_canon(nested),
        ],
        &to_canon(&dest),
        &dest,
        &WorkspaceEnv::Local,
        Some(&root),
        &FileIndexState::default(),
        true,
    )
    .unwrap();
    assert!(copied.created.is_empty());
    assert_eq!(copied.failed.len(), 5);
    assert!(copied
        .failed
        .iter()
        .all(|item| item.message == "copy source is protected"));
    assert_eq!(std::fs::read_dir(dest).unwrap().count(), 0);
}
