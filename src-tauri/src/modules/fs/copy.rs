use super::{
    index::FileIndexState,
    mutate::{note_dir_changed, rename_no_replace},
    to_canon,
};
use crate::modules::workspace::{resolve_path, WorkspaceEnv, WorkspaceRegistry};
use serde::Serialize;
use std::ffi::{OsStr, OsString};
use std::io;
use std::path::{Path, PathBuf};
use tauri::Manager;

pub(crate) const MAX_COPY_SOURCES: usize = 1024;
const MAX_COPY_SUFFIX: usize = 10_000;
const MAX_COPY_DEPTH: usize = 128;

#[derive(Debug, Default, Serialize, specta::Type)]
pub struct CopyResult {
    pub created: Vec<String>,
    pub failed: Vec<CopyFailure>,
}

#[derive(Debug, Serialize, specta::Type)]
pub struct CopyFailure {
    pub source: String,
    pub message: String,
}

#[tauri::command]
#[specta::specta]
pub async fn fs_copy(
    app: tauri::AppHandle,
    sources: Vec<String>,
    dest_dir: String,
    root: String,
    workspace: Option<WorkspaceEnv>,
    rename_on_conflict: Option<bool>,
) -> Result<CopyResult, String> {
    tauri::async_runtime::spawn_blocking(move || {
        copy_batch(
            sources,
            &dest_dir,
            &root,
            &WorkspaceEnv::from_option(workspace),
            &app.state::<WorkspaceRegistry>(),
            &app.state::<FileIndexState>(),
            rename_on_conflict.unwrap_or(false),
        )
    })
    .await
    .map_err(|error| error.to_string())?
}

fn copy_destination(
    dest_dir: &str,
    root: &str,
    workspace: &WorkspaceEnv,
    registry: &WorkspaceRegistry,
) -> Result<PathBuf, String> {
    let root = resolve_path(root, workspace);
    let dest = resolve_path(dest_dir, workspace);
    if !root.is_absolute() || !dest.is_absolute() {
        return Err("copy destination and workspace root must be absolute".into());
    }
    let root = std::fs::canonicalize(root).map_err(|error| error.to_string())?;
    let dest = std::fs::canonicalize(dest).map_err(|error| error.to_string())?;
    if !registry.is_authorized(&root) || !dest.starts_with(&root) {
        return Err("copy destination is outside the authorized workspace".into());
    }
    if !dest.is_dir() {
        return Err("copy destination is not a directory".into());
    }
    Ok(dest)
}

fn copy_batch(
    sources: Vec<String>,
    dest_dir: &str,
    root: &str,
    workspace: &WorkspaceEnv,
    registry: &WorkspaceRegistry,
    index: &FileIndexState,
    rename_on_conflict: bool,
) -> Result<CopyResult, String> {
    let dest = copy_destination(dest_dir, root, workspace, registry)?;
    copy_to_directory(
        sources,
        dest_dir,
        &dest,
        workspace,
        None,
        index,
        rename_on_conflict,
    )
}

/// Copies into an already-authorized canonical destination while using the
/// caller's workspace spelling for the result paths.
/// Only Explorer supplies a verified canonical source root.
pub(crate) fn copy_to_directory(
    sources: Vec<String>,
    dest_dir: &str,
    dest: &Path,
    workspace: &WorkspaceEnv,
    source_root: Option<&Path>,
    index: &FileIndexState,
    rename_on_conflict: bool,
) -> Result<CopyResult, String> {
    if sources.len() > MAX_COPY_SOURCES {
        return Err(format!("copy at most {MAX_COPY_SOURCES} items at a time"));
    }
    let mut result = CopyResult::default();
    for source in sources {
        let path = Path::new(&source);
        let resolved = (source.starts_with('/') && !path.is_absolute())
            .then(|| resolve_path(&source, workspace));
        match copy_item(
            resolved.as_deref().unwrap_or(path),
            dest,
            source_root,
            rename_on_conflict,
        ) {
            Ok(name) => result
                .created
                .push(to_canon(Path::new(dest_dir).join(name))),
            Err(error) => result.failed.push(CopyFailure {
                source,
                message: error.to_string(),
            }),
        }
    }
    if !result.created.is_empty() {
        note_dir_changed(index, dest);
    }
    Ok(result)
}

fn copy_item(
    src: &Path,
    dest: &Path,
    source_root: Option<&Path>,
    rename_on_conflict: bool,
) -> io::Result<OsString> {
    if !src.is_absolute() {
        return Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            "copy source must be absolute",
        ));
    }
    let name = src.file_name().ok_or_else(|| {
        io::Error::new(io::ErrorKind::InvalidInput, "copy source has no filename")
    })?;
    let metadata = std::fs::symlink_metadata(src)?;
    if !rename_on_conflict && std::fs::symlink_metadata(dest.join(name)).is_ok() {
        return Err(io::Error::new(
            io::ErrorKind::AlreadyExists,
            "destination already exists",
        ));
    }
    let mut selected_dir = None;
    if !metadata.is_symlink() {
        let actual = std::fs::canonicalize(src)?;
        check_copy_source(&actual, None)?;
        if metadata.is_dir() && dest.starts_with(&actual) {
            return Err(io::Error::new(
                io::ErrorKind::InvalidInput,
                "cannot copy a folder into itself",
            ));
        }
        if metadata.is_dir() && source_root.is_some_and(|root| actual.starts_with(root)) {
            check_copy_source(src, None)?;
            selected_dir = Some(actual);
        }
    }

    // Publish only complete items; the same-filesystem rename is no-replace.
    let staging = tempfile::Builder::new()
        .prefix(".terax-copy-")
        .tempdir_in(dest)?;
    let staged = staging.path().join("item");
    copy_recursive(
        selected_dir.as_deref().unwrap_or(src),
        &staged,
        0,
        selected_dir.is_some(),
    )?;
    publish_copy(&staged, dest, name, metadata.is_dir(), rename_on_conflict)
}

fn publish_copy(
    staged: &Path,
    dest: &Path,
    name: &OsStr,
    is_dir: bool,
    rename_on_conflict: bool,
) -> io::Result<OsString> {
    for n in 0..=MAX_COPY_SUFFIX {
        let name = if n == 0 {
            name.to_os_string()
        } else {
            copy_name(name, n, is_dir)
        };
        let target = dest.join(&name);
        match rename_no_replace(staged, &target) {
            Ok(()) => return Ok(name),
            Err(error) => {
                // Windows can report AccessDenied for an existing directory.
                if std::fs::symlink_metadata(&target).is_err() {
                    return Err(error);
                }
                if !rename_on_conflict {
                    return Err(io::Error::new(
                        io::ErrorKind::AlreadyExists,
                        format!("already exists: {}", target.display()),
                    ));
                }
            }
        }
    }
    Err(io::Error::new(
        io::ErrorKind::AlreadyExists,
        "no free copy name",
    ))
}

fn check_copy_source(src: &Path, project_entry: Option<std::fs::FileType>) -> io::Result<()> {
    super::read_policy::check_read(src, project_entry)
        .map_err(|_| io::Error::new(io::ErrorKind::PermissionDenied, "copy source is protected"))
}

fn copy_recursive(src: &Path, dst: &Path, depth: usize, project: bool) -> io::Result<()> {
    if depth > MAX_COPY_DEPTH {
        return Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            "folder nesting exceeds the copy limit",
        ));
    }
    let metadata = std::fs::symlink_metadata(src)?;
    let kind = metadata.file_type();
    check_copy_source(src, (project && depth > 0).then_some(kind))?;
    if kind.is_symlink() {
        copy_symlink(src, dst)
    } else if kind.is_dir() {
        std::fs::create_dir(dst)?;
        for entry in std::fs::read_dir(src)? {
            let entry = entry?;
            copy_recursive(
                &entry.path(),
                &dst.join(entry.file_name()),
                depth + 1,
                project,
            )?;
        }
        Ok(())
    } else if kind.is_file() {
        copy_regular_file(src, dst)
    } else {
        Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            "only files, folders and symbolic links can be copied",
        ))
    }
}

fn copy_regular_file(src: &Path, dst: &Path) -> io::Result<()> {
    #[cfg(unix)]
    use std::os::unix::fs::OpenOptionsExt;
    #[cfg(windows)]
    use std::os::windows::fs::{MetadataExt, OpenOptionsExt};
    #[cfg(windows)]
    use windows_sys::Win32::Storage::FileSystem::{
        FILE_ATTRIBUTE_REPARSE_POINT, FILE_FLAG_OPEN_REPARSE_POINT,
    };

    // The entry can change between the directory scan and this open.
    let mut options = std::fs::OpenOptions::new();
    options.read(true);
    #[cfg(unix)]
    options.custom_flags(libc::O_NOFOLLOW | libc::O_NONBLOCK);
    #[cfg(windows)]
    options.custom_flags(FILE_FLAG_OPEN_REPARSE_POINT);
    let mut source = options.open(src)?;
    let metadata = source.metadata()?;
    #[cfg(windows)]
    if metadata.file_attributes() & FILE_ATTRIBUTE_REPARSE_POINT != 0 {
        return Err(io::ErrorKind::InvalidInput.into());
    }
    if !metadata.is_file() {
        return Err(io::ErrorKind::InvalidInput.into());
    }

    let mut target = std::fs::OpenOptions::new()
        .write(true)
        .create_new(true)
        .open(dst)?;
    io::copy(&mut source, &mut target)?;
    target.set_permissions(metadata.permissions())
}

#[cfg(unix)]
fn copy_symlink(src: &Path, dst: &Path) -> io::Result<()> {
    std::os::unix::fs::symlink(std::fs::read_link(src)?, dst)
}

#[cfg(windows)]
fn copy_symlink(src: &Path, dst: &Path) -> io::Result<()> {
    use std::os::windows::fs::{symlink_dir, symlink_file, FileTypeExt};
    let target = std::fs::read_link(src)?;
    if std::fs::symlink_metadata(src)?.file_type().is_symlink_dir() {
        symlink_dir(target, dst)
    } else {
        symlink_file(target, dst)
    }
}

#[cfg(not(any(unix, windows)))]
fn copy_symlink(_src: &Path, _dst: &Path) -> io::Result<()> {
    Err(io::Error::new(
        io::ErrorKind::Unsupported,
        "copying symbolic links is unsupported",
    ))
}

fn copy_name(name: &OsStr, n: usize, is_dir: bool) -> OsString {
    let path = Path::new(name);
    let (stem, ext) = match (is_dir, path.file_stem(), path.extension()) {
        (false, Some(stem), Some(ext)) => (stem, Some(ext)),
        _ => (name, None),
    };
    let mut out = stem.to_os_string();
    out.push(if n == 1 {
        " copy".to_string()
    } else {
        format!(" copy {n}")
    });
    if let Some(ext) = ext {
        out.push(".");
        out.push(ext);
    }
    out
}

#[cfg(test)]
#[path = "tests/copy.rs"]
mod tests;
