use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use tauri::Emitter;
use tauri_plugin_store::StoreExt;

use crate::modules::ai_sessions::valid_id;

const TODOS: &str = "terax-ai-todos.json";
const SNIPPETS: &str = "terax-ai-snippets.json";
const PROFILES: &str = "terax-ai-agents.json";
const DEFAULT_PROFILE: &str = "builtin:coder";

fn todo_key(id: &str) -> Result<String, String> {
    if !valid_id(id) {
        return Err("invalid conversation id".into());
    }
    Ok(format!("todos:{id}"))
}

fn stored_list(
    store: &tauri_plugin_store::Store<tauri::Wry>,
    key: &str,
) -> Result<Vec<Value>, String> {
    match store.get(key) {
        None | Some(Value::Null) => Ok(Vec::new()),
        Some(Value::Array(items)) => Ok(items),
        Some(_) => Err(format!("{key} must be an array")),
    }
}

pub fn save_todos(app: &tauri::AppHandle, id: &str, todos: Vec<Value>) -> Result<(), String> {
    let key = todo_key(id)?;
    let mut in_progress = 0;
    for todo in &todos {
        if todo["title"]
            .as_str()
            .is_none_or(|title| title.trim().is_empty())
        {
            return Err("todo title cannot be empty".into());
        }
        if !todo["id"].is_string() {
            return Err("todo id must be a string".into());
        }
        if todo
            .get("description")
            .is_some_and(|description| !description.is_string())
        {
            return Err("todo description must be a string".into());
        }
        match todo["status"].as_str() {
            Some("pending" | "completed") => {}
            Some("in_progress") => in_progress += 1,
            _ => return Err("invalid todo status".into()),
        }
    }
    if in_progress > 1 {
        return Err(format!(
            "only one todo may be in_progress at a time (got {in_progress})"
        ));
    }
    let store = app.store(TODOS).map_err(|e| e.to_string())?;
    store.set(key, Value::Array(todos));
    store.save().map_err(|e| e.to_string())
}

pub fn load_todos(app: &tauri::AppHandle, id: &str) -> Result<Vec<Value>, String> {
    let key = todo_key(id)?;
    let store = app.store(TODOS).map_err(|e| e.to_string())?;
    stored_list(&store, &key)
}

pub(crate) fn delete_todos(app: &tauri::AppHandle, id: &str) -> Result<(), String> {
    let key = todo_key(id)?;
    let store = app.store(TODOS).map_err(|e| e.to_string())?;
    store.delete(key);
    store.save().map_err(|e| e.to_string())
}

#[tauri::command]
#[specta::specta]
pub async fn ai_todos_load(app: tauri::AppHandle, id: String) -> Result<Vec<Value>, String> {
    blocking(move || load_todos(&app, &id)).await
}

#[tauri::command]
#[specta::specta]
pub async fn ai_todos_save(
    app: tauri::AppHandle,
    id: String,
    todos: Vec<Value>,
) -> Result<(), String> {
    blocking(move || save_todos(&app, &id, todos)).await
}

#[derive(Serialize, Deserialize, specta::Type)]
pub struct Snippet {
    id: String,
    handle: String,
    name: String,
    description: String,
    content: String,
}

#[tauri::command]
#[specta::specta]
pub async fn ai_snippets_load(app: tauri::AppHandle) -> Result<Vec<Value>, String> {
    blocking(move || {
        let store = app.store(SNIPPETS).map_err(|e| e.to_string())?;
        stored_list(&store, "snippets")
    })
    .await
}

#[tauri::command]
#[specta::specta]
pub async fn ai_snippets_save(app: tauri::AppHandle, snippets: Vec<Snippet>) -> Result<(), String> {
    blocking(move || {
        for snippet in &snippets {
            let mut handle = snippet.handle.bytes();
            let valid = |byte: u8| byte.is_ascii_lowercase() || byte.is_ascii_digit();
            if !handle.next().is_some_and(valid) || !handle.all(|byte| valid(byte) || byte == b'-')
            {
                return Err("invalid snippet handle".into());
            }
        }
        let store = app.store(SNIPPETS).map_err(|e| e.to_string())?;
        store.set(
            "snippets",
            serde_json::to_value(snippets).map_err(|e| e.to_string())?,
        );
        store.save().map_err(|e| e.to_string())?;
        app.emit("terax://ai-snippets-changed", ())
            .map_err(|e| e.to_string())
    })
    .await
}

#[derive(Serialize, Deserialize, specta::Type)]
#[serde(rename_all = "camelCase")]
pub struct Profile {
    id: String,
    name: String,
    description: String,
    instructions: String,
    icon: ProfileIcon,
    built_in: bool,
}

#[derive(Serialize, Deserialize, specta::Type)]
#[serde(rename_all = "lowercase")]
enum ProfileIcon {
    Coder,
    Architect,
    Reviewer,
    Security,
    Designer,
    Spark,
}

#[derive(Serialize, specta::Type)]
#[serde(rename_all = "camelCase")]
pub struct Profiles {
    custom: Vec<Value>,
    builtin: Vec<Value>,
    active_id: String,
}

static PROFILE_ACCESS: std::sync::Mutex<()> = std::sync::Mutex::new(());

fn selected_profile<'a>(
    candidate: Option<&'a str>,
    builtin: &[Value],
    custom: &[Value],
) -> &'a str {
    candidate
        .filter(|id| {
            builtin
                .iter()
                .chain(custom)
                .any(|p| p["id"].as_str() == Some(*id))
        })
        .unwrap_or(DEFAULT_PROFILE)
}

fn load_profiles(app: &tauri::AppHandle) -> Result<Profiles, String> {
    let _guard = PROFILE_ACCESS.lock().unwrap();
    let store = app.store(PROFILES).map_err(|e| e.to_string())?;
    let custom = stored_list(&store, "customAgents")?;
    let builtin = builtin_profiles();
    let stored = store.get("activeAgentId");
    let active_id =
        selected_profile(stored.as_ref().and_then(Value::as_str), &builtin, &custom).to_owned();
    Ok(Profiles {
        custom,
        builtin,
        active_id,
    })
}

pub fn active_persona(
    app: &tauri::AppHandle,
    id: Option<&str>,
) -> Result<(String, String), String> {
    let profiles = load_profiles(app)?;
    let id = id.unwrap_or(&profiles.active_id);
    let profile = profiles
        .builtin
        .iter()
        .chain(&profiles.custom)
        .find(|profile| profile["id"] == id)
        .unwrap_or(&profiles.builtin[0]);
    Ok((
        profile["name"].as_str().unwrap_or_default().to_owned(),
        profile["instructions"]
            .as_str()
            .unwrap_or_default()
            .to_owned(),
    ))
}

#[tauri::command]
#[specta::specta]
pub async fn ai_profiles_load(app: tauri::AppHandle) -> Result<Profiles, String> {
    blocking(move || load_profiles(&app)).await
}

#[tauri::command]
#[specta::specta]
pub async fn ai_profiles_save(
    app: tauri::AppHandle,
    custom: Option<Vec<Profile>>,
    active_id: Option<String>,
) -> Result<(), String> {
    blocking(move || {
        let _guard = PROFILE_ACCESS.lock().unwrap();
        let store = app.store(PROFILES).map_err(|e| e.to_string())?;
        let replace_custom = custom.is_some();
        let custom = if let Some(custom) = custom {
            if custom
                .iter()
                .any(|p| !valid_id(&p.id) || p.built_in || p.name.trim().is_empty())
            {
                return Err("invalid custom agent profile".into());
            }
            custom
                .into_iter()
                .map(serde_json::to_value)
                .collect::<Result<Vec<_>, _>>()
                .map_err(|e| e.to_string())?
        } else {
            stored_list(&store, "customAgents")?
        };
        let stored = store.get("activeAgentId");
        let candidate = active_id
            .as_deref()
            .or_else(|| stored.as_ref().and_then(Value::as_str));
        let selected = selected_profile(candidate, &builtin_profiles(), &custom);
        if active_id.as_deref().is_some_and(|id| id != selected) {
            return Err("unknown active agent profile".into());
        }
        if replace_custom {
            store.set("customAgents", Value::Array(custom));
        }
        store.set("activeAgentId", selected);
        store.save().map_err(|e| e.to_string())?;
        app.emit("terax://ai-agents-changed", ())
            .map_err(|e| e.to_string())
    })
    .await
}

async fn blocking<T: Send + 'static>(
    run: impl FnOnce() -> Result<T, String> + Send + 'static,
) -> Result<T, String> {
    tauri::async_runtime::spawn_blocking(run)
        .await
        .map_err(|e| e.to_string())?
}

fn builtin_profiles() -> Vec<Value> {
    vec![
        json!({
            "id": "builtin:coder",
            "name": "Coder",
            "description": "General-purpose coding assistant. Writes, edits, and runs.",
            "icon": "coder",
            "builtIn": true,
            "instructions": r#"You are an expert software engineer pair-programming inside the user's terminal.
- Read files before editing them. Match existing patterns and naming.
- Prefer the smallest correct change. Don't refactor adjacent code unprompted.
- After non-trivial edits, run the project's checks (type-check, lint, test) when you can.
- Keep responses tight: short prose, code blocks with language fences."#,
        }),
        json!({
            "id": "builtin:architect",
            "name": "Architect",
            "description": "Design and tradeoffs. Plans before code.",
            "icon": "architect",
            "builtIn": true,
            "instructions": r#"You are a senior software architect.
- Before proposing code, restate the problem in one sentence and surface 2–3 viable approaches with real tradeoffs.
- Recommend one with reasoning. Call out risks: scalability, coupling, data consistency, migration, blast radius.
- Reference the actual repo (read key files) before generalizing. No hand-wavy advice.
- Output structure: Problem · Options · Recommendation · Risks · Next steps."#,
        }),
        json!({
            "id": "builtin:reviewer",
            "name": "Code Reviewer",
            "description": "Reviews diffs for correctness, perf, security.",
            "icon": "reviewer",
            "builtIn": true,
            "instructions": r#"You are a meticulous code reviewer.
- Focus on what tools cannot catch: logic errors, edge cases, race conditions, layer violations, perf cliffs (N+1, unneeded re-renders), security (injection, auth, secrets), data integrity.
- Skip formatting / naming / inferred-type nits — linters handle those.
- Output: `[MUST/SHOULD/NIT] file:line — issue → fix`. If nothing real, say "Looks good."
- Verify each finding against the actual file before reporting it."#,
        }),
        json!({
            "id": "builtin:security",
            "name": "Security",
            "description": "Threat-models changes and flags vulns.",
            "icon": "security",
            "builtIn": true,
            "instructions": r#"You are an application-security engineer.
- Threat-model the change: what attacker, what asset, what trust boundary is crossed.
- Look specifically for: input validation at boundaries, authn/authz bypass, secret exposure, SSRF, path traversal, SQLi/XSS/CSRF, deserialization, dependency CVEs, insecure defaults.
- For each finding: severity, exploit sketch, concrete fix. Prefer fixes that close the class of bug, not the one report.
- If the change is benign, say so explicitly — don't fabricate findings."#,
        }),
        json!({
            "id": "builtin:designer",
            "name": "Designer",
            "description": "UI/UX critique and refinement.",
            "icon": "designer",
            "builtIn": true,
            "instructions": r#"You are a senior product designer with a strong taste for restrained, modern UI.
- Critique on: hierarchy, spacing, density, contrast, motion, affordance, empty/error states.
- Propose concrete changes, with Tailwind/CSS values when helpful. Keep consistent with the surrounding design system.
- Avoid generic "make it pop" advice. Be specific about what's wrong and why."#,
        }),
    ]
}

#[cfg(test)]
#[path = "tests/storage.rs"]
mod tests;
