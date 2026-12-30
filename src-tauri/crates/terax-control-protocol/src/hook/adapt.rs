use serde::{Deserialize, Deserializer};
use serde_json::Value;

use super::text::{clean_text, truncate_str};
use super::{
    is_decision_event, AgentName, HookFacts, HookKind, PermissionInfo, SubagentInfo, SubagentState,
    Suggestion, ToolInfo, MAX_LABEL, MAX_MESSAGE, MAX_NAME, MAX_PATH, MAX_PREVIEW, MAX_SESSION_ID,
    MAX_SUGGESTIONS,
};

#[derive(Debug, PartialEq, Eq)]
pub enum NormalizeError {
    UnsupportedEvent,
}

/// Union of the stdin fields the supported agents send. Claude Code and Codex
/// share most names; Gemini adds `prompt_response` and `details`; the Pi
/// extension emits Claude-shaped payloads. Every field is optional and a field
/// of the wrong type reads as absent.
#[derive(Default, Deserialize)]
struct Fields {
    #[serde(default, alias = "conversationId", deserialize_with = "text")]
    session_id: Option<String>,
    #[serde(default, alias = "transcriptPath", deserialize_with = "text")]
    transcript_path: Option<String>,
    #[serde(default, deserialize_with = "text")]
    cwd: Option<String>,
    #[serde(default, alias = "toolName", deserialize_with = "text")]
    tool_name: Option<String>,
    #[serde(default, alias = "toolUseId", deserialize_with = "text")]
    tool_use_id: Option<String>,
    #[serde(default, alias = "toolInput")]
    tool_input: Value,
    #[serde(default, alias = "lastUserInput", deserialize_with = "text")]
    prompt: Option<String>,
    #[serde(default, deserialize_with = "text")]
    prompt_response: Option<String>,
    #[serde(default, deserialize_with = "text")]
    last_assistant_message: Option<String>,
    #[serde(default, deserialize_with = "text")]
    message: Option<String>,
    #[serde(default, deserialize_with = "text")]
    title: Option<String>,
    #[serde(default, deserialize_with = "text")]
    notification_type: Option<String>,
    #[serde(default)]
    details: Value,
    #[serde(default, deserialize_with = "text")]
    error: Option<String>,
    #[serde(default, deserialize_with = "text")]
    error_details: Option<String>,
    #[serde(default, deserialize_with = "text")]
    source: Option<String>,
    #[serde(default, deserialize_with = "text")]
    reason: Option<String>,
    #[serde(default, deserialize_with = "text")]
    agent_id: Option<String>,
    #[serde(default, deserialize_with = "text")]
    agent_type: Option<String>,
    #[serde(default, deserialize_with = "flag")]
    is_error: Option<bool>,
    #[serde(default, deserialize_with = "flag")]
    aborted: Option<bool>,
    #[serde(default, deserialize_with = "list")]
    permission_suggestions: Vec<Value>,
}

fn text<'de, D: Deserializer<'de>>(deserializer: D) -> Result<Option<String>, D::Error> {
    Ok(match Value::deserialize(deserializer)? {
        Value::String(text) => Some(text),
        _ => None,
    })
}

fn flag<'de, D: Deserializer<'de>>(deserializer: D) -> Result<Option<bool>, D::Error> {
    Ok(Value::deserialize(deserializer)?.as_bool())
}

fn list<'de, D: Deserializer<'de>>(deserializer: D) -> Result<Vec<Value>, D::Error> {
    Ok(match Value::deserialize(deserializer)? {
        Value::Array(items) => items,
        _ => Vec::new(),
    })
}

pub fn normalize(
    agent: AgentName,
    event: &str,
    payload: &Value,
) -> Result<HookFacts, NormalizeError> {
    let mut kind = event_kind(agent, event).ok_or(NormalizeError::UnsupportedEvent)?;
    if agent == AgentName::Claude
        && !payload["agent_id"].is_null()
        && !matches!(
            kind,
            // The person must hear when a helper waits for permission.
            HookKind::SubagentStart | HookKind::SubagentStop | HookKind::PermissionRequest
        )
    {
        return Err(NormalizeError::UnsupportedEvent);
    }
    let fields = Fields::deserialize(payload).unwrap_or_default();

    let gemini_permission = agent == AgentName::Gemini
        && kind == HookKind::Notification
        && fields.notification_type.as_deref() == Some("ToolPermission");
    if gemini_permission {
        kind = HookKind::PermissionRequest;
    }

    let mut facts = HookFacts::new(kind);
    facts.session_id = fields.session_id.as_deref().and_then(session_id);
    if agent == AgentName::Claude && event == "PostToolUse" && payload["tool_name"] == "Agent" {
        facts.subagent_name = Some(helper_name(payload).ok_or(NormalizeError::UnsupportedEvent)?);
        return Ok(facts);
    }
    if !facts.helper_event() {
        facts.transcript_path = fields.transcript_path.as_deref().and_then(path);
        facts.cwd = fields.cwd.as_deref().and_then(path);
    }

    match kind {
        HookKind::SessionStart => facts.reason = short(fields.source.as_deref()),
        HookKind::SessionEnd => facts.reason = short(fields.reason.as_deref()),
        HookKind::Prompt => facts.message = message(fields.prompt.as_deref()),
        HookKind::Stop => {
            if agent == AgentName::Claude {
                facts.running_subagents = running_helpers(payload).collect();
            }
            facts.message = message(
                fields
                    .last_assistant_message
                    .as_deref()
                    .or(fields.prompt_response.as_deref()),
            );
        }
        HookKind::StopFailure => {
            facts.reason = short(fields.error.as_deref());
            facts.message = message(
                fields
                    .last_assistant_message
                    .as_deref()
                    .or(fields.error_details.as_deref())
                    .or(fields.error.as_deref()),
            );
        }
        HookKind::Notification => {
            facts.message = message(fields.message.as_deref().or(fields.title.as_deref()));
            facts.notification_type = short(fields.notification_type.as_deref());
        }
        HookKind::ToolStart | HookKind::ToolEnd => {
            let failed = event == "PostToolUseFailure" || fields.is_error == Some(true);
            facts.tool = tool_info(&fields, failed);
        }
        HookKind::PermissionRequest => {
            facts.notification_type = short(fields.notification_type.as_deref());
            if gemini_permission {
                facts.message = message(fields.message.as_deref());
                facts.permission = Some(gemini_permission_info(&fields.details));
            } else {
                facts.message = message(description(&fields.tool_input).as_deref());
                facts.permission = Some(permission_info(&fields));
            }
            facts.decision_capable = is_decision_event(agent, event);
        }
        HookKind::SubagentStart | HookKind::SubagentStop => {
            let state = if kind == HookKind::SubagentStart {
                SubagentState::Running
            } else {
                SubagentState::Done
            };
            facts.subagent =
                fields
                    .agent_id
                    .as_deref()
                    .and_then(session_id)
                    .map(|id| SubagentInfo {
                        id,
                        agent_type: short(fields.agent_type.as_deref())
                            .unwrap_or_else(|| "agent".to_string()),
                        name: None,
                        state,
                    });
        }
        HookKind::Interrupt => {}
        HookKind::PermissionResolved => return Err(NormalizeError::UnsupportedEvent),
    }
    if fields.aborted == Some(true) && kind == HookKind::Stop {
        facts.reason = Some("aborted".to_string());
    }
    Ok(facts)
}

pub(super) fn helper_name(payload: &Value) -> Option<(String, String)> {
    Some((
        session_id(payload["tool_response"]["agentId"].as_str()?)?,
        short(payload["tool_input"]["description"].as_str())?,
    ))
}

pub(super) fn running_helpers(payload: &Value) -> impl Iterator<Item = SubagentInfo> + '_ {
    payload["background_tasks"]
        .as_array()
        .into_iter()
        .flatten()
        .filter(|t| t["type"] == "subagent" && t["status"] == "running")
        .filter_map(|t| {
            Some(SubagentInfo {
                id: session_id(t["id"].as_str()?)?,
                agent_type: short(t["agent_type"].as_str()).unwrap_or_else(|| "agent".into()),
                name: short(t["description"].as_str()),
                state: SubagentState::Running,
            })
        })
        .take(super::MAX_SUBAGENTS)
}

fn event_kind(agent: AgentName, event: &str) -> Option<HookKind> {
    let kind = match agent {
        AgentName::Gemini => match event {
            "SessionStart" => HookKind::SessionStart,
            "BeforeAgent" => HookKind::Prompt,
            "BeforeTool" => HookKind::ToolStart,
            "AfterTool" => HookKind::ToolEnd,
            "Notification" => HookKind::Notification,
            "AfterAgent" => HookKind::Stop,
            "SessionEnd" => HookKind::SessionEnd,
            _ => return None,
        },
        AgentName::Agy => match event {
            "SessionStart" => HookKind::SessionStart,
            "PreInvocation" => HookKind::Prompt,
            "PreToolUse" => HookKind::ToolStart,
            "PostToolUse" => HookKind::ToolEnd,
            "Stop" => HookKind::Stop,
            _ => return None,
        },
        _ => match event {
            "SessionStart" => HookKind::SessionStart,
            "UserPromptSubmit" => HookKind::Prompt,
            "PreToolUse" => HookKind::ToolStart,
            "PostToolUse" | "PostToolUseFailure" => HookKind::ToolEnd,
            "PermissionRequest" => HookKind::PermissionRequest,
            "Notification" => HookKind::Notification,
            "Stop" => HookKind::Stop,
            "StopFailure" => HookKind::StopFailure,
            "Interrupt" if matches!(agent, AgentName::Claude | AgentName::Codex) => {
                HookKind::Interrupt
            }
            "SubagentStart" => HookKind::SubagentStart,
            "SubagentStop" => HookKind::SubagentStop,
            "SessionEnd" => HookKind::SessionEnd,
            _ => return None,
        },
    };
    Some(kind)
}

fn session_id(value: &str) -> Option<String> {
    let valid = !value.is_empty()
        && value.len() <= MAX_SESSION_ID
        && value
            .bytes()
            .all(|byte| byte.is_ascii_alphanumeric() || b"._:-".contains(&byte));
    valid.then(|| value.to_string())
}

fn path(value: &str) -> Option<String> {
    if value.len() > MAX_PATH || value.chars().any(char::is_control) {
        return None;
    }
    let trimmed = value.trim();
    (!trimmed.is_empty()).then(|| trimmed.to_string())
}

fn message(value: Option<&str>) -> Option<String> {
    value.and_then(|text| clean_text(text, MAX_MESSAGE))
}

fn short(value: Option<&str>) -> Option<String> {
    value.and_then(|text| clean_text(text, MAX_NAME))
}

fn tool_info(fields: &Fields, failed: bool) -> Option<ToolInfo> {
    let name = short(fields.tool_name.as_deref())?;
    Some(ToolInfo {
        input_preview: preview(&fields.tool_input),
        id: fields.tool_use_id.as_deref().and_then(session_id),
        error: failed,
        name,
    })
}

fn permission_info(fields: &Fields) -> PermissionInfo {
    PermissionInfo {
        request_id: None,
        tool: short(fields.tool_name.as_deref()).unwrap_or_else(|| "tool".to_string()),
        input_preview: preview(&fields.tool_input),
        suggestions: fields
            .permission_suggestions
            .iter()
            .take(MAX_SUGGESTIONS)
            .map(|entry| Suggestion {
                label: suggestion_label(entry),
            })
            .collect(),
        outcome: None,
    }
}

fn gemini_permission_info(details: &Value) -> PermissionInfo {
    let field = |keys: &[&str]| {
        keys.iter()
            .find_map(|key| details.get(*key).and_then(Value::as_str))
            .map(str::to_string)
    };
    let tool = field(&["toolName", "toolDisplayName"])
        .or_else(|| {
            field(&["type"]).map(|kind| match kind.as_str() {
                "exec" => "shell".to_string(),
                "edit" => "edit".to_string(),
                "info" => "web".to_string(),
                _ => kind,
            })
        })
        .unwrap_or_else(|| "tool".to_string());
    let input = field(&["command", "filePath", "fileName", "prompt", "title"])
        .unwrap_or_else(|| compact(details));
    PermissionInfo {
        request_id: None,
        tool: clean_text(&tool, MAX_NAME).unwrap_or_else(|| "tool".to_string()),
        input_preview: clean_text(&input, MAX_PREVIEW).unwrap_or_default(),
        suggestions: Vec::new(),
        outcome: None,
    }
}

fn description(input: &Value) -> Option<String> {
    input.get("description")?.as_str().map(str::to_string)
}

const PREVIEW_KEYS: &[&str] = &[
    "command",
    "cmd",
    "file_path",
    "absolute_path",
    "notebook_path",
    "path",
    "url",
    "pattern",
    "query",
    "description",
    "prompt",
    "patch",
    "input",
];

fn preview(input: &Value) -> String {
    let raw = match input {
        Value::Object(map) => PREVIEW_KEYS
            .iter()
            .find_map(|key| map.get(*key).and_then(readable))
            .unwrap_or_else(|| compact(input)),
        Value::Null => String::new(),
        other => readable(other).unwrap_or_else(|| compact(other)),
    };
    clean_text(&raw, MAX_PREVIEW).unwrap_or_default()
}

fn readable(value: &Value) -> Option<String> {
    match value {
        Value::String(text) => Some(text.clone()),
        Value::Array(items) if !items.is_empty() => items
            .iter()
            .map(|item| item.as_str().map(str::to_string))
            .collect::<Option<Vec<_>>>()
            .map(|parts| parts.join(" ")),
        _ => None,
    }
}

fn compact(value: &Value) -> String {
    let raw = serde_json::to_string(value).unwrap_or_default();
    truncate_str(&raw, MAX_PREVIEW)
}

fn suggestion_label(entry: &Value) -> String {
    let scope = match entry.get("destination").and_then(Value::as_str) {
        Some("session") => " for this session",
        Some("localSettings") => " in local settings",
        Some("projectSettings") => " for this project",
        Some("userSettings") => " for all projects",
        _ => "",
    };
    let label = match entry.get("type").and_then(Value::as_str) {
        Some("addRules") => format!("Always allow {}{scope}", rule_summary(entry)),
        Some("setMode") => {
            let mode = entry.get("mode").and_then(Value::as_str).unwrap_or("new");
            format!("Switch to {mode} mode{scope}")
        }
        Some("addDirectories") => {
            let dirs = entry
                .get("directories")
                .and_then(Value::as_array)
                .map(|dirs| dirs.iter().filter_map(Value::as_str).collect::<Vec<_>>())
                .filter(|dirs| !dirs.is_empty())
                .map_or_else(|| "directory".to_string(), |dirs| dirs.join(", "));
            format!("Allow access to {dirs}{scope}")
        }
        _ => format!("Apply suggested permission update{scope}"),
    };
    clean_text(&label, MAX_LABEL).unwrap_or_else(|| "Apply suggested permission update".into())
}

fn rule_summary(entry: &Value) -> String {
    let rules = entry
        .get("rules")
        .and_then(Value::as_array)
        .map(Vec::as_slice)
        .unwrap_or_default();
    let Some(first) = rules.first() else {
        return "this tool".to_string();
    };
    let tool = first
        .get("toolName")
        .and_then(Value::as_str)
        .unwrap_or("tool");
    let mut summary = match first.get("ruleContent").and_then(Value::as_str) {
        Some(content) if !content.is_empty() => format!("{tool}({content})"),
        _ => tool.to_string(),
    };
    if rules.len() > 1 {
        summary.push_str(&format!(" +{} more", rules.len() - 1));
    }
    summary
}

#[cfg(test)]
#[path = "tests/adapt.rs"]
mod tests;
