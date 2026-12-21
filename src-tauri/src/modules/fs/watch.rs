//! Live directory change notifications for the explorer and editor tabs.
//!
//! The frontend registers the directories it shows (and the files open in
//! editors) and receives debounced `fs:changed` events carrying the watched
//! directories that changed plus any registered file whose own stamp moved.
//! Backends only report directory-level activity, so a package install or a
//! build never turns into per-file work here.

mod plan;

#[cfg(target_os = "macos")]
mod macos;
#[cfg(not(target_os = "macos"))]
mod portable;

use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::mpsc::{self, RecvTimeoutError};
use std::sync::{Arc, Mutex, RwLock};
use std::time::{Duration, Instant};

use tauri::{AppHandle, Emitter, Manager};

use super::blocking;
use super::index::FileIndexState;
use super::to_canon;
use crate::modules::workspace::{resolve_path, WorkspaceEnv, WorkspaceRegistry};
use plan::{Batch, DirSet, FileStamp, ListingSnapshot, ListingStamp, Pending, WatchSet};

// Quiet-gap before a batch flushes; MAX_WINDOW caps latency under a long stream.
const DEBOUNCE: Duration = Duration::from_millis(150);
const MAX_WINDOW: Duration = Duration::from_millis(1000);

#[cfg(target_os = "macos")]
type PlatformBackend = macos::FsEvents;
#[cfg(not(target_os = "macos"))]
type PlatformBackend = portable::Notify;

trait Backend: Send {
    /// Brings the OS watches in line with `set`. Called after every change to
    /// the set; implementations must be a no-op when nothing relevant moved.
    fn sync(&mut self, set: &WatchSet);
    fn covers(&self, dirs: &[PathBuf]) -> bool;
    #[cfg(not(target_os = "macos"))]
    fn rewatch(&mut self, dir: &Path) -> Replacement;
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
#[cfg_attr(target_os = "macos", allow(dead_code))]
pub(crate) enum Replacement {
    Watching,
    Uncovered,
    Removed,
    Blocked,
}

impl Replacement {
    pub(crate) fn readable(self) -> bool {
        matches!(self, Self::Watching | Self::Uncovered)
    }

    pub(crate) fn failed(self) -> bool {
        matches!(self, Self::Uncovered | Self::Blocked)
    }
}

/// What a backend callback needs: the live set of watched directories to
/// filter against, a way to report a batch, and the file-list cache.
#[derive(Clone)]
struct Sink {
    tx: mpsc::Sender<Batch>,
    dirs: Arc<RwLock<Arc<DirSet>>>,
    #[cfg_attr(not(target_os = "macos"), allow(dead_code))]
    index: FileIndexState,
}

impl Sink {
    fn send(&self, batch: Batch) {
        if !batch.is_empty() {
            let _ = self.tx.send(batch);
        }
    }

    fn dirs(&self) -> Arc<DirSet> {
        self.dirs.read().unwrap_or_else(|e| e.into_inner()).clone()
    }

    /// Any directory-level change, watched or not, can stale a file list.
    #[cfg(target_os = "macos")]
    fn note_path(&self, path: &[u8]) {
        if let Ok(text) = std::str::from_utf8(path) {
            self.index.note_change(text);
        }
    }
}

struct Shared {
    set: Mutex<WatchSet>,
    dirs: Arc<RwLock<Arc<DirSet>>>,
}

struct Running {
    shared: Arc<Shared>,
    backend: Box<dyn Backend>,
    tx: mpsc::Sender<Batch>,
}

/// Receives the watched directories a burst touched, before the explorer's
/// listing filter is applied (so in-place file edits are included). Runs on the
/// drain thread: it must only hand the paths off.
pub(crate) type Tap = Arc<dyn Fn(&[String], &HashMap<String, Replacement>) + Send + Sync>;

type Taps = Arc<RwLock<Vec<(u64, Tap)>>>;
type ListingTap = fn(&AppHandle, &[String], &[String]);
type ListingTapSlot = Arc<RwLock<Option<ListingTap>>>;

#[derive(Default)]
pub struct FsWatchState {
    inner: Mutex<Option<Running>>,
    taps: Taps,
    listing_tap: ListingTapSlot,
    next_tap: std::sync::atomic::AtomicU64,
}

#[derive(Clone, serde::Serialize)]
struct ChangedPayload {
    paths: Vec<String>,
}

fn start(app: &AppHandle, taps: Taps, listing_tap: ListingTapSlot) -> Result<Running, String> {
    let (tx, rx) = mpsc::channel::<Batch>();
    let shared = Arc::new(Shared {
        set: Mutex::new(WatchSet::default()),
        dirs: Arc::new(RwLock::new(Arc::new(DirSet::new()))),
    });
    let index = app.state::<FileIndexState>().inner().clone();
    let sink = Sink {
        tx: tx.clone(),
        dirs: shared.dirs.clone(),
        index: index.clone(),
    };
    let backend: Box<dyn Backend> = Box::new(PlatformBackend::new(sink)?);

    let drain_shared = shared.clone();
    let app = app.clone();
    std::thread::Builder::new()
        .name("terax-fs-watch".into())
        .stack_size(256 * 1024)
        .spawn(move || drain_loop(rx, drain_shared, app, index, taps, listing_tap))
        .map_err(|e| e.to_string())?;
    Ok(Running {
        shared,
        backend,
        tx,
    })
}

fn drain_loop(
    rx: mpsc::Receiver<Batch>,
    shared: Arc<Shared>,
    app: AppHandle,
    index: FileIndexState,
    taps: Taps,
    listing_tap: ListingTapSlot,
) {
    loop {
        let Ok(first) = rx.recv() else { return };
        let mut pending = Pending::default();
        pending.merge(first);

        let deadline = Instant::now() + MAX_WINDOW;
        loop {
            let timeout = DEBOUNCE.min(deadline.saturating_duration_since(Instant::now()));
            match rx.recv_timeout(timeout) {
                Ok(batch) => pending.merge(batch),
                Err(RecvTimeoutError::Timeout) => break,
                Err(RecvTimeoutError::Disconnected) => return,
            }
            if Instant::now() >= deadline {
                break;
            }
        }

        #[cfg(not(target_os = "macos"))]
        if !pending.subtrees.is_empty() {
            let _ = app
                .state::<FsWatchState>()
                .with_running(&app, false, |running| {
                    running.rewatch(&mut pending);
                });
        }
        let Changes {
            touched,
            replacements,
            report,
            ignore_rules,
        } = resolve_changes(pending, &shared);
        // The file list cache hears about every touched directory, whether or not the
        // frontend does: an edited ignore file changes the list without changing a name.
        for path in &touched {
            index.note_change(path);
        }
        notify(&taps, &touched, &replacements);
        if report.is_empty() && ignore_rules.is_empty() {
            continue;
        }
        let tap = *listing_tap
            .read()
            .unwrap_or_else(|error| error.into_inner());
        if let Some(tap) = tap {
            tap(&app, &report, &ignore_rules);
        }
        if !report.is_empty() {
            let _ = app.emit("fs:changed", ChangedPayload { paths: report });
        }
    }
}

fn notify(taps: &Taps, paths: &[String], replacements: &HashMap<String, Replacement>) {
    if paths.is_empty() {
        return;
    }
    let listeners: Vec<Tap> = taps
        .read()
        .unwrap_or_else(|e| e.into_inner())
        .iter()
        .map(|(_, tap)| tap.clone())
        .collect();
    for tap in listeners {
        tap(paths, replacements);
    }
}

/// What one burst resolved to.
struct Changes {
    /// Watched directories the backend reported.
    touched: Vec<String>,
    replacements: HashMap<String, Replacement>,
    /// What the frontend is told: the touched directories whose listing moved, plus registered
    /// files inside them whose stamp moved.
    report: Vec<String>,
    ignore_rules: Vec<String>,
}

/// Watched directories that changed, plus registered files inside them whose
/// stamp moved. A directory whose listing is the one the frontend already has (a file edited
/// in place, a build rewriting a file) is left out: see `WatchSet::listing_changed`.
fn resolve_changes(pending: Pending, shared: &Shared) -> Changes {
    resolve_changes_with(pending, shared, &plan::listing_signature)
}

fn resolve_changes_with(
    pending: Pending,
    shared: &Shared,
    scan: &dyn Fn(&std::path::Path) -> Option<u64>,
) -> Changes {
    let (touched, locations) = {
        let set = shared.set.lock().unwrap_or_else(|e| e.into_inner());
        let touched = pending.resolve(set.dir_keys());
        let locations: Vec<_> = touched
            .iter()
            .map(|dir| {
                let retired = pending.replacements.get(dir).is_some_and(|r| !r.readable());
                (
                    set.dir_path(dir),
                    set.listing_stamp(dir),
                    pending.listing_change(dir),
                    retired,
                )
            })
            .collect();
        (touched, locations)
    };
    // Reading the directories happens outside the lock: add/remove never wait for the disk.
    let snapshots: Vec<_> = locations
        .iter()
        .map(|(path, previous, change, retired)| {
            let path = path.as_deref()?;
            if *retired {
                return Some((
                    ListingSnapshot {
                        signature: None,
                        stamp: None,
                    },
                    true,
                ));
            }
            if !change.forced
                && ListingStamp::of(path)
                    .zip(*previous)
                    .is_some_and(|(now, before)| now.can_skip(&before, change.content_only))
            {
                return None;
            }
            let snapshot = ListingSnapshot::read(path, scan);
            let ignore_changed = match (snapshot.stamp, previous) {
                (Some(stamp), Some(previous)) => stamp.ignores_changed(previous),
                _ => true,
            };
            Some((snapshot, ignore_changed))
        })
        .collect();
    let mut set = shared.set.lock().unwrap_or_else(|e| e.into_inner());
    let stamp_of = |path: &str| FileStamp::of(std::path::Path::new(path));
    let mut report = Vec::new();
    let mut ignore_rules = Vec::new();
    let mut changed = Vec::with_capacity(touched.len());
    for ((dir, snapshot), (_, _, _, retired)) in touched.into_iter().zip(snapshots).zip(locations) {
        let before = (report.len(), ignore_rules.len());
        if let Some((snapshot, ignore_changed)) = snapshot {
            if ignore_changed {
                ignore_rules.push(dir.clone());
            }
            if set.listing_changed(&dir, snapshot.signature) {
                report.push(dir.clone());
            }
            set.record_listing_stamp(&dir, snapshot.stamp);
        }
        report.extend(set.changed_files_in(&dir, &|file| {
            if retired {
                None
            } else {
                stamp_of(file)
            }
        }));
        if !pending.listing_only(&dir)
            && (before != (report.len(), ignore_rules.len()) || !pending.recheck_only(&dir))
        {
            changed.push(dir);
        }
    }
    Changes {
        touched: changed,
        replacements: pending.replacements,
        report,
        ignore_rules,
    }
}

// Canonical keys keep add/remove symmetric regardless of how the path was spelled.
pub(crate) fn prepare_dirs(
    registry: &WorkspaceRegistry,
    workspace: &WorkspaceEnv,
    paths: Vec<String>,
) -> Vec<PathBuf> {
    paths
        .into_iter()
        .filter_map(|raw| {
            let resolved = resolve_path(&raw, workspace);
            let canonical = std::fs::canonicalize(&resolved).ok()?;
            if !canonical.is_dir()
                || plan::is_skipped(&canonical)
                || !registry.is_authorized(&canonical)
            {
                return None;
            }
            Some(canonical)
        })
        .collect()
}

/// A file is identified by its canonical directory plus its own name, so the
/// path we report matches what editor tabs store even when the file itself no
/// longer exists.
fn canonical_file(workspace: &WorkspaceEnv, raw: &str) -> Option<(String, String, PathBuf)> {
    let resolved = resolve_path(raw, workspace);
    let name = resolved.file_name()?.to_owned();
    let parent = std::fs::canonicalize(resolved.parent()?).ok()?;
    let file = parent.join(name);
    Some((to_canon(&parent), to_canon(&file), file))
}

impl FsWatchState {
    #[cfg(all(test, windows))]
    pub(crate) fn idle_for_test(&self) -> bool {
        let inner = self.inner.lock().unwrap();
        self.taps.read().unwrap().is_empty()
            && inner
                .as_ref()
                .is_none_or(|running| running.shared.set.lock().unwrap().is_empty())
    }

    fn with_running<T>(
        &self,
        app: &AppHandle,
        create: bool,
        f: impl FnOnce(&mut Running) -> T,
    ) -> Result<Option<T>, String> {
        let mut guard = self.inner.lock().unwrap_or_else(|e| e.into_inner());
        if guard.is_none() {
            if !create {
                return Ok(None);
            }
            *guard = Some(start(app, self.taps.clone(), self.listing_tap.clone())?);
        }
        Ok(guard.as_mut().map(f))
    }

    /// Registers `tap` for every burst; the id removes it again.
    pub(crate) fn add_tap(&self, tap: Tap) -> u64 {
        let id = self
            .next_tap
            .fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        self.taps
            .write()
            .unwrap_or_else(|e| e.into_inner())
            .push((id, tap));
        id
    }

    /// Receives the same coalesced, listing-filtered paths as `fs:changed`.
    pub(crate) fn set_listing_tap(&self, tap: Option<ListingTap>) {
        *self
            .listing_tap
            .write()
            .unwrap_or_else(|error| error.into_inner()) = tap;
    }

    pub(crate) fn remove_tap(&self, id: u64) {
        self.taps
            .write()
            .unwrap_or_else(|e| e.into_inner())
            .retain(|(tap_id, _)| *tap_id != id);
    }

    /// Watches already-canonical, already-vetted directories for an internal
    /// consumer. Reference counted with the explorer's own registrations.
    pub(crate) fn watch_dirs(&self, app: &AppHandle, dirs: Vec<PathBuf>) -> Result<bool, String> {
        if dirs.is_empty() {
            return Ok(true);
        }
        let baselines: Vec<ListingSnapshot> = dirs
            .iter()
            .map(|dir| ListingSnapshot::read(dir, &plan::listing_signature))
            .collect();
        self.with_running(app, true, |running| {
            running.add(dirs.iter().cloned().zip(baselines), []);
            running.backend.covers(&dirs)
        })
        .map(|complete| complete.unwrap_or(false))
    }

    pub(crate) fn covers_dir(&self, dir: &Path) -> bool {
        self.inner
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .as_ref()
            .is_some_and(|running| running.backend.covers(&[dir.to_owned()]))
    }

    pub(crate) fn unwatch_dirs(&self, app: &AppHandle, dirs: &[PathBuf]) {
        if dirs.is_empty() {
            return;
        }
        let _ = self.with_running(app, false, |running| {
            running.apply(|set| {
                let mut moved = false;
                for dir in dirs {
                    moved |= set.remove_dir(&to_canon(dir));
                }
                moved
            });
        });
    }
}

impl Running {
    #[cfg(not(target_os = "macos"))]
    fn rewatch(&mut self, pending: &mut Pending) {
        let dirs = {
            let set = self.shared.set.lock().unwrap_or_else(|e| e.into_inner());
            pending.take_replacements(&set)
        };
        for (key, dir) in dirs {
            pending.replacements.insert(key, self.backend.rewatch(&dir));
        }
    }

    fn add(
        &mut self,
        dirs: impl IntoIterator<Item = (PathBuf, ListingSnapshot)>,
        files: impl IntoIterator<Item = (String, String, Option<FileStamp>)>,
    ) {
        let mut recheck = HashSet::new();
        let mut file_recheck = HashSet::new();
        self.apply(|set| {
            let mut moved = false;
            for (dir, baseline) in dirs {
                let key = to_canon(&dir);
                if set.add_dir(key.clone(), dir) {
                    set.record_listing(&key, baseline.signature);
                    set.record_listing_stamp(&key, baseline.stamp);
                    recheck.insert(key);
                    moved = true;
                }
            }
            for (dir, key, stamp) in files {
                if set.add_file(dir.clone(), key, stamp) && !recheck.contains(&dir) {
                    file_recheck.insert(dir);
                }
            }
            moved
        });
        // Changes between baseline capture and OS registration have no callback.
        // Reconcile after sync, through the same queue as subsequent native events.
        for (dirs, forced) in [(recheck, true), (file_recheck, false)] {
            if !dirs.is_empty() {
                let _ = self.tx.send(Batch {
                    recheck: true,
                    dirs: dirs.into_iter().collect(),
                    listing: plan::ListingChange {
                        forced,
                        content_only: !forced,
                    },
                    ..Batch::default()
                });
            }
        }
    }

    /// `change` reports whether the set of watched directories moved; file
    /// bookkeeping alone never touches the OS watches.
    fn apply(&mut self, change: impl FnOnce(&mut WatchSet) -> bool) {
        let mut set = self.shared.set.lock().unwrap_or_else(|e| e.into_inner());
        if !change(&mut set) {
            return;
        }
        *self.shared.dirs.write().unwrap_or_else(|e| e.into_inner()) = Arc::new(set.snapshot());
        self.backend.sync(&set);
    }
}

#[tauri::command]
#[specta::specta]
pub async fn fs_watch_add(
    app: AppHandle,
    paths: Vec<String>,
    files: Option<Vec<String>>,
    workspace: Option<WorkspaceEnv>,
) -> Result<(), String> {
    blocking(move || {
        let workspace = WorkspaceEnv::from_option(workspace);
        let dirs = prepare_dirs(&app.state::<WorkspaceRegistry>(), &workspace, paths);
        let files: Vec<_> = files
            .unwrap_or_default()
            .iter()
            .filter_map(|raw| canonical_file(&workspace, raw))
            .map(|(dir, key, path)| {
                let stamp = FileStamp::of(&path);
                (dir, key, stamp)
            })
            .collect();
        if dirs.is_empty() && files.is_empty() {
            return Ok(());
        }
        // Taken before the OS watch starts (inside `apply`), so a change after it differs.
        let baselines: Vec<ListingSnapshot> = dirs
            .iter()
            .map(|dir| ListingSnapshot::read(dir, &plan::listing_signature))
            .collect();
        app.state::<FsWatchState>()
            .with_running(&app, true, |running| {
                running.add(dirs.into_iter().zip(baselines), files);
            })?;
        Ok(())
    })
    .await
}

fn release_dir(path: &Path) -> PathBuf {
    std::fs::canonicalize(path).unwrap_or_else(|_| path.to_owned())
}

#[tauri::command]
#[specta::specta]
pub async fn fs_watch_remove(
    app: AppHandle,
    paths: Vec<String>,
    files: Option<Vec<String>>,
    workspace: Option<WorkspaceEnv>,
) -> Result<(), String> {
    blocking(move || {
        let workspace = WorkspaceEnv::from_option(workspace);
        // A removed/renamed dir no longer canonicalizes; fall back so the
        // refcount entry is still released.
        let dirs: Vec<String> = paths
            .into_iter()
            .map(|raw| {
                let resolved = resolve_path(&raw, &workspace);
                to_canon(release_dir(&resolved))
            })
            .collect();
        let files: Vec<(String, String)> = files
            .unwrap_or_default()
            .iter()
            .filter_map(|raw| canonical_file(&workspace, raw))
            .map(|(dir, key, _)| (dir, key))
            .collect();
        app.state::<FsWatchState>()
            .with_running(&app, false, |running| {
                running.apply(|set| {
                    let mut moved = false;
                    for dir in &dirs {
                        moved |= set.remove_dir(dir);
                    }
                    for (dir, key) in &files {
                        set.remove_file(dir, key);
                    }
                    moved
                });
            })?;
        Ok(())
    })
    .await
}

#[cfg(test)]
#[path = "tests/watch.rs"]
mod tests;

#[cfg(test)]
#[path = "../explorer/tests/watch.rs"]
mod explorer_tests;
