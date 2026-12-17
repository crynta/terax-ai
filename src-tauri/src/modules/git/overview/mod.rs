//! Read-only worktree queries. The list never runs status or walks files.
//! Details can be requested for just the visible rows. Disk usage is opt-in.

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::{Arc, OnceLock};

use futures_util::{stream, StreamExt, TryStreamExt};
use serde::Serialize;
use tauri::{AppHandle, Manager};
use tokio::sync::Semaphore;

use super::errors::{GitError, Result};
use super::plumbing::common_dir;
use super::plumbing::os_args;
use super::process::{ensure_success, inspect_local};
use super::task_state::{self, TaskRecord, TaskStatus};
use super::utils::{authorized_repo_root, ResolvedGitDirectory};
use super::worktree::{self, paths, WorktreeEntry};
use crate::modules::workspace::{WorkspaceEnv, WorkspaceRegistry};

pub(super) mod history;
pub mod size;
pub(super) mod state;
#[cfg(test)]
mod tests;
use history::{WorktreeComparison, WorktreeDefault};
use state::{WorktreeChanges, WorktreeOperation};

const WORKERS: usize = 4;
static SLOTS: Semaphore = Semaphore::const_new(WORKERS);

const OUTPUT_LIMIT: usize = 8 * 1024 * 1024;

pub(super) fn read_git(
    repo: &ResolvedGitDirectory,
    args: &[&str],
    input: Option<Vec<u8>>,
) -> Result<Vec<u8>> {
    let output = inspect_local(repo, os_args(args), input, OUTPUT_LIMIT)?;
    if output.truncated {
        return Err(GitError::command(
            "inspect worktree",
            "Git output exceeded the limit",
        ));
    }
    ensure_success(&output, "inspect worktree")?;
    if !output.stderr.is_empty() {
        return Err(GitError::command(
            "inspect worktree",
            "Git reported a warning. Check permissions and retry.",
        ));
    }
    Ok(output.stdout)
}

// Keep the permit in the blocking task. A dropped IPC future cannot free a
// slot while Git is still running on a network drive.
pub(super) async fn bounded<T: Send + 'static>(
    job: impl FnOnce() -> Result<T> + Send + 'static,
) -> Result<T> {
    let permit = SLOTS.acquire().await.expect("static semaphore");
    tauri::async_runtime::spawn_blocking(move || {
        let _permit = permit;
        job()
    })
    .await
    .map_err(|e| GitError::command("worktree worker", e.to_string()))?
}

#[derive(Debug, Serialize, specta::Type)]
#[serde(rename_all = "camelCase")]
pub struct WorktreeRow {
    pub entry: WorktreeEntry,
    /// Committer date in Unix seconds.
    pub last_commit: Option<i64>,
    /// None if the task store could not be read.
    pub managed_by_terax: Option<bool>,
}

#[derive(Debug, Serialize, specta::Type)]
#[serde(rename_all = "camelCase")]
pub struct WorktreeOverview {
    pub default_branch: WorktreeDefault,
    pub worktrees: Vec<WorktreeRow>,
}

pub(super) fn managed(
    tasks: &[TaskRecord],
    entry: &WorktreeEntry,
    entries: &[WorktreeEntry],
) -> bool {
    tasks.iter().any(|t| {
        if t.status == TaskStatus::Archived {
            return false;
        }
        // A manual worktree move leaves the task store pointing at the old
        // location. Only match the branch within the same repository.
        let matches =
            |name: &str, e: &WorktreeEntry| paths::same(Path::new(name), Path::new(&e.path));
        matches(&t.path, entry)
            || (entry.branch.as_ref() == Some(&t.branch)
                && entries.iter().any(|e| matches(&t.root, e))
                && !entries.iter().any(|e| matches(&t.path, e)))
    })
}

fn overview(
    registry: &WorkspaceRegistry,
    root: &str,
    workspace: &WorkspaceEnv,
    selected: Option<&str>,
    home: Option<&Path>,
) -> Result<WorktreeOverview> {
    // The existing list grants access by opening each linked checkout's
    // .git file. Defer those reads until a caller actually asks for a row.
    let (repo, entries) = worktree::listed_repository(registry, root, workspace)?;
    let (default_branch, dates) = history::metadata(&repo, selected, &entries);
    let tasks = home
        .filter(|_| !workspace.is_wsl())
        .and_then(|path| task_state::read_tasks(path).ok());
    Ok(WorktreeOverview {
        default_branch,
        worktrees: entries
            .iter()
            .map(|entry| WorktreeRow {
                last_commit: entry.head.as_ref().and_then(|h| dates.get(h)).copied(),
                managed_by_terax: tasks.as_ref().map(|tasks| managed(tasks, entry, &entries)),
                entry: entry.clone(),
            })
            .collect(),
    })
}

#[derive(Debug, Serialize, specta::Type)]
#[serde(rename_all = "camelCase")]
pub struct WorktreeDetails {
    pub path: String,
    pub head: Option<String>,
    pub comparison: WorktreeComparison,
    pub changes: Option<WorktreeChanges>,
    pub operations: Option<Vec<WorktreeOperation>>,
    pub unavailable: Option<String>,
}

#[derive(Debug, Serialize, specta::Type)]
#[serde(rename_all = "camelCase")]
pub struct WorktreeDetailsResult {
    pub default_branch: WorktreeDefault,
    pub worktrees: Vec<WorktreeDetails>,
}

fn checkout(
    registry: &WorkspaceRegistry,
    repo: &ResolvedGitDirectory,
    common: &Path,
    entry: &WorktreeEntry,
) -> Result<(ResolvedGitDirectory, PathBuf)> {
    if entry.bare {
        return Err(GitError::Unsupported("bare repository without a checkout"));
    }
    if let Some(error) = &entry.access_error {
        return Err(GitError::command("worktree folder", error));
    }
    if !entry.exists {
        return Err(GitError::NotADirectory(entry.path.clone()));
    }
    let root = Path::new(&entry.path);
    let dir = if entry.is_main {
        if !paths::directory(root)? || std::fs::canonicalize(root.join(".git"))? != common {
            return Err(GitError::InvalidPath(entry.path.clone()));
        }
        common.to_path_buf()
    } else {
        let private = paths::linked_dir(root, common)?;
        registry.authorize_derived(root, &repo.local_path)?;
        private
    };
    Ok((
        authorized_repo_root(registry, &entry.path, &WorkspaceEnv::Local)?,
        dir,
    ))
}

struct Pending {
    entry: WorktreeEntry,
    checkout: Result<(ResolvedGitDirectory, PathBuf)>,
    comparison: Arc<OnceLock<WorktreeComparison>>,
}

struct Batch {
    repo: ResolvedGitDirectory,
    default: WorktreeDefault,
    shallow: bool,
    rows: Vec<Pending>,
}

impl Batch {
    fn prepare(
        registry: &WorkspaceRegistry,
        root: &str,
        workspace: &WorkspaceEnv,
        selected: Option<&str>,
        paths: &[String],
    ) -> Result<Self> {
        let (repo, entries) = worktree::listed_repository(registry, root, workspace)?;
        // The authorized WSL repository can answer history queries by OID.
        // Never feed its Linux gitdir or a linked checkout to host filesystem APIs.
        let (common, shallow) = if workspace.is_wsl() {
            let shallow =
                match read_git(&repo, &["rev-parse", "--is-shallow-repository"], None).as_deref() {
                    Ok(b"true\n") => true,
                    Ok(b"false\n") => false,
                    _ => {
                        return Err(GitError::Unsupported(
                            "worktree history is not supported by this WSL Git",
                        ))
                    }
                };
            (None, shallow)
        } else {
            let common = common_dir(&repo)?;
            let shallow = common.join("shallow").try_exists()?;
            (Some(common), shallow)
        };
        let default = history::default_branch(&repo, selected);
        let mut comparisons = HashMap::<_, Arc<OnceLock<_>>>::new();
        let rows = entries
            .into_iter()
            .filter(|entry| {
                paths.is_empty()
                    || paths
                        .iter()
                        .any(|path| worktree::same_checkout(workspace, &entry.path, path))
            })
            .map(|entry| Pending {
                checkout: match &common {
                    Some(dir) => checkout(registry, &repo, dir, &entry),
                    None => Err(GitError::Unsupported(
                        "worktree file inspection is not supported in WSL",
                    )),
                },
                comparison: comparisons.entry(entry.head.clone()).or_default().clone(),
                entry,
            })
            .collect();
        Ok(Self {
            repo,
            default,
            shallow,
            rows,
        })
    }

    async fn run(self) -> Result<WorktreeDetailsResult> {
        let Self {
            repo,
            default,
            shallow,
            rows,
        } = self;
        let worktrees = stream::iter(rows)
            .map(|row| {
                let (repo, default) = (repo.clone(), default.clone());
                bounded(move || {
                    let entry = row.entry;
                    let comparison = *row.comparison.get_or_init(|| {
                        history::compare(&repo, entry.head.as_deref(), &default, shallow)
                    });
                    let mut details = WorktreeDetails {
                        comparison,
                        path: entry.path.clone(),
                        head: entry.head.clone(),
                        changes: None,
                        operations: None,
                        unavailable: None,
                    };
                    match row.checkout {
                        Err(e) => details.unavailable = Some(e.to_string()),
                        Ok((worktree, dir)) => {
                            match state::operations(&dir) {
                                Ok(ops) => details.operations = Some(ops),
                                Err(e) => details.unavailable = Some(e.to_string()),
                            }
                            match state::changes(&worktree, &entry, shallow) {
                                Ok(changes) => details.changes = Some(changes),
                                Err(e) => details.unavailable = Some(e.to_string()),
                            }
                        }
                    }
                    Ok(details)
                })
            })
            .buffered(WORKERS)
            .try_collect()
            .await?;
        Ok(WorktreeDetailsResult {
            default_branch: default,
            worktrees,
        })
    }
}

#[tauri::command]
#[specta::specta]
pub async fn git_worktree_overview(
    repo_root: String,
    default_ref: Option<String>,
    workspace: Option<WorkspaceEnv>,
    app: AppHandle,
) -> std::result::Result<WorktreeOverview, String> {
    bounded(move || {
        overview(
            &app.state::<WorkspaceRegistry>(),
            &repo_root,
            &WorkspaceEnv::from_option(workspace),
            default_ref.as_deref(),
            dirs::home_dir().as_deref(),
        )
    })
    .await
    .map_err(Into::into)
}

#[tauri::command]
#[specta::specta]
pub async fn git_worktree_details(
    repo_root: String,
    paths: Vec<String>,
    default_ref: Option<String>,
    workspace: Option<WorkspaceEnv>,
    app: AppHandle,
) -> std::result::Result<WorktreeDetailsResult, String> {
    let batch = bounded(move || {
        Batch::prepare(
            &app.state::<WorkspaceRegistry>(),
            &repo_root,
            &WorkspaceEnv::from_option(workspace),
            default_ref.as_deref(),
            &paths,
        )
    })
    .await?;
    batch.run().await.map_err(Into::into)
}
