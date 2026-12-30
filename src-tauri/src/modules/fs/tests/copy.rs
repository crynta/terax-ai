use super::*;

fn s(path: impl AsRef<Path>) -> String {
    to_canon(path)
}

fn copy(sources: &[PathBuf], dest: &Path, rename: bool) -> CopyResult {
    let registry = WorkspaceRegistry::default();
    registry.authorize(dest).unwrap();
    copy_batch(
        sources.iter().map(s).collect(),
        &s(dest),
        &s(dest),
        &WorkspaceEnv::Local,
        &registry,
        &FileIndexState::default(),
        rename,
    )
    .unwrap()
}

#[test]
fn copying_invalidates_search_without_a_directory_watcher() {
    let src = tempfile::tempdir().unwrap();
    let dest = tempfile::tempdir().unwrap();
    std::fs::write(src.path().join("new.txt"), b"new").unwrap();
    let registry = WorkspaceRegistry::default();
    registry.authorize(dest.path()).unwrap();
    let index = FileIndexState::default();
    let key = super::super::index::IndexKey {
        root: std::fs::canonicalize(dest.path()).unwrap(),
        show_hidden: false,
        max_depth: None,
    };
    assert!(index.get_or_build(&key).entries.is_empty());
    let result = copy_batch(
        vec![
            s(src.path().join("new.txt")),
            s(src.path().join("missing.txt")),
        ],
        &s(dest.path()),
        &s(dest.path()),
        &WorkspaceEnv::Local,
        &registry,
        &index,
        false,
    )
    .unwrap();
    assert_eq!(result.created.len(), 1);
    assert_eq!(result.failed.len(), 1);
    assert!(index
        .get_or_build(&key)
        .entries
        .iter()
        .any(|(name, _)| name == "new.txt"));
}

#[test]
fn copies_files_and_directories_without_removing_sources() {
    let src = tempfile::tempdir().unwrap();
    let dest = tempfile::tempdir().unwrap();
    std::fs::write(src.path().join("a.txt"), b"payload").unwrap();
    std::fs::create_dir_all(src.path().join("d/inner")).unwrap();
    std::fs::write(src.path().join("d/inner/y.txt"), b"y").unwrap();
    let result = copy(
        &[src.path().join("a.txt"), src.path().join("d")],
        dest.path(),
        false,
    );
    assert!(result.failed.is_empty());
    assert_eq!(
        result.created,
        [s(dest.path().join("a.txt")), s(dest.path().join("d"))]
    );
    assert_eq!(
        std::fs::read(dest.path().join("a.txt")).unwrap(),
        b"payload"
    );
    assert_eq!(
        std::fs::read(dest.path().join("d/inner/y.txt")).unwrap(),
        b"y"
    );
    assert!(src.path().join("a.txt").exists());
}

#[test]
fn regular_file_copy_rejects_a_directory() {
    let dir = tempfile::tempdir().unwrap();
    let dst = dir.path().join("copy");
    assert!(copy_regular_file(dir.path(), &dst).is_err());
    assert!(!dst.exists());
}

#[cfg(any(unix, windows))]
#[test]
fn regular_file_copy_rejects_a_link() {
    let dir = tempfile::tempdir().unwrap();
    let file = dir.path().join("file");
    let link = dir.path().join("link");
    let dst = dir.path().join("copy");
    std::fs::write(&file, b"example").unwrap();
    #[cfg(unix)]
    std::os::unix::fs::symlink(&file, &link).unwrap();
    #[cfg(windows)]
    if let Err(error) = std::os::windows::fs::symlink_file(&file, &link) {
        assert!(crate::modules::git::task_worktree::link_privilege_missing(
            &error, true
        ));
        return;
    }
    assert!(copy_regular_file(&link, &dst).is_err());
    assert!(!dst.exists());
}

#[test]
fn protected_sources_fail_without_publishing_partial_folders() {
    let src = tempfile::tempdir().unwrap();
    let dest = tempfile::tempdir().unwrap();
    let direct = src.path().join(".env");
    let folder = src.path().join("project");
    let ordinary = src.path().join("notes.txt");
    std::fs::write(&direct, b"example").unwrap();
    std::fs::create_dir_all(folder.join(".ssh")).unwrap();
    std::fs::write(folder.join(".ssh/config"), b"example").unwrap();
    std::fs::write(folder.join("readme.txt"), b"example").unwrap();
    std::fs::write(&ordinary, b"keep").unwrap();

    let result = copy(&[direct, folder, ordinary], dest.path(), false);
    assert_eq!(result.failed.len(), 2);
    assert!(result
        .failed
        .iter()
        .all(|item| item.message == "copy source is protected"));
    assert_eq!(result.created, [s(dest.path().join("notes.txt"))]);
    assert_eq!(std::fs::read_dir(dest.path()).unwrap().count(), 1);
}

#[test]
fn names_files_dotfiles_and_dotted_directories() {
    assert_eq!(copy_name(OsStr::new("a.txt"), 1, false), "a copy.txt");
    assert_eq!(copy_name(OsStr::new("a.txt"), 2, false), "a copy 2.txt");
    assert_eq!(copy_name(OsStr::new(".env"), 1, false), ".env copy");
    assert_eq!(
        copy_name(OsStr::new("Makefile"), 3, false),
        "Makefile copy 3"
    );
    assert_eq!(copy_name(OsStr::new("v1.2"), 1, true), "v1.2 copy");
}

#[test]
fn conflicts_never_replace_files_or_directories() {
    let src = tempfile::tempdir().unwrap();
    let dest = tempfile::tempdir().unwrap();
    std::fs::write(src.path().join("a.txt"), b"new").unwrap();
    std::fs::write(dest.path().join("a.txt"), b"old").unwrap();
    std::fs::create_dir(dest.path().join("a copy.txt")).unwrap();
    let result = copy(&[src.path().join("a.txt")], dest.path(), false);
    assert!(result.created.is_empty());
    assert_eq!(result.failed.len(), 1);
    let result = copy(&[src.path().join("a.txt")], dest.path(), true);
    assert!(result.failed.is_empty());
    assert_eq!(result.created, [s(dest.path().join("a copy 2.txt"))]);
    assert_eq!(std::fs::read(dest.path().join("a.txt")).unwrap(), b"old");
    assert_eq!(
        std::fs::read(dest.path().join("a copy 2.txt")).unwrap(),
        b"new"
    );
    assert!(dest.path().join("a copy.txt").is_dir());
    assert_eq!(std::fs::read_dir(dest.path()).unwrap().count(), 3);
}

#[test]
fn concurrent_publishes_choose_distinct_names_without_clobbering() {
    let src = tempfile::tempdir().unwrap();
    let dest = tempfile::tempdir().unwrap();
    std::fs::write(src.path().join("a.txt"), b"source").unwrap();
    let barrier = std::sync::Barrier::new(4);
    let results = std::thread::scope(|scope| {
        let threads: Vec<_> = (0..4)
            .map(|_| {
                scope.spawn(|| {
                    barrier.wait();
                    copy(&[src.path().join("a.txt")], dest.path(), true)
                })
            })
            .collect();
        threads
            .into_iter()
            .map(|thread| thread.join().unwrap())
            .collect::<Vec<_>>()
    });
    let mut paths = std::collections::HashSet::new();
    for result in results {
        assert!(result.failed.is_empty());
        assert_eq!(result.created.len(), 1);
        assert!(paths.insert(result.created[0].clone()));
        assert_eq!(std::fs::read(&result.created[0]).unwrap(), b"source");
    }
    assert_eq!(std::fs::read_dir(dest.path()).unwrap().count(), 4);
}

#[test]
fn reports_partial_batch_success_and_continues_after_missing_sources() {
    let src = tempfile::tempdir().unwrap();
    let dest = tempfile::tempdir().unwrap();
    std::fs::write(src.path().join("a"), b"a").unwrap();
    std::fs::write(src.path().join("b"), b"b").unwrap();
    let result = copy(
        &[
            src.path().join("a"),
            src.path().join("missing"),
            src.path().join("b"),
        ],
        dest.path(),
        true,
    );
    assert_eq!(result.created.len(), 2);
    assert_eq!(result.failed.len(), 1);
    assert_eq!(result.failed[0].source, s(src.path().join("missing")));
    assert_eq!(std::fs::read_dir(dest.path()).unwrap().count(), 2);
}

#[test]
fn rejects_self_copy_but_allows_sibling_duplicates() {
    let root = tempfile::tempdir().unwrap();
    let folder = root.path().join("d");
    std::fs::create_dir_all(folder.join("inner")).unwrap();
    for dest in [&folder, &folder.join("inner")] {
        let result = copy(std::slice::from_ref(&folder), dest, true);
        assert!(result.created.is_empty());
        assert!(result.failed[0].message.contains("into itself"));
    }
    let result = copy(&[folder], root.path(), true);
    assert!(result.failed.is_empty());
    assert!(root.path().join("d copy/inner").is_dir());
}

#[test]
fn requires_authorized_absolute_destination_inside_captured_root() {
    let root = tempfile::tempdir().unwrap();
    let outside = tempfile::tempdir().unwrap();
    let registry = WorkspaceRegistry::default();
    let ws = WorkspaceEnv::Local;
    assert!(copy_destination(&s(root.path()), &s(root.path()), &ws, &registry).is_err());
    registry.authorize(root.path()).unwrap();
    assert!(copy_destination(&s(outside.path()), &s(root.path()), &ws, &registry).is_err());
    assert!(copy_destination("relative", &s(root.path()), &ws, &registry).is_err());
    assert!(copy_destination(&s(root.path()), &s(root.path()), &ws, &registry).is_ok());
}

#[cfg(unix)]
#[test]
fn rejects_destination_symlink_escape_and_preserves_source_links() {
    use std::os::unix::fs::symlink;
    let src = tempfile::tempdir().unwrap();
    let dest = tempfile::tempdir().unwrap();
    let outside = tempfile::tempdir().unwrap();
    symlink(outside.path(), dest.path().join("escape")).unwrap();
    let registry = WorkspaceRegistry::default();
    registry.authorize(dest.path()).unwrap();
    assert!(copy_destination(
        &s(dest.path().join("escape")),
        &s(dest.path()),
        &WorkspaceEnv::Local,
        &registry
    )
    .is_err());

    std::fs::create_dir(src.path().join("d")).unwrap();
    symlink(".", src.path().join("d/cycle")).unwrap();
    symlink("missing", src.path().join("d/dangling")).unwrap();
    let result = copy(&[src.path().join("d")], dest.path(), true);
    assert!(result.failed.is_empty());
    assert_eq!(
        std::fs::read_link(dest.path().join("d/cycle")).unwrap(),
        Path::new(".")
    );
    assert_eq!(
        std::fs::read_link(dest.path().join("d/dangling")).unwrap(),
        Path::new("missing")
    );
}

#[cfg(unix)]
#[test]
fn does_not_follow_a_conflicting_destination_symlink() {
    let src = tempfile::tempdir().unwrap();
    let dest = tempfile::tempdir().unwrap();
    std::fs::write(src.path().join("a"), b"new").unwrap();
    std::fs::write(src.path().join("victim"), b"old").unwrap();
    std::os::unix::fs::symlink(src.path().join("victim"), dest.path().join("a")).unwrap();
    let result = copy(&[src.path().join("a")], dest.path(), true);
    assert!(result.failed.is_empty());
    assert_eq!(std::fs::read(src.path().join("victim")).unwrap(), b"old");
    assert_eq!(std::fs::read(dest.path().join("a copy")).unwrap(), b"new");
}

#[cfg(unix)]
#[test]
fn unsupported_nested_entries_leave_no_partial_directory() {
    let src = tempfile::tempdir().unwrap();
    let dest = tempfile::tempdir().unwrap();
    std::fs::create_dir(src.path().join("d")).unwrap();
    std::fs::write(src.path().join("d/a"), b"a").unwrap();
    let _socket = std::os::unix::net::UnixListener::bind(src.path().join("d/socket")).unwrap();
    let result = copy(&[src.path().join("d")], dest.path(), true);
    assert!(result.created.is_empty());
    assert_eq!(result.failed.len(), 1);
    assert_eq!(std::fs::read_dir(dest.path()).unwrap().count(), 0);
}

#[cfg(windows)]
#[test]
fn wsl_copy_preserves_host_paths_and_requires_absolute_sources() {
    fn drvfs(path: &Path) -> String {
        let host = s(std::fs::canonicalize(path).unwrap());
        format!("/mnt/{}{}", host[..1].to_ascii_lowercase(), &host[2..])
    }

    let src = tempfile::tempdir().unwrap();
    let dest = tempfile::tempdir().unwrap();
    let host = src.path().join("host.txt");
    let linux = src.path().join("workspace.txt");
    std::fs::write(&host, b"host").unwrap();
    std::fs::write(&linux, b"workspace").unwrap();
    let wsl = drvfs(dest.path());
    let registry = WorkspaceRegistry::default();
    registry.authorize(dest.path()).unwrap();
    let result = copy_batch(
        vec![s(host), "relative.txt".into(), drvfs(&linux)],
        &wsl,
        &wsl,
        &WorkspaceEnv::Wsl {
            distro: "Ubuntu".into(),
        },
        &registry,
        &FileIndexState::default(),
        true,
    )
    .unwrap();
    assert_eq!(result.failed.len(), 1);
    assert_eq!(result.failed[0].source, "relative.txt");
    assert_eq!(result.failed[0].message, "copy source must be absolute");
    assert_eq!(
        result.created,
        [format!("{wsl}/host.txt"), format!("{wsl}/workspace.txt")]
    );
    assert_eq!(
        std::fs::read(dest.path().join("host.txt")).unwrap(),
        b"host"
    );
    assert_eq!(
        std::fs::read(dest.path().join("workspace.txt")).unwrap(),
        b"workspace"
    );
}
