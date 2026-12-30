use tauri::{AppHandle, Manager};

use super::*;
use crate::modules::workspace::{WorkspaceEnv, WorkspaceRegistry};

async fn blocking<T: Send + 'static>(
    app: AppHandle,
    read: impl FnOnce(&Github, &AppHandle) -> Result<T> + Send + 'static,
) -> Result<T> {
    tauri::async_runtime::spawn_blocking(move || read(&app.state::<Github>(), &app))
        .await
        .unwrap_or_else(|error| Err(GithubProblem::failed(error.to_string())))
}

/// The repository on GitHub this folder belongs to. Asks `gh` once, then
/// answers from memory until the remotes change.
#[tauri::command]
#[specta::specta]
pub async fn github_repository(
    folder: String,
    workspace: Option<WorkspaceEnv>,
    app: AppHandle,
) -> Result<GithubRepo> {
    let workspace = WorkspaceEnv::from_option(workspace);
    blocking(app, move |github, app| {
        github.repository(&app.state::<WorkspaceRegistry>(), &folder, &workspace)
    })
    .await
}

#[tauri::command]
#[specta::specta]
pub async fn github_item(repo: GithubRepo, number: u32, app: AppHandle) -> Result<GithubItem> {
    let ticket = app.state::<Github>().ask("item");
    blocking(app, move |github, _| {
        github.item(&repo, number, Some(&ticket))
    })
    .await
}

#[tauri::command]
#[specta::specta]
pub async fn github_files(
    repo: GithubRepo,
    number: u32,
    base: String,
    head: String,
    app: AppHandle,
) -> Result<GithubFiles> {
    let ticket = app.state::<Github>().ask("files");
    blocking(app, move |github, _| {
        github.files(&repo, number, &base, &head, Some(&ticket))
    })
    .await
}

#[tauri::command]
#[specta::specta]
pub async fn github_mine(repo: GithubRepo, app: AppHandle) -> Result<Vec<GithubFound>> {
    blocking(app, move |github, _| github.mine(&repo)).await
}

#[tauri::command]
#[specta::specta]
pub async fn github_search(
    repo: GithubRepo,
    words: String,
    app: AppHandle,
) -> Result<Vec<GithubFound>> {
    blocking(app, move |github, _| github.search(&repo, &words)).await
}

#[tauri::command]
#[specta::specta]
pub async fn github_checks(
    repo: GithubRepo,
    number: u32,
    head: String,
    app: AppHandle,
) -> Result<Option<GithubChecks>> {
    let ticket = app.state::<Github>().ask("checks");
    blocking(app, move |github, _| {
        github.pull_checks(&repo, number, &head, Some(&ticket))
    })
    .await
}

/// Only an explicit user action can open a pull request.
/// Before submitting, explain that GitHub uses the current branch tip.
/// A push can change it after the commit check.
#[tauri::command]
#[specta::specta]
pub async fn github_create(
    folder: String,
    workspace: Option<WorkspaceEnv>,
    repo: GithubRepo,
    request: GithubCreate,
    app: AppHandle,
) -> Result<GithubCreated> {
    let workspace = WorkspaceEnv::from_option(workspace);
    blocking(app, move |github, app| {
        github.create(
            &app.state::<WorkspaceRegistry>(),
            &folder,
            &workspace,
            &repo,
            &request,
        )
    })
    .await
}

/// Only the person's click in the panel calls this. Agents have no tool for it.
#[tauri::command]
#[specta::specta]
pub async fn github_merge(
    repo: GithubRepo,
    number: u32,
    method: MergeMethod,
    head: String,
    app: AppHandle,
) -> Result<()> {
    blocking(app, move |github, _| {
        github.merge(&repo, number, method, &head)
    })
    .await
}
