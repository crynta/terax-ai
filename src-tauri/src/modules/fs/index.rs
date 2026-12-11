//! Per-root file-list cache behind `fs_search` and `fs_list_files`.
//!
//! A keystroke in the explorer search used to re-walk up to 50k entries. The
//! walk now happens once per root, the result is kept in a packed buffer, and
//! each query only ranks it. Entries go stale on watcher events, on our own
//! mutations, and after a TTL. A changed entry is dropped on the spot and
//! rebuilt lazily by the next query, so an idle app holds at most two bounded
//! buffers and runs nothing. A change that lands while a cold walk is running
//! has no entry to drop, so the walk is marked dirty instead: its result is
//! returned to the query that asked for it but never cached.

use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Condvar, Mutex};
use std::time::{Duration, Instant};

use ignore::WalkBuilder;

use super::to_canon;

/// Hard cap on entries a walk may visit. Protects against roots like $HOME
/// where there is no .gitignore and the tree is effectively unbounded.
pub const MAX_SCANNED: usize = 50_000;

/// Directory names pruned unconditionally; they dominate scan time when present
/// and are rarely useful in a file finder.
pub const PRUNE_DIRS: &[&str] = &[
    "node_modules",
    ".git",
    "target",
    "dist",
    "build",
    ".next",
    ".turbo",
    ".cache",
    ".venv",
    "__pycache__",
];

const MAX_SLOTS: usize = 2;
const MAX_BUILDS: usize = 2;
const CANCEL_POLL: Duration = Duration::from_millis(25);
const TTL: Duration = Duration::from_secs(45);
/// Upper bound on the packed path text of one index (about 50k typical paths).
const MAX_PACKED_BYTES: usize = 16 * 1024 * 1024;
const DIR_BIT: u32 = 1 << 31;

/// Paths of one walk in a single string plus end offsets: about 12 bytes of
/// overhead per entry instead of a heap allocation each.
#[derive(Default)]
pub struct Packed {
    buf: String,
    ends: Vec<u32>,
}

impl Packed {
    /// False when the buffer budget is exhausted; the entry is not stored.
    pub(crate) fn push(&mut self, rel: &str, is_dir: bool) -> bool {
        if self.buf.len() + rel.len() > MAX_PACKED_BYTES || self.ends.len() >= MAX_SCANNED {
            return false;
        }
        self.buf.push_str(rel);
        let end = self.buf.len() as u32;
        self.ends.push(if is_dir { end | DIR_BIT } else { end });
        true
    }

    pub fn len(&self) -> usize {
        self.ends.len()
    }

    pub fn is_empty(&self) -> bool {
        self.ends.is_empty()
    }

    pub fn get(&self, index: usize) -> (&str, bool) {
        let start = if index == 0 {
            0
        } else {
            (self.ends[index - 1] & !DIR_BIT) as usize
        };
        let raw = self.ends[index];
        (
            &self.buf[start..(raw & !DIR_BIT) as usize],
            raw & DIR_BIT != 0,
        )
    }

    pub fn iter(&self) -> impl Iterator<Item = (&str, bool)> {
        (0..self.len()).map(|i| self.get(i))
    }

    #[cfg(test)]
    fn heap_bytes(&self) -> usize {
        self.buf.capacity() + self.ends.capacity() * std::mem::size_of::<u32>()
    }
}

pub struct FileIndex {
    pub entries: Packed,
    /// The walk stopped at a budget; results are a prefix of the tree.
    pub truncated: bool,
}

#[derive(Clone, PartialEq, Eq, Debug)]
pub struct IndexKey {
    pub root: PathBuf,
    pub show_hidden: bool,
    pub max_depth: Option<usize>,
}

struct Slot {
    key: IndexKey,
    /// Canonical root with a trailing separator, to match watcher event paths.
    event_prefix: String,
    index: Arc<FileIndex>,
    built_at: Instant,
    last_used: Instant,
}

/// A cold walk in progress. It is registered before the first directory is
/// read, so every change reported after that point is seen by `note_change`.
struct Walk {
    id: u64,
    event_prefix: String,
    /// A change under the root was reported while walking: the listing may
    /// already be out of date.
    dirty: bool,
}

#[derive(Default)]
struct Table {
    slots: Vec<Slot>,
    walks: Vec<Walk>,
    next_walk: u64,
}

#[derive(Default)]
struct Inner {
    table: Mutex<Table>,
    builds: Mutex<Vec<Arc<Build>>>,
    available: Condvar,
}

struct Build {
    key: IndexKey,
    result: Mutex<Option<Option<Arc<FileIndex>>>>,
    ready: Condvar,
    waiters: AtomicUsize,
}

struct BuildGuard<'a> {
    inner: &'a Inner,
    build: Arc<Build>,
}

impl Drop for BuildGuard<'_> {
    fn drop(&mut self) {
        self.build
            .result
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .get_or_insert(None);
        self.build.ready.notify_all();
        let mut builds = self.inner.builds.lock().unwrap_or_else(|e| e.into_inner());
        builds.retain(|build| !Arc::ptr_eq(build, &self.build));
        self.inner.available.notify_all();
    }
}

struct BuildWaiter(Arc<Build>);

impl Drop for BuildWaiter {
    fn drop(&mut self) {
        self.0.waiters.fetch_sub(1, Ordering::SeqCst);
    }
}

/// Unregisters the walk when the build ends, however it ends (a panic in the
/// walker must not leave a registration behind).
struct WalkGuard<'a> {
    inner: &'a Inner,
    id: u64,
}

impl WalkGuard<'_> {
    /// Whether a change was reported since the walk began.
    fn dirty(&self) -> bool {
        let table = self.inner.table.lock().unwrap_or_else(|e| e.into_inner());
        table
            .walks
            .iter()
            .find(|walk| walk.id == self.id)
            .is_none_or(|walk| walk.dirty)
    }
}

impl Drop for WalkGuard<'_> {
    fn drop(&mut self) {
        let mut table = self.inner.table.lock().unwrap_or_else(|e| e.into_inner());
        table.walks.retain(|walk| walk.id != self.id);
    }
}

#[derive(Clone, Default)]
pub struct FileIndexState(Arc<Inner>);

fn event_prefix(root: &Path) -> String {
    let canonical = std::fs::canonicalize(root).unwrap_or_else(|_| root.to_path_buf());
    let mut prefix = to_canon(canonical);
    if !prefix.ends_with('/') {
        prefix.push('/');
    }
    prefix
}

/// Whether a change at `path` (no trailing separator) can alter the index of
/// the root behind `event_prefix`.
fn covers(event_prefix: &str, path: &str) -> bool {
    let root = event_prefix.trim_end_matches('/');
    if path == root {
        true
    } else if let Some(rest) = path.strip_prefix(event_prefix) {
        !is_pruned_relative(rest)
    } else {
        // A change to an ancestor (rename of a parent) also invalidates.
        root.strip_prefix(path)
            .is_some_and(|rest| rest.starts_with('/'))
    }
}

/// Changes inside pruned directories never show up in an index, so they must
/// not invalidate one (a package install would otherwise rebuild per keystroke).
fn is_pruned_relative(relative: &str) -> bool {
    relative
        .split(['/', '\\'])
        .any(|component| PRUNE_DIRS.contains(&component))
}

impl FileIndexState {
    /// Returns the cached index for `key` or builds it.
    pub fn get_or_build(&self, key: &IndexKey) -> Arc<FileIndex> {
        self.get_or_build_cancelled(key, &|| false)
            .expect("uncancellable build")
    }

    pub fn get_or_build_cancelled(
        &self,
        key: &IndexKey,
        cancelled: &dyn Fn() -> bool,
    ) -> Option<Arc<FileIndex>> {
        self.get_or_build_cancellable_with(key, Instant::now(), cancelled, |stop| {
            build_index_cancelled(key, stop)
        })
    }

    #[cfg(test)]
    fn get_or_build_with(
        &self,
        key: &IndexKey,
        now: Instant,
        build: impl FnOnce() -> FileIndex,
    ) -> Arc<FileIndex> {
        self.get_or_build_cancellable_with(key, now, &|| false, |_| Some(build()))
            .unwrap()
    }

    fn get_or_build_cancellable_with(
        &self,
        key: &IndexKey,
        now: Instant,
        cancelled: &dyn Fn() -> bool,
        build: impl FnOnce(&dyn Fn() -> bool) -> Option<FileIndex>,
    ) -> Option<Arc<FileIndex>> {
        let owned = loop {
            let mut builds = self.0.builds.lock().unwrap_or_else(|e| e.into_inner());
            if cancelled() {
                return None;
            }
            if let Some(hit) = self.lookup(key, now) {
                return Some(hit);
            }
            if let Some(active) = builds.iter().find(|build| build.key == *key).cloned() {
                active.waiters.fetch_add(1, Ordering::SeqCst);
                let _waiter = BuildWaiter(active.clone());
                drop(builds);
                let mut result = active.result.lock().unwrap_or_else(|e| e.into_inner());
                loop {
                    if cancelled() {
                        return None;
                    }
                    if result.is_some() {
                        // A completed walk may have been invalidated; only the
                        // cache can supply a still-current shared result.
                        break;
                    }
                    result = active
                        .ready
                        .wait_timeout(result, CANCEL_POLL)
                        .unwrap_or_else(|e| e.into_inner())
                        .0;
                }
                continue;
            }
            if builds.len() < MAX_BUILDS {
                let active = Arc::new(Build {
                    key: key.clone(),
                    result: Mutex::new(None),
                    ready: Condvar::new(),
                    waiters: AtomicUsize::new(0),
                });
                builds.push(active.clone());
                break BuildGuard {
                    inner: &self.0,
                    build: active,
                };
            }
            drop(
                self.0
                    .available
                    .wait_timeout(builds, CANCEL_POLL)
                    .unwrap_or_else(|e| e.into_inner()),
            );
        };
        let prefix = event_prefix(&key.root);
        let walk = self.begin_walk(&prefix);
        let abandoned = || cancelled() && owned.build.waiters.load(Ordering::SeqCst) == 0;
        let index = if abandoned() {
            None
        } else {
            build(&abandoned).map(Arc::new)
        };
        if let Some(index) = &index {
            if !walk.dirty() {
                self.insert(key, prefix, index.clone(), now);
            }
        }
        *owned.build.result.lock().unwrap_or_else(|e| e.into_inner()) = Some(index.clone());
        if cancelled() {
            None
        } else {
            index
        }
    }

    fn begin_walk(&self, event_prefix: &str) -> WalkGuard<'_> {
        let mut table = self.0.table.lock().unwrap_or_else(|e| e.into_inner());
        let id = table.next_walk;
        table.next_walk += 1;
        table.walks.push(Walk {
            id,
            event_prefix: event_prefix.to_string(),
            dirty: false,
        });
        WalkGuard { inner: &self.0, id }
    }

    fn lookup(&self, key: &IndexKey, now: Instant) -> Option<Arc<FileIndex>> {
        let mut table = self.0.table.lock().unwrap_or_else(|e| e.into_inner());
        table
            .slots
            .retain(|slot| now.saturating_duration_since(slot.built_at) < TTL);
        let slot = table.slots.iter_mut().find(|slot| slot.key == *key)?;
        slot.last_used = now;
        Some(slot.index.clone())
    }

    fn insert(&self, key: &IndexKey, event_prefix: String, index: Arc<FileIndex>, now: Instant) {
        let mut table = self.0.table.lock().unwrap_or_else(|e| e.into_inner());
        let slots = &mut table.slots;
        slots.retain(|slot| slot.key != *key);
        while slots.len() >= MAX_SLOTS {
            let oldest = slots
                .iter()
                .enumerate()
                .min_by_key(|(_, slot)| slot.last_used)
                .map(|(i, _)| i)
                .unwrap_or(0);
            slots.swap_remove(oldest);
        }
        slots.push(Slot {
            key: key.clone(),
            event_prefix,
            index,
            built_at: now,
            last_used: now,
        });
    }

    /// A filesystem change at `path` (an event path or a directory we mutated).
    /// Frees the matching buffers immediately and marks any walk under way as
    /// stale; the next query rebuilds. Runs even with nothing cached: a cold
    /// walk is exactly when a change has no entry to drop.
    pub fn note_change(&self, path: &str) {
        let path = path.trim_end_matches('/');
        let mut table = self.0.table.lock().unwrap_or_else(|e| e.into_inner());
        for walk in &mut table.walks {
            if covers(&walk.event_prefix, path) {
                walk.dirty = true;
            }
        }
        table.slots.retain(|slot| !covers(&slot.event_prefix, path));
    }

    #[cfg(test)]
    fn slot_count(&self) -> usize {
        self.0.table.lock().unwrap().slots.len()
    }

    #[cfg(test)]
    fn walks_in_flight(&self) -> usize {
        self.0.table.lock().unwrap().walks.len()
    }

    #[cfg(test)]
    fn cached_bytes(&self) -> usize {
        self.0
            .table
            .lock()
            .unwrap()
            .slots
            .iter()
            .map(|slot| slot.index.entries.heap_bytes())
            .sum()
    }
}

#[cfg(test)]
fn build_index(key: &IndexKey) -> FileIndex {
    build_index_cancelled(key, &|| false).unwrap()
}

fn build_index_cancelled(key: &IndexKey, cancelled: &dyn Fn() -> bool) -> Option<FileIndex> {
    if cancelled() {
        return None;
    }
    let walker = WalkBuilder::new(&key.root)
        .hidden(!key.show_hidden)
        .git_ignore(true)
        .git_global(true)
        .git_exclude(true)
        .ignore(true)
        .parents(true)
        .follow_links(false)
        .max_depth(key.max_depth)
        .filter_entry(|dent| {
            // Prune known-heavy dirs even when no .gitignore is present.
            if dent.depth() == 0 {
                return true;
            }
            match dent.file_name().to_str() {
                Some(name) => !PRUNE_DIRS.contains(&name),
                None => true,
            }
        })
        .build();

    let mut entries = Packed::default();
    let mut scanned = 0usize;
    let mut truncated = false;
    for dent in walker {
        if cancelled() {
            return None;
        }
        let Ok(dent) = dent else { continue };
        scanned += 1;
        if scanned > MAX_SCANNED {
            truncated = true;
            break;
        }
        let Ok(relative) = dent.path().strip_prefix(&key.root) else {
            continue;
        };
        let rel = to_canon(relative);
        if rel.is_empty() {
            continue;
        }
        let is_dir = dent.file_type().is_some_and(|t| t.is_dir());
        if !entries.push(&rel, is_dir) {
            truncated = true;
            break;
        }
    }
    Some(FileIndex { entries, truncated })
}

#[cfg(test)]
#[path = "tests/index.rs"]
mod tests;
