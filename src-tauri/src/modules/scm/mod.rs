use std::collections::{HashMap, HashSet};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::time::{Duration, Instant};

use serde::Serialize;
use tauri::{AppHandle, Manager, State, Webview};
use terax_state::scm::{
    RefreshMode, RefreshQueue, RemoteAction, RepositoryTargets, ScmModel, ScmSummary,
};
use terax_state::{Change, Entities};
use tokio::sync::Notify;

use super::git::operations;
use super::git::types::{GitRepoInfo, GitStatusSnapshot};
use super::git::utils::authorized_repo_root;
use super::git::watch::{matching_kinds, GitWatchState};
use super::state_stream::StateStream;
use super::workspace::{WorkspaceEnv, WorkspaceRegistry};

#[derive(Clone, Serialize, specta::Type)]
#[serde(rename_all = "camelCase")]
pub struct ScmTopics {
    repo_id: String,
    repo_root: String,
    summary_topic: String,
    files_topic: String,
}

#[derive(Default)]
pub struct ScmState {
    active_repos: AtomicUsize,
    inner: Mutex<Registry>,
}

#[derive(Default)]
struct Registry {
    next_id: u64,
    repos: HashMap<String, Arc<Repository>>,
    ids: HashMap<(Option<String>, String), String>,
    targets: HashMap<String, RepositoryTargets>,
}

impl Registry {
    fn pinned_root(&self, window: &str, space_id: &str, workspace_key: &str) -> Option<String> {
        let id = self.targets.get(window)?.get(space_id, workspace_key)?;
        self.repos.get(id).map(|repo| repo.topics.repo_root.clone())
    }
}

struct Repository {
    topics: ScmTopics,
    workspace: WorkspaceEnv,
    opened: Instant,
    ready: Notify,
    live: Mutex<Live>,
}

#[derive(Default)]
struct Live {
    model: ScmModel,
    queue: RefreshQueue,
    generation: u64,
    touched: Option<Instant>,
    windows: HashSet<String>,
    topics: HashMap<String, usize>,
    decorations: HashMap<String, usize>,
    decorations_pending: bool,
    running: bool,
    watch_attempts: usize,
    watch_due: Duration,
    fetching: bool,
    watch_key: Option<String>,
    remote_result: Option<(Instant, Result<(), String>)>,
}

impl Live {
    fn request_decorations(&mut self, now: Duration, follow_up: bool) {
        self.decorations_pending = true;
        self.queue.request(now, RefreshMode::Local, follow_up);
    }

    fn record_remote(&mut self, completed: Instant, result: Result<(), String>) {
        if self
            .remote_result
            .as_ref()
            .is_none_or(|(previous, _)| completed >= *previous)
        {
            self.remote_result = Some((completed, result));
        }
    }

    fn retry_watch(&mut self, now: Duration) {
        if let Some(delay) = WATCH_RETRIES.get(self.watch_attempts.saturating_sub(1)) {
            self.watch_due = now + *delay;
        }
    }

    fn watch_due(&self) -> Option<Duration> {
        (self.watch_key.is_none() && self.watch_attempts <= WATCH_RETRIES.len())
            .then_some(self.watch_due)
    }

    fn registered(&mut self, key: String, now: Duration) {
        self.watch_key = Some(key);
        if self.watch_attempts > 1 {
            self.queue.request(now, RefreshMode::Local, false);
        }
    }

    fn can_fetch(&self, generation: u64, now: Duration, mode: RefreshMode) -> bool {
        self.generation == generation
            && !self.topics.is_empty()
            && !self.fetching
            && self.queue.should_fetch(now, mode, true)
    }

    fn claim_fetch(&mut self, generation: u64, now: Duration, mode: RefreshMode) -> bool {
        if !self.can_fetch(generation, now, mode) {
            return false;
        }
        self.fetching = true;
        true
    }

    fn active(&self) -> bool {
        !self.topics.is_empty() || !self.decorations.is_empty()
    }

    fn active_in(&self, label: &str) -> bool {
        self.topics.contains_key(label) || self.decorations.contains_key(label)
    }
}

fn lock<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(PoisonError::into_inner)
}

const MAX_REPOSITORIES: usize = 256;
const WATCH_RETRIES: &[Duration] = &[Duration::from_secs(1), Duration::from_secs(4)];

fn workspace_key(workspace: &WorkspaceEnv) -> Option<String> {
    match workspace {
        WorkspaceEnv::Local => None,
        WorkspaceEnv::Wsl { distro } => Some(distro.clone()),
    }
}

fn repo_key(root: &str, workspace: &WorkspaceEnv) -> (Option<String>, String) {
    (workspace_key(workspace), root.to_owned())
}

fn find_topic(topic: &str) -> Option<&str> {
    let key = topic.strip_prefix("git:")?;
    Some(key.strip_suffix(":files").unwrap_or(key))
}

impl ScmState {
    fn get(&self, id: &str) -> Option<Arc<Repository>> {
        lock(&self.inner).repos.get(id).cloned()
    }

    fn register(
        &self,
        app: &AppHandle,
        info: GitRepoInfo,
        workspace: WorkspaceEnv,
        window: &str,
        decorations: bool,
    ) -> Result<Arc<Repository>, String> {
        let mut inner = lock(&self.inner);
        let key = repo_key(&info.repo_root, &workspace);
        if let Some(repo) = inner.ids.get(&key).and_then(|id| inner.repos.get(id)) {
            mark_registered(app, repo, window, decorations);
            return Ok(repo.clone());
        }

        let state = app.state::<StateStream>();
        if inner.repos.len() >= MAX_REPOSITORIES {
            let oldest = inner
                .repos
                .values()
                .filter_map(|repo| {
                    let live = lock(&repo.live);
                    if live.active()
                        || live.running
                        || live.fetching
                        || inner
                            .targets
                            .values()
                            .any(|targets| targets.has_pin(&repo.topics.repo_id))
                    {
                        return None;
                    }
                    Some((live.touched, repo.clone()))
                })
                .min_by_key(|(touched, _)| *touched);
            let Some((_, repo)) = oldest else {
                return Err("too many SCM repositories are in use".into());
            };
            inner
                .ids
                .remove(&repo_key(&repo.topics.repo_root, &repo.workspace));
            inner.repos.remove(&repo.topics.repo_id);
            state.remove_topic(&repo.topics.summary_topic);
            state.remove_topic(&repo.topics.files_topic);
        }

        inner.next_id += 1;
        let repo_id = format!("r{}", inner.next_id);
        let topics = ScmTopics {
            summary_topic: format!("git:{repo_id}"),
            files_topic: format!("git:{repo_id}:files"),
            repo_root: info.repo_root.clone(),
            repo_id: repo_id.clone(),
        };
        let model = ScmModel::opened(summary_from_info(info));
        publish_summary(&state, &topics, &model);
        let repo = Arc::new(Repository {
            topics,
            workspace,
            opened: Instant::now(),
            ready: Notify::new(),
            live: Mutex::new(Live {
                model,
                touched: Some(Instant::now()),
                ..Live::default()
            }),
        });
        inner.ids.insert(key, repo_id.clone());
        inner.repos.insert(repo_id, repo.clone());
        mark_registered(app, &repo, window, decorations);
        Ok(repo)
    }
}

pub(super) fn summary_from_info(info: GitRepoInfo) -> ScmSummary {
    ScmSummary {
        repo_root: info.repo_root,
        branch: info.branch,
        upstream: info.upstream,
        ahead: 0,
        behind: 0,
        is_detached: info.is_detached,
        is_loading: true,
        truncated: false,
        changed_count: 0,
        added: 0,
        removed: 0,
        staged_count: 0,
        unstaged_count: 0,
        local_error: None,
        last_remote_error: None,
    }
}

fn mark_registered(app: &AppHandle, repo: &Arc<Repository>, window: &str, decorations: bool) {
    if decorations {
        change_interest(app, repo.clone(), window, true, true);
    } else {
        let mut live = lock(&repo.live);
        live.touched = Some(Instant::now());
        live.windows.insert(window.into());
    }
}

pub fn set_subscribed(app: &AppHandle, topic: &str, label: &str, subscribed: bool) -> bool {
    let state = app.state::<ScmState>();
    let inner = lock(&state.inner);
    let Some(repo) = find_topic(topic).and_then(|id| inner.repos.get(id)) else {
        return false;
    };
    if !lock(&repo.live).windows.contains(label) {
        return false;
    }
    change_interest(app, repo.clone(), label, false, subscribed);
    true
}

pub fn close_window(app: &AppHandle, label: &str) {
    let state = app.state::<ScmState>();
    let mut inner = lock(&state.inner);
    inner.targets.remove(label);
    for repo in inner.repos.values() {
        let mut live = lock(&repo.live);
        live.windows.remove(label);
        live.queue.cancel_focus(label);
    }
}

pub fn subscribe_decorations(
    app: &AppHandle,
    cwd: &str,
    workspace: &WorkspaceEnv,
    owner: &str,
) -> Result<Option<String>, String> {
    let registry = app.state::<WorkspaceRegistry>();
    let Some(info) = operations::resolve_repo(&registry, cwd, workspace).map_err(String::from)?
    else {
        return Ok(None);
    };
    let repo = app
        .state::<ScmState>()
        .register(app, info, workspace.clone(), owner, true)?;
    Ok(Some(repo.topics.repo_id.clone()))
}

pub(super) fn refresh_decorations(app: &AppHandle, repo_id: &str, owner: &str) {
    if let Some(repo) = app.state::<ScmState>().get(repo_id) {
        let mut live = lock(&repo.live);
        if live.decorations.contains_key(owner) {
            live.request_decorations(repo.opened.elapsed(), true);
            repo.ready.notify_one();
        }
    }
}

pub fn unsubscribe_decorations(app: &AppHandle, repo_id: &str, owner: &str) {
    let state = app.state::<ScmState>();
    let inner = lock(&state.inner);
    if let Some(repo) = inner.repos.get(repo_id) {
        change_interest(app, repo.clone(), owner, true, false);
    }
}

fn change_interest(
    app: &AppHandle,
    repo: Arc<Repository>,
    label: &str,
    decorations: bool,
    subscribe: bool,
) {
    let mut live = lock(&repo.live);
    live.touched = Some(Instant::now());
    let was_active = live.active();
    let windows = if decorations {
        &mut live.decorations
    } else {
        &mut live.topics
    };
    if subscribe {
        *windows.entry(label.into()).or_default() += 1;
    } else if let Some(count) = windows.get_mut(label) {
        *count -= 1;
        if *count == 0 {
            windows.remove(label);
        }
    }
    if !live.active_in(label) {
        live.queue.cancel_focus(label);
    }
    let active = live.active();
    if was_active != active {
        live.generation += 1;
    }
    if was_active && !active {
        app.state::<ScmState>()
            .active_repos
            .fetch_sub(1, Ordering::Relaxed);
        live.queue.cancel_pending();
        let mut summary = live
            .model
            .summary
            .take()
            .expect("opened SCM repository has a summary");
        summary.is_loading = true;
        summary.changed_count = 0;
        summary.added = 0;
        summary.removed = 0;
        summary.staged_count = 0;
        summary.unstaged_count = 0;
        live.model = ScmModel::opened(summary);
        let stream = app.state::<StateStream>();
        publish_summary(&stream, &repo.topics, &live.model);
        stream.remove_topic(&repo.topics.files_topic);
        live.running = false;
        live.watch_attempts = 0;
        live.watch_due = Duration::ZERO;
        if let Some(key) = live.watch_key.take() {
            app.state::<GitWatchState>().unsubscribe(&key);
        }
    }
    if active && !was_active {
        app.state::<ScmState>()
            .active_repos
            .fetch_add(1, Ordering::Relaxed);
        app.state::<StateStream>().publish(
            &repo.topics.files_topic,
            Change::Entities(Default::default()),
        );
    }
    if decorations && subscribe {
        live.request_decorations(repo.opened.elapsed(), false);
    } else if active && !was_active {
        live.queue
            .request(repo.opened.elapsed(), RefreshMode::Local, false);
    }
    let start = active && !live.running;
    live.running |= start;
    let generation = live.generation;
    drop(live);
    if start {
        tauri::async_runtime::spawn(run(app.clone(), repo, generation));
    } else {
        repo.ready.notify_one();
    }
}

fn request(repo: &Repository, mode: RefreshMode, watched: bool, fetched: bool) -> bool {
    let mut live = lock(&repo.live);
    let elapsed = repo.opened.elapsed();
    if fetched {
        live.queue.fetched(elapsed);
    }
    if !live.active() {
        return false;
    }
    if live.topics.is_empty() && mode > RefreshMode::Local {
        return false;
    }
    live.queue.request(elapsed, mode, watched);
    repo.ready.notify_one();
    true
}

fn request_focus(repo: &Repository, label: &str, occurred_at: Instant) -> bool {
    let mut live = lock(&repo.live);
    if !live.active_in(label) {
        return false;
    }
    live.queue
        .request_focus(occurred_at.saturating_duration_since(repo.opened), label);
    repo.ready.notify_one();
    true
}

pub fn window_focused(app: &AppHandle, label: &str) {
    if !app
        .try_state::<ScmState>()
        .is_some_and(|state| state.active_repos.load(Ordering::Relaxed) > 0)
    {
        return;
    }
    let app = app.clone();
    let label = label.to_owned();
    let now = Instant::now();
    tauri::async_runtime::spawn_blocking(move || {
        let state = app.state::<ScmState>();
        let repos = lock(&state.inner)
            .repos
            .values()
            .cloned()
            .collect::<Vec<_>>();
        for repo in repos {
            request_focus(&repo, &label, now);
        }
    });
}

fn request_editor_save(repo: &Repository, workspace: &WorkspaceEnv, path: &str) -> bool {
    &repo.workspace == workspace
        && path
            .strip_prefix(repo.topics.repo_root.trim_end_matches('/'))
            .is_some_and(|tail| tail.starts_with('/'))
        && request(repo, RefreshMode::Local, true, false)
}

pub(super) fn wsl_editor_saved(app: &AppHandle, workspace: &WorkspaceEnv, path: &str) {
    let Some(state) = app.try_state::<ScmState>() else {
        return;
    };
    let repos: Vec<_> = lock(&state.inner).repos.values().cloned().collect();
    for repo in repos {
        request_editor_save(&repo, workspace, path);
    }
}

pub fn watched(app: &AppHandle, repo_root: &str, kinds: &[&'static str]) {
    let Some(state) = app.try_state::<ScmState>() else {
        return;
    };
    let repo = {
        let key = repo_key(repo_root, &WorkspaceEnv::Local);
        let inner = lock(&state.inner);
        inner
            .ids
            .get(&key)
            .and_then(|id| inner.repos.get(id))
            .cloned()
    };
    if let Some(repo) = repo {
        request_watched(&repo, repo_root, kinds, repo.opened.elapsed());
    }
}

fn request_watched(repo: &Repository, repo_root: &str, kinds: &[&'static str], elapsed: Duration) {
    const STATUS_CHANGES: &[&str] = &["head", "index", "refs", "worktree"];
    if matching_kinds(
        repo_root,
        kinds,
        &repo.topics.repo_root,
        Some(STATUS_CHANGES),
    )
    .next()
    .is_some()
    {
        let mut live = lock(&repo.live);
        if live.active() {
            live.queue.request(elapsed, RefreshMode::Local, true);
            repo.ready.notify_one();
        }
    }
}

pub(super) fn mutated(
    app: &AppHandle,
    registry: &WorkspaceRegistry,
    repo_root: &str,
    workspace: &WorkspaceEnv,
    remote: Option<RemoteAction>,
    result: Result<(), &str>,
) {
    let completed = Instant::now();
    let state = app.state::<ScmState>();
    if lock(&state.inner).repos.is_empty() {
        return;
    }
    let Ok(resolved) = authorized_repo_root(registry, repo_root, workspace) else {
        return;
    };
    let repo = {
        let key = repo_key(&resolved.git_path, workspace);
        let inner = lock(&state.inner);
        inner
            .ids
            .get(&key)
            .and_then(|id| inner.repos.get(id))
            .cloned()
    };
    if let Some(repo) = repo {
        if remote.is_some() {
            lock(&repo.live).record_remote(completed, result.map_err(str::to_owned));
        }
        request(
            &repo,
            RefreshMode::Local,
            true,
            remote == Some(RemoteAction::Fetch) && result.is_ok(),
        );
    }
}

enum Work {
    Watch(u64),
    Status(u64, RefreshMode),
    Wait(Option<Duration>),
}

fn next_work(repo: &Repository, generation: u64, now: Duration) -> Option<Work> {
    let mut live = lock(&repo.live);
    if live.generation != generation {
        return None;
    }
    if !live.active() {
        live.running = false;
        return None;
    }
    let watch_due = if repo.workspace.is_wsl() {
        None
    } else {
        live.watch_due()
    };
    if watch_due.is_some_and(|due| due <= now) {
        live.watch_attempts += 1;
        return Some(Work::Watch(generation));
    }
    if let Some(mode) = live.queue.take_due(now) {
        return Some(Work::Status(live.generation, mode));
    }
    Some(Work::Wait(
        live.queue
            .next_due()
            .into_iter()
            .chain(watch_due)
            .min()
            .map(|due| due.saturating_sub(now)),
    ))
}

async fn run(app: AppHandle, repo: Arc<Repository>, generation: u64) {
    while let Some(work) = next_work(&repo, generation, repo.opened.elapsed()) {
        match work {
            Work::Watch(generation) => {
                let app = app.clone();
                let repo = repo.clone();
                let _ =
                    tauri::async_runtime::spawn_blocking(move || watch(&app, &repo, generation))
                        .await;
            }
            Work::Status(generation, mode) => {
                let task_app = app.clone();
                let task_repo = repo.clone();
                if let Err(error) = tauri::async_runtime::spawn_blocking(move || {
                    refresh(&task_app, &task_repo, generation, mode)
                })
                .await
                {
                    log::debug!("SCM refresh worker failed: {error}");
                    let mut live = lock(&repo.live);
                    if live.generation == generation {
                        live.queue.completed(repo.opened.elapsed());
                    }
                }
            }
            Work::Wait(Some(delay)) => {
                let _ = tokio::time::timeout(delay, repo.ready.notified()).await;
            }
            Work::Wait(None) => repo.ready.notified().await,
        }
    }
}

fn watch(app: &AppHandle, repo: &Repository, generation: u64) {
    if lock(&repo.live).generation != generation {
        return;
    }
    let state = app.state::<GitWatchState>();
    let registry = app.state::<WorkspaceRegistry>();
    let result = state.subscribe(app, &registry, &repo.topics.repo_root, &repo.workspace);
    let mut live = lock(&repo.live);
    match result {
        Ok(info) if info.watching => {
            if live.generation == generation {
                live.registered(info.repo, repo.opened.elapsed());
            } else {
                drop(live);
                state.unsubscribe(&info.repo);
            }
        }
        _ if live.generation == generation => live.retry_watch(repo.opened.elapsed()),
        _ => {}
    }
}

fn refresh(app: &AppHandle, repo: &Repository, generation: u64, mode: RefreshMode) {
    if lock(&repo.live).generation != generation {
        return;
    }
    let registry = app.state::<WorkspaceRegistry>();
    let root = &repo.topics.repo_root;
    let mut status = operations::status(&registry, root, &repo.workspace);
    if let Ok(snapshot) = &status {
        let mut admitted = false;
        let eligible = snapshot.upstream.is_some()
            && lock(&repo.live).can_fetch(generation, repo.opened.elapsed(), mode);
        let result = if eligible {
            operations::fetch_if(&registry, root, &repo.workspace, || {
                admitted = lock(&repo.live).claim_fetch(generation, repo.opened.elapsed(), mode);
                admitted
            })
        } else {
            Ok(())
        };
        if admitted || result.is_err() {
            let completed = Instant::now();
            let succeeded = result.is_ok();
            let mut live = lock(&repo.live);
            if admitted {
                live.fetching = false;
            }
            if live.generation != generation {
                return;
            }
            if succeeded {
                live.queue
                    .fetched(completed.saturating_duration_since(repo.opened));
            }
            live.record_remote(completed, result.map_err(Into::into));
            drop(live);
            if succeeded {
                status = operations::status(&registry, root, &repo.workspace);
            }
        }
    }

    let (added, removed) = status
        .as_ref()
        .map(|snapshot| operations::changed_lines(&registry, root, &repo.workspace, snapshot))
        .unwrap_or_default();

    let mut live = lock(&repo.live);
    if live.generation != generation {
        return;
    }
    live.queue.completed(repo.opened.elapsed());
    let mut summary = live
        .model
        .summary
        .clone()
        .expect("opened SCM repository has a summary");
    let head = status
        .as_ref()
        .ok()
        .filter(|snapshot| {
            summary.is_loading
                || summary.local_error.is_some()
                || summary.branch != snapshot.branch
                || summary.is_detached != snapshot.is_detached
        })
        .map(|snapshot| (snapshot.branch.clone(), snapshot.is_detached));
    summary.is_loading = false;
    if let Some((_, result)) = &live.remote_result {
        summary.last_remote_error = result.as_ref().err().cloned();
    }
    let stream = app.state::<StateStream>();
    let add_decorations =
        match status {
            Ok(snapshot) => {
                (summary.added, summary.removed) = (added, removed);
                let (changed, entities) = reconcile_status(&mut live.model, summary, snapshot);
                let files_changed = !entities.upsert.is_empty() || !entities.remove.is_empty();
                stream.publish_batch(
                    changed
                        .then(|| {
                            (
                                repo.topics.summary_topic.as_str(),
                                summary_change(&live.model),
                            )
                        })
                        .into_iter()
                        .chain(files_changed.then_some((
                            repo.topics.files_topic.as_str(),
                            Change::Entities(entities),
                        ))),
                );
                let decorations_pending = std::mem::take(&mut live.decorations_pending);
                !live.decorations.is_empty() && (files_changed || decorations_pending)
            }
            Err(error) => {
                summary.local_error = Some(error.into());
                if live.model.summary.as_ref() != Some(&summary) {
                    live.model.summary = Some(summary);
                    publish_summary(&stream, &repo.topics, &live.model);
                }
                false
            }
        };
    let files = add_decorations.then(|| live.model.files().clone());
    drop(live);
    if let Some((branch, detached)) = head {
        super::workspace_state::update_history_titles(
            app,
            &repo.workspace,
            root,
            (!detached).then_some(branch.as_str()),
        );
    }
    if let Some(files) = files {
        super::explorer::update_git(app, &repo.topics.repo_id, root, &repo.workspace, &files);
    }
}

fn publish_summary(stream: &StateStream, topics: &ScmTopics, model: &ScmModel) {
    stream.publish(&topics.summary_topic, summary_change(model));
}

fn summary_change(model: &ScmModel) -> Change {
    Change::Replace(serde_json::to_value(&model.summary).expect("SCM summary encodes to JSON"))
}

pub(super) fn reconcile_status(
    model: &mut ScmModel,
    previous: ScmSummary,
    snapshot: GitStatusSnapshot,
) -> (bool, Entities) {
    model.reconcile(
        ScmSummary {
            repo_root: snapshot.repo_root,
            branch: snapshot.branch,
            upstream: snapshot.upstream,
            ahead: snapshot.ahead,
            behind: snapshot.behind,
            is_detached: snapshot.is_detached,
            is_loading: false,
            truncated: snapshot.truncated,
            local_error: None,
            ..previous
        },
        snapshot.changed_files,
    )
}

#[tauri::command]
#[specta::specta]
pub async fn scm_open(
    cwd: String,
    workspace: Option<WorkspaceEnv>,
    token: String,
    webview: Webview,
) -> Result<Option<ScmTopics>, String> {
    let app = webview.app_handle().clone();
    let label = webview.label().to_owned();
    let workspace = WorkspaceEnv::from_option(workspace);
    tauri::async_runtime::spawn_blocking(move || {
        let stream = app.state::<StateStream>();
        stream.with_open_window(&label, &token, || ())?;
        let registry = app.state::<WorkspaceRegistry>();
        let info = operations::resolve_repo(&registry, &cwd, &workspace).map_err(String::from)?;
        stream.with_open_window(&label, &token, || {
            let Some(info) = info else {
                return Ok(None);
            };
            app.state::<ScmState>()
                .register(&app, info, workspace, &label, false)
                .map(|repo| Some(repo.topics.clone()))
        })?
    })
    .await
    .map_err(|error| error.to_string())?
}

#[tauri::command]
#[specta::specta]
pub async fn scm_refresh(
    repo_id: String,
    mode: RefreshMode,
    token: String,
    webview: Webview,
) -> Result<(), String> {
    let app = webview.app_handle();
    app.state::<StateStream>()
        .with_open_window(webview.label(), &token, || {
            let repo = app
                .state::<ScmState>()
                .get(&repo_id)
                .ok_or("unknown SCM repository")?;
            if !lock(&repo.live).windows.contains(webview.label()) {
                return Err("unknown SCM repository".into());
            }
            let accepted = if mode == RefreshMode::Focus {
                request_focus(&repo, webview.label(), Instant::now())
            } else {
                request(&repo, mode, false, false)
            };
            accepted
                .then_some(())
                .ok_or_else(|| "SCM repository has no matching live view".into())
        })?
}

#[tauri::command]
#[specta::specta]
pub async fn scm_get_target(
    space_id: String,
    workspace_key: String,
    state: State<'_, ScmState>,
    webview: Webview,
) -> Result<Option<String>, String> {
    Ok(lock(&state.inner).pinned_root(webview.label(), &space_id, &workspace_key))
}

#[tauri::command]
#[specta::specta]
pub async fn scm_set_target(
    space_id: String,
    workspace_key: String,
    repo_id: Option<String>,
    token: String,
    webview: Webview,
) -> Result<Option<String>, String> {
    let app = webview.app_handle();
    app.state::<StateStream>()
        .with_open_window(webview.label(), &token, || {
            let state = app.state::<ScmState>();
            let mut inner = lock(&state.inner);
            let root = if let Some(id) = &repo_id {
                let repo = inner.repos.get(id).ok_or("unknown SCM repository")?;
                if !lock(&repo.live).windows.contains(webview.label()) {
                    return Err("unknown SCM repository".into());
                }
                let scope = match &repo.workspace {
                    WorkspaceEnv::Local => "local".to_owned(),
                    WorkspaceEnv::Wsl { distro } => format!("wsl:{distro}"),
                };
                if scope != workspace_key {
                    return Err("SCM repository is in a different workspace".into());
                }
                Some(repo.topics.repo_root.clone())
            } else {
                None
            };
            inner
                .targets
                .entry(webview.label().to_owned())
                .or_default()
                .set(space_id, workspace_key, repo_id);
            Ok(root)
        })?
}

#[tauri::command]
#[specta::specta]
pub async fn scm_plan_context(
    space_id: String,
    workspace_key: String,
    input: terax_state::scm::context::ContextInput,
    state: State<'_, ScmState>,
    webview: Webview,
) -> Result<terax_state::scm::context::ContextPlan, String> {
    let pinned = lock(&state.inner).pinned_root(webview.label(), &space_id, &workspace_key);
    Ok(terax_state::scm::context::plan_context(
        input,
        pinned.as_deref(),
    ))
}

#[cfg(test)]
#[path = "tests/refresh.rs"]
mod tests;
