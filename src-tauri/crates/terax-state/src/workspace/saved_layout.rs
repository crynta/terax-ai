use std::collections::{HashMap, HashSet};

use super::pane::{normalized_ratios, SplitDir, MAX_PANES_PER_TAB};
use super::*;

#[derive(Deserialize, Serialize)]
#[serde(
    tag = "kind",
    rename_all = "camelCase",
    rename_all_fields = "camelCase"
)]
pub(super) enum DiskLayout {
    Card {
        tab_indexes: Vec<usize>,
        active_tab_index: usize,
    },
    Split {
        dir: SplitDir,
        children: Vec<DiskLayout>,
        ratios: Vec<f64>,
    },
}

impl DiskLayout {
    pub(super) fn save(node: &WorkspaceLayout, positions: &HashMap<TabId, usize>) -> Self {
        match node {
            WorkspaceLayout::Card(card) => Self::Card {
                tab_indexes: card.tabs.iter().map(|id| positions[id]).collect(),
                active_tab_index: positions[&card.active_tab_id],
            },
            WorkspaceLayout::Split {
                dir,
                children,
                ratios,
                ..
            } => Self::Split {
                dir: *dir,
                children: children
                    .iter()
                    .map(|child| Self::save(child, positions))
                    .collect(),
                ratios: ratios.clone(),
            },
        }
    }

    pub(super) fn restore(
        self,
        workspace: &mut Workspace,
        positions: &[Option<TabId>],
        members: &[TabId],
    ) -> Option<WorkspaceLayout> {
        let mut remaining: HashSet<_> = members.iter().copied().collect();
        let mut budget = MAX_PANES_PER_TAB;
        let layout = self.build(workspace, positions, &mut remaining, &mut budget)?;
        (remaining.is_empty() && matches!(layout, WorkspaceLayout::Split { .. })).then_some(layout)
    }

    fn build(
        self,
        workspace: &mut Workspace,
        positions: &[Option<TabId>],
        remaining: &mut HashSet<TabId>,
        budget: &mut usize,
    ) -> Option<WorkspaceLayout> {
        match self {
            Self::Card {
                mut tab_indexes,
                active_tab_index,
            } => {
                *budget = budget.checked_sub(1)?;
                tab_indexes.sort_unstable();
                let tabs = tab_indexes
                    .into_iter()
                    .map(|index| {
                        let id = positions.get(index).copied().flatten()?;
                        remaining.remove(&id).then_some(id)
                    })
                    .collect::<Option<Vec<_>>>()?;
                let active_tab_id = positions.get(active_tab_index).copied().flatten()?;
                tabs.contains(&active_tab_id)
                    .then_some(WorkspaceLayout::Card(Card {
                        tabs,
                        active_tab_id,
                    }))
            }
            Self::Split {
                dir,
                children,
                ratios,
            } => {
                if !(2..=*budget).contains(&children.len()) {
                    return None;
                }
                let ratios = normalized_ratios(&ratios, children.len())?;
                let children = children
                    .into_iter()
                    .map(|child| child.build(workspace, positions, remaining, budget))
                    .collect::<Option<_>>()?;
                Some(WorkspaceLayout::Split {
                    id: workspace.alloc_id().ok()?,
                    dir,
                    children,
                    ratios,
                })
            }
        }
    }
}

impl Space {
    // Resolve every disk index before expanding an old terminal tree. The
    // selected leaf keeps its tab ID, including any saved group selection.
    pub(super) fn restore_layouts(
        &mut self,
        workspace: &mut Workspace,
        current: &HashSet<TabId>,
    ) -> Result<(), WorkspaceError> {
        let start = workspace.tab_order.len() - self.tabs.len();
        let mut expanded = false;
        for index in (0..self.tabs.len()).rev() {
            let tab = &self.tabs[index];
            let TabKind::Terminal(terminal) = &tab.kind else {
                continue;
            };
            if !matches!(terminal.tree, PaneNode::Split { .. }) {
                continue;
            }
            let id = tab.id;
            let leaves = terminal.tree.leaf_ids();
            let oversized = leaves.len() > MAX_PANES_PER_TAB;
            let group = self.group(id);
            if !oversized {
                if current.contains(&id) || group.is_some_and(|group| group.active_tab_id != id) {
                    continue;
                }
                // Promoting a legacy tree must still leave room to select a
                // hidden split tab. Otherwise retain both original trees.
                if let Some(group) = group {
                    if self.tabs.iter().any(|other| {
                        other.id != id
                            && group.tabs.contains(&other.id)
                            && matches!(&other.kind, TabKind::Terminal(other)
                            if other.tree.leaf_ids().len() + leaves.len() - 1 > MAX_PANES_PER_TAB)
                    }) {
                        continue;
                    }
                }
            }

            let mut ids = HashMap::new();
            let mut replacements = Vec::new();
            for leaf in leaves {
                let member = if leaf == terminal.active_leaf_id {
                    id
                } else {
                    workspace.alloc_id()?
                };
                ids.insert(leaf, member);
                let cwd = terminal.tree.leaf_cwd(leaf).map(str::to_owned);
                let kind = TerminalTab {
                    tree: PaneNode::leaf(leaf, cwd.clone()),
                    active_leaf_id: leaf,
                    last_focus_request: None,
                    cwd,
                    blocks: terminal.blocks,
                    private: false,
                    custom_title: terminal.custom_title.clone(),
                };
                replacements.push(Tab {
                    id: member,
                    title: kind
                        .custom_title
                        .clone()
                        .unwrap_or_else(|| terminal_title(&kind)),
                    cold: true,
                    kind: TabKind::Terminal(kind),
                });
            }
            let mut migrated = group.cloned().unwrap_or_else(|| TabGroup {
                tabs: vec![id],
                active_tab_id: id,
                layout: None,
            });
            // A hidden legacy tab must stay hidden, even if it is itself a
            // split terminal. Keep all other local tabs beside the selection.
            migrated.layout = (!oversized).then(|| {
                WorkspaceLayout::from_geometry(terminal.tree.clone(), &mut |leaf| {
                    let selected = ids[&leaf];
                    Card {
                        tabs: if selected == id {
                            migrated.tabs.clone()
                        } else {
                            vec![selected]
                        },
                        active_tab_id: selected,
                    }
                })
            });
            let slot = migrated
                .tabs
                .iter()
                .position(|tab| *tab == id)
                .expect("live group");
            migrated
                .tabs
                .splice(slot..=slot, replacements.iter().map(|tab| tab.id));
            if let Some(group) = self.group_mut(id) {
                *group = migrated;
            } else {
                self.tab_groups.push(migrated);
            }
            self.tabs.splice(index..=index, replacements);
            expanded = true;
        }
        if expanded {
            workspace.tab_order.truncate(start);
            workspace
                .tab_order
                .extend(self.tabs.iter().map(|tab| tab.id));
            self.sort_groups();
        }
        for index in 0..self.tab_groups.len() {
            let group = &self.tab_groups[index];
            if group.layout.is_some() && self.reserved_panes(group, None) > MAX_PANES_PER_TAB {
                self.tab_groups[index].layout = None;
            }
        }
        Ok(())
    }
}
