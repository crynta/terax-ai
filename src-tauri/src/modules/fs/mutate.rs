use super::blocking;
use super::index::FileIndexState;
use crate::modules::workspace::{resolve_path, WorkspaceEnv, WorkspaceRegistry};
use serde::Serialize;
use std::io;
use std::path::Path;
use tauri::{AppHandle, Manager, State};

/// Tells the file-list cache that something under `path` changed. The watcher
/// only covers expanded directories, so our own mutations report themselves.
pub(crate) fn note_changed(index: &FileIndexState, entry: &Path) {
    note_dir_changed(index, entry.parent().unwrap_or(entry));
}

pub(super) fn note_dir_changed(index: &FileIndexState, dir: &Path) {
    let canonical = std::fs::canonicalize(dir).unwrap_or_else(|_| dir.to_path_buf());
    index.note_change(&super::to_canon(canonical));
}

#[derive(Debug, PartialEq, Eq, Serialize, specta::Type)]
#[serde(
    tag = "status",
    rename_all = "snake_case",
    rename_all_fields = "camelCase"
)]
pub enum FsMoveResult {
    Moved,
    Conflict { replaceable: bool, token: String },
}

#[derive(Debug, PartialEq, Eq, Serialize, specta::Type)]
#[serde(rename_all = "camelCase")]
pub struct FsDeleteBatchResult {
    pub(crate) deleted: Vec<String>,
    pub(crate) failed: usize,
}

fn metadata_if_exists(path: &Path) -> io::Result<Option<std::fs::Metadata>> {
    match std::fs::symlink_metadata(path) {
        Ok(metadata) => Ok(Some(metadata)),
        Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(None),
        Err(error) => Err(error),
    }
}

fn is_conflict(error: &io::Error) -> bool {
    matches!(
        error.kind(),
        io::ErrorKind::AlreadyExists | io::ErrorKind::DirectoryNotEmpty
    )
}

pub(crate) fn resolve_authorized_root(
    root: &str,
    workspace: &WorkspaceEnv,
    registry: &WorkspaceRegistry,
) -> Result<std::path::PathBuf, String> {
    let resolved = resolve_path(root, workspace);
    let canonical = registry
        .canonicalize_cached(resolved)
        .map_err(|error| format!("workspace root is not accessible: {error}"))?;
    if registry.is_authorized(&canonical) {
        Ok(canonical)
    } else {
        Err(format!(
            "workspace root is not authorized: {}",
            canonical.display()
        ))
    }
}

pub(crate) fn authorize_mutation_entry(path: &Path, root: &Path) -> Result<(), String> {
    let parent = path
        .parent()
        .ok_or_else(|| format!("path has no parent: {}", path.display()))?;
    let canonical = std::fs::canonicalize(parent)
        .map_err(|error| format!("path parent is not accessible: {error}"))?;
    if canonical.starts_with(root) {
        Ok(())
    } else {
        Err(format!(
            "path is outside the authorized workspace: {}",
            path.display()
        ))
    }
}

#[cfg(unix)]
fn conflict_token(metadata: &std::fs::Metadata) -> String {
    use std::os::unix::fs::MetadataExt;
    format!(
        "{}:{}:{}:{}:{}:{}",
        metadata.dev(),
        metadata.ino(),
        metadata.mode(),
        metadata.size(),
        metadata.mtime(),
        metadata.mtime_nsec()
    )
}

#[cfg(target_os = "windows")]
fn conflict_token(metadata: &std::fs::Metadata) -> String {
    use std::os::windows::fs::MetadataExt;
    format!(
        "{}:{}:{}:{}",
        metadata.file_attributes(),
        metadata.creation_time(),
        metadata.last_write_time(),
        metadata.file_size()
    )
}

fn try_case_rename(from: &Path, to: &Path) -> bool {
    if from.parent() != to.parent() || from == to {
        return false;
    }
    let (Some(parent), Some(old), Some(new)) = (from.parent(), from.file_name(), to.file_name())
    else {
        return false;
    };
    if !old.eq_ignore_ascii_case(new) {
        let (Some(old), Some(new)) = (old.to_str(), new.to_str()) else {
            return false;
        };
        if old.to_lowercase() != new.to_lowercase() {
            return false;
        }
    }
    let Ok(entries) = std::fs::read_dir(parent) else {
        return false;
    };
    let mut found = false;
    for entry in entries {
        let Ok(entry) = entry else { return false };
        let name = entry.file_name();
        if name == new {
            return false;
        }
        found |= name == old;
    }
    #[cfg(windows)]
    {
        found && rename_no_replace(from, to).is_ok()
    }
    #[cfg(unix)]
    {
        use std::os::unix::fs::MetadataExt;
        let (Ok(a), Ok(b)) = (
            std::fs::symlink_metadata(from),
            std::fs::symlink_metadata(to),
        ) else {
            return false;
        };
        found && (a.dev(), a.ino()) == (b.dev(), b.ino()) && std::fs::rename(from, to).is_ok()
    }
    #[cfg(not(any(windows, unix)))]
    {
        false
    }
}

#[cfg(not(any(unix, target_os = "windows")))]
fn conflict_token(metadata: &std::fs::Metadata) -> String {
    use std::time::UNIX_EPOCH;
    let modified = metadata
        .modified()
        .ok()
        .and_then(|time| time.duration_since(UNIX_EPOCH).ok())
        .map_or(0, |duration| duration.as_nanos());
    format!("{}:{modified}", metadata.len())
}

fn move_conflict(metadata: &std::fs::Metadata, replaceable: bool) -> FsMoveResult {
    FsMoveResult::Conflict {
        replaceable,
        token: conflict_token(metadata),
    }
}

#[cfg(any(target_os = "macos", target_os = "linux"))]
fn c_path(path: &Path) -> io::Result<std::ffi::CString> {
    use std::os::unix::ffi::OsStrExt;
    std::ffi::CString::new(path.as_os_str().as_bytes())
        .map_err(|_| io::Error::new(io::ErrorKind::InvalidInput, "path contains a NUL byte"))
}

/// exFAT and many network drives cannot refuse an existing name themselves.
#[cfg(not(target_os = "windows"))]
fn rename_checked(from: &Path, to: &Path) -> io::Result<()> {
    if metadata_if_exists(to)?.is_some() {
        return Err(io::Error::new(
            io::ErrorKind::AlreadyExists,
            "destination already exists",
        ));
    }
    std::fs::rename(from, to)
}

#[cfg(target_os = "macos")]
pub(crate) fn rename_exclusive(from: &Path, to: &Path) -> io::Result<()> {
    let from_c = c_path(from)?;
    let to_c = c_path(to)?;
    let result = unsafe { libc::renamex_np(from_c.as_ptr(), to_c.as_ptr(), libc::RENAME_EXCL) };
    if result == 0 {
        Ok(())
    } else {
        Err(io::Error::last_os_error())
    }
}

#[cfg(target_os = "linux")]
pub(crate) fn rename_exclusive(from: &Path, to: &Path) -> io::Result<()> {
    let from_c = c_path(from)?;
    let to_c = c_path(to)?;
    let result = unsafe {
        libc::renameat2(
            libc::AT_FDCWD,
            from_c.as_ptr(),
            libc::AT_FDCWD,
            to_c.as_ptr(),
            libc::RENAME_NOREPLACE,
        )
    };
    if result == 0 {
        Ok(())
    } else {
        Err(io::Error::last_os_error())
    }
}

#[cfg(target_os = "windows")]
fn move_file_windows(from: &Path, to: &Path, replace: bool) -> io::Result<()> {
    use std::os::windows::ffi::OsStrExt;
    use windows_sys::Win32::Storage::FileSystem::{
        MoveFileExW, MOVEFILE_REPLACE_EXISTING, MOVEFILE_WRITE_THROUGH,
    };

    let from: Vec<u16> = from.as_os_str().encode_wide().chain(Some(0)).collect();
    let to: Vec<u16> = to.as_os_str().encode_wide().chain(Some(0)).collect();
    let flags = MOVEFILE_WRITE_THROUGH
        | if replace {
            MOVEFILE_REPLACE_EXISTING
        } else {
            0
        };
    let result = unsafe { MoveFileExW(from.as_ptr(), to.as_ptr(), flags) };
    if result != 0 {
        Ok(())
    } else {
        Err(io::Error::last_os_error())
    }
}

#[cfg(target_os = "windows")]
pub(crate) fn rename_exclusive(from: &Path, to: &Path) -> io::Result<()> {
    move_file_windows(from, to, false)
}

#[cfg(not(any(target_os = "macos", target_os = "linux", target_os = "windows")))]
pub(crate) fn rename_exclusive(_: &Path, _: &Path) -> io::Result<()> {
    Err(io::ErrorKind::Unsupported.into())
}

// Only ordinary file moves can fall back to a separate destination check.
// Restoring a worktree needs the filesystem to refuse a concurrent replacement.
pub(super) fn rename_no_replace(from: &Path, to: &Path) -> io::Result<()> {
    let result = rename_exclusive(from, to);
    #[cfg(not(target_os = "windows"))]
    if let Err(error) = &result {
        #[cfg(target_os = "macos")]
        let unsupported = error.raw_os_error() == Some(libc::ENOTSUP);
        #[cfg(target_os = "linux")]
        let unsupported = matches!(
            error.raw_os_error(),
            Some(libc::EINVAL | libc::ENOSYS | libc::EOPNOTSUPP)
        );
        #[cfg(not(any(target_os = "macos", target_os = "linux")))]
        let unsupported = error.kind() == io::ErrorKind::Unsupported;
        if unsupported {
            return rename_checked(from, to);
        }
    }
    result
}

#[cfg(unix)]
fn replace_file(from: &Path, to: &Path) -> io::Result<()> {
    std::fs::rename(from, to)
}

#[cfg(target_os = "windows")]
fn replace_file(from: &Path, to: &Path) -> io::Result<()> {
    move_file_windows(from, to, true)
}

#[cfg(not(any(unix, target_os = "windows")))]
fn replace_file(from: &Path, to: &Path) -> io::Result<()> {
    std::fs::rename(from, to)
}

fn remove_path(path: &Path) -> io::Result<()> {
    let metadata = std::fs::symlink_metadata(path)?;
    if metadata.is_dir() {
        std::fs::remove_dir_all(path)
    } else {
        std::fs::remove_file(path)
    }
}

/// Creates a new empty file. Fails if the file already exists.
#[tauri::command]
#[specta::specta]
pub async fn fs_create_file(
    index: State<'_, FileIndexState>,
    path: String,
    workspace: Option<WorkspaceEnv>,
) -> Result<(), String> {
    let index = index.inner().clone();
    blocking(move || {
        let workspace = WorkspaceEnv::from_option(workspace);
        let p = resolve_path(&path, &workspace);
        create_file(&p)?;
        note_changed(&index, &p);
        Ok(())
    })
    .await
}

pub(crate) fn create_file(p: &Path) -> Result<(), String> {
    std::fs::OpenOptions::new()
        .write(true)
        .create_new(true)
        .open(p)
        .map(|_| ())
        .map_err(|e| {
            if e.kind() == io::ErrorKind::AlreadyExists {
                return format!("already exists: {}", p.display());
            }
            log::debug!("fs_create_file({}) failed: {e}", p.display());
            e.to_string()
        })
}

/// Creates a new directory. Fails if the directory already exists.
/// Parents are created as needed — matches the common "new folder" UX
/// where typing "a/b/c" creates the full chain.
#[tauri::command]
#[specta::specta]
pub async fn fs_create_dir(
    index: State<'_, FileIndexState>,
    path: String,
    workspace: Option<WorkspaceEnv>,
) -> Result<(), String> {
    let index = index.inner().clone();
    blocking(move || {
        let workspace = WorkspaceEnv::from_option(workspace);
        let p = resolve_path(&path, &workspace);
        create_dir(&p)?;
        note_changed(&index, &p);
        Ok(())
    })
    .await
}

pub(crate) fn create_dir(p: &Path) -> Result<(), String> {
    if p.exists() {
        return Err(format!("already exists: {}", p.display()));
    }
    std::fs::create_dir_all(p).map_err(|e| {
        log::debug!("fs_create_dir({}) failed: {e}", p.display());
        e.to_string()
    })
}

/// Renames (or moves) a path. Refuses to overwrite an existing target.
#[tauri::command]
#[specta::specta]
pub async fn fs_rename(
    index: State<'_, FileIndexState>,
    from: String,
    to: String,
    workspace: Option<WorkspaceEnv>,
) -> Result<(), String> {
    let index = index.inner().clone();
    blocking(move || {
        let workspace = WorkspaceEnv::from_option(workspace);
        let from_p = resolve_path(&from, &workspace);
        let to_p = resolve_path(&to, &workspace);
        rename(&from_p, &to_p)?;
        note_changed(&index, &from_p);
        note_changed(&index, &to_p);
        Ok(())
    })
    .await
}

fn rename(from_p: &Path, to_p: &Path) -> Result<(), String> {
    if metadata_if_exists(from_p)
        .map_err(|error| error.to_string())?
        .is_none()
    {
        return Err(format!("not found: {}", from_p.display()));
    }
    if metadata_if_exists(to_p)
        .map_err(|error| error.to_string())?
        .is_some()
    {
        if try_case_rename(from_p, to_p) {
            return Ok(());
        }
        return Err(format!("already exists: {}", to_p.display()));
    }
    rename_no_replace(from_p, to_p).map_err(|e| {
        log::debug!(
            "fs_rename({} -> {}) failed: {e}",
            from_p.display(),
            to_p.display()
        );
        e.to_string()
    })
}

/// Moves a path without clobbering unless replacement was explicitly approved.
#[tauri::command]
#[specta::specta]
pub async fn fs_move(
    app: AppHandle,
    from: String,
    to: String,
    root: String,
    expected_conflict: Option<String>,
    workspace: Option<WorkspaceEnv>,
) -> Result<FsMoveResult, String> {
    blocking(move || {
        let workspace = WorkspaceEnv::from_option(workspace);
        let root = resolve_authorized_root(&root, &workspace, &app.state::<WorkspaceRegistry>())?;
        let moved = fs_move_impl(&from, &to, &root, expected_conflict.as_deref(), &workspace)?;
        if moved == FsMoveResult::Moved {
            let index = app.state::<FileIndexState>();
            note_changed(&index, &resolve_path(&from, &workspace));
            note_changed(&index, &resolve_path(&to, &workspace));
        }
        Ok(moved)
    })
    .await
}

pub(crate) fn fs_move_impl(
    from: &str,
    to: &str,
    root: &Path,
    expected_conflict: Option<&str>,
    workspace: &WorkspaceEnv,
) -> Result<FsMoveResult, String> {
    let from_p = resolve_path(from, workspace);
    let to_p = resolve_path(to, workspace);
    authorize_mutation_entry(&from_p, root)?;
    authorize_mutation_entry(&to_p, root)?;
    if from_p == to_p {
        return Ok(FsMoveResult::Moved);
    }
    let from_meta = metadata_if_exists(&from_p)
        .map_err(|error| error.to_string())?
        .ok_or_else(|| format!("not found: {}", from_p.display()))?;
    let to_meta = metadata_if_exists(&to_p).map_err(|error| error.to_string())?;

    if let Some(to_meta) = to_meta {
        let replaceable = !from_meta.is_dir() && !to_meta.is_dir();
        let token = conflict_token(&to_meta);
        if try_case_rename(&from_p, &to_p) {
            return Ok(FsMoveResult::Moved);
        }
        if !replaceable || expected_conflict != Some(token.as_str()) {
            return Ok(FsMoveResult::Conflict { replaceable, token });
        }
        replace_file(&from_p, &to_p).map_err(|error| {
            log::warn!(
                "fs_move replace({} -> {}) failed: {error}",
                from_p.display(),
                to_p.display()
            );
            error.to_string()
        })?;
        return Ok(FsMoveResult::Moved);
    }

    match rename_no_replace(&from_p, &to_p) {
        Ok(()) => Ok(FsMoveResult::Moved),
        Err(error) if is_conflict(&error) => {
            let to_meta = metadata_if_exists(&to_p)
                .map_err(|metadata_error| metadata_error.to_string())?
                .ok_or_else(|| "destination changed while moving".to_string())?;
            let replaceable = !from_meta.is_dir() && !to_meta.is_dir();
            Ok(move_conflict(&to_meta, replaceable))
        }
        Err(error) => {
            log::warn!(
                "fs_move({} -> {}) failed: {error}",
                from_p.display(),
                to_p.display()
            );
            Err(error.to_string())
        }
    }
}

/// Deletes a file or directory (recursively for dirs). Callers are
/// responsible for confirming destructive operations with the user.
#[tauri::command]
#[specta::specta]
pub async fn fs_delete(
    index: State<'_, FileIndexState>,
    path: String,
    workspace: Option<WorkspaceEnv>,
) -> Result<(), String> {
    let index = index.inner().clone();
    blocking(move || {
        let workspace = WorkspaceEnv::from_option(workspace);
        let p = resolve_path(&path, &workspace);
        delete_path(&p)?;
        note_changed(&index, &p);
        Ok(())
    })
    .await
}

fn delete_path(p: &Path) -> Result<(), String> {
    remove_path(p).map_err(|e| {
        log::warn!("fs_delete({}) failed: {e}", p.display());
        e.to_string()
    })
}

#[tauri::command]
#[specta::specta]
pub async fn fs_delete_batch(
    app: AppHandle,
    paths: Vec<String>,
    root: String,
    workspace: Option<WorkspaceEnv>,
) -> FsDeleteBatchResult {
    let count = paths.len();
    tauri::async_runtime::spawn_blocking(move || {
        let workspace = WorkspaceEnv::from_option(workspace);
        let Ok(root) =
            resolve_authorized_root(&root, &workspace, &app.state::<WorkspaceRegistry>())
        else {
            return FsDeleteBatchResult {
                deleted: Vec::new(),
                failed: paths.len(),
            };
        };
        let result = fs_delete_batch_impl(paths, &root, &workspace);
        let index = app.state::<FileIndexState>();
        for deleted in &result.deleted {
            note_changed(&index, &resolve_path(deleted, &workspace));
        }
        result
    })
    .await
    .unwrap_or(FsDeleteBatchResult {
        deleted: Vec::new(),
        failed: count,
    })
}

fn fs_delete_batch_impl(
    paths: Vec<String>,
    root: &Path,
    workspace: &WorkspaceEnv,
) -> FsDeleteBatchResult {
    let mut deleted = Vec::with_capacity(paths.len());
    let mut failed = 0;
    for path in paths {
        let resolved = resolve_path(&path, workspace);
        let result = authorize_mutation_entry(&resolved, root)
            .and_then(|()| remove_path(&resolved).map_err(|error| error.to_string()));
        match result {
            Ok(()) => deleted.push(path),
            Err(error) => {
                failed += 1;
                log::warn!("fs_delete_batch({}) failed: {error}", resolved.display());
            }
        }
    }
    FsDeleteBatchResult { deleted, failed }
}

#[cfg(test)]
#[path = "tests/mutate.rs"]
mod tests;
