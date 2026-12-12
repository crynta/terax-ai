use serde::{Deserialize, Serialize};
use tauri_plugin_store::StoreExt;
use terax_ai::history::{derive_title, Conversation, Format};

use super::{
    atomic_write, data_dir, delete_messages, file_edges, message_path, read_messages, sibling,
    Commit, FileEdges, SessionFilesState, LEGACY_KEY_PREFIX, LEGACY_STORE, MAX_VERSIONED_BYTES,
};
use super::{Manager, Path, SystemTime, Value};
use crate::modules::{
    ai::{storage::delete_todos, tool_host::NativeToolResources, turn_events, RuntimeState},
    state_stream::StateStream,
};

#[derive(Clone, Debug, Serialize, Deserialize, specta::Type)]
#[serde(rename_all = "camelCase")]
pub struct SessionMeta {
    id: String,
    title: String,
    created_at: u64,
    updated_at: u64,
    #[serde(flatten)]
    extra: serde_json::Map<String, Value>,
}

#[derive(Serialize, specta::Type)]
#[serde(rename_all = "camelCase")]
pub struct SessionList {
    sessions: Vec<SessionMeta>,
    active_id: Option<String>,
}

fn now_ms() -> u64 {
    SystemTime::now()
        .duration_since(SystemTime::UNIX_EPOCH)
        .unwrap_or_default()
        .as_millis()
        .try_into()
        .unwrap_or(u64::MAX)
}

fn session_meta(id: &str, title: String) -> SessionMeta {
    let now = now_ms();
    SessionMeta {
        id: id.to_owned(),
        title,
        created_at: now,
        updated_at: now,
        extra: Default::default(),
    }
}

fn metadata(store: &tauri_plugin_store::Store<tauri::Wry>) -> Result<Vec<SessionMeta>, String> {
    match store.get("sessions") {
        None | Some(Value::Null) => Ok(Vec::new()),
        Some(value) => serde_json::from_value(value).map_err(|e| e.to_string()),
    }
}

fn set_metadata(
    store: &tauri_plugin_store::Store<tauri::Wry>,
    sessions: &[SessionMeta],
) -> Result<(), String> {
    store.set(
        "sessions",
        serde_json::to_value(sessions).map_err(|e| e.to_string())?,
    );
    Ok(())
}

async fn with_files<T: Send + 'static>(
    app: &tauri::AppHandle,
    run: impl FnOnce(tauri::AppHandle, &Path) -> Result<T, String> + Send + 'static,
) -> Result<T, String> {
    let root = data_dir(app)?;
    let guard = app
        .state::<SessionFilesState>()
        .gate
        .clone()
        .lock_owned()
        .await;
    let app = app.clone();
    tauri::async_runtime::spawn_blocking(move || {
        let _guard = guard;
        run(app, &root)
    })
    .await
    .map_err(|e| e.to_string())?
}

fn write_versioned(
    path: &Path,
    conversation: &Conversation,
    keep_previous: bool,
    durable: bool,
) -> Result<(), String> {
    let bytes = conversation.encode().map_err(|e| e.to_string())?;
    if bytes.len() > MAX_VERSIONED_BYTES {
        return Err("conversation is too large to save".into());
    }
    atomic_write(
        path,
        &bytes,
        Commit {
            replace: true,
            durable,
            keep_previous,
        },
    )
}

fn upgrade_file(path: &Path, bytes: &[u8]) -> Result<Conversation, String> {
    let (conversation, format) = Conversation::decode(bytes).map_err(|e| e.to_string())?;
    if format == Format::UiMessages {
        atomic_write(
            &sibling(path, ".v1.bak"),
            bytes,
            Commit {
                replace: false,
                durable: true,
                keep_previous: false,
            },
        )?;
        write_versioned(path, &conversation, false, true)?;
    }
    Ok(conversation)
}

pub async fn load_conversation(
    app: &tauri::AppHandle,
    id: &str,
) -> Result<Option<Conversation>, String> {
    let id = id.to_owned();
    with_files(app, move |app, root| {
        let path = message_path(root, &id)?;
        let file = read_messages(root, &id);
        if let Ok(Some(bytes)) = file.as_ref() {
            return upgrade_file(&path, bytes).map(Some);
        }

        let store = app.store(LEGACY_STORE).map_err(|e| e.to_string())?;
        let key = format!("{LEGACY_KEY_PREFIX}{id}");
        match file {
            Ok(None) => {}
            Err(error) if error.starts_with("corrupt:") && store.has(&key) => {}
            Err(error) => return Err(error),
            Ok(Some(_)) => unreachable!("handled above"),
        }
        let Some(Value::Array(messages)) = store.get(&key) else {
            return Ok(None);
        };

        let bytes = serde_json::to_vec(&messages).map_err(|e| e.to_string())?;
        super::validate_conversation(&bytes)?;
        let conversation = upgrade_file(&path, &bytes)?;
        // Verify the new file before dropping the original store key.
        if !super::message_file_is_valid(root, &id) {
            return Err("migrated conversation could not be read back".into());
        }
        store.delete(key);
        store.save().map_err(|e| e.to_string())?;
        Ok(Some(conversation))
    })
    .await
}

pub async fn save_conversation(
    app: &tauri::AppHandle,
    id: &str,
    conversation: Conversation,
) -> Result<(), String> {
    save_conversation_with_durability(app, id, conversation, true).await
}

pub async fn save_conversation_checkpoint(
    app: &tauri::AppHandle,
    id: &str,
    conversation: Conversation,
) -> Result<(), String> {
    save_conversation_with_durability(app, id, conversation, false).await
}

async fn save_conversation_with_durability(
    app: &tauri::AppHandle,
    id: &str,
    conversation: Conversation,
    durable: bool,
) -> Result<(), String> {
    let id = id.to_owned();
    with_files(app, move |app, root| {
        let path = message_path(root, &id)?;
        let store = app.store(LEGACY_STORE).map_err(|e| e.to_string())?;
        let mut sessions = metadata(&store)?;
        // Reject unsupported versions and archive unconverted data even for
        // callers that save without first loading.
        if file_edges(&path) != FileEdges::Current {
            let previous = read_messages(root, &id)?;
            if let Some(bytes) = previous {
                upgrade_file(&path, &bytes)?;
            }
        }
        write_versioned(&path, &conversation, true, durable)?;
        let added = !sessions.iter().any(|session| session.id == id);
        let changed = if let Some(session) = sessions.iter_mut().find(|session| session.id == id) {
            update_after_save(session, &conversation, durable)
        } else {
            sessions.insert(0, session_meta(&id, derive_title(&conversation.messages)));
            true
        };
        if changed {
            set_metadata(&store, &sessions)?;
            if added && store.get("activeId").is_none_or(|id| id.is_null()) {
                store.set("activeId", Value::String(id));
            }
            store.save().map_err(|e| e.to_string())?;
        }
        Ok(())
    })
    .await
}

fn update_after_save(
    session: &mut SessionMeta,
    conversation: &Conversation,
    durable: bool,
) -> bool {
    let mut changed = durable;
    if session.title.is_empty() || session.title == "New chat" {
        let title = derive_title(&conversation.messages);
        if session.title != title {
            session.title = title;
            changed = true;
        }
    }
    if changed {
        session.updated_at = now_ms();
    }
    changed
}

pub async fn delete_conversation(app: &tauri::AppHandle, id: &str) -> Result<(), String> {
    let lease = app.state::<RuntimeState>().reserve_legacy(id, true)?;
    let id = id.to_owned();
    with_files(app, move |app, root| {
        let store = app.store(LEGACY_STORE).map_err(|e| e.to_string())?;
        let mut sessions = metadata(&store)?;
        sessions.retain(|session| session.id != id);
        // A queued save that entered the registry before this delete can
        // still be waiting on the file gate. It must not recreate the file.
        lease.mark_deleted();
        app.state::<StateStream>()
            .forget_ai_turn(&turn_events::topic(&id));
        let legacy_key = format!("{LEGACY_KEY_PREFIX}{id}");
        store.delete(legacy_key);
        store.save().map_err(|e| e.to_string())?;
        delete_messages(root, &id)?;
        app.state::<RuntimeState>().remove_session(&id);
        app.state::<NativeToolResources>().close_session(&app, &id);
        delete_todos(&app, &id)?;
        if store.get("activeId").as_ref().and_then(Value::as_str) == Some(&id) {
            store.set(
                "activeId",
                sessions
                    .first()
                    .map_or(Value::Null, |session| Value::String(session.id.clone())),
            );
        }
        set_metadata(&store, &sessions)?;
        let result = store.save().map_err(|e| e.to_string());
        drop(lease);
        result
    })
    .await
}

#[tauri::command]
#[specta::specta]
pub async fn ai_session_list(app: tauri::AppHandle) -> Result<SessionList, String> {
    with_files(&app, |app, _| {
        let store = app.store(LEGACY_STORE).map_err(|e| e.to_string())?;
        let sessions = metadata(&store)?;
        let active_id: Option<String> =
            serde_json::from_value(store.get("activeId").unwrap_or(Value::Null))
                .map_err(|e| e.to_string())?;
        let active_id = active_id.filter(|id| sessions.iter().any(|session| &session.id == id));
        Ok(SessionList {
            sessions,
            active_id,
        })
    })
    .await
}

#[tauri::command]
#[specta::specta]
pub async fn ai_session_load_conversation(
    app: tauri::AppHandle,
    id: String,
) -> Result<Option<Conversation>, String> {
    load_conversation(&app, &id).await
}

#[tauri::command]
#[specta::specta]
pub async fn ai_session_create(
    app: tauri::AppHandle,
    only_if_empty: Option<bool>,
) -> Result<String, String> {
    with_files(&app, move |app, root| {
        let store = app.store(LEGACY_STORE).map_err(|e| e.to_string())?;
        let mut sessions = metadata(&store)?;
        if only_if_empty == Some(true) {
            if let Some(first) = sessions.first() {
                let active = store.get("activeId");
                let active = active
                    .as_ref()
                    .and_then(Value::as_str)
                    .and_then(|id| sessions.iter().find(|s| s.id == id));
                return Ok(active.unwrap_or(first).id.clone());
            }
        }
        let id = terax_ai::runtime::new_id()?;
        let path = message_path(root, &id)?;
        if path.try_exists().map_err(|e| e.to_string())? || sessions.iter().any(|s| s.id == id) {
            return Err("Conversation already exists".into());
        }
        sessions.insert(0, session_meta(&id, "New chat".into()));
        set_metadata(&store, &sessions)?;
        store.set("activeId", Value::String(id.clone()));
        store.save().map_err(|e| e.to_string())?;
        Ok(id)
    })
    .await
}

#[tauri::command]
#[specta::specta]
pub async fn ai_session_rename(
    app: tauri::AppHandle,
    id: String,
    title: String,
) -> Result<(), String> {
    with_files(&app, move |app, root| {
        message_path(root, &id)?;
        let store = app.store(LEGACY_STORE).map_err(|e| e.to_string())?;
        let mut sessions = metadata(&store)?;
        let session = sessions
            .iter_mut()
            .find(|session| session.id == id)
            .ok_or("unknown conversation id")?;
        session.title = title;
        session.updated_at = now_ms();
        set_metadata(&store, &sessions)?;
        store.save().map_err(|e| e.to_string())
    })
    .await
}

#[tauri::command]
#[specta::specta]
pub async fn ai_session_set_active(app: tauri::AppHandle, id: String) -> Result<(), String> {
    with_files(&app, move |app, root| {
        message_path(root, &id)?;
        let store = app.store(LEGACY_STORE).map_err(|e| e.to_string())?;
        if !metadata(&store)?.iter().any(|session| session.id == id) {
            return Err("unknown conversation id".into());
        }
        store.set("activeId", Value::String(id));
        store.save().map_err(|e| e.to_string())
    })
    .await
}

#[cfg(test)]
#[path = "tests/native.rs"]
mod tests;
