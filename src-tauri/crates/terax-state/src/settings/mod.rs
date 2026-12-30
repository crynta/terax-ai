//! Settings shared by the webviews and the flat terax-settings.json store.

mod model_ids;
mod types;

use std::collections::{BTreeMap, BTreeSet};

use serde::{de::DeserializeOwned, Deserialize, Serialize};
use serde_json::{Map, Value};
use specta::Type;

use crate::shortcuts::{load_shortcuts, parse_shortcuts, ShortcutBindings};

use model_ids::is_known_model;
pub use types::*;

pub const SCHEMA_VERSION: u32 = 1;
pub type FieldErrors = BTreeMap<String, String>;

/// Keep the raw values until validation so one malformed field does not hide
/// errors in other fields, and explicit nulls remain distinct from omissions.
#[derive(Debug, Type)]
#[specta(type = SettingsPatchFields)]
pub struct SettingsPatch(pub Map<String, Value>);

impl<'de> Deserialize<'de> for SettingsPatch {
    fn deserialize<D: serde::Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        let patch = Map::deserialize(deserializer)?;
        if patch
            .get("customEndpoints")
            .and_then(Value::as_array)
            .is_some_and(|endpoints| endpoints.iter().any(|ep| !ep["bedrock"].is_null()))
        {
            return Err(serde::de::Error::custom(
                "Add AWS profiles in Models and keys",
            ));
        }
        Ok(Self(patch))
    }
}

macro_rules! settings {
    ($($field:ident : $ty:ty = $default:expr => $key:literal
       $(, patch = $patch:expr)? $(, disk = $disk:expr)? $(, wire = $wire:ty)?
       $(, edit = $edit:path)?;)+) => {
        #[derive(Debug, Clone, PartialEq, Serialize, Type)]
        pub struct Settings {
            #[serde(rename = "schemaVersion")]
            pub schema_version: u32,
            $(
                #[serde(rename = $key)]
                pub $field: $ty,
            )+
            #[serde(flatten)]
            #[specta(skip)]
            extras: Map<String, Value>,
        }

        // Specta's view of the patch. Serde decodes SettingsPatch above.
        #[derive(Serialize, Type)]
        struct SettingsPatchFields {
            $(
                #[serde(rename = $key)]
                #[specta(optional)]
                $(#[specta(type = $wire)])?
                $field: $ty,
            )+
        }

        impl Default for Settings {
            fn default() -> Self {
                Self {
                    schema_version: SCHEMA_VERSION,
                    $($field: $default,)+
                    extras: Map::new(),
                }
            }
        }

        impl Settings {
            pub const KEYS: &'static [&'static str] = &[$($key,)+];

            pub fn from_store(mut fields: Map<String, Value>) -> Self {
                let mut settings = Self::default();
                let version = fields.remove("schemaVersion")
                    .and_then(|value| from_value::<u32>(value).ok())
                    .unwrap_or_default();
                settings.schema_version = version.max(SCHEMA_VERSION);

                // Written before there was a welcome, so this person updated.
                if !fields.is_empty() && !fields.contains_key("welcome") {
                    fields.insert("welcome".into(), "updated".into());
                }

                if fields.get("showHidden").is_none_or(Value::is_null) {
                    if let Some(value) = fields.get("showHiddenDirectories").cloned() {
                        fields.insert("showHidden".into(), value);
                    }
                }

                $(
                    if let Some(value) = fields.remove($key) {
                        if let Ok(value) = settings!(@parse value $(, $disk)?) {
                            settings.$field = value;
                        }
                    }
                )+

                settings.extras = fields;
                settings.migrate(version);
                settings
            }

            pub fn apply_patch(&mut self, patch: Map<String, Value>) -> Result<(), FieldErrors> {
                let mut candidate = self.clone();
                let mut errors = FieldErrors::new();
                let provider_changed = patch.contains_key("autocompleteProvider");
                let model_changed = patch.contains_key("autocompleteModelId");
                let endpoints_changed = patch.contains_key("customEndpoints");
                let default_model_changed = patch.contains_key("defaultModelId");
                let favorites_changed = patch.contains_key("favoriteModelIds");
                let recents_changed = patch.contains_key("recentModelIds");

                for (key, value) in patch {
                    let result = match key.as_str() {
                        $(
                            $key => settings!(@patch value, &self.$field $(, $patch)? $(, edit = $edit)?)
                                .map(|value| candidate.$field = value),
                        )+
                        _ => Err("Unknown setting".into()),
                    };
                    if let Err(error) = result {
                        errors.insert(key, error);
                    }
                }

                if !candidate.valid_autocomplete_model()
                    && !errors.contains_key("autocompleteProvider")
                    && !errors.contains_key("autocompleteModelId")
                {
                    if model_changed {
                        errors.insert("autocompleteModelId".into(), "Unknown Groq autocomplete model".into());
                    } else if provider_changed {
                        candidate.repair_autocomplete_model();
                    }
                }

                if default_model_changed {
                    if !is_available_model(&candidate.default_model_id, &candidate.custom_endpoints) {
                        errors.insert("defaultModelId".into(), "Unknown model".into());
                    }
                } else if endpoints_changed {
                    candidate.repair_default_model();
                }

                for (key, changed, models) in [
                    ("favoriteModelIds", favorites_changed, &mut candidate.favorite_model_ids),
                    ("recentModelIds", recents_changed, &mut candidate.recent_model_ids),
                ] {
                    if changed && !errors.contains_key(key) {
                        if let Some(id) = models.iter().find(|id| !is_available_model(id, &candidate.custom_endpoints)) {
                            errors.insert(key.into(), format!("Unknown model: {id}"));
                        }
                    } else if endpoints_changed {
                        models.retain(|id| is_available_model(id, &candidate.custom_endpoints));
                    }
                }

                if errors.is_empty() {
                    *self = candidate;
                    Ok(())
                } else {
                    Err(errors)
                }
            }

            pub fn reset(&mut self, keys: &[String]) -> Result<(), FieldErrors> {
                let errors: FieldErrors = keys.iter()
                    .filter(|key| !Self::KEYS.contains(&key.as_str()))
                    .map(|key| (key.clone(), "Unknown setting".into()))
                    .collect();
                if !errors.is_empty() {
                    return Err(errors);
                }

                let keys: BTreeSet<_> = keys.iter().map(String::as_str).collect();
                let defaults = Self::default();
                $(
                    if keys.contains($key) {
                        self.$field = defaults.$field;
                    }
                )+
                self.repair_autocomplete_model();
                self.repair_model_lists();
                Ok(())
            }
        }
    };

    (@patch $value:ident, $previous:expr, edit = $edit:path) => { $edit(&$value, $previous) };
    (@patch $value:ident, $previous:expr $(, $parser:expr)?) => {
        settings!(@parse $value $(, $parser)?)
    };
    (@parse $value:ident) => { from_value($value) };
    (@parse $value:ident, $parser:expr) => { ($parser)($value) };
}

settings! {
    theme: ThemePref = ThemePref::System => "theme";
    theme_id: String = "terax-default".into() => "themeId";
    background_kind: BackgroundKind = BackgroundKind::None => "backgroundKind";
    background_image_id: Option<String> = None => "backgroundImageId";
    background_opacity: f64 = 0.5 => "backgroundOpacity",
        patch = number::<0, 1>, disk = load_opacity, wire = specta_typescript::Number;
    background_blur: i32 = 0 => "backgroundBlur",
        patch = integer::<0, 64>, disk = load_blur;
    window_vibrancy: bool = false => "windowVibrancy";
    default_model_id: String = "gpt-5.4-mini".into() => "defaultModelId";
    editor_theme: EditorTheme = EditorTheme::Auto => "editorTheme";
    editor_font_size: i32 = 13 => "editorFontSize",
        patch = integer::<8, 32>, disk = clamp_integer::<8, 32>;
    show_external_sessions: bool = true => "showExternalSessions";
    // Sessions put away in the agents list, by provider key, and when.
    hidden_sessions: BTreeMap<String, f64> = BTreeMap::new() => "hiddenSessions",
        disk = load_dictionary, wire = BTreeMap<String, specta_typescript::Number>;
    custom_instructions: String = String::new() => "customInstructions";
    autostart: bool = false => "autostart";
    restore_window_state: bool = true => "restoreWindowState";
    autocomplete_enabled: bool = false => "autocompleteEnabled";
    autocomplete_trigger: AutocompleteTrigger = AutocompleteTrigger::Auto => "autocompleteTrigger";
    autocomplete_provider: AutocompleteProvider = AutocompleteProvider::Cerebras => "autocompleteProvider";
    autocomplete_model_id: String = "gpt-oss-120b".into() => "autocompleteModelId";
    lmstudio_base_url: String = "http://localhost:1234/v1".into() => "lmstudioBaseURL";
    lmstudio_model_id: String = String::new() => "lmstudioModelId";
    mlx_base_url: String = "http://127.0.0.1:8080/v1".into() => "mlxBaseURL";
    mlx_model_id: String = String::new() => "mlxModelId";
    ollama_base_url: String = "http://localhost:11434/v1".into() => "ollamaBaseURL";
    ollama_model_id: String = String::new() => "ollamaModelId";
    openai_compatible_base_url: String = String::new() => "openaiCompatibleBaseURL";
    openai_compatible_model_id: String = String::new() => "openaiCompatibleModelId";
    openai_compatible_context_limit: f64 = 128_000.0 => "openaiCompatibleContextLimit", patch = context_limit, wire = specta_typescript::Number;
    custom_endpoints: Vec<CustomEndpoint> = Vec::new() => "customEndpoints",
        patch = custom_endpoints, disk = load_list;
    openrouter_model_id: String = String::new() => "openrouterModelId";
    stt_provider: SttProvider = SttProvider::Openai => "sttProvider";
    groq_stt_model: String = "whisper-large-v3-turbo".into() => "groqSttModel", patch = trimmed;
    whispercpp_base_url: String = "http://127.0.0.1:8080".into() => "whispercppBaseURL", patch = trimmed;
    favorite_model_ids: Vec<String> = Vec::new() => "favoriteModelIds", disk = load_list;
    recent_model_ids: Vec<String> = Vec::new() => "recentModelIds", disk = load_list;
    vim_mode: bool = false => "vimMode";
    editor_word_wrap: bool = false => "editorWordWrap";
    editor_word_wrap_column: i32 = 80 => "editorWordWrapColumn",
        patch = integer::<20, 500>, disk = clamp_integer::<20, 500>;
    show_hidden: bool = false => "showHidden";
    explorer_git_decorations: bool = true => "explorerGitDecorations";
    terminal_renderer: TerminalRenderer = TerminalRenderer::Auto => "terminalRenderer";
    terminal_screen_reader: bool = false => "terminalScreenReader";
    terminal_cursor_blink: bool = false => "terminalCursorBlink";
    terminal_cursor_style: TerminalCursorStyle = TerminalCursorStyle::Bar => "terminalCursorStyle";
    terminal_font_family: String = String::new() => "terminalFontFamily", patch = trimmed;
    terminal_font_weight: TerminalFontWeight = TerminalFontWeight::Normal => "terminalFontWeight",
        disk = |value| from_value(Value::String(trimmed(value)?));
    terminal_shell: String = String::new() => "terminalShell", patch = trimmed;
    terminal_letter_spacing: f64 = 0.0 => "terminalLetterSpacing", patch = whole_number::<-10, 10>, wire = specta_typescript::Number;
    terminal_font_size: f64 = 14.0 => "terminalFontSize", patch = whole_number::<8, 32>, wire = specta_typescript::Number;
    terminal_scrollback: i32 = 2000 => "terminalScrollback",
        patch = integer::<200, 50_000>, disk = clamp_integer::<200, 50_000>;
    terminal_scroll_speed: f64 = 1.0 => "terminalScrollSpeed",
        patch = scaled_number::<10, 1000, 100>, disk = clamp_number::<10, 1000, 100>, wire = specta_typescript::Number;
    terminal_mac_option_as_alt: MacOptionAsAlt = MacOptionAsAlt::Off => "terminalMacOptionAsAlt";
    confirm_close_running_terminal: bool = true => "confirmCloseRunningTerminal";
    last_wsl_distro: Option<String> = None => "lastWslDistro";
    zoom_level: f64 = 1.0 => "zoomLevel", patch = scaled_number::<50, 200, 100>, wire = specta_typescript::Number;
    agent_notifications: bool = true => "agentNotifications";
    agent_notification_sound: bool = true => "agentNotificationSound";
    claude_usage_limits: bool = true => "claudeUsageLimits";
    welcome: Welcome = Welcome::New => "welcome";
    agent_launch_commands: AgentLaunchCommands = AgentLaunchCommands::default() => "agentLaunchCommands",
        patch = |value| from_value::<AgentLaunchCommands>(value)?.validate(),
        disk = |value| Ok::<_, String>(AgentLaunchCommands::load(&value));
    default_workspace_env: String = "local".into() => "defaultWorkspaceEnv", patch = workspace_env;
    shortcuts: ShortcutBindings = ShortcutBindings::new() => "shortcuts",
        disk = |value| Ok::<_, String>(load_shortcuts(&value)), edit = parse_shortcuts;
    editor_auto_save: bool = false => "editorAutoSave";
    editor_auto_save_delay: i32 = 1000 => "editorAutoSaveDelay",
        patch = integer::<100, 60_000>, disk = clamp_integer::<100, 60_000>;
    editor_format_on_save: bool = false => "editorFormatOnSave";
    editor_formatter: EditorFormatter = EditorFormatter::Lsp => "editorFormatter";
    editor_formatter_by_lang: BTreeMap<String, EditorFormatter> = BTreeMap::new() => "editorFormatterByLang",
        disk = load_dictionary;
    editor_custom_format_command: String = String::new() => "editorCustomFormatCommand";
    lsp_activation: BTreeMap<String, LspActivation> = BTreeMap::new() => "lspActivation", disk = load_dictionary;
    lsp_custom_servers: Vec<LspCustomServer> = Vec::new() => "lspCustomServers",
        patch = lsp_custom_servers, disk = load_list;
}

impl Settings {
    fn migrate(&mut self, version: u32) {
        self.repair_autocomplete_model();

        // Versioned files may intentionally have an empty list after a reset.
        if version < 1
            && self.custom_endpoints.is_empty()
            && !self.openai_compatible_base_url.trim().is_empty()
            && !self.openai_compatible_model_id.trim().is_empty()
        {
            self.custom_endpoints.push(CustomEndpoint {
                id: uuid::Uuid::new_v4().simple().to_string()[..8].to_owned(),
                name: "Custom endpoint".into(),
                base_url: self.openai_compatible_base_url.clone(),
                model_id: self.openai_compatible_model_id.clone(),
                context_limit: self.openai_compatible_context_limit,
                bedrock: None,
            });
        }
        self.repair_model_lists();
    }

    fn repair_default_model(&mut self) {
        if is_available_model(&self.default_model_id, &self.custom_endpoints) {
            return;
        }
        self.default_model_id = self
            .default_model_id
            .strip_prefix("compat-")
            .and_then(|_| self.custom_endpoints.iter().find(|ep| ep.bedrock.is_none()))
            .map(|endpoint| format!("compat-{}", endpoint.id))
            .unwrap_or_else(|| Self::default().default_model_id);
    }

    fn repair_model_lists(&mut self) {
        // The name this model had before 1.0.
        for id in std::iter::once(&mut self.default_model_id)
            .chain(&mut self.favorite_model_ids)
            .chain(&mut self.recent_model_ids)
        {
            if id == "deepseek-v4-flash" {
                *id = "deepseek-flash".into();
            }
        }
        self.repair_default_model();
        self.favorite_model_ids
            .retain(|id| is_available_model(id, &self.custom_endpoints));
        self.recent_model_ids
            .retain(|id| is_available_model(id, &self.custom_endpoints));
    }

    fn valid_autocomplete_model(&self) -> bool {
        self.autocomplete_provider != AutocompleteProvider::Groq
            || self.autocomplete_model_id.is_empty()
            || is_known_model(&self.autocomplete_model_id)
    }

    fn repair_autocomplete_model(&mut self) {
        if !self.valid_autocomplete_model() {
            self.autocomplete_model_id = "openai/gpt-oss-20b".into();
        }
    }
}

fn from_value<T: DeserializeOwned>(value: Value) -> Result<T, String> {
    serde_json::from_value(value).map_err(|error| error.to_string())
}

fn trimmed(value: Value) -> Result<String, String> {
    from_value::<String>(value).map(|value| value.trim().to_owned())
}

fn number<const MIN: i32, const MAX: i32>(value: Value) -> Result<f64, String> {
    scaled_number::<MIN, MAX, 1>(value)
}

fn scaled_number<const MIN: i32, const MAX: i32, const SCALE: i32>(
    value: Value,
) -> Result<f64, String> {
    let value = from_value::<f64>(value)?;
    let min = f64::from(MIN) / f64::from(SCALE);
    let max = f64::from(MAX) / f64::from(SCALE);
    if (min..=max).contains(&value) {
        Ok(value)
    } else {
        Err(format!("Expected a number from {min} to {max}"))
    }
}

fn whole_number<const MIN: i32, const MAX: i32>(value: Value) -> Result<f64, String> {
    let value = number::<MIN, MAX>(value)?;
    if value.fract() == 0.0 {
        Ok(value)
    } else {
        Err("Expected a whole number".into())
    }
}

fn integer<const MIN: i32, const MAX: i32>(value: Value) -> Result<i32, String> {
    whole_number::<MIN, MAX>(value).map(|value| value as i32)
}

fn clamp_integer<const MIN: i32, const MAX: i32>(value: Value) -> Result<i32, String> {
    let value = from_value::<f64>(value)?;
    Ok(value.clamp(f64::from(MIN), f64::from(MAX)).round() as i32)
}

fn clamp_number<const MIN: i32, const MAX: i32, const SCALE: i32>(
    value: Value,
) -> Result<f64, String> {
    let value = from_value::<f64>(value)?;
    let scale = f64::from(SCALE);
    let clamped = value.clamp(f64::from(MIN) / scale, f64::from(MAX) / scale);
    if SCALE == 1 {
        Ok(clamped)
    } else {
        Ok((clamped * scale).round() / scale)
    }
}

fn load_opacity(value: Value) -> Result<f64, String> {
    if value.is_null() {
        return from_value(value);
    }
    Ok(clamp_number::<0, 1, 1>(value).unwrap_or(0.7))
}

fn load_blur(value: Value) -> Result<i32, String> {
    if value.is_null() {
        return from_value(value);
    }
    Ok(clamp_integer::<0, 64>(value).unwrap_or(16))
}

fn context_limit(value: Value) -> Result<f64, String> {
    let value = from_value(value)?;
    if valid_context_limit(value) {
        Ok(value)
    } else {
        Err("Expected a whole-number context limit of at least 1000".into())
    }
}

fn valid_context_limit(value: f64) -> bool {
    value >= 1000.0 && value.fract() == 0.0
}

fn is_available_model(id: &str, endpoints: &[CustomEndpoint]) -> bool {
    is_known_model(id)
        || id
            .strip_prefix("compat-")
            .is_some_and(|id| endpoints.iter().any(|endpoint| endpoint.id == id))
}

fn load_list<T: DeserializeOwned>(value: Value) -> Result<Vec<T>, String> {
    Ok(from_value::<Vec<Value>>(value)?
        .into_iter()
        .filter_map(|value| from_value(value).ok())
        .collect())
}

fn load_dictionary<T: DeserializeOwned>(value: Value) -> Result<BTreeMap<String, T>, String> {
    Ok(from_value::<Map<String, Value>>(value)?
        .into_iter()
        .filter_map(|(key, value)| from_value(value).ok().map(|value| (key, value)))
        .collect())
}

fn custom_endpoints(value: Value) -> Result<Vec<CustomEndpoint>, String> {
    let endpoints = from_value::<Vec<CustomEndpoint>>(value)?;
    let mut ids = BTreeSet::new();
    for endpoint in &endpoints {
        if endpoint.id.trim().is_empty() || !ids.insert(&endpoint.id) {
            return Err("Custom endpoint IDs must be unique and nonempty".into());
        }
        if endpoint.bedrock.is_some() && !endpoint.base_url.is_empty() {
            return Err("Bedrock uses a fixed regional endpoint".into());
        }
        if !valid_context_limit(endpoint.context_limit) {
            return Err(format!(
                "Endpoint {} requires a whole-number context limit of at least 1000",
                endpoint.id
            ));
        }
    }
    Ok(endpoints)
}

fn lsp_custom_servers(value: Value) -> Result<Vec<LspCustomServer>, String> {
    let servers = from_value::<Vec<LspCustomServer>>(value)?;
    let mut ids = BTreeSet::new();
    for server in &servers {
        if server.id.trim().is_empty() || !ids.insert(&server.id) {
            return Err("Custom language server IDs must be unique and nonempty".into());
        }
        if server.name.trim().is_empty()
            || server.command.trim().is_empty()
            || server.languages.is_empty()
            || server
                .languages
                .iter()
                .any(|(key, value)| key.trim().is_empty() || value.trim().is_empty())
        {
            return Err(format!(
                "Language server {} requires a name, command, and language mapping",
                server.id
            ));
        }
    }
    Ok(servers)
}

fn workspace_env(value: Value) -> Result<String, String> {
    let value = from_value::<String>(value)?;
    if value == "local"
        || value
            .strip_prefix("wsl:")
            .is_some_and(|name| !name.trim().is_empty())
    {
        Ok(value)
    } else {
        Err("Expected local or wsl:<distribution>".into())
    }
}

#[cfg(test)]
mod tests;
