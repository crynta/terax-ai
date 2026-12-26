use super::pane::{
    equal_ratios, normalized_ratios, PaneBounds, PaneDirection, SplitDir, MAX_PANES_PER_TAB,
};
use super::*;
use specta_typescript::Number;

#[derive(Clone, Debug, PartialEq, Serialize, Type)]
#[serde(rename_all = "camelCase")]
pub struct Card {
    pub tabs: Vec<TabId>,
    pub active_tab_id: TabId,
}

#[derive(Clone, Debug, PartialEq, Serialize, Type)]
#[serde(tag = "kind", rename_all = "camelCase")]
pub enum WorkspaceLayout {
    Card(Card),
    Split {
        id: u32,
        dir: SplitDir,
        children: Vec<WorkspaceLayout>,
        #[specta(type = Vec<Number>)]
        ratios: Vec<f64>,
    },
}

impl WorkspaceLayout {
    pub(super) fn card(&self, id: TabId) -> Option<&Card> {
        match self {
            Self::Card(card) => card.tabs.contains(&id).then_some(card),
            Self::Split { children, .. } => children.iter().find_map(|child| child.card(id)),
        }
    }

    pub(super) fn card_mut(&mut self, id: TabId) -> Option<&mut Card> {
        match self {
            Self::Card(card) => card.tabs.contains(&id).then_some(card),
            Self::Split { children, .. } => {
                children.iter_mut().find_map(|child| child.card_mut(id))
            }
        }
    }

    pub(super) fn visible(&self) -> Vec<TabId> {
        match self {
            Self::Card(card) => vec![card.active_tab_id],
            Self::Split { children, .. } => children.iter().flat_map(Self::visible).collect(),
        }
    }

    // Reuse pane geometry for split, swap and resize. The temporary leaves
    // identify whole cards by selection and never refer to a terminal session.
    fn geometry(&self) -> PaneNode {
        match self {
            Self::Card(card) => PaneNode::leaf(card.active_tab_id, None),
            Self::Split {
                id,
                dir,
                children,
                ratios,
            } => PaneNode::Split {
                id: *id,
                dir: *dir,
                children: children.iter().map(Self::geometry).collect(),
                ratios: ratios.clone(),
            },
        }
    }

    pub(super) fn from_geometry(node: PaneNode, card: &mut impl FnMut(TabId) -> Card) -> Self {
        match node {
            PaneNode::Leaf { id, .. } => Self::Card(card(id)),
            PaneNode::Split {
                id,
                dir,
                children,
                ratios,
            } => Self::Split {
                id,
                dir,
                children: children
                    .into_iter()
                    .map(|node| Self::from_geometry(node, card))
                    .collect(),
                ratios,
            },
        }
    }

    pub(super) fn retain(
        mut self,
        keep: impl Fn(TabId) -> bool + Copy,
        mru: &[TabId],
    ) -> Option<Self> {
        match &mut self {
            Self::Card(card) => {
                card.tabs.retain(|id| keep(*id));
                if !keep(card.active_tab_id) {
                    card.active_tab_id = mru
                        .iter()
                        .copied()
                        .find(|id| card.tabs.contains(id))
                        .or_else(|| card.tabs.first().copied())?;
                }
            }
            Self::Split {
                children, ratios, ..
            } => {
                let mut weights = Vec::new();
                *children = std::mem::take(children)
                    .into_iter()
                    .zip(ratios.iter())
                    .filter_map(|(child, ratio)| {
                        let child = child.retain(keep, mru)?;
                        weights.push(*ratio);
                        Some(child)
                    })
                    .collect();
                match children.len() {
                    0 => return None,
                    1 => return children.pop(),
                    n if n != ratios.len() => {
                        *ratios = normalized_ratios(&weights, n).unwrap_or_else(|| equal_ratios(n));
                    }
                    _ => {}
                }
            }
        }
        Some(self)
    }
}

impl TabGroup {
    pub(super) fn members(&self, id: TabId) -> &[TabId] {
        self.layout
            .as_ref()
            .and_then(|layout| layout.card(id))
            .map_or(&self.tabs, |card| &card.tabs)
    }

    pub(super) fn select(&mut self, id: TabId) {
        self.active_tab_id = id;
        if let Some(card) = self.layout.as_mut().and_then(|layout| layout.card_mut(id)) {
            card.active_tab_id = id;
        }
    }

    pub(super) fn retain_members(&mut self, keep: impl Fn(TabId) -> bool + Copy, mru: &[TabId]) {
        self.tabs.retain(|id| keep(*id));
        if self.tabs.is_empty() {
            return;
        }
        self.layout = self
            .layout
            .take()
            .and_then(|layout| layout.retain(keep, mru))
            .filter(|layout| matches!(layout, WorkspaceLayout::Split { .. }));
        if !keep(self.active_tab_id) {
            let visible = self.layout.as_ref().map(WorkspaceLayout::visible);
            let candidates = visible.as_ref().unwrap_or(&self.tabs);
            self.active_tab_id = mru
                .iter()
                .copied()
                .find(|id| candidates.contains(id))
                .unwrap_or(candidates[0]);
        }
    }

    pub(super) fn append(&mut self, anchor: TabId, id: TabId) -> TabId {
        let last = *self.members(anchor).last().expect("nonempty card");
        let index = self
            .tabs
            .iter()
            .position(|tab| *tab == last)
            .expect("live card");
        self.tabs.insert(index + 1, id);
        if let Some(card) = self
            .layout
            .as_mut()
            .and_then(|layout| layout.card_mut(anchor))
        {
            card.tabs.push(id);
        }
        last
    }
}

impl Space {
    // Any local tab may be focused later. Reserve the largest agent tree
    // in each other card so switching tabs never exceeds the pane limit.
    pub(super) fn reserved_panes(&self, group: &TabGroup, except: Option<TabId>) -> usize {
        let visible = group
            .layout
            .as_ref()
            .map_or_else(|| vec![group.active_tab_id], WorkspaceLayout::visible);
        visible
            .into_iter()
            .map(|id| {
                let members = group.members(id);
                if except.is_some_and(|tab| members.contains(&tab)) {
                    return 0;
                }
                self.tabs
                    .iter()
                    .filter_map(|tab| match &tab.kind {
                        TabKind::Terminal(terminal)
                            if matches!(terminal.tree, PaneNode::Split { .. })
                                && members.contains(&tab.id) =>
                        {
                            Some(terminal.tree.leaf_ids().len())
                        }
                        _ => None,
                    })
                    .max()
                    .unwrap_or(1)
            })
            .sum()
    }

    pub(super) fn pane_capacity(&self, id: TabId) -> usize {
        self.group(id).map_or(MAX_PANES_PER_TAB, |group| {
            MAX_PANES_PER_TAB.saturating_sub(self.reserved_panes(group, Some(id)))
        })
    }

    pub(super) fn warm_visible(&mut self) {
        let Some(layout) = self
            .active_tab_id
            .and_then(|id| self.group(id))
            .and_then(|group| group.layout.as_ref())
        else {
            return;
        };
        let visible = layout.visible();
        for tab in &mut self.tabs {
            if visible.contains(&tab.id) {
                tab.cold = false;
            }
        }
    }
}

impl Workspace {
    /// The focused tab and the selected tab of every other visible card.
    pub fn is_tab_visible(&self, tab_id: TabId) -> bool {
        self.visible_card(tab_id).is_ok()
    }

    pub(super) fn visible_card(&self, tab_id: TabId) -> Result<usize, WorkspaceError> {
        let (index, _) = self.tab_location(tab_id)?;
        let space = &self.spaces[index];
        let visible = space.active_tab_id == Some(tab_id)
            || space.group(tab_id).is_some_and(|group| {
                space.active_tab_id == Some(group.active_tab_id)
                    && group
                        .layout
                        .as_ref()
                        .is_some_and(|layout| layout.visible().contains(&tab_id))
            });
        if self.active_id() != Some(&space.meta.id) || !visible {
            return Err(WorkspaceError::InvalidValue);
        }
        Ok(index)
    }

    pub(super) fn split_card(
        &mut self,
        tab_id: TabId,
        direction: SplitDir,
        cwd: Option<String>,
    ) -> Result<TabId, WorkspaceError> {
        let index = self.visible_card(tab_id)?;
        let space = &self.spaces[index];
        let group = space.group(tab_id);
        let source = space
            .tabs
            .iter()
            .find(|tab| tab.id == tab_id)
            .expect("visible tab");
        let reserved = group.map_or_else(
            || match &source.kind {
                TabKind::Terminal(terminal) => terminal.tree.leaf_ids().len(),
                _ => 1,
            },
            |group| space.reserved_panes(group, None),
        );
        if source.private() || reserved >= MAX_PANES_PER_TAB {
            return Err(WorkspaceError::InvalidValue);
        }
        let layout = group
            .and_then(|group| group.layout.clone())
            .unwrap_or_else(|| {
                WorkspaceLayout::Card(Card {
                    tabs: group.map_or_else(|| vec![tab_id], |group| group.tabs.clone()),
                    active_tab_id: tab_id,
                })
            });
        self.next_id
            .checked_add(3)
            .ok_or(WorkspaceError::IdExhausted)?;
        let tab = self.fresh_terminal(cwd, false, false, false)?;
        let id = tab.id;
        let mut tree = layout.geometry();
        tree.split_leaf(
            tab_id,
            self.alloc_id()?,
            PaneNode::leaf(id, None),
            direction,
        );
        let split = WorkspaceLayout::from_geometry(tree, &mut |selected| {
            layout.card(selected).cloned().unwrap_or_else(|| Card {
                tabs: vec![id],
                active_tab_id: id,
            })
        });
        if let Some(anchor) = self.spaces[index].insert_local(tab, Some(tab_id)) {
            self.place_tab_order(id, anchor, TabEdge::After);
        }
        self.spaces[index]
            .group_mut(id)
            .expect("split group")
            .layout = Some(split);
        self.focus_tab(index, id)?;
        Ok(id)
    }

    fn layout_mut(&mut self, id: TabId) -> Result<&mut WorkspaceLayout, WorkspaceError> {
        let space = self.visible_card(id)?;
        self.spaces[space]
            .group_mut(id)
            .and_then(|group| group.layout.as_mut())
            .ok_or(WorkspaceError::InvalidValue)
    }

    pub(super) fn resize_cards(
        &mut self,
        id: TabId,
        split_id: u32,
        ratios: Vec<f64>,
    ) -> Result<(), WorkspaceError> {
        let layout = self.layout_mut(id)?;
        let mut tree = layout.geometry();
        let current = tree
            .split_ratios_mut(split_id)
            .ok_or(WorkspaceError::InvalidValue)?;
        *current = normalized_ratios(&ratios, current.len()).ok_or(WorkspaceError::InvalidValue)?;
        *layout = WorkspaceLayout::from_geometry(tree, &mut |id| {
            layout.card(id).expect("live card").clone()
        });
        Ok(())
    }

    pub(super) fn cycle_card(&mut self, id: TabId, forward: bool) -> Result<(), WorkspaceError> {
        let index = self.visible_card(id)?;
        let space = &self.spaces[index];
        let visible = space
            .group(id)
            .and_then(|group| group.layout.as_ref())
            .ok_or(WorkspaceError::InvalidValue)?
            .visible();
        let mut stops = Vec::with_capacity(MAX_PANES_PER_TAB);
        let mut active_leaf = None;
        for tab_id in visible {
            let tab = space
                .tabs
                .iter()
                .find(|tab| tab.id == tab_id)
                .ok_or(WorkspaceError::UnknownTab)?;
            if let TabKind::Terminal(terminal) = &tab.kind {
                if tab_id == id {
                    active_leaf = Some(terminal.active_leaf_id);
                }
                stops.extend(
                    terminal
                        .tree
                        .leaf_ids()
                        .into_iter()
                        .map(|leaf| (tab_id, Some(leaf))),
                );
            } else {
                stops.push((tab_id, None));
            }
        }
        let current = stops
            .iter()
            .position(|stop| *stop == (id, active_leaf))
            .ok_or(WorkspaceError::InvalidValue)?;
        let step = if forward { 1 } else { stops.len() - 1 };
        let (target, leaf) = stops[(current + step) % stops.len()];
        if let Some(leaf_id) = leaf {
            self.apply_pane(target, pane::PaneAction::Focus { leaf_id })?;
        }
        self.focus_tab(index, target)
    }

    pub(super) fn swap_card(
        &mut self,
        id: TabId,
        direction: PaneDirection,
        bounds: Option<Vec<PaneBounds>>,
    ) -> Result<(), WorkspaceError> {
        let layout = self.layout_mut(id)?;
        let mut tree = layout.geometry();
        tree.directional_swap(id, direction, bounds);
        *layout = WorkspaceLayout::from_geometry(tree, &mut |id| {
            layout.card(id).expect("live card").clone()
        });
        Ok(())
    }

    pub(super) fn move_to_card(
        &mut self,
        tab_id: TabId,
        target: TabId,
        seen: &[TabId],
        edge: Option<PaneDirection>,
    ) -> Result<(), WorkspaceError> {
        let space = self.visible_card(target)?;
        let mut group = self.spaces[space]
            .group(target)
            .cloned()
            .ok_or(WorkspaceError::InvalidValue)?;
        let members = group.members(target);
        if seen.len() != members.len() || !members.iter().all(|id| seen.contains(id)) {
            return Err(WorkspaceError::LayoutChanged);
        }
        if !group.tabs.contains(&tab_id) || edge.is_none() && members.contains(&tab_id) {
            return Err(WorkspaceError::InvalidValue);
        }
        // The dragged tab can be the selected one of the card it splits.
        let anchor = members
            .iter()
            .copied()
            .find(|id| *id != tab_id)
            .ok_or(WorkspaceError::InvalidValue)?;
        if let Some(edge) = edge {
            let split_id = self
                .next_id
                .checked_add(1)
                .ok_or(WorkspaceError::IdExhausted)?;
            self.split_at_edge(space, &mut group, tab_id, anchor, split_id, edge)?;
        } else {
            group.retain_members(|id| id != tab_id, &self.spaces[space].tab_mru);
            group.append(anchor, tab_id);
        }
        // An edge is only offered while there is room for it.
        if self.spaces[space].reserved_panes(&group, None) > MAX_PANES_PER_TAB {
            return Err(WorkspaceError::LayoutChanged);
        }
        if edge.is_some() {
            self.alloc_id()?;
        }
        let mut order: Vec<_> = self.spaces[space].tabs.iter().map(|tab| tab.id).collect();
        let mut members = group.tabs.iter();
        for slot in order.iter_mut().filter(|slot| group.tabs.contains(slot)) {
            *slot = *members.next().expect("one slot per member");
        }
        *self.spaces[space].group_mut(target).expect("live target") = group;
        self.apply_tab_order(space, &order);
        self.focus_tab(space, tab_id)
    }

    fn split_at_edge(
        &self,
        space: usize,
        group: &mut TabGroup,
        tab_id: TabId,
        anchor: TabId,
        split_id: u32,
        edge: PaneDirection,
    ) -> Result<(), WorkspaceError> {
        let (direction, before) = match edge {
            PaneDirection::Left => (SplitDir::Row, true),
            PaneDirection::Right => (SplitDir::Row, false),
            PaneDirection::Up => (SplitDir::Col, true),
            PaneDirection::Down => (SplitDir::Col, false),
        };
        let layout = group
            .layout
            .take()
            .unwrap_or_else(|| {
                WorkspaceLayout::Card(Card {
                    tabs: group.tabs.clone(),
                    active_tab_id: group.active_tab_id,
                })
            })
            .retain(|id| id != tab_id, &self.spaces[space].tab_mru)
            .ok_or(WorkspaceError::InvalidValue)?;
        let card = layout.card(anchor).ok_or(WorkspaceError::InvalidValue)?;
        let edge_member = if before {
            card.tabs.first()
        } else {
            card.tabs.last()
        };
        let edge_member = *edge_member.expect("nonempty card");
        let mut tree = layout.geometry();
        tree.place_leaf(
            card.active_tab_id,
            split_id,
            PaneNode::leaf(tab_id, None),
            direction,
            before,
        );
        group.layout = Some(WorkspaceLayout::from_geometry(tree, &mut |selected| {
            layout.card(selected).cloned().unwrap_or_else(|| Card {
                tabs: vec![tab_id],
                active_tab_id: tab_id,
            })
        }));
        group.tabs.retain(|id| *id != tab_id);
        let at = group
            .tabs
            .iter()
            .position(|id| *id == edge_member)
            .ok_or(WorkspaceError::InvalidValue)?;
        group.tabs.insert(at + usize::from(!before), tab_id);
        Ok(())
    }
}
