use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::{Arc, OnceLock};
use std::time::SystemTime;

use futures_util::{stream, StreamExt, TryStreamExt};
use serde::Serialize;
use tauri::{Manager, WebviewWindow};

use super::errors::{GitError, Result};
use super::utils::ResolvedGitDirectory;
use crate::modules::state_stream::StateStream;
use crate::modules::workspace::{WorkspaceEnv, WorkspaceRegistry};

mod catalog;
mod history;
#[cfg(test)]
mod history_tests;
mod paths;
mod request;
mod size;
mod state;
#[cfg(test)]
mod state_tests;
#[cfg(test)]
mod tests;

use catalog::{Catalog, WorktreeIdentity, CHANGED};
use history::{WorktreeComparison, WorktreeDefault};
use request::{Job, Request, WORKERS};
use size::WorktreeSize;
use state::{WorktreeChanges, WorktreeOperation};

#[derive(Debug, Serialize, specta::Type)]
#[serde(rename_all = "camelCase")]
pub struct WorktreeStatusSnapshot {
    pub started_at_ms: u64,
    pub finished_at_ms: u64,
    pub changes: WorktreeChanges,
}

#[derive(Debug, Serialize, specta::Type)]
#[serde(rename_all = "camelCase")]
pub struct WorktreeDetails {
    pub path: String,
    pub head: Option<String>,
    pub comparison: WorktreeComparison,
    pub status_snapshot: Option<WorktreeStatusSnapshot>,
    pub operations: Option<Vec<WorktreeOperation>>,
    pub unavailable: Option<String>,
}

#[derive(Debug, Serialize, specta::Type)]
#[serde(rename_all = "camelCase")]
pub struct WorktreeDetailsResult {
    pub default_branch: WorktreeDefault,
    pub worktrees: Vec<WorktreeDetails>,
}

struct Batch {
    catalog: Catalog,
    selected: Option<String>,
    branches: history::Branches,
    shallow: bool,
    checkout_config: bool,
}

struct Inspection {
    detail: WorktreeDetails,
    checkout: Option<CheckedCheckout>,
}

struct CheckedCheckout {
    dir: PathBuf,
    id: paths::CheckoutId,
    inputs: StatusInputs,
    upstream: Option<history::Upstream>,
}

#[derive(PartialEq, Eq)]
struct StatusInputs {
    index: Option<FileStamp>,
    config: Option<FileStamp>,
    worktree_config: Option<FileStamp>,
}

#[derive(PartialEq, Eq)]
struct FileStamp {
    len: u64,
    modified: SystemTime,
    created: Option<SystemTime>,
}

fn stamp(path: PathBuf) -> Result<Option<FileStamp>> {
    match std::fs::symlink_metadata(path) {
        Ok(meta) if meta.is_file() && !paths::is_link(&meta) => Ok(Some(FileStamp {
            len: meta.len(),
            modified: meta.modified()?,
            created: meta.created().ok(),
        })),
        Ok(_) => Err(GitError::Unsupported(CHANGED)),
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(None),
        Err(error) => Err(error.into()),
    }
}

impl StatusInputs {
    fn read(common: &Path, dir: &Path) -> Result<Self> {
        Ok(Self {
            index: stamp(dir.join("index"))?,
            config: stamp(common.join("config"))?,
            worktree_config: stamp(dir.join("config.worktree"))?,
        })
    }
}

fn now_ms() -> Result<u64> {
    SystemTime::now()
        .duration_since(SystemTime::UNIX_EPOCH)
        .ok()
        .and_then(|elapsed| u64::try_from(elapsed.as_millis()).ok())
        .ok_or(GitError::Unsupported("Check the system clock and retry."))
}

impl Batch {
    fn prepare(
        job: &Job,
        registry: &WorkspaceRegistry,
        root: &str,
        workspace: &WorkspaceEnv,
        selected: Option<String>,
    ) -> Result<Self> {
        let catalog = Catalog::read(job, registry, root, workspace)?;
        let shallow = match job
            .git(&catalog.repo, &["rev-parse", "--is-shallow-repository"])?
            .as_slice()
        {
            b"true\n" => true,
            b"false\n" => false,
            _ => {
                return Err(GitError::Unsupported(
                    "Git did not identify the history depth.",
                ))
            }
        };
        let checkout_config =
            catalog.rows.len() > 1 && !job.git(&catalog.repo, history::CHECKOUT_CONFIG)?.is_empty();
        let branches = history::branches(job, &catalog.repo, selected.as_deref())?;
        Ok(Self {
            catalog,
            selected,
            branches,
            shallow,
            checkout_config,
        })
    }

    fn detail(
        &self,
        job: &Job,
        registry: &WorkspaceRegistry,
        path: String,
        memo: &OnceLock<WorktreeComparison>,
    ) -> Result<Inspection> {
        let row = self.catalog.find(&path)?;
        let comparison = *memo.get_or_init(|| {
            history::compare(
                job,
                &self.catalog.repo,
                row.head.as_deref(),
                &self.branches.default,
                self.shallow,
            )
        });
        job.check()?;
        let mut detail = WorktreeDetails {
            path,
            head: row.head.clone(),
            comparison,
            status_snapshot: None,
            operations: None,
            unavailable: None,
        };
        let mut read = || -> Result<_> {
            let (repo, dir) = self.catalog.checkout(registry, row)?;
            let id = paths::checkout_id(&repo.local_path, &dir)?;
            let inputs = StatusInputs::read(self.catalog.common_dir()?, &dir)?;
            let operations = state::operations(&dir)?;
            let upstream = self.branches.upstream(
                job,
                &repo,
                row.branch.as_deref(),
                self.checkout_config && self.catalog.repo.git_path != repo.git_path,
            )?;
            let started_at_ms = now_ms()?;
            let mut changes = state::changes(job, &repo, row, self.shallow)?;
            let finished_at_ms = now_ms()?;
            if changes.upstream.as_deref() != upstream.as_ref().map(|u| u.name.as_str()) {
                return Err(GitError::Unsupported(CHANGED));
            }
            if upstream.as_ref().is_none_or(|u| u.commit.is_none()) {
                changes.upstream_divergence = None;
            }
            if self.catalog.checkout(registry, row)?.1 != dir
                || paths::checkout_id(&repo.local_path, &dir)? != id
                || operations != state::operations(&dir)?
                || finished_at_ms < started_at_ms
                || inputs != StatusInputs::read(self.catalog.common_dir()?, &dir)?
            {
                return Err(GitError::Unsupported(CHANGED));
            }
            detail.operations = Some(operations);
            detail.status_snapshot = Some(WorktreeStatusSnapshot {
                started_at_ms,
                finished_at_ms,
                changes,
            });
            Ok(CheckedCheckout {
                dir,
                id,
                inputs,
                upstream,
            })
        };
        let checkout = match read() {
            Ok(value) => Some(value),
            Err(error) => {
                job.check()?;
                detail.unavailable = Some(error.to_string());
                None
            }
        };
        Ok(Inspection { detail, checkout })
    }

    fn verify(&self, job: &Job, registry: &WorkspaceRegistry, rows: &[Inspection]) -> Result<()> {
        let repo = &self.catalog.repo;
        let current = Self::prepare(
            job,
            registry,
            &repo.git_path,
            &repo.workspace,
            self.selected.clone(),
        )?;
        if self.branches.default != current.branches.default
            || self.shallow != current.shallow
            || self.checkout_config != current.checkout_config
        {
            return Err(GitError::Unsupported(
                "The comparison branch changed. Refresh the worktree list.",
            ));
        }
        for Inspection { detail, checkout } in rows {
            job.check()?;
            let row = current.catalog.find(&detail.path)?;
            if row != self.catalog.find(&detail.path)? {
                return Err(GitError::Unsupported(CHANGED));
            }
            if let Some(original) = checkout {
                let (repo, dir) = current.catalog.checkout(registry, row)?;
                if dir != original.dir
                    || paths::checkout_id(&repo.local_path, &dir)? != original.id
                    || StatusInputs::read(current.catalog.common_dir()?, &dir)? != original.inputs
                    || detail.operations.as_ref() != Some(&state::operations(&dir)?)
                    || current.branches.upstream(
                        job,
                        &repo,
                        row.branch.as_deref(),
                        current.checkout_config && current.catalog.repo.git_path != repo.git_path,
                    )? != original.upstream
                {
                    return Err(GitError::Unsupported(CHANGED));
                }
            }
        }
        Ok(())
    }
}

pub(crate) fn cancel_window(owner: &str) {
    request::cancel(owner, None);
}

#[tauri::command]
#[specta::specta]
pub fn git_worktree_cancel(request_id: String, token: String, window: WebviewWindow) {
    request::cancel_current(
        &window.state::<StateStream>(),
        window.label(),
        &token,
        &request_id,
    );
}

#[tauri::command]
#[specta::specta]
pub async fn git_worktree_overview(
    repo_root: String,
    workspace: Option<WorkspaceEnv>,
    request_id: String,
    token: String,
    window: WebviewWindow,
) -> std::result::Result<Vec<WorktreeIdentity>, String> {
    let stream = window.state::<StateStream>();
    let request = Request::admit(&stream, window.label(), &token, request_id)?;
    let app = window.app_handle().clone();
    let rows = request
        .job
        .run(move |job| {
            let workspace = WorkspaceEnv::from_option(workspace);
            let registry = app.state::<WorkspaceRegistry>();
            Ok(Catalog::read(job, &registry, &repo_root, &workspace)?.rows)
        })
        .await?;
    request.finish(&stream, &token, rows)
}

#[tauri::command]
#[specta::specta]
pub async fn git_worktree_details(
    repo_root: String,
    paths: Vec<String>,
    default_ref: Option<String>,
    workspace: Option<WorkspaceEnv>,
    request_id: String,
    token: String,
    window: WebviewWindow,
) -> std::result::Result<WorktreeDetailsResult, String> {
    if paths.is_empty()
        || paths.len() > 64
        || paths.iter().collect::<HashSet<_>>().len() != paths.len()
    {
        return Err("Choose between one and 64 distinct checkouts.".into());
    }
    let stream = window.state::<StateStream>();
    let request = Request::admit(&stream, window.label(), &token, request_id)?;
    let job = &request.job;
    let app = window.app_handle().clone();
    let batch = Arc::new(
        job.run(move |job| {
            let workspace = WorkspaceEnv::from_option(workspace);
            Batch::prepare(
                job,
                &app.state::<WorkspaceRegistry>(),
                &repo_root,
                &workspace,
                default_ref,
            )
        })
        .await?,
    );
    let mut comparisons = HashMap::<_, Arc<OnceLock<WorktreeComparison>>>::new();
    let mut pending = Vec::with_capacity(paths.len());
    for path in paths {
        let row = batch.catalog.find(&path)?;
        let memo = comparisons.entry(row.head.clone()).or_default().clone();
        pending.push((path, memo));
    }
    let worktrees: Vec<_> = stream::iter(pending)
        .map(|(path, memo)| {
            let batch = batch.clone();
            let app = window.app_handle().clone();
            job.run(move |job| batch.detail(job, &app.state::<WorkspaceRegistry>(), path, &memo))
        })
        .buffered(WORKERS)
        .try_collect()
        .await?;
    let app = window.app_handle().clone();
    let result = job
        .run(move |job| {
            batch.verify(job, &app.state::<WorkspaceRegistry>(), &worktrees)?;
            Ok(WorktreeDetailsResult {
                default_branch: batch.branches.default.clone(),
                worktrees: worktrees.into_iter().map(|row| row.detail).collect(),
            })
        })
        .await?;
    request.finish(&stream, &token, result)
}

#[tauri::command]
#[specta::specta]
pub async fn git_worktree_size(
    repo_root: String,
    path: String,
    workspace: Option<WorkspaceEnv>,
    request_id: String,
    token: String,
    window: WebviewWindow,
) -> std::result::Result<WorktreeSize, String> {
    let stream = window.state::<StateStream>();
    let request = Request::admit(&stream, window.label(), &token, request_id)?;
    let app = window.app_handle().clone();
    let result = request
        .job
        .run(move |job| {
            let workspace = WorkspaceEnv::from_option(workspace);
            let registry = app.state::<WorkspaceRegistry>();
            let catalog = Catalog::read(job, &registry, &repo_root, &workspace)?;
            let row = catalog.find(&path)?;
            let (repo, dir) = catalog.checkout(&registry, row)?;
            let id = paths::checkout_id(&repo.local_path, &dir)?;
            let size = size::measure(
                job,
                &registry,
                &repo.local_path,
                catalog.common_dir()?,
                id.root,
                size::ENTRY_LIMIT,
            )?;
            let current = Catalog::read(job, &registry, &repo_root, &workspace)?;
            if current.find(&path)? != row
                || current.checkout(&registry, row)?.1 != dir
                || paths::checkout_id(&repo.local_path, &dir)? != id
            {
                return Err(GitError::Unsupported(CHANGED));
            }
            Ok(size)
        })
        .await?;
    request.finish(&stream, &token, result)
}
