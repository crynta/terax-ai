use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Mutex, MutexGuard, PoisonError};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use tauri::{AppHandle, Manager};
use tauri_plugin_updater::{Update, UpdaterBuilder, UpdaterExt};
use terax_state::updater::{
    self, CheckResult, ManualUpdateInfo, NativeUpdateInfo, Patience, UpdaterSnapshot, UpdaterStatus,
};
use terax_state::Change;

use super::{palette, state_stream::StateStream, workspace_state::losses::on_quit};

const TOPIC: &str = "updater";
const GITHUB_LATEST_RELEASE: &str = "https://api.github.com/repos/crynta/terax-ai/releases/latest";
const MAX_RELEASE_JSON_BYTES: usize = 2 * 1024 * 1024;
const MAX_NOTES_BYTES: usize = 64 * 1024;
const CHECK_TIMEOUT: Duration = Duration::from_secs(30);
const DOWNLOAD_TIMEOUT: Duration = Duration::from_secs(10 * 60);
const RECHECK: Duration = Duration::from_secs(2);
const PROGRESS_INTERVAL: Duration = Duration::from_millis(100);

#[derive(Default)]
struct State {
    snapshot: UpdaterSnapshot,
    native_update: Option<Update>,
}

impl State {
    fn publish(&self, app: &AppHandle) {
        let data =
            serde_json::to_value(&self.snapshot).expect("the updater snapshot has a JSON shape");
        app.state::<StateStream>()
            .publish(TOPIC, Change::Replace(data));
    }
}

#[derive(Default)]
pub struct Updater {
    state: Mutex<State>,
    started: AtomicBool,
    /// Wakes a waiting update when the person restarts now or puts it off.
    answered: tokio::sync::Notify,
    restart_now: AtomicBool,
}

impl Updater {
    fn lock(&self) -> MutexGuard<'_, State> {
        self.state.lock().unwrap_or_else(PoisonError::into_inner)
    }
}

pub fn initialize(app: &AppHandle) {
    app.state::<Updater>().lock().publish(app);
}

/// Check once after the main window supplies the migrated last-check time.
pub fn start_after_migration(app: &AppHandle, last_check: Option<u64>) {
    if !cfg!(all(windows, feature = "bench")) && begin_check(app, false, last_check) {
        tauri::async_runtime::spawn(run_check(app.clone()));
    }
}

fn begin_check(app: &AppHandle, manual: bool, last_check: Option<u64>) -> bool {
    let updater = app.state::<Updater>();
    let mut state = updater.lock();
    let prior_last_check = state.snapshot.last_check;
    state.snapshot.last_check = prior_last_check.max(last_check);
    let schedule = manual || !updater.started.swap(true, Ordering::Relaxed);
    let started = schedule && state.snapshot.begin_check(now_ms(), manual);
    if started {
        state.native_update = None;
    }
    if started || state.snapshot.last_check != prior_last_check {
        state.publish(app);
    }
    started
}

fn now_ms() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_millis()
        .try_into()
        .unwrap_or(u64::MAX)
}

enum Release {
    Native(Box<Update>),
    Manual(ManualUpdateInfo),
}

async fn available_release(app: &AppHandle) -> Result<Option<Release>, String> {
    if cfg!(target_os = "linux") {
        return linux_release(&app.package_info().version.to_string())
            .await
            .map(|release| release.map(Release::Manual));
    }
    check_native(app.updater_builder(), CHECK_TIMEOUT)
        .await
        .map(|release| release.map(|update| Release::Native(Box::new(update))))
        .map_err(|error| error.to_string())
}

async fn check_native(
    builder: UpdaterBuilder,
    check_timeout: Duration,
) -> tauri_plugin_updater::Result<Option<Update>> {
    let mut release = builder.timeout(check_timeout).build()?.check().await?;
    if let Some(update) = &mut release {
        update.timeout = Some(DOWNLOAD_TIMEOUT);
    }
    Ok(release)
}

#[derive(serde::Deserialize)]
struct GithubRelease {
    tag_name: String,
    body: Option<String>,
    html_url: String,
}

async fn linux_release(current: &str) -> Result<Option<ManualUpdateInfo>, String> {
    // Linux bypasses the plugin check that would otherwise install this provider.
    let _ = rustls::crypto::ring::default_provider().install_default();
    let client = reqwest::Client::builder()
        .user_agent(concat!("Terax/", env!("CARGO_PKG_VERSION")))
        .timeout(CHECK_TIMEOUT)
        .build()
        .map_err(|error| error.to_string())?;
    let mut response = client
        .get(GITHUB_LATEST_RELEASE)
        .header(reqwest::header::ACCEPT, "application/vnd.github+json")
        .send()
        .await
        .map_err(|error| error.to_string())?;
    if !response.status().is_success() {
        return Err(format!("GitHub API {}", response.status().as_u16()));
    }
    let mut bytes = Vec::new();
    while let Some(chunk) = response.chunk().await.map_err(|error| error.to_string())? {
        if chunk.len() > MAX_RELEASE_JSON_BYTES - bytes.len() {
            return Err("GitHub release response is too large".into());
        }
        bytes.extend_from_slice(&chunk);
    }
    let data =
        serde_json::from_slice::<GithubRelease>(&bytes).map_err(|error| error.to_string())?;
    if !updater::is_newer(&data.tag_name, current) {
        return Ok(None);
    }
    let version = data.tag_name.strip_prefix('v').unwrap_or(&data.tag_name);
    // The UI includes the tag in distro install commands that users can copy.
    if version.len() > 128
        || !version
            .bytes()
            .all(|byte| byte.is_ascii_alphanumeric() || b".+-".contains(&byte))
    {
        return Err("invalid GitHub release version".into());
    }
    let release_url = reqwest::Url::parse(&data.html_url).map_err(|error| error.to_string())?;
    if release_url.scheme() != "https"
        || release_url.host_str() != Some("github.com")
        || release_url.port().is_some()
        || !release_url.username().is_empty()
        || release_url.password().is_some()
        || !release_url
            .path()
            .starts_with("/crynta/terax-ai/releases/tag/")
    {
        return Err("invalid GitHub release URL".into());
    }
    Ok(Some(ManualUpdateInfo {
        version: version.to_owned(),
        current_version: current.to_owned(),
        body: bounded_notes(data.body.unwrap_or_default()),
        release_url: release_url.into(),
    }))
}

fn bounded_notes(mut body: String) -> String {
    body.truncate(body.floor_char_boundary(MAX_NOTES_BYTES));
    body
}

async fn run_check(app: AppHandle) {
    let (result, native_update) = match available_release(&app).await {
        Ok(Some(Release::Native(update))) => (
            CheckResult::Available(NativeUpdateInfo {
                version: update.version.clone(),
                body: update.body.clone().map(bounded_notes),
            }),
            Some(*update),
        ),
        Ok(Some(Release::Manual(info))) => (CheckResult::ManualAvailable(info), None),
        Ok(None) => {
            let checked_at = now_ms();
            let history_app = app.clone();
            let result = tauri::async_runtime::spawn_blocking(move || {
                palette::history_store(&history_app)?
                    .set_last_check(checked_at)
                    .map_err(|error| error.to_string())
            })
            .await;
            let result = match result {
                Ok(Ok(())) => CheckResult::Current { checked_at },
                Ok(Err(error)) => {
                    CheckResult::Failed(format!("Could not save the update check time: {error}"))
                }
                Err(error) => {
                    CheckResult::Failed(format!("Could not save the update check time: {error}"))
                }
            };
            (result, None)
        }
        Err(error) => (CheckResult::Failed(error), None),
    };
    let updater = app.state::<Updater>();
    let mut state = updater.lock();
    state.snapshot.finish_check(result);
    state.native_update = native_update;
    state.publish(&app);
}

#[tauri::command]
#[specta::specta]
pub async fn updater_check_now(app: AppHandle) -> Result<(), String> {
    if begin_check(&app, true, None) {
        tauri::async_runtime::spawn(run_check(app));
    }
    Ok(())
}

#[tauri::command]
#[specta::specta]
pub async fn updater_download_and_install(app: AppHandle) -> Result<(), String> {
    let update = {
        let updater = app.state::<Updater>();
        let mut state = updater.lock();
        if !state.snapshot.begin_install() {
            return Ok(());
        }
        let update = state
            .native_update
            .take()
            .expect("native update handle is set when an update is available");
        state.publish(&app);
        update
    };
    tauri::async_runtime::spawn(install(app, update));
    Ok(())
}

async fn install(app: AppHandle, update: Update) {
    let updater = app.state::<Updater>();
    let mut last_progress = None::<Instant>;
    let download = update
        .download(
            |bytes, length| {
                let mut state = updater.lock();
                state.snapshot.download_progress(bytes as u64, length);
                if last_progress.is_none_or(|last| last.elapsed() >= PROGRESS_INTERVAL) {
                    state.publish(&app);
                    last_progress = Some(Instant::now());
                }
            },
            || {},
        )
        .await;
    let result = match download {
        Ok(bytes) => match free_to_restart(&app).await {
            Ok(false) => return,
            Ok(true) => {
                {
                    let mut state = updater.lock();
                    state.snapshot.finish_download();
                    state.publish(&app);
                }
                let saving = app.clone();
                install_on_blocking_pool(
                    move || crate::save_everything(&saving),
                    move || update.install(bytes).map_err(|error| error.to_string()),
                )
                .await
            }
            Err(error) => Err(error),
        },
        Err(error) => Err(error.to_string()),
    };
    match result {
        Ok(()) => {
            app.state::<super::orchestration::Service>().leaving();
            app.request_restart()
        }
        Err(error) => {
            let mut state = updater.lock();
            state.snapshot.fail_install(error);
            state.publish(&app);
        }
    }
}

/// False when the person put it off. The next check offers the update again.
async fn free_to_restart(app: &AppHandle) -> Result<bool, String> {
    let updater = app.state::<Updater>();
    updater.restart_now.store(false, Ordering::Release);
    let started = Instant::now();
    let mut patience = Patience::default();
    loop {
        let reader = app.clone();
        let losses = super::fs::blocking(move || Ok(on_quit(&reader))).await?;
        if patience.may_restart(&losses, started.elapsed().as_millis() as u64) {
            return Ok(true);
        }
        {
            let mut state = updater.lock();
            if state.snapshot.wait(losses) {
                state.publish(app);
            }
        }
        let _ = tokio::time::timeout(RECHECK, updater.answered.notified()).await;
        if updater.restart_now.load(Ordering::Acquire) {
            return Ok(true);
        }
        if !matches!(
            updater.lock().snapshot.status,
            UpdaterStatus::Waiting { .. }
        ) {
            return Ok(false);
        }
    }
}

/// Install a downloaded update without waiting any longer.
#[tauri::command]
#[specta::specta]
pub async fn updater_restart_now(app: AppHandle) -> Result<(), String> {
    let updater = app.state::<Updater>();
    if matches!(
        updater.lock().snapshot.status,
        UpdaterStatus::Waiting { .. }
    ) {
        updater.restart_now.store(true, Ordering::Release);
        updater.answered.notify_one();
    }
    Ok(())
}

/// On Windows a successful installer never returns: it ends the process
/// without an exit event, so everything has to be saved before it.
async fn install_on_blocking_pool(
    save: impl FnOnce() + Send + 'static,
    installer: impl FnOnce() -> Result<(), String> + Send + 'static,
) -> Result<(), String> {
    tauri::async_runtime::spawn_blocking(|| {
        save();
        installer()
    })
    .await
    .map_err(|error| format!("Installer task failed: {error}"))?
}

#[tauri::command]
#[specta::specta]
pub async fn updater_dismiss(app: AppHandle) -> Result<(), String> {
    let updater = app.state::<Updater>();
    let mut state = updater.lock();
    if state.snapshot.dismiss() {
        state.native_update = None;
        state.publish(&app);
        updater.answered.notify_one();
    }
    Ok(())
}

#[cfg(test)]
#[path = "updater/tests/install.rs"]
mod tests;
