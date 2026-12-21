//! `terax:git-changed` notifications. A subscription registers the repository's
//! non-ignored directories (plus HEAD, the index and the refs) with the shared
//! file watcher and turns the directories it reports into
//! `{ repo, kinds: [head | index | refs | worktree] }` events. With no
//! subscription there is no worker thread, no tap and no extra OS watch.
//!
//! Granularity is a directory: `worktree` means "something under a watched
//! directory changed", so a rewritten ignored file inside a watched directory
//! can still report it. Consumers re-query; they are never told what changed.

use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::mpsc::{self, RecvTimeoutError};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant, UNIX_EPOCH};

use serde::Serialize;
use tauri::{AppHandle, Emitter, Manager};

use crate::modules::fs::to_canon;
use crate::modules::fs::watch::{FsWatchState, Replacement};
use crate::modules::git::errors::{GitError, Result};
use crate::modules::git::plumbing::{common_dir, git_dir, open_worktree};
use crate::modules::workspace::{WorkspaceEnv, WorkspaceRegistry};

pub const EVENT: &str = "terax:git-changed";
const MAX_WORKTREE_DIRS: usize = 2048;
const MAX_REF_DIRS: usize = 512;
const SHALLOW_DEPTH: usize = 2;
/// Touched worktree directories examined one by one per flush; a wider burst
/// is answered with a single resync walk instead.
const MAX_RESCANS_PER_FLUSH: usize = 64;
/// How long a subscribe waits for the worker to register a repository.
const SUBSCRIBE_TIMEOUT: Duration = Duration::from_secs(30);
const COALESCE: Duration = Duration::from_millis(80);
const MAX_WINDOW: Duration = Duration::from_millis(600);

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Layout {
    pub root: String,
    pub git_dir: String,
    pub common_dir: String,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DirKind {
    GitDir,
    CommonDir,
    Refs,
    Worktree,
}

fn within(path: &str, ancestor: &str) -> bool {
    path == ancestor
        || path
            .strip_prefix(ancestor)
            .is_some_and(|rest| ancestor.ends_with('/') || rest.starts_with('/'))
}

/// What a touched directory means for this repository, or `None` when it is
/// inside git's own bookkeeping (objects, logs, hooks...) and irrelevant.
pub fn classify(layout: &Layout, dir: &str) -> Option<DirKind> {
    if dir == layout.git_dir {
        return Some(DirKind::GitDir);
    }
    if dir == layout.common_dir {
        return Some(DirKind::CommonDir);
    }
    if within(dir, &format!("{}/refs", layout.common_dir)) {
        return Some(DirKind::Refs);
    }
    if within(dir, &layout.git_dir) || within(dir, &layout.common_dir) {
        return None;
    }
    within(dir, &layout.root).then_some(DirKind::Worktree)
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Kinds {
    pub head: bool,
    pub index: bool,
    pub refs: bool,
    pub worktree: bool,
}

impl Kinds {
    pub fn is_empty(&self) -> bool {
        !(self.head || self.index || self.refs || self.worktree)
    }

    pub fn names(&self) -> Vec<&'static str> {
        let mut out = Vec::new();
        for (on, name) in [
            (self.head, "head"),
            (self.index, "index"),
            (self.refs, "refs"),
            (self.worktree, "worktree"),
        ] {
            if on {
                out.push(name);
            }
        }
        out
    }
}

type Stamp = Option<(u64, i128, u64)>;

fn stamp_of(path: &Path) -> Stamp {
    let meta = std::fs::metadata(path).ok()?;
    let modified = meta
        .modified()
        .ok()
        .and_then(|t| t.duration_since(UNIX_EPOCH).ok())
        .map(|d| d.as_nanos() as i128)
        .unwrap_or(0);
    #[cfg(unix)]
    let inode = {
        use std::os::unix::fs::MetadataExt;
        meta.ino()
    };
    #[cfg(not(unix))]
    let inode = 0;
    Some((meta.len(), modified, inode))
}

/// What HEAD points at: the text of the HEAD file and, for a branch, the
/// commit its ref holds. A commit moves the branch ref but never rewrites HEAD
/// itself, so the file's stamp alone would miss it.
type HeadState = Option<(String, Option<String>)>;

fn packed_ref(common_dir: &Path, name: &str) -> Option<String> {
    let text = std::fs::read_to_string(common_dir.join("packed-refs")).ok()?;
    text.lines().find_map(|line| {
        let (sha, refname) = line.split_once(' ')?;
        (refname == name).then(|| sha.to_string())
    })
}

fn head_state(layout: &Layout) -> HeadState {
    let content = std::fs::read_to_string(Path::new(&layout.git_dir).join("HEAD")).ok()?;
    let content = content.trim().to_string();
    let resolved = content.strip_prefix("ref: ").and_then(|name| {
        let common = Path::new(&layout.common_dir);
        match std::fs::read_to_string(common.join(name)) {
            Ok(sha) => Some(sha.trim().to_string()),
            Err(_) => packed_ref(common, name),
        }
    });
    Some((content, resolved))
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
struct Stamps {
    head: HeadState,
    index: Stamp,
    packed_refs: Stamp,
}

impl Stamps {
    fn read(layout: &Layout) -> Self {
        Self {
            head: head_state(layout),
            index: stamp_of(&Path::new(&layout.git_dir).join("index")),
            packed_refs: stamp_of(&Path::new(&layout.common_dir).join("packed-refs")),
        }
    }

    /// The git-file kinds that moved since `previous`.
    fn diff(&self, previous: &Stamps) -> Kinds {
        Kinds {
            head: self.head != previous.head,
            index: self.index != previous.index,
            refs: self.packed_refs != previous.packed_refs,
            worktree: false,
        }
    }
}

fn walker(root: &Path) -> ignore::WalkBuilder {
    let mut builder = ignore::WalkBuilder::new(root);
    builder
        .hidden(false)
        .follow_links(false)
        .filter_entry(|entry| entry.file_name() != ".git");
    builder
}

/// Non-ignored directories under (and including) `root`, shallow ones first so
/// a budget cut drops the deepest. The bool reports a cut.
pub fn collect_worktree_dirs(root: &Path, budget: usize) -> (Vec<PathBuf>, bool) {
    let mut found: Vec<PathBuf> = Vec::new();
    let mut seen: HashSet<PathBuf> = HashSet::new();
    let mut truncated = false;
    for limit in [Some(SHALLOW_DEPTH), None] {
        let mut builder = walker(root);
        builder.max_depth(limit);
        for entry in builder.build().flatten() {
            if !entry.file_type().is_some_and(|t| t.is_dir()) {
                continue;
            }
            let path = entry.into_path();
            if seen.contains(&path) {
                continue;
            }
            if found.len() >= budget {
                truncated = true;
                break;
            }
            seen.insert(path.clone());
            found.push(path);
        }
        if truncated {
            break;
        }
    }
    (found, truncated)
}

/// `refs` and every directory below it (branch namespaces like `feature/`).
pub fn collect_ref_dirs(common: &Path, budget: usize) -> (BTreeSet<PathBuf>, bool) {
    let mut found = BTreeSet::new();
    let mut stack = vec![common.join("refs")];
    let mut truncated = false;
    while let Some(dir) = stack.pop() {
        if found.len() >= budget {
            truncated = true;
            break;
        }
        let Ok(read) = std::fs::read_dir(&dir) else {
            truncated = true;
            continue;
        };
        found.insert(dir);
        for entry in read {
            let Ok(entry) = entry else {
                truncated = true;
                continue;
            };
            let Ok(kind) = entry.file_type() else {
                truncated = true;
                continue;
            };
            if kind.is_dir() {
                if found.len() + stack.len() >= budget {
                    truncated = true;
                    break;
                }
                stack.push(entry.path());
            }
        }
    }
    (found, truncated)
}

struct RepoWatch {
    layout: Layout,
    subscribers: usize,
    stamps: Stamps,
    worktree_dirs: BTreeSet<PathBuf>,
    ref_dirs: BTreeSet<PathBuf>,
    git_dirs: Vec<PathBuf>,
    ignored: HashSet<PathBuf>,
    truncated: bool,
    editor_dirty: bool,
}

impl RepoWatch {
    fn all_dirs(&self) -> Vec<PathBuf> {
        self.worktree_dirs
            .iter()
            .chain(self.ref_dirs.iter())
            .chain(self.git_dirs.iter())
            .cloned()
            .collect()
    }
}

#[derive(Debug, Serialize, Clone, specta::Type)]
#[serde(rename_all = "camelCase")]
pub struct GitWatchInfo {
    pub watching: bool,
    pub repo: String,
    pub watched_dirs: u32,
    /// The directory budget ran out: changes in deeper directories are missed
    /// and consumers should also refresh on focus.
    pub truncated: bool,
    pub reason: Option<String>,
}

#[derive(Serialize, Clone)]
#[serde(rename_all = "camelCase")]
struct ChangedPayload {
    repo: String,
    kinds: Vec<&'static str>,
    truncated: bool,
}

pub(crate) fn matching_kinds<'a>(
    source_repo: &str,
    kinds: &'a [&'static str],
    subscribed_repo: &str,
    filter: Option<&'a [&'a str]>,
) -> impl Iterator<Item = &'static str> + 'a {
    let matches = source_repo == subscribed_repo;
    kinds
        .iter()
        .copied()
        .filter(move |kind| matches && filter.is_none_or(|allowed| allowed.contains(kind)))
}

#[derive(Default)]
struct Updates {
    paths: HashSet<String>,
    replacements: HashMap<String, Replacement>,
}

enum Msg {
    Subscribe {
        repo: String,
        layout: Layout,
        reply: mpsc::Sender<GitWatchInfo>,
    },
    /// Fire and forget: the caller keeps the subscriber counts, so it never has
    /// to wait on (or guess from) the worker.
    Unsubscribe {
        repo: String,
    },
    Touched(Vec<String>, HashMap<String, Replacement>),
    EditorSaved(PathBuf),
    Shutdown,
}

/// The channel to the worker thread.
trait Link {
    /// `false` when the worker is gone.
    fn send(&self, msg: Msg) -> bool;
    /// Stops the worker and whatever feeds it.
    fn retire(self);
}

struct WorkerLink {
    tx: mpsc::Sender<Msg>,
    tap_id: u64,
    app: AppHandle,
}

impl Link for WorkerLink {
    fn send(&self, msg: Msg) -> bool {
        self.tx.send(msg).is_ok()
    }

    fn retire(self) {
        self.app.state::<FsWatchState>().remove_tap(self.tap_id);
        let _ = self.tx.send(Msg::Shutdown);
    }
}

/// Subscriber counts and the worker, kept together under one lock. Counting
/// and messaging happen in the same critical section, so a subscriber can never
/// be told to a worker that a concurrent release is shutting down, and a worker
/// is shut down only when the counts say nobody is left, never because it was
/// slow to answer.
struct Inner<L: Link> {
    link: Option<L>,
    counts: HashMap<String, usize>,
}

impl<L: Link> Default for Inner<L> {
    fn default() -> Self {
        Self {
            link: None,
            counts: HashMap::new(),
        }
    }
}

impl<L: Link> Inner<L> {
    /// Counts a subscriber and queues its subscription; the answer arrives on
    /// the returned channel.
    fn attach(
        &mut self,
        key: String,
        layout: Layout,
        start: impl FnOnce() -> Result<L>,
    ) -> Result<mpsc::Receiver<GitWatchInfo>> {
        if self.link.is_none() {
            self.link = Some(start()?);
        }
        let (reply, answer) = mpsc::channel();
        let sent = self.link.as_ref().is_some_and(|link| {
            link.send(Msg::Subscribe {
                repo: key.clone(),
                layout,
                reply,
            })
        });
        if !sent {
            // The worker died: forget it and every count that depended on it.
            if let Some(dead) = self.link.take() {
                dead.retire();
            }
            self.counts.clear();
            return Err(GitError::command("git watch", "the watcher stopped"));
        }
        *self.counts.entry(key).or_insert(0) += 1;
        Ok(answer)
    }

    /// Forgets a subscriber the worker refused. The worker holds nothing for
    /// it, so nothing is sent: an `Unsubscribe` could cancel a different
    /// subscription of the same key that the worker did accept.
    fn forget(&mut self, key: &str) {
        let Some(count) = self.counts.get_mut(key) else {
            return;
        };
        *count -= 1;
        if *count == 0 {
            self.counts.remove(key);
        }
        if self.counts.is_empty() {
            if let Some(link) = self.link.take() {
                link.retire();
            }
        }
    }

    /// Drops one subscriber of `key`. A key nobody holds is ignored.
    fn release(&mut self, key: &str) {
        let Some(count) = self.counts.get_mut(key) else {
            return;
        };
        *count -= 1;
        if *count == 0 {
            self.counts.remove(key);
        }
        if let Some(link) = &self.link {
            let _ = link.send(Msg::Unsubscribe {
                repo: key.to_string(),
            });
        }
        if self.counts.is_empty() {
            if let Some(link) = self.link.take() {
                link.retire();
            }
        }
    }
}

#[derive(Default)]
pub struct GitWatchState {
    inner: Mutex<Inner<WorkerLink>>,
}

/// Everything the engine does to the outside world, so its logic runs under
/// test without an application.
trait Host: Send + 'static {
    fn watch(&self, dirs: Vec<PathBuf>) -> std::result::Result<bool, String>;
    fn covers(&self, dir: &Path) -> bool;
    fn unwatch(&self, dirs: &[PathBuf]);
    fn emit(&self, payload: ChangedPayload);
}

struct AppHost(AppHandle);

impl Host for AppHost {
    fn covers(&self, dir: &Path) -> bool {
        self.0.state::<FsWatchState>().covers_dir(dir)
    }

    fn watch(&self, dirs: Vec<PathBuf>) -> std::result::Result<bool, String> {
        self.0.state::<FsWatchState>().watch_dirs(&self.0, dirs)
    }

    fn unwatch(&self, dirs: &[PathBuf]) {
        self.0.state::<FsWatchState>().unwatch_dirs(&self.0, dirs);
    }

    fn emit(&self, payload: ChangedPayload) {
        super::super::scm::watched(&self.0, &payload.repo, &payload.kinds);
        let _ = self.0.emit(EVENT, payload);
    }
}

struct Engine<H: Host> {
    host: H,
    repos: HashMap<String, RepoWatch>,
    /// Work counters (also what the tests assert on).
    rescans: u32,
    resyncs: u32,
}

impl<H: Host> Engine<H> {
    fn subscribe(&mut self, repo: String, layout: Layout) -> GitWatchInfo {
        if let Some(existing) = self.repos.get_mut(&repo) {
            existing.subscribers += 1;
            return info_of(&repo, existing);
        }
        let (worktree, truncated) =
            collect_worktree_dirs(Path::new(&layout.root), MAX_WORKTREE_DIRS);
        let (ref_dirs, refs_truncated) =
            collect_ref_dirs(Path::new(&layout.common_dir), MAX_REF_DIRS);
        let mut git_dirs = vec![PathBuf::from(&layout.git_dir)];
        if layout.common_dir != layout.git_dir {
            git_dirs.push(PathBuf::from(&layout.common_dir));
        }
        let mut watch = RepoWatch {
            stamps: Stamps::default(),
            layout,
            subscribers: 1,
            worktree_dirs: worktree.into_iter().collect(),
            ref_dirs,
            git_dirs,
            ignored: HashSet::new(),
            truncated: truncated || refs_truncated,
            editor_dirty: false,
        };
        match self.host.watch(watch.all_dirs()) {
            Ok(complete) => watch.truncated |= !complete,
            Err(reason) => {
                let mut info = info_of(&repo, &watch);
                info.watching = false;
                info.reason = Some(reason);
                return info;
            }
        }
        if !truncated {
            Self::reconcile_tree(&self.host, &mut watch);
        }
        if !refs_truncated {
            Self::reconcile_refs(&self.host, &mut watch);
        }
        watch.stamps = Stamps::read(&watch.layout);
        let info = info_of(&repo, &watch);
        self.repos.insert(repo, watch);
        info
    }

    fn unsubscribe(&mut self, repo: &str) -> usize {
        if let Some(watch) = self.repos.get_mut(repo) {
            watch.subscribers = watch.subscribers.saturating_sub(1);
            if watch.subscribers == 0 {
                if let Some(watch) = self.repos.remove(repo) {
                    self.host.unwatch(&watch.all_dirs());
                }
            }
        }
        self.repos.len()
    }

    /// Registered directories at or below `prefix`, found by ordering alone.
    fn subtree(dirs: &BTreeSet<PathBuf>, prefix: &Path) -> Vec<PathBuf> {
        dirs.range(prefix.to_path_buf()..)
            .take_while(|d| d.starts_with(prefix))
            .cloned()
            .collect()
    }

    /// Rebuilds the registered set from the tree in one walk: the answer to a
    /// burst too wide to look at directory by directory (a checkout, a
    /// `git clean`, a branch switch).
    fn reconcile_tree(host: &H, watch: &mut RepoWatch) {
        let root = PathBuf::from(&watch.layout.root);
        Self::reconcile_subtrees(
            host,
            watch,
            &BTreeMap::from([(root.as_path(), Replacement::Watching)]),
        );
    }

    fn reconcile_subtrees(host: &H, watch: &mut RepoWatch, roots: &BTreeMap<&Path, Replacement>) {
        let mut added = Vec::new();
        let mut gone = Vec::new();
        let mut previous: Option<&Path> = None;
        for (&root, state) in roots {
            if previous.is_some_and(|parent| root.starts_with(parent)) {
                continue;
            }
            previous = Some(root);
            let old = Self::subtree(&watch.worktree_dirs, root);
            let room = MAX_WORKTREE_DIRS.saturating_sub(watch.worktree_dirs.len() - old.len());
            let (found, truncated) = if state.readable() {
                collect_worktree_dirs(root, room)
            } else {
                (Vec::new(), false)
            };
            watch.truncated |= truncated;
            let now: BTreeSet<PathBuf> = found.into_iter().collect();
            for path in old {
                if !now.contains(&path) {
                    watch.worktree_dirs.remove(&path);
                    gone.push(path);
                }
            }
            for path in now {
                if watch.worktree_dirs.insert(path.clone()) {
                    added.push(path);
                }
            }
        }
        watch
            .ignored
            .retain(|dir| !dir.ancestors().any(|ancestor| roots.contains_key(ancestor)));
        host.unwatch(&gone);
        if !added.is_empty() {
            watch.truncated |= !matches!(host.watch(added), Ok(true));
        }
    }

    /// Keeps the registered directories in step with the tree after `dir`
    /// changed: new non-ignored subdirectories are added, vanished ones
    /// dropped. Only `dir` and its registered children are looked at on disk;
    /// anything deeper is dealt with when its own parent reports, so one touch
    /// costs a number of stats bounded by the width of `dir`, not the size of
    /// the whole watched tree.
    fn rescan(&mut self, repo: &str, dir: &Path) {
        self.rescans += 1;
        let Some(watch) = self.repos.get_mut(repo) else {
            return;
        };
        let directory = |path: &Path| path.symlink_metadata().is_ok_and(|m| m.is_dir());
        let mut gone: Vec<PathBuf> = Vec::new();
        if !directory(dir) {
            gone = Self::subtree(&watch.worktree_dirs, dir);
        } else {
            let children: Vec<PathBuf> = Self::subtree(&watch.worktree_dirs, dir)
                .into_iter()
                .filter(|d| d.parent() == Some(dir))
                .collect();
            for child in children {
                if !directory(&child) {
                    gone.extend(Self::subtree(&watch.worktree_dirs, &child));
                }
            }
        }
        for path in &gone {
            watch.worktree_dirs.remove(path);
        }
        self.host.unwatch(&gone);
        if !watch.worktree_dirs.contains(dir) {
            return;
        }

        let mut candidates: Vec<PathBuf> = Vec::new();
        if let Ok(read) = std::fs::read_dir(dir) {
            for entry in read.flatten() {
                let path = entry.path();
                if entry.file_type().is_ok_and(|t| t.is_dir())
                    && entry.file_name() != ".git"
                    && !watch.worktree_dirs.contains(&path)
                    && !watch.ignored.contains(&path)
                {
                    candidates.push(path);
                }
            }
        }
        Self::discover(&self.host, watch, [(dir, candidates)]);
    }

    fn discover<'a>(
        host: &H,
        watch: &mut RepoWatch,
        groups: impl IntoIterator<Item = (&'a Path, Vec<PathBuf>)>,
    ) -> bool {
        let mut added = Vec::new();
        for (dir, mut candidates) in groups {
            candidates.retain(|path| !watch.worktree_dirs.contains(path));
            if candidates.is_empty() || !watch.worktree_dirs.contains(dir) {
                continue;
            }
            let mut shallow = walker(dir);
            shallow.max_depth(Some(1));
            let visible: HashSet<PathBuf> = shallow
                .build()
                .flatten()
                .filter(|e| e.file_type().is_some_and(|t| t.is_dir()))
                .map(|e| e.into_path())
                .collect();
            for candidate in candidates {
                if !visible.contains(&candidate) {
                    if candidate.symlink_metadata().is_ok_and(|meta| meta.is_dir()) {
                        watch.ignored.insert(candidate);
                    }
                    continue;
                }
                let room = MAX_WORKTREE_DIRS.saturating_sub(watch.worktree_dirs.len());
                if room == 0 {
                    watch.truncated = true;
                    break;
                }
                let (found, cut) = collect_worktree_dirs(&candidate, room);
                watch.truncated |= cut;
                for path in found {
                    if watch.worktree_dirs.insert(path.clone()) {
                        added.push(path);
                    }
                }
            }
        }
        // A bounded ignored-set: forget it rather than grow without limit.
        if watch.ignored.len() > 4096 {
            watch.ignored.clear();
        }
        if added.is_empty() {
            return false;
        }
        watch.truncated |= !matches!(host.watch(added), Ok(true));
        true
    }

    fn reconcile_refs(host: &H, watch: &mut RepoWatch) {
        let (now, truncated) = collect_ref_dirs(Path::new(&watch.layout.common_dir), MAX_REF_DIRS);
        watch.truncated |= truncated;
        let added: Vec<PathBuf> = now.difference(&watch.ref_dirs).cloned().collect();
        let gone: Vec<PathBuf> = watch.ref_dirs.difference(&now).cloned().collect();
        watch.ref_dirs = now;
        host.unwatch(&gone);
        if !added.is_empty() {
            watch.truncated |= !matches!(host.watch(added), Ok(true));
        }
    }

    fn editor_saved(&mut self, parent: &Path) -> bool {
        let Ok(parent) = std::fs::canonicalize(parent) else {
            return false;
        };
        let dir = to_canon(parent);
        let path = Path::new(&dir);
        let mut changed = false;
        for watch in self.repos.values_mut() {
            if classify(&watch.layout, &dir) == Some(DirKind::Worktree)
                && (!watch.worktree_dirs.contains(path)
                    || (watch.truncated && !self.host.covers(path)))
            {
                watch.editor_dirty = true;
                changed = true;
            }
        }
        changed
    }

    fn flush(&mut self, updates: Updates) {
        let repos: Vec<String> = self.repos.keys().cloned().collect();
        for repo in repos {
            let mut kinds = Kinds::default();
            let mut check_git_files = false;
            let mut worktree_dirs: Vec<String> = Vec::new();
            let mut refs_touched = false;
            if let Some(watch) = self.repos.get_mut(&repo) {
                kinds.worktree = std::mem::take(&mut watch.editor_dirty);
                let mut replaced = BTreeMap::new();
                let mut candidates: BTreeMap<&Path, Vec<PathBuf>> = BTreeMap::new();
                for dir in &updates.paths {
                    let replacement = updates.replacements.get(dir).copied();
                    match classify(&watch.layout, dir) {
                        Some(DirKind::GitDir | DirKind::CommonDir) => {
                            watch.truncated |= replacement.is_some_and(Replacement::failed);
                            check_git_files = true;
                        }
                        Some(DirKind::Refs) => {
                            watch.truncated |= replacement.is_some_and(Replacement::failed);
                            refs_touched = true;
                            kinds.refs = true;
                        }
                        Some(DirKind::Worktree) => {
                            // The shared watcher also reports directories only
                            // the explorer watches (an ignored build tree, say):
                            // those are none of this repository's business.
                            let path = Path::new(dir);
                            if !watch.worktree_dirs.contains(path) {
                                if replacement
                                    .is_some_and(|r| r.readable() || r == Replacement::Recheck)
                                    && !watch.ignored.contains(path)
                                {
                                    if let Some(parent) = path.parent() {
                                        candidates.entry(parent).or_default().push(path.to_owned());
                                    }
                                }
                                continue;
                            }
                            kinds.worktree = true;
                            if let Some(status) = replacement.filter(|r| *r != Replacement::Recheck)
                            {
                                watch.truncated |= status.failed();
                                replaced.insert(path, status);
                            } else {
                                worktree_dirs.push(dir.clone());
                            }
                        }
                        None => {}
                    }
                }
                if !replaced.is_empty() {
                    Self::reconcile_subtrees(&self.host, watch, &replaced);
                }
                if !candidates.is_empty() {
                    kinds.worktree |= Self::discover(&self.host, watch, candidates);
                }
            }
            if check_git_files || refs_touched {
                if let Some(watch) = self.repos.get_mut(&repo) {
                    let now = Stamps::read(&watch.layout);
                    let moved = now.diff(&watch.stamps);
                    watch.stamps = now;
                    kinds.head |= moved.head;
                    kinds.index |= moved.index;
                    kinds.refs |= moved.refs;
                    if refs_touched {
                        Self::reconcile_refs(&self.host, watch);
                    }
                }
            }
            if worktree_dirs.len() > MAX_RESCANS_PER_FLUSH {
                self.resyncs += 1;
                if let Some(watch) = self.repos.get_mut(&repo) {
                    Self::reconcile_tree(&self.host, watch);
                }
            } else {
                for dir in worktree_dirs {
                    self.rescan(&repo, Path::new(&dir));
                }
            }
            if !kinds.is_empty() {
                self.host.emit(ChangedPayload {
                    repo: repo.clone(),
                    kinds: kinds.names(),
                    truncated: self.repos[&repo].truncated,
                });
            }
        }
    }
}

fn info_of(repo: &str, watch: &RepoWatch) -> GitWatchInfo {
    GitWatchInfo {
        watching: true,
        repo: repo.to_string(),
        watched_dirs: watch.all_dirs().len() as u32,
        truncated: watch.truncated,
        reason: None,
    }
}

fn run_worker(app: AppHandle, rx: mpsc::Receiver<Msg>) {
    let mut engine = Engine {
        host: AppHost(app),
        repos: HashMap::new(),
        rescans: 0,
        resyncs: 0,
    };
    let mut pending = Updates::default();
    let mut window_start: Option<Instant> = None;
    loop {
        let timeout = match window_start {
            None => Duration::from_secs(3600),
            Some(start) => COALESCE.min(MAX_WINDOW.saturating_sub(start.elapsed())),
        };
        match rx.recv_timeout(timeout) {
            Ok(Msg::Subscribe {
                repo,
                layout,
                reply,
            }) => {
                let _ = reply.send(engine.subscribe(repo, layout));
            }
            Ok(Msg::Unsubscribe { repo }) => {
                engine.unsubscribe(&repo);
            }
            Ok(Msg::Touched(dirs, replacements)) => {
                window_start.get_or_insert_with(Instant::now);
                pending.paths.extend(dirs);
                pending.replacements.extend(replacements);
            }
            Ok(Msg::EditorSaved(parent)) => {
                if engine.editor_saved(&parent) {
                    window_start.get_or_insert_with(Instant::now);
                }
            }
            Ok(Msg::Shutdown) | Err(RecvTimeoutError::Disconnected) => {
                let repos: Vec<String> = engine.repos.keys().cloned().collect();
                for repo in repos {
                    while engine.repos.contains_key(&repo) {
                        engine.unsubscribe(&repo);
                    }
                }
                return;
            }
            Err(RecvTimeoutError::Timeout) => {
                if window_start.take().is_some() {
                    engine.flush(std::mem::take(&mut pending));
                }
            }
        }
        if window_start.is_some_and(|s| s.elapsed() >= MAX_WINDOW) {
            engine.flush(std::mem::take(&mut pending));
            window_start = None;
        }
    }
}

fn layout_for(repo: &crate::modules::git::utils::ResolvedGitDirectory) -> Result<Layout> {
    let git = git_dir(repo)?;
    let common = common_dir(repo)?;
    let canon = |p: PathBuf| std::fs::canonicalize(&p).unwrap_or(p);
    Ok(Layout {
        root: to_canon(&repo.local_path),
        git_dir: to_canon(canon(git)),
        common_dir: to_canon(canon(common)),
    })
}

impl GitWatchState {
    pub(crate) fn editor_saved(&self, path: &Path) {
        if let (Some(parent), Some(link)) = (path.parent(), self.lock().link.as_ref()) {
            let _ = link.send(Msg::EditorSaved(parent.to_owned()));
        }
    }

    fn start_worker(app: &AppHandle) -> Result<WorkerLink> {
        let (tx, rx) = mpsc::channel::<Msg>();
        let tap_tx = Mutex::new(tx.clone());
        let tap_id = app
            .state::<FsWatchState>()
            .add_tap(Arc::new(move |dirs, replacements| {
                if let Ok(tx) = tap_tx.lock() {
                    let _ = tx.send(Msg::Touched(dirs.to_vec(), replacements.clone()));
                }
            }));
        let worker_app = app.clone();
        if let Err(e) = std::thread::Builder::new()
            .name("terax-git-watch".into())
            .stack_size(512 * 1024)
            .spawn(move || run_worker(worker_app, rx))
        {
            app.state::<FsWatchState>().remove_tap(tap_id);
            return Err(GitError::Io(e));
        }
        Ok(WorkerLink {
            tx,
            tap_id,
            app: app.clone(),
        })
    }

    fn lock(&self) -> std::sync::MutexGuard<'_, Inner<WorkerLink>> {
        self.inner.lock().unwrap_or_else(|e| e.into_inner())
    }

    pub fn subscribe(
        &self,
        app: &AppHandle,
        registry: &WorkspaceRegistry,
        repo_root: &str,
        workspace: &WorkspaceEnv,
    ) -> Result<GitWatchInfo> {
        let repo = open_worktree(registry, repo_root, workspace)?;
        let key = repo.git_path.clone();
        if workspace.is_wsl() {
            return Ok(GitWatchInfo {
                watching: false,
                repo: key,
                watched_dirs: 0,
                truncated: false,
                reason: Some("wsl-unsupported".into()),
            });
        }
        let layout = layout_for(&repo)?;
        let answer = self
            .lock()
            .attach(key.clone(), layout, || Self::start_worker(app))?;
        // Waited for outside the lock, so a slow registration blocks nobody.
        match answer.recv_timeout(SUBSCRIBE_TIMEOUT) {
            Ok(info) if info.watching => Ok(info),
            Ok(refused) => {
                self.lock().forget(&key);
                Ok(refused)
            }
            Err(_) => {
                // The subscription is still queued; releasing queues its undo
                // right behind it.
                self.lock().release(&key);
                Err(GitError::command("git watch", "the watcher did not answer"))
            }
        }
    }

    /// Releases one subscription by the `repo` key `subscribe` returned. It
    /// touches no repository, so it works after the worktree is gone.
    pub fn unsubscribe(&self, key: &str) {
        self.lock().release(key);
    }
}

#[cfg(test)]
#[path = "tests/watch.rs"]
mod tests;

#[cfg(test)]
#[path = "tests/scm_watch.rs"]
mod scm_tests;
