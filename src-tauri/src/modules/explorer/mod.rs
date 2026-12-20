mod commands;

pub use commands::*;

use std::collections::{BTreeMap, BTreeSet, HashMap, VecDeque};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicUsize, Ordering::AcqRel, Ordering::Acquire};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};

use tauri::{AppHandle, Manager};
use terax_state::explorer::{self as model, Explorer, GitCode};
use terax_state::{Change, Entities};

use super::fs::watch::{prepare_dirs, FsWatchState};
use super::fs::{self, to_canon};
use super::state_stream::StateStream;
use super::workspace::{resolve_path, WorkspaceEnv, WorkspaceRegistry};

const CACHE_LIMIT: usize = 8;

#[derive(Default)]
pub struct ExplorerState {
    registry: Mutex<Registry>,
}

#[derive(Default)]
struct Registry {
    roots: HashMap<String, Registration>,
    next_root_id: u64,
    active_roots: usize,
    recent: VecDeque<String>,
    clipboard: HashMap<String, Arc<Clipboard>>,
}

struct Clipboard {
    root: PathBuf,
    entries: Vec<PathBuf>,
}

struct Registration {
    root: Arc<Root>,
    space_id: String,
}

struct Root {
    id: String,
    owner: String,
    display: String,
    canonical: PathBuf,
    workspace: WorkspaceEnv,
    demand: AtomicUsize,
    pending: Mutex<Pending>,
    session: Mutex<Session>,
}

struct Session {
    tree: Explorer,
    armed: BTreeMap<String, PathBuf>,
    active: bool,
    repo: Option<String>,
    tried_repo: bool,
    git_marker_present: bool,
}

impl Session {
    fn finish_repo_discovery(&mut self, needed: bool, repo: Option<String>) -> Option<String> {
        if needed {
            self.repo = repo;
            None
        } else {
            self.tried_repo = false;
            repo
        }
    }
}

#[derive(Default)]
struct Pending {
    running: bool,
    resync: bool,
    repo_sync: bool,
    refresh_git: bool,
    ignore_rules: BTreeSet<String>,
    touched: BTreeSet<String>,
    git: BTreeMap<String, BTreeMap<String, GitCode>>,
}

fn lock<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(PoisonError::into_inner)
}

fn topic_root(topic: &str) -> Option<&str> {
    let id = topic.strip_prefix("explorer:")?;
    let id = id.strip_suffix(":meta").unwrap_or(id);
    (!id.is_empty() && !id.contains(':')).then_some(id)
}

impl ExplorerState {
    fn get(&self, id: &str, owner: &str) -> Result<Arc<Root>, String> {
        let mut registry = lock(&self.registry);
        let root = registry
            .roots
            .get(id)
            .filter(|registration| registration.root.owner == owner)
            .map(|registration| registration.root.clone())
            .ok_or_else(|| "unknown explorer root".to_owned())?;
        registry.touch(id);
        Ok(root)
    }
}

fn ignore_affects(dir: &str, rules: &BTreeSet<String>) -> bool {
    rules
        .iter()
        .any(|root| model::relative_to(dir, root).is_some())
}

fn watch_changed(app: &AppHandle, paths: &[String], ignore_rules: &[String]) {
    let state = app.state::<ExplorerState>();
    let roots = lock(&state.registry)
        .roots
        .values()
        .filter(|entry| entry.root.demand.load(Acquire) > 0)
        .map(|entry| entry.root.clone())
        .collect::<Vec<_>>();
    for root in roots {
        let base = to_canon(&root.canonical);
        let touched = paths
            .iter()
            .filter(|path| model::relative_to(path, &base).is_some())
            .cloned()
            .collect::<Vec<_>>();
        let ignores = ignore_rules
            .iter()
            .filter(|path| {
                model::relative_to(path, &base).is_some()
                    || model::relative_to(&base, path).is_some()
            })
            .cloned()
            .collect::<Vec<_>>();
        if !touched.is_empty() || !ignores.is_empty() {
            root.queue(app, |pending| {
                pending.touched.extend(touched);
                pending.ignore_rules.extend(ignores);
            });
        }
    }
}

impl Registry {
    fn find(
        &self,
        owner: &str,
        space_id: &str,
        display: &str,
        canonical: &Path,
        workspace: &WorkspaceEnv,
    ) -> Option<String> {
        self.roots
            .values()
            .find(|item| {
                item.root.owner == owner
                    && item.space_id == space_id
                    && item.root.display == display
                    && item.root.canonical == canonical
                    && same_workspace(&item.root.workspace, workspace)
            })
            .map(|item| item.root.id.clone())
    }

    fn touch(&mut self, id: &str) {
        self.recent.retain(|previous| previous != id);
        self.recent.push_back(id.to_owned());
    }

    fn expired(&self, owner: &str) -> Vec<String> {
        let mut inactive = 0;
        self.recent
            .iter()
            .rev()
            .filter(|id| {
                self.roots.get(*id).is_some_and(|item| {
                    if item.root.owner != owner || item.root.demand.load(Acquire) > 0 {
                        return false;
                    }
                    inactive += 1;
                    inactive > CACHE_LIMIT
                })
            })
            .cloned()
            .collect()
    }

    fn evict(&mut self, app: &AppHandle, owner: &str) {
        for id in self.expired(owner) {
            self.remove(app, &id);
        }
    }

    fn active_edge(&mut self, active: bool) -> Option<bool> {
        if active {
            self.active_roots += 1;
            (self.active_roots == 1).then_some(true)
        } else {
            self.active_roots = self.active_roots.saturating_sub(1);
            (self.active_roots == 0).then_some(false)
        }
    }

    fn sync_tap(&mut self, app: &AppHandle, active: bool) {
        if let Some(install) = self.active_edge(active) {
            app.state::<FsWatchState>()
                .set_listing_tap(install.then_some(watch_changed));
        }
    }

    fn remove(&mut self, app: &AppHandle, id: &str) {
        let Some(item) = self.roots.remove(id) else {
            return;
        };
        self.recent.retain(|entry| entry != id);
        let stream = app.state::<StateStream>();
        stream.remove_topic(&item.root.topic());
        stream.remove_topic(&item.root.meta_topic());
        if item.root.demand.swap(0, AcqRel) > 0 {
            self.sync_tap(app, false);
            item.root.queue(app, |pending| pending.resync = true);
        }
    }
}

pub fn set_subscribed(app: &AppHandle, topic: &str, owner: &str, subscribed: bool) -> bool {
    let Some(id) = topic_root(topic) else {
        return false;
    };
    let state = app.state::<ExplorerState>();
    let mut registry = lock(&state.registry);
    let Some(item) = registry.roots.get(id) else {
        return !subscribed;
    };
    if subscribed && item.root.owner != owner {
        return false;
    }
    let root = item.root.clone();
    let edge = if subscribed {
        root.demand.fetch_add(1, AcqRel) == 0
    } else {
        root.demand
            .try_update(AcqRel, Acquire, |n| n.checked_sub(1))
            .ok()
            == Some(1)
    };
    if edge {
        registry.sync_tap(app, subscribed);
        root.queue(app, |pending| pending.resync = true);
    }
    registry.touch(id);
    registry.evict(app, owner);
    true
}

pub fn close_window(app: &AppHandle, owner: &str) {
    let state = app.state::<ExplorerState>();
    let mut registry = lock(&state.registry);
    registry.clipboard.remove(owner);
    let empty = registry
        .roots
        .iter()
        .filter(|(_, item)| item.root.owner == owner)
        .map(|(id, _)| id.clone())
        .collect::<Vec<_>>();
    for id in empty {
        registry.remove(app, &id);
    }
}

fn same_workspace(a: &WorkspaceEnv, b: &WorkspaceEnv) -> bool {
    match (a, b) {
        (WorkspaceEnv::Local, WorkspaceEnv::Local) => true,
        (WorkspaceEnv::Wsl { distro: a }, WorkspaceEnv::Wsl { distro: b }) => a == b,
        _ => false,
    }
}

pub(crate) fn update_git(
    app: &AppHandle,
    repo_id: &str,
    repo_root: &str,
    workspace: &WorkspaceEnv,
    files: &BTreeMap<String, terax_state::scm::ScmFile>,
) {
    let state = app.state::<ExplorerState>();
    let roots = lock(&state.registry)
        .roots
        .values()
        .filter(|item| {
            item.root.demand.load(Acquire) > 0 && same_workspace(&item.root.workspace, workspace)
        })
        .map(|item| item.root.clone())
        .collect::<Vec<_>>();
    let repo = resolve_path(repo_root, workspace);
    let canonical = std::fs::canonicalize(&repo).unwrap_or(repo);
    let statuses = model::build_status_map(files.iter().map(|(path, file)| {
        (
            path.as_str(),
            model::status_code(
                &file.index_status,
                &file.worktree_status,
                file.unstaged,
                file.untracked,
            ),
        )
    }));
    for root in roots {
        if !root.canonical.starts_with(&canonical) && !canonical.starts_with(&root.canonical) {
            continue;
        }
        let statuses = statuses
            .iter()
            .filter_map(|(path, status)| {
                let absolute = canonical.join(path);
                let relative = absolute.strip_prefix(&root.canonical).ok()?;
                let relative = to_canon(relative);
                let display = if relative.is_empty() {
                    root.display.clone()
                } else {
                    model::join_path(&root.display, &relative)
                };
                Some((display, *status))
            })
            .collect();
        root.queue(app, |pending| {
            drop(pending.git.insert(repo_id.to_owned(), statuses))
        });
    }
}

impl Root {
    fn new(
        id: String,
        owner: String,
        display: String,
        canonical: PathBuf,
        workspace: WorkspaceEnv,
        tree: Explorer,
    ) -> Self {
        Self {
            id,
            owner,
            display,
            canonical,
            workspace,
            demand: AtomicUsize::new(0),
            pending: Mutex::new(Pending::default()),
            session: Mutex::new(Session {
                tree,
                armed: BTreeMap::new(),
                active: false,
                repo: None,
                tried_repo: false,
                git_marker_present: false,
            }),
        }
    }

    fn topic(&self) -> String {
        format!("explorer:{}", self.id)
    }
    fn meta_topic(&self) -> String {
        format!("explorer:{}:meta", self.id)
    }

    fn queue(self: &Arc<Self>, app: &AppHandle, update: impl FnOnce(&mut Pending)) {
        let mut pending = lock(&self.pending);
        update(&mut pending);
        if pending.running {
            return;
        }
        pending.running = true;
        let root = self.clone();
        let app = app.clone();
        std::mem::drop(tauri::async_runtime::spawn_blocking(move || {
            root.drain(&app)
        }));
    }

    fn drain(&self, app: &AppHandle) {
        loop {
            let (resync, refresh_git, touched, ignore_rules, git) = {
                let mut pending = lock(&self.pending);
                if !pending.resync
                    && !pending.repo_sync
                    && pending.touched.is_empty()
                    && pending.ignore_rules.is_empty()
                    && pending.git.is_empty()
                {
                    pending.running = false;
                    return;
                }
                pending.repo_sync = false;
                (
                    std::mem::take(&mut pending.resync),
                    std::mem::take(&mut pending.refresh_git),
                    std::mem::take(&mut pending.touched),
                    std::mem::take(&mut pending.ignore_rules),
                    std::mem::take(&mut pending.git),
                )
            };
            let mut session = lock(&self.session);
            let active = self.demand.load(Acquire) > 0;
            let mut delta = Entities::default();
            let before = session.tree.meta.clone();
            if !active {
                session.active = false;
                self.sync_watches(app, &mut session);
                drop(session);
                self.sync_repo(app, false);
                continue;
            }
            if resync || !session.active {
                session.active = true;
                self.sync_watches(app, &mut session);
                let dirs = session
                    .tree
                    .loaded_dirs()
                    .chain(session.tree.watched_dirs())
                    .map(str::to_owned)
                    .collect();
                self.refresh_dirs(app, &mut session, dirs, &mut delta);
            } else {
                let mut dirs: BTreeSet<_> = session
                    .armed
                    .iter()
                    .filter(|(_, path)| touched.contains(&to_canon(path)))
                    .map(|(raw, _)| raw.clone())
                    .collect();
                if session.tree.meta.preferences.git_decorations && !ignore_rules.is_empty() {
                    dirs.extend(session.tree.loaded_dirs().filter_map(|dir| {
                        let canonical =
                            session.armed.get(dir).cloned().or_else(|| {
                                resolve_path(dir, &self.workspace).canonicalize().ok()
                            })?;
                        ignore_affects(&to_canon(canonical), &ignore_rules).then(|| dir.to_owned())
                    }));
                }
                self.refresh_dirs(app, &mut session, dirs, &mut delta);
            }
            if session.tree.meta.preferences.git_decorations
                && (resync || touched.contains(&to_canon(&self.canonical)))
            {
                let marker = self.canonical.join(".git").exists();
                if marker != session.git_marker_present {
                    session.git_marker_present = marker;
                    session.tried_repo = false;
                    if let Some(repo) = session.repo.take() {
                        super::scm::unsubscribe_decorations(app, &repo, &self.owner);
                    }
                    session.tree.set_git(BTreeMap::new(), &mut delta);
                }
            }
            let mut git = git;
            if let Some(status) = session.repo.as_ref().and_then(|repo| git.remove(repo)) {
                session.tree.set_git(status, &mut delta);
            }
            self.publish(app, &session, delta, session.tree.meta != before);
            drop(session);
            self.sync_repo(app, refresh_git);
        }
    }

    fn publish(&self, app: &AppHandle, session: &Session, delta: Entities, meta: bool) {
        let state = app.state::<ExplorerState>();
        let registry = lock(&state.registry);
        // An in-flight load of an evicted root may finish after another window
        // opens the same ID. It cannot publish into that registration.
        if !registry
            .roots
            .get(&self.id)
            .is_some_and(|item| std::ptr::eq(Arc::as_ptr(&item.root), self))
        {
            return;
        }
        let stream = app.state::<StateStream>();
        let topic = self.topic();
        let meta_topic = self.meta_topic();
        let entries = (!delta.upsert.is_empty() || !delta.remove.is_empty())
            .then_some((topic.as_str(), Change::Entities(delta)));
        let meta = meta.then(|| {
            (
                meta_topic.as_str(),
                Change::Replace(
                    serde_json::to_value(&session.tree.meta).expect("Explorer meta serializes"),
                ),
            )
        });
        stream.publish_batch(entries.into_iter().chain(meta));
    }

    fn sync_repo(&self, app: &AppHandle, refresh_git: bool) {
        let mut session = lock(&self.session);
        if !self.needs_git(&session) {
            session.tried_repo = false;
            if let Some(repo) = session.repo.take() {
                drop(session);
                super::scm::unsubscribe_decorations(app, &repo, &self.owner);
            }
            return;
        }
        if session.tried_repo {
            if refresh_git {
                if let Some(repo) = session.repo.clone() {
                    drop(session);
                    super::scm::refresh_decorations(app, &repo, &self.owner);
                    return;
                }
                session.tried_repo = false;
            } else {
                return;
            }
        }
        session.tried_repo = true;
        drop(session);
        let repo =
            super::scm::subscribe_decorations(app, &self.display, &self.workspace, &self.owner)
                .unwrap_or_else(|error| {
                    log::debug!("explorer git discovery failed: {error}");
                    None
                });
        let mut session = lock(&self.session);
        let needed = self.needs_git(&session);
        if let Some(repo) = session.finish_repo_discovery(needed, repo) {
            drop(session);
            super::scm::unsubscribe_decorations(app, &repo, &self.owner);
        }
    }

    fn needs_git(&self, session: &Session) -> bool {
        self.demand.load(Acquire) > 0
            && session.active
            && session.tree.meta.preferences.git_decorations
    }

    fn sync_watches(&self, app: &AppHandle, session: &mut Session) {
        let desired = if session.active {
            session
                .tree
                .watched_dirs()
                .map(str::to_owned)
                .collect::<BTreeSet<_>>()
        } else {
            BTreeSet::new()
        };
        let mut removed = Vec::new();
        session.armed.retain(|path, canonical| {
            if desired.contains(path) {
                return true;
            }
            removed.push(canonical.clone());
            false
        });
        let watcher = app.state::<FsWatchState>();
        watcher.unwatch_dirs(app, &removed);
        let registry = app.state::<WorkspaceRegistry>();
        let additions = desired
            .into_iter()
            .filter(|path| !session.armed.contains_key(path))
            .filter_map(|path| {
                let canonical =
                    prepare_dirs(&registry, &self.workspace, vec![path.clone()]).pop()?;
                canonical
                    .starts_with(&self.canonical)
                    .then_some((path, canonical))
            })
            .collect::<Vec<_>>();
        if watcher
            .watch_dirs(
                app,
                additions
                    .iter()
                    .map(|(_, canonical)| canonical.clone())
                    .collect(),
            )
            .is_ok()
        {
            session.armed.extend(additions);
        }
    }

    fn refresh_dirs(
        &self,
        app: &AppHandle,
        session: &mut Session,
        dirs: BTreeSet<String>,
        delta: &mut Entities,
    ) {
        let preferences = session.tree.meta.preferences;
        for dir in dirs {
            if !session.tree.is_directory(&dir) {
                continue;
            }
            let listing = self
                .authorize_dir(app, &dir)
                .and_then(|canonical| {
                    fs::tree::read_dir_unsorted(
                        &canonical,
                        preferences.show_hidden,
                        preferences.git_decorations,
                    )
                })
                .map(|entries| {
                    entries
                        .into_iter()
                        .map(|entry| model::Entry {
                            name: entry.name,
                            kind: entry.kind,
                            gitignored: entry.gitignored,
                            size: entry.size,
                            mtime: entry.mtime,
                        })
                        .collect()
                });
            session.tree.reconcile(&dir, listing, delta);
        }
        self.sync_watches(app, session);
    }

    fn authorize_dir(&self, app: &AppHandle, dir: &str) -> Result<PathBuf, String> {
        let canonical = std::fs::canonicalize(resolve_path(dir, &self.workspace))
            .map_err(|error| error.to_string())?;
        if canonical.starts_with(&self.canonical)
            && app.state::<WorkspaceRegistry>().is_authorized(&canonical)
        {
            Ok(canonical)
        } else {
            Err("directory is outside the authorized explorer root".into())
        }
    }

    fn refresh_paths(&self, app: &AppHandle, dirs: impl IntoIterator<Item = String>) {
        self.refresh_with(app, |_| dirs.into_iter().collect());
    }

    fn refresh_with(&self, app: &AppHandle, targets: impl FnOnce(&Explorer) -> BTreeSet<String>) {
        let mut session = lock(&self.session);
        if !session.active {
            return;
        }
        let dirs = targets(&session.tree);
        let before = session.tree.meta.clone();
        let mut delta = Entities::default();
        self.refresh_dirs(app, &mut session, dirs, &mut delta);
        self.publish(app, &session, delta, session.tree.meta != before);
    }

    fn set_preferences(self: &Arc<Self>, app: &AppHandle, preferences: model::Preferences) {
        let mut session = lock(&self.session);
        let mut delta = Entities::default();
        let refresh_git =
            preferences.git_decorations && !session.tree.meta.preferences.git_decorations;
        if !session.tree.set_preferences(preferences, &mut delta) {
            return;
        }
        if session.active {
            let dirs = session.tree.loaded_dirs().map(str::to_owned).collect();
            self.refresh_dirs(app, &mut session, dirs, &mut delta);
        }
        self.publish(app, &session, delta, true);
        self.queue(app, |pending| {
            pending.repo_sync = true;
            pending.refresh_git |= refresh_git;
        });
    }

    fn parent(&self, path: &str) -> String {
        model::parent_dir(
            path,
            cfg!(windows) && !self.workspace.is_wsl(),
            &self.display,
        )
        .to_owned()
    }
}

#[cfg(test)]
#[path = "tests/lifecycle.rs"]
mod tests;
