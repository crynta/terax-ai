use std::collections::{HashMap, HashSet};

use serde::{Deserialize, Serialize};
use serde_json::{Map, Value};

use super::pane::{equal_ratios, normalized_ratios, PaneAgent, SplitDir};
use super::saved_layout::DiskLayout;
use super::{
    PaneNode, Space, SpaceMeta, Tab, TabGroup, TabId, TabKind, TerminalTab, Workspace,
    WorkspaceEnv, WorkspaceError, DEFAULT_SPACE_ID,
};

pub const WORKSPACE_STORE_NAME: &str = "terax-spaces.json";
const SCHEMA_VERSION: u64 = 1;

#[derive(Debug)]
pub enum PersistenceError {
    Json(serde_json::Error),
    UnsupportedVersion(Value),
    InvalidSpaces,
    Workspace(WorkspaceError),
}

impl std::fmt::Display for PersistenceError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Json(error) => write!(f, "invalid workspace store: {error}"),
            Self::UnsupportedVersion(version) => {
                write!(f, "unsupported workspace schema version: {version}")
            }
            Self::InvalidSpaces => f.write_str("invalid workspace spaces list"),
            Self::Workspace(error) => write!(f, "could not restore workspace: {error:?}"),
        }
    }
}

impl std::error::Error for PersistenceError {}

impl From<serde_json::Error> for PersistenceError {
    fn from(error: serde_json::Error) -> Self {
        Self::Json(error)
    }
}

impl From<WorkspaceError> for PersistenceError {
    fn from(error: WorkspaceError) -> Self {
        Self::Workspace(error)
    }
}

#[derive(Deserialize, Serialize)]
#[serde(tag = "kind", rename_all = "lowercase")]
enum DiskTab {
    Terminal {
        tree: DiskPane,
        #[serde(default, skip_serializing_if = "is_false")]
        blocks: bool,
        #[serde(rename = "customTitle", skip_serializing_if = "Option::is_none")]
        custom_title: Option<String>,
    },
    Editor {
        path: String,
    },
    Preview {
        url: String,
    },
    Markdown {
        path: String,
    },
}

#[derive(Deserialize, Serialize)]
#[serde(tag = "kind", rename_all = "lowercase")]
enum DiskPane {
    Leaf {
        #[serde(skip_serializing_if = "Option::is_none")]
        cwd: Option<String>,
        #[serde(default, skip_serializing_if = "is_false")]
        active: bool,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        agent: Option<String>,
    },
    Split {
        dir: SplitDir,
        children: Vec<DiskPane>,
        #[serde(default, skip_serializing_if = "Vec::is_empty")]
        ratios: Vec<f64>,
    },
}

#[derive(Deserialize, Serialize)]
#[serde(rename_all = "camelCase")]
struct DiskGroup {
    tab_indexes: Vec<usize>,
    active_tab_index: usize,
    #[serde(skip_deserializing, skip_serializing_if = "Option::is_none")]
    layout: Option<DiskLayout>,
}

fn restore_groups(
    workspace: &mut Workspace,
    value: Option<Value>,
    positions: &[Option<TabId>],
    active: Option<TabId>,
    current: &mut HashSet<TabId>,
) -> Vec<TabGroup> {
    let Some(Value::Array(entries)) = value else {
        return Vec::new();
    };
    let mut groups = Vec::new();
    let mut used = HashSet::new();
    for mut entry in entries {
        let layout = entry
            .as_object_mut()
            .and_then(|entry| entry.remove("layout"));
        let Ok(mut saved) = serde_json::from_value::<DiskGroup>(entry) else {
            continue;
        };
        // Preserve nested panes even when a sibling tab or layout is corrupt.
        // A singleton marker never participates in runtime group membership.
        if layout.is_some() {
            current.extend(
                saved
                    .tab_indexes
                    .iter()
                    .filter_map(|&i| positions.get(i).copied().flatten()),
            );
        }
        if saved.tab_indexes.len() < 2 || saved.tab_indexes.len() > positions.len() {
            continue;
        }
        saved.tab_indexes.sort_unstable();
        let Some(tabs) = saved
            .tab_indexes
            .iter()
            .map(|&i| positions.get(i).copied().flatten())
            .collect::<Option<Vec<_>>>()
        else {
            continue;
        };
        if tabs.windows(2).any(|pair| pair[0] == pair[1]) || tabs.iter().any(|id| used.contains(id))
        {
            continue;
        }
        let selected = active.filter(|id| tabs.contains(id)).or_else(|| {
            positions
                .get(saved.active_tab_index)
                .copied()
                .flatten()
                .filter(|id| tabs.contains(id))
        });
        used.extend(tabs.iter().copied());
        let layout = layout
            .and_then(|value| serde_json::from_value::<DiskLayout>(value).ok())
            .and_then(|layout| layout.restore(workspace, positions, &tabs));
        let mut group = TabGroup {
            active_tab_id: selected.unwrap_or(tabs[0]),
            layout,
            tabs,
        };
        group.select(group.active_tab_id);
        groups.push(group);
    }
    groups.sort_unstable_by_key(|group| group.tabs[0]);
    groups
}

fn save_groups(space: &Space) -> Vec<DiskGroup> {
    let mut nested: HashSet<_> = space
        .tabs
        .iter()
        .filter_map(|tab| match &tab.kind {
            TabKind::Terminal(terminal)
                if !terminal.private && matches!(terminal.tree, PaneNode::Split { .. }) =>
            {
                Some(tab.id)
            }
            _ => None,
        })
        .collect();
    if space.tab_groups.is_empty() && nested.is_empty() {
        return Vec::new();
    }
    let positions: HashMap<_, _> = space
        .tabs
        .iter()
        .filter(|tab| is_persisted(tab))
        .enumerate()
        .map(|(i, tab)| (tab.id, i))
        .collect();
    let mut groups = Vec::new();
    for group in &space.tab_groups {
        let mut saved = group.clone();
        saved.retain_members(|id| positions.contains_key(&id), &space.tab_mru);
        if saved.tabs.len() >= 2 {
            let mut has_nested = false;
            for id in &saved.tabs {
                has_nested |= nested.remove(id);
            }
            let tab_indexes: Vec<_> = saved.tabs.iter().map(|id| positions[id]).collect();
            let active_tab_index = positions[&saved.active_tab_id];
            let layout = match &saved.layout {
                Some(layout) => Some(DiskLayout::save(layout, &positions)),
                None if has_nested => Some(DiskLayout::Card {
                    tab_indexes: tab_indexes.clone(),
                    active_tab_index,
                }),
                None => None,
            };
            groups.push(DiskGroup {
                tab_indexes,
                active_tab_index,
                layout,
            });
        }
    }
    // A standalone agent group also occupies one card. Old readers ignore
    // singleton groups and reopen the unchanged terminal tree.
    for id in nested {
        let index = positions[&id];
        groups.push(DiskGroup {
            tab_indexes: vec![index],
            active_tab_index: index,
            layout: Some(DiskLayout::Card {
                tab_indexes: vec![index],
                active_tab_index: index,
            }),
        });
    }
    groups.sort_unstable_by_key(|group| group.tab_indexes[0]);
    groups
}

fn is_false(value: &bool) -> bool {
    !value
}

pub fn load_workspace(bytes: &[u8]) -> Result<Workspace, PersistenceError> {
    let mut store: Map<String, Value> = serde_json::from_slice(bytes)?;
    if store.is_empty() {
        return Ok(Workspace::default());
    }
    match store.remove("schemaVersion") {
        Some(version) if version.as_u64() != Some(SCHEMA_VERSION) => {
            return Err(PersistenceError::UnsupportedVersion(version));
        }
        _ => {}
    }
    let spaces = store
        .remove("spaces")
        .ok_or(PersistenceError::InvalidSpaces)?;
    let spaces: Vec<SpaceMeta> = serde_json::from_value(spaces)?;
    let saved_active = store.remove("activeId");
    if store.keys().any(|key| !key.starts_with("state:")) {
        return Err(PersistenceError::InvalidSpaces);
    }
    let recent = saved_active
        .as_ref()
        .and_then(Value::as_str)
        .and_then(|id| store.get_mut(&format!("state:{id}")))
        .and_then(Value::as_object_mut)
        .and_then(|state| state.remove("recentSpaces"));
    let mut workspace = Workspace::default();
    for meta in spaces {
        if meta.id.is_empty() || workspace.spaces.iter().any(|s| s.meta.id == meta.id) {
            return Err(PersistenceError::InvalidSpaces);
        }
        let mut state = store
            .remove(&format!("state:{}", meta.id))
            .unwrap_or_default();
        let saved_index = state["activeTabIndex"]
            .as_u64()
            .and_then(|index| usize::try_from(index).ok());
        let mut tabs = Vec::new();
        let mut positions = Vec::new();
        let mut current = HashSet::new();
        let tab_values = state.as_object_mut().and_then(|state| state.remove("tabs"));
        if let Some(Value::Array(values)) = tab_values {
            for value in values {
                if let Ok(tab) = serde_json::from_value(value) {
                    let tab = hydrate_tab(&mut workspace, tab)?;
                    positions.push(Some(tab.id));
                    tabs.push(tab);
                } else {
                    positions.push(None);
                }
            }
        }
        let saved_tab = saved_index.and_then(|index| positions.get(index).copied().flatten());
        let tab_groups = restore_groups(
            &mut workspace,
            state
                .as_object_mut()
                .and_then(|state| state.remove("tabGroups")),
            &positions,
            saved_tab,
            &mut current,
        );
        let active_tab_id = saved_tab.or_else(|| {
            let first = tabs.first()?.id;
            Some(
                tab_groups
                    .first()
                    .filter(|group| group.tabs[0] == first)
                    .map_or(first, |group| group.active_tab_id),
            )
        });
        let mut space = Space {
            meta,
            tabs,
            tab_groups,
            active_tab_id,
            tab_mru: active_tab_id.into_iter().collect(),
            persisted_active_tab_id: active_tab_id,
        };
        space.restore_layouts(&mut workspace, &current)?;
        workspace.spaces.push(space);
    }
    workspace.active_id = saved_active
        .as_ref()
        .and_then(Value::as_str)
        .filter(|id| workspace.spaces.iter().any(|space| space.meta.id == *id))
        .map(str::to_owned)
        .or_else(|| workspace.spaces.first().map(|space| space.meta.id.clone()));
    workspace.space_mru = workspace.active_id.iter().cloned().collect();
    if let Some(Value::Array(ids)) = recent {
        let mut remaining: HashSet<_> = workspace
            .spaces
            .iter()
            .map(|space| space.meta.id.as_str())
            .filter(|id| Some(*id) != workspace.active_id())
            .collect();
        for id in ids.iter().filter_map(Value::as_str) {
            if remaining.remove(id) {
                workspace.space_mru.push(id.to_owned());
            }
        }
    }
    Ok(workspace)
}

fn write_pane(node: &PaneNode, active_leaf_id: u32) -> DiskPane {
    match node {
        PaneNode::Leaf { id, cwd, agent, .. } => DiskPane::Leaf {
            cwd: cwd.clone(),
            active: *id == active_leaf_id,
            agent: agent.as_ref().map(|a| a.key.clone()),
        },
        PaneNode::Split {
            dir,
            children,
            ratios,
            ..
        } => DiskPane::Split {
            dir: *dir,
            children: children
                .iter()
                .map(|node| write_pane(node, active_leaf_id))
                .collect(),
            ratios: if ratios
                .iter()
                .all(|ratio| *ratio == 1.0 / children.len() as f64)
            {
                Vec::new()
            } else {
                ratios.clone()
            },
        },
    }
}

fn hydrate_pane(
    workspace: &mut Workspace,
    node: DiskPane,
    active_leaf_id: &mut Option<u32>,
) -> Result<PaneNode, WorkspaceError> {
    match node {
        DiskPane::Leaf { cwd, active, agent } => {
            let id = workspace.alloc_leaf_id()?;
            if active {
                active_leaf_id.get_or_insert(id);
            }
            Ok(PaneNode::Leaf {
                id,
                slot_id: None,
                cwd,
                agent: agent.and_then(PaneAgent::ended),
            })
        }
        DiskPane::Split {
            dir,
            children,
            ratios,
        } => {
            let mut children = children
                .into_iter()
                .map(|node| hydrate_pane(workspace, node, active_leaf_id))
                .collect::<Result<Vec<_>, _>>()?;
            match children.len() {
                0 => Ok(PaneNode::leaf(workspace.alloc_leaf_id()?, None)),
                1 => Ok(children.remove(0)),
                count => {
                    let ratios =
                        normalized_ratios(&ratios, count).unwrap_or_else(|| equal_ratios(count));
                    Ok(PaneNode::Split {
                        id: workspace.alloc_leaf_id()?,
                        dir,
                        children,
                        ratios,
                    })
                }
            }
        }
    }
}

fn visit_leaves(node: &PaneNode, visit: &mut impl FnMut(u32, Option<&str>)) {
    match node {
        PaneNode::Leaf { id, cwd, .. } => visit(*id, cwd.as_deref()),
        PaneNode::Split { children, .. } => {
            for child in children {
                visit_leaves(child, visit);
            }
        }
    }
}

fn hydrate_tab(workspace: &mut Workspace, tab: DiskTab) -> Result<Tab, WorkspaceError> {
    let (title, kind) = match tab {
        DiskTab::Terminal {
            tree,
            blocks,
            custom_title,
        } => {
            let mut marked_leaf_id = None;
            let tree = hydrate_pane(workspace, tree, &mut marked_leaf_id)?;
            let mut first_leaf_id = None;
            let mut first_cwd = None;
            let mut marked_cwd = None;
            visit_leaves(&tree, &mut |id, cwd| {
                if first_leaf_id.is_none() {
                    first_leaf_id = Some(id);
                    first_cwd = cwd.map(str::to_owned);
                }
                if marked_leaf_id == Some(id) {
                    marked_cwd = cwd.map(str::to_owned);
                }
            });
            let active_leaf_id = marked_leaf_id
                .or(first_leaf_id)
                .expect("hydrated pane has a leaf");
            let cwd = marked_cwd.or(first_cwd);
            let title = custom_title.clone().unwrap_or_else(|| {
                match cwd.as_deref().filter(|cwd| !cwd.is_empty()) {
                    Some(cwd) => super::basename(cwd).to_owned(),
                    None if blocks => "blocks".to_owned(),
                    None => "shell".to_owned(),
                }
            });
            (
                title,
                TabKind::Terminal(TerminalTab {
                    tree,
                    active_leaf_id,
                    blocks,
                    private: false,
                    custom_title,
                    cwd,
                }),
            )
        }
        DiskTab::Editor { path } => (
            super::basename(&path).to_owned(),
            TabKind::Editor {
                path,
                dirty: false,
                preview: false,
                override_language: None,
            },
        ),
        DiskTab::Preview { url } => (super::title_from_url(&url), TabKind::Preview { url }),
        DiskTab::Markdown { path } => (
            super::basename(&path).to_owned(),
            TabKind::Markdown {
                path,
                override_language: None,
            },
        ),
    };
    Ok(Tab {
        id: workspace.alloc_tab_id()?,
        title,
        cold: true,
        kind,
    })
}

fn is_persisted(tab: &Tab) -> bool {
    match &tab.kind {
        TabKind::Terminal(terminal) => !terminal.private,
        TabKind::Editor { .. } | TabKind::Preview { .. } | TabKind::Markdown { .. } => true,
        _ => false,
    }
}

fn write_tab(tab: &Tab) -> Option<DiskTab> {
    match &tab.kind {
        TabKind::Terminal(terminal) if !terminal.private => Some(DiskTab::Terminal {
            tree: write_pane(&terminal.tree, terminal.active_leaf_id),
            blocks: terminal.blocks,
            custom_title: terminal.custom_title.clone(),
        }),
        TabKind::Editor { path, .. } => Some(DiskTab::Editor { path: path.clone() }),
        TabKind::Preview { url } => Some(DiskTab::Preview { url: url.clone() }),
        TabKind::Markdown { path, .. } => Some(DiskTab::Markdown { path: path.clone() }),
        _ => None,
    }
}

fn active_disk_tab(space: &Space) -> Option<(usize, TabId)> {
    let tabs = || {
        space
            .tabs
            .iter()
            .filter(|tab| is_persisted(tab))
            .enumerate()
    };
    let find = |id| tabs().find(|(_, tab)| Some(tab.id) == id);
    let (index, tab) = find(space.active_tab_id)
        .or_else(|| find(space.persisted_active_tab_id))
        .or_else(|| tabs().next())?;
    // A space switch can precede the save of its last local selection.
    let selected = space.workspace_selection(tab.id);
    if selected != tab.id {
        if let Some((index, _)) = find(Some(selected)) {
            return Some((index, selected));
        }
    }
    Some((index, tab.id))
}

pub fn active_tab_ids(workspace: &Workspace) -> Vec<(String, Option<TabId>)> {
    workspace
        .spaces
        .iter()
        .map(|space| {
            (
                space.meta.id.clone(),
                active_disk_tab(space).map(|(_, id)| id),
            )
        })
        .collect()
}

pub fn record_saved_active_tab_ids(workspace: &mut Workspace, tabs: Vec<(String, Option<TabId>)>) {
    for (id, tab) in tabs {
        if let Some(space) = workspace
            .spaces
            .iter_mut()
            .find(|space| space.meta.id == id)
        {
            space.persisted_active_tab_id = tab;
        }
    }
}

pub fn save_workspace(workspace: &Workspace) -> Result<Vec<u8>, PersistenceError> {
    let mut store = Map::new();
    store.insert("schemaVersion".into(), Value::from(SCHEMA_VERSION));
    store.insert(
        "activeId".into(),
        serde_json::to_value(&workspace.active_id)?,
    );
    let spaces: Vec<_> = workspace.spaces.iter().map(|space| &space.meta).collect();
    store.insert("spaces".into(), serde_json::to_value(spaces)?);
    for space in &workspace.spaces {
        let tabs: Vec<_> = space.tabs.iter().filter_map(write_tab).collect();
        let mut state = serde_json::json!({
            "tabs": tabs,
            "activeTabIndex": active_disk_tab(space).map_or(0, |(index, _)| index),
        });
        // Keep the space order. Earlier versions ignore this optional state field.
        if workspace.active_id() == Some(space.meta.id.as_str())
            && workspace.space_mru.len() > 1
            && workspace
                .spaces
                .iter()
                .any(|other| other.meta.env != space.meta.env)
        {
            state["recentSpaces"] = serde_json::to_value(&workspace.space_mru[1..])?;
        }
        let groups = save_groups(space);
        if !groups.is_empty() {
            state["tabGroups"] = serde_json::to_value(groups)?;
        }
        store.insert(format!("state:{}", space.meta.id), state);
    }
    Ok(serde_json::to_vec_pretty(&store)?)
}

pub fn restored_cwds(workspace: &Workspace) -> Vec<(WorkspaceEnv, String)> {
    let mut result = Vec::new();
    for space in &workspace.spaces {
        for tab in &space.tabs {
            if let TabKind::Terminal(terminal) = &tab.kind {
                visit_leaves(&terminal.tree, &mut |_, cwd| {
                    if let Some(cwd) = cwd.filter(|cwd| !cwd.is_empty()) {
                        if !result
                            .iter()
                            .any(|(env, path)| env == &space.meta.env && path == cwd)
                        {
                            result.push((space.meta.env.clone(), cwd.to_owned()));
                        }
                    }
                });
            }
        }
    }
    result
}

#[derive(Default)]
pub struct BootOptions {
    pub explicit_launch_dir: Option<String>,
    pub launch_dir: Option<String>,
    pub home: Option<String>,
    pub restored_home: Option<String>,
    pub default_env: WorkspaceEnv,
    pub now: f64,
}

fn comparable_cwd(path: &str) -> std::borrow::Cow<'_, str> {
    use std::borrow::Cow;

    let drive_path =
        matches!(path.as_bytes(), [drive, b':', b'/' | b'\\', ..] if drive.is_ascii_alphabetic());
    let normalized = if drive_path || path.starts_with("\\\\") {
        Cow::Owned(path.replace('\\', "/"))
    } else {
        Cow::Borrowed(path)
    };
    let trimmed_len = normalized.trim_end_matches('/').len();
    let length = if trimmed_len == 0 {
        normalized.len()
    } else if drive_path && trimmed_len == 2 {
        3
    } else {
        trimmed_len
    };
    match normalized {
        Cow::Owned(mut path) => {
            path.truncate(length);
            Cow::Owned(path)
        }
        Cow::Borrowed(path) => Cow::Borrowed(&path[..length]),
    }
}

fn fresh_tab_cwd(
    env: &WorkspaceEnv,
    restored_home: Option<String>,
    launch_dir: Option<String>,
    home: Option<String>,
) -> Option<String> {
    restored_home.or_else(|| match env {
        WorkspaceEnv::Local => launch_dir.or(home),
        WorkspaceEnv::Wsl { .. } => None,
    })
}

pub fn boot_workspace(
    workspace: &mut Workspace,
    options: BootOptions,
) -> Result<(), WorkspaceError> {
    apply_launch(workspace, options, true)
}

pub fn open_live_directory(
    workspace: &mut Workspace,
    dir: String,
    now: f64,
) -> Result<(), WorkspaceError> {
    apply_launch(
        workspace,
        BootOptions {
            explicit_launch_dir: Some(dir),
            now,
            ..BootOptions::default()
        },
        false,
    )
}

fn apply_launch(
    workspace: &mut Workspace,
    options: BootOptions,
    reuse_terminal: bool,
) -> Result<(), WorkspaceError> {
    let BootOptions {
        explicit_launch_dir,
        launch_dir,
        home,
        restored_home,
        default_env,
        now,
    } = options;
    let explicit_launch_dir = explicit_launch_dir.filter(|path| !path.is_empty());
    let fresh_workspace = workspace.spaces.is_empty();
    if fresh_workspace {
        let id = DEFAULT_SPACE_ID.to_owned();
        let meta = SpaceMeta {
            id: id.clone(),
            name: "Default".to_owned(),
            root: explicit_launch_dir
                .clone()
                .or_else(|| launch_dir.clone())
                .or_else(|| home.clone()),
            env: if explicit_launch_dir.is_some() {
                WorkspaceEnv::Local
            } else {
                default_env
            },
            color: None,
            created_at: now,
            updated_at: now,
        };
        workspace.active_id = Some(id.clone());
        workspace.space_mru.push(id);
        workspace.spaces.push(Space {
            meta,
            tabs: Vec::new(),
            tab_groups: Vec::new(),
            active_tab_id: None,
            tab_mru: Vec::new(),
            persisted_active_tab_id: None,
        });
    }
    if let Some(cwd) = &explicit_launch_dir {
        let active_is_local = workspace.spaces.iter().any(|space| {
            Some(&space.meta.id) == workspace.active_id.as_ref()
                && space.meta.env == WorkspaceEnv::Local
        });
        if !active_is_local {
            if let Some(id) = workspace
                .spaces
                .iter()
                .find(|space| space.meta.env == WorkspaceEnv::Local)
                .map(|space| space.meta.id.clone())
            {
                workspace.select_space(&id)?;
            } else {
                workspace.create_space(
                    "Local".into(),
                    Some(cwd.clone()),
                    WorkspaceEnv::Local,
                    now,
                )?;
                return Ok(());
            }
        }
    }
    let Some(index) = workspace
        .spaces
        .iter()
        .position(|space| Some(&space.meta.id) == workspace.active_id.as_ref())
    else {
        return Ok(());
    };
    let space = &workspace.spaces[index];
    let explicit = explicit_launch_dir.is_some();
    let selected = if let Some(cwd) = explicit_launch_dir {
        let matching_tab = if reuse_terminal {
            let target = comparable_cwd(&cwd);
            space.tabs.iter().find(|tab| match &tab.kind {
                TabKind::Terminal(terminal) => terminal
                    .tree
                    .leaf_cwd(terminal.active_leaf_id)
                    .is_some_and(|saved| comparable_cwd(saved) == target),
                _ => false,
            })
        } else {
            None
        };
        if let Some(tab) = matching_tab {
            Some(tab.id)
        } else {
            let tab = workspace.fresh_terminal(Some(cwd), false, false, true)?;
            let id = tab.id;
            workspace.spaces[index].tabs.push(tab);
            Some(id)
        }
    } else if space.tabs.is_empty() {
        let cwd = if fresh_workspace && space.meta.env == WorkspaceEnv::Local {
            launch_dir
        } else {
            fresh_tab_cwd(&space.meta.env, restored_home, launch_dir, home)
        };
        let tab = workspace.fresh_terminal(cwd, false, false, true)?;
        let id = tab.id;
        workspace.spaces[index].tabs.push(tab);
        Some(id)
    } else {
        space.active_tab_id
    };
    if let Some(id) = selected {
        workspace.spaces[index].select_tab(id);
        if explicit {
            workspace.spaces[index].persisted_active_tab_id = Some(id);
        }
    }
    Ok(())
}

#[cfg(test)]
#[path = "tests/persistence.rs"]
mod tests;
