use super::*;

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
