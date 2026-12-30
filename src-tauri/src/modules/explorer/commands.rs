use std::path::Component;

use tauri::Webview;
use terax_state::explorer::Preferences;

use super::*;
use crate::modules::fs::clipboard::fs_clipboard_paths;
use crate::modules::fs::copy::{copy_to_directory, CopyFailure, CopyResult, MAX_COPY_SOURCES};
use crate::modules::fs::index::FileIndexState;
use crate::modules::fs::mutate::{
    authorize_mutation_entry, create_dir, create_file, fs_move_impl, note_changed,
    resolve_authorized_root, FsDeleteBatchResult, FsMoveResult,
};

/// Returns this page's stable Explorer ID for a space and workspace root.
#[tauri::command]
#[specta::specta]
pub async fn explorer_open(
    app: AppHandle,
    webview: Webview,
    space_id: String,
    root: String,
    workspace: Option<WorkspaceEnv>,
    preferences: Preferences,
    token: String,
) -> Result<String, String> {
    if space_id.is_empty() || space_id.len() > 256 {
        return Err("invalid explorer space ID".into());
    }
    let owner = webview.label().to_owned();
    fs::blocking(move || {
        let workspace = WorkspaceEnv::from_option(workspace);
        let display = if cfg!(windows) && !workspace.is_wsl() {
            root.replace('\\', "/")
        } else {
            root
        };
        let resolved = resolve_path(&display, &workspace);
        if !resolved.is_absolute()
            || resolved
                .components()
                .any(|component| component == Component::ParentDir)
        {
            return Err("explorer root must be an absolute path".into());
        }
        let display = if resolved.file_name().is_some() && display.ends_with('/') {
            display.trim_end_matches('/').to_owned()
        } else {
            display
        };
        let canonical =
            resolve_authorized_root(&display, &workspace, &app.state::<WorkspaceRegistry>())?;
        if !canonical.is_dir() {
            return Err("explorer root must be a directory".into());
        }
        let state = app.state::<ExplorerState>();
        let stream = app.state::<StateStream>();
        let root = stream
            .with_open_window(&owner, &token, || {
                let mut registry = lock(&state.registry);
                if let Some(root_id) =
                    registry.find(&owner, &space_id, &display, &canonical, &workspace)
                {
                    registry.touch(&root_id);
                    return Ok(registry.roots[&root_id].root.clone());
                }
                registry.next_root_id = registry
                    .next_root_id
                    .checked_add(1)
                    .ok_or("explorer root ID space exhausted")?;
                let root_id = registry.next_root_id.to_string();
                let tree = Explorer::new(display.clone(), preferences);
                let initial_meta =
                    serde_json::to_value(&tree.meta).expect("Explorer meta serializes");
                let root = Arc::new(Root::new(
                    root_id.clone(),
                    owner.clone(),
                    display,
                    canonical,
                    workspace,
                    tree,
                ));
                stream.publish_batch([
                    (root.topic().as_str(), Change::Entities(Entities::default())),
                    (root.meta_topic().as_str(), Change::Replace(initial_meta)),
                ]);
                registry.roots.insert(
                    root_id.clone(),
                    Registration {
                        root: root.clone(),
                        space_id,
                    },
                );
                registry.touch(&root_id);
                registry.evict(&app, &owner);
                Ok::<Arc<Root>, String>(root)
            })
            .map_err(str::to_owned)??;
        check_current(&app, &root, &owner)?;
        root.set_preferences(&app, preferences);
        Ok(root.id.clone())
    })
    .await
}

fn registered(app: &AppHandle, webview: &Webview, root_id: &str) -> Result<Arc<Root>, String> {
    app.state::<ExplorerState>().get(root_id, webview.label())
}

impl Root {
    fn check_path(&self, path: &str) -> Result<PathBuf, String> {
        if model::relative_to(path, &self.display).is_none()
            && path != self.display.trim_end_matches('/')
        {
            return Err("path is outside the explorer root".into());
        }
        let resolved = resolve_path(path, &self.workspace);
        if !resolved.is_absolute()
            || resolved
                .components()
                .any(|component| component == Component::ParentDir)
        {
            return Err("invalid explorer path".into());
        }
        Ok(resolved)
    }

    fn check_mutation(&self, app: &AppHandle, path: &str) -> Result<PathBuf, String> {
        let resolved = self.check_path(path)?;
        let registry = app.state::<WorkspaceRegistry>();
        if !registry.is_authorized(&self.canonical) {
            return Err("explorer root is no longer authorized".into());
        }
        authorize_mutation_entry(&resolved, &self.canonical)?;
        Ok(resolved)
    }
}

#[tauri::command]
#[specta::specta]
pub async fn explorer_set_expanded(
    app: AppHandle,
    webview: Webview,
    root_id: String,
    path: String,
    expanded: bool,
) -> Result<(), String> {
    let root = registered(&app, &webview, &root_id)?;
    let owner = webview.label().to_owned();
    fs::blocking(move || {
        check_current(&app, &root, &owner)?;
        root.check_path(&path)?;
        let mut session = lock(&root.session);
        if !session.tree.is_directory(&path) {
            return Err("explorer directory is not loaded".into());
        }
        if !session.tree.set_expanded(&path, expanded) {
            return Ok(());
        }
        let mut delta = Entities::default();
        root.sync_watches(&app, &mut session);
        if expanded && session.active {
            root.refresh_dirs(&app, &mut session, BTreeSet::from([path]), &mut delta);
        }
        root.publish(&app, &session, delta, true);
        Ok(())
    })
    .await
}

#[tauri::command]
#[specta::specta]
pub async fn explorer_refresh(
    app: AppHandle,
    webview: Webview,
    root_id: String,
    path: String,
) -> Result<(), String> {
    let root = registered(&app, &webview, &root_id)?;
    let owner = webview.label().to_owned();
    fs::blocking(move || {
        check_current(&app, &root, &owner)?;
        root.check_path(&path)?;
        root.refresh_with(&app, |tree| tree.refresh_targets(path));
        Ok(())
    })
    .await
}

#[tauri::command]
#[specta::specta]
pub async fn explorer_set_preferences(
    app: AppHandle,
    webview: Webview,
    root_id: String,
    preferences: Preferences,
) -> Result<(), String> {
    let root = registered(&app, &webview, &root_id)?;
    let owner = webview.label().to_owned();
    fs::blocking(move || {
        check_current(&app, &root, &owner)?;
        root.set_preferences(&app, preferences);
        Ok(())
    })
    .await
}

#[tauri::command]
#[specta::specta]
pub async fn explorer_create(
    app: AppHandle,
    webview: Webview,
    root_id: String,
    parent: String,
    name: String,
    directory: bool,
) -> Result<(), String> {
    let root = registered(&app, &webview, &root_id)?;
    let owner = webview.label().to_owned();
    fs::blocking(move || {
        check_current(&app, &root, &owner)?;
        root.check_path(&parent)?;
        root.authorize_dir(&app, &parent)?;
        let name = name.trim();
        if name.is_empty()
            || Path::new(name).is_absolute()
            || Path::new(name)
                .components()
                .any(|component| !matches!(component, Component::Normal(_)))
        {
            return Err("invalid explorer entry name".into());
        }
        let name = if cfg!(windows) && !root.workspace.is_wsl() {
            std::borrow::Cow::Owned(name.replace('\\', "/"))
        } else {
            std::borrow::Cow::Borrowed(name)
        };
        let path = model::join_path(&parent, &name);
        let resolved = root.check_path(&path)?;
        if path == parent || resolved == resolve_path(&parent, &root.workspace) {
            return Err("invalid explorer entry name".into());
        }
        let actual_parent = root.parent(&path);
        let (ancestor, result) = if directory {
            let ancestor = create_ancestor(&root, &actual_parent)?;
            (ancestor, create_dir(&resolved))
        } else {
            root.check_mutation(&app, &path)?;
            (actual_parent.clone(), create_file(&resolved))
        };
        // Recursive creation can add intermediate entries even when a later step fails.
        note_changed(&app.state::<FileIndexState>(), &resolved);
        root.refresh_paths(&app, [ancestor, actual_parent]);
        result
    })
    .await
}

fn create_ancestor(root: &Root, parent: &str) -> Result<String, String> {
    let mut ancestor = parent.to_owned();
    loop {
        let resolved = resolve_path(&ancestor, &root.workspace);
        match resolved.symlink_metadata() {
            Ok(_) => {
                let canonical = resolved.canonicalize().map_err(|error| error.to_string())?;
                if !canonical.starts_with(&root.canonical) {
                    return Err("directory is outside the authorized explorer root".into());
                }
                return Ok(ancestor);
            }
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => {
                let next = root.parent(&ancestor);
                if next == ancestor {
                    return Err(error.to_string());
                }
                ancestor = next;
            }
            Err(error) => return Err(error.to_string()),
        }
    }
}

#[tauri::command]
#[specta::specta]
pub async fn explorer_rename(
    app: AppHandle,
    webview: Webview,
    root_id: String,
    path: String,
    name: String,
) -> Result<Option<String>, String> {
    let root = registered(&app, &webview, &root_id)?;
    let Some(to) = model::plan_rename(&path, &name, cfg!(windows) && !root.workspace.is_wsl())
    else {
        return Ok(None);
    };
    let owner = webview.label().to_owned();
    fs::blocking(move || {
        check_current(&app, &root, &owner)?;
        match move_entry(&app, &root, &path, &to, None)? {
            FsMoveResult::Moved => Ok(Some(to)),
            FsMoveResult::Conflict { .. } => {
                Err("an entry already exists at the rename destination".into())
            }
        }
    })
    .await
}

#[tauri::command]
#[specta::specta]
pub async fn explorer_relative_path(
    app: AppHandle,
    webview: Webview,
    root_id: String,
    path: String,
) -> Result<String, String> {
    let root = registered(&app, &webview, &root_id)?;
    Ok(model::relative_path_for_copy(&root.display, &path).to_owned())
}

#[tauri::command]
#[specta::specta]
pub async fn explorer_plan_move(
    app: AppHandle,
    webview: Webview,
    root_id: String,
    sources: Vec<String>,
    hovered_path: Option<String>,
    inside_explorer: bool,
) -> Result<Vec<model::MoveItem>, String> {
    let root = registered(&app, &webview, &root_id)?;
    fs::blocking(move || {
        let windows = cfg!(windows) && !root.workspace.is_wsl();
        let hovered = {
            let session = lock(&root.session);
            hovered_path
                .as_deref()
                .map(|path| (path, session.tree.is_directory(path)))
        };
        let Some(target) =
            model::move_target(&sources, &root.display, hovered, inside_explorer, windows)
        else {
            return Ok(Vec::new());
        };
        let items = model::plan_batch_move(sources, target, windows);
        for item in &items {
            root.check_path(&item.from)?;
            root.check_path(&item.to)?;
        }
        Ok(items)
    })
    .await
}

#[tauri::command]
#[specta::specta]
pub async fn explorer_move(
    app: AppHandle,
    webview: Webview,
    root_id: String,
    from: String,
    to: String,
    expected_conflict: Option<String>,
) -> Result<FsMoveResult, String> {
    let root = registered(&app, &webview, &root_id)?;
    let owner = webview.label().to_owned();
    fs::blocking(move || {
        check_current(&app, &root, &owner)?;
        move_entry(&app, &root, &from, &to, expected_conflict.as_deref())
    })
    .await
}

fn move_entry(
    app: &AppHandle,
    root: &Root,
    from: &str,
    to: &str,
    expected: Option<&str>,
) -> Result<FsMoveResult, String> {
    let source = root.check_mutation(app, from)?;
    let destination = root.check_mutation(app, to)?;
    let moved = fs_move_impl(from, to, &root.canonical, expected, &root.workspace)?;
    if moved == FsMoveResult::Moved {
        let index = app.state::<FileIndexState>();
        note_changed(&index, &source);
        note_changed(&index, &destination);
        root.refresh_paths(app, [root.parent(from), root.parent(to)]);
    }
    Ok(moved)
}

#[tauri::command]
#[specta::specta]
pub async fn explorer_delete(
    app: AppHandle,
    webview: Webview,
    root_id: String,
    paths: Vec<String>,
) -> Result<FsDeleteBatchResult, String> {
    let root = registered(&app, &webview, &root_id)?;
    let owner = webview.label().to_owned();
    fs::blocking(move || {
        check_current(&app, &root, &owner)?;
        let mut result = FsDeleteBatchResult {
            deleted: Vec::new(),
            failed: 0,
        };
        let mut changed = BTreeSet::new();
        for path in plan_trash(&root, paths) {
            match root.check_mutation(&app, &path).and_then(|resolved| {
                // The trash library receives the entry path, never the target of a symlink.
                trash_entry(&root.workspace, &path, &resolved)?;
                note_changed(&app.state::<FileIndexState>(), &resolved);
                Ok(())
            }) {
                Ok(()) => {
                    changed.insert(root.parent(&path));
                    result.deleted.push(path);
                }
                Err(error) => {
                    log::debug!("explorer trash failed for {path}: {error}");
                    result.failed += 1;
                }
            }
        }
        root.refresh_paths(&app, changed);
        Ok(result)
    })
    .await
}

fn plan_trash(root: &Root, mut paths: Vec<String>) -> Vec<String> {
    if cfg!(windows) && !root.workspace.is_wsl() {
        for path in &mut paths {
            *path = path.replace('\\', "/");
        }
    }
    let mut entries: Vec<_> = paths
        .into_iter()
        .map(|path| {
            let info = root.check_path(&path).ok().and_then(|resolved| {
                authorize_mutation_entry(&resolved, &root.canonical).ok()?;
                let metadata = resolved.symlink_metadata().ok()?;
                let entry = resolved
                    .parent()?
                    .canonicalize()
                    .ok()?
                    .join(resolved.file_name()?);
                Some((entry, metadata.is_dir()))
            });
            (path, info)
        })
        .collect();
    let directories: BTreeSet<_> = entries
        .iter()
        .filter_map(|(_, info)| {
            let (path, is_dir) = info.as_ref()?;
            is_dir.then_some(path.clone())
        })
        .collect();
    entries.retain(|(_, info)| {
        info.as_ref().is_none_or(|(path, _)| {
            !path
                .ancestors()
                .skip(1)
                .any(|ancestor| directories.contains(ancestor))
        })
    });
    // A selected link must stay in place until entries reached through it are trashed.
    entries.sort_by_key(|(path, _)| std::cmp::Reverse(path.matches('/').count()));
    entries.into_iter().map(|(path, _)| path).collect()
}

fn trash_entry(workspace: &WorkspaceEnv, _path: &str, resolved: &Path) -> Result<(), String> {
    if let WorkspaceEnv::Wsl { distro: _distro } = workspace {
        #[cfg(windows)]
        {
            // The workspace resolver uses native Windows paths for drvfs.
            // Move those same files through Windows Recycle Bin.
            use std::path::Prefix;
            let native_drive = matches!(resolved.components().next(), Some(Component::Prefix(prefix))
                if matches!(prefix.kind(), Prefix::Disk(_) | Prefix::VerbatimDisk(_)));
            if !native_drive {
                if _path.contains('\\') {
                    return Err("WSL trash paths must use POSIX separators".into());
                }
                return super::super::workspace::wsl_exec_capture(
                    _distro,
                    "gio",
                    &["trash", "--", _path],
                )
                .map(|_| ());
            }
        }
        #[cfg(not(windows))]
        return Err("WSL trash is available only on Windows".into());
    }
    trash::delete(resolved).map_err(|error| error.to_string())
}

#[tauri::command]
#[specta::specta]
pub async fn explorer_copy(
    app: AppHandle,
    webview: Webview,
    root_id: String,
    sources: Vec<String>,
    dest_dir: String,
    rename_on_conflict: Option<bool>,
) -> Result<CopyResult, String> {
    let root = registered(&app, &webview, &root_id)?;
    let owner = webview.label().to_owned();
    fs::blocking(move || {
        check_current(&app, &root, &owner)?;
        copy_into(
            &app,
            &root,
            &root.canonical,
            sources,
            dest_dir,
            rename_on_conflict.unwrap_or(false),
        )
    })
    .await
}

#[tauri::command]
#[specta::specta]
pub async fn explorer_paste(
    app: AppHandle,
    webview: Webview,
    root_id: String,
    selected: Option<String>,
) -> Result<CopyResult, String> {
    let root = registered(&app, &webview, &root_id)?;
    let owner = webview.label().to_owned();
    let internal = lock(&app.state::<ExplorerState>().registry)
        .clipboard
        .get(&owner)
        .cloned();
    let os_paths = if internal.is_some() {
        Vec::new()
    } else {
        fs_clipboard_paths(app.clone()).await?
    };
    fs::blocking(move || {
        check_current(&app, &root, &owner)?;
        let dest_dir = {
            let session = lock(&root.session);
            // The caller already resolved a selected file to its parent. A
            // missing folder must never turn into a paste beside that folder.
            let selected = selected
                .as_deref()
                .map(|path| (path, session.tree.is_directory(path)));
            model::paste_target_dir(selected, &root.display)
                .ok_or("the destination folder is no longer available")?
                .to_owned()
        };
        let (sources, failed) = if let Some(clipboard) = &internal {
            if !app
                .state::<WorkspaceRegistry>()
                .is_authorized(&clipboard.root)
            {
                return Err("clipboard source workspace is no longer authorized".into());
            }
            clipboard.resolve()
        } else {
            native_clipboard(os_paths)?
        };
        let mut result = if sources.is_empty() {
            CopyResult::default()
        } else {
            let source_root = internal.as_ref().map_or(&root.canonical, |clip| &clip.root);
            copy_into(&app, &root, source_root, sources, dest_dir, true)?
        };
        result.failed.extend(failed);
        Ok(result)
    })
    .await
}

fn check_current(app: &AppHandle, root: &Arc<Root>, owner: &str) -> Result<(), String> {
    let current = app.state::<ExplorerState>().get(&root.id, owner)?;
    if !Arc::ptr_eq(root, &current) {
        return Err("explorer root changed before the operation".into());
    }
    Ok(())
}

fn copy_into(
    app: &AppHandle,
    root: &Root,
    source_root: &Path,
    sources: Vec<String>,
    dest_dir: String,
    rename_on_conflict: bool,
) -> Result<CopyResult, String> {
    root.check_path(&dest_dir)?;
    let dest = root.authorize_dir(app, &dest_dir)?;
    if !app.state::<WorkspaceRegistry>().is_authorized(source_root) {
        return Err("copy source workspace is no longer authorized".into());
    }
    let result = copy_to_directory(
        sources,
        &dest_dir,
        &dest,
        &root.workspace,
        Some(source_root),
        &app.state::<FileIndexState>(),
        rename_on_conflict,
    )?;
    if !result.created.is_empty() {
        root.refresh_paths(app, [dest_dir]);
    }
    Ok(result)
}

/// Stores the selection in this page's file clipboard. The source workspace and
/// its paths are authorized again at paste time, including across spaces.
#[tauri::command]
#[specta::specta]
pub async fn explorer_clipboard_set(
    app: AppHandle,
    webview: Webview,
    root_id: String,
    paths: Vec<String>,
) -> Result<(), String> {
    let root = registered(&app, &webview, &root_id)?;
    let owner = webview.label().to_owned();
    fs::blocking(move || {
        if paths.len() > MAX_COPY_SOURCES {
            return Err(format!("copy at most {MAX_COPY_SOURCES} items at a time"));
        }
        let entries =
            model::exclude_nested_sources(paths, cfg!(windows) && !root.workspace.is_wsl())
                .into_iter()
                .map(|path| {
                    let resolved = root.check_mutation(&app, &path)?;
                    resolved
                        .symlink_metadata()
                        .map_err(|error| error.to_string())?;
                    Ok(resolved)
                })
                .collect::<Result<Vec<_>, String>>()?;
        let state = app.state::<ExplorerState>();
        let mut registry = lock(&state.registry);
        if !registry
            .roots
            .get(&root_id)
            .is_some_and(|item| item.root.owner == owner && Arc::ptr_eq(&item.root, &root))
        {
            return Err("explorer root changed while preparing the clipboard".into());
        }
        if entries.is_empty() {
            registry.clipboard.remove(&owner);
        } else {
            registry.clipboard.insert(
                owner,
                Arc::new(Clipboard {
                    root: root.canonical.clone(),
                    entries,
                }),
            );
        }
        Ok(())
    })
    .await
}

fn clipboard_entry(resolved: &Path, root: &Path) -> Result<String, String> {
    let canonical = resolved
        .parent()
        .ok_or("clipboard entry has no parent")?
        .canonicalize()
        .map_err(|error| error.to_string())?;
    if !canonical.starts_with(root) {
        return Err("clipboard source is outside its authorized workspace".into());
    }
    let filename = resolved.file_name().ok_or("clipboard entry has no name")?;
    let resolved = canonical.join(filename);
    Ok(to_canon(resolved))
}

fn native_clipboard(paths: Vec<String>) -> Result<(Vec<String>, Vec<CopyFailure>), String> {
    if paths.len() > MAX_COPY_SOURCES {
        return Err(format!("copy at most {MAX_COPY_SOURCES} items at a time"));
    }
    // A clipboard path belongs to the host, even when pasting into WSL.
    let mut sources = Vec::new();
    let mut failed = Vec::new();
    for source in paths {
        if Path::new(&source).is_absolute() {
            sources.push(source);
        } else {
            failed.push(CopyFailure {
                source,
                message: "copy source must be absolute".into(),
            });
        }
    }
    Ok((sources, failed))
}

impl Clipboard {
    fn resolve(&self) -> (Vec<String>, Vec<CopyFailure>) {
        let mut sources = Vec::new();
        let mut failed = Vec::new();
        for path in &self.entries {
            match clipboard_entry(path, &self.root) {
                Ok(source) => sources.push(source),
                Err(message) => failed.push(CopyFailure {
                    source: to_canon(path),
                    message,
                }),
            }
        }
        (sources, failed)
    }
}

#[cfg(test)]
#[path = "tests/clipboard.rs"]
mod clipboard_tests;

#[cfg(test)]
#[path = "tests/mutations.rs"]
mod mutation_tests;
