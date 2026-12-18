use super::*;

fn entry(name: &str, kind: EntryKind) -> Entry {
    Entry {
        name: name.to_owned(),
        kind,
        gitignored: false,
        size: 0,
        mtime: 0,
    }
}

#[test]
fn parents_preserve_drive_roots_unc_and_posix_backslashes() {
    for (path, parent, windows) in [
        ("C:/README.md", "C:/", true),
        (r"D:\README.md", r"D:\", true),
        (r"\\?\D:\README.md", r"\\?\D:\", true),
        ("C:/repo/README.md", "C:/repo", true),
        (r"\\server\share\README.md", r"\\server\share", true),
        (r"//server/share\README.md", "//server/share", true),
        ("/README.md", "/", false),
        (r"/repo/file\name.md", "/repo", false),
        ("README.md", "C:/", true),
        (r"//repo/notes\draft.md", "//repo", false),
    ] {
        assert_eq!(parent_dir(path, windows, "C:/"), parent);
    }
    assert_eq!(basename(r"//repo/notes\draft.md", false), r"notes\draft.md");
}

#[test]
fn rename_preserves_full_basenames() {
    for (path, name, target, windows) in [
        ("C:/README.md", "EADME.md", "C:/EADME.md", true),
        (r"D:\README.md", "renamed.md", r"D:\renamed.md", true),
        (r"/repo/a\b.md", "renamed.md", "/repo/renamed.md", false),
    ] {
        assert_eq!(plan_rename(path, basename(path, windows), windows), None);
        assert_eq!(plan_rename(path, name, windows).as_deref(), Some(target));
    }
}

#[test]
fn prunes_deleted_subtrees_without_unwatching_drive_or_posix_root() {
    for root in ["/", "C:/"] {
        let mut tree = Explorer::new(root.to_owned(), Preferences::default());
        let mut delta = Entities::default();
        tree.reconcile(
            root,
            Ok(vec![
                entry("removed", EntryKind::Dir),
                entry("live", EntryKind::Dir),
            ]),
            &mut delta,
        );
        let removed = join_path(root, "removed");
        let nested = join_path(&removed, "nested");
        assert!(tree.set_expanded(&removed, true));
        tree.reconcile(
            &removed,
            Ok(vec![entry("nested", EntryKind::Dir)]),
            &mut delta,
        );
        assert!(tree.set_expanded(&nested, true));
        tree.reconcile(
            &nested,
            Ok(vec![entry("note", EntryKind::File)]),
            &mut delta,
        );
        let mut delta = Entities::default();
        tree.reconcile(root, Ok(vec![entry("live", EntryKind::Dir)]), &mut delta);
        assert_eq!(
            delta.remove,
            BTreeSet::from([removed, nested.clone(), join_path(&nested, "note")])
        );
        assert_eq!(tree.watched_dirs().collect::<Vec<_>>(), [root]);
    }
}

#[test]
fn manual_refresh_reaches_expanded_folders_after_a_missed_deletion() {
    for root in ["/repo", "C:/"] {
        let mut tree = Explorer::new(root.to_owned(), Preferences::default());
        let open = join_path(root, "open");
        let closed = join_path(root, "closed");
        let deleted = join_path(&open, "deleted");
        let mut initial = Entities::default();
        let listing = || {
            vec![
                entry("open", EntryKind::Dir),
                entry("closed", EntryKind::Dir),
            ]
        };
        tree.reconcile(root, Ok(listing()), &mut initial);
        tree.reconcile(&closed, Ok(vec![]), &mut initial);
        tree.set_expanded(&open, true);
        tree.reconcile(
            &open,
            Ok(vec![entry("deleted", EntryKind::Dir)]),
            &mut initial,
        );
        tree.set_expanded(&deleted, true);
        tree.reconcile(
            &deleted,
            Ok(vec![entry("file", EntryKind::File)]),
            &mut initial,
        );

        assert_eq!(
            tree.refresh_targets(open.clone()),
            BTreeSet::from([open.clone()])
        );
        let mut delta = Entities::default();
        let mut reads = Vec::new();
        for dir in tree.refresh_targets(root.to_owned()) {
            if tree.is_directory(&dir) {
                let entries = if dir == root { listing() } else { vec![] };
                tree.reconcile(&dir, Ok(entries), &mut delta);
                reads.push(dir);
            }
        }
        assert_eq!(reads, [root, open.as_str()]);
        assert_eq!(
            delta.remove,
            BTreeSet::from([join_path(&deleted, "file"), deleted])
        );
        assert_eq!(
            tree.watched_dirs().collect::<Vec<_>>(),
            [root, open.as_str()]
        );
    }
}

#[test]
fn preserves_natural_listing_and_filters_hidden_rows() {
    let mut tree = Explorer::new("/repo".into(), Preferences::default());
    let mut delta = Entities::default();
    tree.reconcile(
        "/repo",
        Ok(vec![
            entry("File02", EntryKind::File),
            entry("file10", EntryKind::File),
            entry("dir", EntryKind::Dir),
            entry("file2", EntryKind::File),
            entry("link", EntryKind::Symlink),
            entry(".hidden", EntryKind::Dir),
        ]),
        &mut delta,
    );
    assert_eq!(
        tree.nodes["/repo"].children.as_deref().unwrap(),
        [
            "/repo/dir",
            "/repo/link",
            "/repo/file2",
            "/repo/File02",
            "/repo/file10",
        ]
    );
    assert!(!tree.nodes.contains_key("/repo/.hidden"));
}

#[test]
fn maps_and_bubbles_git_status_with_path_aliases() {
    assert_eq!(status_code(" ", " ", false, true), GitCode::U);
    assert_eq!(status_code(" ", "U", false, false), GitCode::U);
    assert_eq!(status_code("A", "M", true, false), GitCode::M);
    assert_eq!(status_code("A", "M", false, false), GitCode::A);
    assert_eq!(status_code("R", " ", false, false), GitCode::R);
    assert_eq!(status_code("C", " ", false, false), GitCode::R);
    let statuses = build_status_map([
        ("src/a.ts", GitCode::M),
        ("b.ts", GitCode::U),
        ("src/c.ts", GitCode::D),
    ]);
    assert_eq!(statuses.get("src/a.ts"), Some(&GitCode::M));
    assert_eq!(statuses.get("b.ts"), Some(&GitCode::U));
    assert_eq!(statuses.get("src"), Some(&GitCode::M));
    for (path, roots, expected) in [
        ("/repo/src/a.ts", vec!["/repo"], Some("src/a.ts")),
        ("/repo", vec!["/repo"], Some("")),
        ("/other/a.ts", vec!["/repo"], None),
        #[cfg(windows)]
        (r"C:\repo\src\a.ts", vec!["C:/repo/"], Some("src/a.ts")),
        (
            "/tmp/proj/a.ts",
            vec!["/private/tmp/proj", "/tmp/proj"],
            Some("a.ts"),
        ),
    ] {
        assert_eq!(repo_relative_path(path, roots).as_deref(), expected);
    }
    let lookup = |path| {
        repo_relative_path(path, ["/repo"]).and_then(|relative| statuses.get(&relative).copied())
    };
    assert_eq!(lookup("/repo/src/a.ts"), Some(GitCode::M));
    assert_eq!(lookup("/repo/src/b.ts"), None);
    assert_eq!(lookup("/elsewhere/a.ts"), None);
}

#[test]
fn nested_batch_sources_are_excluded_on_each_platform() {
    let sources = ["/repo/folder/child", "/repo/folder", "/repo/folder2/a"]
        .map(str::to_owned)
        .to_vec();
    assert_eq!(
        exclude_nested_sources(sources, false),
        ["/repo/folder", "/repo/folder2/a"]
    );
    let sources = [
        r"C:\repo\folder\child",
        r"C:\repo\folder",
        "C:/repo/folder2/a",
    ]
    .map(str::to_owned)
    .to_vec();
    assert_eq!(
        exclude_nested_sources(sources, true),
        ["C:/repo/folder", "C:/repo/folder2/a"]
    );
}

#[test]
fn a_listing_change_emits_only_changed_entries_and_parent_order() {
    let mut tree = Explorer::new("/repo".into(), Preferences::default());
    tree.reconcile(
        "/repo",
        Ok(vec![
            entry("a", EntryKind::File),
            entry("b", EntryKind::File),
        ]),
        &mut Entities::default(),
    );
    let mut delta = Entities::default();
    tree.reconcile(
        "/repo",
        Ok(vec![
            entry("a", EntryKind::File),
            entry("c", EntryKind::File),
        ]),
        &mut delta,
    );
    assert_eq!(
        delta.upsert.keys().map(String::as_str).collect::<Vec<_>>(),
        ["/repo", "/repo/c"]
    );
    assert_eq!(delta.remove, BTreeSet::from(["/repo/b".into()]));
}

#[test]
fn git_deltas_only_include_loaded_rows_whose_decoration_changed() {
    let mut tree = Explorer::new(
        "/repo".into(),
        Preferences {
            git_decorations: true,
            ..Preferences::default()
        },
    );
    tree.reconcile(
        "/repo",
        Ok(vec![
            entry("a", EntryKind::File),
            entry("b", EntryKind::File),
        ]),
        &mut Entities::default(),
    );
    let mut delta = Entities::default();
    tree.set_git(
        BTreeMap::from([
            ("/repo/a".into(), GitCode::M),
            ("/repo/unloaded".into(), GitCode::A),
        ]),
        &mut delta,
    );
    assert_eq!(
        delta.upsert.keys().map(String::as_str).collect::<Vec<_>>(),
        ["/repo/a"]
    );
    tree.set_git(BTreeMap::new(), &mut delta);
    assert_eq!(
        delta.upsert["/repo/a"]["gitStatus"],
        serde_json::Value::Null
    );
}

#[test]
fn metadata_only_edits_do_not_change_the_tree_snapshot() {
    let mut tree = Explorer::new("/repo".into(), Preferences::default());
    let mut file = entry("file", EntryKind::File);
    file.size = 10;
    file.mtime = 20;
    let mut initial = Entities::default();
    tree.reconcile("/repo", Ok(vec![file.clone()]), &mut initial);
    let stored = &initial.upsert["/repo/file"]["entry"];
    assert_eq!(stored["size"], 10);
    assert_eq!(stored["mtime"], 20);

    file.size = 21;
    file.mtime = 42;
    let mut delta = Entities::default();
    tree.reconcile("/repo", Ok(vec![file]), &mut delta);
    assert!(delta.upsert.is_empty() && delta.remove.is_empty());
}

#[cfg(unix)]
#[test]
fn git_status_keeps_unix_backslashes_distinct_from_separators() {
    let statuses = build_status_map([(r"src\a.ts", GitCode::A), ("src/a.ts", GitCode::M)]);
    let literal = repo_relative_path(r"/repo/src\a.ts", ["/repo"]).unwrap();
    assert_eq!(statuses.get(&literal), Some(&GitCode::A));
    assert_eq!(statuses.get("src/a.ts"), Some(&GitCode::M));
    assert_eq!(statuses.get("src"), Some(&GitCode::M));
}
