use std::collections::{HashMap, HashSet};
use std::io::ErrorKind;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use tauri::{AppHandle, Manager, Webview};
use terax_state::settings_store::SettingsStore;
use terax_state::workspace::close::{CloseOutcome, ClosePlan, ClosePolicy, CloseTarget, Loss};
use terax_state::workspace::pane::PaneAction;
use terax_state::workspace::persistence::{
    self, BootOptions, PersistenceError, WORKSPACE_STORE_NAME,
};
use terax_state::workspace::{
    OpenTab, TabId, TabKind, Workspace, WorkspaceCommand, WorkspaceEnv, WorkspaceError,
};

use crate::modules::{fs, notices, pty::PtyState, state_stream::StateStream, workspace};
use crate::{LaunchInbox, LaunchOwner};

const DEBOUNCE: Duration = Duration::from_secs(3);
const FIRST_RETRY: Duration = Duration::from_secs(1);
const MAX_RETRY: Duration = Duration::from_secs(30);

struct Session {
    model: Workspace,
    /// None when the saved file could not be read and must stay as it is.
    path: Option<PathBuf>,
    pending_plan: Option<ClosePlan>,
    generation: u64,
    saved: u64,
    deadline: Instant,
    scheduled: bool,
    published_diffs: HashSet<TabId>,
    agent_tabs: std::collections::BTreeMap<String, (TabId, u32)>,
}

#[derive(Default)]
struct Inner {
    session: Mutex<Option<Session>>,
    last_write: Mutex<Option<Vec<u8>>>,
}

#[derive(Clone, Default)]
pub(crate) struct WorkspaceService(Arc<Inner>);

fn now() -> f64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_millis() as f64
}

impl Session {
    fn publish(&mut self, stream: &StateStream, ids: &[String]) -> bool {
        self.agent_tabs
            .retain(|_, (tab, leaf)| terminal_leaf(&self.model, *tab, *leaf).is_some());
        let mut updates = vec![(
            "workspace".into(),
            Some(serde_json::json!(self.model.view())),
        )];
        updates.extend(ids.iter().map(|id| {
            (
                format!("space:{id}"),
                self.model
                    .space_view(id)
                    .map(|view| serde_json::json!(view)),
            )
        }));

        // Diff text is immutable for the lifetime of its tab ID. Keep its
        // content in a dedicated topic so metadata changes never queue it.
        let mut live_diffs = HashSet::new();
        for tab in self.model.spaces().iter().flat_map(|space| &space.tabs) {
            if let TabKind::AiDiff {
                original_content,
                proposed_content,
                ..
            } = &tab.kind
            {
                live_diffs.insert(tab.id);
                if !self.published_diffs.remove(&tab.id) {
                    updates.push((
                        format!("workspace-diff:{}", tab.id),
                        Some(serde_json::json!({
                            "originalContent": original_content,
                            "proposedContent": proposed_content,
                        })),
                    ));
                }
            }
        }
        for id in self.published_diffs.drain() {
            updates.push((format!("workspace-diff:{id}"), None));
        }
        stream.attention_update(|l| l.workspace(&self.model));
        self.published_diffs = live_diffs;
        stream.replace_topics(updates)
    }
}

fn write_workspace(path: &Path, bytes: &[u8]) -> Result<(), String> {
    let parent = path.parent().ok_or("missing workspace directory")?;
    std::fs::create_dir_all(parent).map_err(|e| e.to_string())?;
    fs::file::write_atomic(path, bytes).map_err(|e| e.to_string())?;
    #[cfg(target_os = "linux")]
    {
        // The store's app-data directory may itself have just been created.
        // Sync both entries on every write so failed syncs remain retryable.
        sync_directory(parent).map_err(|e| e.to_string())?;
        if let Some(ancestor) = parent.parent() {
            sync_directory(ancestor).map_err(|e| e.to_string())?;
        }
    }
    Ok(())
}

#[cfg(target_os = "linux")]
fn sync_directory(path: &Path) -> std::io::Result<()> {
    std::fs::File::open(path)?.sync_all()
}

impl WorkspaceService {
    fn with_session<T>(
        &self,
        action: impl FnOnce(&mut Session) -> Result<T, String>,
    ) -> Result<T, String> {
        let mut slot = self.0.session.lock().unwrap();
        action(slot.as_mut().ok_or("workspace has not booted")?)
    }

    /// Whether an open tab works in `folder` on this computer.
    pub(crate) fn uses_folder(&self, folder: &str) -> bool {
        self.with_session(|s| Ok(s.model.uses_folder(&WorkspaceEnv::Local, folder)))
            .unwrap_or(false)
    }

    fn changed(&self, session: &mut Session) {
        session.generation += 1;
        session.deadline = Instant::now() + DEBOUNCE;
        if session.scheduled {
            return;
        }
        session.scheduled = true;
        let service = self.clone();
        tauri::async_runtime::spawn(async move {
            let mut retry = FIRST_RETRY;
            loop {
                let session_service = service.clone();
                let delay = fs::blocking(move || {
                    session_service.with_session(|session| {
                        if session.saved == session.generation {
                            session.scheduled = false;
                            return Ok(None);
                        }
                        Ok(Some(
                            session.deadline.saturating_duration_since(Instant::now()),
                        ))
                    })
                })
                .await;
                match delay {
                    Ok(None) => return,
                    Ok(Some(delay)) if delay.is_zero() => {
                        let writer = service.clone();
                        match fs::blocking(move || writer.flush()).await {
                            Ok(()) => retry = FIRST_RETRY,
                            Err(e) => {
                                log::error!("Could not save workspace: {e}");
                                tokio::time::sleep(retry).await;
                                retry = (retry * 2).min(MAX_RETRY);
                            }
                        }
                    }
                    Ok(Some(delay)) => tokio::time::sleep(delay).await,
                    Err(e) => {
                        log::error!("Could not check workspace autosave: {e}");
                        tokio::time::sleep(retry).await;
                        retry = (retry * 2).min(MAX_RETRY);
                    }
                }
            }
        });
    }

    pub(crate) fn flush(&self) -> Result<(), String> {
        let mut last_write = self.0.last_write.lock().unwrap();
        let (path, generation, bytes, active_tabs) = {
            let mut slot = self.0.session.lock().unwrap();
            let Some(session) = slot.as_mut() else {
                return Ok(());
            };
            if session.saved == session.generation {
                return Ok(());
            }
            let Some(path) = session.path.clone() else {
                session.saved = session.generation;
                return Ok(());
            };
            (
                path,
                session.generation,
                persistence::save_workspace(&session.model).map_err(|e| e.to_string())?,
                persistence::active_tab_ids(&session.model),
            )
        };
        if last_write.as_ref() != Some(&bytes) {
            let written = write_workspace(&path, &bytes);
            notices::unsaved("tabs", written.is_err());
            written?;
            *last_write = Some(bytes);
        }
        self.with_session(|session| {
            session.saved = generation;
            persistence::record_saved_active_tab_ids(&mut session.model, active_tabs);
            Ok(())
        })
    }
}

mod agent_tabs;
pub(crate) mod losses;
pub(crate) use agent_tabs::{
    ended_pane, forget_ended, open_agent_tab, pane_session, take_wanted, terminal_agent,
    want_ended, PaneSession,
};

fn terminal_leaf(
    model: &Workspace,
    tab: TabId,
    leaf: u32,
) -> Option<(
    &terax_state::workspace::TerminalTab,
    &terax_state::workspace::SpaceMeta,
)> {
    let space = model.space_for_tab(tab)?;
    let tab = space.tabs.iter().find(|candidate| candidate.id == tab)?;
    match &tab.kind {
        TabKind::Terminal(terminal) if terminal.tree.has_leaf(leaf) => {
            Some((terminal, &space.meta))
        }
        _ => None,
    }
}

pub(crate) fn local_leaf_cwd(app: &AppHandle, tab: TabId, leaf: u32) -> Option<String> {
    app.state::<WorkspaceService>()
        .with_session(|s| {
            let Some((terminal, space)) = terminal_leaf(&s.model, tab, leaf) else {
                return Ok(None);
            };
            if space.env != WorkspaceEnv::Local {
                return Ok(None);
            }
            Ok(terminal.tree.leaf_cwd(leaf).map(str::to_owned))
        })
        .ok()
        .flatten()
}

pub(crate) fn forget_found_launch(app: &AppHandle, tab: TabId, leaf: u32) {
    let _ = app.state::<WorkspaceService>().with_session(|s| {
        s.agent_tabs
            .retain(|key, pair| !key.starts_with("found:") || *pair != (tab, leaf));
        Ok(())
    });
}

pub(crate) fn with_terminal_leaf<T>(
    app: &AppHandle,
    tab: TabId,
    leaf: u32,
    action: impl FnOnce() -> Result<T, String>,
) -> Result<T, String> {
    app.state::<WorkspaceService>().with_session(|session| {
        terminal_leaf(&session.model, tab, leaf)
            .ok_or("workspace terminal is no longer available")?;
        action()
    })
}

#[derive(Clone, serde::Serialize)]
pub(crate) struct ControlContext {
    window_id: &'static str,
    space_id: String,
    tab_id: Option<TabId>,
    pane_id: Option<u32>,
    source: &'static str,
}

fn resolve_control_context(model: &Workspace, caller: Option<u32>) -> Option<ControlContext> {
    if let Some(leaf) = caller {
        for space in model.spaces() {
            if let Some(tab) = space.tabs.iter().find(|tab| {
                matches!(&tab.kind, TabKind::Terminal(terminal) if terminal.tree.has_leaf(leaf))
            }) {
                return Some(ControlContext {
                    window_id: "main",
                    space_id: space.meta.id.clone(),
                    tab_id: Some(tab.id),
                    pane_id: Some(leaf),
                    source: "caller",
                });
            }
        }
    }

    let id = model.active_id()?;
    let space = model.spaces().iter().find(|space| space.meta.id == id)?;
    let tab = space
        .tabs
        .iter()
        .find(|tab| Some(tab.id) == space.active_tab_id);
    Some(ControlContext {
        window_id: "main",
        space_id: id.to_owned(),
        tab_id: tab.map(|tab| tab.id),
        pane_id: tab.and_then(|tab| match &tab.kind {
            TabKind::Terminal(terminal) => Some(terminal.active_leaf_id),
            _ => None,
        }),
        source: "active",
    })
}

#[cfg(unix)]
pub(crate) fn open_local_roots(app: &AppHandle) -> Vec<String> {
    app.state::<WorkspaceService>()
        .with_session(|s| {
            Ok(s.model
                .spaces()
                .iter()
                .filter(|space| space.meta.env == WorkspaceEnv::Local)
                .filter_map(|space| space.meta.root.clone())
                .collect())
        })
        .unwrap_or_default()
}
pub(crate) fn active_local_root(app: &AppHandle) -> Option<String> {
    app.state::<WorkspaceService>()
        .with_session(|session| {
            let model = &session.model;
            Ok(model
                .spaces()
                .iter()
                .find(|space| {
                    Some(space.meta.id.as_str()) == model.active_id()
                        && space.meta.env == WorkspaceEnv::Local
                })
                .and_then(|space| space.meta.root.clone()))
        })
        .ok()
        .flatten()
}

pub(crate) fn control_context(
    app: &AppHandle,
    caller: Option<u32>,
) -> Result<ControlContext, String> {
    app.state::<WorkspaceService>().with_session(|session| {
        resolve_control_context(&session.model, caller)
            .ok_or_else(|| "workspace has no active space".to_owned())
    })
}

fn close_policy(app: &AppHandle) -> ClosePolicy {
    app.state::<SettingsStore>()
        .read_settings(|settings| ClosePolicy {
            confirm_running_terminal: settings.confirm_close_running_terminal,
        })
}

fn quit_plan(model: &Workspace, losses: Vec<Loss>) -> Result<ClosePlan, WorkspaceError> {
    let policy = ClosePolicy {
        confirm_running_terminal: true,
    };
    let mut plan = model.close_plan(CloseTarget::Window, policy, |leaf| {
        losses.iter().any(|loss| loss.leaf_id == Some(leaf))
    })?;
    plan.losses = losses;
    Ok(plan)
}

fn main_app(webview: &Webview) -> Result<AppHandle, String> {
    if webview.label() != "main" {
        return Err("workspace actions belong to the main window".into());
    }
    Ok(webview.app_handle().clone())
}

fn open_files(model: &mut Workspace, files: &[String]) -> Result<(), String> {
    let space_id = model
        .active_id()
        .ok_or("workspace has no active space")?
        .to_string();
    for path in files {
        model
            .apply(
                WorkspaceCommand::OpenTab {
                    space_id: space_id.clone(),
                    activate: true,
                    tab: OpenTab::launch_file(path.clone()),
                },
                now(),
            )
            .map_err(|e| format!("{e:?}"))?;
    }
    Ok(())
}

#[cfg(unix)]
fn volume_available(path: &Path, nearest: &std::fs::Metadata) -> bool {
    use std::os::unix::fs::MetadataExt;

    let Some(root) = ["/Volumes", "/media", "/run/media", "/mnt"]
        .into_iter()
        .map(Path::new)
        .find(|root| path.starts_with(root))
    else {
        return true;
    };
    root.metadata()
        .is_ok_and(|container| nearest.dev() != container.dev())
}

#[cfg(windows)]
fn local_drive(path: &Path) -> bool {
    use std::path::{Component, Prefix};
    use windows_sys::Win32::Storage::FileSystem::GetDriveTypeW;
    use windows_sys::Win32::System::WindowsProgramming::{DRIVE_FIXED, DRIVE_RAMDISK};

    let Some(Component::Prefix(prefix)) = path.components().next() else {
        return false;
    };
    let Prefix::Disk(letter) = prefix.kind() else {
        return false;
    };
    let root = [letter as u16, b':' as u16, b'\\' as u16, 0];
    matches!(
        unsafe { GetDriveTypeW(root.as_ptr()) },
        DRIVE_FIXED | DRIVE_RAMDISK
    )
}

fn missing_local_directory(saved: &str) -> bool {
    let path = Path::new(saved);
    if !path.is_absolute() || saved.starts_with("//") || saved.starts_with(r"\\") {
        return false;
    }
    #[cfg(windows)]
    if !local_drive(path) {
        return false;
    }

    for entry in path.ancestors() {
        let meta = match entry.symlink_metadata() {
            Ok(meta) => meta,
            Err(e) if matches!(e.kind(), ErrorKind::NotFound | ErrorKind::NotADirectory) => {
                continue
            }
            Err(_) => return false,
        };
        if entry == path && meta.is_dir() {
            return false;
        }
        #[cfg(windows)]
        {
            use std::os::windows::fs::MetadataExt;
            use windows_sys::Win32::Storage::FileSystem::FILE_ATTRIBUTE_REPARSE_POINT;
            return meta.file_attributes() & FILE_ATTRIBUTE_REPARSE_POINT == 0;
        }
        #[cfg(unix)]
        return !meta.is_symlink() && volume_available(path, &meta);
    }
    false
}

fn local_directory(path: &Path) -> Option<String> {
    (path.is_absolute() && path.to_str().is_some() && path.is_dir()).then(|| fs::to_canon(path))
}

fn restore_workspace(
    bytes: &[u8],
    home: Option<&str>,
) -> Result<(Workspace, bool), persistence::PersistenceError> {
    let mut missing = HashMap::new();
    let model = persistence::load_workspace_with_local_dirs(bytes, |dir| {
        let deleted = *missing
            .entry(dir.clone())
            .or_insert_with(|| missing_local_directory(&dir));
        if deleted {
            home.map(str::to_owned)
        } else {
            Some(dir)
        }
    })?;
    Ok((model, missing.into_values().any(|gone| gone)))
}

fn apply_forwarded(model: &mut Workspace, inbox: &mut LaunchInbox) -> Result<(), String> {
    while let Some(target) = inbox.forwarded.pop_front() {
        // A live shell can have moved since its last cwd report. Only a
        // folder-only handoff to the running workspace needs a fresh terminal.
        match target.dir {
            Some(dir) if inbox.owner == LaunchOwner::Native && target.files.is_empty() => {
                persistence::open_live_directory(model, dir, now())
            }
            dir => persistence::boot_workspace(
                model,
                BootOptions {
                    explicit_launch_dir: dir,
                    now: now(),
                    ..Default::default()
                },
            ),
        }
        .map_err(|e| format!("{e:?}"))?;
        open_files(model, &target.files)?;
    }
    Ok(())
}

#[test]
fn forwarded_folders_and_files_survive_boot_and_reuse_tabs() {
    let mut model = Workspace::default();
    let mut inbox = LaunchInbox::default();
    let folder = || crate::LaunchTarget {
        dir: Some("/project".into()),
        files: vec![],
    };
    inbox.forwarded.push_back(folder());
    inbox.forwarded.push_back(crate::LaunchTarget {
        files: vec!["/project/file.txt".into()],
        ..folder()
    });
    inbox.forwarded.push_back(folder());
    apply_forwarded(&mut model, &mut inbox).unwrap();
    assert!(inbox.forwarded.is_empty());
    assert_eq!(model.spaces()[0].tabs.len(), 2);
    assert_eq!(
        model.spaces()[0].active_tab_id,
        Some(model.spaces()[0].tabs[0].id)
    );
}

#[test]
fn an_invalid_file_does_not_drop_later_launches() {
    let mut model = Workspace::default();
    let mut inbox = LaunchInbox::default();
    inbox.forwarded.push_back(crate::LaunchTarget {
        dir: Some("/project".into()),
        files: vec![String::new()],
    });
    inbox.forwarded.push_back(crate::LaunchTarget {
        dir: Some("/next".into()),
        files: vec![],
    });
    assert!(apply_forwarded(&mut model, &mut inbox).is_err());
    assert_eq!(inbox.forwarded.len(), 1);
    assert_eq!(inbox.forwarded[0].dir.as_deref(), Some("/next"));
    apply_forwarded(&mut model, &mut inbox).unwrap();
    assert!(inbox.forwarded.is_empty());
}

#[test]
fn live_folder_handoffs_do_not_reuse_a_shell_but_files_still_do() {
    let mut model = Workspace::default();
    let mut inbox = LaunchInbox::default();
    let target = |files| crate::LaunchTarget {
        dir: Some("/project".into()),
        files,
    };
    inbox.forwarded.push_back(target(vec![]));
    apply_forwarded(&mut model, &mut inbox).unwrap();
    let restored = model.spaces()[0].active_tab_id;
    inbox.owner = LaunchOwner::Native;
    inbox.forwarded.push_back(target(vec![]));
    apply_forwarded(&mut model, &mut inbox).unwrap();
    assert_eq!(model.spaces()[0].tabs.len(), 2);
    assert_ne!(model.spaces()[0].active_tab_id, restored);
    inbox
        .forwarded
        .push_back(target(vec!["/project/file.txt".into()]));
    apply_forwarded(&mut model, &mut inbox).unwrap();
    assert_eq!(model.spaces()[0].tabs.len(), 3);
    assert!(inbox.forwarded.is_empty());
}

/// Saved tabs, and whether this file may be written again.
fn saved_workspace(path: &Path, home: Option<&str>) -> (Workspace, bool) {
    let bytes = match std::fs::read(path) {
        Ok(bytes) => bytes,
        Err(e) if e.kind() == ErrorKind::NotFound => return (Workspace::default(), true),
        Err(e) => {
            notices::unreadable("tabs", &e.to_string());
            return (Workspace::default(), false);
        }
    };
    let error = match restore_workspace(&bytes, home) {
        Ok((model, repaired)) => {
            if repaired {
                notices::restored_folders();
            }
            return (model, true);
        }
        Err(e) => e,
    };
    log::error!("Could not restore the workspace: {error}");
    let newer = matches!(&error, PersistenceError::UnsupportedVersion(v) if v.as_u64().is_some());
    let kept = notices::set_aside("tabs", path, newer);
    if let Err(e) = &kept {
        notices::unreadable("tabs", &e.to_string());
    }
    (Workspace::default(), kept.is_ok())
}

fn boot(app: &AppHandle) -> Result<(), String> {
    let service = app.state::<WorkspaceService>();
    let mut slot = service.0.session.lock().unwrap();
    if slot.is_some() {
        return Ok(());
    }
    let path = tauri_plugin_store::resolve_store_path(app, WORKSPACE_STORE_NAME)
        .map_err(|e| e.to_string())?;
    let home = dirs::home_dir().as_deref().and_then(local_directory);
    let (mut model, writable) = saved_workspace(&path, home.as_deref());
    let default_env = app.state::<SettingsStore>().read_settings(|settings| {
        settings
            .default_workspace_env
            .strip_prefix("wsl:")
            .filter(|distro| !distro.is_empty())
            .map(|distro| WorkspaceEnv::Wsl {
                distro: distro.to_owned(),
            })
            .unwrap_or_default()
    });
    let env = model
        .spaces()
        .iter()
        .find(|s| Some(s.meta.id.as_str()) == model.active_id())
        .map_or(&default_env, |s| &s.meta.env);
    let restored_home = match env {
        WorkspaceEnv::Local => home.clone(),
        WorkspaceEnv::Wsl { distro } => workspace::wsl_home(distro.clone()).ok(),
    };
    let registry = app.state::<workspace::WorkspaceRegistry>();
    if let Some(restored_home) = &restored_home {
        let _ = registry.authorize(workspace::resolve_path(restored_home, env));
    }
    let launch_dir = local_directory(&workspace::resolve_launch_dir());
    {
        let inbox = app.state::<Mutex<LaunchInbox>>();
        let mut inbox = inbox.lock().unwrap();
        persistence::boot_workspace(
            &mut model,
            BootOptions {
                explicit_launch_dir: inbox.pending.dir.clone(),
                launch_dir,
                home,
                restored_home,
                default_env,
                now: now(),
            },
        )
        .map_err(|e| format!("{e:?}"))?;
        open_files(&mut model, &inbox.pending.files)?;
        apply_forwarded(&mut model, &mut inbox)?;
        inbox.owner = LaunchOwner::Native;
        inbox.pending = Default::default();
    }
    for (env, cwd) in persistence::restored_cwds(&model) {
        let _ = registry.authorize(workspace::resolve_path(&cwd, &env));
    }
    let ids = model
        .spaces()
        .iter()
        .map(|s| s.meta.id.clone())
        .collect::<Vec<_>>();
    let session = slot.insert(Session {
        model,
        path: writable.then_some(path),
        generation: 0,
        saved: 0,
        pending_plan: None,
        deadline: Instant::now(),
        scheduled: false,
        published_diffs: HashSet::new(),
        agent_tabs: Default::default(),
    });
    session.publish(&app.state::<StateStream>(), &ids);
    service.changed(session);
    Ok(())
}

pub(crate) fn open_pending(app: &AppHandle) -> Result<(), String> {
    let service = app.state::<WorkspaceService>();
    service.with_session(|s| {
        let state = app.state::<Mutex<LaunchInbox>>();
        let mut inbox = state.lock().unwrap();
        if inbox.pending.files.is_empty() && inbox.forwarded.is_empty() {
            return Ok(());
        }
        open_files(&mut s.model, &inbox.pending.files)?;
        inbox.pending = Default::default();
        apply_forwarded(&mut s.model, &mut inbox)?;
        let id = s
            .model
            .active_id()
            .expect("boot selected a space")
            .to_string();
        s.publish(&app.state::<StateStream>(), &[id]);
        service.changed(s);
        Ok(())
    })
}

#[tauri::command]
#[specta::specta]
pub(crate) async fn workspace_boot(webview: Webview) -> Result<(), String> {
    let app = main_app(&webview)?;
    fs::blocking(move || boot(&app)).await
}

#[tauri::command]
#[specta::specta]
pub(crate) async fn workspace_command(
    webview: Webview,
    command: WorkspaceCommand,
) -> Result<Option<TabId>, String> {
    let app = main_app(&webview)?;
    fs::blocking(move || {
        let service = app.state::<WorkspaceService>();
        service.with_session(|s| {
            let mut affected = s.model.affected_spaces(&command);
            let create = matches!(command, WorkspaceCommand::CreateSpace { .. });
            let result = s.model.apply(command, now()).map_err(|e| match e {
                WorkspaceError::LayoutChanged => "The tabs just changed. Try again.".into(),
                e => format!("{e:?}"),
            })?;
            if create {
                affected.extend(s.model.active_id().map(str::to_owned));
            }
            if s.publish(&app.state::<StateStream>(), &affected) {
                service.changed(s);
            }
            Ok(result)
        })
    })
    .await
}

#[tauri::command]
#[specta::specta]
pub(crate) async fn workspace_switch_environment(
    webview: Webview,
    space_id: String,
    env: WorkspaceEnv,
) -> Result<Vec<u32>, String> {
    let app = main_app(&webview)?;
    fs::blocking(move || {
        let service = app.state::<WorkspaceService>();
        let changing = service.with_session(|s| {
            s.model
                .environment_change_needed(&space_id, &env)
                .map_err(|e| format!("{e:?}"))
        })?;
        if !changing {
            return Ok(Vec::new());
        }
        let home = match &env {
            WorkspaceEnv::Local => dirs::home_dir()
                .as_deref()
                .and_then(local_directory)
                .ok_or("Home directory is unavailable. Check that it exists and is accessible.")?,
            WorkspaceEnv::Wsl { distro } => workspace::wsl_home(distro.clone())?,
        };
        service.with_session(|s| {
            let disposed = s
                .model
                .switch_environment(&space_id, env.clone(), home.clone(), now())
                .map_err(|e| format!("{e:?}"))?;
            let _ = app
                .state::<workspace::WorkspaceRegistry>()
                .authorize(workspace::resolve_path(&home, &env));
            let ids = s
                .model
                .spaces()
                .iter()
                .map(|space| space.meta.id.clone())
                .collect::<Vec<_>>();
            if s.publish(&app.state::<StateStream>(), &ids) {
                service.changed(s);
            }
            Ok(disposed)
        })
    })
    .await
}

#[tauri::command]
#[specta::specta]
pub(crate) async fn workspace_pane(
    webview: Webview,
    tab_id: TabId,
    action: PaneAction,
) -> Result<Option<u32>, String> {
    let app = main_app(&webview)?;
    fs::blocking(move || {
        let service = app.state::<WorkspaceService>();
        service.with_session(|s| {
            #[cfg(any(target_os = "macos", target_os = "linux"))]
            if let PaneAction::SetCwd { leaf_id, .. } = &action {
                if app.state::<PtyState>().following_folder(*leaf_id) {
                    return Ok(None);
                }
            }
            service.apply_pane(s, &app.state::<StateStream>(), tab_id, action)
        })
    })
    .await
}

impl WorkspaceService {
    fn apply_pane(
        &self,
        s: &mut Session,
        stream: &StateStream,
        tab: TabId,
        action: PaneAction,
    ) -> Result<Option<u32>, String> {
        if let PaneAction::SetCwd { leaf_id, cwd } = &action {
            if s.model.pane_cwd_matches(tab, *leaf_id, cwd) {
                return Ok(None);
            }
        }
        let space = s
            .model
            .space_for_tab(tab)
            .ok_or("UnknownTab")?
            .meta
            .id
            .clone();
        let result = s
            .model
            .apply_pane(tab, action)
            .map_err(|e| format!("{e:?}"))?;
        if s.publish(stream, &[space]) {
            self.changed(s);
        }
        Ok(result)
    }
}

impl WorkspaceService {
    pub(crate) fn pane_folder(&self, leaf: u32) -> Option<String> {
        self.with_session(|s| {
            Ok(local_pane(&s.model, leaf).and_then(|(_, cwd)| cwd.map(str::to_owned)))
        })
        .ok()
        .flatten()
    }

    #[cfg(any(target_os = "macos", target_os = "linux"))]
    pub(crate) fn replace_folder(
        &self,
        stream: &StateStream,
        leaf: u32,
        expected: Option<&str>,
        cwd: &str,
        live: impl FnOnce() -> bool,
    ) -> bool {
        self.with_session(|s| {
            let Some((tab, current)) = local_pane(&s.model, leaf) else {
                return Ok(false);
            };
            if current != expected || !live() {
                return Ok(false);
            }
            self.apply_pane(
                s,
                stream,
                tab,
                PaneAction::SetCwd {
                    leaf_id: leaf,
                    cwd: cwd.into(),
                },
            )?;
            Ok(true)
        })
        .unwrap_or(false)
    }
}

fn local_pane(model: &Workspace, leaf: u32) -> Option<(TabId, Option<&str>)> {
    model
        .spaces()
        .iter()
        .filter(|s| s.meta.env == WorkspaceEnv::Local)
        .flat_map(|s| &s.tabs)
        .find_map(|tab| match &tab.kind {
            TabKind::Terminal(t) if t.tree.has_leaf(leaf) => Some((tab.id, t.tree.leaf_cwd(leaf))),
            _ => None,
        })
}

#[tauri::command]
#[specta::specta]
pub(crate) async fn workspace_close_plan(
    webview: Webview,
    target: CloseTarget,
) -> Result<ClosePlan, String> {
    let app = main_app(&webview)?;
    fs::blocking(move || {
        let policy = close_policy(&app);
        let ptys = app.state::<PtyState>();
        let running = (target == CloseTarget::Window).then(|| losses::running(&app));
        app.state::<WorkspaceService>().with_session(|s| {
            let plan = match &running {
                Some(running) => quit_plan(&s.model, losses::of(&app, running, &s.model)),
                None => s
                    .model
                    .close_plan(target, policy, |leaf| ptys.pane_has_process("main", leaf)),
            }
            .map_err(|e| format!("{e:?}"))?;
            s.pending_plan = Some(plan.clone());
            Ok(plan)
        })
    })
    .await
}

#[tauri::command]
#[specta::specta]
pub(crate) async fn workspace_close(
    webview: Webview,
    confirmed: ClosePlan,
) -> Result<CloseOutcome, String> {
    let app = main_app(&webview)?;
    fs::blocking(move || {
        let policy = close_policy(&app);
        let ptys = app.state::<PtyState>();
        let service = app.state::<WorkspaceService>();
        let running = (confirmed.target == CloseTarget::Window).then(|| losses::running(&app));
        service.with_session(|s| {
            if s.pending_plan.as_ref() != Some(&confirmed) {
                return Err("StaleClosePlan".into());
            }
            s.pending_plan = None;
            if let Some(running) = &running {
                let now = losses::of(&app, running, &s.model);
                if !now.iter().all(|loss| loss.agreed(&confirmed.losses)) {
                    return Err("StaleClosePlan".into());
                }
                return Ok(CloseOutcome {
                    dispose_leaf_ids: vec![],
                    affected_space_ids: confirmed.affected_space_ids,
                    close_window: true,
                });
            }
            let result = s
                .model
                .apply_close(confirmed, policy, |leaf| {
                    ptys.pane_has_process("main", leaf)
                })
                .map_err(|e| format!("{e:?}"))?;
            if !result.close_window {
                s.publish(&app.state::<StateStream>(), &result.affected_space_ids);
                service.changed(s);
            }
            Ok(result)
        })
    })
    .await
}

#[tauri::command]
#[specta::specta]
pub(crate) async fn workspace_flush(webview: Webview) -> Result<(), String> {
    let app = main_app(&webview)?;
    fs::blocking(move || app.state::<WorkspaceService>().flush()).await
}

#[cfg(test)]
#[path = "tests/service.rs"]
mod tests;

pub(crate) mod assistant;
