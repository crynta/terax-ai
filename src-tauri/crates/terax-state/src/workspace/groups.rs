use std::collections::{HashMap, HashSet};

use super::*;

#[derive(Clone, Debug, PartialEq, Serialize, Type)]
#[serde(rename_all = "camelCase")]
pub struct TabGroup {
    pub tabs: Vec<TabId>,
    pub active_tab_id: TabId,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub layout: Option<WorkspaceLayout>,
}

impl Space {
    pub(super) fn group(&self, id: TabId) -> Option<&TabGroup> {
        self.tab_groups
            .iter()
            .find(|group| group.tabs.contains(&id))
    }

    pub(super) fn group_mut(&mut self, id: TabId) -> Option<&mut TabGroup> {
        self.tab_groups
            .iter_mut()
            .find(|group| group.tabs.contains(&id))
    }

    pub(super) fn local_preview(
        &self,
        anchor: Option<TabId>,
        matches: impl Fn(&TabKind) -> bool,
    ) -> Option<usize> {
        let active = anchor?;
        let group = self.group(active);
        self.tabs.iter().position(|tab| {
            matches(&tab.kind)
                && (active == tab.id
                    || group.is_some_and(|group| group.members(active).contains(&tab.id)))
        })
    }

    pub(super) fn workspace_roots(&self) -> impl DoubleEndedIterator<Item = TabId> + '_ {
        let children: HashSet<_> = self
            .tab_groups
            .iter()
            .flat_map(|group| group.tabs.iter().skip(1).copied())
            .collect();
        self.tabs
            .iter()
            .map(|tab| tab.id)
            .filter(move |id| !children.contains(id))
    }

    pub(super) fn workspace_selection(&self, root: TabId) -> TabId {
        self.group(root).map_or(root, |group| group.active_tab_id)
    }

    pub(super) fn insert_local(&mut self, tab: Tab, anchor: Option<TabId>) -> Option<TabId> {
        let anchor = anchor.filter(|id| {
            !tab.private()
                && self
                    .tabs
                    .iter()
                    .any(|other| other.id == *id && !other.private())
        });
        if let Some(anchor) = anchor {
            let last = if let Some(group) = self.group_mut(anchor) {
                group.append(anchor, tab.id)
            } else {
                self.tab_groups.push(TabGroup {
                    tabs: vec![anchor, tab.id],
                    active_tab_id: anchor,
                    layout: None,
                });
                self.sort_groups();
                anchor
            };
            if self.tabs.last().is_some_and(|tab| tab.id != last) {
                let at = self
                    .tabs
                    .iter()
                    .position(|tab| tab.id == last)
                    .expect("live member");
                self.tabs.insert(at + 1, tab);
                return Some(last);
            }
        }
        self.tabs.push(tab);
        None
    }

    pub(super) fn sort_groups(&mut self) {
        if self.tab_groups.len() > 1 {
            let positions: HashMap<_, _> = self
                .tabs
                .iter()
                .enumerate()
                .map(|(i, tab)| (tab.id, i))
                .collect();
            self.tab_groups
                .sort_unstable_by_key(|group| positions[&group.tabs[0]]);
        }
    }

    pub(super) fn remove_members(&mut self, ids: &[TabId]) {
        self.tab_groups.retain_mut(|group| {
            if ids.iter().any(|id| group.tabs.contains(id)) {
                group.retain_members(|id| !ids.contains(&id), &self.tab_mru);
            }
            group.tabs.len() >= 2
        });
        self.sort_groups();
    }

    pub(super) fn fallback(&self, index: usize, removed: &[TabId]) -> Option<TabId> {
        let neighbors = || {
            self.tabs[..index]
                .iter()
                .rev()
                .chain(&self.tabs[index + 1..])
                .map(|tab| tab.id)
                .filter(|id| !removed.contains(id))
        };
        if self.tab_groups.is_empty() {
            return neighbors().next();
        }
        let mut current = self.tabs[index].id;
        if let Some(group) = self.group(current) {
            if let Some(local) = neighbors().find(|id| group.members(current).contains(id)) {
                return Some(local);
            }
            if let Some(layout) = &group.layout {
                let visible = layout.visible();
                if let Some(next) = neighbors()
                    .find(|id| visible.contains(id))
                    .or_else(|| neighbors().find(|id| group.tabs.contains(id)))
                {
                    return Some(next);
                }
            }
            current = group.tabs[0];
        }
        // A drop in Spaces can interleave members of different workspaces.
        let mut roots = self.workspace_roots();
        let survives = |root: &TabId| {
            !removed.contains(root)
                || self
                    .group(*root)
                    .is_some_and(|group| group.tabs.iter().any(|id| !removed.contains(id)))
        };
        let previous = roots
            .by_ref()
            .take_while(|id| *id != current)
            .filter(survives)
            .last();
        let next = previous.or_else(|| roots.find(survives))?;
        let selection = self.workspace_selection(next);
        if removed.contains(&selection) {
            return self
                .group(next)?
                .tabs
                .iter()
                .copied()
                .find(|id| !removed.contains(id));
        }
        Some(selection)
    }
}

impl Tab {
    pub(super) fn private(&self) -> bool {
        matches!(&self.kind, TabKind::Terminal(terminal) if terminal.private)
    }
}

impl Workspace {
    pub(super) fn reorder_workspace(&mut self, index: usize, id: TabId, gap: usize) {
        let space = &mut self.spaces[index];
        let members = space
            .group(id)
            .map_or_else(|| vec![id], |group| group.tabs.clone());
        let mut roots: Vec<_> = space.workspace_roots().collect();
        let from = roots
            .iter()
            .position(|root| *root == members[0])
            .expect("live workspace");
        let target = gap.min(roots.len()) - usize::from(gap > from);
        if from == target {
            return;
        }
        roots.remove(from);
        let moved: HashSet<_> = members.iter().copied().collect();
        let mut order: Vec<_> = space
            .tabs
            .iter()
            .map(|tab| tab.id)
            .filter(|tab| !moved.contains(tab))
            .collect();
        let insert = roots
            .get(target)
            .and_then(|root| order.iter().position(|tab| tab == root))
            .unwrap_or(order.len());
        order.splice(insert..insert, members);
        self.apply_tab_order(index, &order);
    }

    pub(super) fn reorder_local(&mut self, index: usize, id: TabId, gap: usize) -> bool {
        let space = &mut self.spaces[index];
        let Some(group) = space
            .tab_groups
            .iter_mut()
            .find(|group| group.tabs.contains(&id))
        else {
            return false;
        };
        let mut order: Vec<_> = space.tabs.iter().map(|tab| tab.id).collect();
        let local = group.members(id);
        let mut members = local.iter().peekable();
        let slots: Vec<_> = order
            .iter()
            .enumerate()
            .filter_map(|(i, tab)| members.next_if_eq(&tab).map(|_| i))
            .collect();
        let from = local.iter().position(|tab| *tab == id).expect("live tab");
        let gap = slots.partition_point(|slot| *slot < gap);
        let target = gap - usize::from(gap > from);
        if from != target {
            let mut local = local.to_vec();
            local.remove(from);
            local.insert(target, id);
            if let Some(card) = group.layout.as_mut().and_then(|layout| layout.card_mut(id)) {
                let mut replacements = local.iter();
                for slot in group.tabs.iter_mut().filter(|tab| card.tabs.contains(tab)) {
                    *slot = *replacements.next().expect("one slot per member");
                }
                card.tabs.clone_from(&local);
            } else {
                group.tabs.clone_from(&local);
            }
            for (slot, &member) in slots.into_iter().zip(&local) {
                order[slot] = member;
            }
            self.apply_tab_order(index, &order);
        }
        true
    }

    pub(super) fn apply_tab_order(&mut self, index: usize, order: &[TabId]) {
        let rank: HashMap<_, _> = order.iter().enumerate().map(|(i, &id)| (id, i)).collect();
        let space = &mut self.spaces[index];
        space.tabs.sort_unstable_by_key(|tab| rank[&tab.id]);
        space
            .tab_groups
            .sort_unstable_by_key(|group| rank[&group.tabs[0]]);
        // Preserve the combined strip's slots belonging to other spaces.
        for (slot, &id) in self
            .tab_order
            .iter_mut()
            .filter(|id| rank.contains_key(id))
            .zip(order)
        {
            *slot = id;
        }
    }
}
