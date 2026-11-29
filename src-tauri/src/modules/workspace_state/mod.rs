use std::io::ErrorKind;
use std::path::PathBuf;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use serde_json::Value;
use tauri::{AppHandle, Manager, Webview};
use tauri_plugin_store::StoreExt;
use terax_state::workspace::close::{CloseOutcome, ClosePlan, ClosePolicy, CloseTarget};
use terax_state::workspace::pane::PaneAction;
use terax_state::workspace::persistence::{self, BootOptions, WORKSPACE_STORE_NAME};
use terax_state::workspace::{OpenTab, TabId, Workspace, WorkspaceCommand, WorkspaceEnv};
use terax_state::StateHub;

use crate::modules::{fs, pty::PtyState, state_stream::StateStream, workspace};
use crate::{LaunchInbox, LaunchOwner};

const DEBOUNCE: Duration = Duration::from_secs(3);

struct Session {
    model: Workspace,
    path: PathBuf,
    pending_plan: Option<ClosePlan>,
    generation: u64,
    saved: u64,
    deadline: Instant,
    scheduled: bool,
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

fn publish(hub: &StateHub, model: &Workspace, ids: &[String]) -> bool {
    let mut updates = vec![("workspace".into(), Some(serde_json::json!(model.view())))];
    updates.extend(ids.iter().map(|id| {
        (
            format!("space:{id}"),
            model.space_view(id).map(|view| serde_json::json!(view)),
        )
    }));
    hub.replace_topics(updates)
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
            loop {
                let delay = {
                    let mut slot = service.0.session.lock().unwrap();
                    let Some(session) = slot.as_mut() else { return };
                    let delay = session.deadline.saturating_duration_since(Instant::now());
                    if delay.is_zero() || session.saved == session.generation {
                        session.scheduled = false;
                        if session.saved == session.generation {
                            return;
                        }
                    }
                    delay
                };
                if delay.is_zero() {
                    if let Err(e) = fs::blocking(move || service.flush()).await {
                        log::error!("Could not save workspace: {e}");
                    }
                    return;
                }
                tokio::time::sleep(delay).await;
            }
        });
    }

    pub(crate) fn flush(&self) -> Result<(), String> {
        let mut last_write = self.0.last_write.lock().unwrap();
        let (path, generation, bytes, indexes) = {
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
                persistence::active_tab_indexes(&session.model),
            )
        };
        if last_write.as_ref() != Some(&bytes) {
            std::fs::create_dir_all(path.parent().ok_or("missing workspace directory")?)
                .map_err(|e| e.to_string())?;
            fs::file::write_atomic(&path, &bytes).map_err(|e| e.to_string())?;
            *last_write = Some(bytes);
        }
        self.with_session(|session| {
            session.saved = generation;
            persistence::record_saved_active_tab_indexes(&mut session.model, indexes);
            Ok(())
        })
    }
}

fn preference(app: &AppHandle, key: &str) -> Option<Value> {
    if let Some(store) = app.get_store("terax-settings.json") {
        return store.get(key);
    }
    let path = tauri_plugin_store::resolve_store_path(app, "terax-settings.json").ok()?;
    let settings: Value = serde_json::from_slice(&std::fs::read(path).ok()?).ok()?;
    settings.get(key).cloned()
}

fn close_policy(app: &AppHandle) -> ClosePolicy {
    ClosePolicy {
        confirm_running_terminal: preference(app, "confirmCloseRunningTerminal")
            .and_then(|v| v.as_bool())
            .unwrap_or(true),
    }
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

fn boot(app: &AppHandle) -> Result<(), String> {
    let service = app.state::<WorkspaceService>();
    let mut slot = service.0.session.lock().unwrap();
    if slot.is_some() {
        return Ok(());
    }
    let path = tauri_plugin_store::resolve_store_path(app, WORKSPACE_STORE_NAME)
        .map_err(|e| e.to_string())?;
    let mut model = match std::fs::read(&path) {
        Ok(bytes) => persistence::load_workspace(&bytes).map_err(|e| e.to_string())?,
        Err(e) if e.kind() == ErrorKind::NotFound => Workspace::default(),
        Err(e) => return Err(e.to_string()),
    };
    let default_env = preference(app, "defaultWorkspaceEnv")
        .and_then(|v| {
            v.as_str()?
                .strip_prefix("wsl:")
                .filter(|d| !d.is_empty())
                .map(|d| WorkspaceEnv::Wsl {
                    distro: d.to_owned(),
                })
        })
        .unwrap_or_default();
    let env = model
        .spaces()
        .iter()
        .find(|s| Some(s.meta.id.as_str()) == model.active_id())
        .map_or(&default_env, |s| &s.meta.env);
    let home = dirs::home_dir().as_deref().map(fs::to_canon);
    let restored_home = match env {
        WorkspaceEnv::Local => home.clone(),
        WorkspaceEnv::Wsl { distro } => workspace::wsl_home(distro.clone()).ok(),
    };
    let registry = app.state::<workspace::WorkspaceRegistry>();
    if let Some(restored_home) = &restored_home {
        let _ = registry.authorize(workspace::resolve_path(restored_home, env));
    }
    let launch_dir = Some(fs::to_canon(workspace::resolve_launch_dir()));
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
    publish(&app.state::<StateStream>().hub, &model, &ids);
    let session = slot.insert(Session {
        model,
        path,
        generation: 0,
        saved: 0,
        pending_plan: None,
        deadline: Instant::now(),
        scheduled: false,
    });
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
        publish(&app.state::<StateStream>().hub, &s.model, &[id]);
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
            if publish(&app.state::<StateStream>().hub, &s.model, &affected) {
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
                .map(fs::to_canon)
                .ok_or("could not resolve home directory")?,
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
            if publish(&app.state::<StateStream>().hub, &s.model, &ids) {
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
            if publish(&app.state::<StateStream>().hub, &s.model, &[space]) {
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
                publish(
                    &app.state::<StateStream>().hub,
                    &s.model,
                    &result.affected_space_ids,
                );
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
