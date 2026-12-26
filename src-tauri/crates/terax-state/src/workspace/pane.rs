use serde::{Deserialize, Serialize};
use specta::Type;
use specta_typescript::Number;

use super::{LeafId, TabId, TabKind, Workspace, WorkspaceError};

pub const MAX_PANES_PER_TAB: usize = 4;

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, Type)]
#[serde(rename_all = "camelCase")]
pub struct TerminalTab {
    pub tree: PaneNode,
    pub active_leaf_id: LeafId,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub last_focus_request: Option<u32>,
    pub cwd: Option<String>,
    pub blocks: bool,
    pub private: bool,
    pub custom_title: Option<String>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize, Type)]
#[serde(rename_all = "camelCase")]
pub enum SplitDir {
    Row,
    Col,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize, Type)]
#[serde(rename_all = "camelCase")]
pub enum PaneDirection {
    Left,
    Right,
    Up,
    Down,
}

/// The agent session of a pane, saved so the same one can continue later.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize, Type)]
#[serde(rename_all = "camelCase")]
pub struct PaneAgent {
    /// "claude:<session>" or "codex:<thread>", exact and proven.
    pub key: String,
    /// The person asked to continue it. The pane does so once its shell is ready.
    pub wanted: bool,
    /// Open in this terminal now, so there is nothing to come back to.
    #[serde(skip)]
    pub here: bool,
}

impl PaneAgent {
    pub(super) fn ended(key: String) -> Option<Self> {
        let (provider, id) = key.split_once(':')?;
        let valid = matches!(provider, "claude" | "codex")
            && (1..=128).contains(&id.len())
            && id.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'-');
        valid.then_some(Self {
            key,
            wanted: false,
            here: false,
        })
    }

    fn hidden(agent: &Option<Self>) -> bool {
        agent.as_ref().is_none_or(|a| a.here)
    }
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, Type)]
#[serde(
    tag = "kind",
    rename_all = "camelCase",
    rename_all_fields = "camelCase"
)]
pub enum PaneNode {
    Leaf {
        id: LeafId,
        slot_id: Option<LeafId>,
        cwd: Option<String>,
        #[serde(default, skip_serializing_if = "PaneAgent::hidden")]
        agent: Option<PaneAgent>,
    },
    Split {
        id: LeafId,
        dir: SplitDir,
        children: Vec<PaneNode>,
        ratios: Vec<f64>,
    },
}

#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize, Type)]
#[serde(rename_all = "camelCase")]
pub struct PaneBounds {
    pub id: LeafId,
    #[specta(type = Number)]
    pub left: f64,
    #[specta(type = Number)]
    pub right: f64,
    #[specta(type = Number)]
    pub top: f64,
    #[specta(type = Number)]
    pub bottom: f64,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, Type)]
#[serde(
    tag = "kind",
    rename_all = "camelCase",
    rename_all_fields = "camelCase"
)]
pub enum PaneAction {
    Split {
        direction: SplitDir,
    },
    Focus {
        leaf_id: LeafId,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        request_id: Option<u32>,
    },
    Cycle {
        forward: bool,
    },
    Swap {
        direction: PaneDirection,
        bounds: Option<Vec<PaneBounds>>,
    },
    Resize {
        split_id: LeafId,
        #[specta(type = Vec<Number>)]
        ratios: Vec<f64>,
    },
    SetCwd {
        leaf_id: LeafId,
        cwd: String,
    },
}

pub(crate) fn equal_ratios(count: usize) -> Vec<f64> {
    vec![1.0 / count as f64; count]
}

pub(crate) fn normalized_ratios(ratios: &[f64], count: usize) -> Option<Vec<f64>> {
    if ratios.len() != count
        || ratios
            .iter()
            .any(|value| !value.is_finite() || *value <= 0.0)
    {
        return None;
    }
    let sum: f64 = ratios.iter().sum();
    if !sum.is_finite() {
        return None;
    }
    let normalized: Vec<_> = ratios.iter().map(|ratio| ratio / sum).collect();
    normalized
        .iter()
        .all(|ratio| *ratio > 0.0)
        .then_some(normalized)
}

impl PaneNode {
    pub fn leaf(id: LeafId, cwd: Option<String>) -> Self {
        Self::Leaf {
            id,
            slot_id: None,
            cwd,
            agent: None,
        }
    }

    pub fn first_leaf_slot_id(&self) -> LeafId {
        match self {
            Self::Leaf { id, slot_id, .. } => slot_id.unwrap_or(*id),
            Self::Split { children, .. } => children[0].first_leaf_slot_id(),
        }
    }

    pub fn leaf_ids(&self) -> Vec<LeafId> {
        match self {
            Self::Leaf { id, .. } => vec![*id],
            Self::Split { children, .. } => children.iter().flat_map(Self::leaf_ids).collect(),
        }
    }

    pub fn has_leaf(&self, id: LeafId) -> bool {
        match self {
            Self::Leaf { id: current, .. } => *current == id,
            Self::Split { children, .. } => children.iter().any(|child| child.has_leaf(id)),
        }
    }

    pub fn leaf_cwd(&self, target: LeafId) -> Option<&str> {
        match self {
            Self::Leaf { id, cwd, .. } if *id == target => cwd.as_deref(),
            Self::Leaf { .. } => None,
            Self::Split { children, .. } => {
                children.iter().find_map(|child| child.leaf_cwd(target))
            }
        }
    }

    fn leaf_agent(&self, target: LeafId) -> Option<&PaneAgent> {
        match self {
            Self::Leaf { id, agent, .. } if *id == target => agent.as_ref(),
            Self::Leaf { .. } => None,
            Self::Split { children, .. } => {
                children.iter().find_map(|child| child.leaf_agent(target))
            }
        }
    }

    fn leaf_agent_mut(&mut self, target: LeafId) -> Option<&mut Option<PaneAgent>> {
        match self {
            Self::Leaf { id, agent, .. } => (*id == target).then_some(agent),
            Self::Split { children, .. } => children
                .iter_mut()
                .find_map(|child| child.leaf_agent_mut(target)),
        }
    }

    fn set_leaf_cwd(&mut self, target: LeafId, cwd: &str) -> bool {
        match self {
            Self::Leaf { id, cwd: path, .. } if *id == target => {
                if path.as_deref() != Some(cwd) {
                    *path = Some(cwd.to_owned());
                }
                true
            }
            Self::Leaf { .. } => false,
            Self::Split { children, .. } => children
                .iter_mut()
                .any(|child| child.set_leaf_cwd(target, cwd)),
        }
    }

    pub(super) fn split_leaf(
        &mut self,
        target: LeafId,
        split_id: LeafId,
        leaf: Self,
        direction: SplitDir,
    ) {
        let ratios = self.place_leaf(target, split_id, leaf, direction, false);
        *ratios = equal_ratios(ratios.len());
    }

    // The new leaf takes half of the target and leaves its neighbours alone.
    pub(super) fn place_leaf(
        &mut self,
        target: LeafId,
        split_id: LeafId,
        leaf: Self,
        direction: SplitDir,
        before: bool,
    ) -> &mut Vec<f64> {
        match self {
            Self::Split {
                dir,
                children,
                ratios,
                ..
            } => {
                let index = children
                    .iter()
                    .position(|child| child.has_leaf(target))
                    .expect("validated target leaf");
                if *dir == direction && matches!(children[index], Self::Leaf { .. }) {
                    children.insert(index + usize::from(!before), leaf);
                    ratios[index] /= 2.0;
                    ratios.insert(index, ratios[index]);
                    ratios
                } else {
                    children[index].place_leaf(target, split_id, leaf, direction, before)
                }
            }
            Self::Leaf { .. } => {
                let mut children = vec![self.clone(), leaf];
                if before {
                    children.reverse();
                }
                *self = Self::Split {
                    id: split_id,
                    dir: direction,
                    children,
                    ratios: equal_ratios(2),
                };
                let Self::Split { ratios, .. } = self else {
                    unreachable!()
                };
                ratios
            }
        }
    }

    pub(crate) fn remove_leaf(self, target: LeafId) -> Option<Self> {
        match self {
            Self::Leaf { id, .. } => (id != target).then_some(self),
            Self::Split {
                id,
                dir,
                children,
                ratios,
            } => {
                let mut surviving_ratios = Vec::with_capacity(children.len());
                let mut children: Vec<_> = children
                    .into_iter()
                    .zip(ratios)
                    .filter_map(|(child, ratio)| {
                        let child = child.remove_leaf(target)?;
                        surviving_ratios.push(ratio);
                        Some(child)
                    })
                    .collect();
                match children.len() {
                    0 => None,
                    1 => children.pop(),
                    count => {
                        let ratios = normalized_ratios(&surviving_ratios, count)
                            .unwrap_or_else(|| equal_ratios(count));
                        Some(Self::Split {
                            id,
                            dir,
                            children,
                            ratios,
                        })
                    }
                }
            }
        }
    }

    fn sibling_leaf(&self, target: LeafId) -> Option<LeafId> {
        let Self::Split { children, .. } = self else {
            return None;
        };
        if let Some(index) = children
            .iter()
            .position(|child| matches!(child, Self::Leaf { id, .. } if *id == target))
        {
            let sibling = children.get(index + 1).or_else(|| {
                index
                    .checked_sub(1)
                    .and_then(|previous| children.get(previous))
            })?;
            return sibling.leaf_ids().first().copied();
        }

        children.iter().find_map(|child| child.sibling_leaf(target))
    }

    pub(super) fn split_ratios_mut(&mut self, split_id: LeafId) -> Option<&mut Vec<f64>> {
        let Self::Split {
            id,
            children,
            ratios,
            ..
        } = self
        else {
            return None;
        };
        if *id == split_id {
            return Some(ratios);
        }
        children
            .iter_mut()
            .find_map(|child| child.split_ratios_mut(split_id))
    }

    fn collect_bounds(&self, bounds: PaneBounds, leaves: &mut Vec<PaneBounds>) {
        match self {
            Self::Leaf { id, .. } => leaves.push(PaneBounds { id: *id, ..bounds }),
            Self::Split {
                dir,
                children,
                ratios,
                ..
            } => {
                let mut offset = 0.0;
                for (child, ratio) in children.iter().zip(ratios) {
                    let end = offset + ratio;
                    let bounds = match dir {
                        SplitDir::Row => {
                            let width = bounds.right - bounds.left;
                            PaneBounds {
                                left: bounds.left + width * offset,
                                right: bounds.left + width * end,
                                ..bounds
                            }
                        }
                        SplitDir::Col => {
                            let height = bounds.bottom - bounds.top;
                            PaneBounds {
                                top: bounds.top + height * offset,
                                bottom: bounds.top + height * end,
                                ..bounds
                            }
                        }
                    };
                    child.collect_bounds(bounds, leaves);
                    offset = end;
                }
            }
        }
    }

    pub(super) fn directional_swap(
        &mut self,
        active: LeafId,
        direction: PaneDirection,
        bounds: Option<Vec<PaneBounds>>,
    ) {
        let ids = self.leaf_ids();
        let mut bounds = bounds.unwrap_or_default();
        bounds.retain(|bound| ids.contains(&bound.id) && bound.valid());
        if bounds.len() != ids.len()
            || !ids
                .iter()
                .all(|id| bounds.iter().any(|bound| bound.id == *id))
        {
            bounds.clear();
            self.collect_bounds(
                PaneBounds {
                    id: active,
                    left: 0.0,
                    right: 1.0,
                    top: 0.0,
                    bottom: 1.0,
                },
                &mut bounds,
            );
        }
        let Some(target) = directional_target(&bounds, active, direction) else {
            return;
        };
        let active_cwd = self.leaf_cwd(active).map(str::to_owned);
        let target_cwd = self.leaf_cwd(target).map(str::to_owned);
        self.swap_leaf_slots(
            (active, active_cwd.as_deref()),
            (target, target_cwd.as_deref()),
        );
        // The swap moved each id to the other place, its agent follows.
        let first = self.leaf_agent_mut(active).and_then(Option::take);
        let second = self.leaf_agent_mut(target).and_then(Option::take);
        for (leaf, agent) in [(active, second), (target, first)] {
            if let Some(slot) = self.leaf_agent_mut(leaf) {
                *slot = agent;
            }
        }
    }

    fn swap_leaf_slots(&mut self, first: (LeafId, Option<&str>), second: (LeafId, Option<&str>)) {
        match self {
            Self::Leaf {
                id, slot_id, cwd, ..
            } => {
                let replacement = if *id == first.0 {
                    second
                } else if *id == second.0 {
                    first
                } else {
                    return;
                };
                *slot_id = Some(slot_id.unwrap_or(*id));
                *id = replacement.0;
                *cwd = replacement.1.map(str::to_owned);
            }
            Self::Split { children, .. } => {
                for child in children {
                    child.swap_leaf_slots(first, second);
                }
            }
        }
    }
}

impl PaneBounds {
    fn valid(&self) -> bool {
        [self.left, self.right, self.top, self.bottom]
            .iter()
            .all(|value| value.is_finite())
            && self.right > self.left
            && self.bottom > self.top
            && (self.right - self.left).is_finite()
            && (self.bottom - self.top).is_finite()
    }

    fn axes(self, horizontal: bool) -> ((f64, f64), (f64, f64)) {
        let x = (self.left, self.right);
        let y = (self.top, self.bottom);
        if horizontal {
            (x, y)
        } else {
            (y, x)
        }
    }
}

fn directional_target(
    bounds: &[PaneBounds],
    active: LeafId,
    direction: PaneDirection,
) -> Option<LeafId> {
    let horizontal = matches!(direction, PaneDirection::Left | PaneDirection::Right);
    let forward = matches!(direction, PaneDirection::Right | PaneDirection::Down);
    let (axis, cross) = bounds
        .iter()
        .find(|bound| bound.id == active)?
        .axes(horizontal);
    let center = |(start, end): (f64, f64)| start.midpoint(end);
    let active_center = center(axis);
    bounds
        .iter()
        .filter_map(|bound| {
            let (candidate_axis, candidate_cross) = bound.axes(horizontal);
            if bound.id == active || candidate_cross.0 >= cross.1 || candidate_cross.1 <= cross.0 {
                return None;
            }
            let candidate_center = center(candidate_axis);
            let delta = candidate_center - active_center;
            let ahead = if forward { delta > 0.0 } else { delta < 0.0 };
            let distance = if ahead {
                delta.abs()
            } else if forward {
                candidate_center
            } else {
                -candidate_center
            };
            Some((
                bound.id,
                !ahead,
                distance,
                (center(candidate_cross) - center(cross)).abs(),
            ))
        })
        .min_by(|a, b| {
            a.1.cmp(&b.1)
                .then_with(|| a.2.total_cmp(&b.2))
                .then_with(|| a.3.total_cmp(&b.3))
        })
        .map(|candidate| candidate.0)
}

impl TerminalTab {
    fn focus(&mut self, leaf: LeafId) {
        self.active_leaf_id = leaf;
        if let Some(cwd) = self.tree.leaf_cwd(leaf) {
            self.cwd = Some(cwd.to_owned());
        }
    }

    pub(crate) fn close_leaf(&mut self, leaf: LeafId) {
        let next = self.tree.sibling_leaf(leaf);
        self.tree = self
            .tree
            .clone()
            .remove_leaf(leaf)
            .expect("tab retains a leaf");
        if self.active_leaf_id == leaf {
            self.focus(next.unwrap_or_else(|| self.tree.leaf_ids()[0]));
        }
    }
}

impl Workspace {
    pub fn pane_cwd_matches(&self, tab_id: TabId, leaf_id: LeafId, cwd: &str) -> bool {
        let Ok((space, tab)) = self.tab_location(tab_id) else {
            return false;
        };
        matches!(
            &self.spaces[space].tabs[tab].kind,
            TabKind::Terminal(terminal)
                if terminal.tree.leaf_cwd(leaf_id) == Some(cwd)
                    && (terminal.active_leaf_id != leaf_id || terminal.cwd.as_deref() == Some(cwd))
        )
    }

    fn pane_agent_mut(&mut self, leaf: LeafId) -> Option<&mut Option<PaneAgent>> {
        self.spaces
            .iter_mut()
            .flat_map(|space| &mut space.tabs)
            .find_map(|tab| match &mut tab.kind {
                TabKind::Terminal(terminal) => terminal.tree.leaf_agent_mut(leaf),
                _ => None,
            })
    }

    pub fn pane_agent(&self, leaf: LeafId) -> Option<&PaneAgent> {
        self.spaces
            .iter()
            .flat_map(|space| &space.tabs)
            .find_map(|tab| match &tab.kind {
                TabKind::Terminal(terminal) => terminal.tree.leaf_agent(leaf),
                _ => None,
            })
    }

    /// Record the session that runs in a pane, or that none does any more.
    /// Reports whether anything changed.
    pub fn agent_running(&mut self, leaf: LeafId, key: Option<&str>) -> bool {
        let Some(slot) = self.pane_agent_mut(leaf) else {
            return false;
        };
        let next = match key {
            Some(key) => PaneAgent::ended(key.into()).map(|a| PaneAgent { here: true, ..a }),
            // An agent from an earlier run is still waiting to be continued.
            None if slot.as_ref().is_some_and(|a| !a.here) => return false,
            None => None,
        };
        let changed = *slot != next;
        *slot = next;
        changed
    }

    /// Its terminal went away with the agent in it.
    pub fn agent_interrupted(&mut self, leaf: LeafId) -> bool {
        let Some(Some(agent)) = self.pane_agent_mut(leaf) else {
            return false;
        };
        std::mem::replace(&mut agent.here, false)
    }

    /// The request is taken once, so coming back to the pane starts nothing.
    pub fn take_wanted(&mut self, leaf: LeafId) -> bool {
        match self.pane_agent_mut(leaf) {
            Some(Some(agent)) => std::mem::take(&mut agent.wanted),
            _ => false,
        }
    }

    pub fn forget_pane_agent(&mut self, leaf: LeafId) -> bool {
        self.pane_agent_mut(leaf)
            .and_then(|slot| slot.take_if(|a| !a.here))
            .is_some()
    }

    /// The pane that still offers this ended session.
    pub fn ended_agent_pane(&self, key: &str) -> Option<(TabId, LeafId)> {
        self.spaces.iter().flat_map(|s| &s.tabs).find_map(|tab| {
            let TabKind::Terminal(terminal) = &tab.kind else {
                return None;
            };
            let leaf = terminal.tree.leaf_ids().into_iter().find(|leaf| {
                terminal
                    .tree
                    .leaf_agent(*leaf)
                    .is_some_and(|a| !a.here && a.key == key)
            })?;
            Some((tab.id, leaf))
        })
    }

    pub fn want_pane_agent(&mut self, key: &str) -> Option<(TabId, LeafId)> {
        let found = self.ended_agent_pane(key)?;
        if let Some(Some(agent)) = self.pane_agent_mut(found.1) {
            agent.wanted = true;
        }
        Some(found)
    }

    pub fn apply_pane(
        &mut self,
        tab_id: TabId,
        action: PaneAction,
    ) -> Result<Option<LeafId>, WorkspaceError> {
        let (space, tab) = self.tab_location(tab_id)?;
        let terminal = match &self.spaces[space].tabs[tab].kind {
            TabKind::Terminal(terminal) => terminal,
            _ => return Err(WorkspaceError::WrongTabKind),
        };
        let new_ids = if matches!(&action, PaneAction::Split { .. }) {
            if terminal.blocks
                || terminal.tree.leaf_ids().len() >= self.spaces[space].pane_capacity(tab_id)
            {
                return Err(WorkspaceError::InvalidValue);
            }
            Some((self.alloc_leaf_id()?, self.alloc_leaf_id()?))
        } else {
            None
        };
        let TabKind::Terminal(terminal) = &mut self.spaces[space].tabs[tab].kind else {
            unreachable!("validated terminal tab");
        };
        match action {
            PaneAction::Split { direction } => {
                let (split_id, leaf_id) = new_ids.expect("split IDs allocated");
                let new_leaf = PaneNode::leaf(leaf_id, terminal.cwd.clone());
                terminal
                    .tree
                    .split_leaf(terminal.active_leaf_id, split_id, new_leaf, direction);
                terminal.active_leaf_id = leaf_id;
                return Ok(Some(leaf_id));
            }
            PaneAction::Focus {
                leaf_id,
                request_id,
            } => {
                if request_id.is_some() && request_id <= terminal.last_focus_request {
                    return Ok(None);
                }
                if !terminal.tree.has_leaf(leaf_id) {
                    return Err(WorkspaceError::InvalidValue);
                }
                terminal.last_focus_request = request_id.or(terminal.last_focus_request);
                terminal.focus(leaf_id);
            }
            PaneAction::Cycle { forward } => {
                let ids = terminal.tree.leaf_ids();
                let current = ids
                    .iter()
                    .position(|id| *id == terminal.active_leaf_id)
                    .expect("valid active leaf");
                let step = if forward { 1 } else { ids.len() - 1 };
                terminal.focus(ids[(current + step) % ids.len()]);
            }
            PaneAction::Swap { direction, bounds } => {
                terminal
                    .tree
                    .directional_swap(terminal.active_leaf_id, direction, bounds);
            }
            PaneAction::Resize { split_id, ratios } => {
                let current = terminal
                    .tree
                    .split_ratios_mut(split_id)
                    .ok_or(WorkspaceError::InvalidValue)?;
                *current = normalized_ratios(&ratios, current.len())
                    .ok_or(WorkspaceError::InvalidValue)?;
            }
            PaneAction::SetCwd { leaf_id, cwd } => {
                if cwd.contains('\0') || !terminal.tree.set_leaf_cwd(leaf_id, &cwd) {
                    return Err(WorkspaceError::InvalidValue);
                }
                if terminal.active_leaf_id == leaf_id && terminal.cwd.as_deref() != Some(&cwd) {
                    terminal.cwd = Some(cwd);
                }
            }
        }
        Ok(None)
    }
}

pub(crate) fn create_agent_pane_plan(
    instances: u8,
    mut alloc: impl FnMut() -> Result<LeafId, WorkspaceError>,
    cwd: Option<String>,
) -> Result<PaneNode, WorkspaceError> {
    if !(1..=MAX_PANES_PER_TAB).contains(&usize::from(instances)) {
        return Err(WorkspaceError::InvalidValue);
    }
    let mut leaves = (0..instances)
        .map(|_| alloc().map(|id| PaneNode::leaf(id, cwd.clone())))
        .collect::<Result<Vec<_>, _>>()?
        .into_iter();
    let mut split = |dir, children: Vec<_>| {
        let ratios = equal_ratios(children.len());
        alloc().map(|id| PaneNode::Split {
            id,
            dir,
            children,
            ratios,
        })
    };
    let first = leaves.next().expect("valid instance count");
    match instances {
        1 => Ok(first),
        2 => split(
            SplitDir::Row,
            std::iter::once(first).chain(leaves).collect(),
        ),
        3 => {
            let second = leaves.next().expect("valid instance count");
            let right = split(
                SplitDir::Col,
                std::iter::once(second).chain(leaves).collect(),
            )?;
            split(SplitDir::Row, vec![first, right])
        }
        4 => {
            let second = leaves.next().expect("valid instance count");
            let left = split(SplitDir::Col, vec![first, second])?;
            let right = split(SplitDir::Col, leaves.collect())?;
            split(SplitDir::Row, vec![left, right])
        }
        _ => unreachable!(),
    }
}

#[cfg(test)]
#[path = "tests/pane.rs"]
mod tests;
