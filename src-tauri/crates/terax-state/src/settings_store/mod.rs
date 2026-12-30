use std::fs;
use std::io::{self, Write};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Condvar, Mutex, MutexGuard, PoisonError};
use std::thread::{self, JoinHandle};
use std::time::{Duration, Instant};

use serde::Serialize;
use serde_json::{Map, Value};
use specta::Type;
use tempfile::NamedTempFile;

use crate::settings::{
    BedrockProfile, CustomEndpoint, EndpointEdit, FieldErrors, LspActivation, Settings, Welcome,
    SCHEMA_VERSION,
};
use crate::themes::{validate_theme, Theme};
use crate::Change;

const DEBOUNCE: Duration = Duration::from_millis(200);
const RETRY: Duration = Duration::from_secs(1);

pub const SETTINGS_TOPIC: &str = "settings";
pub const CUSTOM_THEMES_TOPIC: &str = "themes:custom";
const SETTINGS_FILE: &str = "terax-settings.json";
const THEMES_FILE: &str = "terax-custom-themes.json";

#[derive(Serialize, Type)]
pub struct SettingsSnapshot<'a> {
    #[serde(flatten)]
    settings: &'a Settings,
    revision: u64,
}

pub struct SettingsStore {
    publish: Box<dyn Fn(&'static str, Change) + Send + Sync>,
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
    settings_revision: u64,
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
    pub fn load(
        directory: &Path,
        publish: impl Fn(&'static str, Change) + Send + Sync + 'static,
    ) -> io::Result<Self> {
        let (raw_settings, settings_unavailable) = load_document(directory, Document::Settings);
        let needs_migration = raw_settings.as_ref().is_some_and(|settings| {
            settings
                .get("schemaVersion")
                .and_then(Value::as_u64)
                .and_then(|version| u32::try_from(version).ok())
                .unwrap_or_default()
                < SCHEMA_VERSION
        });
        // Without a file this is the first start, and the next one must know it.
        let first = raw_settings.is_none() && !settings_unavailable;
        let mut settings = Settings::from_store(raw_settings.unwrap_or_default());
        // 0.9.0 kept no settings of somebody who never changed one, but their tabs.
        if first && directory.join("terax-spaces.json").exists() {
            settings.welcome = Welcome::Updated;
        }
        let (themes, themes_unavailable) = load_document(directory, Document::Themes);
        let themes = themes.unwrap_or_default();
        let settings_snapshot = settings_snapshot(&settings, 0);
        let themes_snapshot = themes_value(&themes);
        let shared = Arc::new(Shared {
            directory: directory.to_owned(),
            state: Mutex::new(State {
                settings,
                settings_revision: 0,
                themes,
                settings_unavailable,
                themes_unavailable,
                settings_due: (needs_migration || first).then(|| Instant::now() + DEBOUNCE),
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
        publish(SETTINGS_TOPIC, Change::Replace(settings_snapshot));
        publish(CUSTOM_THEMES_TOPIC, Change::Replace(themes_snapshot));
        Ok(Self {
            publish: Box::new(publish),
            shared,
            worker: Some(worker),
        })
    }

    pub fn read_settings<T>(&self, read: impl FnOnce(&Settings) -> T) -> T {
        read(&self.shared.lock().settings)
    }

    pub fn update(&self, patch: Map<String, Value>) -> Result<u64, FieldErrors> {
        self.change_settings(false, |settings| settings.apply_patch(patch))
    }

    pub fn update_durable(&self, patch: Map<String, Value>) -> Result<u64, FieldErrors> {
        self.change_settings(true, |settings| settings.apply_patch(patch))
    }

    pub fn reset(&self, keys: &[String]) -> Result<(), FieldErrors> {
        self.change_settings(false, |settings| settings.reset(keys))
            .map(|_| ())
    }

    pub fn edit_endpoint(
        &self,
        id: String,
        edit: EndpointEdit,
        durable: bool,
    ) -> Result<(), FieldErrors> {
        self.change_settings(durable, |settings| {
            let mut endpoints = settings.custom_endpoints.clone();
            let mut patch = Map::new();
            match edit {
                EndpointEdit::Add | EndpointEdit::AddBedrock => {
                    let bedrock = matches!(edit, EndpointEdit::AddBedrock);
                    endpoints.push(CustomEndpoint {
                        id,
                        name: if bedrock {
                            "Amazon Bedrock".into()
                        } else {
                            String::new()
                        },
                        base_url: String::new(),
                        model_id: String::new(),
                        context_limit: 128_000.0,
                        bedrock: bedrock.then(|| BedrockProfile {
                            profile: String::new(),
                            region: "us-east-1".into(),
                        }),
                    });
                }
                EndpointEdit::Remove => {
                    endpoints.retain(|e| e.id != id);
                    if settings.autocomplete_provider
                        == crate::settings::AutocompleteProvider::OpenaiCompatible
                        && settings.autocomplete_model_id == format!("compat-{id}")
                    {
                        if let Some(next) = endpoints
                            .iter()
                            .find(|ep| ep.bedrock.is_none() && !ep.model_id.is_empty())
                        {
                            patch.insert(
                                "autocompleteModelId".into(),
                                Value::String(format!("compat-{}", next.id)),
                            );
                        } else {
                            let defaults = Settings::default();
                            patch.insert(
                                "autocompleteProvider".into(),
                                serde_json::to_value(defaults.autocomplete_provider).unwrap(),
                            );
                            patch.insert(
                                "autocompleteModelId".into(),
                                Value::String(defaults.autocomplete_model_id),
                            );
                        }
                    }
                }
                field => {
                    let endpoint = endpoints.iter_mut().find(|e| e.id == id).ok_or_else(|| {
                        FieldErrors::from([(
                            "customEndpoints".into(),
                            "The endpoint was removed".into(),
                        )])
                    })?;
                    match (field, &mut endpoint.bedrock) {
                        (EndpointEdit::Name(value), _) => endpoint.name = value,
                        (EndpointEdit::BaseUrl(value), None) => endpoint.base_url = value,
                        (EndpointEdit::AwsProfile(value), Some(aws)) => {
                            aws.profile = value.trim().into()
                        }
                        (EndpointEdit::AwsRegion(value), Some(aws)) => {
                            aws.region = value.trim().into()
                        }
                        (EndpointEdit::ModelId(value), _) => endpoint.model_id = value,
                        (EndpointEdit::ContextLimit(value), _) => endpoint.context_limit = value,
                        _ => {
                            return Err(FieldErrors::from([(
                                "customEndpoints".into(),
                                "This field does not apply to the provider".into(),
                            )]))
                        }
                    }
                }
            }
            let value = serde_json::to_value(endpoints).expect("serializable custom endpoints");
            patch.insert("customEndpoints".into(), value);
            settings.apply_patch(patch)
        })
        .map(|_| ())
    }

    pub fn set_lsp_activation(
        &self,
        id: String,
        value: Option<LspActivation>,
    ) -> Result<(), FieldErrors> {
        self.change_settings(false, |settings| {
            let mut activation = settings.lsp_activation.clone();
            if let Some(value) = value {
                activation.insert(id, value);
            } else {
                activation.remove(&id);
            }
            let activation = serde_json::to_value(activation).expect("serializable LSP activation");
            settings.apply_patch(Map::from_iter([("lspActivation".to_owned(), activation)]))
        })
        .map(|_| ())
    }

    fn change_settings(
        &self,
        durable: bool,
        change: impl FnOnce(&mut Settings) -> Result<(), FieldErrors>,
    ) -> Result<u64, FieldErrors> {
        let _writer = durable.then(|| self.shared.lock_writer());
        let mut state = self.shared.lock();
        if state.stopping {
            return Err(store_field_error("The settings store is closing"));
        }
        if state.settings_unavailable {
            return Err(store_field_error("The settings file could not be read"));
        }
        change(&mut state.settings)?;
        state.settings_revision += 1;
        let revision = state.settings_revision;
        state.settings_due = Some(Instant::now() + DEBOUNCE);
        // Publish while holding the reducer lock so windows see commit order.
        (self.publish)(
            SETTINGS_TOPIC,
            Change::Replace(settings_snapshot(&state.settings, revision)),
        );
        self.shared.changed.notify_one();
        if durable {
            self.shared
                .write_document(state, Document::Settings)
                .map_err(store_field_error)?;
        }
        Ok(revision)
    }

    pub fn save_theme(&self, theme: Theme) -> Result<(), String> {
        self.save_theme_with_persistence(theme, false)
    }

    pub fn save_theme_durable(&self, theme: Theme) -> Result<(), String> {
        self.save_theme_with_persistence(theme, true)
    }

    fn save_theme_with_persistence(&self, theme: Theme, durable: bool) -> Result<(), String> {
        let theme = theme.validate()?;
        let id = theme.id.clone();
        let theme = serde_json::to_value(theme).expect("serializable theme");
        self.change_themes(&id, Some(theme), durable)
    }

    pub fn delete_theme(&self, id: &str) -> Result<(), String> {
        self.change_themes(id, None, false)
    }

    pub fn custom_theme(&self, id: &str) -> Option<Theme> {
        let state = self.shared.lock();
        state
            .themes
            .get("themes")?
            .as_array()?
            .iter()
            .filter(|entry| entry.get("id").and_then(Value::as_str) == Some(id))
            .find_map(|entry| validate_theme(entry).ok())
    }

    fn change_themes(&self, id: &str, theme: Option<Value>, durable: bool) -> Result<(), String> {
        let _writer = durable.then(|| self.shared.lock_writer());
        let mut state = self.shared.lock();
        if state.stopping {
            return Err("The settings store is closing".into());
        }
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
        (self.publish)(
            CUSTOM_THEMES_TOPIC,
            Change::Replace(themes_value(&state.themes)),
        );
        self.shared.changed.notify_one();
        if durable {
            self.shared
                .write_document(state, Document::Themes)
                .map_err(|error| error.to_string())?;
        }
        Ok(())
    }

    pub fn close(&self) -> io::Result<()> {
        self.shared.lock().stopping = true;
        self.shared.changed.notify_one();
        self.flush()
    }

    pub fn flush(&self) -> io::Result<()> {
        self.shared.write_pending(true)
    }
}

impl Drop for SettingsStore {
    fn drop(&mut self) {
        if let Err(error) = self.close() {
            log::error!("Could not flush settings on shutdown: {error}");
        }
        if let Some(worker) = self.worker.take() {
            let _ = worker.join();
        }
    }
}

impl Shared {
    fn lock(&self) -> MutexGuard<'_, State> {
        self.state.lock().unwrap_or_else(PoisonError::into_inner)
    }

    fn lock_writer(&self) -> MutexGuard<'_, ()> {
        self.writer.lock().unwrap_or_else(PoisonError::into_inner)
    }

    fn write_document(
        &self,
        mut state: MutexGuard<'_, State>,
        document: Document,
    ) -> io::Result<()> {
        *document.deadline(&mut state) = None;
        let snapshot = document.snapshot(&state);
        drop(state);
        self.write_snapshot(document, &snapshot)
    }

    fn write_snapshot(&self, document: Document, snapshot: &Value) -> io::Result<()> {
        let path = self.directory.join(document.filename());
        if let Err(error) = write_atomic(&path, snapshot) {
            // Preserve the deadline of any edit accepted during replacement.
            document
                .deadline(&mut self.lock())
                .get_or_insert_with(|| Instant::now() + RETRY);
            self.changed.notify_one();
            return Err(store_error(&path, error));
        }
        Ok(())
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
        let _writer = self.lock_writer();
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
            if let Err(error) = self.write_snapshot(document, &snapshot) {
                result = Err(error);
            }
        }
        self.changed.notify_one();
        result
    }
}

fn store_field_error(error: impl ToString) -> FieldErrors {
    FieldErrors::from([("store".into(), error.to_string())])
}

fn settings_value(settings: &Settings) -> Value {
    serde_json::to_value(settings).expect("serializable settings")
}

fn settings_snapshot(settings: &Settings, revision: u64) -> Value {
    serde_json::to_value(SettingsSnapshot { settings, revision })
        .expect("serializable settings snapshot")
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
