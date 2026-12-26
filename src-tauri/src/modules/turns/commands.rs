use serde::Serialize;
use tauri::{AppHandle, Manager};

use super::super::git::commands::mutation;
use super::super::git::review_page::{self, FilePatch, FileRequest, Page, PageProblem, PageScope};
use super::super::git::turn_marks::LeftOut;
use super::super::git::turn_restore::{self, RestorePreview, RestoreTo, UndoOutcome, UndoRequest};
use super::super::state_stream::StateStream;
use super::super::workspace::{WorkspaceEnv, WorkspaceRegistry};
use super::FolderTurns;

async fn blocking<T, E>(
    app: AppHandle,
    failed: impl FnOnce(String) -> E,
    read: impl FnOnce(&AppHandle, &WorkspaceRegistry) -> Result<T, E> + Send + 'static,
) -> Result<T, E>
where
    T: Send + 'static,
    E: Send + 'static,
{
    tauri::async_runtime::spawn_blocking(move || read(&app, &app.state::<WorkspaceRegistry>()))
        .await
        .unwrap_or_else(|error| Err(failed(error.to_string())))
}

#[derive(Debug, Serialize, specta::Type)]
pub struct ReviewPage {
    #[serde(flatten)]
    page: Page,
    /// The turns of this folder, so the card need not wait for the topic.
    turns: FolderTurns,
}

/// Freezes the folder and lists what changed. Also brings its turns up to date.
#[tauri::command]
#[specta::specta]
pub async fn review_page(
    root: String,
    scope: PageScope,
    workspace: Option<WorkspaceEnv>,
    app: AppHandle,
) -> Result<ReviewPage, PageProblem> {
    let workspace = WorkspaceEnv::from_option(workspace);
    blocking(
        app,
        |message| PageProblem::Failed { message },
        move |app, registry| {
            let (page, book) = review_page::page(registry, &root, &scope, &workspace)?;
            let turns = &app.state::<StateStream>().turns;
            let turns = turns.remember(&page.root, book);
            Ok(ReviewPage { page, turns })
        },
    )
    .await
}

#[tauri::command]
#[specta::specta]
pub async fn review_files(
    root: String,
    from: String,
    to: String,
    files: Vec<FileRequest>,
    spacing: bool,
    app: AppHandle,
) -> Result<Vec<FilePatch>, String> {
    blocking(
        app,
        |e| e,
        move |_, registry| {
            review_page::files(registry, &root, &from, &to, &files, spacing).map_err(Into::into)
        },
    )
    .await
}

#[tauri::command]
#[specta::specta]
pub async fn review_lines(
    root: String,
    id: String,
    first: u32,
    count: u32,
    app: AppHandle,
) -> Result<Vec<String>, String> {
    blocking(
        app,
        |e| e,
        move |_, registry| {
            review_page::lines(registry, &root, &id, first, count).map_err(Into::into)
        },
    )
    .await
}

#[tauri::command]
#[specta::specta]
pub async fn review_picture(
    root: String,
    id: String,
    path: String,
    app: AppHandle,
) -> Result<Option<String>, String> {
    blocking(
        app,
        |e| e,
        move |_, registry| review_page::picture(registry, &root, &id, &path).map_err(Into::into),
    )
    .await
}

#[tauri::command]
#[specta::specta]
pub async fn review_mark_reviewed(
    root: String,
    tree: String,
    left_out: Vec<LeftOut>,
    app: AppHandle,
) -> Result<(), String> {
    blocking(
        app,
        |e| e,
        move |_, registry| {
            review_page::mark_reviewed(registry, &root, &tree, left_out).map_err(Into::into)
        },
    )
    .await
}

#[tauri::command]
#[specta::specta]
pub async fn review_undo(
    root: String,
    request: UndoRequest,
    app: AppHandle,
) -> Result<UndoOutcome, String> {
    mutation(app, root, None, None, move |registry, root, _| {
        turn_restore::undo(registry, root, &request).map_err(Into::into)
    })
    .await
}

#[tauri::command]
#[specta::specta]
pub async fn review_restore_preview(
    root: String,
    to: RestoreTo,
    app: AppHandle,
) -> Result<RestorePreview, String> {
    blocking(
        app,
        |e| e,
        move |app, registry| {
            let working = app.state::<StateStream>().turns.working(registry, &root);
            turn_restore::preview(registry, &root, to, working).map_err(Into::into)
        },
    )
    .await
}

#[tauri::command]
#[specta::specta]
pub async fn review_restore(
    root: String,
    to: RestoreTo,
    expected: Option<String>,
    app: AppHandle,
) -> Result<UndoOutcome, String> {
    let turns = app.clone();
    mutation(app, root, None, None, move |registry, root, _| {
        let working = turns.state::<StateStream>().turns.working(registry, root);
        turn_restore::restore(registry, root, to, expected.as_deref(), working).map_err(Into::into)
    })
    .await
}
