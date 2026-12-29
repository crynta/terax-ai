use super::*;

const NOW: f64 = 10.0;

fn create(ws: &mut Workspace, name: &str) -> SpaceId {
    ws.apply(
        WorkspaceCommand::CreateSpace {
            name: name.to_owned(),
            root: None,
            env: WorkspaceEnv::Local,
        },
        NOW,
    )
    .unwrap();
    ws.active_id().unwrap().to_owned()
}

fn open(ws: &mut Workspace, space_id: &str, tab: OpenTab, activate: bool) -> TabId {
    ws.apply(
        WorkspaceCommand::OpenTab {
            space_id: space_id.to_owned(),
            tab,
            activate,
        },
        NOW,
    )
    .unwrap()
    .unwrap()
}

fn independent(ws: &mut Workspace, space: &str) -> TabId {
    let command = WorkspaceCommand::OpenWorkspace {
        space_id: space.into(),
        cwd: Some("/repo".into()),
    };
    assert_eq!(ws.affected_spaces(&command), [space]);
    ws.apply(command, NOW).unwrap().unwrap()
}

fn editor(path: &str, pin: bool) -> OpenTab {
    OpenTab::Editor {
        path: path.to_owned(),
        pin,
    }
}

fn markdown(path: &str) -> OpenTab {
    OpenTab::Markdown {
        path: path.to_owned(),
    }
}

fn git_diff(path: &str, pin: bool) -> OpenTab {
    OpenTab::GitDiff {
        path: path.to_owned(),
        repo_root: "/repo".to_owned(),
        mode: GitDiffMode::Worktree,
        original_path: None,
        title: None,
        pin,
    }
}

fn history(repo_root: &str, branch: Option<&str>) -> OpenTab {
    OpenTab::GitHistory {
        repo_root: repo_root.to_owned(),
        branch: branch.map(str::to_owned),
    }
}

fn tab(ws: &Workspace, tab_id: TabId) -> &Tab {
    let (space, index) = ws.tab_location(tab_id).unwrap();
    &ws.spaces[space].tabs[index]
}

fn apply(ws: &mut Workspace, command: WorkspaceCommand) {
    ws.apply(command, NOW).unwrap();
}

fn ids(ws: &Workspace, space_id: &str) -> Vec<TabId> {
    ws.space_view(space_id)
        .unwrap()
        .tabs
        .iter()
        .map(|tab| tab.id)
        .collect()
}

#[test]
fn editor_open_returns_id_and_reuses_only_within_requested_space() {
    let mut ws = Workspace::new();
    let a = create(&mut ws, "A");
    let b = create(&mut ws, "B");
    let one = open(&mut ws, &a, editor("/work/a.txt", true), false);
    assert_eq!(ws.active_id(), Some(b.as_str()));
    assert_eq!(tab(&ws, one).title, "a.txt");
    assert_eq!(one, open(&mut ws, &a, editor("/work/a.txt", true), false));
    assert_eq!(one, open(&mut ws, &a, editor("/work/a.txt", false), false));
    let two = open(&mut ws, &b, editor("/work/a.txt", true), true);
    assert_ne!(one, two);
    assert_eq!(ws.space_view(&b).unwrap().active_tab_id, Some(two));
}

#[test]
fn editor_opens_share_a_drive_path_across_preview_and_pinned_requests() {
    let mut ws = Workspace::new();
    let a = create(&mut ws, "A");
    let b = create(&mut ws, "B");
    let original = r"D:\project\src\Other.ts";
    let alias = "d:/project/src/Other.ts";
    let preview = open(&mut ws, &a, editor(original, false), true);
    assert_eq!(preview, open(&mut ws, &a, editor(alias, true), true));
    assert!(!tab(&ws, preview).is_preview());
    assert!(matches!(&tab(&ws, preview).kind, TabKind::Editor { path, .. } if path == original));
    let pinned = open(&mut ws, &b, editor(alias, true), true);
    assert_ne!(preview, pinned);
    assert_eq!(pinned, open(&mut ws, &b, editor(original, false), true));
    for path in [
        "d:/project/src/other.ts",
        "d:project/src/Other.ts",
        "E:/project/src/Other.ts",
    ] {
        assert_ne!(pinned, open(&mut ws, &b, editor(path, true), false));
    }
}

#[test]
fn editor_opens_prefer_an_exact_restored_buffer_and_leave_wsl_paths_alone() {
    let mut ws = Workspace::new();
    let a = create(&mut ws, "A");
    let index = ws.space_index(&a).unwrap();
    ws.spaces[index].meta.env = WorkspaceEnv::Wsl {
        distro: "Debian".into(),
    };
    let first = open(&mut ws, &a, editor(r"D:\src\a.rs", true), false);
    let second = open(&mut ws, &a, editor("d:/src/a.rs", true), false);
    assert_ne!(first, second);
    ws.spaces[index].meta.env = WorkspaceEnv::Local;
    assert_eq!(second, open(&mut ws, &a, editor("d:/src/a.rs", true), true));
    assert_eq!(first, open(&mut ws, &a, editor("D:/src/a.rs", false), true));
    let unix = open(&mut ws, &a, editor(r"/src/a\b.rs", true), false);
    assert_ne!(unix, open(&mut ws, &a, editor("/src/a/b.rs", true), true));
}

#[test]
fn preview_slot_is_replaced_in_place_and_promoted_only_in_its_space() {
    let mut ws = Workspace::new();
    let a = create(&mut ws, "A");
    let b = create(&mut ws, "B");
    let one = open(&mut ws, &a, editor("/work/one.txt", false), true);
    let other = open(&mut ws, &b, editor("/work/one.txt", false), false);
    assert_eq!(one, open(&mut ws, &a, editor("/work/one.txt", false), true));
    let two = open(&mut ws, &a, editor("/work/two.txt", false), false);
    assert_ne!(one, two);
    assert_eq!(ids(&ws, &a).len(), 2);
    assert!(ws.tab_location(one).is_err());
    assert_eq!(ws.space_view(&a).unwrap().active_tab_id, Some(two));
    assert_eq!(two, open(&mut ws, &a, editor("/work/two.txt", true), true));
    assert!(!tab(&ws, two).is_preview());
    assert!(tab(&ws, other).is_preview());
}

#[test]
fn markdown_and_editor_compose_in_a_launch_batch_and_markdown_normalizes_separators() {
    let mut ws = Workspace::new();
    let a = create(&mut ws, "A");
    let b = create(&mut ws, "B");
    let rendered = open(&mut ws, &a, markdown(r"C:\docs\Readme.md"), false);
    let raw = open(&mut ws, &a, editor("C:/docs/Readme.md", true), true);
    assert_ne!(rendered, raw);
    assert_eq!(ids(&ws, &a)[1..], [rendered, raw]);
    assert_eq!(
        rendered,
        open(&mut ws, &a, markdown("C:/docs/Readme.md"), false)
    );
    assert_ne!(
        rendered,
        open(&mut ws, &b, markdown("C:/docs/Readme.md"), true)
    );
    assert!(matches!(tab(&ws, rendered).kind, TabKind::Markdown { .. }));
}

#[test]
fn git_diff_preview_is_independent_and_pinning_reuses_the_id() {
    let mut ws = Workspace::new();
    let a = create(&mut ws, "A");
    let b = create(&mut ws, "B");
    let old = open(&mut ws, &a, git_diff("/repo/one", false), false);
    let other = open(&mut ws, &b, git_diff("/repo/one", false), false);
    let newest = open(&mut ws, &a, git_diff("/repo/two", false), false);
    assert!(ws.tab_location(old).is_err());
    assert_eq!(ids(&ws, &a)[1..], [newest]);
    assert_eq!(ids(&ws, &b)[1..], [other]);
    assert_eq!(newest, open(&mut ws, &a, git_diff("/repo/two", true), true));
    assert_eq!(
        newest,
        open(&mut ws, &a, git_diff("/repo/two", false), true)
    );
    assert!(!tab(&ws, newest).is_preview());
    let next = open(&mut ws, &a, git_diff("/repo/three", false), false);
    assert_eq!(ids(&ws, &a)[1..], [newest, next]);
    let modified = OpenTab::GitDiff {
        path: "/repo/two".to_owned(),
        repo_root: "/repo".to_owned(),
        mode: GitDiffMode::Worktree,
        original_path: Some("/repo/renamed".to_owned()),
        title: Some("Update two".to_owned()),
        pin: false,
    };
    assert_eq!(newest, open(&mut ws, &a, modified, false));
    assert!(
        matches!(&tab(&ws, newest).kind, TabKind::GitDiff { original_path: Some(path), preview: false, .. } if path == "/repo/renamed")
    );
    assert_eq!(tab(&ws, newest).title, "Update two");
}

#[test]
fn history_dedupes_by_space_and_repository_and_updates_title() {
    let mut ws = Workspace::new();
    let a = create(&mut ws, "A");
    let b = create(&mut ws, "B");
    let one = open(&mut ws, &a, history("/repo", Some("main")), true);
    assert_eq!(tab(&ws, one).title, "History · main");
    assert_eq!(open(&mut ws, &a, history("/repo", None), true), one);
    assert_eq!(tab(&ws, one).title, "Git History");
    assert_ne!(open(&mut ws, &a, history("/another", None), true), one);
    assert_ne!(open(&mut ws, &b, history("/repo", None), true), one);
}

#[test]
fn scoped_index_and_left_first_neighbor_exclude_other_spaces() {
    let mut ws = Workspace::new();
    let a = create(&mut ws, "A");
    let b = create(&mut ws, "B");
    let first = ids(&ws, &b)[0];
    let second = open(&mut ws, &b, editor("/repo/two", true), false);
    let space = ws.space_for_tab(first).unwrap();
    assert_eq!(space.tab_at_index(0).unwrap().id, first);
    assert_eq!(space.tab_at_index(1).unwrap().id, second);
    assert!(space.tab_at_index(2).is_none());
    assert_eq!(space.neighbor_tab(0), Some(second));
    assert_eq!(space.neighbor_tab(1), Some(first));
    let only = ids(&ws, &a)[0];
    assert_eq!(ws.space_for_tab(only).unwrap().neighbor_tab(0), None);
    assert!(ws.space_for_tab(u32::MAX).is_none());
    apply(&mut ws, WorkspaceCommand::FocusTab { tab_id: second });
    let third = independent(&mut ws, &b);
    apply(
        &mut ws,
        WorkspaceCommand::FocusTabByIndex {
            space_id: b.clone(),
            index: 0,
        },
    );
    assert_eq!(ws.space_view(&b).unwrap().active_tab_id, Some(second));
    apply(
        &mut ws,
        WorkspaceCommand::FocusTabByIndex {
            space_id: b.clone(),
            index: 1,
        },
    );
    assert_eq!(ws.space_view(&b).unwrap().active_tab_id, Some(third));
    apply(
        &mut ws,
        WorkspaceCommand::FocusTabByIndex {
            space_id: a.clone(),
            index: 0,
        },
    );
    assert_eq!(ws.space_view(&a).unwrap().active_tab_id, Some(only));
    assert_eq!(
        ws.apply(
            WorkspaceCommand::FocusTabByIndex {
                space_id: b,
                index: 2
            },
            NOW
        ),
        Err(WorkspaceError::UnknownTab)
    );
}

#[test]
fn gap_ordering_preserves_adjacent_noops_and_other_spaces() {
    let mut ws = Workspace::new();
    let a = create(&mut ws, "A");
    let b = create(&mut ws, "B");
    let first = ids(&ws, &a)[0];
    let second = open(&mut ws, &a, editor("/repo/two", true), false);
    let third = open(&mut ws, &a, editor("/repo/three", true), false);
    let b_order = ids(&ws, &b);

    let base = ws.clone();
    for (id, gap, expected) in [
        (first, 2, [second, first, third]),
        (third, 1, [first, third, second]),
        (first, 3, [second, third, first]),
        (first, 0, [first, second, third]),
        (first, 1, [first, second, third]),
        (first, i32::MAX, [second, third, first]),
        (third, -6, [third, first, second]),
    ] {
        let mut ws = base.clone();
        apply(
            &mut ws,
            WorkspaceCommand::ReorderTabByGap { tab_id: id, gap },
        );
        assert_eq!(ids(&ws, &a), expected);
        assert_eq!(ids(&ws, &b), b_order);
    }
    assert_eq!(
        ws.apply(
            WorkspaceCommand::ReorderTabByGap {
                tab_id: u32::MAX,
                gap: 1
            },
            NOW
        ),
        Err(WorkspaceError::UnknownTab)
    );
    assert_eq!(ws, base);
}

#[test]
fn moving_selected_tab_uses_left_neighbor_and_follows_when_space_becomes_empty() {
    let mut ws = Workspace::new();
    let a = create(&mut ws, "A");
    let first_a = ids(&ws, &a)[0];
    let b = create(&mut ws, "B");
    let first_b = ids(&ws, &b)[0];
    let moved = open(&mut ws, &b, editor("/repo/file", true), true);

    apply(
        &mut ws,
        WorkspaceCommand::PlaceTab {
            tab_id: moved,
            target_tab_id: first_a,
            edge: TabEdge::Before,
        },
    );
    assert_eq!(ids(&ws, &a), [moved, first_a]);
    assert_eq!(ws.active_id(), Some(b.as_str()));
    assert_eq!(ws.space_view(&b).unwrap().active_tab_id, Some(first_b));
    assert_eq!(ws.space_view(&b).unwrap().tab_mru, [first_b]);

    apply(
        &mut ws,
        WorkspaceCommand::MoveTab {
            tab_id: first_b,
            target_space_id: a.clone(),
        },
    );
    assert_eq!(ids(&ws, &a), [moved, first_a, first_b]);
    assert_eq!(ws.active_id(), Some(a.as_str()));
    assert_eq!(ws.space_view(&a).unwrap().active_tab_id, Some(first_b));
    assert!(ws.space_view(&b).unwrap().active_tab_id.is_none());
    assert!(ws.spaces[ws.space_index(&b).unwrap()]
        .tab_at_index(0)
        .is_none());
}

#[test]
fn space_commands_and_mru_follow_ordered_spaces_and_live_tab_ids() {
    let mut ws = Workspace::new();
    let a = create(&mut ws, "A");
    let first = ids(&ws, &a)[0];
    let second = open(&mut ws, &a, editor("/repo/two", true), true);
    let third = open(&mut ws, &a, editor("/repo/three", true), false);
    apply(&mut ws, WorkspaceCommand::FocusTab { tab_id: first });
    assert_eq!(ws.space_view(&a).unwrap().tab_mru, [first, second, third]);

    let b = create(&mut ws, "B");
    let c = create(&mut ws, "C");
    apply(
        &mut ws,
        WorkspaceCommand::ReorderSpaces {
            ordered_ids: vec![a.clone(), c.clone()],
        },
    );
    apply(&mut ws, WorkspaceCommand::CycleSpace { step: Step::Next });
    assert_eq!(ws.active_id(), Some(b.as_str()));
    apply(&mut ws, WorkspaceCommand::CycleSpace { step: Step::Next });
    assert_eq!(ws.active_id(), Some(a.as_str()));
    apply(
        &mut ws,
        WorkspaceCommand::CycleSpace {
            step: Step::Previous,
        },
    );
    assert_eq!(ws.view().space_mru, [b.clone(), a, c]);
    apply(
        &mut ws,
        WorkspaceCommand::RenameSpace {
            space_id: b.clone(),
            name: "Renamed".to_owned(),
        },
    );
    apply(
        &mut ws,
        WorkspaceCommand::SetSpaceColor {
            space_id: b.clone(),
            color: Some(7),
        },
    );
    let meta = &ws.spaces[ws.space_index(&b).unwrap()].meta;
    assert_eq!(meta.name, "Renamed");
    assert_eq!(meta.color, Some(7));
    assert_eq!(meta.env, WorkspaceEnv::Local);
}

#[test]
fn retarget_updates_only_path_tabs_preserving_dirty_and_raw_language() {
    let mut ws = Workspace::new();
    let a = create(&mut ws, "A");
    let b = create(&mut ws, "B");
    let raw = open(&mut ws, &a, editor(r"C:\repo\docs\one.md", false), true);
    let md = open(&mut ws, &b, markdown("C:/repo/docs/two.md"), false);
    let adjacent = open(
        &mut ws,
        &a,
        editor("C:/repo/docs-other/three.md", true),
        false,
    );
    let other_case = open(&mut ws, &a, editor("c:/repo/Docs/four.md", true), false);
    let other_drive = open(&mut ws, &a, editor("D:/repo/docs/five.md", true), false);
    apply(
        &mut ws,
        WorkspaceCommand::SetOverrideLanguage {
            tab_id: raw,
            language: Some("text".to_owned()),
        },
    );
    apply(
        &mut ws,
        WorkspaceCommand::SetEditorDirty {
            tab_id: raw,
            dirty: true,
        },
    );
    apply(
        &mut ws,
        WorkspaceCommand::SetMarkdownView {
            tab_id: raw,
            rendered: true,
        },
    );
    let other_environment = WorkspaceCommand::RetargetPath {
        env: WorkspaceEnv::Wsl {
            distro: "Ubuntu".to_owned(),
        },
        from: "C:/repo/docs".to_owned(),
        to: "C:/repo/elsewhere".to_owned(),
    };
    assert!(ws.affected_spaces(&other_environment).is_empty());
    apply(&mut ws, other_environment);
    let rename = WorkspaceCommand::RetargetPath {
        env: WorkspaceEnv::Local,
        from: "c:/repo/docs".to_owned(),
        to: r"C:\repo\manual".to_owned(),
    };
    assert_eq!(ws.affected_spaces(&rename), [a, b]);
    apply(&mut ws, rename);
    assert!(
        matches!(&tab(&ws, raw).kind, TabKind::Editor { path, dirty: true, preview: false, override_language: Some(language) } if path == "C:/repo/manual/one.md" && language == "text")
    );
    assert!(
        matches!(&tab(&ws, md).kind, TabKind::Markdown { path, .. } if path == "C:/repo/manual/two.md")
    );
    assert!(
        matches!(&tab(&ws, adjacent).kind, TabKind::Editor { path, .. } if path == "C:/repo/docs-other/three.md")
    );
    assert!(
        matches!(&tab(&ws, other_case).kind, TabKind::Editor { path, .. } if path == "c:/repo/Docs/four.md")
    );
    assert!(
        matches!(&tab(&ws, other_drive).kind, TabKind::Editor { path, .. } if path == "D:/repo/docs/five.md")
    );
    apply(
        &mut ws,
        WorkspaceCommand::SetEditorDirty {
            tab_id: raw,
            dirty: false,
        },
    );
    apply(
        &mut ws,
        WorkspaceCommand::SetMarkdownView {
            tab_id: raw,
            rendered: true,
        },
    );
    assert!(
        matches!(&tab(&ws, raw).kind, TabKind::Markdown { override_language: Some(language), .. } if language == "text")
    );
    apply(
        &mut ws,
        WorkspaceCommand::SetMarkdownView {
            tab_id: raw,
            rendered: false,
        },
    );
    assert!(
        matches!(&tab(&ws, raw).kind, TabKind::Editor { override_language: Some(language), .. } if language == "text")
    );
}

#[test]
fn preview_rename_and_terminal_titles_follow_explicit_commands() {
    let mut ws = Workspace::new();
    let space = create(&mut ws, "A");
    let terminal = open(
        &mut ws,
        &space,
        OpenTab::Terminal {
            cwd: Some("/workspace/project".to_owned()),
            blocks: false,
            private: false,
        },
        false,
    );
    assert!(tab(&ws, terminal).cold);
    apply(&mut ws, WorkspaceCommand::FocusTab { tab_id: terminal });
    assert!(!tab(&ws, terminal).cold);
    apply(
        &mut ws,
        WorkspaceCommand::RenameTab {
            tab_id: terminal,
            title: "My Shell".to_owned(),
        },
    );
    assert_eq!(tab(&ws, terminal).title, "My Shell");
    apply(
        &mut ws,
        WorkspaceCommand::RenameTab {
            tab_id: terminal,
            title: String::new(),
        },
    );
    assert_eq!(tab(&ws, terminal).title, "project");

    let tab_id = open(
        &mut ws,
        &space,
        OpenTab::Preview {
            url: "http://localhost:8080/docs".to_owned(),
        },
        true,
    );
    assert_eq!(tab(&ws, tab_id).title, "localhost:8080");
    apply(
        &mut ws,
        WorkspaceCommand::SetPreviewUrl {
            tab_id,
            url: String::new(),
        },
    );
    assert_eq!(tab(&ws, tab_id).title, "preview");
}

#[test]
fn commands_reject_invalid_targets_without_touching_live_state() {
    let mut ws = Workspace::new();
    let space = create(&mut ws, "A");
    let terminal = ids(&ws, &space)[0];
    let before = ws.clone();
    for command in [
        WorkspaceCommand::ReorderSpaces {
            ordered_ids: vec![space.clone(), space.clone()],
        },
        WorkspaceCommand::SetSpaceColor {
            space_id: space.clone(),
            color: Some(8),
        },
    ] {
        assert_eq!(ws.apply(command, NOW), Err(WorkspaceError::InvalidValue));
    }
    assert_eq!(
        ws.apply(
            WorkspaceCommand::SetEditorDirty {
                tab_id: terminal,
                dirty: true
            },
            NOW
        ),
        Err(WorkspaceError::WrongTabKind)
    );
    assert_eq!(
        ws.apply(
            WorkspaceCommand::SwitchSpace {
                space_id: "missing".to_owned()
            },
            NOW
        ),
        Err(WorkspaceError::UnknownSpace)
    );
    assert_eq!(ws, before);
}

#[test]
fn ai_diff_and_commit_file_dedupe_across_spaces() {
    let mut ws = Workspace::new();
    let a = create(&mut ws, "A");
    let b = create(&mut ws, "B");
    let ai = OpenTab::AiDiff {
        path: "/repo/one".to_owned(),
        original_content: "original".to_owned(),
        proposed_content: "proposed".to_owned(),
        approval_id: "approval".to_owned(),
        is_new_file: false,
    };
    let id = open(&mut ws, &a, ai.clone(), true);
    assert_eq!(open(&mut ws, &b, ai, true), id);
    assert_eq!(ws.active_id(), Some(a.as_str()));
    apply(
        &mut ws,
        WorkspaceCommand::SetAiDiffStatus {
            approval_id: "approval".to_owned(),
            status: AiDiffStatus::Approved,
        },
    );
    assert!(matches!(
        tab(&ws, id).kind,
        TabKind::AiDiff {
            status: AiDiffStatus::Approved,
            ..
        }
    ));

    let commit = |subject: &str, original_path: Option<&str>| OpenTab::GitCommitFile {
        path: "/repo/one".to_owned(),
        repo_root: "/repo".to_owned(),
        sha: "abcdef123".to_owned(),
        short_sha: "abcdef".to_owned(),
        subject: subject.to_owned(),
        original_path: original_path.map(str::to_owned),
    };
    let id = open(&mut ws, &b, commit("previous", None), true);
    assert_eq!(
        open(&mut ws, &a, commit("updated", Some("/repo/two")), true),
        id
    );
    assert_eq!(ws.active_id(), Some(b.as_str()));
    assert_eq!(tab(&ws, id).title, "one @ abcdef");
    assert!(
        matches!(&tab(&ws, id).kind, TabKind::GitCommitFile { subject, original_path: Some(path), .. } if subject == "updated" && path == "/repo/two")
    );
}

#[test]
fn terminal_labels_follow_cwd_until_renamed() {
    let mut ws = Workspace::new();
    let space = create(&mut ws, "A");
    let id = ids(&ws, &space)[0];
    assert_eq!(tab(&ws, id).label(), "shell");
    let TabKind::Terminal(terminal) = &tab(&ws, id).kind else {
        panic!("terminal")
    };
    let leaf_id = terminal.active_leaf_id;

    let cwd = |ws: &mut Workspace, cwd: &str| {
        ws.apply_pane(
            id,
            pane::PaneAction::SetCwd {
                leaf_id,
                cwd: cwd.to_owned(),
            },
        )
        .unwrap();
    };
    cwd(&mut ws, "/Users/me/projects/terax-ai");
    assert_eq!(tab(&ws, id).label(), "terax-ai");
    cwd(&mut ws, r"C:\Users\me\project");
    assert_eq!(tab(&ws, id).label(), "project");
    apply(
        &mut ws,
        WorkspaceCommand::RenameTab {
            tab_id: id,
            title: " Server ".to_owned(),
        },
    );
    cwd(&mut ws, "/Users/me/b/c");
    assert_eq!(tab(&ws, id).label(), "Server");
}

#[test]
fn agent_groups_allocate_unique_ids_and_have_one_valid_active_leaf() {
    let mut ws = Workspace::new();
    let space = create(&mut ws, "A");
    let mut used = HashSet::new();
    for instances in 1..=4 {
        let id = open(
            &mut ws,
            &space,
            OpenTab::AgentGroup {
                cwd: Some("/repo".to_owned()),
                title: "Agents".to_owned(),
                instances,
            },
            true,
        );
        let TabKind::Terminal(terminal) = &tab(&ws, id).kind else {
            panic!("terminal")
        };
        let leaves = terminal.tree.leaf_ids();
        assert_eq!(leaves.len(), usize::from(instances));
        assert_eq!(terminal.active_leaf_id, leaves[0]);
        assert!(used.insert(id));
        assert!(leaves.into_iter().all(|leaf| used.insert(leaf)));
        assert_eq!(ws.space_view(&space).unwrap().active_tab_id, Some(id));
    }
    let before = ws.clone();
    let invalid = WorkspaceCommand::OpenTab {
        space_id: space,
        tab: OpenTab::AgentGroup {
            cwd: None,
            title: "Invalid".to_owned(),
            instances: 5,
        },
        activate: true,
    };
    assert_eq!(ws.apply(invalid, NOW), Err(WorkspaceError::InvalidValue));
    assert_eq!(ws, before);
}

#[test]
fn workspace_command_and_terminal_view_round_trip_wire_shapes() {
    let mut ws = Workspace::new();
    let space = create(&mut ws, "A");
    let command = serde_json::json!({
        "kind": "openTab", "spaceId": space, "activate": true,
        "tab": { "kind": "gitDiff", "path": "/repo/file", "repoRoot": "/repo", "mode": "+", "pin": true }
    });
    let command: WorkspaceCommand = serde_json::from_value(command).unwrap();
    apply(&mut ws, command);
    let view = serde_json::to_value(ws.space_view(&space).unwrap()).unwrap();
    assert_eq!(view["tabs"][0]["kind"], "terminal");
    assert_eq!(view["tabs"][0]["tree"]["kind"], "leaf");
    assert_eq!(
        view["tabs"][0]["activeLeafId"],
        view["tabs"][0]["tree"]["id"]
    );
    assert_eq!(view["tabs"][1]["kind"], "git-diff");
    assert_eq!(view["tabs"][1]["repoRoot"], "/repo");
    assert_eq!(view["activeTabId"], view["tabs"][1]["id"]);
}

#[test]
fn bare_move_preserves_combined_strip_position_after_creation_and_drag() {
    let mut ws = Workspace::new();
    let a = create(&mut ws, "A");
    let older = ids(&ws, &a)[0];
    let b = create(&mut ws, "B");
    let first = ids(&ws, &b)[0];
    let later = open(&mut ws, &a, editor("/a/later", true), false);
    let last = open(&mut ws, &b, editor("/b/last", true), true);

    apply(
        &mut ws,
        WorkspaceCommand::MoveTab {
            tab_id: older,
            target_space_id: b.clone(),
        },
    );
    assert_eq!(ids(&ws, &b), [older, first, last]);
    apply(
        &mut ws,
        WorkspaceCommand::PlaceTab {
            tab_id: later,
            target_tab_id: last,
            edge: TabEdge::After,
        },
    );
    assert_eq!(ids(&ws, &b), [older, first, last, later]);
    apply(
        &mut ws,
        WorkspaceCommand::MoveTab {
            tab_id: later,
            target_space_id: a.clone(),
        },
    );
    apply(
        &mut ws,
        WorkspaceCommand::MoveTab {
            tab_id: later,
            target_space_id: b.clone(),
        },
    );
    assert_eq!(ids(&ws, &b), [older, first, last, later]);

    apply(
        &mut ws,
        WorkspaceCommand::ReorderTabByGap {
            tab_id: later,
            gap: 0,
        },
    );
    apply(
        &mut ws,
        WorkspaceCommand::MoveTab {
            tab_id: later,
            target_space_id: a.clone(),
        },
    );
    apply(
        &mut ws,
        WorkspaceCommand::MoveTab {
            tab_id: later,
            target_space_id: b.clone(),
        },
    );
    assert_eq!(ids(&ws, &b), [later, older, first, last]);
}

#[test]
fn ordinary_switch_uses_last_tab_but_explicit_jump_keeps_target() {
    let mut ws = Workspace::new();
    let a = create(&mut ws, "A");
    let first = ids(&ws, &a)[0];
    let last = independent(&mut ws, &a);
    let b = create(&mut ws, "B");

    apply(&mut ws, WorkspaceCommand::FocusTab { tab_id: first });
    assert_eq!(ws.active_id(), Some(a.as_str()));
    assert_eq!(ws.space_view(&a).unwrap().active_tab_id, Some(first));
    apply(
        &mut ws,
        WorkspaceCommand::SwitchSpace {
            space_id: a.clone(),
        },
    );
    assert_eq!(ws.space_view(&a).unwrap().active_tab_id, Some(first));
    apply(&mut ws, WorkspaceCommand::SwitchSpace { space_id: b });
    apply(
        &mut ws,
        WorkspaceCommand::SwitchSpace {
            space_id: a.clone(),
        },
    );
    assert_eq!(ws.space_view(&a).unwrap().active_tab_id, Some(last));
    assert_eq!(ws.space_view(&a).unwrap().tab_mru, [last, first]);
}

#[test]
fn switching_environment_before_save_preserves_the_selected_workspace() {
    use persistence::{boot_workspace, load_workspace, save_workspace, BootOptions};

    let mut ws = Workspace::new();
    let local = create(&mut ws, "Local");
    let project = independent(&mut ws, &local);
    assert_eq!(ws.space_view(&local).unwrap().active_tab_id, Some(project));
    ws.switch_environment(
        &local,
        WorkspaceEnv::Wsl {
            distro: "Ubuntu".into(),
        },
        "/distro".into(),
        NOW,
    )
    .unwrap();
    let wsl = ws.active_id().unwrap().to_owned();
    let mut restored = load_workspace(&save_workspace(&ws).unwrap()).unwrap();
    boot_workspace(&mut restored, BootOptions::default()).unwrap();
    restored
        .switch_environment(&wsl, WorkspaceEnv::Local, "/local".into(), NOW)
        .unwrap();
    let view = restored.space_view(&local).unwrap();
    assert_eq!(view.active_tab_id, Some(view.tabs[1].id));
}

#[test]
fn switching_environment_preserves_tabs_and_warm_terminals() {
    let mut ws = Workspace::new();
    let a = create(&mut ws, "A");
    let saved = ids(&ws, &a)[0];
    let dirty = open(&mut ws, &a, editor("/a/dirty", true), false);
    let b = create(&mut ws, "B");
    let previous = ids(&ws, &b)[0];
    let cold = open(
        &mut ws,
        &a,
        OpenTab::Terminal {
            cwd: None,
            blocks: false,
            private: false,
        },
        false,
    );
    let note = open(&mut ws, &b, editor("/project/notes", true), true);
    independent(&mut ws, &b);
    apply(&mut ws, WorkspaceCommand::FocusTab { tab_id: note });
    let env = WorkspaceEnv::Wsl {
        distro: "Ubuntu".to_owned(),
    };
    let home = "/distro";
    apply(
        &mut ws,
        WorkspaceCommand::SetEditorDirty {
            tab_id: dirty,
            dirty: true,
        },
    );
    let before = ws.clone();
    assert_eq!(
        ws.switch_environment(&b, env.clone(), home.to_owned(), NOW),
        Err(WorkspaceError::DirtyEditors)
    );
    assert_eq!(
        ws.switch_environment(&a, env.clone(), home.to_owned(), NOW),
        Err(WorkspaceError::InvalidValue)
    );
    assert_eq!(
        ws.switch_environment("missing", env.clone(), home.to_owned(), NOW),
        Err(WorkspaceError::UnknownSpace)
    );
    assert_eq!(ws, before);
    apply(
        &mut ws,
        WorkspaceCommand::SetEditorDirty {
            tab_id: dirty,
            dirty: false,
        },
    );

    let local = ws.spaces.clone();
    assert!(ws
        .switch_environment(&b, env.clone(), home.to_owned(), NOW)
        .unwrap()
        .is_empty());
    assert_eq!(ws.spaces[..2], local);
    assert_eq!(ids(&ws, &a), [saved, dirty, cold]);
    assert!(!tab(&ws, previous).cold && !tab(&ws, saved).cold && tab(&ws, cold).cold);
    let wsl = ws.active_id().unwrap().to_owned();
    let view = ws.space_view(&wsl).unwrap();
    assert_eq!(view.tabs.len(), 1);
    assert_eq!(view.active_tab_id, Some(view.tabs[0].id));
    assert!(
        matches!(&view.tabs[0].kind, TabKind::Terminal(terminal) if terminal.cwd.as_deref() == Some(home))
    );
    let space = &ws.spaces[ws.space_index(&wsl).unwrap()];
    assert_eq!(space.meta.env, env);
    assert_eq!(space.meta.root.as_deref(), Some(home));
    let before = ws.clone();
    assert!(ws
        .switch_environment(&wsl, env.clone(), home.to_owned(), NOW)
        .unwrap()
        .is_empty());
    assert_eq!(ws, before);

    assert!(ws
        .switch_environment(&wsl, WorkspaceEnv::Local, "/local".into(), NOW)
        .unwrap()
        .is_empty());
    assert_eq!(ws.active_id(), Some(b.as_str()));
    assert_eq!(ws.space_view(&b).unwrap().active_tab_id, Some(note));
    assert_eq!(ws.spaces, before.spaces);
    ws.switch_environment(&b, env, home.to_owned(), NOW)
        .unwrap();
    assert_eq!(ws, before);
}

#[test]
fn switching_environment_reuses_the_matching_distro_after_restart() {
    use persistence::{load_workspace, save_workspace};

    let mut ws = Workspace::new();
    let local = create(&mut ws, "Local");
    let distro = |name: &str| WorkspaceEnv::Wsl {
        distro: name.into(),
    };
    ws.switch_environment(&local, distro("Ubuntu"), "/one".into(), NOW)
        .unwrap();
    let first = ws.active_id().unwrap().to_owned();
    open(&mut ws, &first, editor("/one/file", true), true);
    ws.switch_environment(&first, distro("Debian"), "/two".into(), NOW)
        .unwrap();
    let second = ws.active_id().unwrap().to_owned();
    let mut restored = load_workspace(&save_workspace(&ws).unwrap()).unwrap();
    assert!(restored
        .switch_environment(&second, distro("ubuntu"), "/one".into(), NOW)
        .unwrap()
        .is_empty());
    assert_eq!(restored.active_id(), Some(first.as_str()));
    assert!(!restored
        .environment_change_needed(&first, &distro("UBUNTU"))
        .unwrap());
    assert_eq!(restored.spaces.len(), 3);
    let view = restored.space_view(&first).unwrap();
    let active = tab(&restored, view.active_tab_id.unwrap());
    assert!(!active.cold);
    assert!(matches!(&active.kind, TabKind::Editor {path, ..} if path == "/one/file"));
}

#[test]
fn switching_environment_opens_a_terminal_in_an_empty_restored_space() {
    check_empty_restored_space(None, "/local");
    check_empty_restored_space(Some("D:/Project"), "D:/Project");
}

fn check_empty_restored_space(root: Option<&str>, expected: &str) {
    use persistence::{load_workspace, save_workspace};

    let mut ws = Workspace::new();
    let local = create(&mut ws, "Local");
    ws.switch_environment(
        &local,
        WorkspaceEnv::Wsl {
            distro: "Ubuntu".into(),
        },
        "/distro".into(),
        NOW,
    )
    .unwrap();
    let wsl = ws.active_id().unwrap().to_owned();
    let mut disk: serde_json::Value =
        serde_json::from_slice(&save_workspace(&ws).unwrap()).unwrap();
    disk["spaces"][0]["root"] = serde_json::json!(root);
    disk[format!("state:{local}")]["tabs"] = serde_json::json!([]);
    let mut restored = load_workspace(&serde_json::to_vec(&disk).unwrap()).unwrap();
    assert!(restored
        .switch_environment(&wsl, WorkspaceEnv::Local, "/local".into(), NOW)
        .unwrap()
        .is_empty());
    assert_eq!(restored.active_id(), Some(local.as_str()));
    assert_eq!(restored.spaces.len(), 2);
    let view = restored.space_view(&local).unwrap();
    assert_eq!(view.tabs.len(), 1);
    let current = tab(&restored, view.active_tab_id.unwrap());
    assert!(!current.cold);
    assert!(matches!(&current.kind, TabKind::Terminal(t) if t.cwd.as_deref() == Some(expected)));
}

#[test]
fn moving_a_live_terminal_across_environments_preserves_workspace_state() {
    let mut ws = Workspace::new();
    let ubuntu = create(&mut ws, "Ubuntu");
    let terminal = ids(&ws, &ubuntu)[0];
    let debian = create(&mut ws, "Debian");
    let anchor = ids(&ws, &debian)[0];
    ws.spaces[0].meta.env = WorkspaceEnv::Wsl {
        distro: "Ubuntu".into(),
    };
    ws.spaces[1].meta.env = WorkspaceEnv::Wsl {
        distro: "Debian".into(),
    };
    let original = ws.clone();
    for command in [
        WorkspaceCommand::MoveTab {
            tab_id: terminal,
            target_space_id: debian,
        },
        WorkspaceCommand::PlaceTab {
            tab_id: terminal,
            target_tab_id: anchor,
            edge: TabEdge::After,
        },
    ] {
        assert_eq!(ws.apply(command, NOW), Err(WorkspaceError::InvalidValue));
        assert_eq!(ws, original);
    }
}

#[test]
fn warm_editor_follows_its_space_and_cannot_move_a_dirty_buffer_to_another_environment() {
    let mut ws = Workspace::new();
    let a = create(&mut ws, "A");
    let b = create(&mut ws, "B");
    let id = open(&mut ws, &a, editor("/same/path", true), true);
    let cold = open(&mut ws, &b, editor("/cold", true), false);
    ws.tab_mut(cold).unwrap().cold = true; // Restored editor before first focus.
    assert!(ws
        .view()
        .open_editors
        .iter()
        .all(|entry| entry.tab.id != cold));
    apply(
        &mut ws,
        WorkspaceCommand::SetEditorDirty {
            tab_id: id,
            dirty: true,
        },
    );
    apply(
        &mut ws,
        WorkspaceCommand::SwitchSpace {
            space_id: b.clone(),
        },
    );
    assert!(tab(&ws, cold).cold);
    apply(&mut ws, WorkspaceCommand::FocusTab { tab_id: cold });
    let editors = ws.view().open_editors;
    assert_eq!(editors.len(), 2);
    assert_eq!(editors[0].space_id, a);
    assert_eq!(editors[0].tab.id, id);
    ws.spaces
        .iter_mut()
        .find(|space| space.meta.id == b)
        .unwrap()
        .meta
        .env = WorkspaceEnv::Wsl {
        distro: "Debian".into(),
    };
    assert_eq!(
        ws.apply(
            WorkspaceCommand::MoveTab {
                tab_id: id,
                target_space_id: b
            },
            NOW
        ),
        Err(WorkspaceError::InvalidValue)
    );
    assert_eq!(ws.view().open_editors[0].space_id, a);
}

#[test]
fn independent_workspaces_share_a_directory_but_not_previews_or_selection() {
    let mut ws = Workspace::new();
    let space = create(&mut ws, "A");
    let a = independent(&mut ws, &space);
    let first = open(&mut ws, &space, editor("/first", false), true);
    let b = independent(&mut ws, &space);
    let second = open(&mut ws, &space, editor("/second", false), true);
    let replacement = open(&mut ws, &space, editor("/third", false), true);
    assert!(matches!(
        tab(&ws, b).kind,
        TabKind::Terminal(TerminalTab {
            blocks: false,
            private: false,
            ..
        })
    ));
    assert!(ws.tab_location(second).is_err());
    assert_eq!(open(&mut ws, &space, editor("/first", true), true), first);
    apply(
        &mut ws,
        WorkspaceCommand::SetEditorDirty {
            tab_id: first,
            dirty: true,
        },
    );
    let pinned = open(&mut ws, &space, editor("/another", false), false);
    let view = ws.space_view(&space).unwrap();
    assert_eq!(view.active_tab_id, Some(first));
    assert_eq!(view.tab_mru[0], first);
    assert!(matches!(
        tab(&ws, first).kind,
        TabKind::Editor { dirty: true, .. }
    ));
    assert_eq!(
        serde_json::to_value(view).unwrap()["tabGroups"],
        serde_json::json!([
            {"tabs":[a,first,pinned], "activeTabId":first},
            {"tabs":[b,replacement], "activeTabId":replacement}
        ])
    );
}

#[test]
fn dragging_a_workspace_or_a_member_preserves_focus_identity_and_mru() {
    let mut ws = Workspace::new();
    let space = create(&mut ws, "A");
    let a = ids(&ws, &space)[0];
    let child = open(&mut ws, &space, editor("/first", true), true);
    let b = independent(&mut ws, &space);
    let other = open(&mut ws, &space, markdown("/readme.md"), true);
    let solo = independent(&mut ws, &space);
    let base = ws.clone();
    for gap in [0, 1, -3] {
        apply(
            &mut ws,
            WorkspaceCommand::ReorderWorkspaceByGap { tab_id: child, gap },
        );
        assert_eq!(ws, base);
    }
    let drag = WorkspaceCommand::ReorderWorkspaceByGap {
        tab_id: child,
        gap: 2,
    };
    assert_eq!(ws.affected_spaces(&drag), std::slice::from_ref(&space));
    apply(&mut ws, drag);
    assert_eq!(ids(&ws, &space), [b, other, a, child, solo]);
    apply(
        &mut ws,
        WorkspaceCommand::ReorderTabByGap {
            tab_id: a,
            gap: i32::MAX,
        },
    );
    assert_eq!(ids(&ws, &space), [b, other, child, a, solo]);
    apply(
        &mut ws,
        WorkspaceCommand::ReorderWorkspaceByGap {
            tab_id: solo,
            gap: 0,
        },
    );
    let view = ws.space_view(&space).unwrap();
    assert_eq!(ids(&ws, &space), [solo, b, other, child, a]);
    assert_eq!(view.tab_groups[0].tabs, [b, other]);
    assert_eq!(view.tab_groups[1].tabs, [child, a]);
    assert_eq!(view.active_tab_id, Some(solo));
    assert_eq!(view.tab_mru, base.space_view(&space).unwrap().tab_mru);
    for id in ids(&ws, &space) {
        assert_eq!(tab(&ws, id), tab(&base, id));
    }
}

#[test]
fn local_drag_and_move_preserve_interleaved_workspace_positions() {
    let mut ws = Workspace::new();
    let a = create(&mut ws, "A");
    let first = ids(&ws, &a)[0];
    let child = open(&mut ws, &a, editor("/first", true), true);
    let b = create(&mut ws, "B");
    let moved = ids(&ws, &b)[0];
    apply(
        &mut ws,
        WorkspaceCommand::PlaceTab {
            tab_id: moved,
            target_tab_id: child,
            edge: TabEdge::Before,
        },
    );
    assert_eq!(ids(&ws, &a), [first, moved, child]);
    apply(
        &mut ws,
        WorkspaceCommand::ReorderTabByGap {
            tab_id: first,
            gap: 3,
        },
    );
    assert_eq!(ids(&ws, &a), [child, moved, first]);
    apply(&mut ws, WorkspaceCommand::FocusTab { tab_id: first });
    apply(
        &mut ws,
        WorkspaceCommand::MoveTab {
            tab_id: first,
            target_space_id: b.clone(),
        },
    );
    assert_eq!(ws.space_view(&a).unwrap().active_tab_id, Some(child));
    for space in [&a, &b] {
        assert!(serde_json::to_value(ws.space_view(space).unwrap())
            .unwrap()
            .get("tabGroups")
            .is_none());
    }
}

#[test]
fn private_and_transient_tabs_never_add_positions_to_saved_groups() {
    use persistence::{load_workspace, save_workspace};
    let mut ws = Workspace::new();
    let space = create(&mut ws, "A");
    let private = open(
        &mut ws,
        &space,
        OpenTab::Terminal {
            cwd: Some("/private".into()),
            private: true,
            blocks: false,
        },
        true,
    );
    let a = open(&mut ws, &space, markdown("/readme.md"), true);
    open(&mut ws, &space, history("/transient", None), true);
    let b = open(&mut ws, &space, editor("/doc", true), true);
    apply(&mut ws, WorkspaceCommand::FocusTab { tab_id: a });
    independent(&mut ws, &space);
    open(
        &mut ws,
        &space,
        OpenTab::Preview {
            url: "http://localhost".into(),
        },
        true,
    );
    let bytes = save_workspace(&ws).unwrap();
    let disk: serde_json::Value = serde_json::from_slice(&bytes).unwrap();
    assert_eq!(
        disk[format!("state:{space}")]["tabGroups"],
        serde_json::json!([
            {"tabIndexes":[1,2],"activeTabIndex":1},
            {"tabIndexes":[3,4],"activeTabIndex":4}
        ])
    );
    assert!(!disk.to_string().contains("/private"));
    assert!(!disk.to_string().contains("/transient"));
    assert!(ws.space_for_tab(private).unwrap().group(private).is_none());
    let restored = load_workspace(&bytes).unwrap();
    let view = restored.space_view(&space).unwrap();
    assert_eq!(view.tabs.len(), 5);
    assert_eq!(view.tab_groups[0].tabs, [view.tabs[1].id, view.tabs[2].id]);
    assert_eq!(view.tab_groups[0].active_tab_id, view.tabs[1].id);
    assert_eq!(view.tab_groups[1].active_tab_id, view.tabs[4].id);
    assert_eq!(view.tabs[2].title, tab(&ws, b).title);
    assert_eq!(save_workspace(&restored).unwrap(), bytes);
}

#[test]
fn switching_spaces_before_the_first_save_preserves_the_local_selection() {
    use persistence::{load_workspace, save_workspace};
    let mut ws = Workspace::new();
    let space = create(&mut ws, "A");
    let child = open(&mut ws, &space, editor("/latest", true), true);
    create(&mut ws, "B");
    let restored = load_workspace(&save_workspace(&ws).unwrap()).unwrap();
    let view = restored.space_view(&space).unwrap();
    assert_eq!(view.tab_groups[0].active_tab_id, view.tabs[1].id);
    assert_eq!(view.tabs[1].kind, tab(&ws, child).kind);
}

#[test]
fn returning_to_a_space_keeps_the_last_workspaces_selected_shell() {
    let mut ws = Workspace::new();
    let a = create(&mut ws, "A");
    let shell = independent(&mut ws, &a);
    let file = open(&mut ws, &a, editor("/repo/last", true), true);
    apply(&mut ws, WorkspaceCommand::FocusTab { tab_id: shell });
    let b = create(&mut ws, "B");
    apply(
        &mut ws,
        WorkspaceCommand::SwitchSpace {
            space_id: a.clone(),
        },
    );
    let view = ws.space_view(&a).unwrap();
    assert_eq!(view.active_tab_id, Some(shell));
    assert_eq!(view.tab_groups[0].active_tab_id, shell);
    assert_eq!(&view.tab_mru[..2], &[shell, file]);

    let moved = independent(&mut ws, &a);
    apply(
        &mut ws,
        WorkspaceCommand::MoveTab {
            tab_id: moved,
            target_space_id: b,
        },
    );
    assert_eq!(ws.space_view(&a).unwrap().active_tab_id, Some(shell));
}

#[test]
fn returning_to_interleaved_tabs_uses_the_last_visible_workspace() {
    let mut ws = Workspace::new();
    let a = create(&mut ws, "A");
    let child = open(&mut ws, &a, editor("/repo/child", true), true);
    let b = create(&mut ws, "B");
    let moved = ids(&ws, &b)[0];
    independent(&mut ws, &b);
    apply(
        &mut ws,
        WorkspaceCommand::PlaceTab {
            tab_id: moved,
            target_tab_id: child,
            edge: TabEdge::Before,
        },
    );
    apply(
        &mut ws,
        WorkspaceCommand::SwitchSpace {
            space_id: a.clone(),
        },
    );
    assert_eq!(ws.space_view(&a).unwrap().active_tab_id, Some(moved));
    let solo = independent(&mut ws, &a);
    apply(
        &mut ws,
        WorkspaceCommand::MoveTab {
            tab_id: solo,
            target_space_id: b,
        },
    );
    assert_eq!(ws.space_view(&a).unwrap().active_tab_id, Some(moved));
}

#[test]
fn placing_a_member_across_workspaces_detaches_only_the_dragged_tab() {
    let mut ws = Workspace::new();
    let space = create(&mut ws, "A");
    let a = ids(&ws, &space)[0];
    let child = open(&mut ws, &space, editor("/a", true), true);
    let b = independent(&mut ws, &space);
    apply(
        &mut ws,
        WorkspaceCommand::PlaceTab {
            tab_id: child,
            target_tab_id: b,
            edge: TabEdge::After,
        },
    );
    assert_eq!(ids(&ws, &space), [a, b, child]);
    assert!(ws.space_view(&space).unwrap().tab_groups.is_empty());

    let other = open(&mut ws, &space, editor("/b", true), true);
    apply(
        &mut ws,
        WorkspaceCommand::PlaceTab {
            tab_id: other,
            target_tab_id: b,
            edge: TabEdge::Before,
        },
    );
    assert_eq!(ids(&ws, &space), [a, other, b, child]);
    assert_eq!(
        ws.space_view(&space).unwrap().tab_groups[0].tabs,
        [other, b]
    );

    apply(&mut ws, WorkspaceCommand::FocusTab { tab_id: a });
    let local = open(&mut ws, &space, editor("/other", true), true);
    let private = open(
        &mut ws,
        &space,
        OpenTab::Terminal {
            cwd: None,
            blocks: false,
            private: true,
        },
        true,
    );
    apply(
        &mut ws,
        WorkspaceCommand::PlaceTab {
            tab_id: local,
            target_tab_id: b,
            edge: TabEdge::Before,
        },
    );
    apply(
        &mut ws,
        WorkspaceCommand::PlaceTab {
            tab_id: b,
            target_tab_id: private,
            edge: TabEdge::After,
        },
    );
    assert_eq!(ids(&ws, &space), [a, other, local, child, private, b]);
    assert_eq!(ws.space_view(&space).unwrap().active_tab_id, Some(private));
    assert!(ws.space_view(&space).unwrap().tab_groups.is_empty());
}

#[test]
fn split_card_keeps_previews_and_close_plans_local() {
    use close::{ClosePolicy, CloseTarget};
    let mut ws = Workspace::new();
    let space = create(&mut ws, "A");
    let shell = ids(&ws, &space)[0];
    let left = open(&mut ws, &space, editor("/left", false), true);
    let command = serde_json::from_value(serde_json::json!({
        "kind":"splitCard", "tabId":left, "direction":"row", "cwd":"/repo"
    }))
    .unwrap();
    let right = ws.apply(command, NOW).unwrap().unwrap();
    let old = open(&mut ws, &space, editor("/old", false), true);
    let replacement = open(&mut ws, &space, editor("/replacement", false), true);
    assert!(ws.tab_location(old).is_err());
    assert_eq!(ids(&ws, &space), [shell, left, right, replacement]);
    let view = serde_json::to_value(ws.space_view(&space).unwrap()).unwrap();
    let children = &view["tabGroups"][0]["layout"]["children"];
    assert_eq!(
        children[0],
        serde_json::json!({"kind":"card","tabs":[shell,left],"activeTabId":left})
    );
    assert_eq!(
        children[1],
        serde_json::json!({"kind":"card","tabs":[right,replacement],"activeTabId":replacement})
    );
    let policy = ClosePolicy {
        confirm_running_terminal: false,
    };
    let plan = ws
        .close_plan(CloseTarget::OtherTabs { anchor_id: right }, policy, |_| {
            false
        })
        .unwrap();
    assert_eq!(plan.close_tab_ids, [replacement]);
    let transfer = serde_json::from_value(serde_json::json!({
        "kind":"moveToCard","tabId":replacement,"targetTabId":left,"targetTabs":[shell,left]
    }))
    .unwrap();
    apply(&mut ws, transfer);
    let outcome = ws.apply_close(plan, policy, |_| false).unwrap();
    assert!(outcome.dispose_leaf_ids.is_empty());
    assert_eq!(
        ws.space_view(&space).unwrap().active_tab_id,
        Some(replacement)
    );
    assert!(ws.tab_location(replacement).is_ok());
}

fn split(ws: &mut Workspace, tab_id: TabId, direction: pane::SplitDir) -> TabId {
    ws.apply(
        WorkspaceCommand::SplitCard {
            tab_id,
            direction,
            cwd: None,
        },
        NOW,
    )
    .unwrap()
    .unwrap()
}

#[test]
fn card_actions_validate_visible_targets_and_preserve_local_focus() {
    use pane::{PaneDirection, SplitDir};
    let mut ws = Workspace::new();
    let space = create(&mut ws, "A");
    let a = ids(&ws, &space)[0];
    let b = split(&mut ws, a, SplitDir::Row);
    let c = split(&mut ws, b, SplitDir::Col);
    let d = split(&mut ws, c, SplitDir::Col);
    let new_tab = ws
        .apply(
            WorkspaceCommand::OpenInCard {
                tab_id: a,
                tab: editor("/a", true),
            },
            NOW,
        )
        .unwrap()
        .unwrap();
    let group = ws.spaces[0].group(a).unwrap();
    assert_eq!(group.members(a), [a, new_tab]);
    assert_eq!(group.layout.as_ref().unwrap().visible(), [new_tab, b, c, d]);
    let WorkspaceLayout::Split { id, .. } = group.layout.as_ref().unwrap() else {
        panic!("split")
    };
    let split_id = *id;
    let before = ws.clone();
    for command in [
        WorkspaceCommand::OpenInCard {
            tab_id: a,
            tab: editor("/hidden", false),
        },
        WorkspaceCommand::OpenInCard {
            tab_id: b,
            tab: editor("", false),
        },
        WorkspaceCommand::SplitCard {
            tab_id: b,
            direction: SplitDir::Row,
            cwd: None,
        },
        WorkspaceCommand::ResizeCards {
            tab_id: b,
            split_id,
            ratios: vec![0.0, 1.0],
        },
        WorkspaceCommand::MoveToCard {
            tab_id: c,
            target_tab_id: a,
            target_tabs: members(&ws, a),
            edge: None,
        },
    ] {
        assert_eq!(ws.apply(command, NOW), Err(WorkspaceError::InvalidValue));
        assert_eq!(ws, before);
    }
    apply(
        &mut ws,
        WorkspaceCommand::ResizeCards {
            tab_id: b,
            split_id,
            ratios: vec![1.0, 3.0],
        },
    );
    apply(
        &mut ws,
        WorkspaceCommand::ReorderTabByGap {
            tab_id: a,
            gap: i32::MAX,
        },
    );
    assert_eq!(ids(&ws, &space), [new_tab, a, b, c, d]);
    apply(
        &mut ws,
        WorkspaceCommand::SwapCard {
            tab_id: b,
            direction: PaneDirection::Down,
            bounds: None,
        },
    );
    let layout = ws.spaces[0].group(a).unwrap().layout.as_ref().unwrap();
    assert_eq!(layout.visible(), [new_tab, c, b, d]);
    assert!(matches!(layout,WorkspaceLayout::Split {ratios,..} if ratios == &[0.25,0.75]));
    apply(
        &mut ws,
        WorkspaceCommand::CycleCard {
            tab_id: new_tab,
            forward: true,
        },
    );
    assert_eq!(ws.spaces[0].active_tab_id, Some(c));
    let bytes = persistence::save_workspace(&ws).unwrap();
    let mut restored = persistence::load_workspace(&bytes).unwrap();
    persistence::boot_workspace(&mut restored, Default::default()).unwrap();
    assert_eq!(persistence::save_workspace(&restored).unwrap(), bytes);
    assert_eq!(
        restored.spaces[0]
            .tabs
            .iter()
            .map(|tab| tab.cold)
            .collect::<Vec<_>>(),
        [false, true, false, false, false]
    );

    let other = independent(&mut ws, &space);
    let before = ws.clone();
    assert_eq!(
        ws.apply(
            WorkspaceCommand::OpenInCard {
                tab_id: b,
                tab: editor("/wrong", true)
            },
            NOW
        ),
        Err(WorkspaceError::InvalidValue)
    );
    assert_eq!(
        ws.apply(
            WorkspaceCommand::MoveToCard {
                tab_id: b,
                target_tab_id: other,
                target_tabs: vec![other],
                edge: None
            },
            NOW
        ),
        Err(WorkspaceError::InvalidValue)
    );
    assert_eq!(ws, before);
}

fn members(ws: &Workspace, tab_id: TabId) -> Vec<TabId> {
    let space = ws.spaces.iter().find_map(|space| space.group(tab_id));
    space.map_or_else(Vec::new, |group| group.members(tab_id).to_vec())
}

#[test]
fn a_drop_aimed_at_a_card_that_changed_since_is_refused() {
    use pane::PaneDirection::*;
    let mut ws = Workspace::new();
    let space = create(&mut ws, "A");
    let a = ids(&ws, &space)[0];
    let b = open(&mut ws, &space, editor("/b", true), true);
    let c = open(&mut ws, &space, editor("/c", true), true);
    let seen = members(&ws, c);
    assert_eq!(seen, [a, b, c]);
    drop_at(&mut ws, c, c, Right).unwrap();

    // The person still saw one card with three tabs when dropping the second one.
    let before = ws.clone();
    let stale = WorkspaceCommand::MoveToCard {
        tab_id: b,
        target_tab_id: c,
        target_tabs: seen,
        edge: Some(Left),
    };
    assert_eq!(ws.apply(stale, NOW), Err(WorkspaceError::LayoutChanged));
    assert_eq!(ws, before);
    drop_at(&mut ws, b, c, Left).unwrap();
}

fn drop_at(
    ws: &mut Workspace,
    tab_id: TabId,
    target_tab_id: TabId,
    edge: pane::PaneDirection,
) -> Result<Option<TabId>, WorkspaceError> {
    let target_tabs = members(ws, target_tab_id);
    ws.apply(
        WorkspaceCommand::MoveToCard {
            tab_id,
            target_tab_id,
            target_tabs,
            edge: Some(edge),
        },
        NOW,
    )
}

#[test]
fn dropping_a_tab_at_an_edge_splits_there_without_opening_or_closing_anything() {
    use pane::{PaneDirection::*, SplitDir};
    let mut ws = Workspace::new();
    let space = create(&mut ws, "A");
    let a = ids(&ws, &space)[0];
    assert_eq!(
        drop_at(&mut ws, a, a, Right),
        Err(WorkspaceError::InvalidValue)
    );
    let b = open(&mut ws, &space, editor("/b", true), true);
    let c = open(&mut ws, &space, editor("/c", true), true);
    let kinds: Vec<_> = [a, b, c].map(|id| tab(&ws, id).kind.clone()).into();

    // The selected tab leaves its own card and the previous one takes over.
    drop_at(&mut ws, c, c, Left).unwrap();
    let group = ws.spaces[0].group(a).unwrap();
    assert_eq!(group.layout.as_ref().unwrap().visible(), [c, b]);
    assert_eq!(group.members(a), [a, b]);
    assert_eq!(ids(&ws, &space), [c, a, b]);
    assert_eq!(ws.spaces[0].active_tab_id, Some(c));

    let WorkspaceLayout::Split { id, .. } = group.layout.as_ref().unwrap() else {
        panic!("split")
    };
    let split_id = *id;
    apply(
        &mut ws,
        WorkspaceCommand::ResizeCards {
            tab_id: b,
            split_id,
            ratios: vec![0.6, 0.4],
        },
    );
    // A third column takes half of its target and nothing from the other card.
    drop_at(&mut ws, a, b, Right).unwrap();
    let layout = ws.spaces[0].group(a).unwrap().layout.as_ref().unwrap();
    assert_eq!(layout.visible(), [c, b, a]);
    assert!(matches!(layout, WorkspaceLayout::Split { ratios, .. } if ratios == &[0.6, 0.2, 0.2]));

    // Moving the only tab of a card removes that card.
    drop_at(&mut ws, c, a, Down).unwrap();
    let layout = ws.spaces[0].group(a).unwrap().layout.as_ref().unwrap();
    assert_eq!(layout.visible(), [b, a, c]);
    let WorkspaceLayout::Split { children, .. } = layout else {
        panic!("split")
    };
    assert!(matches!(
        &children[1],
        WorkspaceLayout::Split {
            dir: SplitDir::Col,
            ..
        }
    ));
    for (id, kind) in [a, b, c].into_iter().zip(kinds) {
        assert_eq!(tab(&ws, id).kind, kind);
    }
    let bytes = persistence::save_workspace(&ws).unwrap();
    let mut restored = persistence::load_workspace(&bytes).unwrap();
    persistence::boot_workspace(&mut restored, Default::default()).unwrap();
    assert_eq!(persistence::save_workspace(&restored).unwrap(), bytes);
}

#[test]
fn edge_drops_keep_the_four_pane_limit_and_change_nothing_when_refused() {
    use pane::{PaneDirection::*, SplitDir};
    let mut ws = Workspace::new();
    let space = create(&mut ws, "A");
    let a = ids(&ws, &space)[0];
    let extra = open(&mut ws, &space, editor("/extra", true), true);
    let b = split(&mut ws, extra, SplitDir::Row);
    let c = split(&mut ws, b, SplitDir::Col);
    let d = split(&mut ws, c, SplitDir::Row);
    let before = ws.clone();
    use WorkspaceError::{InvalidValue, LayoutChanged};
    for (tab_id, target, edge, refused) in [
        (a, d, Down, LayoutChanged),
        (a, extra, Left, LayoutChanged),
        (d, d, Up, InvalidValue),
        (d, a, Up, InvalidValue),
    ] {
        assert_eq!(drop_at(&mut ws, tab_id, target, edge), Err(refused));
        assert_eq!(ws, before);
    }
    // Rearranging four cards frees a place before it takes one.
    drop_at(&mut ws, d, extra, Up).unwrap();
    let group = ws.spaces[0].group(a).unwrap();
    assert_eq!(group.layout.as_ref().unwrap().visible(), [d, extra, b, c]);
}

#[test]
fn managed_groups_respect_the_visible_pane_budget_even_after_tab_switches() {
    use pane::{PaneAction, SplitDir};
    let mut ws = Workspace::new();
    let space = create(&mut ws, "A");
    let a = ids(&ws, &space)[0];
    let b = split(&mut ws, a, SplitDir::Row);
    let agents = |instances| OpenTab::AgentGroup {
        cwd: None,
        title: "Agents".into(),
        instances,
    };
    let three = open(&mut ws, &space, agents(3), true);
    assert_eq!(ws.spaces[0].group(a).unwrap().members(b), [b, three]);
    apply(&mut ws, WorkspaceCommand::FocusTab { tab_id: b });
    assert_eq!(
        ws.apply(
            WorkspaceCommand::SplitCard {
                tab_id: b,
                direction: SplitDir::Row,
                cwd: None
            },
            NOW
        ),
        Err(WorkspaceError::InvalidValue)
    );
    assert_eq!(
        ws.apply_pane(
            a,
            PaneAction::Split {
                direction: SplitDir::Row
            }
        ),
        Err(WorkspaceError::InvalidValue)
    );
    let four = open(&mut ws, &space, agents(4), true);
    assert!(ws.spaces[0].group(four).is_none());
    assert_eq!(ws.spaces[0].active_tab_id, Some(four));
    apply(&mut ws, WorkspaceCommand::FocusTab { tab_id: three });
    assert_eq!(ws.spaces[0].group(three).unwrap().active_tab_id, three);
    let private = open(
        &mut ws,
        &space,
        OpenTab::Terminal {
            cwd: None,
            private: true,
            blocks: false,
        },
        true,
    );
    assert_eq!(
        ws.apply(
            WorkspaceCommand::SplitCard {
                tab_id: private,
                direction: SplitDir::Row,
                cwd: None
            },
            NOW
        ),
        Err(WorkspaceError::InvalidValue)
    );
    assert!(ws.spaces[0].group(private).is_none());
}

#[test]
fn closing_a_neighbor_warms_its_replacement_and_collapses_only_the_empty_card() {
    use close::{ClosePolicy, CloseTarget};
    let mut ws = Workspace::new();
    let space = create(&mut ws, "A");
    let left = ids(&ws, &space)[0];
    let right = split(&mut ws, left, pane::SplitDir::Row);
    let replacement = open(
        &mut ws,
        &space,
        OpenTab::Terminal {
            cwd: None,
            private: false,
            blocks: false,
        },
        false,
    );
    assert!(tab(&ws, replacement).cold);
    apply(&mut ws, WorkspaceCommand::FocusTab { tab_id: left });
    let policy = ClosePolicy {
        confirm_running_terminal: false,
    };
    for id in [right, replacement] {
        let TabKind::Terminal(terminal) = &tab(&ws, id).kind else {
            panic!("terminal")
        };
        let leaves = terminal.tree.leaf_ids();
        let plan = ws
            .close_plan(CloseTarget::Tab { tab_id: id }, policy, |_| false)
            .unwrap();
        let outcome = ws.apply_close(plan, policy, |_| false).unwrap();
        assert_eq!(outcome.dispose_leaf_ids, leaves);
        assert_eq!(ws.spaces[0].active_tab_id, Some(left));
        if id == right {
            assert!(!tab(&ws, replacement).cold);
            assert_eq!(
                ws.spaces[0]
                    .group(left)
                    .unwrap()
                    .layout
                    .as_ref()
                    .unwrap()
                    .visible(),
                [left, replacement]
            );
        }
    }
    assert!(ws.spaces[0].group(left).is_none());
    assert_eq!(ids(&ws, &space), [left]);
}

#[test]
fn nested_agent_divider_and_flat_hidden_agent_tabs_survive_restart() {
    use pane::{PaneAction, SplitDir};
    for (with_cards, hidden) in [(true, false), (true, true), (false, true), (false, false)] {
        let mut ws = Workspace::new();
        let space = create(&mut ws, "A");
        let left = ids(&ws, &space)[0];
        let anchor = if with_cards {
            split(&mut ws, left, SplitDir::Col)
        } else {
            left
        };
        let agents = ws
            .apply(
                WorkspaceCommand::OpenInCard {
                    tab_id: anchor,
                    tab: OpenTab::AgentGroup {
                        cwd: Some("/work".into()),
                        title: "Agents".into(),
                        instances: 2,
                    },
                },
                NOW,
            )
            .unwrap()
            .unwrap();
        let TabKind::Terminal(terminal) = &tab(&ws, agents).kind else {
            panic!("terminal")
        };
        let PaneNode::Split { id: split_id, .. } = terminal.tree else {
            panic!("split")
        };
        ws.apply_pane(
            agents,
            PaneAction::Resize {
                split_id,
                ratios: vec![0.25, 0.75],
            },
        )
        .unwrap();
        ws.apply_pane(agents, PaneAction::Cycle { forward: true })
            .unwrap();
        if hidden {
            apply(&mut ws, WorkspaceCommand::FocusTab { tab_id: anchor });
        }
        let bytes = persistence::save_workspace(&ws).unwrap();
        let mut restored = persistence::load_workspace(&bytes).unwrap();
        persistence::boot_workspace(&mut restored, Default::default()).unwrap();
        let view = restored.space_view(&space).unwrap();
        assert_eq!(view.tabs.len(), if with_cards { 3 } else { 2 });
        assert_eq!(view.tab_groups[0].layout.is_some(), with_cards);
        assert_eq!(
            view.tabs.iter().filter(|tab| !tab.cold).count(),
            if with_cards { 2 } else { 1 }
        );
        let agents = view.tabs.last().unwrap();
        assert_eq!(agents.cold, hidden);
        let TabKind::Terminal(terminal) = &agents.kind else {
            panic!("terminal")
        };
        assert_eq!(terminal.active_leaf_id, terminal.tree.leaf_ids()[1]);
        assert!(
            matches!(&terminal.tree,PaneNode::Split {dir:SplitDir::Row,ratios,..} if ratios == &[0.25,0.75])
        );
        assert_eq!(persistence::save_workspace(&restored).unwrap(), bytes);
    }
}

#[test]
fn cycling_cards_visits_each_visible_agent_leaf_in_both_directions() {
    let mut ws = Workspace::new();
    let space = create(&mut ws, "A");
    let a = open(
        &mut ws,
        &space,
        OpenTab::AgentGroup {
            cwd: Some("/first".into()),
            title: "Agents".into(),
            instances: 2,
        },
        true,
    );
    let b = split(&mut ws, a, pane::SplitDir::Row);
    let TabKind::Terminal(agents) = &tab(&ws, a).kind else {
        panic!("agents")
    };
    let leaves = agents.tree.leaf_ids();
    ws.apply_pane(
        a,
        pane::PaneAction::SetCwd {
            leaf_id: leaves[1],
            cwd: "/second".into(),
        },
    )
    .unwrap();
    let file = open(&mut ws, &space, editor("/doc", true), true);
    for neighbor in [b, file] {
        apply(&mut ws, WorkspaceCommand::FocusTab { tab_id: neighbor });
        for (forward, expected) in [
            (true, Some(0)),
            (true, Some(1)),
            (true, None),
            (true, Some(0)),
            (false, None),
            (false, Some(1)),
            (false, Some(0)),
            (false, None),
        ] {
            let tab_id = ws.spaces[0].active_tab_id.unwrap();
            apply(&mut ws, WorkspaceCommand::CycleCard { tab_id, forward });
            if let Some(i) = expected {
                assert_eq!(ws.spaces[0].active_tab_id, Some(a));
                let TabKind::Terminal(agents) = &tab(&ws, a).kind else {
                    panic!("agents")
                };
                assert_eq!(agents.active_leaf_id, leaves[i]);
                assert_eq!(agents.cwd.as_deref(), Some(["/first", "/second"][i]));
            } else {
                assert_eq!(ws.spaces[0].active_tab_id, Some(neighbor));
            }
        }
    }
}

#[test]
fn switching_environment_returns_to_the_last_local_project_after_boot() {
    use persistence::{boot_workspace, load_workspace, save_workspace, BootOptions};

    let mut ws = Workspace::new();
    let first = create(&mut ws, "First");
    let last = create(&mut ws, "Last");
    ws.switch_environment(
        &last,
        WorkspaceEnv::Wsl {
            distro: "Ubuntu".into(),
        },
        "/distro".into(),
        NOW,
    )
    .unwrap();
    let wsl = ws.active_id().unwrap().to_owned();
    let mut restored = load_workspace(&save_workspace(&ws).unwrap()).unwrap();
    boot_workspace(&mut restored, BootOptions::default()).unwrap();
    assert_eq!(restored.spaces[0].meta.id, first);
    restored
        .switch_environment(&wsl, WorkspaceEnv::Local, "D:/local".into(), NOW)
        .unwrap();
    assert_eq!(restored.active_id(), Some(last.as_str()));
}
