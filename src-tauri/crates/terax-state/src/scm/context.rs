use serde::{Deserialize, Serialize};
use specta::Type;

const STATUS_TTL_MS: u32 = 2_000;

#[derive(Clone, Copy, Debug, Default, Deserialize, PartialEq, Eq, Type)]
#[serde(rename_all = "kebab-case")]
pub enum SidebarView {
    SourceControl,
    Explorer,
    #[default]
    Other,
}

#[derive(Clone, Debug, Default, Deserialize, Type)]
#[serde(
    tag = "kind",
    rename_all = "kebab-case",
    rename_all_fields = "camelCase"
)]
pub enum ActiveTab {
    Terminal {
        cwd: Option<String>,
    },
    Editor {
        path: String,
    },
    GitDiff {
        repo_root: String,
    },
    GitCommitFile {
        repo_root: String,
    },
    GitHistory {
        repo_root: String,
    },
    #[default]
    Other,
}

impl ActiveTab {
    fn git_root(&self) -> Option<&str> {
        match self {
            Self::GitDiff { repo_root }
            | Self::GitCommitFile { repo_root }
            | Self::GitHistory { repo_root } => Some(repo_root),
            _ => None,
        }
    }

    fn context_path(&self, explorer: Option<&str>, fallback: Option<&str>) -> Option<String> {
        let fallback = explorer.or(fallback);
        match self {
            Self::Terminal { cwd } => cwd.as_deref().or(fallback).map(str::to_owned),
            Self::Editor { path } if path.is_empty() => None,
            Self::Editor { path } => {
                let path = path.replace('\\', "/");
                Some(crate::explorer::parent_dir(&path, true, &path).to_owned())
            }
            _ => self.git_root().or(fallback).map(str::to_owned),
        }
    }
}

#[derive(Clone, Debug, Default, Deserialize, Eq, PartialEq, Serialize, Type)]
#[serde(rename_all = "camelCase")]
pub struct LoadedContext {
    pub context_path: Option<String>,
    pub repo_root: Option<String>,
    pub has_repo: bool,
    pub has_status: bool,
    pub is_loading: bool,
    pub local_error: Option<String>,
    pub last_remote_error: Option<String>,
}

impl LoadedContext {
    fn begin_refresh(mut self, context_path: String, reuse_current_repository: bool) -> Self {
        self.context_path = Some(context_path);
        self.is_loading = true;
        self.local_error = None;
        if !reuse_current_repository {
            self.repo_root = None;
            self.has_repo = false;
            self.has_status = false;
            self.last_remote_error = None;
        }
        self
    }

    fn pin_pending(&self, pinned: Option<&str>) -> bool {
        pinned.is_some_and(|root| {
            self.context_path.as_deref() != Some(root)
                || (self.is_loading && self.repo_root.as_deref() != Some(root))
        })
    }
}

#[derive(Clone, Debug, Default, Deserialize, Type)]
#[serde(rename_all = "camelCase")]
pub struct ContextInput {
    pub enabled: bool,
    pub sidebar_collapsed: bool,
    pub sidebar_view: SidebarView,
    pub active_tab: ActiveTab,
    pub explorer_git_decorations: bool,
    pub explorer_root: Option<String>,
    pub workspace_fallback_path: Option<String>,
    pub has_open_git_tab: bool,
    pub age_ms: Option<u32>,
    pub loaded: LoadedContext,
}

#[derive(Debug, Eq, PartialEq, Serialize, Type)]
#[serde(rename_all = "camelCase")]
pub struct StatusConsumers {
    pub panel: bool,
    pub git_tab: bool,
    pub explorer_decorations: bool,
}

impl StatusConsumers {
    fn from_input(input: &ContextInput) -> Self {
        Self {
            panel: !input.sidebar_collapsed && input.sidebar_view == SidebarView::SourceControl,
            git_tab: input.active_tab.git_root().is_some(),
            explorer_decorations: !input.sidebar_collapsed
                && input.sidebar_view == SidebarView::Explorer
                && input.explorer_git_decorations,
        }
    }

    fn is_live(&self) -> bool {
        self.panel || self.git_tab || self.explorer_decorations
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq, Serialize, Type)]
#[serde(rename_all = "camelCase")]
pub enum ContextRefresh {
    Reset,
    Refresh,
    Reuse,
    Clear,
    Keep,
}

#[derive(Debug, Serialize, Type)]
#[serde(rename_all = "camelCase")]
pub struct ContextPlan {
    pub active_context_path: Option<String>,
    pub summary_path: Option<String>,
    pub graph_path: Option<String>,
    pub consumers: StatusConsumers,
    pub live: bool,
    pub pin_pending: bool,
    pub reusable_repo_root: Option<String>,
    pub refresh: ContextRefresh,
    pub begin_refresh: Option<LoadedContext>,
}

pub fn plan_context(input: ContextInput, pinned: Option<&str>) -> ContextPlan {
    let active_context_path = input.active_tab.context_path(
        input.explorer_root.as_deref(),
        input.workspace_fallback_path.as_deref(),
    );
    let fixed = pinned.filter(|_| input.sidebar_view == SidebarView::SourceControl);
    let graph_path = fixed.or(active_context_path.as_deref()).map(str::to_owned);
    let consumers = StatusConsumers::from_input(&input);
    let summary_path = if input.sidebar_view == SidebarView::SourceControl || input.has_open_git_tab
    {
        graph_path.clone()
    } else {
        input.explorer_root.or(input.workspace_fallback_path)
    };
    let live = consumers.is_live();
    let refresh = plan_context_refresh(
        input.enabled,
        live,
        summary_path.as_deref(),
        &input.loaded,
        input.age_ms.unwrap_or(u32::MAX),
    );
    let pin_pending = input.loaded.pin_pending(pinned);
    let reusable_repo_root = repository_for_context(
        input.loaded.repo_root.as_deref(),
        input.loaded.context_path.as_deref(),
        summary_path.as_deref(),
    )
    .map(str::to_owned);
    let begin_refresh = if refresh == ContextRefresh::Refresh {
        summary_path
            .clone()
            .filter(|path| !path.is_empty())
            .map(|path| {
                input
                    .loaded
                    .begin_refresh(path, reusable_repo_root.is_some())
            })
    } else {
        None
    };
    ContextPlan {
        active_context_path,
        summary_path,
        graph_path,
        consumers,
        live,
        pin_pending,
        reusable_repo_root,
        refresh,
        begin_refresh,
    }
}

fn drive_path(path: &str) -> bool {
    matches!(path.as_bytes(), [letter, b':', b'/', ..] if letter.is_ascii_alphabetic())
}

fn normalize_path(path: &str) -> String {
    let mut normalized = path.replace('\\', "/");
    if normalized == "/" || (normalized.len() == 3 && drive_path(&normalized)) {
        return normalized;
    }
    normalized.truncate(normalized.trim_end_matches('/').len());
    normalized
}

fn repository_contains_context(repo_root: Option<&str>, context_path: Option<&str>) -> bool {
    let (Some(root), Some(context)) = (repo_root, context_path) else {
        return false;
    };
    if root.is_empty() || context.is_empty() {
        return false;
    }
    let mut root = normalize_path(root);
    let mut context = normalize_path(context);
    if (drive_path(&root) && drive_path(&context))
        || (root.starts_with("//") && context.starts_with("//"))
    {
        root = root.to_lowercase();
        context = context.to_lowercase();
    }
    crate::explorer::relative_to(&context, &root).is_some()
}

fn repository_for_context<'a>(
    repo_root: Option<&'a str>,
    loaded_context_path: Option<&str>,
    context_path: Option<&str>,
) -> Option<&'a str> {
    let context = context_path.filter(|path| !path.is_empty())?;
    repo_root.filter(|root| {
        loaded_context_path == Some(context)
            || repository_contains_context(Some(root), Some(context))
    })
}

fn plan_context_refresh(
    enabled: bool,
    live: bool,
    context_path: Option<&str>,
    loaded: &LoadedContext,
    age_ms: u32,
) -> ContextRefresh {
    if !enabled {
        return ContextRefresh::Reset;
    }
    let same_repo = repository_for_context(
        loaded.repo_root.as_deref(),
        loaded.context_path.as_deref(),
        context_path,
    )
    .is_some();
    if !live {
        return if same_repo || (!loaded.has_repo && loaded.repo_root.is_none()) {
            ContextRefresh::Keep
        } else {
            ContextRefresh::Clear
        };
    }
    if !loaded.is_loading && age_ms < STATUS_TTL_MS && same_repo && loaded.has_repo {
        ContextRefresh::Reuse
    } else {
        ContextRefresh::Refresh
    }
}

#[cfg(test)]
#[path = "tests/context.rs"]
mod tests;
