use tauri::{AppHandle, Manager};
use terax_state::scm::RemoteAction;

use crate::modules::git::operations;
use crate::modules::git::types::{
    DiscardEntry, GitBranchListResult, GitCommitFileChange, GitCommitResult, GitDiffContentResult,
    GitDiffResult, GitHistoryCursor, GitHistoryPage, GitLogEntry, GitPanelSnapshot, GitPushResult,
    GitRepoInfo, GitStatusSnapshot, UnstageEntry,
};
use crate::modules::workspace::{WorkspaceEnv, WorkspaceRegistry};

async fn blocking<F, T>(app: AppHandle, f: F) -> Result<T, String>
where
    F: FnOnce(&WorkspaceRegistry) -> Result<T, String> + Send + 'static,
    T: Send + 'static,
{
    tauri::async_runtime::spawn_blocking(move || {
        let registry = app.state::<WorkspaceRegistry>();
        f(&registry)
    })
    .await
    .map_err(|e| e.to_string())?
}

pub(crate) async fn mutation<F, T>(
    app: AppHandle,
    repo_root: String,
    workspace: Option<WorkspaceEnv>,
    remote: Option<RemoteAction>,
    f: F,
) -> Result<T, String>
where
    F: FnOnce(&WorkspaceRegistry, &str, &WorkspaceEnv) -> Result<T, String> + Send + 'static,
    T: Send + 'static,
{
    let workspace = WorkspaceEnv::from_option(workspace);
    tauri::async_runtime::spawn_blocking(move || {
        let registry = app.state::<WorkspaceRegistry>();
        let result = f(&registry, &repo_root, &workspace);
        super::super::scm::mutated(
            &app,
            &registry,
            &repo_root,
            &workspace,
            remote,
            result.as_ref().map(|_| ()).map_err(String::as_str),
        );
        result
    })
    .await
    .map_err(|error| error.to_string())?
}

#[tauri::command]
#[specta::specta]
pub async fn git_resolve_repo(
    cwd: String,
    workspace: Option<WorkspaceEnv>,
    app: AppHandle,
) -> Result<Option<GitRepoInfo>, String> {
    let workspace = WorkspaceEnv::from_option(workspace);
    blocking(app, move |r| {
        operations::resolve_repo(r, &cwd, &workspace).map_err(Into::into)
    })
    .await
}

#[tauri::command]
#[specta::specta]
pub async fn git_panel_snapshot(
    cwd: String,
    workspace: Option<WorkspaceEnv>,
    app: AppHandle,
) -> Result<GitPanelSnapshot, String> {
    let workspace = WorkspaceEnv::from_option(workspace);
    blocking(app, move |r| {
        operations::panel_snapshot(r, &cwd, &workspace).map_err(Into::into)
    })
    .await
}

#[tauri::command]
#[specta::specta]
pub async fn git_status(
    repo_root: String,
    workspace: Option<WorkspaceEnv>,
    app: AppHandle,
) -> Result<GitStatusSnapshot, String> {
    let workspace = WorkspaceEnv::from_option(workspace);
    blocking(app, move |r| {
        operations::status(r, &repo_root, &workspace).map_err(Into::into)
    })
    .await
}

#[tauri::command]
#[specta::specta]
pub async fn git_diff(
    repo_root: String,
    path: Option<String>,
    staged: bool,
    workspace: Option<WorkspaceEnv>,
    app: AppHandle,
) -> Result<GitDiffResult, String> {
    let workspace = WorkspaceEnv::from_option(workspace);
    blocking(app, move |r| {
        operations::diff(r, &repo_root, path.as_deref(), staged, &workspace).map_err(Into::into)
    })
    .await
}

#[tauri::command]
#[specta::specta]
pub async fn git_diff_content(
    repo_root: String,
    path: String,
    staged: bool,
    original_path: Option<String>,
    workspace: Option<WorkspaceEnv>,
    app: AppHandle,
) -> Result<GitDiffContentResult, String> {
    let workspace = WorkspaceEnv::from_option(workspace);
    blocking(app, move |r| {
        operations::diff_content(
            r,
            &repo_root,
            &path,
            staged,
            original_path.as_deref(),
            &workspace,
        )
        .map_err(Into::into)
    })
    .await
}

#[tauri::command]
#[specta::specta]
pub async fn git_stage(
    repo_root: String,
    paths: Vec<String>,
    workspace: Option<WorkspaceEnv>,
    app: AppHandle,
) -> Result<(), String> {
    mutation(
        app,
        repo_root,
        workspace,
        None,
        move |r, repo_root, workspace| {
            operations::stage(r, repo_root, &paths, workspace).map_err(Into::into)
        },
    )
    .await
}

#[tauri::command]
#[specta::specta]
pub async fn git_unstage(
    repo_root: String,
    entries: Vec<UnstageEntry>,
    workspace: Option<WorkspaceEnv>,
    app: AppHandle,
) -> Result<(), String> {
    mutation(
        app,
        repo_root,
        workspace,
        None,
        move |r, repo_root, workspace| {
            operations::unstage(r, repo_root, &entries, workspace).map_err(Into::into)
        },
    )
    .await
}

#[tauri::command]
#[specta::specta]
pub async fn git_discard(
    repo_root: String,
    entries: Vec<DiscardEntry>,
    workspace: Option<WorkspaceEnv>,
    app: AppHandle,
) -> Result<(), String> {
    mutation(
        app,
        repo_root,
        workspace,
        None,
        move |r, repo_root, workspace| {
            operations::discard(r, repo_root, &entries, workspace).map_err(Into::into)
        },
    )
    .await
}

#[derive(serde::Deserialize, specta::Type)]
#[serde(untagged)]
pub enum CommitMessage {
    New(String),
    Amend { amend: String },
}

#[tauri::command]
#[specta::specta]
pub async fn git_commit(
    repo_root: String,
    message: CommitMessage,
    workspace: Option<WorkspaceEnv>,
    app: AppHandle,
) -> Result<GitCommitResult, String> {
    mutation(
        app,
        repo_root,
        workspace,
        None,
        move |r, repo_root, workspace| {
            let (text, amend) = match message {
                CommitMessage::New(text) => (text, false),
                CommitMessage::Amend { amend: text } => (text, true),
            };
            operations::commit(r, repo_root, &text, amend, workspace).map_err(Into::into)
        },
    )
    .await
}

#[tauri::command]
#[specta::specta]
pub async fn git_fetch(
    repo_root: String,
    workspace: Option<WorkspaceEnv>,
    app: AppHandle,
) -> Result<(), String> {
    mutation(
        app,
        repo_root,
        workspace,
        Some(RemoteAction::Fetch),
        move |r, repo_root, workspace| {
            operations::fetch(r, repo_root, workspace).map_err(Into::into)
        },
    )
    .await
}

#[tauri::command]
#[specta::specta]
pub async fn git_pull_ff_only(
    repo_root: String,
    workspace: Option<WorkspaceEnv>,
    app: AppHandle,
) -> Result<(), String> {
    mutation(
        app,
        repo_root,
        workspace,
        Some(RemoteAction::Pull),
        move |r, repo_root, workspace| {
            operations::pull_ff_only(r, repo_root, workspace).map_err(Into::into)
        },
    )
    .await
}

#[tauri::command]
#[specta::specta]
pub async fn git_push(
    repo_root: String,
    set_upstream: Option<bool>,
    workspace: Option<WorkspaceEnv>,
    app: AppHandle,
) -> Result<GitPushResult, String> {
    mutation(
        app,
        repo_root,
        workspace,
        Some(RemoteAction::Push),
        move |r, repo_root, workspace| {
            operations::push(r, repo_root, set_upstream.unwrap_or(false), workspace)
                .map_err(Into::into)
        },
    )
    .await
}

#[tauri::command]
#[specta::specta]
pub async fn git_log(
    repo_root: String,
    limit: Option<u32>,
    before_sha: Option<String>,
    workspace: Option<WorkspaceEnv>,
    app: AppHandle,
) -> Result<Vec<GitLogEntry>, String> {
    let workspace = WorkspaceEnv::from_option(workspace);
    blocking(app, move |r| {
        operations::log(
            r,
            &repo_root,
            limit.unwrap_or(30),
            before_sha.as_deref(),
            &workspace,
        )
        .map_err(Into::into)
    })
    .await
}

#[tauri::command]
#[specta::specta]
pub async fn git_history_page(
    repo_root: String,
    limit: Option<u32>,
    cursor: Option<GitHistoryCursor>,
    workspace: Option<WorkspaceEnv>,
    app: AppHandle,
) -> Result<GitHistoryPage, String> {
    let workspace = WorkspaceEnv::from_option(workspace);
    blocking(app, move |r| {
        operations::history_page(r, &repo_root, limit.unwrap_or(30), cursor, &workspace)
            .map_err(Into::into)
    })
    .await
}

#[tauri::command]
#[specta::specta]
pub async fn git_show_commit(
    repo_root: String,
    sha: String,
    workspace: Option<WorkspaceEnv>,
    app: AppHandle,
) -> Result<GitDiffResult, String> {
    let workspace = WorkspaceEnv::from_option(workspace);
    blocking(app, move |r| {
        operations::show_commit_diff(r, &repo_root, &sha, &workspace).map_err(Into::into)
    })
    .await
}

#[tauri::command]
#[specta::specta]
pub async fn git_commit_files(
    repo_root: String,
    sha: String,
    workspace: Option<WorkspaceEnv>,
    app: AppHandle,
) -> Result<Vec<GitCommitFileChange>, String> {
    let workspace = WorkspaceEnv::from_option(workspace);
    blocking(app, move |r| {
        operations::commit_files(r, &repo_root, &sha, &workspace).map_err(Into::into)
    })
    .await
}

#[tauri::command]
#[specta::specta]
pub async fn git_commit_file_diff(
    repo_root: String,
    sha: String,
    path: String,
    original_path: Option<String>,
    workspace: Option<WorkspaceEnv>,
    app: AppHandle,
) -> Result<GitDiffContentResult, String> {
    let workspace = WorkspaceEnv::from_option(workspace);
    blocking(app, move |r| {
        operations::commit_file_diff(
            r,
            &repo_root,
            &sha,
            &path,
            original_path.as_deref(),
            &workspace,
        )
        .map_err(Into::into)
    })
    .await
}

#[tauri::command]
#[specta::specta]
pub async fn git_remote_url(
    repo_root: String,
    name: Option<String>,
    workspace: Option<WorkspaceEnv>,
    app: AppHandle,
) -> Result<Option<String>, String> {
    let remote = name.unwrap_or_else(|| "origin".to_string());
    let workspace = WorkspaceEnv::from_option(workspace);
    blocking(app, move |r| {
        operations::remote_url(r, &repo_root, &remote, &workspace).map_err(Into::into)
    })
    .await
}

#[tauri::command]
#[specta::specta]
pub async fn git_history_remote_web(
    repo_root: String,
    workspace: Option<WorkspaceEnv>,
    app: AppHandle,
) -> Result<Option<terax_state::history::RemoteWebInfo>, String> {
    let workspace = WorkspaceEnv::from_option(workspace);
    blocking(app, move |r| {
        let remote = operations::remote_url(r, &repo_root, "origin", &workspace)?;
        Ok(terax_state::history::parse_remote_web_url(
            remote.as_deref(),
        ))
    })
    .await
}

#[tauri::command]
#[specta::specta]
pub async fn git_list_branches(
    repo_root: String,
    workspace: Option<WorkspaceEnv>,
    app: AppHandle,
) -> Result<GitBranchListResult, String> {
    let workspace = WorkspaceEnv::from_option(workspace);
    blocking(app, move |r| {
        operations::list_branches(r, &repo_root, &workspace).map_err(Into::into)
    })
    .await
}

#[tauri::command]
#[specta::specta]
pub async fn git_checkout_branch(
    repo_root: String,
    branch: String,
    workspace: Option<WorkspaceEnv>,
    app: AppHandle,
) -> Result<(), String> {
    mutation(
        app,
        repo_root,
        workspace,
        None,
        move |r, repo_root, workspace| {
            operations::checkout_branch(r, repo_root, &branch, workspace).map_err(Into::into)
        },
    )
    .await
}
