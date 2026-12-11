//! Conversation message files, one atomically replaced file per session.
//!
//! Messages cross the IPC boundary as raw UTF-8 JSON bytes and are written
//! verbatim: nothing here builds a JSON document tree, so a save costs one
//! streaming validation pass plus the write. Every save flushes the new file's
//! data to the drive before the rename that publishes it (a plain `fsync`, the
//! cheap flush), so a power cut can leave the old file or the new one but never
//! an empty or truncated replacement. The turn-end, switch, migration and close
//! saves ask for `durable`, which upgrades that to a full flush (`F_FULLFSYNC`
//! on Apple) and also syncs the directory so the rename itself survives.
//!
//! Each replace keeps the version it replaces as `session-<id>.json.bak`. A
//! load that finds the main file missing or unreadable falls back to it before
//! giving a conversation up, so one bad write costs at most the last few
//! seconds of a stream instead of the whole conversation.

use std::fs;
use std::io::{Read, Seek, SeekFrom, Write};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::{Duration, SystemTime};

use serde::Deserialize;
use serde_json::{Map, Value};
use tauri::ipc::{Request, Response};
use tauri::{Manager, State};

use super::{ai::RuntimeState, ipc_body};

mod native;
pub use native::*;

/// A conversation larger than this is refused rather than held in memory.
const MAX_CONVERSATION_BYTES: usize = 128 * 1024 * 1024;
const MAX_VERSIONED_BYTES: usize = MAX_CONVERSATION_BYTES + 32;
const MAX_OPTIONS_BYTES: usize = 1024;
const LEGACY_BACKUP: &str = "terax-ai-sessions.before-message-files.json";
const LEGACY_STORE: &str = "terax-ai-sessions.json";
const LEGACY_KEY_PREFIX: &str = "messages:";

#[derive(Default)]
pub struct SessionFilesState {
    gate: Arc<tokio::sync::Mutex<()>>,
}

pub(crate) fn valid_id(id: &str) -> bool {
    !id.is_empty()
        && id.len() <= 128
        && id
            .bytes()
            .all(|c| c.is_ascii_alphanumeric() || c == b'-' || c == b'_')
}

fn message_path(root: &Path, id: &str) -> Result<PathBuf, String> {
    if !valid_id(id) {
        return Err("invalid conversation id".into());
    }
    Ok(root
        .join("conversations")
        .join(format!("session-{id}.json")))
}

fn quarantine_path(path: &Path) -> PathBuf {
    sibling(path, ".corrupt")
}

/// The previous version of a message file.
fn backup_path(path: &Path) -> PathBuf {
    sibling(path, ".bak")
}

fn sibling(path: &Path, suffix: &str) -> PathBuf {
    let mut name = path.file_name().unwrap_or_default().to_os_string();
    name.push(suffix);
    path.with_file_name(name)
}

/// Cheap structural check without building a document: the bytes must be one
/// complete, valid JSON array. `IgnoredAny` streams over the value and skips
/// allocating it, and `from_slice` also rejects invalid UTF-8 and trailing
/// data.
fn validate_conversation(bytes: &[u8]) -> Result<(), String> {
    if bytes.len() > MAX_CONVERSATION_BYTES {
        return Err(format!(
            "conversation exceeds {} MiB",
            MAX_CONVERSATION_BYTES / (1024 * 1024)
        ));
    }
    let first = bytes.iter().find(|b| !b.is_ascii_whitespace());
    let last = bytes.iter().rev().find(|b| !b.is_ascii_whitespace());
    if first != Some(&b'[') || last != Some(&b']') {
        return Err("conversation messages must be an array".into());
    }
    serde_json::from_slice::<serde::de::IgnoredAny>(bytes)
        .map(|_| ())
        .map_err(|e| format!("conversation is not valid JSON: {e}"))
}

enum Stored {
    Missing,
    Valid(Vec<u8>),
    Invalid(String),
}

fn read_stored(path: &Path) -> Result<Stored, String> {
    let file = match fs::File::open(path) {
        Ok(file) => file,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(Stored::Missing),
        Err(error) => return Err(error.to_string()),
    };
    let mut bytes = Vec::new();
    file.take(MAX_VERSIONED_BYTES as u64 + 1)
        .read_to_end(&mut bytes)
        .map_err(|e| e.to_string())?;
    if bytes.len() > MAX_VERSIONED_BYTES {
        return Err("conversation is too large to open".into());
    }
    Ok(match bytes.iter().find(|b| !b.is_ascii_whitespace()) {
        Some(b'{') => match terax_ai::history::validate_versioned(&bytes) {
            Ok(()) => Stored::Valid(bytes),
            Err(error @ terax_ai::history::DecodeError::Version(_)) => {
                return Err(error.to_string());
            }
            Err(error) => Stored::Invalid(error.to_string()),
        },
        _ => match validate_conversation(&bytes) {
            Ok(()) => Stored::Valid(bytes),
            Err(reason) => Stored::Invalid(reason),
        },
    })
}

/// Reads one conversation. A missing file is `None`. A file that does not
/// validate is moved aside (kept for recovery) and the previous version
/// (`.bak`) is tried before the conversation is given up; only when that is
/// unusable too is it reported as `corrupt:`, so a later save starts a fresh
/// file instead of failing forever, and one bad file never affects another
/// session. A conversation recovered from the previous version is written back
/// as the main file.
fn read_messages(root: &Path, id: &str) -> Result<Option<Vec<u8>>, String> {
    let path = message_path(root, id)?;
    let mut damage = None;
    match read_stored(&path)? {
        Stored::Valid(bytes) => return Ok(Some(bytes)),
        Stored::Missing => {}
        Stored::Invalid(reason) => {
            let moved = fs::rename(&path, quarantine_path(&path));
            log::warn!("conversation {id} is unreadable ({reason}); quarantined: {moved:?}");
            damage = Some(reason);
        }
    }
    let backup = backup_path(&path);
    match read_stored(&backup)? {
        Stored::Valid(bytes) => {
            log::warn!("conversation {id} restored from its previous version");
            let restored = atomic_write(
                &path,
                &bytes,
                Commit {
                    replace: false,
                    durable: true,
                    keep_previous: false,
                },
            );
            if let Err(error) = restored {
                log::warn!("conversation {id} could not be rewritten from its backup: {error}");
            }
            Ok(Some(bytes))
        }
        Stored::Missing => damage.map_or(Ok(None), |reason| Err(format!("corrupt: {reason}"))),
        Stored::Invalid(reason) => {
            let moved = fs::rename(&backup, quarantine_path(&backup));
            log::warn!("conversation {id} backup is unreadable ({reason}); quarantined: {moved:?}");
            Err(format!("corrupt: {}", damage.unwrap_or(reason)))
        }
    }
}

fn message_file_is_valid(root: &Path, id: &str) -> bool {
    message_path(root, id)
        .ok()
        .and_then(|path| read_stored(&path).ok())
        .is_some_and(|stored| matches!(stored, Stored::Valid(_)))
}

#[derive(Clone, Copy)]
struct Commit {
    /// Replace an existing file. Migration passes false so it never clobbers
    /// a newer file written after a failed run.
    replace: bool,
    /// Full flush (`F_FULLFSYNC` on Apple) and a directory sync.
    durable: bool,
    /// Keep the file being replaced as `.bak`.
    keep_previous: bool,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Flush {
    /// The file's data is on the drive before it is renamed into place.
    Routine,
    /// Also forces the drive's own write cache.
    Full,
}

fn flush_file(file: &fs::File, flush: Flush) -> std::io::Result<()> {
    match flush {
        Flush::Full => file.sync_all(),
        Flush::Routine => routine_sync(file),
    }
}

/// `fsync(2)` itself. Rust's `sync_data` and `sync_all` both issue
/// `F_FULLFSYNC` on Apple, which waits for the drive's cache and costs far more
/// than a save every few seconds should.
#[cfg(unix)]
fn routine_sync(file: &fs::File) -> std::io::Result<()> {
    use std::os::fd::AsRawFd;
    loop {
        // SAFETY: the descriptor is open for the duration of the call.
        if unsafe { libc::fsync(file.as_raw_fd()) } == 0 {
            return Ok(());
        }
        let error = std::io::Error::last_os_error();
        if error.kind() != std::io::ErrorKind::Interrupted {
            return Err(error);
        }
    }
}

#[cfg(not(unix))]
fn routine_sync(file: &fs::File) -> std::io::Result<()> {
    file.sync_data()
}

fn atomic_write(path: &Path, bytes: &[u8], commit: Commit) -> Result<(), String> {
    let parent = path.parent().ok_or("missing conversation directory")?;
    fs::create_dir_all(parent).map_err(|e| e.to_string())?;
    let mut temporary = tempfile::NamedTempFile::new_in(parent).map_err(|e| e.to_string())?;
    temporary.write_all(bytes).map_err(|e| e.to_string())?;
    commit_file(temporary, path, commit)
}

fn commit_file(
    temporary: tempfile::NamedTempFile,
    path: &Path,
    commit: Commit,
) -> Result<(), String> {
    commit_with(temporary, path, commit, flush_file)
}

fn commit_with(
    temporary: tempfile::NamedTempFile,
    path: &Path,
    commit: Commit,
    flush: impl Fn(&fs::File, Flush) -> std::io::Result<()>,
) -> Result<(), String> {
    let level = if commit.durable {
        Flush::Full
    } else {
        Flush::Routine
    };
    flush(temporary.as_file(), level).map_err(|e| e.to_string())?;
    if commit.replace {
        if commit.keep_previous {
            keep_previous(path);
        }
        temporary.persist(path).map_err(|e| e.error.to_string())?;
    } else if let Err(error) = temporary.persist_noclobber(path) {
        if error.error.kind() != std::io::ErrorKind::AlreadyExists {
            return Err(error.error.to_string());
        }
    }
    #[cfg(unix)]
    if commit.durable {
        fs::File::open(path.parent().ok_or("missing conversation directory")?)
            .and_then(|directory| directory.sync_all())
            .map_err(|e| e.to_string())?;
    }
    Ok(())
}

/// Moves the current main file to `.bak`, replacing the older backup. It is a
/// rename, not a copy, so it costs no data. A file that is not plausibly a
/// complete array (empty, torn) is left alone: it must not push a good backup
/// out. Failing to keep the previous version never fails the save.
fn keep_previous(path: &Path) {
    if !looks_complete(path) {
        return;
    }
    if let Err(error) = fs::rename(path, backup_path(path)) {
        log::warn!("could not keep the previous version of {path:?}: {error}");
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum FileEdges {
    UiMessages,
    Current,
    OtherObject,
    Unknown,
}

/// Check the edges of our own files before rotating the backup. Arbitrary
/// objects need validation, while the format we write has a canonical header.
fn file_edges(path: &Path) -> FileEdges {
    const EDGE: u64 = 64;
    let Ok(mut file) = fs::File::open(path) else {
        return FileEdges::Unknown;
    };
    let Ok(length) = file.metadata().map(|m| m.len()) else {
        return FileEdges::Unknown;
    };
    if length > MAX_VERSIONED_BYTES as u64 {
        return FileEdges::Unknown;
    }
    let count = length.min(EDGE) as usize;
    let mut head = [0; EDGE as usize];
    let mut tail = [0; EDGE as usize];
    let head = &mut head[..count];
    let tail = &mut tail[..count];
    let read = file
        .read_exact(head)
        .and_then(|_| file.seek(SeekFrom::Start(length - count as u64)))
        .and_then(|_| file.read_exact(tail));
    if read.is_err() {
        return FileEdges::Unknown;
    }
    let first = head.iter().find(|b| !b.is_ascii_whitespace());
    let last = tail.iter().rev().find(|b| !b.is_ascii_whitespace());
    match (first, last) {
        (Some(b'['), Some(b']')) => FileEdges::UiMessages,
        (Some(b'{'), Some(b'}'))
            if terax_ai::history::has_current_prefix(head) && tail.ends_with(b"]}") =>
        {
            FileEdges::Current
        }
        (Some(b'{'), Some(b'}')) => FileEdges::OtherObject,
        _ => FileEdges::Unknown,
    }
}

fn looks_complete(path: &Path) -> bool {
    match file_edges(path) {
        FileEdges::UiMessages | FileEdges::Current => true,
        FileEdges::OtherObject => matches!(read_stored(path), Ok(Stored::Valid(_))),
        FileEdges::Unknown => false,
    }
}

/// Keeps the pre-migration store next to the new files until the migration is
/// verified, so an interrupted run can still be recovered by hand.
fn ensure_backup(root: &Path) -> Result<(), String> {
    let backup = root.join(LEGACY_BACKUP);
    if backup.exists() {
        return Ok(());
    }
    let mut legacy = fs::File::open(root.join(LEGACY_STORE)).map_err(|e| e.to_string())?;
    let mut temporary = tempfile::NamedTempFile::new_in(root).map_err(|e| e.to_string())?;
    std::io::copy(&mut legacy, temporary.as_file_mut()).map_err(|e| e.to_string())?;
    commit_file(
        temporary,
        &backup,
        Commit {
            replace: false,
            durable: true,
            keep_previous: false,
        },
    )
}

#[derive(Deserialize, Default)]
#[serde(rename_all = "camelCase", default)]
struct SaveOptions {
    id: String,
    migrate: bool,
    durable: bool,
}

fn write_messages(
    root: &Path,
    id: &str,
    bytes: &[u8],
    migrate: bool,
    durable: bool,
) -> Result<(), String> {
    validate_conversation(bytes)?;
    let path = message_path(root, id)?;
    if migrate {
        ensure_backup(root)?;
        // A readable file already there is newer than the legacy record.
        if read_messages(root, id)?.is_some() {
            return Ok(());
        }
    }
    // Legacy clients send the original array over binary IPC. Keep a
    // converted file in the native format and fail closed on newer schemas.
    let versioned = match file_edges(&path) {
        FileEdges::Current => true,
        FileEdges::UiMessages => false,
        _ => match read_stored(&path)? {
            Stored::Valid(old) => old.iter().find(|b| !b.is_ascii_whitespace()) == Some(&b'{'),
            _ => false,
        },
    };
    let encoded;
    let bytes = if versioned {
        let (conversation, _) =
            terax_ai::history::Conversation::decode(bytes).map_err(|e| e.to_string())?;
        encoded = conversation.encode().map_err(|e| e.to_string())?;
        &encoded
    } else {
        bytes
    };
    atomic_write(
        &path,
        bytes,
        Commit {
            replace: !migrate,
            durable: durable || migrate,
            keep_previous: !migrate,
        },
    )
}

/// Drops a session from the pre-migration copy, if it still exists, so deleting
/// a conversation does not leave its text behind in the backup.
fn scrub_backup(root: &Path, id: &str) -> Result<(), String> {
    let backup = root.join(LEGACY_BACKUP);
    let bytes = match fs::read(&backup) {
        Ok(bytes) => bytes,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(()),
        Err(error) => return Err(error.to_string()),
    };
    let Ok(mut entries) = serde_json::from_slice::<Map<String, Value>>(&bytes) else {
        // An unreadable backup cannot be edited; it must not outlive the data.
        return fs::remove_file(&backup).map_err(|e| e.to_string());
    };
    if entries
        .remove(&format!("{LEGACY_KEY_PREFIX}{id}"))
        .is_none()
    {
        return Ok(());
    }
    if entries
        .keys()
        .all(|key| !key.starts_with(LEGACY_KEY_PREFIX))
    {
        return fs::remove_file(&backup).map_err(|e| e.to_string());
    }
    let rewritten = serde_json::to_vec(&entries).map_err(|e| e.to_string())?;
    atomic_write(
        &backup,
        &rewritten,
        Commit {
            replace: true,
            durable: false,
            keep_previous: false,
        },
    )
}

fn delete_messages(root: &Path, id: &str) -> Result<(), String> {
    let path = message_path(root, id)?;
    let backup = backup_path(&path);
    for target in [
        quarantine_path(&path),
        quarantine_path(&backup),
        sibling(&path, ".v1.bak"),
        backup,
        path,
    ] {
        match fs::remove_file(target) {
            Ok(()) => {}
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => {}
            Err(error) => return Err(error.to_string()),
        }
    }
    scrub_backup(root, id)
}

/// What a JSON value is, without building it: only the legacy store's
/// `messages:*` entries that are arrays ever became message files.
struct IsArray(bool);

impl<'de> Deserialize<'de> for IsArray {
    fn deserialize<D: serde::Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        use serde::de::{IgnoredAny, MapAccess, SeqAccess, Visitor};
        struct Probe;
        impl<'de> Visitor<'de> for Probe {
            type Value = IsArray;
            fn expecting(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
                f.write_str("any JSON value")
            }
            fn visit_seq<A: SeqAccess<'de>>(self, mut seq: A) -> Result<IsArray, A::Error> {
                while seq.next_element::<IgnoredAny>()?.is_some() {}
                Ok(IsArray(true))
            }
            fn visit_map<A: MapAccess<'de>>(self, mut map: A) -> Result<IsArray, A::Error> {
                while map.next_entry::<IgnoredAny, IgnoredAny>()?.is_some() {}
                Ok(IsArray(false))
            }
            fn visit_bool<E>(self, _: bool) -> Result<IsArray, E> {
                Ok(IsArray(false))
            }
            fn visit_i64<E>(self, _: i64) -> Result<IsArray, E> {
                Ok(IsArray(false))
            }
            fn visit_u64<E>(self, _: u64) -> Result<IsArray, E> {
                Ok(IsArray(false))
            }
            fn visit_f64<E>(self, _: f64) -> Result<IsArray, E> {
                Ok(IsArray(false))
            }
            fn visit_str<E>(self, _: &str) -> Result<IsArray, E> {
                Ok(IsArray(false))
            }
            fn visit_unit<E>(self) -> Result<IsArray, E> {
                Ok(IsArray(false))
            }
        }
        deserializer.deserialize_any(Probe)
    }
}

/// The conversations the pre-migration copy holds that migration turns into
/// files: valid ids whose stored value is an array. `None` when the copy
/// exists but cannot be read, so nothing can be verified against it.
fn legacy_conversation_ids(root: &Path) -> Result<Option<Vec<String>>, String> {
    let bytes = match fs::read(root.join(LEGACY_BACKUP)) {
        Ok(bytes) => bytes,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(Some(Vec::new())),
        Err(error) => return Err(error.to_string()),
    };
    let Ok(entries) = serde_json::from_slice::<std::collections::HashMap<String, IsArray>>(&bytes)
    else {
        return Ok(None);
    };
    Ok(Some(
        entries
            .into_iter()
            .filter(|(_, value)| value.0)
            .filter_map(|(key, _)| key.strip_prefix(LEGACY_KEY_PREFIX).map(str::to_string))
            .filter(|id| valid_id(id))
            .collect(),
    ))
}

/// Deletes the pre-migration copy once every conversation in it, and every id
/// the caller reports, reads back valid. The copy itself says what must have
/// migrated: a short or wrong list from the caller can add requirements but
/// never remove one. Returns whether it is gone; any doubt keeps it.
fn finish_migration(root: &Path, ids: &[String]) -> Result<bool, String> {
    if ids.is_empty() {
        return Err("no migrated conversations to verify".into());
    }
    let Some(mut required) = legacy_conversation_ids(root)? else {
        return Ok(false);
    };
    required.extend(ids.iter().cloned());
    if !required.iter().all(|id| message_file_is_valid(root, id)) {
        return Ok(false);
    }
    remove_backup(root)
}

fn remove_backup(root: &Path) -> Result<bool, String> {
    match fs::remove_file(root.join(LEGACY_BACKUP)) {
        Ok(()) => Ok(true),
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(true),
        Err(error) => Err(error.to_string()),
    }
}

/// Backups left by an earlier build, where nothing is waiting to migrate, are
/// removed once they are old enough.
fn prune_backup(root: &Path, max_age: Duration, now: SystemTime) -> Result<bool, String> {
    let modified = match fs::metadata(root.join(LEGACY_BACKUP)).and_then(|m| m.modified()) {
        Ok(modified) => modified,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(false),
        Err(error) => return Err(error.to_string()),
    };
    if now.duration_since(modified).unwrap_or_default() < max_age {
        return Ok(false);
    }
    remove_backup(root)
}

fn data_dir(app: &tauri::AppHandle) -> Result<PathBuf, String> {
    app.path().app_data_dir().map_err(|e| e.to_string())
}

#[tauri::command]
pub async fn ai_session_load(
    app: tauri::AppHandle,
    state: State<'_, SessionFilesState>,
    id: String,
) -> Result<Response, String> {
    let root = data_dir(&app)?;
    let guard = state.gate.clone().lock_owned().await;
    let bytes = tauri::async_runtime::spawn_blocking(move || {
        let _guard = guard;
        let bytes = read_messages(&root, &id)?;
        match bytes {
            Some(bytes) if bytes.iter().find(|b| !b.is_ascii_whitespace()) == Some(&b'{') => {
                let (conversation, _) =
                    terax_ai::history::Conversation::decode(&bytes).map_err(|e| e.to_string())?;
                serde_json::to_vec(&conversation.messages)
                    .map(Some)
                    .map_err(|e| e.to_string())
            }
            bytes => Ok(bytes),
        }
    })
    .await
    .map_err(|e| e.to_string())??;
    // An empty body means "no such conversation".
    Ok(Response::new(bytes.unwrap_or_default()))
}

/// Body: the conversation as raw JSON bytes. Header `x-terax-session`:
/// `{ "id", "migrate"?, "durable"? }`.
#[tauri::command]
pub async fn ai_session_save(
    app: tauri::AppHandle,
    state: State<'_, SessionFilesState>,
    request: Request<'_>,
) -> Result<(), String> {
    let options: SaveOptions = request
        .headers()
        .get("x-terax-session")
        .and_then(|value| value.to_str().ok())
        .filter(|value| value.len() <= MAX_OPTIONS_BYTES)
        .ok_or("missing or oversized conversation options")
        .and_then(|value| {
            serde_json::from_str(value).map_err(|_| "invalid conversation options")
        })?;
    let lease = app
        .state::<RuntimeState>()
        .reserve_legacy(&options.id, false)?;
    // The task outlives the borrowed IPC buffer; conversations are small
    // relative to the cost of keeping the borrow across a blocking write.
    let bytes = ipc_body::bytes_of(
        request.body(),
        MAX_CONVERSATION_BYTES,
        ipc_body::JSON_FALLBACK_MAX_BYTES,
    )?
    .into_owned();
    let root = data_dir(&app)?;
    let guard = state.gate.clone().lock_owned().await;
    tauri::async_runtime::spawn_blocking(move || {
        let _guard = guard;
        lease.check_write()?;
        let result = write_messages(&root, &options.id, &bytes, options.migrate, options.durable);
        drop(lease);
        result
    })
    .await
    .map_err(|e| e.to_string())?
}

#[tauri::command]
#[specta::specta]
pub async fn ai_session_delete(app: tauri::AppHandle, id: String) -> Result<(), String> {
    delete_conversation(&app, &id).await
}

/// Verifies the migrated conversations and removes the pre-migration copy.
#[tauri::command]
#[specta::specta]
pub async fn ai_session_finish_migration(
    app: tauri::AppHandle,
    state: State<'_, SessionFilesState>,
    ids: Vec<String>,
) -> Result<bool, String> {
    let root = data_dir(&app)?;
    let guard = state.gate.clone().lock_owned().await;
    tauri::async_runtime::spawn_blocking(move || {
        let _guard = guard;
        finish_migration(&root, &ids)
    })
    .await
    .map_err(|e| e.to_string())?
}

#[tauri::command]
#[specta::specta]
pub async fn ai_session_prune_backup(
    app: tauri::AppHandle,
    state: State<'_, SessionFilesState>,
    max_age_secs: u64,
) -> Result<bool, String> {
    let root = data_dir(&app)?;
    let guard = state.gate.clone().lock_owned().await;
    tauri::async_runtime::spawn_blocking(move || {
        let _guard = guard;
        prune_backup(&root, Duration::from_secs(max_age_secs), SystemTime::now())
    })
    .await
    .map_err(|e| e.to_string())?
}

#[cfg(test)]
#[path = "tests/ai_sessions.rs"]
mod tests;
