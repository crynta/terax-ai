use super::*;

fn root_for(path: &Path) -> Root {
    let canonical = path.canonicalize().unwrap();
    let display = to_canon(&canonical);
    Root::new(
        "1".into(),
        "test".into(),
        display.clone(),
        canonical,
        WorkspaceEnv::Local,
        Explorer::new(display, Preferences::default()),
    )
}

#[test]
fn nested_create_updates_actual_parent_and_deepest_existing_ancestor() {
    let temp = tempfile::tempdir().unwrap();
    std::fs::create_dir(temp.path().join("build")).unwrap();
    let root = root_for(temp.path());
    let existing = model::join_path(&root.display, "build");
    let nested = model::join_path(&existing, "intermediate");
    let leaf = model::join_path(&nested, "created");
    assert_eq!(
        create_ancestor(&root, &root.parent(&leaf)).unwrap(),
        existing
    );
    create_dir(&resolve_path(&leaf, &root.workspace)).unwrap();
    assert_eq!(create_ancestor(&root, &root.parent(&leaf)).unwrap(), nested);
}

#[test]
fn trash_prunes_a_real_directory_child() {
    let temp = tempfile::tempdir().unwrap();
    std::fs::create_dir(temp.path().join("dir")).unwrap();
    std::fs::write(temp.path().join("dir/file"), "file").unwrap();
    let root = root_for(temp.path());
    let dir = model::join_path(&root.display, "dir");
    let file = model::join_path(&dir, "file");
    assert_eq!(plan_trash(&root, vec![dir.clone(), file]), [dir]);
}

#[cfg(unix)]
#[test]
fn trash_keeps_a_directory_symlink_child_and_orders_it_before_the_link() {
    let temp = tempfile::tempdir().unwrap();
    std::fs::create_dir(temp.path().join("target")).unwrap();
    std::fs::write(temp.path().join("target/file"), "file").unwrap();
    std::os::unix::fs::symlink("target", temp.path().join("alias")).unwrap();
    let root = root_for(temp.path());
    let alias = model::join_path(&root.display, "alias");
    let file = model::join_path(&alias, "file");
    assert_eq!(
        plan_trash(&root, vec![alias.clone(), file.clone()]),
        [file, alias]
    );
}
