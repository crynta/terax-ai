use std::fs;
use std::io::{self, Write};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Condvar, Mutex, MutexGuard, PoisonError};
use std::thread::{self, JoinHandle};
use std::time::{Duration, Instant};

use serde_json::{Map, Value};
use tempfile::NamedTempFile;

use crate::settings::{FieldErrors, LspActivation, Settings, SCHEMA_VERSION};
use crate::themes::{validate_theme, Theme};
use crate::{Change, StateHub};

const DEBOUNCE: Duration = Duration::from_millis(200);
const RETRY: Duration = Duration::from_secs(1);

pub const SETTINGS_TOPIC: &str = "settings";
pub const CUSTOM_THEMES_TOPIC: &str = "themes:custom";
const SETTINGS_FILE: &str = "terax-settings.json";
const THEMES_FILE: &str = "terax-custom-themes.json";

pub struct SettingsStore {
    hub: Arc<StateHub>,
    shared: Arc<Shared>,
    worker: Option<JoinHandle<()>>,
}

struct Shared {
    directory: PathBuf,
    state: Mutex<State>,
    changed: Condvar,
    writer: Mutex<()>,
}

struct State {
    settings: Settings,
    themes: Map<String, Value>,
    settings_unavailable: bool,
    themes_unavailable: bool,
    settings_due: Option<Instant>,
    themes_due: Option<Instant>,
    stopping: bool,
}

#[derive(Clone, Copy)]
enum Document {
    Settings,
    Themes,
}

impl Document {
    fn filename(self) -> &'static str {
        match self {
            Self::Settings => SETTINGS_FILE,
            Self::Themes => THEMES_FILE,
        }
    }

    fn deadline(self, state: &mut State) -> &mut Option<Instant> {
        match self {
            Self::Settings => &mut state.settings_due,
            Self::Themes => &mut state.themes_due,
        }
    }

    fn snapshot(self, state: &State) -> Value {
        match self {
            Self::Settings => settings_value(&state.settings),
            Self::Themes => Value::Object(state.themes.clone()),
        }
    }
}

impl SettingsStore {
    pub fn load(directory: &Path, hub: Arc<StateHub>) -> io::Result<Self> {
        let (raw_settings, settings_unavailable) = load_document(directory, Document::Settings);
        let needs_migration = raw_settings.as_ref().is_some_and(|settings| {
            settings
                .get("schemaVersion")
                .and_then(Value::as_u64)
                .and_then(|version| u32::try_from(version).ok())
                .unwrap_or_default()
                < SCHEMA_VERSION
        });
        let settings = Settings::from_store(raw_settings.unwrap_or_default());
        let (themes, themes_unavailable) = load_document(directory, Document::Themes);
        let themes = themes.unwrap_or_default();
        let settings_snapshot = settings_value(&settings);
        let themes_snapshot = themes_value(&themes);
        let shared = Arc::new(Shared {
            directory: directory.to_owned(),
            state: Mutex::new(State {
                settings,
                themes,
                settings_unavailable,
                themes_unavailable,
                settings_due: needs_migration.then(|| Instant::now() + DEBOUNCE),
                themes_due: None,
                stopping: false,
            }),
            changed: Condvar::new(),
            writer: Mutex::new(()),
        });
        let worker = {
            let shared = Arc::clone(&shared);
            thread::Builder::new()
                .name("terax-settings".into())
                .spawn(move || shared.run())?
        };
        hub.publish(SETTINGS_TOPIC, Change::Replace(settings_snapshot));
        hub.publish(CUSTOM_THEMES_TOPIC, Change::Replace(themes_snapshot));
        Ok(Self {
            hub,
            shared,
            worker: Some(worker),
        })
    }

    pub fn read<T>(&self, select: impl FnOnce(&Settings) -> T) -> T {
        select(&self.shared.lock().settings)
    }

    pub fn update(&self, patch: Map<String, Value>) -> Result<(), FieldErrors> {
        self.change_settings(|settings| settings.apply_patch(patch))
    }

    pub fn reset(&self, keys: &[String]) -> Result<(), FieldErrors> {
        self.change_settings(|settings| settings.reset(keys))
    }

    pub fn set_lsp_activation(
        &self,
        id: String,
        value: Option<LspActivation>,
    ) -> Result<(), FieldErrors> {
        self.change_settings(|settings| {
            let mut activation = settings.lsp_activation.clone();
            if let Some(value) = value {
                activation.insert(id, value);
            } else {
                activation.remove(&id);
            }
            let activation = serde_json::to_value(activation).expect("serializable LSP activation");
            settings.apply_patch(Map::from_iter([("lspActivation".to_owned(), activation)]))
        })
    }

    fn change_settings(
        &self,
        change: impl FnOnce(&mut Settings) -> Result<(), FieldErrors>,
    ) -> Result<(), FieldErrors> {
        let mut state = self.shared.lock();
        if state.settings_unavailable {
            return Err(FieldErrors::from([(
                "store".into(),
                "The settings file could not be read".into(),
            )]));
        }
        change(&mut state.settings)?;
        state.settings_due = Some(Instant::now() + DEBOUNCE);
        // Publish while holding the reducer lock so windows see commit order.
        self.hub.publish(
            SETTINGS_TOPIC,
            Change::Replace(settings_value(&state.settings)),
        );
        self.shared.changed.notify_one();
        Ok(())
    }

    pub fn save_theme(&self, theme: Theme) -> Result<(), String> {
        let theme = theme.validate()?;
        let id = theme.id.clone();
        let theme = serde_json::to_value(theme).expect("serializable theme");
        self.change_themes(&id, Some(theme))
    }

    pub fn delete_theme(&self, id: &str) -> Result<(), String> {
        self.change_themes(id, None)
    }

    fn change_themes(&self, id: &str, theme: Option<Value>) -> Result<(), String> {
        let mut state = self.shared.lock();
        if state.themes_unavailable {
            return Err("The custom themes file could not be read".into());
        }
        let mut next = state
            .themes
            .get("themes")
            .and_then(Value::as_array)
            .cloned()
            .unwrap_or_default();
        let before = next.len();
        next.retain(|entry| entry.get("id").and_then(Value::as_str) != Some(id));
        if let Some(theme) = theme {
            next.push(theme);
        } else if next.len() == before {
            return Ok(());
        }
        state.themes.insert("themes".into(), Value::Array(next));
        state.themes_due = Some(Instant::now() + DEBOUNCE);
        self.hub.publish(
            CUSTOM_THEMES_TOPIC,
            Change::Replace(themes_value(&state.themes)),
        );
        self.shared.changed.notify_one();
        Ok(())
    }

    pub fn flush(&self) -> io::Result<()> {
        self.shared.write_pending(true)
    }
}

impl Drop for SettingsStore {
    fn drop(&mut self) {
        self.shared.lock().stopping = true;
        self.shared.changed.notify_one();
        if let Some(worker) = self.worker.take() {
            let _ = worker.join();
        }
        if let Err(error) = self.flush() {
            log::error!("Could not flush settings on shutdown: {error}");
        }
    }
}

impl Shared {
    fn lock(&self) -> MutexGuard<'_, State> {
        self.state.lock().unwrap_or_else(PoisonError::into_inner)
    }

    fn run(&self) {
        let mut state = self.lock();
        while !state.stopping {
            let next = state.settings_due.into_iter().chain(state.themes_due).min();
            match next {
                Some(deadline) if deadline <= Instant::now() => {
                    drop(state);
                    if let Err(error) = self.write_pending(false) {
                        log::error!("Could not persist settings: {error}");
                    }
                    state = self.lock();
                }
                Some(deadline) => {
                    state = self
                        .changed
                        .wait_timeout(state, deadline.saturating_duration_since(Instant::now()))
                        .unwrap_or_else(PoisonError::into_inner)
                        .0;
                }
                None => {
                    state = self
                        .changed
                        .wait(state)
                        .unwrap_or_else(PoisonError::into_inner);
                }
            }
        }
    }

    fn write_pending(&self, flush: bool) -> io::Result<()> {
        // Serialize file replacement across debounce and flush without holding
        // the reducer lock during disk operations.
        let _writer = self.writer.lock().unwrap_or_else(PoisonError::into_inner);
        let pending = {
            let mut state = self.lock();
            let now = Instant::now();
            [Document::Settings, Document::Themes].map(|document| {
                let deadline = document.deadline(&mut state);
                if deadline.is_some_and(|deadline| flush || deadline <= now) {
                    *deadline = None;
                    Some((document, document.snapshot(&state)))
                } else {
                    None
                }
            })
        };
        let mut result = Ok(());
        for (document, snapshot) in pending.into_iter().flatten() {
            let path = self.directory.join(document.filename());
            if let Err(error) = write_atomic(&path, &snapshot) {
                // A newer update can supersede this failed snapshot.
                document
                    .deadline(&mut self.lock())
                    .get_or_insert_with(|| Instant::now() + RETRY);
                result = Err(store_error(&path, error));
            }
        }
        self.changed.notify_one();
        result
    }
}

fn settings_value(settings: &Settings) -> Value {
    serde_json::to_value(settings).expect("serializable settings")
}

fn themes_value(themes: &Map<String, Value>) -> Value {
    let validated: Vec<_> = themes
        .get("themes")
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
        .filter_map(|theme| validate_theme(theme).ok())
        .collect();
    serde_json::to_value(validated).expect("serializable themes")
}

fn store_error(path: &Path, error: io::Error) -> io::Error {
    io::Error::new(error.kind(), format!("{}: {error}", path.display()))
}

fn load_document(directory: &Path, document: Document) -> (Option<Map<String, Value>>, bool) {
    let path = directory.join(document.filename());
    match read_map(&path) {
        Ok(map) => (map, false),
        Err(error) => {
            log::error!("Could not load settings: {error}");
            (None, true)
        }
    }
}

fn read_map(path: &Path) -> io::Result<Option<Map<String, Value>>> {
    match fs::read(path) {
        Ok(bytes) => serde_json::from_slice(&bytes).map(Some).map_err(|_| {
            store_error(
                path,
                io::Error::new(io::ErrorKind::InvalidData, "expected a JSON object"),
            )
        }),
        Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(None),
        Err(error) => Err(store_error(path, error)),
    }
}

fn write_atomic(path: &Path, snapshot: &Value) -> io::Result<()> {
    let parent = path.parent().expect("settings file has a directory");
    fs::create_dir_all(parent)?;
    let mut file = NamedTempFile::new_in(parent)?;
    serde_json::to_writer_pretty(file.as_file_mut(), snapshot)?;
    file.write_all(b"\n")?;
    file.as_file().sync_all()?;
    file.persist(path).map_err(|error| error.error)?;
    #[cfg(unix)]
    fs::File::open(parent)?.sync_all()?;
    Ok(())
}

#[cfg(test)]
#[path = "tests/store.rs"]
mod tests;
