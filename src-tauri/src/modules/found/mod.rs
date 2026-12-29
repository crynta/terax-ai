use serde::Serialize;
use specta::Type;
use tauri::Webview;

/// Ordered discovery snapshot. Live updates key the sessions by row id.
/// Times are Unix milliseconds.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Type)]
#[serde(rename_all = "camelCase")]
pub struct FoundSessions {
    project_root: String,
    projects: Vec<FoundProject>,
    panes: Vec<FoundPane>,
    /// Engine agent id to canonical project root.
    agent_projects: BTreeMap<String, String>,
    scanning: bool,
    search_revision: u32,
    /// Account limits, the newest each provider has written.
    limits: Vec<FoundLimits>,
    sessions: Vec<FoundSession>,
    more: u32,
    chats_more: u32,
}

#[derive(Clone, Debug, PartialEq, Serialize, Type)]
#[serde(rename_all = "camelCase")]
pub struct FoundProject {
    root: String,
    name: String,
    icon: Option<String>,
    /// Has a session in a Terax tab.
    open: bool,
    last_active_at: i64,
    more: u32,
}

#[derive(Clone, Debug, PartialEq, Serialize, Type)]
#[serde(rename_all = "camelCase")]
pub struct FoundPane {
    pty_id: u32,
    tab_id: Option<u32>,
    leaf_id: Option<u32>,
    project_root: Option<String>,
    worktree: Option<String>,
    /// Branch of the pane's checkout, also when the workspace is home.
    branch: Option<String>,
    /// Provider-qualified session id, null until proven.
    key: Option<String>,
    /// Display only. Group equal matches across panes. Never a target for actions.
    title_match: Option<FoundTitleMatch>,
    /// Of the pane's session, which is usually not listed in `sessions`.
    model: Option<String>,
    effort: Option<String>,
    context: Option<FoundContext>,
    /// When the session's own file was last written.
    #[serde(skip)]
    #[specta(skip)]
    active_at: i64,
    #[serde(skip)]
    #[specta(skip)]
    rollout: Option<PathBuf>,
}

#[derive(Clone, Debug, PartialEq, Serialize, Type)]
#[serde(rename_all = "camelCase")]
pub struct FoundTitleMatch {
    /// Group with this already displayed pane if present. Never use as an action target.
    also_in: Option<u32>,
    /// The only thread with this title. Places its workers under the pane.
    key: String,
    name: String,
    started_at: i64,
    last_active_at: i64,
}

#[derive(Clone, Debug, PartialEq, Serialize, Type)]
#[serde(rename_all = "camelCase")]
pub struct FoundSession {
    project_root: Option<String>,
    /// Number of distinct verified live processes (loaded threads alone do not count).
    live_process_count: u32,
    /// An unresolved Terax pane may be this same session.
    possible_duplicate: bool,
    #[serde(skip)]
    #[specta(skip)]
    server_loaded: bool,
    key: String,
    provider: String,
    session_id: String,
    name: Option<String>,
    cwd: String,
    branch: Option<String>,
    #[serde(skip)]
    #[specta(skip)]
    checkout_branch: Option<String>,
    #[serde(skip)]
    #[specta(skip)]
    unanswered: bool,
    worktree: Option<String>,
    place: FoundPlace,
    presence: FoundPresence,
    since: Option<i64>,
    started_at: i64,
    last_active_at: i64,
    model: Option<String>,
    effort: Option<String>,
    context: Option<FoundContext>,
    /// Keys of the same conversation that this row stands for.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    joined: Vec<String>,
    /// Codex only: where its model and context are read from.
    #[serde(skip)]
    #[specta(skip)]
    rollout: Option<PathBuf>,
    parent: Option<String>,
    action: FoundAction,
    unavailable: Option<FoundUnavailable>,
    #[cfg(target_os = "macos")]
    #[serde(skip)]
    #[specta(skip)]
    terminal: Option<terminal::App>,
    #[cfg(target_os = "macos")]
    #[serde(skip)]
    #[specta(skip)]
    writer_pid: Option<u32>,
}

#[derive(Clone, Copy, Debug, PartialEq, Serialize, Type)]
#[serde(rename_all = "camelCase")]
enum FoundPlace {
    Terminal,
    ClaudeApp,
    CodexApp,
    Background,
    Unknown,
}

#[derive(Clone, Copy, Debug, PartialEq, Serialize, Type)]
#[serde(rename_all = "camelCase")]
enum FoundPresence {
    Working,
    Waiting,
    Idle,
    Open,
    Saved,
}

#[derive(Clone, Copy, Debug, PartialEq, Serialize, Type)]
#[serde(rename_all = "camelCase")]
enum FoundUnavailable {
    FolderGone,
    InUseElsewhere,
    NotVerified,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Type)]
#[serde(rename_all = "camelCase")]
enum FoundAction {
    Resume,
    Attach,
    Reveal,
    None,
}

fn presence_rank(presence: FoundPresence) -> u8 {
    match presence {
        FoundPresence::Waiting => 0,
        FoundPresence::Working => 1,
        FoundPresence::Open | FoundPresence::Idle => 2,
        FoundPresence::Saved => 3,
    }
}

impl FoundSession {
    fn block(&mut self, reason: FoundUnavailable) {
        self.action = FoundAction::None;
        self.unavailable = Some(reason);
    }

    fn recorded_branch(&mut self, branch: Option<String>) {
        self.branch = branch.filter(|s| !s.is_empty() && s != "HEAD");
    }

    fn measured_as(&mut self, other: &Self) {
        self.model.clone_from(&other.model);
        self.effort.clone_from(&other.effort);
        self.context = other.context;
    }

    fn eligible(&self) -> bool {
        self.presence != FoundPresence::Saved || !self.unanswered
    }
}

pub(crate) mod asked;
mod claude;
mod codex;
mod fetched;
mod identity;
mod meter;
mod process;
mod project;
pub(crate) mod returned;
mod search;
mod status;
#[cfg(target_os = "macos")]
mod terminal;
mod watch;

use super::{
    agent_state, fs::assets::AssetGrants, orchestration, state_stream::StateStream,
    workspace::WorkspaceRegistry, workspace_state,
};
pub use meter::{FoundContext, FoundLimits, FoundWindow};
pub(crate) use project::repository;
use project::Project;
use std::collections::{BTreeMap, BTreeSet};
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use std::time::{SystemTime, UNIX_EPOCH};
use tauri::{AppHandle, Manager};
use terax_orchestrator::valid_thread_id;
use terax_state::{settings_store::SettingsStore, Change};
pub(crate) use watch::Discovery;

const TOPIC: &str = "agents:found";
const UNAVAILABLE: &str = "Session unavailable or already open";
const PAGE: usize = 20;
const MONTH: i64 = 30 * 24 * 60 * 60 * 1000;

fn millis(t: SystemTime) -> i64 {
    t.duration_since(UNIX_EPOCH).unwrap_or_default().as_millis() as i64
}

#[derive(Clone, Default)]
struct Scan {
    pane_titles: BTreeMap<u32, String>,
    displayed: BTreeMap<String, (u32, FoundSession)>,
    projects: BTreeMap<String, FoundProject>,
    panes: Vec<FoundPane>,
    agent_projects: BTreeMap<String, String>,
    rows: BTreeMap<String, FoundSession>,
    /// Originals whose background copy went on. Only their own pane asks.
    behind: BTreeMap<String, FoundSession>,
    owners: BTreeMap<u32, String>,
    live: BTreeMap<String, BTreeMap<u32, FoundSession>>,
    parents: BTreeMap<u32, String>,
    foreground: std::collections::HashMap<u32, u32>,
    #[cfg(test)]
    indexed: usize,
    #[cfg(test)]
    listed: usize,
    #[cfg(test)]
    transcripts: usize,
    #[cfg(test)]
    protocol: Option<usize>,
}

impl FoundProject {
    fn touch<'a>(
        projects: &'a mut BTreeMap<String, Self>,
        root: &str,
        at: i64,
        open: bool,
    ) -> &'a mut Self {
        let project = projects.entry(root.to_owned()).or_insert_with(|| Self {
            name: Path::new(root)
                .file_name()
                .and_then(|n| n.to_str())
                .unwrap_or(root)
                .into(),
            root: root.into(),
            icon: None,
            open: false,
            more: 0,
            last_active_at: 0,
        });
        project.last_active_at = project.last_active_at.max(at);
        project.open |= open;
        project
    }
}

impl Scan {
    fn live_row(&mut self, pid: u32, row: FoundSession) {
        let key = row.key.clone();
        let processes = self.live.entry(key.clone()).or_default();
        processes.insert(pid, row);
        let mut selected = processes
            .iter()
            .min_by_key(|(pid, r)| (presence_rank(r.presence), **pid))
            .unwrap()
            .1
            .clone();
        if let Some(server) = self.rows.get(&key).filter(|r| {
            r.server_loaded && presence_rank(r.presence) < presence_rank(selected.presence)
        }) {
            selected = server.clone();
        }
        selected.live_process_count = processes.len() as u32;
        self.rows.insert(key, selected);
    }

    fn exclude_managed(
        &mut self,
        known: &BTreeSet<String>,
        workers: Option<&terax_orchestrator::WorkerSessions>,
        now: u64,
    ) {
        // Pane sessions leave the list below, so their pane takes the numbers.
        for pane in &mut self.panes {
            if let Some(row) = pane.key.as_ref().and_then(|k| self.rows.get(k)) {
                pane.model.clone_from(&row.model);
                pane.effort.clone_from(&row.effort);
                pane.context = row.context;
                pane.active_at = row.last_active_at;
                pane.rollout.clone_from(&row.rollout);
            }
        }
        self.rows.retain(|key, row| {
            if workers.is_none_or(|ids| ids.contains(key, now)) {
                return false;
            }
            if !known.contains(key) {
                return true;
            }
            // If one pane gains proof first, a second picker pane can still
            // share its row. Retain multi-process details for the grouped row.
            if row.server_loaded && !self.pane_titles.is_empty() {
                if let Some(peer) = self.panes.iter().find(|p| p.key.as_ref() == Some(key)) {
                    self.displayed
                        .insert(key.clone(), (peer.pty_id, row.clone()));
                }
            }
            row.live_process_count > 1
        });
    }

    #[cfg(test)]
    fn snapshot(self, root: String, limit: usize, now: i64) -> FoundSessions {
        self.page(root, limit, &BTreeMap::new(), &BTreeMap::new(), now)
    }

    fn page(
        mut self,
        root: String,
        limit: usize,
        extra: &BTreeMap<String, usize>,
        hidden: &BTreeMap<String, f64>,
        now: i64,
    ) -> FoundSessions {
        let mut sessions: Vec<_> = self
            .rows
            .into_values()
            .filter(FoundSession::eligible)
            .collect();
        sessions.sort_by_key(|r| {
            (
                r.presence == FoundPresence::Saved,
                std::cmp::Reverse(r.last_active_at),
            )
        });
        let total = sessions.len();
        let mut shown = BTreeMap::<String, usize>::new();
        let mut chats_more = 0;
        sessions.retain(|row| {
            let project = row.project_root.as_ref().map(|root| {
                FoundProject::touch(&mut self.projects, root, row.last_active_at, false)
            });
            // One put away stays reachable and takes no place from the others.
            if row.presence != FoundPresence::Saved
                || row
                    .joined
                    .iter()
                    .chain([&row.key])
                    .any(|k| hidden.contains_key(k))
            {
                return true;
            }
            let count = shown
                .entry(row.project_root.clone().unwrap_or_default())
                .or_default();
            let recent = row.last_active_at >= now - MONTH;
            let additional = limit.saturating_sub(PAGE).saturating_add(
                extra
                    .get(row.project_root.as_deref().unwrap_or_default())
                    .copied()
                    .unwrap_or_default(),
            );
            // Spend the first page on recent rows only. Each More request
            // also unlocks older history, even with no recent sessions.
            if !recent {
                *count = (*count).max(PAGE);
            }
            if *count < PAGE.saturating_add(additional) {
                *count += 1;
                return true;
            }
            if let Some(project) = project {
                project.more += 1;
            } else {
                chats_more += 1;
            }
            false
        });
        let mut projects: Vec<_> = self.projects.into_values().collect();
        projects.sort_by_key(|p| (!p.open, std::cmp::Reverse(p.last_active_at)));
        FoundSessions {
            project_root: root,
            chats_more,
            projects,
            panes: self.panes,
            agent_projects: self.agent_projects,
            more: (total - sessions.len()) as u32,
            sessions,
            scanning: false,
            search_revision: 0,
            limits: Vec::new(),
        }
    }
}

fn home(var: &str, default: &str) -> Option<PathBuf> {
    std::env::var_os(var)
        .map(PathBuf::from)
        .filter(|p| p.is_absolute())
        .or_else(|| dirs::home_dir().map(|p| p.join(default)))
}

#[derive(Default)]
struct Sources {
    claude: claude::Claude,
    codex: codex::Codex,
}

impl Sources {
    async fn scan(&mut self, project: &mut Project, refresh: bool) -> Scan {
        let mut result = Scan::default();
        if let Some(dir) = home("CLAUDE_CONFIG_DIR", ".claude") {
            self.claude.scan(&dir, project, &mut result, refresh).await;
        }
        if let Some(dir) = home("CODEX_HOME", ".codex") {
            project.watch.extend([
                dir.clone(),
                dir.join("thread-writer-locks"),
                dir.join("app-server-control"),
            ]);
            self.codex.scan(&dir, project, &mut result).await;
        }
        project.resolve_missing(&mut result);
        result
    }
}

#[cfg(any(target_os = "macos", target_os = "linux"))]
pub(super) fn codex_executable(pid: u32) -> bool {
    #[cfg(target_os = "macos")]
    let path = terminal::executable(pid as i32);
    #[cfg(target_os = "linux")]
    let path = fs::read_link(format!("/proc/{pid}/exe")).ok();
    pid > 1
        && path
            .as_deref()
            .and_then(Path::file_name)
            .is_some_and(|name| name == "codex")
}

fn enabled(app: &AppHandle) -> bool {
    app.state::<SettingsStore>()
        .read_settings(|s| s.show_external_sessions)
}

fn main_window(webview: &Webview) -> Result<&AppHandle, String> {
    if webview.label() != "main" {
        return Err(UNAVAILABLE.into());
    }
    Ok(webview.app_handle())
}

#[tauri::command]
#[specta::specta]
pub async fn workspace_project_icon(
    webview: Webview,
    root: String,
) -> Result<Option<(String, String)>, String> {
    let app = main_window(&webview)?.clone();
    let generation = app.state::<AssetGrants>().generation("main");
    super::fs::blocking(move || {
        let registry = app.state::<WorkspaceRegistry>();
        let Some(path) = authorized_icon(&registry, Path::new(&root)) else {
            return Ok(None);
        };
        Ok(app
            .state::<AssetGrants>()
            .grant_icon(&registry, path, generation))
    })
    .await
}

fn authorized_icon(registry: &WorkspaceRegistry, path: &Path) -> Option<PathBuf> {
    if !path.is_absolute()
        || path.to_str()?.starts_with(r"\\")
        || path.to_str()?.starts_with("//")
        || path
            .components()
            .any(|c| c == std::path::Component::ParentDir)
    {
        return None;
    }
    // The registry holds verbatim drive paths on Windows. Compare before
    // probing any directory, including roots from external session history.
    #[cfg(windows)]
    let path = &PathBuf::from(format!(r"\\?\{}", path.to_str()?.replace('/', r"\")));
    if !registry.is_authorized(path) {
        return None;
    }
    super::fs::check_ai_path(path).ok()?;
    #[cfg(windows)]
    if !super::fs::assets::local_icon_metadata(path)?.is_dir() {
        return None;
    }
    #[cfg(unix)]
    if path.canonicalize().ok()? != path {
        return None;
    }
    project::icon(path)
}

#[tauri::command]
#[specta::specta]
pub async fn agent_sessions_watch(webview: Webview, open: bool) -> Result<(), String> {
    let app = main_window(&webview)?;
    let stream = app.state::<StateStream>();
    if open {
        stream.found.show(app)?;
    } else {
        stream.found.hide(&stream);
    }
    Ok(())
}

#[tauri::command]
#[specta::specta]
pub async fn agent_sessions_search(
    webview: Webview,
    query: String,
) -> Result<search::FoundSearch, String> {
    let app = main_window(&webview)?;
    let discovery = app.state::<StateStream>().found.clone();
    if !enabled(app) && !query.is_empty() {
        return Ok(search::FoundSearch::default());
    }
    discovery.search(query).await
}

#[tauri::command]
#[specta::specta]
pub async fn agent_sessions_more(webview: Webview) -> Result<(), String> {
    main_window(&webview)?.state::<StateStream>().found.more();
    Ok(())
}

#[tauri::command]
#[specta::specta]
pub async fn agent_sessions_more_for(webview: Webview, project_root: String) -> Result<(), String> {
    let discovery = &main_window(&webview)?.state::<StateStream>().found;
    discovery.more_for(&project_root);
    Ok(())
}

fn runtime() -> Result<tokio::runtime::Runtime, String> {
    tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .map_err(|_| UNAVAILABLE.into())
}

fn current(app: &AppHandle, key: &str) -> Result<FoundSession, String> {
    if !enabled(app) {
        return Err(UNAVAILABLE.into());
    }
    let root = workspace_state::active_local_root(app).ok_or(UNAVAILABLE)?;
    let mut project = Project::new(Path::new(&root)).ok_or(UNAVAILABLE)?;
    let mut scan = runtime()?.block_on(Sources::default().scan(&mut project, true));
    if !enabled(app) || workspace_state::active_local_root(app).as_ref() != Some(&root) {
        return Err(UNAVAILABLE.into());
    }
    scan.match_panes(app);
    scan.reconcile(app, Some(&project));
    scan.rows
        .remove(key)
        .filter(FoundSession::eligible)
        .ok_or_else(|| UNAVAILABLE.into())
}

fn command(row: FoundSession) -> Result<(Vec<String>, String), String> {
    let id = row.session_id;
    if !valid_thread_id(&id) {
        return Err(UNAVAILABLE.into());
    }
    let argv = match (row.provider.as_str(), row.action, row.presence) {
        ("claude", FoundAction::Resume, FoundPresence::Saved) => {
            vec!["claude".into(), "--resume".into(), id]
        }
        ("codex", FoundAction::Resume, FoundPresence::Idle) => vec![
            "codex".into(),
            "--remote".into(),
            "unix://".into(),
            "resume".into(),
            id,
        ],
        ("codex", FoundAction::Resume, FoundPresence::Saved) => {
            vec!["codex".into(), "resume".into(), id]
        }
        ("claude", FoundAction::Attach, _) if row.place == FoundPlace::Background => {
            vec!["claude".into(), "attach".into(), id[..8].into()]
        }
        _ => return Err(UNAVAILABLE.into()),
    };
    Ok((argv, row.cwd))
}

// The tab can mount well after the click. Revalidate at the actual PTY boundary.
pub(super) fn launch(app: &AppHandle, key: &str) -> Result<(Vec<String>, String), String> {
    let (mode, key) = key.split_once(':').ok_or(UNAVAILABLE)?;
    if mode == "own" {
        return returned::launch(app, key);
    }
    let row = current(app, key)?;
    if !matches!(
        (mode, row.action),
        ("attach", FoundAction::Attach) | ("resume", FoundAction::Resume)
    ) {
        return Err(UNAVAILABLE.into());
    }
    command(row)
}

fn reveal(row: &FoundSession) -> Result<(), String> {
    match row.place {
        #[cfg(target_os = "macos")]
        FoundPlace::Terminal if row.terminal.as_ref().is_some_and(terminal::App::activate) => {
            Ok(())
        }
        FoundPlace::CodexApp => tauri_plugin_opener::open_url(
            format!("codex://threads/{}", row.session_id),
            None::<&str>,
        )
        .map_err(|_| UNAVAILABLE.into()),
        #[cfg(target_os = "macos")]
        FoundPlace::ClaudeApp
            if std::process::Command::new("/usr/bin/open")
                .args(["-a", "Claude"])
                .status()
                .is_ok_and(|s| s.success()) =>
        {
            Ok(())
        }
        #[cfg(windows)]
        FoundPlace::ClaudeApp => {
            tauri_plugin_opener::open_url("claude://", None::<&str>).map_err(|_| UNAVAILABLE.into())
        }
        _ => Err(UNAVAILABLE.into()),
    }
}

#[tauri::command]
#[specta::specta]
pub async fn agent_session_open(webview: Webview, key: String) -> Result<Option<u32>, String> {
    let app = main_window(&webview)?.clone();
    let expected = app
        .state::<StateStream>()
        .found
        .selected(&key)
        .ok_or(UNAVAILABLE)?;
    tauri::async_runtime::spawn_blocking(move || {
        let row = current(&app, &key)?;
        if row.action != expected.action || row.cwd != expected.cwd {
            return Err(UNAVAILABLE.into());
        }
        match row.action {
            FoundAction::Reveal => reveal(&row).map(|_| None),
            FoundAction::Attach | FoundAction::Resume => workspace_state::open_agent_tab(
                &app,
                format!(
                    "found:{}:{key}",
                    if row.action == FoundAction::Attach {
                        "attach"
                    } else {
                        "resume"
                    }
                ),
                row.cwd,
            )
            .map(Some),
            _ => Err(UNAVAILABLE.into()),
        }
    })
    .await
    .map_err(|_| UNAVAILABLE.to_owned())?
}

#[cfg(test)]
mod tests;

// Display/setup diagnostics only; never used to authorize tools or attach a pane.
pub(crate) fn claude_restart_sessions(home: &Path) -> Vec<(String, String, Option<String>, i64)> {
    claude::restart_sessions(home)
}
