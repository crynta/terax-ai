use std::path::Path;
use std::sync::Mutex;
use std::time::UNIX_EPOCH;
use std::{
    fs,
    io::{self, Read, Write},
};

use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use tauri::{Emitter, Manager};
use tempfile::NamedTempFile;

use super::blocking;
use super::index::FileIndexState;
use super::mutate::{note_changed, resolve_authorized_root};
use super::read_policy::readable;
use crate::modules::workspace::{resolve_path, WorkspaceEnv, WorkspaceRegistry};

const MAX_READ_BYTES: u64 = 10 * 1024 * 1024; // 10 MB
/// Ceiling for explicit "open anyway"; mirrored as FORCE_READ_LIMIT in useDocument.ts.
const FORCE_MAX_READ_BYTES: u64 = 50 * 1024 * 1024;
const BINARY_SNIFF_BYTES: usize = 8 * 1024;

#[derive(Serialize, specta::Type)]
#[serde(tag = "kind", rename_all = "lowercase")]
pub enum ReadResult {
    Text {
        content: String,
        size: u64,
        mtime: u64,
    },
    Binary {
        size: u64,
    },
    /// File exceeds MAX_READ_BYTES. UI decides whether to offer "open anyway".
    TooLarge {
        size: u64,
        limit: u64,
    },
}

#[derive(Serialize, specta::Type)]
#[serde(rename_all = "lowercase")]
pub enum StatKind {
    File,
    Dir,
    Symlink,
}

#[derive(Serialize, specta::Type)]
pub struct FileStat {
    pub size: u64,
    pub mtime: u64,
    pub kind: StatKind,
}

fn mtime_millis(meta: &fs::Metadata) -> u64 {
    meta.modified()
        .ok()
        .and_then(|t| t.duration_since(UNIX_EPOCH).ok())
        .map(|d| d.as_millis() as u64)
        .unwrap_or(0)
}

#[tauri::command]
#[specta::specta]
pub async fn fs_read_file(
    path: String,
    workspace: Option<WorkspaceEnv>,
    force: Option<bool>,
) -> Result<ReadResult, String> {
    blocking(move || {
        let workspace = WorkspaceEnv::from_option(workspace);
        read_file_sync(&resolve_path(&path, &workspace), force.unwrap_or(false))
    })
    .await
}

fn read_file_sync(p: &Path, force: bool) -> Result<ReadResult, String> {
    let before = std::fs::metadata(p).map_err(|e| {
        log::debug!("fs_read_file stat({}) failed: {e}", p.display());
        e.to_string()
    })?;
    let (file, meta) = open_regular(p, before).map_err(|error| error.to_string())?;

    let size = meta.len();
    let limit = if force {
        FORCE_MAX_READ_BYTES
    } else {
        MAX_READ_BYTES
    };
    if size > limit {
        return Ok(ReadResult::TooLarge { size, limit });
    }

    let bytes = read_bounded(file, limit).map_err(|e| {
        log::debug!("fs_read_file read({}) failed: {e}", p.display());
        e.to_string()
    })?;
    let size = bytes.len() as u64;
    if size > limit {
        return Ok(ReadResult::TooLarge { size, limit });
    }

    // Null-byte sniff on the first chunk. Not perfect (misses UTF-16 BOM
    // cases) but catches the common "this is a PNG" mistake cheaply.
    let sniff_len = bytes.len().min(BINARY_SNIFF_BYTES);
    if bytes[..sniff_len].contains(&0) {
        return Ok(ReadResult::Binary { size });
    }

    match String::from_utf8(bytes) {
        Ok(content) => Ok(ReadResult::Text {
            content,
            size,
            mtime: mtime_millis(&meta),
        }),
        Err(_) => Ok(ReadResult::Binary { size }),
    }
}

fn open_regular(path: &Path, before: fs::Metadata) -> io::Result<(fs::File, fs::Metadata)> {
    if !before.is_file() {
        return Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            "only regular files can be opened in the editor",
        ));
    }
    let mut options = fs::OpenOptions::new();
    options.read(true);
    // A FIFO swapped in after the metadata check must not block open().
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        options.custom_flags(libc::O_NONBLOCK);
    }
    let file = options.open(path)?;
    let meta = file.metadata()?;
    if !meta.is_file() {
        return Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            "only regular files can be opened in the editor",
        ));
    }

    Ok((file, meta))
}

fn read_bounded(reader: impl Read, limit: u64) -> std::io::Result<Vec<u8>> {
    let mut bytes = Vec::new();
    reader.take(limit + 1).read_to_end(&mut bytes)?;
    Ok(bytes)
}

#[derive(Serialize, Clone)]
struct FileWrittenEvent {
    path: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    source: Option<String>,
}

// Existing React editor and AI writers share the commit boundary with the
// Solid editor. Stage and sync the temporary file before taking the lock.
static FILE_WRITE_COMMIT: Mutex<()> = Mutex::new(());

fn stage_write(target: &Path, content: &[u8]) -> io::Result<NamedTempFile> {
    let parent = target
        .parent()
        .ok_or_else(|| io::Error::new(io::ErrorKind::InvalidInput, "path has no parent"))?;
    let mut tmp = NamedTempFile::new_in(parent)?;
    tmp.as_file_mut().write_all(content)?;
    tmp.as_file_mut().sync_all()?;
    Ok(tmp)
}

/// Atomic write via O_EXCL tempfile in the target's parent, then rename.
pub(crate) fn write_atomic(target: &Path, content: &[u8]) -> io::Result<()> {
    stage_write(target, content)?
        .persist(target)
        .map_err(|e| e.error)?;
    Ok(())
}

fn publish_write(
    tmp: NamedTempFile,
    target: &Path,
    original: Option<fs::Metadata>,
) -> io::Result<(u64, bool)> {
    let written = tmp.persist(target).map_err(|error| error.error)?;
    if let Some(original) = &original {
        let _ = written.set_permissions(original.permissions());
    }
    let mtime = written
        .metadata()
        .map(|meta| mtime_millis(&meta))
        .unwrap_or(0);
    Ok((mtime, original.is_none()))
}

/// Returns the new mtime without a follow-up stat.
#[tauri::command]
#[specta::specta]
pub async fn fs_write_file(
    path: String,
    content: String,
    workspace: Option<WorkspaceEnv>,
    source: Option<String>,
    app: tauri::AppHandle,
    index: tauri::State<'_, FileIndexState>,
) -> Result<u64, String> {
    let index = index.inner().clone();
    let (path, mtime) = blocking(move || {
        let workspace = WorkspaceEnv::from_option(workspace);
        let target = resolve_path(&path, &workspace);
        let write = || {
            let tmp = stage_write(&target, content.as_bytes())?;
            let _commit = FILE_WRITE_COMMIT
                .lock()
                .unwrap_or_else(|error| error.into_inner());
            publish_write(tmp, &target, fs::metadata(&target).ok())
        };
        let (mtime, created) = write().map_err(|error| {
            log::warn!("fs_write_file({}) failed: {error}", target.display());
            error.to_string()
        })?;
        if created {
            note_changed(&index, &target);
        }
        Ok((path, mtime))
    })
    .await?;
    let _ = app.emit("fs:file-written", FileWrittenEvent { path, source });

    Ok(mtime)
}

#[derive(Deserialize, Serialize, specta::Type)]
pub struct EditorFileVersion {
    hash: String,
    size: u64,
}

#[derive(Serialize, specta::Type)]
pub struct EditorFileRead {
    file: ReadResult,
    version: Option<EditorFileVersion>,
}

#[derive(Serialize, specta::Type)]
#[serde(tag = "kind", rename_all = "camelCase")]
pub enum EditorSaveResult {
    Saved {
        version: EditorFileVersion,
        mtime: u64,
    },
    Changed,
    Unavailable,
}

fn content_version(content: &[u8]) -> EditorFileVersion {
    EditorFileVersion {
        hash: format!("{:x}", Sha256::digest(content)),
        size: content.len() as u64,
    }
}

#[tauri::command]
#[specta::specta]
pub async fn fs_read_editor_file(
    path: String,
    workspace: Option<WorkspaceEnv>,
    force: bool,
) -> Result<EditorFileRead, String> {
    blocking(move || {
        let target = resolve_path(&path, &WorkspaceEnv::from_option(workspace));
        let file = read_file_sync(&target, force)?;
        let version = match &file {
            ReadResult::Text { content, .. } => Some(content_version(content.as_bytes())),
            _ => None,
        };
        Ok(EditorFileRead { file, version })
    })
    .await
}

fn version_matches(file: fs::File, expected: &EditorFileVersion) -> io::Result<bool> {
    // Bound the read even if the file grows after checking its metadata.
    let mut file = file.take(expected.size.saturating_add(1));
    let mut digest = Sha256::new();
    let read = io::copy(&mut file, &mut digest)?;
    Ok(read == expected.size && format!("{:x}", digest.finalize()) == expected.hash)
}

fn same_snapshot(left: &fs::Metadata, right: &fs::Metadata) -> bool {
    if !right.is_file()
        || left.len() != right.len()
        || left.modified().ok() != right.modified().ok()
    {
        return false;
    }
    #[cfg(unix)]
    {
        use std::os::unix::fs::MetadataExt;
        left.dev() == right.dev()
            && left.ino() == right.ino()
            && left.ctime() == right.ctime()
            && left.ctime_nsec() == right.ctime_nsec()
    }
    #[cfg(not(unix))]
    {
        left.created().ok() == right.created().ok()
    }
}

fn save_editor_file(
    target: &Path,
    content: &[u8],
    expected: Option<&EditorFileVersion>,
) -> io::Result<(EditorSaveResult, bool)> {
    let version = content_version(content);
    let tmp = stage_write(target, content)?;
    let _commit = FILE_WRITE_COMMIT
        .lock()
        .unwrap_or_else(|error| error.into_inner());
    let original = if let Some(expected) = expected {
        let (file, meta) =
            match fs::metadata(target).and_then(|before| open_regular(target, before)) {
                Ok(file) => file,
                Err(error) if error.kind() == io::ErrorKind::InvalidInput => {
                    return Ok((EditorSaveResult::Changed, false));
                }
                Err(_) => return Ok((EditorSaveResult::Unavailable, false)),
            };
        if meta.len() != expected.size {
            return Ok((EditorSaveResult::Changed, false));
        }
        match version_matches(file, expected) {
            Ok(true) => {}
            Ok(false) => return Ok((EditorSaveResult::Changed, false)),
            Err(_) => return Ok((EditorSaveResult::Unavailable, false)),
        }
        let Ok(current) = fs::metadata(target) else {
            return Ok((EditorSaveResult::Unavailable, false));
        };
        if !same_snapshot(&meta, &current) {
            return Ok((EditorSaveResult::Changed, false));
        }
        Some(current)
    } else {
        fs::metadata(target).ok()
    };
    let (mtime, created) = publish_write(tmp, target, original)?;
    Ok((EditorSaveResult::Saved { version, mtime }, created))
}

#[tauri::command]
#[specta::specta]
pub async fn fs_save_editor_file(
    path: String,
    content: String,
    expected: Option<EditorFileVersion>,
    workspace: Option<WorkspaceEnv>,
    app: tauri::AppHandle,
) -> Result<EditorSaveResult, String> {
    let handle = app.clone();
    let (path, result) = blocking(move || {
        let target = resolve_path(&path, &WorkspaceEnv::from_option(workspace));
        let (result, created) = save_editor_file(&target, content.as_bytes(), expected.as_ref())
            .map_err(|error| error.to_string())?;
        if created {
            note_changed(&handle.state::<FileIndexState>(), &target);
        }
        Ok((path, result))
    })
    .await?;
    if matches!(&result, EditorSaveResult::Saved { .. }) {
        let _ = app.emit(
            "fs:file-written",
            FileWrittenEvent {
                path,
                source: Some("editor".to_owned()),
            },
        );
    }
    Ok(result)
}

#[tauri::command]
#[specta::specta]
pub async fn fs_save_file_as(
    path: String,
    root: String,
    content: String,
    workspace: Option<WorkspaceEnv>,
    app: tauri::AppHandle,
) -> Result<(), String> {
    blocking(move || {
        let workspace = WorkspaceEnv::from_option(workspace);
        let registry = app.state::<WorkspaceRegistry>();
        let root = resolve_authorized_root(&root, &workspace, &registry)?;
        let target = resolve_path(&path, &workspace);
        let target = write_new_file(&target, &root, content.as_bytes())?;
        note_changed(&app.state::<FileIndexState>(), &target);
        Ok(())
    })
    .await
}

fn write_new_file(
    target: &Path,
    root: &Path,
    content: &[u8],
) -> Result<std::path::PathBuf, String> {
    readable(target)?;
    let name = target.file_name().ok_or("invalid filename")?;
    let parent = target.parent().ok_or("path has no parent")?;
    if !target.is_absolute() {
        return Err("save destination must be absolute".into());
    }
    #[cfg(windows)]
    if name.to_string_lossy().contains(':') {
        return Err("invalid filename".into());
    }
    let parent = fs::canonicalize(parent).map_err(|error| error.to_string())?;
    if !parent.starts_with(root) {
        return Err("save destination is outside the authorized workspace".into());
    }
    let target = parent.join(name);
    readable(&target)?;
    let mut tmp = NamedTempFile::new_in(parent).map_err(|error| error.to_string())?;
    tmp.as_file_mut()
        .write_all(content)
        .map_err(|error| error.to_string())?;
    tmp.as_file_mut()
        .sync_all()
        .map_err(|error| error.to_string())?;
    tmp.persist_noclobber(&target)
        .map_err(|error| error.error.to_string())?;
    Ok(target)
}

#[tauri::command]
#[specta::specta]
pub async fn fs_canonicalize(
    path: String,
    workspace: Option<WorkspaceEnv>,
    local_only: Option<bool>,
) -> Result<String, String> {
    validate_link_path(&path, local_only)?;
    blocking(move || {
        let workspace = WorkspaceEnv::from_option(workspace);
        #[cfg(windows)]
        if local_only == Some(true) {
            let canon =
                super::local_file::canonicalize(&super::local_file::open(&path, &workspace)?)?;
            return match &workspace {
                WorkspaceEnv::Wsl { distro } => canonical_wsl_path(&canon, distro),
                WorkspaceEnv::Local => Ok(canon),
            };
        }
        let p = resolve_path(&path, &workspace);
        let canon = std::fs::canonicalize(&p).map_err(|e| e.to_string())?;
        let canon = super::to_canon(&canon);
        #[cfg(windows)]
        if let WorkspaceEnv::Wsl { distro } = &workspace {
            return canonical_wsl_path(&canon, distro);
        }
        Ok(canon)
    })
    .await
}

#[tauri::command]
#[specta::specta]
pub async fn fs_stat(
    path: String,
    workspace: Option<WorkspaceEnv>,
    local_only: Option<bool>,
) -> Result<FileStat, String> {
    validate_link_path(&path, local_only)?;
    blocking(move || {
        #[cfg(windows)]
        if local_only == Some(true) {
            let file = super::local_file::open(&path, &WorkspaceEnv::from_option(workspace))?;
            let meta = file.metadata().map_err(|e| e.to_string())?;
            if !meta.is_file() && !meta.is_dir() {
                return Err("only regular files and directories can be opened".into());
            }
            return Ok(FileStat {
                size: meta.len(),
                mtime: mtime_millis(&meta),
                kind: if meta.is_dir() {
                    StatKind::Dir
                } else {
                    StatKind::File
                },
            });
        }
        stat_path(path, workspace)
    })
    .await
}

#[cfg(any(windows, test))]
fn canonical_wsl_path(path: &str, distro: &str) -> Result<String, String> {
    for host in ["wsl.localhost", "wsl$"] {
        let prefix = format!("//{host}/{distro}");
        if path
            .get(..prefix.len())
            .is_some_and(|p| p.eq_ignore_ascii_case(&prefix))
        {
            let tail = &path[prefix.len()..];
            if tail.is_empty() {
                return Ok("/".into());
            }
            if tail.starts_with('/') {
                return Ok(tail.into());
            }
        }
    }
    let bytes = path.as_bytes();
    if bytes.len() >= 3 && bytes[0].is_ascii_alphabetic() && &bytes[1..3] == b":/" {
        return Ok(format!(
            "/mnt/{}/{}",
            (bytes[0] as char).to_ascii_lowercase(),
            &path[3..]
        ));
    }
    Err("canonical path is outside the workspace's WSL namespace".into())
}

fn validate_link_path(path: &str, local_only: Option<bool>) -> Result<(), String> {
    if local_only == Some(true)
        && path
            .as_bytes()
            .get(..2)
            .is_some_and(|prefix| prefix.iter().all(|byte| matches!(byte, b'/' | b'\\')))
    {
        return Err("network and device paths are not local file links".into());
    }
    Ok(())
}

fn stat_path(path: String, workspace: Option<WorkspaceEnv>) -> Result<FileStat, String> {
    let workspace = WorkspaceEnv::from_option(workspace);
    let p = resolve_path(&path, &workspace);
    let meta = std::fs::metadata(&p).map_err(|e| e.to_string())?;
    if !meta.is_file() && !meta.is_dir() {
        return Err("only regular files and directories can be opened".into());
    }
    // fs::metadata follows symlinks, so the link check needs symlink_metadata.
    let kind = if std::fs::symlink_metadata(&p)
        .map(|m| m.file_type().is_symlink())
        .unwrap_or(false)
    {
        StatKind::Symlink
    } else if meta.is_dir() {
        StatKind::Dir
    } else {
        StatKind::File
    };
    Ok(FileStat {
        size: meta.len(),
        mtime: mtime_millis(&meta),
        kind,
    })
}

#[cfg(test)]
#[path = "tests/editor_save.rs"]
mod editor_save_tests;

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn file_reads_stop_at_one_byte_over_the_limit() {
        // Even a source whose metadata understated its size cannot grow the
        // read past the sentinel byte used to report TooLarge.
        let bytes = read_bounded(std::io::repeat(b'x').take(1000), 32).unwrap();
        assert_eq!(bytes.len(), 33);
    }

    #[cfg(unix)]
    #[tokio::test]
    async fn devices_and_fifos_never_reach_editor_reads() {
        let dir = tempfile::tempdir().unwrap();
        let fifo = dir.path().join("pipe");
        let name = std::ffi::CString::new(fifo.as_os_str().as_encoded_bytes()).unwrap();
        assert_eq!(unsafe { libc::mkfifo(name.as_ptr(), 0o600) }, 0);
        let linked_device = dir.path().join("zero-link");
        std::os::unix::fs::symlink("/dev/zero", &linked_device).unwrap();
        for path in [
            Path::new("/dev/zero"),
            Path::new("/dev/null"),
            &fifo,
            &linked_device,
        ] {
            assert!(read_file_sync(path, false)
                .err()
                .unwrap()
                .contains("regular"));
            assert!(read_file_sync(path, true)
                .err()
                .unwrap()
                .contains("regular"));
            assert!(fs_stat(path.to_string_lossy().into_owned(), None, None)
                .await
                .err()
                .unwrap()
                .contains("regular"));
        }
    }

    #[test]
    fn canonical_wsl_paths_keep_the_distro_namespace() {
        assert_eq!(
            canonical_wsl_path("//wsl.localhost/Ubuntu/home/me/target", "Ubuntu").unwrap(),
            "/home/me/target"
        );
        assert_eq!(
            canonical_wsl_path("//wsl$/Ubuntu/home/Target", "Ubuntu").unwrap(),
            "/home/Target"
        );
        assert_eq!(
            canonical_wsl_path("C:/work/target", "Ubuntu").unwrap(),
            "/mnt/c/work/target"
        );
        assert_eq!(
            canonical_wsl_path("//wsl.localhost/Ubuntu", "Ubuntu").unwrap(),
            "/"
        );
        assert!(canonical_wsl_path("//wsl.localhost/Ubuntu-other/file", "Ubuntu").is_err());
        assert!(canonical_wsl_path("//remote/share/file", "Ubuntu").is_err());
    }

    #[cfg(windows)]
    #[tokio::test]
    async fn local_file_links_reject_leaf_and_parent_reparse_points() {
        let dir = tempfile::tempdir().unwrap();
        let target = dir.path().join("target");
        std::fs::create_dir(&target).unwrap();
        std::fs::write(target.join("file"), "safe").unwrap();
        let local = dir.path().join("local-link");
        std::os::windows::fs::symlink_dir(&target, &local).unwrap();
        let remote = dir.path().join("remote-link");
        std::os::windows::fs::symlink_dir(r"\\terax-unreachable.invalid\share", &remote).unwrap();
        for path in [&local, &local.join("file"), &remote, &remote.join("file")] {
            let path = super::super::to_canon(path);
            assert!(fs_stat(path.clone(), None, Some(true))
                .await
                .err()
                .unwrap()
                .contains("reparse"));
            assert!(fs_canonicalize(path, None, Some(true))
                .await
                .err()
                .unwrap()
                .contains("reparse"));
        }
        let plain = super::super::to_canon(target.join("file"));
        assert_eq!(
            fs_stat(plain.clone(), None, Some(true)).await.unwrap().size,
            4
        );
        assert_eq!(
            fs_canonicalize(plain.clone(), None, Some(true))
                .await
                .unwrap(),
            super::super::to_canon(std::fs::canonicalize(&plain).unwrap())
        );
    }

    #[tokio::test]
    async fn local_file_links_reject_network_paths_before_filesystem_access() {
        for path in [
            r"\\server\share\file",
            "//server/share/file",
            r"/\server/share/file",
            r"\/server\share\file",
            r"\\?\C:\file",
            r"\\.\pipe\name",
            r"/\?\UNC\server\share",
            r"\/.\pipe\name",
        ] {
            let expected = "network and device paths are not local file links";
            assert_eq!(
                fs_stat(path.into(), None, Some(true)).await.err().unwrap(),
                expected
            );
            assert_eq!(
                fs_canonicalize(path.into(), None, Some(true))
                    .await
                    .unwrap_err(),
                expected
            );
            assert!(validate_link_path(path, None).is_ok());
        }
    }

    #[cfg(unix)]
    #[tokio::test]
    async fn link_parent_segments_resolve_after_symlinks() {
        let dir = tempfile::tempdir().unwrap();
        let workspace = dir.path().join("workspace");
        let external = dir.path().join("external");
        std::fs::create_dir_all(&workspace).unwrap();
        std::fs::create_dir_all(external.join("build")).unwrap();
        std::fs::write(external.join("main.ts"), "outside").unwrap();
        std::fs::write(workspace.join("main.ts"), "inside").unwrap();
        std::os::unix::fs::symlink(external.join("build"), workspace.join("build")).unwrap();
        let path = workspace
            .join("build/../main.ts")
            .to_string_lossy()
            .into_owned();
        assert_eq!(
            fs_stat(path.clone(), None, Some(true)).await.unwrap().size,
            7
        );
        assert_eq!(
            fs_canonicalize(path, None, Some(true)).await.unwrap(),
            super::super::to_canon(std::fs::canonicalize(external.join("main.ts")).unwrap())
        );
    }

    #[test]
    fn read_file_classifies_utf8_as_text() {
        let dir = tempfile::tempdir().unwrap();
        let f = dir.path().join("a.txt");
        std::fs::write(&f, b"hello world").unwrap();
        match read_file_sync(&f, false).unwrap() {
            ReadResult::Text {
                content,
                size,
                mtime,
            } => {
                assert_eq!(content, "hello world");
                assert_eq!(size, 11);
                assert!(mtime > 0);
            }
            _ => panic!("expected text"),
        }
    }

    #[test]
    fn read_file_detects_binary_via_null_byte() {
        let dir = tempfile::tempdir().unwrap();
        let f = dir.path().join("a.bin");
        std::fs::write(&f, b"PNG\0\x89image").unwrap();
        assert!(matches!(
            read_file_sync(&f, false).unwrap(),
            ReadResult::Binary { .. }
        ));
    }

    #[test]
    fn read_file_detects_binary_via_invalid_utf8() {
        let dir = tempfile::tempdir().unwrap();
        let f = dir.path().join("a.bin");
        // Invalid UTF-8 with no null byte: must still classify as binary.
        std::fs::write(&f, [0xff, 0xfe, 0xfd, 0xfc]).unwrap();
        assert!(matches!(
            read_file_sync(&f, false).unwrap(),
            ReadResult::Binary { .. }
        ));
    }

    #[test]
    fn force_lifts_the_default_size_limit() {
        let dir = tempfile::tempdir().unwrap();
        let f = dir.path().join("big.txt");
        std::fs::write(&f, vec![b'a'; (MAX_READ_BYTES + 1) as usize]).unwrap();
        assert!(matches!(
            read_file_sync(&f, false).unwrap(),
            ReadResult::TooLarge { .. }
        ));
        assert!(matches!(
            read_file_sync(&f, true).unwrap(),
            ReadResult::Text { .. }
        ));
    }

    #[test]
    fn overwrites_existing_target() {
        let dir = tempfile::tempdir().unwrap();
        let target = dir.path().join("note.txt");
        std::fs::write(&target, b"old").unwrap();
        write_atomic(&target, b"new").unwrap();
        assert_eq!(std::fs::read(&target).unwrap(), b"new");
    }

    #[cfg(unix)]
    #[test]
    fn does_not_follow_legacy_staging_symlink() {
        use std::os::unix::fs::symlink;
        let dir = tempfile::tempdir().unwrap();
        let outside = dir.path().join("outside.txt");
        std::fs::write(&outside, b"untouched").unwrap();

        let target = dir.path().join("note.txt");
        // Pre-stage a symlink at the legacy deterministic staging path.
        let legacy = dir.path().join(".note.txt.terax.tmp");
        symlink(&outside, &legacy).unwrap();

        write_atomic(&target, b"payload").unwrap();

        assert_eq!(std::fs::read(&target).unwrap(), b"payload");
        // The pre-staged symlink target must not have been written through.
        assert_eq!(std::fs::read(&outside).unwrap(), b"untouched");
    }
}
