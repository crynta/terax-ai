use super::*;

#[test]
fn copying_root_path_returns_dot() {
    assert_eq!(relative_path_for_copy("/a/b", "/a/b"), ".");
}

#[test]
fn copying_descendant_path_strips_root() {
    assert_eq!(relative_path_for_copy("/a/b", "/a/b/c/d"), "c/d");
}

#[test]
fn copying_sibling_with_shared_prefix_keeps_whole_path() {
    assert_eq!(relative_path_for_copy("/a/b", "/a/bc/d"), "/a/bc/d");
}

#[test]
fn copying_unrelated_path_keeps_whole_path() {
    assert_eq!(relative_path_for_copy("/a/b", "/x/y"), "/x/y");
}

#[test]
fn copying_relative_paths_does_not_shell_escape() {
    assert_eq!(
        relative_path_for_copy("/work", "/work/it's a $file.txt"),
        "it's a $file.txt"
    );
}

#[test]
fn paste_without_selection_targets_root() {
    assert_eq!(paste_target_dir(None, "/r", false), "/r");
}

#[test]
fn paste_inside_selected_folder() {
    assert_eq!(
        paste_target_dir(Some(("/r/src/lib", true)), "/r", false),
        "/r/src/lib"
    );
}

#[test]
fn paste_beside_selected_file() {
    assert_eq!(
        paste_target_dir(Some(("/r/src/a.ts", false)), "/r", false),
        "/r/src"
    );
}

#[test]
fn paste_preserves_absolute_roots() {
    for (path, parent, windows) in [
        ("C:/a.txt", "C:/", true),
        ("C:/repo/a.txt", "C:/repo", true),
        ("/a.txt", "/", false),
        ("//server/share/a.txt", "//server/share", true),
    ] {
        assert_eq!(
            paste_target_dir(Some((path, false)), parent, windows),
            parent
        );
    }
}

fn target<'a>(
    sources: &[&str],
    root: &'a str,
    hovered: Option<(&'a str, bool)>,
    inside_explorer: bool,
    windows: bool,
) -> Option<&'a str> {
    move_target(
        &sources
            .iter()
            .map(|source| source.to_string())
            .collect::<Vec<_>>(),
        root,
        hovered,
        inside_explorer,
        windows,
    )
}

#[test]
fn moves_onto_hovered_directory() {
    assert_eq!(
        target(
            &["/repo/file.ts"],
            "/repo",
            Some(("/repo/src", true)),
            true,
            false
        ),
        Some("/repo/src")
    );
}

#[test]
fn moves_to_hovered_files_parent() {
    assert_eq!(
        target(
            &["/repo/file.ts"],
            "/repo",
            Some(("/repo/src/index.ts", false)),
            true,
            false
        ),
        Some("/repo/src")
    );
}

#[test]
fn moves_beside_drive_root_file() {
    assert_eq!(
        target(
            &["C:/folder/move.txt"],
            "C:/",
            Some(("C:/target.txt", false)),
            true,
            true
        ),
        Some("C:/")
    );
    assert_eq!(
        target(
            &["C:/move.txt"],
            "C:/",
            Some(("C:/target.txt", false)),
            true,
            true
        ),
        None
    );
}

#[test]
fn moves_to_root_over_empty_explorer_space() {
    assert_eq!(
        target(&["/repo/src/file.ts"], "/repo", None, true, false),
        Some("/repo")
    );
}

#[test]
fn terminal_hover_does_not_move_into_root() {
    assert_eq!(
        target(&["/repo/src/file.ts"], "/repo", None, false, false),
        None
    );
}

#[test]
fn rejects_no_op_and_recursive_moves() {
    for (source, hovered) in [
        ("/repo/src/file.ts", "/repo/src"),
        ("/repo/src", "/repo/src/components"),
    ] {
        assert_eq!(
            target(&[source], "/repo", Some((hovered, true)), true, false),
            None
        );
    }
}

#[test]
fn moves_selection_at_mixed_depths_to_shared_target() {
    assert_eq!(
        target(
            &["/repo/file.ts", "/repo/src/index.ts"],
            "/repo",
            Some(("/repo/src/components", true)),
            true,
            false,
        ),
        Some("/repo/src/components")
    );
}

#[test]
fn rejects_batch_already_in_target() {
    assert_eq!(
        target(
            &["/repo/src/file.ts", "/repo/src/other.ts"],
            "/repo",
            Some(("/repo/src", true)),
            true,
            false,
        ),
        None
    );
}

#[test]
fn allows_batch_with_some_sources_already_in_target() {
    assert_eq!(
        target(
            &["/repo/src/file.ts", "/repo/other.ts"],
            "/repo",
            Some(("/repo/src", true)),
            true,
            false,
        ),
        Some("/repo/src")
    );
}

#[test]
fn rejects_batch_when_target_is_nested_inside_one_source() {
    assert_eq!(
        target(
            &["/repo/file.ts", "/repo/src"],
            "/repo",
            Some(("/repo/src/components", true)),
            true,
            false,
        ),
        None
    );
}

#[test]
fn plans_canonical_windows_destinations() {
    assert_eq!(
        plan_batch_move(vec![r"C:\repo\a.ts".into()], r"C:\repo\dest", true),
        [MoveItem {
            from: "C:/repo/a.ts".into(),
            to: "C:/repo/dest/a.ts".into(),
            name: "a.ts".into(),
        }]
    );
}

#[test]
fn preserves_literal_backslash_on_posix() {
    let items = plan_batch_move(
        vec!["/repo/src".into(), r"/repo/src\notes.ts".into()],
        "/repo/dest",
        false,
    );
    assert_eq!(items.len(), 2);
    assert_eq!(
        items[1],
        MoveItem {
            from: r"/repo/src\notes.ts".into(),
            to: r"/repo/dest/src\notes.ts".into(),
            name: r"src\notes.ts".into(),
        }
    );
}

#[test]
fn plans_only_sources_that_need_moving_in_selection_order() {
    let items = plan_batch_move(
        vec![
            "/repo/a.ts".into(),
            "/repo/dest/already.ts".into(),
            "/repo/b.ts".into(),
        ],
        "/repo/dest",
        false,
    );
    assert_eq!(
        items
            .iter()
            .map(|item| item.name.as_str())
            .collect::<Vec<_>>(),
        ["a.ts", "b.ts"]
    );
}

#[test]
fn copying_paths_relative_to_filesystem_roots() {
    assert_eq!(relative_path_for_copy("/", "/etc/hosts"), "etc/hosts");
    assert_eq!(relative_path_for_copy("C:/", "C:/data/file"), "data/file");
}
