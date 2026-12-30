mod composer;
pub(crate) mod integrations;
mod registry;
pub(crate) mod storage;
pub(crate) mod tool_host;
pub(crate) mod turn_events;
pub(crate) mod voice;

use futures_util::future::BoxFuture;
use serde::Deserialize;
use serde_json::Value;
use tauri::ipc::{CommandArg, CommandItem, Invoke, InvokeBody};
use tauri::{AppHandle, Manager, WebviewWindow};
use terax_ai::{
    history::Conversation,
    prompt::{self, Attachment, Environment},
    runtime::{Journal, Outcome, Turn},
    tools::{self, QueuedEdit, ToolContext},
    wire::{self, ModelSettings},
};
use terax_state::settings_store::SettingsStore;

use crate::modules::{
    ai_sessions, fs,
    net::ProviderTransport,
    secrets,
    state_stream::{Document, StateStream},
    workspace::WorkspaceEnv,
};
pub(crate) use registry::RuntimeState;
use tool_host::NativeToolHost;

use turn_events::SessionSink;

#[derive(Deserialize, specta::Type)]
#[serde(rename_all = "camelCase")]
pub struct StartTurn {
    session_id: String,
    model_id: Option<String>,
    retry_user_id: Option<String>,
    #[serde(default)]
    text: String,
    #[serde(default)]
    attachments: Vec<Attachment>,
    #[serde(default)]
    attachment_paths: Vec<String>,
    #[serde(default)]
    environment: Environment,
    workspace: Option<WorkspaceEnv>,
    #[serde(default)]
    plan_mode: bool,
}

struct SessionJournal<'a> {
    app: &'a AppHandle,
    id: &'a str,
    conversation: Conversation,
}

impl Journal for SessionJournal<'_> {
    fn save<'a>(&'a self, tail: &'a [Value]) -> BoxFuture<'a, Result<(), String>> {
        Box::pin(async move {
            let mut snapshot = self.conversation.clone();
            snapshot.messages.extend_from_slice(tail);
            ai_sessions::save_conversation(self.app, self.id, snapshot).await
        })
    }

    fn save_checkpoint<'a>(
        &'a self,
        tail: &'a [Value],
        partial: Value,
    ) -> BoxFuture<'a, Result<(), String>> {
        Box::pin(async move {
            let mut snapshot = self.conversation.clone();
            snapshot.messages.extend_from_slice(tail);
            snapshot.messages.push(partial);
            ai_sessions::save_conversation_checkpoint(self.app, self.id, snapshot).await
        })
    }
}

async fn project_memory(
    app: &AppHandle,
    root: Option<&str>,
    workspace: Option<WorkspaceEnv>,
) -> Option<String> {
    let root = root?;
    let path = format!("{}/TERAX.md", root.trim_end_matches('/'));
    tools::security::check_readable(&path).ok()?;
    let canonical = fs::file::fs_canonicalize(path, workspace.clone(), None)
        .await
        .ok()?;
    tools::security::check_readable(&canonical).ok()?;
    fs::project_memory::fs_read_project_memory(root.into(), canonical, workspace, app.clone())
        .await
        .ok()
        .flatten()
}

async fn attach_files(
    app: &AppHandle,
    paths: Vec<String>,
    workspace: Option<WorkspaceEnv>,
    attachments: &mut Vec<Attachment>,
) -> Result<(), String> {
    let mut seen = std::collections::HashSet::new();
    for path in paths {
        if !seen.insert(path.clone()) {
            continue;
        }
        tools::security::check_readable(&path)?;
        let file = fs::ai::ai_read_file(app.clone(), path.clone(), workspace.clone()).await?;
        match file {
            fs::file::ReadResult::Text { content, .. } => attachments.push(Attachment::Text {
                name: path.rsplit(['/', '\\']).next().unwrap_or(&path).to_owned(),
                media_type: "text/plain".into(),
                text: content,
            }),
            _ => return Err("attached file must be text and within the file size limit".into()),
        }
    }
    Ok(())
}

fn wire_context_limit(limit: f64) -> Result<u64, String> {
    // Settings use JS numbers, while the wire catalogue uses unsigned token counts.
    if (0.0..u64::MAX as f64).contains(&limit) && limit.fract() == 0.0 {
        Ok(limit as u64)
    } else {
        Err("Invalid model context limit".into())
    }
}

fn model_preferences(
    store: &SettingsStore,
    selected: Option<String>,
) -> Result<(String, ModelSettings, String), String> {
    store.read_settings(|settings| {
        Ok((
            selected.unwrap_or_else(|| settings.default_model_id.clone()),
            ModelSettings {
                lmstudio_base_url: Some(settings.lmstudio_base_url.clone()),
                lmstudio_model_id: Some(settings.lmstudio_model_id.clone()),
                mlx_base_url: Some(settings.mlx_base_url.clone()),
                mlx_model_id: Some(settings.mlx_model_id.clone()),
                ollama_base_url: Some(settings.ollama_base_url.clone()),
                ollama_model_id: Some(settings.ollama_model_id.clone()),
                openai_compatible_base_url: Some(settings.openai_compatible_base_url.clone()),
                openai_compatible_model_id: Some(settings.openai_compatible_model_id.clone()),
                openai_compatible_context_limit: Some(wire_context_limit(
                    settings.openai_compatible_context_limit,
                )?),
                openrouter_model_id: Some(settings.openrouter_model_id.clone()),
                custom_endpoints: settings
                    .custom_endpoints
                    .iter()
                    .map(|endpoint| {
                        Ok(wire::CustomEndpoint {
                            id: endpoint.id.clone(),
                            name: endpoint.name.clone(),
                            base_url: endpoint.base_url.clone(),
                            model_id: endpoint.model_id.clone(),
                            context_limit: wire_context_limit(endpoint.context_limit)?,
                            bedrock: endpoint.bedrock.as_ref().map(|aws| wire::BedrockProfile {
                                profile: aws.profile.clone(),
                                region: aws.region.clone(),
                            }),
                        })
                    })
                    .collect::<Result<_, String>>()?,
            },
            settings.custom_instructions.clone(),
        ))
    })
}

async fn prepare_model(
    app: &AppHandle,
    selected: Option<String>,
    root: Option<&str>,
    workspace: Option<WorkspaceEnv>,
) -> Result<(wire::ModelTarget, Option<String>, String), String> {
    let (model, settings, instructions) =
        model_preferences(&app.state::<SettingsStore>(), selected)?;
    let handle = app.clone();
    let persona = fs::blocking(move || storage::active_persona(&handle, None)).await?;
    let target = wire::resolve_model(&model, &settings).map_err(|e| e.to_string())?;
    let key = provider_key(app, &target).await?;
    let memory = project_memory(app, root, workspace).await;
    let system = prompt::system(
        &model,
        memory.as_deref(),
        Some((&persona.0, &persona.1)),
        &instructions,
    );
    Ok((target, key, system))
}

async fn provider_key(
    app: &AppHandle,
    target: &wire::ModelTarget,
) -> Result<Option<String>, String> {
    Ok(if let Some(account) = target.keyring_account.as_deref() {
        secrets::secrets_get(app.clone(), wire::KEYRING_SERVICE.into(), account.into())
            .await?
            .filter(|s| !s.is_empty())
    } else {
        None
    })
}

// Reserve the writer before returning to the IPC loop so an immediate Stop
// cannot overtake admission. Large attachment payloads are decoded off-thread.
pub(crate) struct AdmittedTurn {
    document: Document,
    lease: registry::Lease,
}

impl specta::function::FunctionArg for AdmittedTurn {
    fn to_datatype(_: &mut specta::Types) -> Option<specta::datatype::DataType> {
        None
    }
}

pub(crate) fn invoke_start_turn(invoke: Invoke<tauri::Wry>) -> bool {
    let Invoke {
        message,
        resolver,
        acl,
    } = invoke;
    let webview = message.webview_ref();
    let stream = webview.state::<StateStream>();
    let admission = (|| {
        let InvokeBody::Json(body) = message.payload() else {
            return Err("invalid turn request".to_string());
        };
        let id = body["request"]["sessionId"]
            .as_str()
            .ok_or("missing conversation id")?;
        let document = stream.admit_open(webview.label())?;
        let state = webview.state::<RuntimeState>();
        let lease = stream.with_document(&document, || state.reserve(webview.label(), id))??;
        Ok(AdmittedTurn { document, lease })
    })();
    resolver.respond_async(async move {
        let admission = admission?;
        let item = |key| CommandItem {
            plugin: None,
            name: "ai_start_turn",
            key,
            message: &message,
            acl: &acl,
        };
        let window = WebviewWindow::from_command(item("window"))?;
        let app = AppHandle::from_command(item("app"))?;
        let request = StartTurn::from_command(item("request"))?;
        ai_start_turn(app, window, request, admission)
            .await
            .map_err(Into::into)
    });
    true
}

#[specta::specta]
pub(crate) async fn ai_start_turn(
    app: AppHandle,
    window: WebviewWindow,
    request: StartTurn,
    admission: AdmittedTurn,
) -> Result<Outcome, String> {
    let state = app.state::<RuntimeState>();
    let stream = app.state::<StateStream>();
    let id = &request.session_id;
    let AdmittedTurn { document, lease } = admission;
    let host = NativeToolHost::new(
        app.clone(),
        request.workspace.clone(),
        window.label().into(),
        Some(document.clone()),
    );
    let mut cancel = lease.control.cancellation();
    let (target, key, system) = tokio::select! {
        biased;
        _ = cancel.wait_for(|v| *v) => return Err("turn cancelled".into()),
        result = prepare_model(&app,request.model_id,request.environment.workspace_root.as_deref(),request.workspace.clone()) => result?,
    };
    let mut conversation = ai_sessions::load_conversation(&app, id)
        .await?
        .unwrap_or_else(|| Conversation::new(vec![]));
    let attempt_id = terax_ai::runtime::new_id()?;
    let turn_id = if let Some(id) = request.retry_user_id {
        prepare_retry(&mut conversation, &id)?;
        id
    } else {
        let mut attachments = request.attachments;
        tokio::select! {
            biased;
            _ = cancel.wait_for(|v| *v) => return Err("turn cancelled".into()),
            result = attach_files(&app, request.attachment_paths, request.workspace.clone(), &mut attachments) => result?,
        }
        let text = composer::expand(&app, request.text).await?;
        let message = prompt::user_message(attempt_id.clone(), &text, attachments)?;
        conversation.messages.push(message);
        attempt_id.clone()
    };
    let mut history = conversation.messages.clone();
    request.environment.inject(&mut history);
    let journal = SessionJournal {
        app: &app,
        id,
        conversation,
    };
    journal.save(&[]).await?;
    let ctx = ToolContext {
        session_id: id.clone(),
        cwd: request.environment.cwd,
        workspace_root: request.environment.workspace_root,
        plan_mode: request.plan_mode,
        read_only: false,
        state: state.tools(window.label(), id)?,
    };
    let sink = SessionSink::new(&stream, &document, id, &turn_id, &attempt_id)?;
    let result = Turn {
        target: &target,
        key: key.as_deref(),
        http: &ProviderTransport,
        host: &host,
        tools: &ctx,
        events: &sink,
        journal: &journal,
        control: &lease.control,
    }
    .run(history, &system)
    .await;
    if let Err(error) = &result {
        // Read the last durable checkpoint, which includes any tools already dispatched.
        if let Some(mut saved) = ai_sessions::load_conversation(&app, id).await? {
            if let Some(user) = saved
                .messages
                .iter_mut()
                .rev()
                .find(|m| m["role"] == "user" && m["id"] == turn_id)
            {
                user["teraxTurnError"] = error.clone().into();
                ai_sessions::save_conversation(&app, id, saved).await?;
            }
        }
    }
    result
}

fn prepare_retry(conversation: &mut Conversation, id: &str) -> Result<(), String> {
    let messages = &mut conversation.messages;
    let index = messages
        .iter()
        .rposition(|m| m["role"] == "user")
        .ok_or("No failed turn to retry")?;
    if messages[index]["id"] != id || !messages[index]["teraxTurnError"].is_string() {
        return Err("Only the latest failed turn can be retried".into());
    }
    // Completed tool calls must remain in provider history. An interrupted approval
    // or dispatch can have an unknown outcome and requires a fresh user decision.
    for part in messages[index + 1..]
        .iter()
        .filter_map(|m| m["parts"].as_array())
        .flatten()
    {
        if part["type"]
            .as_str()
            .is_some_and(|t| t == "dynamic-tool" || t.starts_with("tool-"))
            && !matches!(
                part["state"].as_str(),
                Some("output-available" | "output-denied")
            )
        {
            return Err("Check the interrupted tool call before starting a new turn".into());
        }
    }
    if messages.last().is_some_and(|m| {
        m["metadata"]["error"].is_string()
            && m["parts"].as_array().is_some_and(|parts| {
                parts
                    .iter()
                    .all(|p| matches!(p["type"].as_str(), Some("text" | "reasoning")))
            })
    }) {
        messages.pop();
    }
    messages[index]
        .as_object_mut()
        .unwrap()
        .remove("teraxTurnError");
    Ok(())
}

#[tauri::command]
#[specta::specta]
pub async fn ai_approval_decision(
    app: AppHandle,
    window: WebviewWindow,
    id: String,
    approval_id: String,
    approved: bool,
) -> Result<(), String> {
    app.state::<RuntimeState>()
        .control(window.label(), &id)?
        .decide(&approval_id, approved)
}

#[tauri::command]
#[specta::specta]
pub async fn ai_cancel_turn(
    app: AppHandle,
    window: WebviewWindow,
    id: String,
) -> Result<(), String> {
    app.state::<RuntimeState>()
        .control(window.label(), &id)?
        .cancel();
    Ok(())
}

#[tauri::command]
#[specta::specta]
pub async fn ai_pending_plan(
    app: AppHandle,
    window: WebviewWindow,
    id: String,
) -> Result<Vec<QueuedEdit>, String> {
    let state = app.state::<RuntimeState>();
    let Some(tools) = state.existing_tools(window.label(), &id) else {
        return Ok(Vec::new());
    };
    Ok(tools.pending_plan().await)
}

#[tauri::command]
#[specta::specta]
pub async fn ai_plan_decision(
    app: AppHandle,
    window: WebviewWindow,
    id: String,
    edit_id: String,
    accept: bool,
    workspace: Option<WorkspaceEnv>,
) -> Result<QueuedEdit, String> {
    let state = app.state::<RuntimeState>();
    let lease = state.reserve(window.label(), &id)?;
    let tools = state
        .existing_tools(window.label(), &id)
        .ok_or("no pending plan")?;
    let ctx = ToolContext {
        session_id: id,
        cwd: None,
        workspace_root: None,
        read_only: false,
        plan_mode: false,
        state: tools,
    };
    let host = NativeToolHost::new(app.clone(), workspace, window.label().into(), None);
    tools::apply_plan(&host, &ctx, &edit_id, accept, lease.control.cancellation()).await
}

#[tauri::command]
#[specta::specta]
pub async fn ai_session_delete_conversation(app: AppHandle, id: String) -> Result<(), String> {
    ai_sessions::delete_conversation(&app, &id).await
}

#[cfg(test)]
#[path = "tests/model_settings.rs"]
mod model_settings_tests;
