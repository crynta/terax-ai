mod cards;
pub mod close;
mod groups;
pub mod pane;
pub mod persistence;
mod saved_layout;

use std::collections::HashSet;

use serde::{Deserialize, Serialize};
use specta::Type;

pub use cards::{Card, WorkspaceLayout};
pub use groups::TabGroup;
pub use pane::{PaneNode, TerminalTab};

pub type SpaceId = String;
pub type TabId = u32;
pub type LeafId = u32;
pub const DEFAULT_SPACE_ID: &str = "default";

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize, Type)]
#[serde(tag = "kind", rename_all = "camelCase")]
pub enum WorkspaceEnv {
    #[default]
    Local,
    Wsl {
        distro: String,
    },
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, Type)]
#[serde(rename_all = "camelCase")]
pub struct SpaceMeta {
    pub id: SpaceId,
    pub name: String,
    pub root: Option<String>,
    #[serde(default)]
    pub env: WorkspaceEnv,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub color: Option<u8>,
    pub created_at: f64,
    pub updated_at: f64,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, Type)]
#[serde(rename_all = "camelCase")]
pub struct Tab {
    pub id: TabId,
    pub title: String,
    pub cold: bool,
    #[serde(flatten)]
    pub kind: TabKind,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, Type)]
#[serde(
    tag = "kind",
    rename_all = "kebab-case",
    rename_all_fields = "camelCase"
)]
pub enum TabKind {
    Terminal(TerminalTab),
    Editor {
        path: String,
        dirty: bool,
        preview: bool,
        override_language: Option<String>,
    },
    Preview {
        url: String,
    },
    Markdown {
        path: String,
        override_language: Option<String>,
    },
    AiDiff {
        path: String,
        #[serde(skip_serializing, default)]
        original_content: String,
        #[serde(skip_serializing, default)]
        proposed_content: String,
        approval_id: String,
        status: AiDiffStatus,
        is_new_file: bool,
    },
    GitDiff {
        path: String,
        repo_root: String,
        mode: GitDiffMode,
        original_path: Option<String>,
        preview: bool,
    },
    GitHistory {
        repo_root: String,
    },
    GitCommitFile {
        repo_root: String,
        sha: String,
        short_sha: String,
        subject: String,
        path: String,
        original_path: Option<String>,
    },
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize, Type)]
#[serde(rename_all = "camelCase")]
pub enum AiDiffStatus {
    Pending,
    Approved,
    Rejected,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize, Type)]
pub enum GitDiffMode {
    #[serde(rename = "-")]
    Worktree,
    #[serde(rename = "+")]
    Staged,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, Type)]
#[serde(
    tag = "kind",
    rename_all = "camelCase",
    rename_all_fields = "camelCase"
)]
pub enum OpenTab {
    Terminal {
        cwd: Option<String>,
        blocks: bool,
        private: bool,
    },
    AgentGroup {
        cwd: Option<String>,
        title: String,
        instances: u8,
    },
    Editor {
        path: String,
        pin: bool,
    },
    Markdown {
        path: String,
    },
    Preview {
        url: String,
    },
    AiDiff {
        path: String,
        original_content: String,
        proposed_content: String,
        approval_id: String,
        is_new_file: bool,
    },
    GitDiff {
        path: String,
        repo_root: String,
        mode: GitDiffMode,
        original_path: Option<String>,
        title: Option<String>,
        pin: bool,
    },
    GitHistory {
        repo_root: String,
        branch: Option<String>,
    },
    GitCommitFile {
        repo_root: String,
        sha: String,
        short_sha: String,
        subject: String,
        path: String,
        original_path: Option<String>,
    },
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize, Type)]
#[serde(rename_all = "camelCase")]
pub enum TabEdge {
    Before,
    After,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize, Type)]
#[serde(rename_all = "camelCase")]
pub enum Step {
    Previous,
    Next,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, Type)]
#[serde(
    tag = "kind",
    rename_all = "camelCase",
    rename_all_fields = "camelCase"
)]
pub enum WorkspaceCommand {
    CreateSpace {
        name: String,
        root: Option<String>,
        env: WorkspaceEnv,
    },
    RenameSpace {
        space_id: SpaceId,
        name: String,
    },
    SetSpaceColor {
        space_id: SpaceId,
        color: Option<u8>,
    },
    ReorderSpaces {
        ordered_ids: Vec<SpaceId>,
    },
    SwitchSpace {
        space_id: SpaceId,
    },
    CycleSpace {
        step: Step,
    },
    OpenWorkspace {
        space_id: SpaceId,
        cwd: Option<String>,
    },
    OpenTab {
        space_id: SpaceId,
        tab: OpenTab,
        activate: bool,
    },
    OpenInCard {
        tab_id: TabId,
        tab: OpenTab,
    },
    SplitCard {
        tab_id: TabId,
        direction: pane::SplitDir,
        cwd: Option<String>,
    },
    ResizeCards {
        tab_id: TabId,
        split_id: u32,
        #[specta(type = Vec<specta_typescript::Number>)]
        ratios: Vec<f64>,
    },
    CycleCard {
        tab_id: TabId,
        forward: bool,
    },
    SwapCard {
        tab_id: TabId,
        direction: pane::PaneDirection,
        bounds: Option<Vec<pane::PaneBounds>>,
    },
    MoveToCard {
        tab_id: TabId,
        target_tab_id: TabId,
        /// The tabs of the target card the person saw. A changed card refuses the move.
        target_tabs: Vec<TabId>,
        /// Split the target card at this edge instead of joining its tabs.
        edge: Option<pane::PaneDirection>,
    },
    FocusTab {
        tab_id: TabId,
    },
    FocusTabByIndex {
        space_id: SpaceId,
        index: u32,
    },
    ReorderWorkspaceByGap {
        tab_id: TabId,
        gap: i32,
    },
    ReorderTabByGap {
        tab_id: TabId,
        gap: i32,
    },
    MoveTab {
        tab_id: TabId,
        target_space_id: SpaceId,
    },
    PlaceTab {
        tab_id: TabId,
        target_tab_id: TabId,
        edge: TabEdge,
    },
    RenameTab {
        tab_id: TabId,
        title: String,
    },
    PinTab {
        tab_id: TabId,
    },
    SetEditorDirty {
        tab_id: TabId,
        dirty: bool,
    },
    SetOverrideLanguage {
        tab_id: TabId,
        language: Option<String>,
    },
    SetMarkdownView {
        tab_id: TabId,
        rendered: bool,
    },
    SetPreviewUrl {
        tab_id: TabId,
        url: String,
    },
    SetAiDiffStatus {
        approval_id: String,
        status: AiDiffStatus,
    },
    RetargetPath {
        #[serde(default)]
        env: WorkspaceEnv,
        from: String,
        to: String,
    },
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize, Type)]
#[serde(rename_all = "camelCase")]
pub enum WorkspaceError {
    UnknownSpace,
    UnknownTab,
    WrongTabKind,
    InvalidValue,
    IdExhausted,
    LastTab,
    LastSpace,
    StaleClosePlan,
    LayoutChanged,
    DirtyEditors,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Workspace {
    pub(crate) spaces: Vec<Space>,
    pub(crate) active_id: Option<SpaceId>,
    pub(crate) space_mru: Vec<SpaceId>,
    // A drop onto a space keeps the tab's position in the combined strip.
    tab_order: Vec<TabId>,
    next_id: u32,
    next_space_id: u32,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Space {
    pub meta: SpaceMeta,
    pub tabs: Vec<Tab>,
    tab_groups: Vec<TabGroup>,
    pub active_tab_id: Option<TabId>,
    pub tab_mru: Vec<TabId>,
    pub(crate) persisted_active_tab_id: Option<TabId>,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, Type)]
#[serde(rename_all = "camelCase")]
pub struct WorkspaceView {
    /// Warm editors remain mounted across space switches so their buffers and undo history survive.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub open_editors: Vec<OpenEditorView>,
    pub spaces: Vec<SpaceMeta>,
    pub active_id: Option<SpaceId>,
    pub space_mru: Vec<SpaceId>,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, Type)]
#[serde(rename_all = "camelCase")]
pub struct OpenEditorView {
    pub space_id: SpaceId,
    pub tab: Tab,
}

#[derive(Clone, Debug, PartialEq, Serialize, Type)]
#[serde(rename_all = "camelCase")]
pub struct SpaceView<'a> {
    pub tabs: &'a [Tab],
    #[serde(skip_serializing_if = "<[TabGroup]>::is_empty")]
    pub tab_groups: &'a [TabGroup],
    pub active_tab_id: Option<TabId>,
    pub tab_mru: Vec<TabId>,
}

impl Space {
    pub fn tab_at_index(&self, index: usize) -> Option<&Tab> {
        self.tabs.get(index)
    }

    pub fn tab_switcher_order(&self) -> Vec<TabId> {
        let mut ids = self.tab_mru.clone();
        for tab in &self.tabs {
            if !ids.contains(&tab.id) {
                ids.push(tab.id);
            }
        }
        ids
    }

    pub(crate) fn neighbor_tab(&self, index: usize) -> Option<TabId> {
        self.fallback(index, &[])
    }

    pub(crate) fn remember_tab(&mut self, id: TabId) {
        if let Some(group) = self.group_mut(id) {
            group.select(id);
        }
        self.active_tab_id = Some(id);
        touch(&mut self.tab_mru, id);
    }

    pub(crate) fn select_tab(&mut self, id: TabId) {
        if let Some(tab) = self.tabs.iter_mut().find(|tab| tab.id == id) {
            tab.cold = false;
            self.remember_tab(id);
            self.warm_visible();
        }
    }
}

fn touch<T: PartialEq>(ids: &mut Vec<T>, id: T) {
    if ids.first() != Some(&id) {
        ids.retain(|entry| *entry != id);
        ids.insert(0, id);
    }
}

impl Workspace {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn spaces(&self) -> &[Space] {
        &self.spaces
    }

    pub fn active_id(&self) -> Option<&str> {
        self.active_id.as_deref()
    }

    pub fn space_for_tab(&self, id: TabId) -> Option<&Space> {
        self.tab_location(id)
            .ok()
            .map(|(space, _)| &self.spaces[space])
    }

    pub fn view(&self) -> WorkspaceView {
        WorkspaceView {
            open_editors: self
                .spaces
                .iter()
                .flat_map(|space| {
                    space
                        .tabs
                        .iter()
                        .filter(|tab| !tab.cold && matches!(tab.kind, TabKind::Editor { .. }))
                        .map(|tab| OpenEditorView {
                            space_id: space.meta.id.clone(),
                            tab: tab.clone(),
                        })
                })
                .collect(),
            spaces: self.spaces.iter().map(|space| space.meta.clone()).collect(),
            active_id: self.active_id.clone(),
            space_mru: self.space_mru.clone(),
        }
    }

    pub fn space_view(&self, id: &str) -> Option<SpaceView<'_>> {
        let space = self.spaces.iter().find(|space| space.meta.id == id)?;
        Some(SpaceView {
            tabs: &space.tabs,
            tab_groups: &space.tab_groups,
            active_tab_id: space.active_tab_id,
            tab_mru: space.tab_switcher_order(),
        })
    }

    pub(crate) fn space_index(&self, id: &str) -> Result<usize, WorkspaceError> {
        self.spaces
            .iter()
            .position(|space| space.meta.id == id)
            .ok_or(WorkspaceError::UnknownSpace)
    }

    pub(crate) fn tab_location(&self, id: TabId) -> Result<(usize, usize), WorkspaceError> {
        self.spaces
            .iter()
            .enumerate()
            .find_map(|(space_index, space)| {
                space
                    .tabs
                    .iter()
                    .position(|tab| tab.id == id)
                    .map(|tab_index| (space_index, tab_index))
            })
            .ok_or(WorkspaceError::UnknownTab)
    }

    pub(crate) fn select_space(&mut self, id: &str) -> Result<(), WorkspaceError> {
        let index = self.space_index(id)?;
        let space = &mut self.spaces[index];
        if let Some(tab_id) = space.active_tab_id {
            space.select_tab(tab_id);
        }
        self.active_id = Some(id.to_owned());
        touch(&mut self.space_mru, id.to_owned());
        Ok(())
    }

    fn switch_space(&mut self, id: &str) -> Result<(), WorkspaceError> {
        let index = self.space_index(id)?;
        if self.active_id() != Some(id) {
            let space = &mut self.spaces[index];
            let last = space.workspace_roots().next_back();
            if let Some(root) = last {
                space.remember_tab(space.workspace_selection(root));
            }
        }
        self.select_space(id)
    }

    pub fn environment_change_needed(
        &self,
        space_id: &str,
        env: &WorkspaceEnv,
    ) -> Result<bool, WorkspaceError> {
        let space = &self.spaces[self.space_index(space_id)?];
        if self.active_id() != Some(space_id) {
            return Err(WorkspaceError::InvalidValue);
        }
        validate_env(env)?;
        if space.meta.env.same_switch_target(env) {
            return Ok(false);
        }
        if self
            .spaces
            .iter()
            .flat_map(|space| &space.tabs)
            .any(|tab| matches!(tab.kind, TabKind::Editor { dirty: true, .. }))
        {
            return Err(WorkspaceError::DirtyEditors);
        }
        Ok(true)
    }

    pub fn switch_environment(
        &mut self,
        space_id: &str,
        env: WorkspaceEnv,
        resolved_home: String,
        now: f64,
    ) -> Result<Vec<LeafId>, WorkspaceError> {
        if !self.environment_change_needed(space_id, &env)? {
            return Ok(Vec::new());
        }
        validate_name(&resolved_home)?;
        validate_time(now)?;
        // A running terminal belongs to the environment where it started.
        // Older saves only remember the active space.
        let target = self
            .space_mru
            .iter()
            .filter_map(|id| self.space_index(id).ok())
            .chain(0..self.spaces.len())
            .find(|&index| self.spaces[index].meta.env.same_switch_target(&env));
        match target {
            Some(index) if self.spaces[index].tabs.is_empty() => {
                self.open_tab(
                    index,
                    OpenTab::Terminal {
                        cwd: self.spaces[index].meta.root.clone().or(Some(resolved_home)),
                        blocks: false,
                        private: false,
                    },
                    None,
                    true,
                )?;
            }
            Some(index) => {
                let id = self.spaces[index].meta.id.clone();
                self.select_space(&id)?;
            }
            None => {
                let name = match &env {
                    WorkspaceEnv::Local => "Local".to_owned(),
                    WorkspaceEnv::Wsl { distro } => format!("WSL: {distro}"),
                };
                self.create_space(name, Some(resolved_home), env, now)?;
            }
        }
        Ok(Vec::new())
    }

    fn alloc_id(&mut self) -> Result<u32, WorkspaceError> {
        self.next_id = self
            .next_id
            .checked_add(1)
            .ok_or(WorkspaceError::IdExhausted)?;
        Ok(self.next_id)
    }

    pub(crate) fn alloc_tab_id(&mut self) -> Result<TabId, WorkspaceError> {
        let id = self.alloc_id()?;
        self.tab_order.push(id);
        Ok(id)
    }

    pub(crate) fn alloc_leaf_id(&mut self) -> Result<LeafId, WorkspaceError> {
        self.alloc_id()
    }

    pub(crate) fn prune_tab_order(&mut self) {
        let live: HashSet<_> = self
            .spaces
            .iter()
            .flat_map(|space| &space.tabs)
            .map(|tab| tab.id)
            .collect();
        self.tab_order.retain(|id| live.contains(id));
    }

    pub(crate) fn replace_tab_order(&mut self, old_id: TabId, new_id: TabId) {
        self.tab_order.retain(|id| *id != new_id);
        if let Some(slot) = self.tab_order.iter_mut().find(|id| **id == old_id) {
            *slot = new_id;
        }
    }

    fn place_tab_order(&mut self, id: TabId, anchor: TabId, edge: TabEdge) {
        self.tab_order.retain(|entry| *entry != id);
        if let Some(slot) = self.tab_order.iter().position(|entry| *entry == anchor) {
            self.tab_order
                .insert(slot + usize::from(edge == TabEdge::After), id);
        }
    }

    fn move_tab_index(&self, tab_id: TabId, target: usize) -> usize {
        let mut members = self.spaces[target].tabs.iter();
        let mut next = members.next();
        let mut index = 0;
        for id in &self.tab_order {
            if *id == tab_id {
                break;
            }
            if next.is_some_and(|tab| tab.id == *id) {
                index += 1;
                next = members.next();
            }
        }
        index
    }

    pub(crate) fn fresh_terminal(
        &mut self,
        cwd: Option<String>,
        blocks: bool,
        private: bool,
        cold: bool,
    ) -> Result<Tab, WorkspaceError> {
        if cwd.as_deref().is_some_and(|path| path.contains('\0')) {
            return Err(WorkspaceError::InvalidValue);
        }
        self.next_id
            .checked_add(2)
            .ok_or(WorkspaceError::IdExhausted)?;
        let id = self.alloc_tab_id()?;
        let leaf_id = self.alloc_leaf_id()?;
        let title = match (blocks, private, cold) {
            (true, _, _) => "blocks",
            (_, true, _) => "private",
            (_, _, true) => cwd
                .as_deref()
                .filter(|cwd| !cwd.is_empty())
                .map_or("shell", basename),
            _ => "shell",
        }
        .to_owned();
        Ok(Tab {
            id,
            title,
            cold,
            kind: TabKind::Terminal(TerminalTab {
                tree: PaneNode::leaf(leaf_id, cwd.clone()),
                active_leaf_id: leaf_id,
                cwd,
                blocks,
                private,
                custom_title: None,
            }),
        })
    }

    fn create_space(
        &mut self,
        name: String,
        root: Option<String>,
        env: WorkspaceEnv,
        now: f64,
    ) -> Result<TabId, WorkspaceError> {
        validate_name(&name)?;
        validate_env(&env)?;
        if let Some(root) = &root {
            validate_name(root)?;
        }
        let id = loop {
            self.next_space_id = self
                .next_space_id
                .checked_add(1)
                .ok_or(WorkspaceError::IdExhausted)?;
            let id = format!("sp-{}", self.next_space_id);
            if self.space_index(&id).is_err() {
                break id;
            }
        };
        let terminal = self.fresh_terminal(root.clone(), false, false, false)?;
        let tab_id = terminal.id;
        self.spaces.push(Space {
            meta: SpaceMeta {
                id: id.clone(),
                name,
                root,
                env,
                color: None,
                created_at: now,
                updated_at: now,
            },
            tabs: vec![terminal],
            tab_groups: Vec::new(),
            active_tab_id: Some(tab_id),
            tab_mru: vec![tab_id],
            persisted_active_tab_id: Some(tab_id),
        });
        self.select_space(&id)?;
        Ok(tab_id)
    }

    fn focus_tab(&mut self, space_index: usize, tab_id: TabId) -> Result<(), WorkspaceError> {
        let space = &mut self.spaces[space_index];
        space.select_tab(tab_id);
        let space_id = space.meta.id.clone();
        self.select_space(&space_id)
    }

    fn reorder_spaces(&mut self, ordered_ids: &[SpaceId]) -> Result<(), WorkspaceError> {
        let mut seen = HashSet::new();
        for id in ordered_ids {
            self.space_index(id)?;
            if !seen.insert(id) {
                return Err(WorkspaceError::InvalidValue);
            }
        }
        self.spaces.sort_by_key(|space| {
            ordered_ids
                .iter()
                .position(|id| *id == space.meta.id)
                .unwrap_or(usize::MAX)
        });
        Ok(())
    }

    fn move_tab(
        &mut self,
        from_space: usize,
        from: usize,
        to_space: usize,
        mut insert_at: usize,
    ) -> Result<(), WorkspaceError> {
        if from_space == to_space {
            let tabs = &mut self.spaces[from_space].tabs;
            if insert_at > from {
                insert_at -= 1;
            }
            if insert_at != from {
                let moved = tabs.remove(from);
                tabs.insert(insert_at, moved);
            }
            return Ok(());
        }

        let source = &self.spaces[from_space];
        let tab = &source.tabs[from];
        if source.meta.env != self.spaces[to_space].meta.env
            && !tab.cold
            && matches!(
                tab.kind,
                TabKind::Terminal(_) | TabKind::Editor { dirty: true, .. }
            )
        {
            return Err(WorkspaceError::InvalidValue);
        }

        let source = &mut self.spaces[from_space];
        let fallback = source.neighbor_tab(from);
        let moved = source.tabs.remove(from);
        let id = moved.id;
        let was_selected = source.active_tab_id == Some(id);
        let source_visible = self.active_id.as_deref() == Some(&source.meta.id);
        source.tab_mru.retain(|entry| *entry != id);
        source.remove_members(&[id]);
        if was_selected {
            source.active_tab_id = fallback;
            if let Some(fallback) = fallback {
                if source_visible {
                    source.select_tab(fallback);
                } else {
                    source.remember_tab(fallback);
                }
            }
        }
        if source_visible {
            source.warm_visible();
        }
        let target = &mut self.spaces[to_space];
        target.tabs.insert(insert_at, moved);
        let follow = source_visible && was_selected && fallback.is_none();
        if follow {
            self.focus_tab(to_space, id)?;
        } else if target.active_tab_id.is_none() {
            if self.active_id.as_deref() == Some(&target.meta.id) {
                target.select_tab(id);
            } else {
                target.remember_tab(id);
            }
        }
        Ok(())
    }

    fn open_tab(
        &mut self,
        mut space_index: usize,
        input: OpenTab,
        mut anchor: Option<TabId>,
        activate: bool,
    ) -> Result<TabId, WorkspaceError> {
        let mut existing = None;
        let mut replace = None;
        let tabs = &self.spaces[space_index].tabs;
        let tab = match input {
            OpenTab::Terminal {
                cwd,
                blocks,
                private,
            } => {
                if blocks && private {
                    return Err(WorkspaceError::InvalidValue);
                }
                self.fresh_terminal(cwd, blocks, private, !activate)?
            }
            OpenTab::AgentGroup {
                cwd,
                title,
                instances,
            } => {
                validate_name(&title)?;
                if cwd.as_deref().is_some_and(|path| path.contains('\0')) {
                    return Err(WorkspaceError::InvalidValue);
                }
                if !(1..=pane::MAX_PANES_PER_TAB as u8).contains(&instances) {
                    return Err(WorkspaceError::InvalidValue);
                }
                anchor = anchor.filter(|id| {
                    usize::from(instances) <= self.spaces[space_index].pane_capacity(*id)
                });
                self.next_id
                    .checked_add(2 * u32::from(instances))
                    .ok_or(WorkspaceError::IdExhausted)?;
                let id = self.alloc_tab_id()?;
                let tree =
                    pane::create_agent_pane_plan(instances, || self.alloc_leaf_id(), cwd.clone())?;
                let active_leaf_id = tree.leaf_ids()[0];
                Tab {
                    id,
                    title: title.clone(),
                    cold: !activate,
                    kind: TabKind::Terminal(TerminalTab {
                        tree,
                        active_leaf_id,
                        cwd,
                        blocks: false,
                        private: false,
                        custom_title: Some(title),
                    }),
                }
            }
            OpenTab::Editor { path, pin } => {
                validate_name(&path)?;
                if let Some(index) = editor_index(&self.spaces[space_index], &path, pin) {
                    let tab = &mut self.spaces[space_index].tabs[index];
                    if pin {
                        tab.pin();
                    }
                    let id = tab.id;
                    if activate {
                        self.focus_tab(space_index, id)?;
                    }
                    return Ok(id);
                }
                if !pin {
                    replace = self.spaces[space_index].local_preview(anchor, |kind| {
                        matches!(kind, TabKind::Editor { preview: true, .. })
                    });
                }
                self.make_tab(
                    basename(&path).to_owned(),
                    TabKind::Editor {
                        path,
                        dirty: false,
                        preview: !pin,
                        override_language: None,
                    },
                )?
            }
            OpenTab::Markdown { path } => {
                validate_name(&path)?;
                let key = normalize_path(&path);
                if let Some(tab) = tabs.iter().find(|tab| {
                    matches!(&tab.kind, TabKind::Markdown { path: candidate, .. } if normalize_path(candidate) == key)
                }) {
                    let id = tab.id;
                    if activate {
                        self.focus_tab(space_index, id)?;
                    }
                    return Ok(id);
                }
                self.make_tab(
                    basename(&path).to_owned(),
                    TabKind::Markdown {
                        path,
                        override_language: None,
                    },
                )?
            }
            OpenTab::Preview { url } => {
                self.make_tab(title_from_url(&url), TabKind::Preview { url })?
            }
            OpenTab::AiDiff {
                path,
                original_content,
                proposed_content,
                approval_id,
                is_new_file,
            } => {
                validate_name(&path)?;
                validate_name(&approval_id)?;
                if let Some((space, index)) = self.find_tab(|kind| {
                    matches!(kind, TabKind::AiDiff { approval_id: candidate, .. } if *candidate == approval_id)
                }) {
                    let id = self.spaces[space].tabs[index].id;
                    if activate {
                        self.focus_tab(space, id)?;
                    }
                    return Ok(id);
                }
                self.make_tab(
                    format!("{} (AI diff)", basename(&path)),
                    TabKind::AiDiff {
                        path,
                        original_content,
                        proposed_content,
                        approval_id,
                        status: AiDiffStatus::Pending,
                        is_new_file,
                    },
                )?
            }
            OpenTab::GitDiff {
                path,
                repo_root,
                mode,
                original_path,
                title,
                pin,
            } => {
                validate_name(&path)?;
                validate_name(&repo_root)?;
                let title = title.unwrap_or_else(|| {
                    let sign = match mode {
                        GitDiffMode::Worktree => '-',
                        GitDiffMode::Staged => '+',
                    };
                    format!("{} ({sign})", basename(&path))
                });
                existing = preferred_match(tabs.iter().enumerate().filter(|(_, tab)| {
                    matches!(&tab.kind, TabKind::GitDiff { path: candidate, repo_root: repo, mode: kind, .. }
                        if *candidate == path && *repo == repo_root && *kind == mode)
                }));
                let preview = !pin && existing.is_none_or(|index| tabs[index].is_preview());
                if !pin && existing.is_none() {
                    replace = self.spaces[space_index].local_preview(anchor, |kind| {
                        matches!(kind, TabKind::GitDiff { preview: true, .. })
                    });
                }
                self.make_or_update_tab(
                    space_index,
                    existing,
                    title,
                    TabKind::GitDiff {
                        path,
                        repo_root,
                        mode,
                        original_path,
                        preview,
                    },
                )?
            }
            OpenTab::GitHistory { repo_root, branch } => {
                validate_name(&repo_root)?;
                let title = branch.filter(|branch| !branch.is_empty()).map_or_else(
                    || "Git History".to_owned(),
                    |branch| format!("History · {branch}"),
                );
                existing = tabs.iter().position(|tab| {
                    matches!(&tab.kind, TabKind::GitHistory { repo_root: candidate } if *candidate == repo_root)
                });
                self.make_or_update_tab(
                    space_index,
                    existing,
                    title,
                    TabKind::GitHistory { repo_root },
                )?
            }
            OpenTab::GitCommitFile {
                repo_root,
                sha,
                short_sha,
                subject,
                path,
                original_path,
            } => {
                validate_name(&repo_root)?;
                validate_name(&path)?;
                validate_name(&sha)?;
                if let Some((space, index)) = self.find_tab(|kind| {
                    matches!(kind, TabKind::GitCommitFile { repo_root: repo, sha: commit, path: candidate, .. }
                        if *repo == repo_root && *commit == sha && *candidate == path)
                }) {
                    space_index = space;
                    existing = Some(index);
                }
                self.make_or_update_tab(
                    space_index,
                    existing,
                    format!("{} @ {short_sha}", basename(&path)),
                    TabKind::GitCommitFile {
                        repo_root,
                        sha,
                        short_sha,
                        subject,
                        path,
                        original_path,
                    },
                )?
            }
        };

        let id = tab.id;
        if let Some(index) = replace {
            self.replace_tab_order(self.spaces[space_index].tabs[index].id, id);
        }
        let space = &mut self.spaces[space_index];
        if let Some(index) = existing {
            space.tabs[index] = tab;
        } else if let Some(index) = replace {
            let old_id = std::mem::replace(&mut space.tabs[index], tab).id;
            if let Some(group) = space.group_mut(old_id) {
                if let Some(card) = group
                    .layout
                    .as_mut()
                    .and_then(|layout| layout.card_mut(old_id))
                {
                    *card
                        .tabs
                        .iter_mut()
                        .find(|tab| **tab == old_id)
                        .expect("live preview") = id;
                    if card.active_tab_id == old_id {
                        card.active_tab_id = id;
                    }
                }
                let slot = group
                    .tabs
                    .iter_mut()
                    .find(|member| **member == old_id)
                    .expect("live preview");
                *slot = id;
                if group.active_tab_id == old_id {
                    group.active_tab_id = id;
                }
            }
            space.tab_mru.retain(|entry| *entry != old_id);
            if space.active_tab_id == Some(old_id) {
                space.remember_tab(id);
            }
        } else if let Some(anchor) = space.insert_local(tab, anchor) {
            self.place_tab_order(id, anchor, TabEdge::After);
        } else if space.active_tab_id.is_none() {
            space.remember_tab(id);
        }
        if activate {
            self.focus_tab(space_index, id)?;
        }
        Ok(id)
    }

    fn make_tab(&mut self, title: String, kind: TabKind) -> Result<Tab, WorkspaceError> {
        Ok(Tab {
            id: self.alloc_tab_id()?,
            title,
            cold: false,
            kind,
        })
    }

    fn make_or_update_tab(
        &mut self,
        space: usize,
        existing: Option<usize>,
        title: String,
        kind: TabKind,
    ) -> Result<Tab, WorkspaceError> {
        if let Some(index) = existing {
            let tab = &self.spaces[space].tabs[index];
            Ok(Tab {
                id: tab.id,
                title,
                cold: tab.cold,
                kind,
            })
        } else {
            self.make_tab(title, kind)
        }
    }

    fn find_tab(&self, mut matches: impl FnMut(&TabKind) -> bool) -> Option<(usize, usize)> {
        self.spaces.iter().enumerate().find_map(|(space, item)| {
            item.tabs
                .iter()
                .position(|tab| matches(&tab.kind))
                .map(|tab| (space, tab))
        })
    }

    fn tab_mut(&mut self, tab_id: TabId) -> Result<&mut Tab, WorkspaceError> {
        let (space, tab) = self.tab_location(tab_id)?;
        Ok(&mut self.spaces[space].tabs[tab])
    }

    fn meta_mut(&mut self, id: &str) -> Result<&mut SpaceMeta, WorkspaceError> {
        let index = self.space_index(id)?;
        Ok(&mut self.spaces[index].meta)
    }

    fn cycle_target(&self, step: Step) -> Option<&str> {
        let len = self.spaces.len();
        if len < 2 {
            return self.active_id();
        }
        let active = self.active_id().and_then(|id| self.space_index(id).ok());
        let next = match (active, step) {
            (Some(index), Step::Previous) => (index + len - 1) % len,
            (Some(index), Step::Next) => (index + 1) % len,
            (None, Step::Previous) => len - 1,
            (None, Step::Next) => 0,
        };
        Some(&self.spaces[next].meta.id)
    }

    pub fn affected_spaces(&self, command: &WorkspaceCommand) -> Vec<SpaceId> {
        use WorkspaceCommand::*;
        let id_of = |(space, _): (usize, usize)| self.spaces[space].meta.id.clone();
        match command {
            OpenTab { tab, .. } | OpenInCard { tab, .. } => {
                let space_id = match command {
                    OpenTab { space_id, .. } => space_id,
                    OpenInCard { tab_id, .. } => {
                        let Some(space) = self.space_for_tab(*tab_id) else { return Vec::new() };
                        &space.meta.id
                    }
                    _ => unreachable!(),
                };
                let existing = match tab {
                    self::OpenTab::AiDiff { approval_id, .. } => self.find_tab(|kind| {
                        matches!(kind, TabKind::AiDiff { approval_id: candidate, .. } if candidate == approval_id)
                    }),
                    self::OpenTab::GitCommitFile { repo_root, sha, path, .. } => self.find_tab(|kind| {
                        matches!(kind, TabKind::GitCommitFile { repo_root: repo, sha: commit, path: candidate, .. }
                            if repo == repo_root && commit == sha && candidate == path)
                    }),
                    _ => None,
                };
                vec![existing.map_or_else(|| space_id.clone(), id_of)]
            }
            OpenWorkspace { space_id, .. } | SwitchSpace { space_id } | FocusTabByIndex { space_id, .. } => vec![space_id.clone()],
            RetargetPath { from, env, .. } => {
                let from = normalize_path(from);
                self.spaces.iter().filter(|space| {
                    space.meta.env == *env && space.tabs.iter().any(|tab| {
                        matches!(&tab.kind, TabKind::Editor { path, .. } | TabKind::Markdown { path, .. }
                            if suffix_under(&normalize_path(path), &from, env).is_some())
                    })
                }).map(|space| space.meta.id.clone()).collect()
            }
            CycleSpace { step } => self.cycle_target(*step).map(str::to_owned).into_iter().collect(),
            MoveTab { tab_id, target_space_id } => {
                let mut affected = vec![target_space_id.clone()];
                if let Ok(source) = self.tab_location(*tab_id) {
                    let source = id_of(source);
                    if source != *target_space_id {
                        affected.push(source);
                    }
                }
                affected
            }
            PlaceTab { tab_id, target_tab_id, .. } => {
                let mut affected: Vec<_> = self.tab_location(*tab_id).map(id_of).into_iter().collect();
                if let Ok(target) = self.tab_location(*target_tab_id) {
                    let target = id_of(target);
                    if !affected.contains(&target) {
                        affected.push(target);
                    }
                }
                affected
            }
            SplitCard { tab_id, .. } | ResizeCards { tab_id, .. } | CycleCard { tab_id, .. }
            | SwapCard { tab_id, .. } | MoveToCard { tab_id, .. } |
            FocusTab { tab_id } | ReorderWorkspaceByGap { tab_id, .. } | ReorderTabByGap { tab_id, .. } | RenameTab { tab_id, .. } |
            PinTab { tab_id } | SetEditorDirty { tab_id, .. } | SetOverrideLanguage { tab_id, .. } |
            SetMarkdownView { tab_id, .. } | SetPreviewUrl { tab_id, .. } =>
                self.tab_location(*tab_id).map(id_of).into_iter().collect(),
            SetAiDiffStatus { approval_id, .. } => self.find_tab(|kind| {
                matches!(kind, TabKind::AiDiff { approval_id: candidate, .. } if candidate == approval_id)
            }).map(id_of).into_iter().collect(),
            _ => Vec::new(),
        }
    }

    pub fn apply(
        &mut self,
        command: WorkspaceCommand,
        now: f64,
    ) -> Result<Option<TabId>, WorkspaceError> {
        use WorkspaceCommand::*;
        match command {
            CreateSpace { name, root, env } => {
                validate_time(now)?;
                return self.create_space(name, root, env, now).map(Some);
            }
            RenameSpace { space_id, name } => {
                validate_name(&name)?;
                validate_time(now)?;
                let meta = self.meta_mut(&space_id)?;
                if meta.name != name {
                    meta.name = name;
                    meta.updated_at = now;
                }
            }
            SetSpaceColor { space_id, color } => {
                validate_time(now)?;
                if color.is_some_and(|color| color >= 8) {
                    return Err(WorkspaceError::InvalidValue);
                }
                let meta = self.meta_mut(&space_id)?;
                if meta.color != color {
                    meta.color = color;
                    meta.updated_at = now;
                }
            }
            ReorderSpaces { ordered_ids } => self.reorder_spaces(&ordered_ids)?,
            SwitchSpace { space_id } => self.switch_space(&space_id)?,
            CycleSpace { step } => {
                if let Some(id) = self.cycle_target(step).map(str::to_owned) {
                    self.switch_space(&id)?;
                }
            }
            OpenWorkspace { space_id, cwd } => {
                let space = self.space_index(&space_id)?;
                let tab = self.fresh_terminal(cwd, false, false, false)?;
                let id = tab.id;
                self.spaces[space].tabs.push(tab);
                self.focus_tab(space, id)?;
                return Ok(Some(id));
            }
            OpenTab {
                space_id,
                tab,
                activate,
            } => {
                let space = self.space_index(&space_id)?;
                return self
                    .open_tab(space, tab, self.spaces[space].active_tab_id, activate)
                    .map(Some);
            }
            OpenInCard { tab_id, tab } => {
                let space = self.visible_card(tab_id)?;
                return self.open_tab(space, tab, Some(tab_id), true).map(Some);
            }
            SplitCard {
                tab_id,
                direction,
                cwd,
            } => return self.split_card(tab_id, direction, cwd).map(Some),
            ResizeCards {
                tab_id,
                split_id,
                ratios,
            } => self.resize_cards(tab_id, split_id, ratios)?,
            CycleCard { tab_id, forward } => self.cycle_card(tab_id, forward)?,
            SwapCard {
                tab_id,
                direction,
                bounds,
            } => self.swap_card(tab_id, direction, bounds)?,
            MoveToCard {
                tab_id,
                target_tab_id,
                target_tabs,
                edge,
            } => self.move_to_card(tab_id, target_tab_id, &target_tabs, edge)?,
            FocusTab { tab_id } => {
                let (space, _) = self.tab_location(tab_id)?;
                self.focus_tab(space, tab_id)?;
            }
            FocusTabByIndex { space_id, index } => {
                let space = self.space_index(&space_id)?;
                let root = self.spaces[space]
                    .workspace_roots()
                    .nth(index as usize)
                    .ok_or(WorkspaceError::UnknownTab)?;
                self.focus_tab(space, self.spaces[space].workspace_selection(root))?;
            }
            ReorderWorkspaceByGap { tab_id, gap } => {
                let (space, _) = self.tab_location(tab_id)?;
                self.reorder_workspace(space, tab_id, usize::try_from(gap).unwrap_or(0));
            }
            ReorderTabByGap { tab_id, gap } => {
                let (space, from) = self.tab_location(tab_id)?;
                let gap = usize::try_from(gap)
                    .unwrap_or(0)
                    .min(self.spaces[space].tabs.len());
                if self.reorder_local(space, tab_id, gap) {
                    return Ok(None);
                }
                let target = gap - usize::from(gap > from);
                if target != from {
                    let anchor = self.spaces[space].tabs[target].id;
                    let edge = if target > from {
                        TabEdge::After
                    } else {
                        TabEdge::Before
                    };
                    self.place_tab_order(tab_id, anchor, edge);
                }
                self.move_tab(space, from, space, gap)?;
            }
            MoveTab {
                tab_id,
                target_space_id,
            } => {
                let (source, tab) = self.tab_location(tab_id)?;
                let target = self.space_index(&target_space_id)?;
                if source != target {
                    let insert_at = self.move_tab_index(tab_id, target);
                    self.move_tab(source, tab, target, insert_at)?;
                }
            }
            PlaceTab {
                tab_id,
                target_tab_id,
                edge,
            } => {
                let (source, tab) = self.tab_location(tab_id)?;
                let (target, anchor) = self.tab_location(target_tab_id)?;
                let gap = anchor + usize::from(edge == TabEdge::After);
                if source == target {
                    if let Some(group) = self.spaces[source].group(tab_id) {
                        if group.tabs.contains(&target_tab_id) {
                            self.reorder_local(source, tab_id, gap);
                            return Ok(None);
                        }
                        self.spaces[source].remove_members(&[tab_id]);
                        if self.active_id() == Some(&self.spaces[source].meta.id) {
                            self.spaces[source].warm_visible();
                        }
                    }
                }
                if tab_id != target_tab_id {
                    self.move_tab(source, tab, target, gap)?;
                    self.place_tab_order(tab_id, target_tab_id, edge);
                }
            }
            RenameTab { tab_id, title } => {
                let tab = self.tab_mut(tab_id)?;
                if let TabKind::Terminal(terminal) = &mut tab.kind {
                    let title = title.trim();
                    if title.contains('\0') {
                        return Err(WorkspaceError::InvalidValue);
                    }
                    terminal.custom_title = (!title.is_empty()).then(|| title.to_owned());
                    tab.title = terminal
                        .custom_title
                        .clone()
                        .unwrap_or_else(|| terminal_title(terminal));
                } else {
                    validate_name(&title)?;
                    tab.title = title;
                }
            }
            PinTab { tab_id } => self.tab_mut(tab_id)?.pin(),
            SetEditorDirty { tab_id, dirty } => {
                let tab = self.tab_mut(tab_id)?;
                let TabKind::Editor {
                    dirty: current,
                    preview,
                    ..
                } = &mut tab.kind
                else {
                    return Err(WorkspaceError::WrongTabKind);
                };
                *current = dirty;
                if dirty {
                    *preview = false;
                }
            }
            SetOverrideLanguage { tab_id, language } => {
                let tab = self.tab_mut(tab_id)?;
                let TabKind::Editor {
                    override_language, ..
                } = &mut tab.kind
                else {
                    return Err(WorkspaceError::WrongTabKind);
                };
                *override_language = language;
            }
            SetMarkdownView { tab_id, rendered } => {
                self.tab_mut(tab_id)?.set_markdown_view(rendered)?
            }
            SetPreviewUrl { tab_id, url } => {
                let tab = self.tab_mut(tab_id)?;
                let TabKind::Preview { url: current } = &mut tab.kind else {
                    return Err(WorkspaceError::WrongTabKind);
                };
                if *current != url {
                    tab.title = title_from_url(&url);
                    *current = url;
                }
            }
            SetAiDiffStatus {
                approval_id,
                status,
            } => {
                let (space, index) = self.find_tab(|kind| {
                    matches!(kind, TabKind::AiDiff { approval_id: candidate, .. } if *candidate == approval_id)
                }).ok_or(WorkspaceError::UnknownTab)?;
                if let TabKind::AiDiff {
                    status: current, ..
                } = &mut self.spaces[space].tabs[index].kind
                {
                    *current = status;
                }
            }
            RetargetPath { from, to, env } => {
                validate_name(&from)?;
                validate_name(&to)?;
                let from = normalize_path(&from);
                let to = normalize_path(&to);
                for tab in self
                    .spaces
                    .iter_mut()
                    .filter(|space| space.meta.env == env)
                    .flat_map(|space| &mut space.tabs)
                {
                    if let TabKind::Editor { path, .. } | TabKind::Markdown { path, .. } =
                        &mut tab.kind
                    {
                        let normalized = normalize_path(path);
                        if let Some(suffix) = suffix_under(&normalized, &from, &env) {
                            *path = format!("{to}{suffix}");
                            tab.title = path.rsplit('/').next().unwrap_or(path).to_owned();
                        }
                    }
                }
            }
        }
        Ok(None)
    }
}

impl WorkspaceEnv {
    // Match WSL registration names without changing stored names or path comparisons.
    fn same_switch_target(&self, other: &Self) -> bool {
        match (self, other) {
            (Self::Wsl { distro: a }, Self::Wsl { distro: b }) => a.eq_ignore_ascii_case(b),
            _ => self == other,
        }
    }

    pub fn from_option(env: Option<Self>) -> Self {
        env.unwrap_or_default()
    }

    pub fn is_wsl(&self) -> bool {
        matches!(self, Self::Wsl { .. })
    }
}

impl Tab {
    pub fn label(&self) -> &str {
        let TabKind::Terminal(terminal) = &self.kind else {
            return &self.title;
        };
        if let Some(custom_title) = terminal
            .custom_title
            .as_deref()
            .filter(|title| !title.is_empty())
        {
            return custom_title;
        }
        terminal
            .cwd
            .as_deref()
            .filter(|cwd| !cwd.is_empty())
            .map_or(self.title.as_str(), |cwd| {
                cwd.rsplit(['/', '\\'])
                    .find(|part| !part.is_empty())
                    .unwrap_or("/")
            })
    }

    fn is_preview(&self) -> bool {
        matches!(
            self.kind,
            TabKind::Editor { preview: true, .. } | TabKind::GitDiff { preview: true, .. }
        )
    }

    fn pin(&mut self) {
        if let TabKind::Editor { preview, .. } | TabKind::GitDiff { preview, .. } = &mut self.kind {
            *preview = false;
        }
    }

    fn set_markdown_view(&mut self, rendered: bool) -> Result<(), WorkspaceError> {
        match &self.kind {
            TabKind::Markdown {
                path,
                override_language,
            } if !rendered && is_markdown(path) => {
                self.kind = TabKind::Editor {
                    path: path.clone(),
                    dirty: false,
                    preview: false,
                    override_language: override_language.clone(),
                };
            }
            TabKind::Editor {
                path,
                dirty: false,
                override_language,
                ..
            } if rendered && is_markdown(path) => {
                self.kind = TabKind::Markdown {
                    path: path.clone(),
                    override_language: override_language.clone(),
                };
            }
            TabKind::Markdown { .. } | TabKind::Editor { .. } => {}
            _ => return Err(WorkspaceError::WrongTabKind),
        }
        Ok(())
    }
}

fn editor_index(space: &Space, path: &str, pin: bool) -> Option<usize> {
    // A restored workspace can already contain both spellings with different edits.
    let exact = editor_match(&space.tabs, pin, |candidate| candidate == path);
    if exact.is_some() || space.meta.env != WorkspaceEnv::Local {
        return exact;
    }
    let (drive, tail) = drive_path(path)?;
    editor_match(&space.tabs, pin, |candidate| {
        drive_path(candidate).is_some_and(|(other, rest)| {
            drive == other && tail.split(['/', '\\']).eq(rest.split(['/', '\\']))
        })
    })
}

fn drive_path(path: &str) -> Option<(u8, &str)> {
    let [drive, b':', b'/' | b'\\', ..] = path.as_bytes() else {
        return None;
    };
    drive
        .is_ascii_alphabetic()
        .then_some((drive.to_ascii_uppercase(), &path[3..]))
}

fn editor_match(tabs: &[Tab], pin: bool, accepts: impl Fn(&str) -> bool) -> Option<usize> {
    let mut matches = tabs
        .iter()
        .enumerate()
        .filter(|(_, tab)| matches!(&tab.kind, TabKind::Editor { path, .. } if accepts(path)));
    if pin {
        matches.next().map(|(index, _)| index)
    } else {
        preferred_match(matches)
    }
}

fn preferred_match<'a>(matches: impl Iterator<Item = (usize, &'a Tab)>) -> Option<usize> {
    let mut preview = None;
    for (index, tab) in matches {
        if !tab.is_preview() {
            return Some(index);
        }
        preview.get_or_insert(index);
    }
    preview
}

fn validate_name(value: &str) -> Result<(), WorkspaceError> {
    if value.is_empty() || value.contains('\0') {
        return Err(WorkspaceError::InvalidValue);
    }
    Ok(())
}

fn validate_time(value: f64) -> Result<(), WorkspaceError> {
    if !value.is_finite() || value < 0.0 {
        return Err(WorkspaceError::InvalidValue);
    }
    Ok(())
}

fn validate_env(env: &WorkspaceEnv) -> Result<(), WorkspaceError> {
    if let WorkspaceEnv::Wsl { distro } = env {
        validate_name(distro)?;
    }
    Ok(())
}

fn normalize_path(path: &str) -> std::borrow::Cow<'_, str> {
    // Windows paths can arrive with either separator. In a POSIX absolute
    // path a backslash belongs to the filename.
    if (path.starts_with('/') && !path.starts_with("//")) || !path.contains('\\') {
        path.into()
    } else {
        path.replace('\\', "/").into()
    }
}

fn suffix_under<'a>(path: &'a str, root: &str, env: &WorkspaceEnv) -> Option<&'a str> {
    let (path, root) = match (env, drive_path(path), drive_path(root)) {
        (WorkspaceEnv::Local, Some((a, path)), Some((b, root))) if a == b => (path, root),
        _ => (path, root),
    };
    path.strip_prefix(root)
        .filter(|suffix| suffix.is_empty() || suffix.starts_with('/'))
}

impl OpenTab {
    pub fn launch_file(path: String) -> Self {
        if is_markdown(&path) {
            Self::Markdown { path }
        } else {
            Self::Editor { path, pin: true }
        }
    }
}

fn is_markdown(path: &str) -> bool {
    path.rsplit_once('.').is_some_and(|(_, extension)| {
        ["md", "markdown", "mdx"]
            .iter()
            .any(|kind| extension.eq_ignore_ascii_case(kind))
    })
}

pub(crate) fn basename(path: &str) -> &str {
    path.rsplit(['/', '\\'])
        .find(|part| !part.is_empty())
        .unwrap_or(path)
}

pub(crate) fn title_from_url(url: &str) -> String {
    if url.is_empty() {
        return "preview".to_owned();
    }
    if let Ok(parsed) = url::Url::parse(url) {
        if let Some(host) = parsed.host_str() {
            return match parsed.port() {
                Some(port) => format!("{host}:{port}"),
                None => host.to_owned(),
            };
        }
    }
    url.to_owned()
}

pub(crate) fn terminal_title(terminal: &TerminalTab) -> String {
    if terminal.private {
        return "private".to_owned();
    }
    if terminal.blocks {
        return "blocks".to_owned();
    }
    terminal
        .cwd
        .as_deref()
        .filter(|cwd| !cwd.is_empty())
        .map_or("shell", basename)
        .to_owned()
}

#[cfg(test)]
#[path = "tests/model.rs"]
mod model_tests;
