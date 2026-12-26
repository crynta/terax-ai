use serde::{Deserialize, Serialize};
use specta::Type;

use super::{LeafId, Space, Tab, TabId, TabKind, Workspace, WorkspaceEnv, WorkspaceError};

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize, Type)]
#[serde(
    tag = "kind",
    rename_all = "camelCase",
    rename_all_fields = "camelCase"
)]
pub enum CloseTarget {
    Tab {
        tab_id: TabId,
    },
    Leaf {
        leaf_id: LeafId,
    },
    ExitedLeaf {
        leaf_id: LeafId,
    },
    OtherTabs {
        anchor_id: TabId,
    },
    TabsToRight {
        anchor_id: TabId,
    },
    Space {
        space_id: String,
    },
    Window,
    DeletedPaths {
        env: WorkspaceEnv,
        paths: Vec<String>,
        dirty: bool,
    },
}

#[derive(Clone, Copy, Debug)]
pub struct ClosePolicy {
    pub confirm_running_terminal: bool,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize, Type)]
#[serde(rename_all = "camelCase")]
pub enum LossKind {
    /// An agent in the middle of its work.
    Working,
    /// An agent that waits for the person to decide.
    Waiting,
    /// An open agent that Terax could not continue later.
    Session,
    Process,
    /// Unsaved changes in an editor.
    File,
    /// The Terax assistant is answering.
    Answer,
    /// Results that wait for room on the disk.
    Unsaved,
}

/// One thing that ends for good when Terax quits.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize, Type)]
#[serde(rename_all = "camelCase")]
pub struct Loss {
    pub kind: LossKind,
    /// A title, a program or a file, when Terax knows one.
    pub name: Option<String>,
    /// The agent, such as "claude".
    pub agent: Option<String>,
    /// The folder it is in, to tell two apart.
    pub folder: Option<String>,
    /// The pane or the tab it belongs to.
    pub leaf_id: Option<LeafId>,
    pub tab_id: Option<TabId>,
}

impl Loss {
    /// The person has already agreed to lose this. Its title may have changed.
    pub fn agreed(&self, confirmed: &[Self]) -> bool {
        confirmed.iter().any(|c| {
            (c.leaf_id, c.tab_id) == (self.leaf_id, self.tab_id)
                && (self.leaf_id.is_some() || c.kind == self.kind)
        })
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize, Type)]
#[serde(rename_all = "camelCase")]
pub struct ClosePlan {
    pub target: CloseTarget,
    pub close_tab_ids: Vec<TabId>,
    pub leaf_ids: Vec<LeafId>,
    pub dirty_tab_ids: Vec<TabId>,
    pub busy_leaf_ids: Vec<LeafId>,
    pub affected_space_ids: Vec<String>,
    pub close_window: bool,
    /// Only for the window. Everything else goes on or can be continued.
    pub losses: Vec<Loss>,
}

impl ClosePlan {
    pub fn requires_confirmation(&self) -> bool {
        !self.dirty_tab_ids.is_empty() || !self.busy_leaf_ids.is_empty() || !self.losses.is_empty()
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize, Type)]
#[serde(rename_all = "camelCase")]
pub struct CloseOutcome {
    pub dispose_leaf_ids: Vec<LeafId>,
    pub affected_space_ids: Vec<String>,
    pub close_window: bool,
}

fn same_members<T: PartialEq>(left: &[T], right: &[T]) -> bool {
    left.len() == right.len() && left.iter().all(|value| right.contains(value))
}

pub(crate) fn path_at_or_under(path: &str, root: &str) -> bool {
    crate::explorer::relative_to(&super::normalize_path(path), &super::normalize_path(root))
        .is_some()
}

impl ClosePlan {
    fn probe_foreground(
        &mut self,
        policy: ClosePolicy,
        foreground: &mut impl FnMut(LeafId) -> bool,
    ) {
        if policy.confirm_running_terminal {
            self.busy_leaf_ids = self
                .leaf_ids
                .iter()
                .copied()
                .filter(|id| foreground(*id))
                .collect();
        }
    }

    fn add_tab(&mut self, space: &Space, tab: &Tab) {
        if !self.affected_space_ids.contains(&space.meta.id) {
            self.affected_space_ids.push(space.meta.id.clone());
        }
        self.close_tab_ids.push(tab.id);
        match &tab.kind {
            TabKind::Terminal(terminal) => self.leaf_ids.extend(terminal.tree.leaf_ids()),
            TabKind::Editor { dirty: true, .. } => self.dirty_tab_ids.push(tab.id),
            _ => {}
        }
    }

    fn accepts(&self, current: &Self) -> bool {
        same_members(&current.close_tab_ids, &self.close_tab_ids)
            && same_members(&current.leaf_ids, &self.leaf_ids)
            && same_members(&current.affected_space_ids, &self.affected_space_ids)
            && current.close_window == self.close_window
            && current
                .dirty_tab_ids
                .iter()
                .all(|id| self.dirty_tab_ids.contains(id))
            && current
                .busy_leaf_ids
                .iter()
                .all(|id| self.busy_leaf_ids.contains(id))
    }
}

impl Workspace {
    pub fn close_target_for_exited_leaf(
        &self,
        leaf_id: LeafId,
    ) -> Result<CloseTarget, WorkspaceError> {
        let (space, tab) = self.leaf_location(leaf_id)?;
        let TabKind::Terminal(terminal) = &self.spaces[space].tabs[tab].kind else {
            unreachable!()
        };
        if matches!(terminal.tree, super::PaneNode::Leaf { .. })
            && self
                .spaces
                .iter()
                .map(|space| space.tabs.len())
                .sum::<usize>()
                == 1
        {
            Ok(CloseTarget::Window)
        } else {
            Ok(CloseTarget::Leaf { leaf_id })
        }
    }

    pub fn close_plan(
        &self,
        target: CloseTarget,
        policy: ClosePolicy,
        mut foreground: impl FnMut(LeafId) -> bool,
    ) -> Result<ClosePlan, WorkspaceError> {
        let mut plan = ClosePlan {
            target: target.clone(),
            close_tab_ids: Vec::new(),
            leaf_ids: Vec::new(),
            dirty_tab_ids: Vec::new(),
            busy_leaf_ids: Vec::new(),
            affected_space_ids: Vec::new(),
            close_window: false,
            losses: Vec::new(),
        };
        match target {
            CloseTarget::Tab { tab_id } => {
                let (space, index) = self.tab_location(tab_id)?;
                let space = &self.spaces[space];
                let tab = &space.tabs[index];
                if space.tabs.len() == 1 && !matches!(tab.kind, TabKind::GitHistory { .. }) {
                    return Err(WorkspaceError::LastTab);
                }
                plan.add_tab(space, tab);
            }
            CloseTarget::Leaf { leaf_id } | CloseTarget::ExitedLeaf { leaf_id } => {
                let (space, tab) = self.leaf_location(leaf_id)?;
                let space = &self.spaces[space];
                let tab = &space.tabs[tab];
                let TabKind::Terminal(terminal) = &tab.kind else {
                    unreachable!()
                };
                if terminal.tree.leaf_ids().len() == 1 {
                    if matches!(target, CloseTarget::ExitedLeaf { .. }) {
                        plan.close_window =
                            self.close_target_for_exited_leaf(leaf_id)? == CloseTarget::Window;
                    } else if space.tabs.len() == 1 {
                        return Err(WorkspaceError::LastTab);
                    }
                    plan.add_tab(space, tab);
                } else {
                    plan.leaf_ids.push(leaf_id);
                    plan.affected_space_ids.push(space.meta.id.clone());
                }
            }
            CloseTarget::OtherTabs { anchor_id } | CloseTarget::TabsToRight { anchor_id } => {
                let (space, anchor) = self.tab_location(anchor_id)?;
                let space = &self.spaces[space];
                let group = space.group(anchor_id);
                for (index, tab) in space.tabs.iter().enumerate() {
                    if (index > anchor
                        || (index < anchor && matches!(target, CloseTarget::OtherTabs { .. })))
                        && group.is_some_and(|group| group.members(anchor_id).contains(&tab.id))
                    {
                        plan.add_tab(space, tab);
                    }
                }
            }
            CloseTarget::Space { space_id } => {
                let space = &self.spaces[self.space_index(&space_id)?];
                if self.spaces.len() == 1 {
                    return Err(WorkspaceError::LastSpace);
                }
                plan.affected_space_ids.push(space_id);
                for tab in &space.tabs {
                    plan.add_tab(space, tab);
                }
            }
            CloseTarget::Window => {
                plan.close_window = true;
                for space in &self.spaces {
                    for tab in &space.tabs {
                        plan.add_tab(space, tab);
                    }
                }
            }
            CloseTarget::DeletedPaths { env, paths, dirty } => {
                if paths
                    .iter()
                    .any(|path| path.is_empty() || path.contains('\0'))
                {
                    return Err(WorkspaceError::InvalidValue);
                }
                for space in self.spaces.iter().filter(|space| space.meta.env == env) {
                    for tab in &space.tabs {
                        let path = match &tab.kind {
                            TabKind::Editor {
                                path,
                                dirty: tab_dirty,
                                ..
                            } if dirty == *tab_dirty => path,
                            TabKind::Markdown { path, .. } if !dirty => path,
                            _ => continue,
                        };
                        if paths.iter().any(|deleted| path_at_or_under(path, deleted)) {
                            plan.add_tab(space, tab);
                        }
                    }
                }
            }
        }
        plan.probe_foreground(policy, &mut foreground);
        Ok(plan)
    }

    /// Whether a tab in any space has a terminal or a file in `folder`.
    pub fn uses_folder(&self, env: &WorkspaceEnv, folder: &str) -> bool {
        let inside = |path: &str| path_at_or_under(path, folder);
        self.spaces
            .iter()
            .filter(|space| space.meta.env == *env)
            .flat_map(|space| &space.tabs)
            .any(|tab| match &tab.kind {
                TabKind::Terminal(terminal) => terminal.tree.leaf_ids().into_iter().any(|leaf| {
                    let cwd = terminal.tree.leaf_cwd(leaf).or(terminal.cwd.as_deref());
                    cwd.is_some_and(inside)
                }),
                TabKind::Editor { path, .. } | TabKind::Markdown { path, .. } => inside(path),
                _ => false,
            })
    }

    pub fn apply_close(
        &mut self,
        confirmed: ClosePlan,
        policy: ClosePolicy,
        foreground: impl FnMut(LeafId) -> bool,
    ) -> Result<CloseOutcome, WorkspaceError> {
        let mut foreground = foreground;
        let mut approved_scope = confirmed.clone();
        let current = match confirmed.target {
            CloseTarget::OtherTabs { anchor_id } | CloseTarget::TabsToRight { anchor_id } => {
                let (space, _) = self.tab_location(anchor_id)?;
                let space = &self.spaces[space];
                let mut current = ClosePlan {
                    target: confirmed.target.clone(),
                    close_tab_ids: Vec::new(),
                    leaf_ids: Vec::new(),
                    dirty_tab_ids: Vec::new(),
                    busy_leaf_ids: Vec::new(),
                    affected_space_ids: Vec::new(),
                    close_window: false,
                    losses: Vec::new(),
                };
                if confirmed.affected_space_ids.contains(&space.meta.id) {
                    let group = space.group(anchor_id);
                    for tab in &space.tabs {
                        if tab.id != anchor_id
                            && confirmed.close_tab_ids.contains(&tab.id)
                            && group.is_some_and(|group| group.members(anchor_id).contains(&tab.id))
                        {
                            current.add_tab(space, tab);
                        }
                    }
                }
                current.probe_foreground(policy, &mut foreground);
                approved_scope
                    .close_tab_ids
                    .clone_from(&current.close_tab_ids);
                approved_scope
                    .affected_space_ids
                    .clone_from(&current.affected_space_ids);
                approved_scope
                    .leaf_ids
                    .retain(|leaf| current.leaf_ids.contains(leaf));
                current
            }
            _ => self.close_plan(confirmed.target.clone(), policy, foreground)?,
        };
        if !approved_scope.accepts(&current) {
            return Err(WorkspaceError::StaleClosePlan);
        }

        let ClosePlan {
            target,
            close_tab_ids,
            leaf_ids,
            mut affected_space_ids,
            close_window,
            ..
        } = current;
        match target {
            _ if close_window => {}
            CloseTarget::Leaf { leaf_id } | CloseTarget::ExitedLeaf { leaf_id }
                if close_tab_ids.is_empty() =>
            {
                let (space, tab) = self.leaf_location(leaf_id)?;
                let TabKind::Terminal(terminal) = &mut self.spaces[space].tabs[tab].kind else {
                    unreachable!()
                };
                terminal.close_leaf(leaf_id);
            }
            CloseTarget::Space { ref space_id } => {
                self.close_space(space_id, &mut affected_space_ids)?;
            }
            _ => self.close_tabs(&target, &close_tab_ids)?,
        }
        if !close_window
            && (!close_tab_ids.is_empty() || matches!(target, CloseTarget::Space { .. }))
        {
            self.prune_tab_order();
        }
        Ok(CloseOutcome {
            dispose_leaf_ids: if close_window { Vec::new() } else { leaf_ids },
            affected_space_ids,
            close_window,
        })
    }

    fn leaf_location(&self, leaf: LeafId) -> Result<(usize, usize), WorkspaceError> {
        self.spaces
            .iter()
            .enumerate()
            .find_map(|(space_index, space)| {
                space.tabs.iter().position(|tab| {
                matches!(&tab.kind, TabKind::Terminal(terminal) if terminal.tree.has_leaf(leaf))
            }).map(|tab_index| (space_index, tab_index))
            })
            .ok_or(WorkspaceError::InvalidValue)
    }

    fn close_space(
        &mut self,
        id: &str,
        affected_space_ids: &mut Vec<String>,
    ) -> Result<(), WorkspaceError> {
        let remove = self.space_index(id)?;
        if self.active_id.as_deref() == Some(id) {
            let fallback = &self.spaces[usize::from(remove == 0)];
            let fallback_id = fallback.meta.id.clone();
            let fallback_index = self.space_index(&fallback_id)?;
            if self.spaces[fallback_index].tabs.is_empty() {
                let cwd = self.spaces[fallback_index].meta.root.clone();
                let terminal = self.fresh_terminal(cwd, false, false, true)?;
                self.spaces[fallback_index].tabs.push(terminal);
            }
            self.switch_space(&fallback_id)?;
            affected_space_ids.push(fallback_id);
        }
        self.spaces.remove(remove);
        self.space_mru.retain(|space_id| space_id != id);
        Ok(())
    }

    fn close_tabs(
        &mut self,
        target: &CloseTarget,
        close_ids: &[TabId],
    ) -> Result<(), WorkspaceError> {
        if close_ids.is_empty() {
            return Ok(());
        }

        let mut replacements = Vec::new();
        for index in 0..self.spaces.len() {
            let space = &self.spaces[index];
            if space.tabs.is_empty() || !space.tabs.iter().all(|tab| close_ids.contains(&tab.id)) {
                continue;
            }
            let (cwd, replaced_id) = match (&space.tabs[0].kind, target) {
                (TabKind::GitHistory { repo_root }, CloseTarget::Tab { .. }) => {
                    (Some(repo_root.clone()), Some(space.tabs[0].id))
                }
                _ => (space.meta.root.clone(), None),
            };
            let tab = self.fresh_terminal(cwd, false, false, true)?;
            replacements.push((index, tab, replaced_id));
        }

        let anchor = match *target {
            CloseTarget::OtherTabs { anchor_id } | CloseTarget::TabsToRight { anchor_id } => {
                Some(anchor_id)
            }
            _ => None,
        };
        for space in &mut self.spaces {
            if let Some(active) = space.active_tab_id.filter(|id| close_ids.contains(id)) {
                let index = space
                    .tabs
                    .iter()
                    .position(|tab| tab.id == active)
                    .expect("valid active tab");
                let next = anchor.or_else(|| space.fallback(index, close_ids));
                if let Some(next) = next {
                    if self.active_id.as_deref() == Some(&space.meta.id) {
                        space.select_tab(next);
                    } else {
                        space.remember_tab(next);
                    }
                } else {
                    space.active_tab_id = None;
                }
            }
            space.tabs.retain(|tab| !close_ids.contains(&tab.id));
            space.remove_members(close_ids);
            if self.active_id.as_deref() == Some(&space.meta.id) {
                space.warm_visible();
            }
            space.tab_mru.retain(|id| !close_ids.contains(id));
        }
        for (index, replacement, replaced_id) in replacements {
            let id = replacement.id;
            if let Some(replaced_id) = replaced_id {
                self.replace_tab_order(replaced_id, id);
            }
            let space = &mut self.spaces[index];
            space.tabs.push(replacement);
            if self.active_id.as_deref() == Some(&space.meta.id) {
                space.select_tab(id);
            } else {
                space.remember_tab(id);
            }
        }
        Ok(())
    }
}

#[cfg(test)]
#[path = "tests/close.rs"]
mod tests;
