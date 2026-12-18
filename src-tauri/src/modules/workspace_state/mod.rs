use std::collections::{HashMap, HashSet};
use std::io::ErrorKind;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use tauri::{AppHandle, Manager, Webview};
use terax_state::settings_store::SettingsStore;
use terax_state::workspace::close::{CloseOutcome, ClosePlan, ClosePolicy, CloseTarget};
use terax_state::workspace::pane::PaneAction;
use terax_state::workspace::persistence::{self, BootOptions, WORKSPACE_STORE_NAME};
use terax_state::workspace::{OpenTab, TabId, TabKind, Workspace, WorkspaceCommand, WorkspaceEnv};

use crate::modules::{fs, pty::PtyState, state_stream::StateStream, workspace};
use crate::{LaunchInbox, LaunchOwner};

const DEBOUNCE: Duration = Duration::from_secs(3);
const FIRST_RETRY: Duration = Duration::from_secs(1);
const MAX_RETRY: Duration = Duration::from_secs(30);

struct Session {
    model: Workspace,
    path: PathBuf,
    pending_plan: Option<ClosePlan>,
    generation: u64,
    saved: u64,
    deadline: Instant,
    scheduled: bool,
    published_diffs: HashSet<TabId>,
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
            let slot = self.0.session.lock().unwrap();
            let Some(session) = slot.as_ref() else {
                return Ok(());
            };
            if session.saved == session.generation {
                return Ok(());
            }
            (
                session.path.clone(),
                session.generation,
                persistence::save_workspace(&session.model).map_err(|e| e.to_string())?,
                persistence::active_tab_ids(&session.model),
            )
        };
        if last_write.as_ref() != Some(&bytes) {
            write_workspace(&path, &bytes)?;
            *last_write = Some(bytes);
        }
        self.with_session(|session| {
            session.saved = generation;
            persistence::record_saved_active_tab_ids(&mut session.model, active_tabs);
            Ok(())
        })
    }
}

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

    // A disconnected volume can leave an empty mount directory behind. Only
    // repair a missing subdirectory when an ancestor is on the mounted device.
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
    // Mapped drives and removable media can return with the same letter.
    let root = [letter as u16, b':' as u16, b'\\' as u16, 0];
    // SAFETY: root is a NUL-terminated drive root, alive for this call.
    matches!(
        unsafe { GetDriveTypeW(root.as_ptr()) },
        DRIVE_FIXED | DRIVE_RAMDISK
    )
}

fn missing_local_directory(saved: &str) -> bool {
    let path = Path::new(saved);
    // An unavailable share or disconnected drive can come back on the next launch.
    if !path.is_absolute() || saved.starts_with("//") || saved.starts_with(r"\\") {
        return false;
    }
    #[cfg(windows)]
    if !local_drive(path) {
        return false;
    }

    // Stop at the first entry that still exists. A dangling symlink or
    // junction can point to a disconnected volume, so keep its saved path.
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
) -> Result<Workspace, persistence::PersistenceError> {
    let mut missing = HashMap::new();
    persistence::load_workspace_with_local_dirs(bytes, |dir| {
        let deleted = *missing
            .entry(dir.clone())
            .or_insert_with(|| missing_local_directory(&dir));
        if deleted {
            home.map(str::to_owned)
        } else {
            Some(dir)
        }
    })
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
    let mut model = match std::fs::read(&path) {
        Ok(bytes) => restore_workspace(&bytes, home.as_deref()).map_err(|e| e.to_string())?,
        Err(e) if e.kind() == ErrorKind::NotFound => Workspace::default(),
        Err(e) => return Err(e.to_string()),
    };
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
        path,
        generation: 0,
        saved: 0,
        pending_plan: None,
        deadline: Instant::now(),
        scheduled: false,
        published_diffs: HashSet::new(),
    });
    session.publish(&app.state::<StateStream>(), &ids);
    service.changed(session);
    Ok(())
}

#[cfg(target_os = "macos")]
pub(crate) fn open_pending(app: &AppHandle) -> Result<(), String> {
    let service = app.state::<WorkspaceService>();
    service.with_session(|s| {
        let state = app.state::<Mutex<LaunchInbox>>();
        let mut inbox = state.lock().unwrap();
        if inbox.pending.files.is_empty() {
            return Ok(());
        }
        open_files(&mut s.model, &inbox.pending.files)?;
        inbox.pending = Default::default();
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
            let result = s
                .model
                .apply(command, now())
                .map_err(|e| format!("{e:?}"))?;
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
            if let PaneAction::SetCwd { leaf_id, cwd } = &action {
                if s.model.pane_cwd_matches(tab_id, *leaf_id, cwd) {
                    return Ok(None);
                }
            }
            let space = s
                .model
                .space_for_tab(tab_id)
                .ok_or("UnknownTab")?
                .meta
                .id
                .clone();
            let result = s
                .model
                .apply_pane(tab_id, action)
                .map_err(|e| format!("{e:?}"))?;
            if s.publish(&app.state::<StateStream>(), &[space]) {
                service.changed(s);
            }
            Ok(result)
        })
    })
    .await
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
        app.state::<WorkspaceService>().with_session(|s| {
            let plan = s
                .model
                .close_plan(target, policy, |leaf| ptys.pane_has_process("main", leaf))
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
        service.with_session(|s| {
            if s.pending_plan.as_ref() != Some(&confirmed) {
                return Err("StaleClosePlan".into());
            }
            s.pending_plan = None;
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
