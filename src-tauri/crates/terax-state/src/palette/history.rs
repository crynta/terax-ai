use std::fs;
use std::io;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};

use indexmap::IndexMap;
use serde::{Deserialize, Serialize};
use serde_json::Value;
use sha2::{Digest, Sha256};
use specta::Type;
use tempfile::NamedTempFile;

const MAX_MRU: usize = 120;
const MAX_RECENT_FILES: usize = 12;
const MAX_RECENT_ROOTS: usize = 24;

#[derive(Debug, Default, Deserialize, Type)]
#[serde(rename_all = "camelCase")]
pub struct LegacyHistory {
    pub mru: Option<String>,
    pub recent_files: Option<String>,
    pub last_check: Option<String>,
}

#[derive(Clone, Debug, Default, Deserialize, Serialize)]
struct LegacyReceipt {
    mru: Option<[u8; 32]>,
    recent_files: Option<[u8; 32]>,
    last_check: Option<[u8; 32]>,
}

fn take_unacknowledged(value: Option<String>, receipt: &mut Option<[u8; 32]>) -> Option<String> {
    let value = value?;
    let digest = Sha256::digest(value.as_bytes()).into();
    if *receipt == Some(digest) {
        return None;
    }
    *receipt = Some(digest);
    Some(value)
}

#[derive(Clone, Debug, Default, Deserialize, Serialize)]
struct RecentFiles {
    // Root access order, oldest first. Inside each root, files are newest first.
    roots: IndexMap<String, Vec<String>>,
}

impl RecentFiles {
    fn touch(&mut self, key: String, path: &str) {
        let mut files = self.roots.shift_remove(&key).unwrap_or_default();
        files.retain(|previous| previous != path);
        files.insert(0, path.to_owned());
        files.truncate(MAX_RECENT_FILES);
        self.roots.insert(key, files);
        self.prune_roots();
    }

    fn prune_roots(&mut self) {
        let excess = self.roots.len().saturating_sub(MAX_RECENT_ROOTS);
        self.roots.drain(..excess);
    }

    fn import(entries: IndexMap<String, Value>, windows: bool) -> Self {
        let mut roots = IndexMap::new();
        for (key, value) in &entries {
            let Value::Array(list) = value else {
                continue;
            };
            let legacy = !key.contains('\0');
            let scoped = if legacy {
                let scoped = recent_key(key, "local");
                if !is_legacy_local_path(key, windows) || entries.contains_key(&scoped) {
                    continue;
                }
                scoped
            } else {
                key.clone()
            };
            let files = list
                .iter()
                .filter_map(Value::as_str)
                .filter(|path| !legacy || is_legacy_local_path(path, windows))
                .take(MAX_RECENT_FILES)
                .map(str::to_owned)
                .collect();
            roots.insert(scoped, files);
        }
        Self { roots }
    }
}

#[derive(Clone, Debug, Default, Deserialize, Serialize)]
pub struct HistorySnapshot {
    mru: IndexMap<String, u64>,
    recent: RecentFiles,
    last_check: Option<u64>,
    migrated: bool,
    #[serde(default)]
    legacy_receipt: LegacyReceipt,
}

impl HistorySnapshot {
    pub fn mru_rank(&self, id: &str) -> u64 {
        self.mru.get(id).copied().unwrap_or_default()
    }

    pub fn recent_files(&self, root: &str, workspace: &str) -> &[String] {
        if !valid_scope(root, workspace) {
            return &[];
        }
        self.recent
            .roots
            .get(&recent_key(root, workspace))
            .map_or(&[], Vec::as_slice)
    }

    pub fn last_check(&self) -> Option<u64> {
        self.last_check
    }

    pub fn is_migrated(&self) -> bool {
        self.migrated
    }

    fn prune_mru(&mut self) {
        let excess = self.mru.len().saturating_sub(MAX_MRU);
        if excess == 0 {
            return;
        }
        let mut ranks: Vec<_> = self.mru.values().copied().enumerate().collect();
        // Preserve original key order as the tie-break for timestamp evictions.
        ranks.sort_unstable_by_key(|&(index, time)| (time, index));
        let mut keep = vec![true; self.mru.len()];
        for &(index, _) in &ranks[..excess] {
            keep[index] = false;
        }
        let mut keep = keep.into_iter();
        self.mru.retain(|_, _| keep.next() == Some(true));
    }
}

pub struct HistoryStore {
    path: PathBuf,
    current: Mutex<Arc<HistorySnapshot>>,
}

impl HistoryStore {
    pub fn open(path: impl Into<PathBuf>) -> io::Result<Self> {
        let path = path.into();
        let current = match fs::File::open(&path) {
            Ok(file) => serde_json::from_reader(io::BufReader::new(file)).map_err(invalid_data)?,
            Err(error) if error.kind() == io::ErrorKind::NotFound => HistorySnapshot::default(),
            Err(error) => return Err(error),
        };
        Ok(Self {
            path,
            current: Mutex::new(Arc::new(current)),
        })
    }

    pub fn snapshot(&self) -> Arc<HistorySnapshot> {
        Arc::clone(&self.lock())
    }

    pub fn record_use(&self, id: &str, now_ms: u64) -> io::Result<()> {
        self.update(|next| {
            let time = next.mru.entry(id.to_owned()).or_default();
            *time = (*time).max(now_ms);
            next.prune_mru();
        })
    }

    pub fn record_recent_file(&self, root: &str, path: &str, workspace: &str) -> io::Result<()> {
        if !valid_scope(root, workspace) || path.is_empty() || path.contains('\0') {
            return Err(io::Error::new(
                io::ErrorKind::InvalidInput,
                "invalid palette recent-file scope or path",
            ));
        }
        self.update(|next| next.recent.touch(recent_key(root, workspace), path))
    }

    pub fn set_last_check(&self, now_ms: u64) -> io::Result<()> {
        self.update(|next| next.last_check = Some(now_ms))
    }

    pub fn migrate_legacy(&self, input: LegacyHistory) -> io::Result<()> {
        self.migrate(input, cfg!(windows), sync_directory)
    }

    fn migrate(
        &self,
        input: LegacyHistory,
        windows: bool,
        sync_parent: impl FnOnce(&Path) -> io::Result<()>,
    ) -> io::Result<()> {
        let mut current = self.lock();
        let mut legacy_receipt = current.legacy_receipt.clone();
        let had_legacy =
            input.mru.is_some() || input.recent_files.is_some() || input.last_check.is_some();
        let input = LegacyHistory {
            mru: take_unacknowledged(input.mru, &mut legacy_receipt.mru),
            recent_files: take_unacknowledged(input.recent_files, &mut legacy_receipt.recent_files),
            last_check: take_unacknowledged(input.last_check, &mut legacy_receipt.last_check),
        };
        if current.migrated
            && input.mru.is_none()
            && input.recent_files.is_none()
            && input.last_check.is_none()
        {
            // A previous replacement may exist without a confirmed directory sync.
            return if had_legacy {
                sync_parent(self.parent())
            } else {
                Ok(())
            };
        }
        let mru = parse_legacy_object(input.mru.as_deref())?
            .into_iter()
            .filter_map(|(id, value)| value.as_u64().map(|ms| (id, ms)))
            .collect();
        let recent =
            RecentFiles::import(parse_legacy_object(input.recent_files.as_deref())?, windows);
        let last_check = input
            .last_check
            .as_deref()
            .and_then(|raw| raw.trim().parse::<u64>().ok());
        let mut next = HistorySnapshot {
            mru,
            recent,
            last_check: last_check.max(current.last_check),
            migrated: true,
            legacy_receipt,
        };
        // Keep live timestamps and recent-file order when merging a legacy payload.
        for (id, time) in &current.mru {
            let previous = next.mru.entry(id.clone()).or_default();
            *previous = (*previous).max(*time);
        }
        for (root, live) in &current.recent.roots {
            let previous = next.recent.roots.shift_remove(root).unwrap_or_default();
            let mut files = live.clone();
            files.extend(previous.into_iter().filter(|path| !live.contains(path)));
            files.truncate(MAX_RECENT_FILES);
            next.recent.roots.insert(root.clone(), files);
        }
        next.prune_mru();
        next.recent.prune_roots();
        self.commit(&mut current, next, sync_parent)
    }

    fn lock(&self) -> MutexGuard<'_, Arc<HistorySnapshot>> {
        self.current.lock().unwrap_or_else(PoisonError::into_inner)
    }

    fn update(&self, update: impl FnOnce(&mut HistorySnapshot)) -> io::Result<()> {
        let mut current = self.lock();
        let mut next = (**current).clone();
        update(&mut next);
        self.commit(&mut current, next, sync_directory)
    }

    fn parent(&self) -> &Path {
        self.path
            .parent()
            .filter(|parent| !parent.as_os_str().is_empty())
            .unwrap_or_else(|| Path::new("."))
    }

    fn commit(
        &self,
        current: &mut Arc<HistorySnapshot>,
        next: HistorySnapshot,
        sync_parent: impl FnOnce(&Path) -> io::Result<()>,
    ) -> io::Result<()> {
        let parent = self.parent();
        fs::create_dir_all(parent)?;
        let mut temporary = NamedTempFile::new_in(parent)?;
        serde_json::to_writer(&mut temporary, &next).map_err(io::Error::other)?;
        temporary.as_file().sync_all()?;
        temporary.persist(&self.path).map_err(|error| error.error)?;
        // Replacement publishes the new bytes even if the final sync fails.
        // Keep later writers based on those bytes, and return the sync error.
        *current = Arc::new(next);
        sync_parent(parent)
    }
}

fn sync_directory(path: &Path) -> io::Result<()> {
    #[cfg(unix)]
    fs::File::open(path)?.sync_all()?;
    #[cfg(not(unix))]
    let _ = path;
    Ok(())
}

fn invalid_data(error: serde_json::Error) -> io::Error {
    io::Error::new(io::ErrorKind::InvalidData, error)
}

fn parse_legacy_object(raw: Option<&str>) -> io::Result<IndexMap<String, Value>> {
    match raw {
        Some(raw) => serde_json::from_str(raw).map_err(invalid_data),
        None => Ok(IndexMap::new()),
    }
}

fn recent_key(root: &str, workspace: &str) -> String {
    format!("{workspace}\0{root}")
}

fn valid_scope(root: &str, workspace: &str) -> bool {
    !root.is_empty() && !workspace.is_empty() && !root.contains('\0') && !workspace.contains('\0')
}

fn is_legacy_local_path(path: &str, windows: bool) -> bool {
    let normalized = path.replace('\\', "/");
    let drive = normalized.strip_prefix("//?/").unwrap_or(&normalized);
    if matches!(
        drive.as_bytes(),
        [b'A'..=b'Z' | b'a'..=b'z', b':', b'/', ..]
    ) {
        return true;
    }
    if let Some(unc) = normalized.strip_prefix("//") {
        let unc = unc.to_ascii_lowercase();
        let mut parts = unc.strip_prefix("?/unc/").unwrap_or(&unc).split('/');
        let host = parts.next().unwrap_or_default();
        let share = parts.next().unwrap_or_default();
        if matches!(host, "wsl$" | "wsl.localhost") {
            return false;
        }
        if !matches!(host, "" | "?" | ".") && !share.is_empty() {
            return true;
        }
    }
    // A slash-rooted path on Windows could belong to any WSL distro.
    !windows && path.starts_with('/')
}

#[cfg(test)]
#[path = "tests/history.rs"]
mod tests;
