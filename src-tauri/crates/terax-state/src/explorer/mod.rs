mod git;
mod path;
mod planner;
mod sort;

use std::collections::{BTreeMap, BTreeSet};

use serde::{Deserialize, Serialize};
use specta::Type;

use crate::Entities;

pub use git::{build_status_map, repo_relative_path, status_code, GitCode};
pub use path::{basename, exclude_nested_sources, join_path, parent_dir, plan_rename, relative_to};
pub use planner::{
    move_target, paste_target_dir, plan_batch_move, relative_path_for_copy, MoveItem,
};
pub use sort::natural_cmp;

/// Order matches the existing Explorer directory listing, including broken links.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Serialize, Type)]
#[serde(rename_all = "lowercase")]
pub enum EntryKind {
    Dir,
    Symlink,
    File,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Type)]
pub struct Entry {
    pub name: String,
    pub kind: EntryKind,
    pub gitignored: bool,
    pub size: u64,
    pub mtime: u64,
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Type)]
#[serde(rename_all = "camelCase")]
pub struct Node {
    pub entry: Option<Entry>,
    pub children: Option<Vec<String>>,
    pub error: Option<String>,
    pub git_status: Option<GitCode>,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Deserialize, Serialize, Type)]
#[serde(rename_all = "camelCase")]
pub struct Preferences {
    pub show_hidden: bool,
    pub git_decorations: bool,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Type)]
#[serde(rename_all = "camelCase")]
pub struct Meta {
    pub root: String,
    pub expanded: BTreeSet<String>,
    pub preferences: Preferences,
}

pub struct Explorer {
    pub meta: Meta,
    nodes: BTreeMap<String, Node>,
    git: BTreeMap<String, GitCode>,
}

impl Explorer {
    pub fn new(root: String, preferences: Preferences) -> Self {
        Self {
            meta: Meta {
                root,
                expanded: BTreeSet::new(),
                preferences,
            },
            nodes: BTreeMap::new(),
            git: BTreeMap::new(),
        }
    }

    pub fn set_expanded(&mut self, path: &str, expanded: bool) -> bool {
        if path == self.meta.root || relative_to(path, &self.meta.root).is_none() {
            return false;
        }
        if expanded {
            self.meta.expanded.insert(path.to_owned())
        } else {
            self.meta.expanded.remove(path)
        }
    }

    pub fn set_preferences(&mut self, preferences: Preferences, delta: &mut Entities) -> bool {
        if self.meta.preferences == preferences {
            return false;
        }
        self.meta.preferences = preferences;
        if !preferences.git_decorations {
            self.set_git(BTreeMap::new(), delta);
        }
        true
    }

    pub fn watched_dirs(&self) -> impl Iterator<Item = &str> {
        std::iter::once(self.meta.root.as_str())
            .chain(self.meta.expanded.iter().map(String::as_str))
    }

    /// Manual refresh must also work on mounts that miss change notifications.
    pub fn refresh_targets(&self, path: String) -> BTreeSet<String> {
        if path == self.meta.root {
            self.watched_dirs().map(str::to_owned).collect()
        } else {
            BTreeSet::from([path])
        }
    }

    pub fn loaded_dirs(&self) -> impl Iterator<Item = &str> {
        self.nodes.iter().filter_map(|(path, node)| {
            (node.children.is_some() || node.error.is_some()).then_some(path.as_str())
        })
    }

    pub fn is_directory(&self, path: &str) -> bool {
        path == self.meta.root
            || self
                .nodes
                .get(path)
                .and_then(|node| node.entry.as_ref())
                .is_some_and(|entry| entry.kind == EntryKind::Dir)
    }

    /// Reconcile just one listing. Each changed row is emitted once and
    /// directory ordering travels with the directory rather than shifting
    /// every sibling's index when a row is inserted.
    pub fn reconcile(
        &mut self,
        dir: &str,
        listing: Result<Vec<Entry>, String>,
        delta: &mut Entities,
    ) {
        if relative_to(dir, &self.meta.root).is_none() {
            return;
        }
        let mut entries = match listing {
            Ok(entries) => entries,
            Err(error) => {
                let node = self.nodes.entry(dir.to_owned()).or_default();
                if node.error.as_ref() != Some(&error) {
                    node.error = Some(error);
                    upsert(delta, dir, node);
                }
                return;
            }
        };
        entries.retain(|entry| self.meta.preferences.show_hidden || !entry.name.starts_with('.'));
        entries.sort_by(|a, b| {
            a.kind
                .cmp(&b.kind)
                .then_with(|| natural_cmp(&a.name, &b.name))
        });
        let children: Vec<_> = entries
            .iter()
            .map(|entry| join_path(dir, &entry.name))
            .collect();
        let previous = self
            .nodes
            .get(dir)
            .and_then(|node| node.children.clone())
            .unwrap_or_default();
        let live: BTreeMap<_, _> = children
            .iter()
            .zip(&entries)
            .map(|(path, entry)| (path, entry.kind))
            .collect();
        for path in previous {
            let kind = self
                .nodes
                .get(&path)
                .and_then(|node| node.entry.as_ref())
                .map(|entry| entry.kind);
            if !live.contains_key(&path)
                || (kind == Some(EntryKind::Dir) && live.get(&path) != kind.as_ref())
            {
                self.remove_subtree(&path, delta);
            }
        }
        for (path, entry) in children.iter().zip(entries) {
            let node = self.nodes.entry(path.clone()).or_default();
            let status = self
                .git
                .get(path)
                .copied()
                .filter(|_| self.meta.preferences.git_decorations);
            let changed = node.entry.as_ref().is_none_or(|existing| {
                existing.name != entry.name
                    || existing.kind != entry.kind
                    || existing.gitignored != entry.gitignored
            });
            if changed {
                node.entry = Some(entry);
            }
            if changed || node.git_status != status {
                node.git_status = status;
                upsert(delta, path, node);
            }
        }
        let node = self.nodes.entry(dir.to_owned()).or_default();
        if node.children.as_ref() != Some(&children) || node.error.is_some() {
            node.children = Some(children);
            node.error = None;
            upsert(delta, dir, node);
        }
    }

    fn remove_subtree(&mut self, root: &str, delta: &mut Entities) {
        self.meta
            .expanded
            .retain(|path| relative_to(path, root).is_none());
        let descendants: Vec<_> = self
            .nodes
            .range(root.to_owned()..)
            .take_while(|(path, _)| path.starts_with(root))
            .filter(|(path, _)| relative_to(path, root).is_some())
            .map(|(path, _)| path.clone())
            .collect();
        for path in descendants {
            self.nodes.remove(&path);
            delta.upsert.remove(&path);
            delta.remove.insert(path);
        }
    }

    pub fn set_git(&mut self, statuses: BTreeMap<String, GitCode>, delta: &mut Entities) {
        for path in self
            .git
            .keys()
            .chain(statuses.keys())
            .collect::<BTreeSet<_>>()
        {
            let Some(node) = self.nodes.get_mut(path) else {
                continue;
            };
            let next = statuses
                .get(path)
                .copied()
                .filter(|_| self.meta.preferences.git_decorations);
            if node.git_status != next {
                node.git_status = next;
                upsert(delta, path, node);
            }
        }
        self.git = statuses;
    }
}

fn upsert(delta: &mut Entities, path: &str, node: &Node) {
    delta.remove.remove(path);
    delta.upsert.insert(
        path.to_owned(),
        serde_json::to_value(node).expect("Explorer nodes serialize"),
    );
}

#[cfg(test)]
#[path = "tests/model.rs"]
mod tests;
