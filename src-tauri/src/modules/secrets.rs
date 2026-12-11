//! Secret storage with platform-appropriate backends.
//!
//! - macOS: macOS Keychain (via `keyring` crate)
//! - Windows: Credential Manager (via `keyring` crate)
//! - Linux: a file in the app's local data dir, mode 0600. The default
//!   `keyring` backend on Linux is the Secret Service over D-Bus, which
//!   silently fails on systems without gnome-keyring/kwallet (and on the
//!   "login" collection not being created). For an open-source desktop
//!   app shipped via AppImage/deb/rpm, we cannot assume a keyring daemon
//!   exists. The file backend is the same approach Brave/Chromium fall
//!   back to in that scenario; user-only file permissions provide the
//!   isolation the secret-service collection would have otherwise.
//!
//! The frontend talks to `secrets_get`, `secrets_set`, `secrets_delete`,
//! and `secrets_get_all` — no platform branching in JS.
//!
//! Native keyring service names are scoped to the configured app identifier.
//! The release identifier retains the original service names.

#[cfg(any(target_os = "linux", all(test, unix)))]
use std::sync::Mutex;

use tauri::{AppHandle, Manager, Runtime};

#[cfg(any(target_os = "linux", all(test, unix)))]
use std::collections::HashMap;
#[cfg(any(target_os = "linux", all(test, unix)))]
use std::fs;
#[cfg(target_os = "linux")]
use std::path::PathBuf;

pub struct SecretsState {
    #[cfg(any(target_os = "linux", all(test, unix)))]
    cache: Mutex<Option<HashMap<String, String>>>,
    #[cfg(not(target_os = "linux"))]
    service_suffix: String,
    #[cfg(all(test, not(target_os = "linux")))]
    keychain: std::sync::Arc<keychain_tests::MockKeychain>,
}

impl SecretsState {
    pub fn new(_identifier: &str) -> Self {
        Self {
            #[cfg(any(target_os = "linux", all(test, unix)))]
            cache: Mutex::new(None),
            #[cfg(not(target_os = "linux"))]
            service_suffix: match _identifier {
                "app.crynta.terax" => String::new(),
                identifier => format!("@{identifier}"),
            },
            #[cfg(all(test, not(target_os = "linux")))]
            keychain: Default::default(),
        }
    }

    #[cfg(not(target_os = "linux"))]
    fn service_name(&self, mut service: String) -> String {
        service.push_str(&self.service_suffix);
        service
    }

    #[cfg(all(not(test), not(target_os = "linux")))]
    fn entry(&self, service: &str, account: &str) -> Result<keyring::Entry, String> {
        keyring::Entry::new(service, account).map_err(|err| err.to_string())
    }
}

#[cfg(any(target_os = "linux", all(test, unix)))]
pub(crate) fn key(service: &str, account: &str) -> String {
    format!("{}::{}", service, account)
}

#[cfg(target_os = "linux")]
fn store_path<R: Runtime>(app: &AppHandle<R>) -> Result<PathBuf, String> {
    let dir = app.path().app_local_data_dir().map_err(|e| e.to_string())?;
    fs::create_dir_all(&dir).map_err(|e| e.to_string())?;
    Ok(dir.join("secrets.json"))
}

#[cfg(target_os = "linux")]
fn read_store<R: Runtime>(app: &AppHandle<R>) -> Result<HashMap<String, String>, String> {
    read_store_at(&store_path(app)?)
}

#[cfg(any(target_os = "linux", all(test, unix)))]
pub(crate) fn read_store_at(path: &std::path::Path) -> Result<HashMap<String, String>, String> {
    if !path.exists() {
        return Ok(HashMap::new());
    }
    let bytes = fs::read(path).map_err(|e| e.to_string())?;
    serde_json::from_slice::<HashMap<String, String>>(&bytes).map_err(|e| e.to_string())
}

#[cfg(any(target_os = "linux", all(test, unix)))]
pub(crate) fn write_store_at(
    path: &std::path::Path,
    map: &HashMap<String, String>,
) -> Result<(), String> {
    use std::io::Write;

    let parent = path.parent().ok_or("secrets path has no parent")?;
    let bytes = serde_json::to_vec(map).map_err(|e| e.to_string())?;
    let mut tmp = tempfile::Builder::new()
        .prefix("secrets.json.")
        .tempfile_in(parent)
        .map_err(|e| e.to_string())?;
    tmp.write_all(&bytes).map_err(|e| e.to_string())?;
    tmp.as_file().sync_all().map_err(|e| e.to_string())?;
    tmp.persist(path).map_err(|e| e.error.to_string())?;
    fs::File::open(parent)
        .and_then(|dir| dir.sync_all())
        .map_err(|e| e.to_string())
}

#[cfg(any(target_os = "linux", all(test, unix)))]
fn mutate_store_at(
    state: &SecretsState,
    path: &std::path::Path,
    update: impl FnOnce(&mut HashMap<String, String>),
    persist: impl FnOnce(&std::path::Path, &HashMap<String, String>) -> Result<(), String>,
) -> Result<(), String> {
    let mut guard = state.cache.lock().map_err(|e| e.to_string())?;
    if guard.is_none() {
        *guard = Some(read_store_at(path)?);
    }
    let mut candidate = guard.as_ref().expect("cache initialized above").clone();
    update(&mut candidate);
    if let Err(error) = persist(path, &candidate) {
        // A rename can succeed before its directory sync fails.
        *guard = read_store_at(path).ok();
        return Err(error);
    }
    *guard = Some(candidate);
    Ok(())
}

#[cfg(target_os = "linux")]
fn with_store<R: Runtime, F, T>(app: &AppHandle<R>, state: &SecretsState, f: F) -> Result<T, String>
where
    F: FnOnce(&mut HashMap<String, String>) -> T,
{
    let mut guard = state.cache.lock().map_err(|e| e.to_string())?;
    if guard.is_none() {
        *guard = Some(read_store(app)?);
    }
    let map = guard.as_mut().expect("cache initialized above");
    Ok(f(map))
}

// The keychain and the Linux file store both block (a locked keychain can wait
// on the user), so every command runs on the blocking pool.
async fn blocking_secret<R: Runtime, T: Send + 'static, A: AsRef<[String]> + Send + 'static>(
    app: AppHandle<R>,
    service: String,
    accounts: A,
    work: impl FnOnce(&AppHandle<R>, &SecretsState, &str, A) -> Result<T, String> + Send + 'static,
) -> Result<T, String> {
    if service.contains('\0') {
        return Err("Service name must not contain NUL".into());
    }
    if accounts
        .as_ref()
        .iter()
        .any(|account| account.contains('\0'))
    {
        return Err("Account name must not contain NUL".into());
    }
    crate::modules::fs::blocking(move || {
        let state = app.state::<SecretsState>();
        #[cfg(not(target_os = "linux"))]
        let service = state.service_name(service);
        work(&app, &state, &service, accounts)
    })
    .await
}

#[tauri::command]
#[specta::specta]
pub async fn secrets_get<R: Runtime>(
    app: AppHandle<R>,
    service: String,
    account: String,
) -> Result<Option<String>, String> {
    blocking_secret(app, service, [account], |app, state, service, [account]| {
        get_secret(app, state, service, &account)
    })
    .await
}

fn get_secret<R: Runtime>(
    app: &AppHandle<R>,
    state: &SecretsState,
    service: &str,
    account: &str,
) -> Result<Option<String>, String> {
    #[cfg(target_os = "linux")]
    {
        let key = key(service, account);
        with_store(app, state, |m| m.get(&key).cloned())
    }
    #[cfg(not(target_os = "linux"))]
    {
        let _ = app;
        match state.entry(service, account)?.get_password() {
            Ok(value) => Ok(Some(value)),
            Err(keyring::Error::NoEntry) => Ok(None),
            Err(err) => Err(err.to_string()),
        }
    }
}

#[tauri::command]
#[specta::specta]
pub async fn secrets_set<R: Runtime>(
    app: AppHandle<R>,
    service: String,
    account: String,
    password: String,
) -> Result<(), String> {
    blocking_secret(
        app,
        service,
        [account],
        move |app, state, service, [account]| set_secret(app, state, service, &account, password),
    )
    .await
}

fn set_secret<R: Runtime>(
    app: &AppHandle<R>,
    state: &SecretsState,
    service: &str,
    account: &str,
    password: String,
) -> Result<(), String> {
    #[cfg(target_os = "linux")]
    {
        let key = key(service, account);
        mutate_store_at(
            state,
            &store_path(app)?,
            |m| {
                m.insert(key, password);
            },
            write_store_at,
        )
    }
    #[cfg(not(target_os = "linux"))]
    {
        let _ = app;
        state
            .entry(service, account)?
            .set_password(&password)
            .map_err(|err| err.to_string())
    }
}

#[tauri::command]
#[specta::specta]
pub async fn secrets_delete<R: Runtime>(
    app: AppHandle<R>,
    service: String,
    account: String,
) -> Result<(), String> {
    blocking_secret(app, service, [account], |app, state, service, [account]| {
        delete_secret(app, state, service, &account)
    })
    .await
}

fn delete_secret<R: Runtime>(
    app: &AppHandle<R>,
    state: &SecretsState,
    service: &str,
    account: &str,
) -> Result<(), String> {
    #[cfg(target_os = "linux")]
    {
        let key = key(service, account);
        mutate_store_at(
            state,
            &store_path(app)?,
            |m| {
                m.remove(&key);
            },
            write_store_at,
        )
    }
    #[cfg(not(target_os = "linux"))]
    {
        let _ = app;
        match state.entry(service, account)?.delete_credential() {
            Ok(()) | Err(keyring::Error::NoEntry) => Ok(()),
            Err(err) => Err(err.to_string()),
        }
    }
}

#[cfg(all(test, unix))]
#[path = "tests/secrets.rs"]
mod tests;

/// Batch read — single IPC roundtrip for the cold-boot fan-out.
#[tauri::command]
#[specta::specta]
pub async fn secrets_get_all<R: Runtime>(
    app: AppHandle<R>,
    service: String,
    accounts: Vec<String>,
) -> Result<Vec<Option<String>>, String> {
    blocking_secret(app, service, accounts, get_all_secrets).await
}

fn get_all_secrets<R: Runtime>(
    app: &AppHandle<R>,
    state: &SecretsState,
    service: &str,
    accounts: Vec<String>,
) -> Result<Vec<Option<String>>, String> {
    #[cfg(target_os = "linux")]
    {
        with_store(app, state, |m| {
            accounts
                .iter()
                .map(|a| m.get(&key(service, a)).cloned())
                .collect()
        })
    }
    #[cfg(not(target_os = "linux"))]
    {
        let _ = app;
        Ok(accounts
            .into_iter()
            .map(|account| {
                state
                    .entry(service, &account)
                    .ok()
                    .and_then(|entry| entry.get_password().ok())
            })
            .collect())
    }
}

#[tauri::command]
#[specta::specta]
pub async fn settings_key_masks<R: Runtime>(
    app: AppHandle<R>,
    service: String,
    accounts: Vec<String>,
) -> Result<Vec<Option<String>>, String> {
    let keys = secrets_get_all(app, service, accounts).await?;
    Ok(keys
        .into_iter()
        .map(|key| key.map(|key| mask_key(&key)))
        .collect())
}

fn mask_key(key: &str) -> String {
    let length = key.chars().count();
    if length <= 8 {
        return "•".repeat(length);
    }
    let prefix: String = key.chars().take(4).collect();
    let suffix: String = key.chars().skip(length - 4).collect();
    format!("{prefix}••••••••{suffix}")
}

#[cfg(test)]
#[path = "secrets/tests/masking.rs"]
mod masking_tests;

#[cfg(all(test, not(target_os = "linux")))]
#[path = "secrets/tests/keychain.rs"]
mod keychain_tests;

#[cfg(test)]
#[path = "secrets/tests/names.rs"]
mod name_tests;
