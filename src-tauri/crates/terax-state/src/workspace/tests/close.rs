use super::*;
use crate::workspace::pane::{PaneAction, SplitDir};
use crate::workspace::{OpenTab, WorkspaceCommand, WorkspaceEnv};

const NO_PROMPT: ClosePolicy = ClosePolicy {
    confirm_running_terminal: false,
};
const CHECK_PROCESSES: ClosePolicy = ClosePolicy {
    confirm_running_terminal: true,
};

fn create_space(workspace: &mut Workspace, name: &str) -> String {
    workspace
        .apply(
            WorkspaceCommand::CreateSpace {
                name: name.into(),
                root: Some(format!("/{name}")),
                env: WorkspaceEnv::Local,
            },
            0.0,
        )
        .unwrap();
    let id = workspace.active_id().unwrap().to_owned();
    let index = workspace.space_index(&id).unwrap();
    let space = &mut workspace.spaces[index];
    space.tabs.clear();
    space.tab_mru.clear();
    space.active_tab_id = None;
    workspace.prune_tab_order();
    id
}

fn open(workspace: &mut Workspace, space: &str, tab: OpenTab) -> TabId {
    workspace
        .apply(
            WorkspaceCommand::OpenTab {
                space_id: space.into(),
                tab,
                activate: true,
            },
            0.0,
        )
        .unwrap()
        .unwrap()
}

fn editor(workspace: &mut Workspace, space: &str, path: &str) -> TabId {
    open(
        workspace,
        space,
        OpenTab::Editor {
            path: path.into(),
            pin: true,
        },
    )
}

fn terminal(workspace: &mut Workspace, space: &str) -> (TabId, LeafId) {
    let id = open(
        workspace,
        space,
        OpenTab::Terminal {
            cwd: None,
            blocks: false,
            private: false,
        },
    );
    let (space, tab) = workspace.tab_location(id).unwrap();
    let TabKind::Terminal(terminal) = &workspace.spaces[space].tabs[tab].kind else {
        panic!("terminal expected")
    };
    (id, terminal.active_leaf_id)
}

fn plan(workspace: &Workspace, target: CloseTarget) -> ClosePlan {
    workspace
        .close_plan(target, NO_PROMPT, |_| panic!("unexpected PTY probe"))
        .unwrap()
}

fn finish(workspace: &mut Workspace, plan: ClosePlan) -> CloseOutcome {
    workspace
        .apply_close(plan, NO_PROMPT, |_| panic!("unexpected PTY probe"))
        .unwrap()
}

fn active_tab(workspace: &Workspace, space: &str) -> Option<TabId> {
    workspace.spaces[workspace.space_index(space).unwrap()].active_tab_id
}

#[test]
fn right_and_other_plans_scope_to_anchor_space() {
    let mut workspace = Workspace::new();
    let a = create_space(&mut workspace, "a");
    let left = editor(&mut workspace, &a, "/a/left");
    let b = create_space(&mut workspace, "b");
    let foreign = editor(&mut workspace, &b, "/b/file");
    let middle = editor(&mut workspace, &a, "/a/middle");
    let right = editor(&mut workspace, &a, "/a/right");

    let others = plan(&workspace, CloseTarget::OtherTabs { anchor_id: middle });
    assert_eq!(others.close_tab_ids, [left, right]);
    let to_right = plan(&workspace, CloseTarget::TabsToRight { anchor_id: middle });
    assert_eq!(to_right.close_tab_ids, [right]);
    assert!(
        plan(&workspace, CloseTarget::TabsToRight { anchor_id: right })
            .close_tab_ids
            .is_empty()
    );
    assert_eq!(
        workspace.close_plan(CloseTarget::OtherTabs { anchor_id: 0 }, NO_PROMPT, |_| {
            false
        }),
        Err(WorkspaceError::UnknownTab),
    );
    finish(&mut workspace, to_right);
    assert_eq!(active_tab(&workspace, &a), Some(middle));
    assert_eq!(active_tab(&workspace, &b), Some(foreign));
    finish(&mut workspace, others);
    assert_eq!(active_tab(&workspace, &a), Some(middle));
    assert_eq!(
        workspace.tab_location(left),
        Err(WorkspaceError::UnknownTab)
    );
}

#[test]
fn range_keeps_tabs_added_after_plan_and_tabs_moved_to_another_space() {
    let mut workspace = Workspace::new();
    let a = create_space(&mut workspace, "a");
    let b = create_space(&mut workspace, "b");
    let anchor = editor(&mut workspace, &a, "/a/anchor");
    let (closed, leaf) = terminal(&mut workspace, &a);
    let moved = editor(&mut workspace, &a, "/a/moved");
    let pending = plan(&workspace, CloseTarget::TabsToRight { anchor_id: anchor });
    let added = editor(&mut workspace, &a, "/a/added");
    workspace
        .apply(
            WorkspaceCommand::MoveTab {
                tab_id: moved,
                target_space_id: b.clone(),
            },
            0.0,
        )
        .unwrap();
    let outcome = finish(&mut workspace, pending);
    assert_eq!(outcome.dispose_leaf_ids, [leaf]);
    assert_eq!(
        workspace.tab_location(closed),
        Err(WorkspaceError::UnknownTab)
    );
    assert_eq!(
        workspace.tab_location(moved).unwrap().0,
        workspace.space_index(&b).unwrap()
    );
    assert_eq!(active_tab(&workspace, &a), Some(added));
}

#[test]
fn tab_close_disposes_split_leaves_and_prefers_previous_tab_with_right_fallback() {
    let mut workspace = Workspace::new();
    let a = create_space(&mut workspace, "a");
    let left = editor(&mut workspace, &a, "/a/left");
    let (middle, first_leaf) = terminal(&mut workspace, &a);
    let right = editor(&mut workspace, &a, "/a/right");
    let second_leaf = workspace
        .apply_pane(
            middle,
            PaneAction::Split {
                direction: SplitDir::Row,
            },
        )
        .unwrap()
        .unwrap();
    workspace
        .apply(WorkspaceCommand::FocusTab { tab_id: middle }, 0.0)
        .unwrap();

    let close = plan(&workspace, CloseTarget::Tab { tab_id: middle });
    assert_eq!(
        finish(&mut workspace, close).dispose_leaf_ids,
        [first_leaf, second_leaf]
    );
    assert_eq!(active_tab(&workspace, &a), Some(left));
    let close = plan(&workspace, CloseTarget::Tab { tab_id: left });
    finish(&mut workspace, close);
    assert_eq!(active_tab(&workspace, &a), Some(right));
    assert_eq!(
        workspace.close_plan(CloseTarget::Tab { tab_id: right }, NO_PROMPT, |_| false),
        Err(WorkspaceError::LastTab)
    );
}

#[test]
fn single_git_history_is_replaced_with_cold_terminal_in_background() {
    let mut workspace = Workspace::new();
    let a = create_space(&mut workspace, "a");
    let (initial, _) = terminal(&mut workspace, &a);
    let graph = open(
        &mut workspace,
        &a,
        OpenTab::GitHistory {
            repo_root: "/repo".into(),
            branch: None,
        },
    );
    let close = plan(&workspace, CloseTarget::Tab { tab_id: initial });
    finish(&mut workspace, close);
    let b = create_space(&mut workspace, "b");
    let (other, _) = terminal(&mut workspace, &b);
    let close = plan(&workspace, CloseTarget::Tab { tab_id: graph });
    assert!(finish(&mut workspace, close).dispose_leaf_ids.is_empty());
    let space = &workspace.spaces[workspace.space_index(&a).unwrap()];
    assert_eq!(space.tabs.len(), 1);
    assert!(space.tabs[0].cold);
    let TabKind::Terminal(terminal) = &space.tabs[0].kind else {
        panic!("terminal expected")
    };
    assert_eq!(terminal.cwd.as_deref(), Some("/repo"));
    assert_eq!(workspace.active_id(), Some(b.as_str()));
    assert_eq!(active_tab(&workspace, &b), Some(other));
}

#[test]
fn closing_a_leaf_preserves_tab_until_its_final_leaf_is_removed() {
    let mut workspace = Workspace::new();
    let a = create_space(&mut workspace, "a");
    let (tab, left) = terminal(&mut workspace, &a);
    let right = workspace
        .apply_pane(
            tab,
            PaneAction::Split {
                direction: SplitDir::Row,
            },
        )
        .unwrap()
        .unwrap();
    let close = plan(&workspace, CloseTarget::Leaf { leaf_id: right });
    assert!(close.close_tab_ids.is_empty());
    assert_eq!(finish(&mut workspace, close).dispose_leaf_ids, [right]);
    assert_eq!(
        workspace.close_plan(CloseTarget::Leaf { leaf_id: left }, NO_PROMPT, |_| false),
        Err(WorkspaceError::LastTab)
    );

    let editor = editor(&mut workspace, &a, "/a/editor");
    let close = plan(&workspace, CloseTarget::Leaf { leaf_id: left });
    assert_eq!(close.close_tab_ids, [tab]);
    let outcome = finish(&mut workspace, close);
    assert_eq!(outcome.dispose_leaf_ids, [left]);
    assert_eq!(active_tab(&workspace, &a), Some(editor));
}

#[test]
fn dirty_and_foreground_hazards_are_rechecked_at_apply() {
    let mut workspace = Workspace::new();
    let a = create_space(&mut workspace, "a");
    let dirty = editor(&mut workspace, &a, "/a/dirty");
    let (terminal, left) = terminal(&mut workspace, &a);
    let right = workspace
        .apply_pane(
            terminal,
            PaneAction::Split {
                direction: SplitDir::Row,
            },
        )
        .unwrap()
        .unwrap();
    let first = workspace
        .close_plan(CloseTarget::Window, CHECK_PROCESSES, |leaf| leaf == right)
        .unwrap();
    assert!(first.requires_confirmation());
    assert_eq!(first.busy_leaf_ids, [right]);

    workspace
        .apply(
            WorkspaceCommand::SetEditorDirty {
                tab_id: dirty,
                dirty: true,
            },
            0.0,
        )
        .unwrap();
    assert_eq!(
        workspace.apply_close(first, CHECK_PROCESSES, |leaf| leaf == right),
        Err(WorkspaceError::StaleClosePlan)
    );
    let second = plan(&workspace, CloseTarget::Window);
    assert_eq!(second.dirty_tab_ids, [dirty]);
    assert!(second.requires_confirmation());
    assert_eq!(
        workspace.apply_close(second, CHECK_PROCESSES, |leaf| leaf == left),
        Err(WorkspaceError::StaleClosePlan)
    );

    let approved = workspace
        .close_plan(CloseTarget::Window, CHECK_PROCESSES, |_| true)
        .unwrap();
    workspace
        .apply(
            WorkspaceCommand::SetEditorDirty {
                tab_id: dirty,
                dirty: false,
            },
            0.0,
        )
        .unwrap();
    let before = workspace.clone();
    let outcome = workspace
        .apply_close(approved, CHECK_PROCESSES, |_| false)
        .unwrap();
    assert!(outcome.close_window);
    assert!(outcome.dispose_leaf_ids.is_empty());
    assert_eq!(workspace, before);
}

#[test]
fn a_new_pane_in_an_approved_tab_requires_a_fresh_plan() {
    let mut workspace = Workspace::new();
    let a = create_space(&mut workspace, "a");
    let anchor = editor(&mut workspace, &a, "/a/editor");
    let (terminal, original_leaf) = terminal(&mut workspace, &a);
    let pending = plan(&workspace, CloseTarget::OtherTabs { anchor_id: anchor });
    assert_eq!(
        workspace
            .clone()
            .apply_close(pending.clone(), NO_PROMPT, |_| false)
            .unwrap()
            .dispose_leaf_ids,
        [original_leaf],
    );
    workspace
        .apply_pane(
            terminal,
            PaneAction::Split {
                direction: SplitDir::Row,
            },
        )
        .unwrap();
    assert_eq!(
        workspace.apply_close(pending, NO_PROMPT, |_| false),
        Err(WorkspaceError::StaleClosePlan)
    );
}

#[test]
fn deleted_paths_keep_dirty_edits_and_seed_spaces_that_lose_their_last_tab() {
    let mut workspace = Workspace::new();
    let a = create_space(&mut workspace, "a");
    let md = open(
        &mut workspace,
        &a,
        OpenTab::Markdown {
            path: "C:\\repo\\README.md".into(),
        },
    );
    let b = create_space(&mut workspace, "b");
    let dirty = editor(&mut workspace, &b, "C:/repo/sub/main.rs");
    workspace
        .apply(
            WorkspaceCommand::SetEditorDirty {
                tab_id: dirty,
                dirty: true,
            },
            0.0,
        )
        .unwrap();
    let kept = editor(&mut workspace, &b, "C:/repo2/main.rs");

    let deleted = vec!["C:/repo".into()];
    assert!(path_at_or_under("C:\\repo\\sub\\main.rs", "C:/repo/sub"));
    assert!(!path_at_or_under("C:/repo2/main.rs", "C:/repo"));
    assert!(!path_at_or_under(r"/repo/a\b/file.rs", "/repo/a/b"));
    assert!(path_at_or_under(r"/repo/a\b/file.rs", r"/repo/a\b"));
    let clean = plan(
        &workspace,
        CloseTarget::DeletedPaths {
            env: WorkspaceEnv::Local,
            paths: deleted.clone(),
            dirty: false,
        },
    );
    assert_eq!(clean.close_tab_ids, [md]);
    assert!(!clean.requires_confirmation());
    let outcome = finish(&mut workspace, clean);
    assert_eq!(outcome.affected_space_ids, std::slice::from_ref(&a));
    let space = &workspace.spaces[workspace.space_index(&a).unwrap()];
    assert!(
        matches!(&space.tabs[0].kind, TabKind::Terminal(terminal) if terminal.cwd.as_deref() == Some("/a"))
    );

    let pending = plan(
        &workspace,
        CloseTarget::DeletedPaths {
            env: WorkspaceEnv::Local,
            paths: deleted,
            dirty: true,
        },
    );
    assert_eq!(pending.dirty_tab_ids, [dirty]);
    finish(&mut workspace, pending);
    assert_eq!(
        workspace.tab_location(dirty),
        Err(WorkspaceError::UnknownTab)
    );
    assert_eq!(active_tab(&workspace, &b), Some(kept));
}

#[test]
fn deleting_active_space_disposes_leaves_and_activates_fallback() {
    let mut workspace = Workspace::new();
    let fallback = create_space(&mut workspace, "fallback");
    let (first, _) = terminal(&mut workspace, &fallback);
    let last = editor(&mut workspace, &fallback, "/fallback/last");
    workspace
        .apply(WorkspaceCommand::FocusTab { tab_id: first }, 0.0)
        .unwrap();
    let gone = create_space(&mut workspace, "gone");
    let (_, left) = terminal(&mut workspace, &gone);
    let (_, right) = terminal(&mut workspace, &gone);
    let pending = plan(
        &workspace,
        CloseTarget::Space {
            space_id: gone.clone(),
        },
    );
    let outcome = finish(&mut workspace, pending);
    assert_eq!(outcome.dispose_leaf_ids, [left, right]);
    assert_eq!(outcome.affected_space_ids, [gone, fallback.clone()]);
    assert_eq!(workspace.active_id(), Some(fallback.as_str()));
    assert_eq!(active_tab(&workspace, &fallback), Some(first));
    assert_eq!(
        workspace.space_view(&fallback).unwrap().tab_mru,
        [first, last]
    );
    assert_eq!(
        workspace.close_plan(CloseTarget::Space { space_id: fallback }, NO_PROMPT, |_| {
            false
        }),
        Err(WorkspaceError::LastSpace)
    );
}

#[test]
fn deleting_active_space_seeds_a_terminal_when_fallback_is_empty() {
    let mut workspace = Workspace::new();
    let fallback = create_space(&mut workspace, "fallback");
    let gone = create_space(&mut workspace, "gone");
    let (_, leaf) = terminal(&mut workspace, &gone);
    let pending = plan(&workspace, CloseTarget::Space { space_id: gone });
    assert_eq!(finish(&mut workspace, pending).dispose_leaf_ids, [leaf]);

    let space = &workspace.spaces[workspace.space_index(&fallback).unwrap()];
    let [tab] = space.tabs.as_slice() else {
        panic!("expected one tab")
    };
    assert_eq!(workspace.active_id(), Some(fallback.as_str()));
    assert_eq!(space.active_tab_id, Some(tab.id));
    assert!(
        matches!(&tab.kind, TabKind::Terminal(terminal) if terminal.cwd.as_deref() == Some("/fallback"))
    );
}

#[test]
fn opting_out_skips_every_foreground_probe_and_preserves_dirty_warning() {
    let mut workspace = Workspace::new();
    let space = create_space(&mut workspace, "work");
    let dirty = editor(&mut workspace, &space, "/work/file");
    let (_, leaf) = terminal(&mut workspace, &space);
    workspace
        .apply(
            WorkspaceCommand::SetEditorDirty {
                tab_id: dirty,
                dirty: true,
            },
            0.0,
        )
        .unwrap();
    let mut calls = 0;
    let plan = workspace
        .close_plan(CloseTarget::Window, NO_PROMPT, |_| {
            calls += 1;
            true
        })
        .unwrap();
    assert_eq!(calls, 0);
    assert_eq!(plan.leaf_ids, [leaf]);
    assert!(plan.busy_leaf_ids.is_empty());
    assert_eq!(plan.dirty_tab_ids, [dirty]);
    assert!(plan.requires_confirmation());
    let outcome = workspace
        .apply_close(plan, NO_PROMPT, |_| {
            calls += 1;
            true
        })
        .unwrap();
    assert_eq!(calls, 0);
    assert!(outcome.close_window);
}

#[test]
fn final_shell_exit_requests_window_close_only_for_sole_global_tab() {
    let mut workspace = Workspace::new();
    let space = create_space(&mut workspace, "work");
    let (tab, leaf) = terminal(&mut workspace, &space);
    assert_eq!(
        workspace.close_target_for_exited_leaf(leaf),
        Ok(CloseTarget::Window)
    );

    let last = plan(&workspace, CloseTarget::ExitedLeaf { leaf_id: leaf });
    assert!(last.close_window);
    assert!(finish(&mut workspace, last).dispose_leaf_ids.is_empty());

    let sibling = workspace
        .apply_pane(
            tab,
            PaneAction::Split {
                direction: SplitDir::Row,
            },
        )
        .unwrap()
        .unwrap();
    assert_eq!(
        workspace.close_target_for_exited_leaf(sibling),
        Ok(CloseTarget::Leaf { leaf_id: sibling })
    );
    let pending = plan(&workspace, CloseTarget::Leaf { leaf_id: sibling });
    finish(&mut workspace, pending);
    assert_eq!(
        workspace.close_target_for_exited_leaf(sibling),
        Err(WorkspaceError::InvalidValue)
    );

    let background = create_space(&mut workspace, "background");
    editor(&mut workspace, &background, "/background/file");
    assert_eq!(
        workspace.close_target_for_exited_leaf(leaf),
        Ok(CloseTarget::Leaf { leaf_id: leaf })
    );
    let exited = plan(&workspace, CloseTarget::ExitedLeaf { leaf_id: leaf });
    assert!(!exited.close_window);
    assert_eq!(finish(&mut workspace, exited).dispose_leaf_ids, vec![leaf]);
    assert_ne!(active_tab(&workspace, &space), Some(tab));
}

#[test]
fn deleted_paths_match_only_the_environment_of_the_deletion() {
    let mut workspace = Workspace::new();
    let ubuntu = create_space(&mut workspace, "ubuntu");
    let debian = create_space(&mut workspace, "debian");
    let ubuntu_env = WorkspaceEnv::Wsl {
        distro: "Ubuntu".into(),
    };
    workspace.spaces[0].meta.env = ubuntu_env.clone();
    workspace.spaces[1].meta.env = WorkspaceEnv::Wsl {
        distro: "Debian".into(),
    };
    let deleted = editor(&mut workspace, &ubuntu, "/home/dev/app.rs");
    let sibling = editor(&mut workspace, &debian, "/home/dev/app.rs");
    let close = plan(
        &workspace,
        CloseTarget::DeletedPaths {
            env: ubuntu_env,
            paths: vec!["/home/dev/app.rs".into()],
            dirty: false,
        },
    );
    assert_eq!(close.close_tab_ids, [deleted]);
    finish(&mut workspace, close);
    assert!(workspace.space_for_tab(sibling).is_some());
}

#[test]
fn a_folder_is_in_use_by_terminals_and_files_of_every_space() {
    let mut workspace = Workspace::new();
    let space = create_space(&mut workspace, "project");
    let other = create_space(&mut workspace, "other");
    let used = |ws: &Workspace, folder: &str| ws.uses_folder(&WorkspaceEnv::Local, folder);
    let (tab, leaf) = terminal(&mut workspace, &space);
    let cwd = "/trees/one/src".to_string();
    let action = PaneAction::SetCwd { leaf_id: leaf, cwd };
    workspace.apply_pane(tab, action).unwrap();
    editor(&mut workspace, &other, "/trees/two/a.rs");
    assert!(used(&workspace, "/trees/one"));
    assert!(used(&workspace, "/trees/two"));
    assert!(!used(&workspace, "/trees/on"));
    let elsewhere = WorkspaceEnv::Wsl {
        distro: "Ubuntu".into(),
    };
    assert!(!workspace.uses_folder(&elsewhere, "/trees/one"));
}

#[test]
fn closing_the_active_leaf_restores_the_surviving_cwd_for_the_next_split() {
    let mut ws = Workspace::new();
    let space = create_space(&mut ws, "project");
    let (tab, left) = terminal(&mut ws, &space);
    ws.apply_pane(
        tab,
        PaneAction::SetCwd {
            leaf_id: left,
            cwd: "/one".into(),
        },
    )
    .unwrap();
    let right = ws
        .apply_pane(
            tab,
            PaneAction::Split {
                direction: SplitDir::Row,
            },
        )
        .unwrap()
        .unwrap();
    ws.apply_pane(
        tab,
        PaneAction::SetCwd {
            leaf_id: right,
            cwd: "/two".into(),
        },
    )
    .unwrap();

    let pending = plan(&ws, CloseTarget::Leaf { leaf_id: left });
    let mut control = ws.clone();
    finish(&mut control, pending);
    assert!(control.pane_cwd_matches(tab, right, "/two"));

    let pending = plan(&ws, CloseTarget::Leaf { leaf_id: right });
    finish(&mut ws, pending);
    assert!(ws.pane_cwd_matches(tab, left, "/one"));
    let next = ws
        .apply_pane(
            tab,
            PaneAction::Split {
                direction: SplitDir::Row,
            },
        )
        .unwrap()
        .unwrap();
    assert!(ws.pane_cwd_matches(tab, next, "/one"));
}

#[test]
fn bulk_close_and_revalidation_never_reach_a_different_workspace() {
    let mut ws = Workspace::new();
    let a = create_space(&mut ws, "A");
    let b = create_space(&mut ws, "B");
    let (parent, _) = terminal(&mut ws, &a);
    let keep = editor(&mut ws, &a, "/keep");
    let detached = editor(&mut ws, &a, "/detached");
    let separate = ws
        .apply(
            WorkspaceCommand::OpenWorkspace {
                space_id: a.clone(),
                cwd: None,
            },
            0.0,
        )
        .unwrap()
        .unwrap();
    let (sibling, _) = terminal(&mut ws, &a);
    let pending = plan(&ws, CloseTarget::OtherTabs { anchor_id: keep });
    assert_eq!(pending.close_tab_ids, [parent, detached]);
    assert_eq!(
        plan(&ws, CloseTarget::TabsToRight { anchor_id: keep }).close_tab_ids,
        [detached]
    );
    for target_space_id in [b, a.clone()] {
        ws.apply(
            WorkspaceCommand::MoveTab {
                tab_id: detached,
                target_space_id,
            },
            0.0,
        )
        .unwrap();
    }
    finish(&mut ws, pending);
    assert!(ws.tab_location(detached).is_ok());
    assert!(ws.tab_location(parent).is_err());
    let view = ws.space_view(&a).unwrap();
    assert_eq!(view.tab_groups.len(), 1);
    assert_eq!(view.tab_groups[0].tabs, [separate, sibling]);
    let close = plan(&ws, CloseTarget::Tab { tab_id: sibling });
    finish(&mut ws, close);
    assert_eq!(active_tab(&ws, &a), Some(separate));
    assert!(ws.space_view(&a).unwrap().tab_groups.is_empty());
}
