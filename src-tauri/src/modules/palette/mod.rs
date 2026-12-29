use std::collections::HashMap;
use std::sync::atomic::{AtomicU32, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{SystemTime, UNIX_EPOCH};

use serde::{Deserialize, Serialize};
use specta::Type;
use tauri::{AppHandle, Manager, Webview};
use terax_state::palette::history::{HistorySnapshot, HistoryStore, LegacyHistory};
use terax_state::palette::{
    PaletteContentHit, PaletteFileHit, PalettePlan, PaletteQuery, PaletteRows, PaletteSources,
};

use super::fs::{blocking, grep, index::FileIndexState, search};
use super::history::HistoryState;
use super::workspace::WorkspaceEnv;

#[derive(Default)]
pub struct PaletteState {
    store: Mutex<Option<Arc<HistoryStore>>>,
    generations: Mutex<HashMap<String, Arc<AtomicU32>>>,
}

impl PaletteState {
    fn begin(&self, label: &str, generation: u32) -> Option<Arc<AtomicU32>> {
        let mut generations = self.generations.lock().unwrap_or_else(|e| e.into_inner());
        let latest = generations.entry(label.to_owned()).or_default();
        (generation > latest.fetch_max(generation, Ordering::Relaxed)).then(|| latest.clone())
    }

    pub fn close(&self, label: &str) {
        if let Some(latest) = self
            .generations
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .remove(label)
        {
            latest.store(0, Ordering::Relaxed);
        }
    }
}

// Called on the blocking pool. An unreadable file remains intact and can be retried.
pub(crate) fn history_store(app: &AppHandle) -> Result<Arc<HistoryStore>, String> {
    let state = app.state::<PaletteState>();
    let mut store = state.store.lock().unwrap_or_else(|e| e.into_inner());
    if let Some(store) = store.as_ref() {
        return Ok(store.clone());
    }
    let path = app
        .path()
        .app_data_dir()
        .map_err(|e| e.to_string())?
        .join("terax-palette.json");
    let loaded = Arc::new(HistoryStore::open(path).map_err(|e| e.to_string())?);
    *store = Some(loaded.clone());
    Ok(loaded)
}

#[derive(Deserialize, Type)]
#[serde(rename_all = "camelCase")]
pub struct PaletteScope {
    root: Option<String>,
    #[serde(default)]
    workspace: WorkspaceEnv,
    #[serde(default)]
    show_hidden: bool,
}

fn workspace_key(workspace: &WorkspaceEnv) -> String {
    match workspace {
        WorkspaceEnv::Local => "local".into(),
        WorkspaceEnv::Wsl { distro } => format!("wsl:{distro}"),
    }
}

#[derive(Serialize, Type)]
pub struct PaletteReply {
    generation: u32,
    rows: Option<PaletteRows>,
}

#[tauri::command]
#[specta::specta]
pub async fn palette_query(
    webview: Webview,
    app: AppHandle,
    query: Option<PaletteQuery>,
    scope: PaletteScope,
    generation: u32,
) -> Result<PaletteReply, String> {
    let latest = app
        .state::<PaletteState>()
        .begin(webview.label(), generation);
    let (Some(latest), Some(query)) = (latest, query) else {
        return Ok(PaletteReply {
            generation,
            rows: None,
        });
    };
    let ticket = latest.clone();
    let result = blocking(move || {
        let cancelled = || ticket.load(Ordering::Relaxed) != generation;
        if cancelled() {
            return Ok(None);
        }
        let history = history_store(&app)?.snapshot();
        run_query(
            query,
            scope,
            &history,
            &app.state::<FileIndexState>(),
            &app.state::<HistoryState>(),
            &cancelled,
        )
    })
    .await;
    let rows = if latest.load(Ordering::Relaxed) == generation {
        result?
    } else {
        None
    };
    Ok(PaletteReply { generation, rows })
}

fn run_query(
    query: PaletteQuery,
    scope: PaletteScope,
    history: &HistorySnapshot,
    index: &FileIndexState,
    shell_history: &HistoryState,
    cancelled: &(dyn Fn() -> bool + Sync),
) -> Result<Option<PaletteRows>, String> {
    let root = scope.root.as_deref().filter(|root| !root.is_empty());
    let workspace = workspace_key(&scope.workspace);
    let plan = query.plan(root.is_some());
    let mut sources = PaletteSources {
        root,
        workspace: &workspace,
        history,
        files: Vec::new(),
        content: Vec::new(),
        shell_history: Vec::new(),
    };
    match (&plan, root) {
        (
            PalettePlan::Files {
                target,
                lookup: true,
            },
            Some(root),
        ) => {
            #[cfg(windows)]
            let file_query = target.query.replace('\\', "/");
            #[cfg(not(windows))]
            let file_query = target.query.clone();
            let result = search::run_search(
                index,
                root.into(),
                file_query,
                Some(100),
                Some(scope.workspace),
                Some(scope.show_hidden),
                search::SearchOptions {
                    files_only: true,
                    with_indices: true,
                },
                cancelled,
            )?;
            sources.files = result
                .hits
                .into_iter()
                .map(|hit| PaletteFileHit {
                    path: hit.path,
                    rel: hit.rel,
                    name: hit.name,
                    score: hit.score,
                    indices: hit.indices,
                })
                .collect();
        }
        (PalettePlan::Content { term, lookup: true }, Some(root)) => {
            let result = grep::run_grep_interactive(
                term.clone(),
                root.into(),
                Some(80),
                Some(scope.workspace),
                cancelled,
            )?;
            sources.content = result
                .hits
                .into_iter()
                .map(|hit| PaletteContentHit {
                    path: hit.path,
                    rel: hit.rel,
                    line: hit.line,
                    text: hit.text,
                })
                .collect();
        }
        (PalettePlan::History { term }, _) => {
            sources.shell_history = shell_history.list(term, 60);
        }
        _ => {}
    }
    Ok((!cancelled()).then(|| query.rank(plan, sources)))
}

#[tauri::command]
#[specta::specta]
pub async fn palette_record_use(app: AppHandle, id: String) -> Result<(), String> {
    let now = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_err(|e| e.to_string())?
        .as_millis() as u64;
    blocking(move || {
        history_store(&app)?
            .record_use(&id, now)
            .map_err(|e| e.to_string())
    })
    .await
}

fn record_recent_file(
    store: &HistoryStore,
    root: &str,
    path: &str,
    workspace: &WorkspaceEnv,
) -> Result<(), String> {
    if [root, path]
        .iter()
        .any(|entry| super::fs::check_ai_path(std::path::Path::new(entry)).is_err())
    {
        return Ok(());
    }
    store
        .record_recent_file(root, path, &workspace_key(workspace))
        .map_err(|e| e.to_string())
}

#[tauri::command]
#[specta::specta]
pub async fn palette_record_recent_file(
    app: AppHandle,
    root: String,
    path: String,
    workspace: WorkspaceEnv,
) -> Result<(), String> {
    blocking(move || {
        let store = history_store(&app)?;
        record_recent_file(&store, &root, &path, &workspace)
    })
    .await
}

#[tauri::command]
#[specta::specta]
pub async fn palette_migrate_legacy(
    webview: Webview,
    app: AppHandle,
    input: LegacyHistory,
) -> Result<(), String> {
    if webview.label() != "main" {
        return Err("the main window owns legacy palette storage".into());
    }
    let handle = app.clone();
    let last_check = blocking(move || {
        let store = history_store(&handle)?;
        store.migrate_legacy(input).map_err(|e| e.to_string())?;
        Ok(store.snapshot().last_check())
    })
    .await?;
    super::updater::start_after_migration(&app, last_check);
    Ok(())
}

#[cfg(test)]
#[path = "tests/generations.rs"]
mod tests;
