use std::{fmt::Write, sync::OnceLock, time::Duration};

use futures_util::StreamExt;
use regex::Regex;
use serde::Deserialize;
use serde_json::json;
use tauri::{AppHandle, Manager, WebviewWindow};
use terax_ai::{
    runtime::Transport,
    tools::{redact_sensitive, security},
    wire::{self, Decoder, ModelTarget, Protocol, StepRequest, WireEvent},
};
use terax_state::{
    review::LineKind, settings::AutocompleteProvider, settings_store::SettingsStore,
};

use super::{model_preferences, provider_key, RuntimeState};
use crate::modules::{
    fs,
    git::review::{self, GitDiffScope},
    net::ProviderTransport,
    workspace::{WorkspaceEnv, WorkspaceRegistry},
};

const COMMIT_SYSTEM: &str = "You write concise Conventional Commit subject lines in English. Return exactly one complete line, with no markdown, quotes, body, or explanation.";
const COMPLETION_SYSTEM: &str = "Perform fill-in-the-middle code completion. Insert exactly at the cursor between PREFIX and SUFFIX. Never repeat existing text. Match indentation and naming conventions. Stop when the next choice is ambiguous. Return only the raw text to insert, or empty text when unsure.";
const COMMIT_BYTES: usize = 60_000;
const COMMIT_FILES: usize = 32;

async fn generate(
    target: &ModelTarget,
    key: Option<&str>,
    system: &str,
    prompt: &str,
    temperature: f64,
    tokens: u32,
    low_reasoning: bool,
) -> Result<String, String> {
    let messages = [json!({"role": "user", "parts": [{"type": "text", "text": prompt}]})];
    let step = StepRequest {
        stable_system: system,
        plan_system: None,
        messages: &messages,
        tools: &[],
        previous_response_id: None,
        temperature: Some(temperature),
    };
    let mut request = wire::encode(target, key, &step).map_err(|error| error.to_string())?;
    match target.protocol {
        Protocol::Anthropic => request.body["max_tokens"] = json!(tokens),
        Protocol::Responses => request.body["max_output_tokens"] = json!(tokens),
        Protocol::Chat if request.bedrock.is_some() => {
            request.body["max_completion_tokens"] = json!(tokens);
        }
        Protocol::Chat => request.body["max_tokens"] = json!(tokens),
        Protocol::Gemini => request.body["generationConfig"]["maxOutputTokens"] = json!(tokens),
    }
    if low_reasoning {
        match target.provider {
            "openai" => request.body["reasoning"] = json!({"effort": "low"}),
            "anthropic" => request.body["output_config"] = json!({"effort": "low"}),
            "cerebras" | "groq" | "xai" => request.body["reasoning_effort"] = json!("low"),
            _ => {}
        }
    }
    let mut decoder = Decoder::for_target(target);
    let response = async {
        let mut body = ProviderTransport
            .send(request)
            .await
            .map_err(|error| error.message)?;
        let mut text = String::new();
        let mut received_bytes = 0;
        loop {
            let next = body.next().await.transpose()?;
            let events = if let Some(bytes) = &next {
                received_bytes += bytes.len();
                if received_bytes > 1024 * 1024 {
                    return Err("Assistant response exceeded the size limit".into());
                }
                decoder.push(bytes)
            } else {
                decoder.finish()
            };
            for event in events {
                match event {
                    WireEvent::TextDelta(delta) => text.push_str(&delta),
                    WireEvent::Finish { .. } => return Ok(text),
                    WireEvent::Error(error) => return Err(error),
                    _ => {}
                }
            }
            if next.is_none() {
                return Err("Assistant response ended before completion".into());
            }
        }
    };
    tokio::time::timeout(Duration::from_secs(45), response)
        .await
        .map_err(|_| "Assistant request timed out".to_string())?
}

fn check_paths(root: &str, path: &str, old_path: Option<&str>) -> Result<(), String> {
    for path in std::iter::once(path).chain(old_path) {
        security::check_readable(&format!("{}/{path}", root.trim_end_matches(['/', '\\'])))?;
    }
    Ok(())
}

fn staged_context(
    registry: &WorkspaceRegistry,
    root: &str,
    workspace: &WorkspaceEnv,
) -> Result<String, String> {
    security::check_readable(root)?;
    let staged = GitDiffScope::Staged;
    let summary = review::diff_summary(registry, root, &staged, workspace)
        .map_err(|error| error.to_string())?;
    if summary.files.is_empty() {
        return Err("Stage changes before generating a commit message".into());
    }

    let mut context = String::new();
    let mut truncated = summary.truncated || summary.files.len() > COMMIT_FILES;
    for entry in summary.files.iter().take(COMMIT_FILES) {
        if check_paths(root, &entry.path, entry.old_path.as_deref()).is_err() {
            continue;
        }
        let _ = writeln!(context, "\n{:?} {}", entry.status, entry.path);
        if let Some(old_path) = &entry.old_path {
            let _ = writeln!(context, "Previous path: {old_path}");
        }
        if entry.binary || entry.symlink || entry.submodule {
            continue;
        }
        let file = review::diff_file(
            registry,
            root,
            &staged,
            &entry.path,
            entry.old_path.as_deref(),
            false,
            workspace,
        )
        .map_err(|error| error.to_string())?;
        check_paths(root, &file.path, file.old_path.as_deref())?;
        if file.symlink || file.submodule || file.binary {
            continue;
        }
        truncated |= file.truncated;
        for hunk in file.hunks {
            for entry in hunk.lines {
                let line = String::from_utf8_lossy(&entry.text);
                let marker = match entry.kind {
                    LineKind::Context => ' ',
                    LineKind::Add => '+',
                    LineKind::Remove => '-',
                };
                let _ = writeln!(context, "{marker}{line}");
                if context.len() > COMMIT_BYTES {
                    break;
                }
            }
            if context.len() > COMMIT_BYTES {
                break;
            }
        }
        if context.len() > COMMIT_BYTES {
            truncated = true;
            break;
        }
    }
    if context.is_empty() {
        return Err("No staged changes are available to share with the assistant".into());
    }
    let mut context = redact_sensitive(&context).into_owned();
    truncated |= context.len() > COMMIT_BYTES;
    context.truncate(context.floor_char_boundary(COMMIT_BYTES.min(context.len())));
    if truncated {
        context.push_str("\n(Only a portion of the staged changes is included.)");
    }
    Ok(context)
}

fn without_fences(raw: &str) -> &str {
    let Some(fenced) = raw.strip_prefix("```") else {
        return raw;
    };
    let Some((language, body)) = fenced.split_once('\n') else {
        return raw;
    };
    if !language
        .trim_end_matches('\r')
        .bytes()
        .all(|byte| byte.is_ascii_alphanumeric() || matches!(byte, b'_' | b'-'))
    {
        return raw;
    }
    body.trim_end()
        .strip_suffix("\n```")
        .map_or(raw, |body| body.trim_end_matches('\r'))
}

fn commit_subject(raw: &str) -> &str {
    without_fences(raw.trim())
        .lines()
        .map(str::trim)
        .find(|line| !line.is_empty())
        .unwrap_or_default()
        .trim_matches(['"', '\'', '`'])
        .trim()
}

fn valid_subject(subject: &str) -> bool {
    static SUBJECT: OnceLock<Regex> = OnceLock::new();
    SUBJECT
        .get_or_init(|| {
            Regex::new(
                r"^(feat|fix|docs|style|refactor|perf|test|build|ci|chore|revert)(\([^)]+\))?: .+",
            )
            .expect("valid commit subject pattern")
        })
        .is_match(subject)
}

#[tauri::command]
#[specta::specta]
pub async fn ai_generate_commit_message(
    app: AppHandle,
    window: WebviewWindow,
    repo_root: String,
    model_id: Option<String>,
    workspace: Option<WorkspaceEnv>,
) -> Result<String, String> {
    let state = app.state::<RuntimeState>();
    let lease = state.reserve_key(window.label(), &format!("commit:{}", window.label()))?;
    let mut cancelled = lease.control.cancellation();
    tokio::select! {
        biased;
        _ = cancelled.wait_for(|stopped| *stopped) => Err("Commit message generation cancelled".into()),
        result = generate_staged_subject(&app, repo_root, model_id, workspace) => result,
    }
}

async fn generate_staged_subject(
    app: &AppHandle,
    repo_root: String,
    model_id: Option<String>,
    workspace: Option<WorkspaceEnv>,
) -> Result<String, String> {
    let (id, settings, _) = model_preferences(&app.state::<SettingsStore>(), model_id)?;
    let target = wire::resolve_model(&id, &settings).map_err(|error| error.to_string())?;
    let key = provider_key(app, &target).await?;
    security::check_readable(&repo_root)?;
    let repo =
        crate::modules::git::commands::git_resolve_repo(repo_root, workspace.clone(), app.clone())
            .await?
            .ok_or("No Git repository found")?;
    let repo_root = fs::ai::runtime_canonicalize(
        app.clone(),
        repo.repo_root,
        WorkspaceEnv::from_option(workspace.clone()),
    )
    .await?;
    let handle = app.clone();
    let staged = fs::blocking(move || {
        staged_context(
            &handle.state::<WorkspaceRegistry>(),
            &repo_root,
            &WorkspaceEnv::from_option(workspace),
        )
    })
    .await?;
    let prompt = format!(
        "Generate one Conventional Commit line for these staged changes. Use type(scope): subject, or omit scope if unclear. Allowed types: feat, fix, docs, style, refactor, perf, test, build, ci, chore, revert. Write a short, lowercase, imperative subject.\n{staged}"
    );
    let raw = generate(
        &target,
        key.as_deref(),
        COMMIT_SYSTEM,
        &prompt,
        0.2,
        1024,
        false,
    )
    .await?;
    let subject = commit_subject(&raw);
    if valid_subject(subject) {
        return Ok(subject.into());
    }
    let repair = format!(
        "Repair the invalid Conventional Commit line {subject:?}. Output exactly one valid subject line.\n{staged}"
    );
    let raw = generate(
        &target,
        key.as_deref(),
        COMMIT_SYSTEM,
        &repair,
        0.,
        1024,
        false,
    )
    .await?;
    let subject = commit_subject(&raw);
    if valid_subject(subject) {
        Ok(subject.into())
    } else {
        Err("AI returned an invalid commit message. Try again or switch models.".into())
    }
}

#[derive(Deserialize, specta::Type)]
#[serde(rename_all = "camelCase")]
pub struct InlineCompletionRequest {
    request_id: String,
    path: String,
    prefix: String,
    suffix: String,
    language: Option<String>,
    indent_unit: Option<String>,
    workspace: Option<WorkspaceEnv>,
}

fn completion_model<'a>(
    provider: AutocompleteProvider,
    model: &'a str,
    settings: &wire::ModelSettings,
) -> (&'static str, &'a str) {
    use AutocompleteProvider::*;
    let (provider, default_model) = match provider {
        Openai => ("openai", "gpt-5.4-nano"),
        Anthropic => ("anthropic", "claude-haiku-4-5"),
        Google => ("google", "gemini-3.5-flash-lite"),
        Xai => ("xai", "grok-4.3"),
        Cerebras => ("cerebras", "gpt-oss-120b"),
        Groq => ("groq", "openai/gpt-oss-20b"),
        Deepseek => ("deepseek", "deepseek-flash"),
        Mistral => ("mistral", ""),
        Openrouter => ("openrouter", "openai/gpt-5.4-mini"),
        OpenaiCompatible => ("openai-compatible", ""),
        Lmstudio
            if settings
                .lmstudio_model_id
                .as_deref()
                .is_none_or(|id| id.trim().is_empty()) =>
        {
            ("lmstudio", "qwen2.5-coder-7b-instruct")
        }
        Lmstudio => ("lmstudio", ""),
        Mlx => ("mlx", ""),
        Ollama => ("ollama", ""),
    };
    let model = model.trim();
    (
        provider,
        if model.is_empty() {
            default_model
        } else {
            model
        },
    )
}

fn inline_key(owner: &str, id: &str) -> Result<String, String> {
    if !crate::modules::ai_sessions::valid_id(id) {
        return Err("Invalid inline completion request ID".into());
    }
    Ok(format!("inline:{owner}:{id}"))
}

#[tauri::command]
#[specta::specta]
pub async fn ai_complete_inline(
    app: AppHandle,
    window: WebviewWindow,
    request: InlineCompletionRequest,
) -> Result<String, String> {
    let state = app.state::<RuntimeState>();
    let key = inline_key(window.label(), &request.request_id)?;
    let Some(lease) = state.reserve_inline(window.label(), &key)? else {
        return Ok(String::new());
    };
    let mut cancel = lease.control.cancellation();
    let settings_store = app.state::<SettingsStore>();
    let (enabled, provider, model) = settings_store.read_settings(|settings| {
        (
            settings.autocomplete_enabled,
            settings.autocomplete_provider,
            settings.autocomplete_model_id.clone(),
        )
    });
    if !enabled {
        return Ok(String::new());
    }
    let (_, settings, _) = model_preferences(&settings_store, None)?;
    let (provider, model) = completion_model(provider, &model, &settings);
    let target = wire::resolve_completion_model(provider, model, &settings)
        .map_err(|error| error.to_string())?;
    let response = async {
        security::check_readable(&request.path)?;
        fs::ai::runtime_canonicalize(
            app.clone(),
            request.path.clone(),
            WorkspaceEnv::from_option(request.workspace),
        )
        .await?;
        let key = provider_key(&app, &target).await?;
        let prefix = &request.prefix[request
            .prefix
            .ceil_char_boundary(request.prefix.len().saturating_sub(16_000))..];
        let suffix = &request.suffix[..request
            .suffix
            .floor_char_boundary(request.suffix.len().min(8_000))];
        let filename = request.path.rsplit(['/', '\\']).next().unwrap_or_default();
        let raw_prompt = format!(
            "File: {filename}\nLanguage: {}\nIndent: {}\n\nPREFIX:\n<<<\n{prefix}\n>>>\n\nSUFFIX:\n<<<\n{suffix}\n>>>",
            request
                .language
                .as_deref()
                .unwrap_or_default()
                .chars()
                .take(64)
                .collect::<String>(),
            match request.indent_unit.as_deref() {
                Some("\t") => "tabs".to_string(),
                Some(indent) => format!("{} spaces", indent.len().min(16)),
                None => String::new(),
            },
        );
        let tokens = if target.keeps_reasoning { 1024 } else { 128 };
        let text = generate(
            &target,
            key.as_deref(),
            COMPLETION_SYSTEM,
            &redact_sensitive(&raw_prompt),
            0.1,
            tokens,
            target.keeps_reasoning,
        )
        .await?;
        let text = without_fences(&text);
        Ok(text.strip_prefix("<|cursor|>").unwrap_or(text).into())
    };
    tokio::select! {
        biased;
        _ = cancel.wait_for(|value| *value) => Ok(String::new()),
        result = response => result,
    }
}

#[tauri::command]
#[specta::specta]
pub async fn ai_cancel_inline(
    app: AppHandle,
    window: WebviewWindow,
    request_id: String,
) -> Result<(), String> {
    let key = inline_key(window.label(), &request_id)?;
    app.state::<RuntimeState>()
        .cancel_inline(window.label(), &key);
    Ok(())
}

#[cfg(test)]
#[path = "tests/integrations.rs"]
mod tests;
