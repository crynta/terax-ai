mod files;
mod redact;
mod schemas;
pub mod security;

pub use files::{QueuedEdit, apply_plan};
use futures_util::future::BoxFuture;
pub use redact::sensitive as redact_sensitive;
use serde_json::{Value, json};
use std::{collections::HashMap, sync::Arc};
use tokio::sync::{Mutex, watch};

pub type Cancellation = watch::Receiver<bool>;

#[derive(Default)]
pub struct ToolState {
    inner: Mutex<State>,
}

#[derive(Default)]
struct State {
    reads: HashMap<String, Option<[u8; 32]>>,
    plan: Vec<QueuedEdit>,
    next_edit: u64,
}

impl ToolState {
    pub async fn pending_plan(&self) -> Vec<QueuedEdit> {
        self.inner.lock().await.plan.clone()
    }
}

#[derive(Clone)]
pub struct ToolContext {
    pub session_id: String,
    pub cwd: Option<String>,
    pub workspace_root: Option<String>,
    pub plan_mode: bool,
    pub read_only: bool,
    pub state: Arc<ToolState>,
}

pub enum HostRequest {
    Canonicalize {
        path: String,
    },
    ReadFile {
        path: String,
    },
    WriteFile {
        path: String,
        content: String,
        expected: Option<String>,
        new_file: bool,
    },
    CreateDirectory {
        path: String,
    },
    ListDirectory {
        path: String,
    },
    Grep {
        root: String,
        pattern: String,
        glob: Option<Vec<String>>,
        case_insensitive: Option<bool>,
        max_results: usize,
    },
    Glob {
        root: String,
        pattern: String,
        max_results: usize,
    },
    ShellRun {
        command: String,
        timeout_secs: Option<u64>,
    },
    BackgroundSpawn {
        command: String,
        cwd: Option<String>,
    },
    BackgroundLogs {
        handle: u32,
        since_offset: Option<u64>,
    },
    BackgroundList,
    BackgroundKill {
        handle: u32,
    },
    TerminalOutput,
    Preview {
        url: String,
    },
    AgentSpawn {
        prompt: String,
    },
    AgentSend {
        instruction: String,
    },
    AgentOutput,
    Subagent {
        kind: String,
        prompt: String,
        description: Option<String>,
    },
    Todos {
        todos: Vec<Value>,
    },
}

pub trait ToolHost: Send + Sync {
    fn scope_id(&self) -> String;
    fn call<'a>(
        &'a self,
        ctx: &'a ToolContext,
        request: HostRequest,
        cancel: Cancellation,
    ) -> BoxFuture<'a, Result<Value, String>>;
}

pub fn schemas(ctx: &ToolContext) -> Vec<Value> {
    schemas::definitions(ctx.read_only)
        .into_iter()
        .filter(|tool| !ctx.plan_mode || !plan_blocked(tool["name"].as_str().unwrap_or_default()))
        .collect()
}

fn plan_blocked(name: &str) -> bool {
    matches!(
        name,
        "bash_run" | "bash_background" | "bash_kill" | "spawn_coding_agent" | "send_to_agent"
    )
}

pub fn requires_approval(name: &str) -> bool {
    matches!(
        name,
        "write_file"
            | "edit"
            | "multi_edit"
            | "create_directory"
            | "bash_run"
            | "bash_background"
            | "spawn_coding_agent"
            | "send_to_agent"
    )
}

fn subagent_allowed(name: &str) -> bool {
    matches!(name, "read_file" | "list_directory" | "grep" | "glob")
}

pub async fn execute(
    host: &dyn ToolHost,
    ctx: &ToolContext,
    name: &str,
    input: Value,
    approved: bool,
    mut cancel: Cancellation,
) -> Value {
    if *cancel.borrow() {
        return json!({"error": "turn cancelled"});
    }
    if ctx.read_only && !subagent_allowed(name) {
        return json!({"error": "tool unavailable in read-only mode"});
    }
    if ctx.plan_mode && plan_blocked(name) {
        return json!({"error":"tool unavailable in plan mode"});
    }
    if requires_approval(name) && !approved {
        return json!({"error": "tool requires user approval"});
    }
    let result = if subagent_allowed(name)
        || matches!(
            name,
            "bash_logs" | "bash_list" | "get_terminal_output" | "read_agent_output"
        ) {
        let host_cancel = cancel.clone();
        tokio::select! {
            biased;
            _ = cancel.wait_for(|value| *value) => Err("turn cancelled".into()),
            result = execute_inner(host, ctx, name, input, host_cancel) => result,
        }
    } else {
        execute_inner(host, ctx, name, input, cancel).await
    };
    result.unwrap_or_else(|error| json!({"error": error}))
}

fn string(input: &Value, key: &str) -> Result<String, String> {
    input[key]
        .as_str()
        .map(str::to_owned)
        .ok_or_else(|| format!("{key} must be a string"))
}

fn optional_string(input: &Value, key: &str) -> Result<Option<String>, String> {
    input.get(key).map(|_| string(input, key)).transpose()
}

fn integer(input: &Value, key: &str, min: u64, max: u64) -> Result<Option<u64>, String> {
    input
        .get(key)
        .map(|v| {
            v.as_u64()
                .filter(|n| (min..=max).contains(n))
                .ok_or_else(|| format!("{key} must be an integer in {min}..={max}"))
        })
        .transpose()
}

fn nonempty(input: &Value, key: &str) -> Result<String, String> {
    let value = string(input, key)?;
    if value.is_empty() {
        return Err(format!("{key} cannot be empty"));
    }
    Ok(value)
}

async fn execute_inner(
    host: &dyn ToolHost,
    ctx: &ToolContext,
    name: &str,
    input: Value,
    cancel: Cancellation,
) -> Result<Value, String> {
    if !input.is_object() {
        return Err("tool input must be an object".into());
    }
    let request = match name {
        "read_file" | "list_directory" | "grep" | "glob" | "write_file" | "create_directory"
        | "edit" | "multi_edit" => return files::execute(host, ctx, name, input, cancel).await,
        "suggest_command" => {
            let command = string(&input, "command")?;
            security::check_shell_command(&command)?;
            let mut result = json!({"command": command});
            if let Some(explanation) = optional_string(&input, "explanation")? {
                result["explanation"] = json!(explanation);
            }
            return Ok(result);
        }
        "bash_run" => {
            let command = string(&input, "command")?;
            security::check_shell_command(&command)?;
            if ctx.session_id.is_empty() {
                return Err("no active chat session".into());
            }
            HostRequest::ShellRun {
                command,
                timeout_secs: integer(&input, "timeout_secs", 1, 300)?,
            }
        }
        "bash_background" => {
            let command = string(&input, "command")?;
            security::check_shell_command(&command)?;
            let cwd = if input["cwd"].is_null() {
                ctx.cwd.clone()
            } else {
                Some(string(&input, "cwd")?)
            };
            HostRequest::BackgroundSpawn { command, cwd }
        }
        "bash_logs" | "bash_kill" => {
            let handle =
                integer(&input, "handle", 0, u32::MAX.into())?.ok_or("missing handle")? as u32;
            if name == "bash_logs" {
                HostRequest::BackgroundLogs {
                    handle,
                    since_offset: integer(&input, "since_offset", 0, u64::MAX)?,
                }
            } else {
                HostRequest::BackgroundKill { handle }
            }
        }
        "bash_list" => HostRequest::BackgroundList,
        "get_terminal_output" => {
            let lines = integer(&input, "lines", 1, 2000)?.unwrap_or(80) as usize;
            let terminal = host.call(ctx, HostRequest::TerminalOutput, cancel).await?;
            if terminal["private"].as_bool() == Some(true) {
                return Err("active terminal is in Privacy mode; its buffer is withheld. Ask the user to switch to a regular tab if they want you to see it.".into());
            }
            let Some(buffer) = terminal["output"]
                .as_str()
                .filter(|buffer| !buffer.is_empty())
            else {
                return Ok(json!({"output":"","note":"no active terminal"}));
            };
            let redacted = redact::sensitive(buffer);
            let (tail, count) = tail_lines(&redacted, lines);
            let output = cap_tail(tail);
            return Ok(json!({"output":output,"lines_returned":count}));
        }
        "open_preview" => {
            let url = string(&input, "url")?;
            if let Err(error) = check_preview(&url) {
                return Ok(json!({"error": error, "url": url}));
            }
            HostRequest::Preview { url }
        }
        "spawn_coding_agent" => HostRequest::AgentSpawn {
            prompt: nonempty(&input, "prompt")?,
        },
        "send_to_agent" => {
            static LINE_BREAK: std::sync::OnceLock<regex::Regex> = std::sync::OnceLock::new();
            let instruction = nonempty(&input, "instruction")?;
            let line_break = LINE_BREAK.get_or_init(|| regex::Regex::new(r"\s*\r?\n\s*").unwrap());
            let flattened = line_break.replace_all(&instruction, " ");
            let instruction = flattened.trim();
            if instruction.is_empty() {
                return Err("empty instruction".into());
            }
            if instruction.chars().any(|c| c < ' ' || c == '\u{7f}') {
                return Err("instruction contains control characters".into());
            }
            HostRequest::AgentSend {
                instruction: instruction.to_owned(),
            }
        }
        "read_agent_output" => {
            let lines = integer(&input, "lines", 1, 400)?.unwrap_or(120) as usize;
            let mut agent = host.call(ctx, HostRequest::AgentOutput, cancel).await?;
            if agent["active"].as_bool() == Some(true) {
                let raw = if agent["private"].as_bool() == Some(true) {
                    ""
                } else {
                    agent["output"].as_str().unwrap_or_default()
                };
                let redacted = redact::sensitive(raw);
                agent["output"] = json!(cap_tail(tail_lines(&redacted, lines).0));
                agent
                    .as_object_mut()
                    .expect("active agent object")
                    .remove("private");
            }
            return Ok(agent);
        }
        "run_subagent" => {
            let kind = string(&input, "type")?;
            if !matches!(
                kind.as_str(),
                "explore" | "code-review" | "security" | "general"
            ) {
                return Err("invalid subagent type".into());
            }
            HostRequest::Subagent {
                kind,
                prompt: string(&input, "prompt")?,
                description: optional_string(&input, "description")?,
            }
        }
        "todo_write" => {
            let (todos, progress) = todos(&input, &ctx.session_id)?;
            let count = todos.len();
            host.call(ctx, HostRequest::Todos { todos }, cancel).await?;
            return Ok(json!({"ok":true,"count":count,"inProgress":progress}));
        }
        _ => return Err(format!("unknown tool {name}")),
    };
    if let HostRequest::Subagent { kind, .. } = &request {
        let kind = kind.clone();
        return Ok(host
            .call(ctx, request, cancel)
            .await
            .unwrap_or_else(|error| json!({"error":error,"type":kind})));
    }
    host.call(ctx, request, cancel).await
}

fn cap_tail(text: &str) -> String {
    let mut units = 0;
    for (start, ch) in text.char_indices().rev() {
        units += ch.len_utf16();
        if units > 24_000 {
            return format!("…[truncated]…\n{}", &text[start + ch.len_utf8()..]);
        }
    }
    text.to_owned()
}

fn tail_lines(text: &str, n: usize) -> (&str, usize) {
    let mut separators = text.rmatch_indices('\n');
    if let Some((offset, _)) = separators.nth(n - 1) {
        (&text[offset + 1..], n)
    } else {
        (text, 1 + text.bytes().filter(|byte| *byte == b'\n').count())
    }
}

fn todos(input: &Value, session_id: &str) -> Result<(Vec<Value>, Option<String>), String> {
    if session_id.is_empty() {
        return Err("no active session; cannot persist todos".into());
    }
    let mut result = Vec::new();
    let mut in_progress = Vec::new();
    for todo in input["todos"].as_array().ok_or("todos must be an array")? {
        let title = string(todo, "title")?;
        if title.trim().is_empty() {
            return Err("todo title cannot be empty".into());
        }
        let status = string(todo, "status")?;
        match status.as_str() {
            "in_progress" => in_progress.push(title.clone()),
            "pending" | "completed" => {}
            _ => return Err("invalid todo status".into()),
        }
        let id = match optional_string(todo, "id")? {
            Some(id) => id,
            None => new_todo_id()?,
        };
        let mut out = json!({"id": id, "title": title, "status": status});
        if let Some(description) = optional_string(todo, "description")? {
            out["description"] = json!(description);
        }
        result.push(out);
    }
    if in_progress.len() > 1 {
        return Err(format!(
            "only one todo may be in_progress at a time (got {})",
            in_progress.len()
        ));
    }
    Ok((result, in_progress.pop()))
}

fn check_preview(raw: &str) -> Result<(), String> {
    let url = url::Url::parse(raw).map_err(|_| "invalid URL")?;
    if !matches!(url.scheme(), "http" | "https") {
        return Err("only http/https URLs are allowed".into());
    }
    let host = url.host_str().unwrap_or_default().trim_end_matches('.');
    let allowed = match url.host() {
        Some(url::Host::Ipv4(ip)) => ip.is_loopback() || ip.is_unspecified(),
        Some(url::Host::Ipv6(ip)) => ip.is_loopback(),
        Some(url::Host::Domain(_)) => {
            (host == "localhost" || host.ends_with(".localhost"))
                && !matches!(
                    host,
                    "asset.localhost" | "tauri.localhost" | "ipc.localhost" | "terax-pty.localhost"
                )
        }
        None => false,
    };
    if !allowed || !url.username().is_empty() || url.password().is_some() {
        return Err("open_preview is restricted to localhost URLs. Ask the user to paste the external URL into the preview address bar instead.".into());
    }
    Ok(())
}

#[cfg(test)]
#[path = "tests/mod.rs"]
mod tests;

fn new_todo_id() -> Result<String, String> {
    let mut bytes = [0; 16];
    getrandom::fill(&mut bytes).map_err(|e| e.to_string())?;
    Ok(format!("t-{:032x}", u128::from_le_bytes(bytes)))
}
