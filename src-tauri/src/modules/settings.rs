use tauri::State;
use terax_state::settings::{FieldErrors, LspActivation, SettingsPatch};
use terax_state::settings_store::SettingsStore;
use terax_state::themes::Theme;

#[tauri::command]
#[specta::specta]
pub async fn settings_update(
    state: State<'_, SettingsStore>,
    patch: SettingsPatch,
) -> Result<(), FieldErrors> {
    state.update(patch.0)
}

#[tauri::command]
#[specta::specta]
pub async fn settings_reset(
    state: State<'_, SettingsStore>,
    keys: Vec<String>,
) -> Result<(), FieldErrors> {
    state.reset(&keys)
}

#[tauri::command]
#[specta::specta]
pub async fn settings_set_lsp_activation(
    state: State<'_, SettingsStore>,
    id: String,
    value: Option<LspActivation>,
) -> Result<(), FieldErrors> {
    state.set_lsp_activation(id, value)
}

#[tauri::command]
#[specta::specta]
pub async fn themes_custom_save(
    state: State<'_, SettingsStore>,
    theme: Theme,
) -> Result<(), String> {
    state.save_theme(theme)
}

#[tauri::command]
#[specta::specta]
pub async fn themes_custom_delete(
    state: State<'_, SettingsStore>,
    id: String,
) -> Result<(), String> {
    state.delete_theme(&id)
}
