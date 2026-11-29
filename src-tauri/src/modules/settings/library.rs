//! The Solid settings window and the legacy assistant share the same plugin-store resources.
use std::sync::{Mutex, PoisonError};

use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use specta::Type;
use tauri::{AppHandle, Emitter, Manager, Runtime};
use tauri_plugin_store::{Store, StoreExt};
use terax_state::Change;

use crate::modules::state_stream::StateStream;

const PROFILE_FILE: &str = "terax-ai-agents.json";
const SNIPPET_FILE: &str = "terax-ai-snippets.json";
const DEFAULT_PROFILE: &str = "builtin:coder";
const BUILTINS: &[&str] = &[
    DEFAULT_PROFILE,
    "builtin:architect",
    "builtin:reviewer",
    "builtin:security",
    "builtin:designer",
];
static ACCESS: Mutex<()> = Mutex::new(());

#[derive(Serialize, Deserialize, Type)]
#[serde(rename_all = "camelCase")]
pub struct AgentProfile {
    id: String,
    name: String,
    description: String,
    instructions: String,
    icon: AgentProfileIcon,
    built_in: bool,
}

#[derive(Serialize, Deserialize, Type)]
#[serde(rename_all = "lowercase")]
enum AgentProfileIcon {
    Coder,
    Architect,
    Reviewer,
    Security,
    Designer,
    Spark,
}

#[derive(Serialize, Deserialize, Type)]
pub struct PromptSnippet {
    id: String,
    handle: String,
    name: String,
    description: String,
    content: String,
}

#[derive(Deserialize, Type)]
#[serde(tag = "kind", content = "value", rename_all = "camelCase")]
pub enum AssistantLibraryEdit {
    SelectProfile(String),
    SaveProfile(AgentProfile),
    DeleteProfile(String),
    SaveSnippet(PromptSnippet),
    DeleteSnippet(String),
}

#[derive(Serialize, Type)]
#[serde(rename_all = "camelCase")]
pub struct AssistantLibrarySnapshot {
    profiles: Vec<AgentProfile>,
    active_id: String,
    snippets: Vec<PromptSnippet>,
}

fn entries<R: Runtime>(store: &Store<R>, key: &str) -> Result<Vec<Value>, String> {
    match store.get(key) {
        Some(Value::Array(entries)) => Ok(entries),
        None | Some(Value::Null) => Ok(Vec::new()),
        _ => Err(format!("Invalid saved {key}")),
    }
}

fn upsert(entries: &mut Vec<Value>, id: &str, entry: Value) {
    if let Some(previous) = entries.iter_mut().find(|item| item["id"] == id) {
        *previous = entry;
    } else {
        entries.push(entry);
    }
}

fn update_library<R: Runtime>(
    app: &AppHandle<R>,
    edit: Option<AssistantLibraryEdit>,
) -> Result<(), String> {
    let _guard = ACCESS.lock().unwrap_or_else(PoisonError::into_inner);
    let profiles_store = app.store(PROFILE_FILE).map_err(|e| e.to_string())?;
    let snippets_store = app.store(SNIPPET_FILE).map_err(|e| e.to_string())?;
    let mut profiles = entries(&profiles_store, "customAgents")?;
    let mut snippets = entries(&snippets_store, "snippets")?;
    let mut active = profiles_store
        .get("activeAgentId")
        .and_then(|v| v.as_str().map(str::to_owned))
        .unwrap_or_else(|| DEFAULT_PROFILE.to_owned());
    let changed = match edit {
        None => None,
        Some(AssistantLibraryEdit::SelectProfile(id)) => {
            if !BUILTINS.contains(&id.as_str()) && !profiles.iter().any(|p| p["id"] == id) {
                return Err("Unknown agent".into());
            }
            active = id;
            profiles_store.set("activeAgentId", json!(active));
            Some((&profiles_store, "terax://ai-agents-changed"))
        }
        Some(AssistantLibraryEdit::SaveProfile(profile)) => {
            if profile.built_in
                || profile.id.starts_with("builtin:")
                || profile.id.trim().is_empty()
                || profile.name.trim().is_empty()
                || profile.instructions.trim().is_empty()
            {
                return Err("A custom agent needs a name and instructions".into());
            }
            upsert(&mut profiles, &profile.id, json!(profile));
            profiles_store.set("customAgents", json!(profiles));
            Some((&profiles_store, "terax://ai-agents-changed"))
        }
        Some(AssistantLibraryEdit::DeleteProfile(id)) => {
            profiles.retain(|p| p["id"] != id);
            profiles_store.set("customAgents", json!(profiles));
            if id == active && !BUILTINS.contains(&id.as_str()) {
                active = DEFAULT_PROFILE.to_owned();
                profiles_store.set("activeAgentId", json!(active));
            }
            Some((&profiles_store, "terax://ai-agents-changed"))
        }
        Some(AssistantLibraryEdit::SaveSnippet(snippet)) => {
            validate_snippet(&snippet, &snippets)?;
            upsert(&mut snippets, &snippet.id, json!(snippet));
            snippets_store.set("snippets", json!(snippets));
            Some((&snippets_store, "terax://ai-snippets-changed"))
        }
        Some(AssistantLibraryEdit::DeleteSnippet(id)) => {
            snippets.retain(|s| s["id"] != id);
            snippets_store.set("snippets", json!(snippets));
            Some((&snippets_store, "terax://ai-snippets-changed"))
        }
    };
    // Preserve unknown legacy records on disk, and expose only renderable entries.
    let profiles: Vec<AgentProfile> = profiles
        .into_iter()
        .filter_map(|p| serde_json::from_value::<AgentProfile>(p).ok())
        .filter(|p| !p.built_in && !p.id.starts_with("builtin:"))
        .collect();
    if !BUILTINS.contains(&active.as_str()) && !profiles.iter().any(|p| p.id == active) {
        active = DEFAULT_PROFILE.to_owned();
    }
    let snapshot = AssistantLibrarySnapshot {
        profiles,
        active_id: active,
        snippets: snippets
            .into_iter()
            .filter_map(|s| serde_json::from_value(s).ok())
            .collect(),
    };
    app.state::<StateStream>().hub.publish(
        "settings:assistant-library",
        Change::Replace(json!(snapshot)),
    );
    if let Some((store, event)) = changed {
        let saved = store.save();
        // The existing React window refreshes its projection on these events.
        app.emit_to("main", event, ()).map_err(|e| e.to_string())?;
        saved.map_err(|e| e.to_string())?;
    }
    Ok(())
}

fn validate_snippet(snippet: &PromptSnippet, existing: &[Value]) -> Result<(), String> {
    let mut handle = snippet.handle.bytes();
    let valid = |c: u8| c.is_ascii_lowercase() || c.is_ascii_digit();
    if !handle.next().is_some_and(valid) || !handle.all(|c| valid(c) || c == b'-') {
        return Err("Lowercase letters, digits, and dashes only.".into());
    }
    if snippet.id.trim().is_empty()
        || snippet.name.trim().is_empty()
        || snippet.content.trim().is_empty()
    {
        return Err("A snippet needs a name and content".into());
    }
    if existing
        .iter()
        .any(|s| s["id"] != snippet.id && s["handle"] == snippet.handle)
    {
        return Err("This snippet handle is already in use.".into());
    }
    Ok(())
}

#[tauri::command]
#[specta::specta]
pub async fn settings_assistant_library(
    app: AppHandle,
    edit: Option<AssistantLibraryEdit>,
) -> Result<(), String> {
    tauri::async_runtime::spawn_blocking(move || update_library(&app, edit))
        .await
        .map_err(|e| e.to_string())?
}

#[cfg(test)]
#[path = "tests/library.rs"]
mod tests;
