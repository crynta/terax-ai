use super::*;
use crate::workspace::{OpenTab, WorkspaceCommand, WorkspaceEnv};

fn split(id: LeafId, dir: SplitDir, children: Vec<PaneNode>) -> PaneNode {
    let ratios = equal_ratios(children.len());
    PaneNode::Split {
        id,
        dir,
        children,
        ratios,
    }
}

fn row(ids: &[LeafId]) -> PaneNode {
    split(
        100,
        SplitDir::Row,
        ids.iter().map(|&id| PaneNode::leaf(id, None)).collect(),
    )
}

fn col(ids: &[LeafId]) -> PaneNode {
    split(
        200,
        SplitDir::Col,
        ids.iter().map(|&id| PaneNode::leaf(id, None)).collect(),
    )
}

fn swapped(mut tree: PaneNode, leaf: LeafId, direction: PaneDirection) -> Vec<LeafId> {
    tree.directional_swap(leaf, direction, None);
    tree.leaf_ids()
}

#[test]
fn swaps_horizontal_neighbors_and_wraps() {
    assert_eq!(swapped(row(&[1, 2, 3]), 2, PaneDirection::Left), [2, 1, 3]);
    assert_eq!(swapped(row(&[1, 2, 3]), 3, PaneDirection::Right), [3, 2, 1]);
}

#[test]
fn swaps_vertical_neighbors_and_wraps_up() {
    assert_eq!(swapped(col(&[1, 2, 3]), 2, PaneDirection::Down), [1, 3, 2]);
    assert_eq!(swapped(col(&[1, 2, 3]), 1, PaneDirection::Up), [3, 2, 1]);
}

#[test]
fn chooses_overlapping_neighbors_in_nested_layout() {
    let tree = split(
        10,
        SplitDir::Row,
        vec![PaneNode::leaf(1, None), col(&[2, 3])],
    );
    assert_eq!(swapped(tree.clone(), 2, PaneDirection::Down), [1, 3, 2]);
    assert_eq!(swapped(tree, 3, PaneDirection::Left), [3, 2, 1]);
}

#[test]
fn prefers_complete_live_bounds_and_falls_back_for_incomplete_bounds() {
    let bounds = vec![
        PaneBounds {
            id: 1,
            left: 0.0,
            right: 100.0,
            top: 0.0,
            bottom: 100.0,
        },
        PaneBounds {
            id: 2,
            left: 200.0,
            right: 300.0,
            top: 100.0,
            bottom: 200.0,
        },
        PaneBounds {
            id: 3,
            left: 100.0,
            right: 200.0,
            top: 0.0,
            bottom: 100.0,
        },
    ];
    let mut tree = row(&[1, 2, 3]);
    tree.directional_swap(1, PaneDirection::Right, Some(bounds[..1].to_vec()));
    assert_eq!(tree.leaf_ids(), [2, 1, 3]);

    let mut tree = row(&[1, 2, 3]);
    tree.directional_swap(1, PaneDirection::Right, Some(bounds));
    assert_eq!(tree.leaf_ids(), [3, 2, 1]);
}

#[test]
fn swap_moves_session_metadata_and_preserves_layout_slots() {
    let mut tree = row(&[1, 2, 3]);
    assert!(tree.set_leaf_cwd(1, "/one"));
    assert!(tree.set_leaf_cwd(2, "/two"));
    tree.directional_swap(2, PaneDirection::Left, None);

    let active_slots = |tree: &PaneNode| {
        let PaneNode::Split { children, .. } = tree else {
            panic!("split expected")
        };
        children
            .iter()
            .map(PaneNode::first_leaf_slot_id)
            .collect::<Vec<_>>()
    };
    assert_eq!(active_slots(&tree), [1, 2, 3]);
    assert_eq!(tree.leaf_ids(), [2, 1, 3]);
    let PaneNode::Split { children, .. } = &tree else {
        panic!("split expected")
    };
    assert_eq!(
        children[0],
        PaneNode::Leaf {
            id: 2,
            slot_id: Some(1),
            cwd: Some("/two".into()),
            agent: None,
        }
    );
    assert_eq!(
        children[1],
        PaneNode::Leaf {
            id: 1,
            slot_id: Some(2),
            cwd: Some("/one".into()),
            agent: None,
        }
    );

    tree.directional_swap(2, PaneDirection::Right, None);
    assert_eq!(active_slots(&tree), [1, 2, 3]);
    assert_eq!(tree.leaf_ids(), [1, 2, 3]);
}

#[test]
fn swap_of_single_leaf_is_a_noop() {
    let mut tree = PaneNode::leaf(1, None);
    tree.directional_swap(1, PaneDirection::Left, None);
    assert_eq!(tree, PaneNode::leaf(1, None));
}

#[test]
fn split_extends_same_direction_and_close_collapses_nested_branch() {
    let mut tree = row(&[1, 2]);
    tree.split_leaf(1, 300, PaneNode::leaf(3, None), SplitDir::Row);
    assert_eq!(tree, row(&[1, 3, 2]));

    tree.split_leaf(3, 300, PaneNode::leaf(4, None), SplitDir::Col);
    assert_eq!(tree.leaf_ids(), [1, 3, 4, 2]);
    assert_eq!(tree.sibling_leaf(3), Some(4));
    assert_eq!(tree.sibling_leaf(4), Some(3));
    assert_eq!(tree.remove_leaf(4), Some(row(&[1, 3, 2])));
    assert_eq!(PaneNode::leaf(1, None).remove_leaf(1), None);
}

#[test]
fn close_active_leaf_uses_neighbor_without_disturbing_other_slots() {
    let mut terminal = TerminalTab {
        active_leaf_id: 2,
        last_focus_request: None,
        tree: row(&[1, 2, 3, 4]),
        cwd: None,
        blocks: false,
        private: false,
        custom_title: None,
    };
    terminal.close_leaf(2);
    assert_eq!(terminal.active_leaf_id, 3);
    terminal.close_leaf(4);
    assert_eq!(terminal.active_leaf_id, 3);
    terminal.close_leaf(3);
    assert_eq!(terminal.active_leaf_id, 1);
    assert_eq!(terminal.tree, PaneNode::leaf(1, None));
}

fn split_workspace() -> (Workspace, TabId, LeafId, LeafId) {
    let mut workspace = Workspace::new();
    workspace
        .apply(
            WorkspaceCommand::CreateSpace {
                name: "Work".into(),
                root: Some("/work".into()),
                env: WorkspaceEnv::Local,
            },
            0.0,
        )
        .unwrap();
    let space_id = workspace.active_id().unwrap().to_owned();
    workspace
        .apply(
            WorkspaceCommand::OpenTab {
                space_id,
                tab: OpenTab::Terminal {
                    cwd: Some("/work".into()),
                    blocks: false,
                    private: false,
                },
                activate: true,
            },
            0.0,
        )
        .unwrap();
    let tab = workspace.spaces[0].active_tab_id.unwrap();
    let first = terminal(&workspace).active_leaf_id;
    let second = workspace
        .apply_pane(
            tab,
            PaneAction::Split {
                direction: SplitDir::Row,
            },
        )
        .unwrap()
        .unwrap();
    (workspace, tab, first, second)
}

fn terminal(workspace: &Workspace) -> TerminalTab {
    let tab = workspace.spaces[0].active_tab_id.unwrap();
    let (_, index) = workspace.tab_location(tab).unwrap();
    let TabKind::Terminal(terminal) = &workspace.spaces[0].tabs[index].kind else {
        panic!("terminal expected")
    };
    terminal.clone()
}

#[test]
fn snapshots_acknowledge_focus_even_when_the_older_request_arrives_last() {
    let (mut workspace, tab, first, second) = split_workspace();
    let saved = crate::workspace::persistence::save_workspace(&workspace).unwrap();
    let focus = |leaf_id, request_id| PaneAction::Focus {
        leaf_id,
        request_id: Some(request_id),
    };
    workspace.apply_pane(tab, focus(second, 2)).unwrap();
    workspace.apply_pane(tab, focus(first, 1)).unwrap();
    assert_eq!(terminal(&workspace).active_leaf_id, second);
    assert_eq!(
        crate::workspace::persistence::save_workspace(&workspace).unwrap(),
        saved
    );
    workspace
        .apply_pane(tab, PaneAction::Cycle { forward: true })
        .unwrap();
    let snapshot =
        serde_json::to_value(workspace.space_view(workspace.active_id().unwrap())).unwrap();
    let current = snapshot["tabs"]
        .as_array()
        .unwrap()
        .iter()
        .find(|row| row["id"] == tab)
        .unwrap();
    assert_eq!(current["activeLeafId"], first);
    assert_eq!(current["lastFocusRequest"], 2);
}

#[test]
fn pane_commands_keep_active_leaf_valid_and_guard_renderer_limit() {
    let (mut workspace, tab, first, second) = split_workspace();
    assert_ne!(first, second);
    assert_eq!(terminal(&workspace).active_leaf_id, second);
    assert_eq!(terminal(&workspace).tree.leaf_cwd(second), Some("/work"));
    workspace
        .apply_pane(
            tab,
            PaneAction::SetCwd {
                leaf_id: first,
                cwd: "/one".into(),
            },
        )
        .unwrap();
    assert_eq!(terminal(&workspace).cwd.as_deref(), Some("/work"));
    workspace
        .apply_pane(tab, PaneAction::Cycle { forward: true })
        .unwrap();
    assert_eq!(terminal(&workspace).cwd.as_deref(), Some("/one"));
    workspace
        .apply_pane(
            tab,
            PaneAction::Focus {
                leaf_id: second,
                request_id: None,
            },
        )
        .unwrap();
    assert_eq!(terminal(&workspace).active_leaf_id, second);
    for direction in [SplitDir::Col, SplitDir::Row] {
        workspace
            .apply_pane(tab, PaneAction::Split { direction })
            .unwrap();
    }
    let before = terminal(&workspace);
    assert_eq!(before.tree.leaf_ids().len(), MAX_PANES_PER_TAB);
    assert_eq!(
        workspace.apply_pane(
            tab,
            PaneAction::Split {
                direction: SplitDir::Row
            }
        ),
        Err(WorkspaceError::InvalidValue)
    );
    assert_eq!(
        workspace.apply_pane(
            tab,
            PaneAction::Focus {
                leaf_id: 0,
                request_id: None
            }
        ),
        Err(WorkspaceError::InvalidValue)
    );
    let PaneNode::Split { id, .. } = before.tree else {
        panic!("split expected")
    };
    for ratios in [vec![1.0], vec![0.0, 1.0], vec![f64::INFINITY, 1.0]] {
        assert_eq!(
            workspace.apply_pane(
                tab,
                PaneAction::Resize {
                    split_id: id,
                    ratios
                }
            ),
            Err(WorkspaceError::InvalidValue)
        );
    }
    workspace
        .apply_pane(
            tab,
            PaneAction::Resize {
                split_id: id,
                ratios: vec![3.0, 1.0],
            },
        )
        .unwrap();
    let PaneNode::Split { ratios, .. } = terminal(&workspace).tree else {
        panic!("split expected")
    };
    assert_eq!(ratios, [0.75, 0.25]);
}

#[test]
fn builds_agent_group_layouts_in_launch_order() {
    for count in 1..=4 {
        let mut next = 1;
        let tree = create_agent_pane_plan(
            count,
            || {
                let id = next;
                next += 1;
                Ok(id)
            },
            Some("/work".into()),
        )
        .unwrap();
        assert_eq!(tree.leaf_ids(), (1..=u32::from(count)).collect::<Vec<_>>());
        assert_eq!(tree.leaf_cwd(1), Some("/work"));
        if count >= 3 {
            let PaneNode::Split {
                dir: SplitDir::Row,
                children,
                ..
            } = tree
            else {
                panic!("row expected")
            };
            assert!(matches!(
                children[1],
                PaneNode::Split {
                    dir: SplitDir::Col,
                    ..
                }
            ));
            assert_eq!(
                matches!(
                    children[0],
                    PaneNode::Split {
                        dir: SplitDir::Col,
                        ..
                    }
                ),
                count == 4
            );
        }
    }
    for count in [0, 5] {
        assert_eq!(
            create_agent_pane_plan(count, || panic!("unexpected allocation"), None),
            Err(WorkspaceError::InvalidValue)
        );
    }
}

#[test]
fn blocks_disable_split_and_cwd_matching_checks_active_tab_metadata() {
    let mut workspace = Workspace::new();
    workspace
        .apply(
            WorkspaceCommand::CreateSpace {
                name: "Work".into(),
                root: Some("/work".into()),
                env: WorkspaceEnv::Local,
            },
            0.0,
        )
        .unwrap();
    let space_id = workspace.active_id().unwrap().to_owned();
    let id = workspace
        .apply(
            WorkspaceCommand::OpenTab {
                space_id,
                tab: OpenTab::Terminal {
                    cwd: Some("/work".into()),
                    blocks: true,
                    private: false,
                },
                activate: true,
            },
            0.0,
        )
        .unwrap()
        .unwrap();
    let (_, index) = workspace.tab_location(id).unwrap();
    let TabKind::Terminal(terminal) = &workspace.spaces[0].tabs[index].kind else {
        panic!("terminal expected");
    };
    let leaf = terminal.active_leaf_id;
    assert!(workspace.pane_cwd_matches(id, leaf, "/work"));
    assert!(!workspace.pane_cwd_matches(id, 0, "/work"));
    assert_eq!(
        workspace.apply_pane(
            id,
            PaneAction::Split {
                direction: SplitDir::Row,
            },
        ),
        Err(WorkspaceError::InvalidValue),
    );
    workspace
        .apply_pane(
            id,
            PaneAction::SetCwd {
                leaf_id: leaf,
                cwd: String::new(),
            },
        )
        .unwrap();
    assert!(workspace.pane_cwd_matches(id, leaf, ""));
    assert_eq!(workspace.spaces[0].tabs[index].title, "blocks");
}

#[test]
fn pane_action_wire_rejects_null_numbers_but_allows_omitted_bounds() {
    use serde_json::{from_value, json};

    assert_eq!(
        from_value::<PaneAction>(json!({"kind": "focus", "leafId": 2})).unwrap(),
        PaneAction::Focus {
            leaf_id: 2,
            request_id: None
        }
    );
    assert_eq!(
        from_value::<PaneAction>(json!({"kind": "focus", "leafId": 2, "requestId": 7})).unwrap(),
        PaneAction::Focus {
            leaf_id: 2,
            request_id: Some(7)
        }
    );
    assert!(from_value::<PaneAction>(json!({
        "kind": "resize", "splitId": 1, "ratios": [null, 0.5],
    }))
    .is_err());
    assert!(from_value::<PaneAction>(json!({
        "kind": "swap", "direction": "right",
        "bounds": [{"id": 1, "left": null, "right": 2, "top": 0, "bottom": 1}],
    }))
    .is_err());
    assert!(from_value::<PaneAction>(json!({
        "kind": "resize", "splitId": 1, "ratios": [0.5, 0.5],
    }))
    .is_ok());
    assert_eq!(
        from_value::<PaneAction>(json!({"kind": "swap", "direction": "right"})).unwrap(),
        PaneAction::Swap {
            direction: PaneDirection::Right,
            bounds: None
        }
    );
}
