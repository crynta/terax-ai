use std::io::Write;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};

use serde::Serialize;
use serde_json::{json, Value};

use super::agent_json;

/// How an agent's config describes a hook, and which shell runs it on Windows.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum Style {
    Claude,
    Codex,
    Gemini,
    Antigravity,
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum Dialect {
    Posix,
    Cmd,
    PowerShell,
}

struct EventSpec {
    event: &'static str,
    /// Seconds; Gemini's millisecond field is derived from it.
    timeout: Option<u32>,
    /// Observe-only events that never need to delay the agent.
    background: bool,
    /// Installed when true; a Terax group for an unwanted event is removed.
    wanted: bool,
}

const fn event(event: &'static str) -> EventSpec {
    EventSpec {
        event,
        timeout: None,
        background: false,
        wanted: true,
    }
}

const fn background(event: &'static str) -> EventSpec {
    EventSpec {
        event,
        timeout: None,
        background: true,
        wanted: true,
    }
}

const fn timed(event: &'static str, timeout: u32) -> EventSpec {
    EventSpec {
        event,
        timeout: Some(timeout),
        background: false,
        wanted: true,
    }
}

impl EventSpec {
    /// Supported by the adapters but not installed until something consumes it.
    const fn off(mut self) -> Self {
        self.wanted = false;
        self
    }
}

struct AgentSpec {
    agent: &'static str,
    dir: &'static str,
    file: &'static str,
    style: Style,
    events: &'static [EventSpec],
}

/// Longer than the longest decision wait the CLI accepts plus its socket
/// slack, so Terax always answers before the agent gives up on the hook.
const DECISION_HOOK_TIMEOUT: u32 = terax_control_protocol::hook::MAX_DECISION_SECS + 60;

const AGENTS: &[AgentSpec] = &[
    AgentSpec {
        agent: "claude",
        dir: ".claude",
        file: "settings.json",
        style: Style::Claude,
        events: &[
            event("SessionStart"),
            event("UserPromptSubmit"),
            background("PreToolUse").off(),
            timed("PermissionRequest", DECISION_HOOK_TIMEOUT),
            background("PostToolUse").off(),
            background("PostToolUseFailure").off(),
            event("Notification"),
            event("Stop"),
            event("StopFailure").off(),
            event("SubagentStart"),
            event("SubagentStop"),
            timed("SessionEnd", 5),
        ],
    },
    AgentSpec {
        agent: "codex",
        dir: ".codex",
        file: "hooks.json",
        style: Style::Codex,
        events: &[
            event("SessionStart"),
            event("UserPromptSubmit"),
            background("PreToolUse").off(),
            timed("PermissionRequest", DECISION_HOOK_TIMEOUT),
            background("PostToolUse").off(),
            event("Stop"),
        ],
    },
    AgentSpec {
        agent: "gemini",
        dir: ".gemini",
        file: "settings.json",
        style: Style::Gemini,
        events: &[
            event("SessionStart"),
            event("BeforeAgent"),
            event("BeforeTool").off(),
            event("AfterTool").off(),
            event("Notification"),
            event("AfterAgent"),
            event("SessionEnd"),
        ],
    },
    AgentSpec {
        agent: "agy",
        dir: ".gemini/config",
        file: "hooks.json",
        style: Style::Antigravity,
        events: &[
            event("SessionStart"),
            event("PreInvocation"),
            background("PreToolUse").off(),
            background("PostToolUse").off(),
            event("Stop"),
        ],
    },
];

const PI_EXTENSION_DIR: &str = ".pi/agent/extensions";
const PI_EXTENSION_FILE: &str = "terax-notifications.ts";
const PI_EXTENSION_FAMILY: &str = "terax-pi-notifications-v";
struct PiHook {
    pi_event: &'static str,
    hook: &'static str,
    /// JavaScript object literal of payload fields, from the Pi event `e`.
    fields: &'static str,
    wanted: bool,
}

const PI_HOOKS: &[PiHook] = &[
    PiHook {
        pi_event: "session_start",
        hook: "SessionStart",
        fields: "{ source: e.reason }",
        wanted: true,
    },
    PiHook {
        pi_event: "before_agent_start",
        hook: "UserPromptSubmit",
        fields: "{ prompt: e.prompt }",
        wanted: true,
    },
    PiHook {
        pi_event: "tool_execution_start",
        hook: "PreToolUse",
        fields: "{ tool_name: e.toolName, tool_use_id: e.toolCallId, tool_input: e.args }",
        wanted: false,
    },
    PiHook {
        pi_event: "tool_execution_end",
        hook: "PostToolUse",
        fields: "{ tool_name: e.toolName, tool_use_id: e.toolCallId, is_error: e.isError }",
        wanted: false,
    },
    PiHook {
        pi_event: "agent_settled",
        hook: "Stop",
        fields: "{ aborted: e.aborted, last_assistant_message: takeMessage() }",
        wanted: true,
    },
    PiHook {
        pi_event: "session_shutdown",
        hook: "SessionEnd",
        fields: "{ reason: e.reason }",
        wanted: true,
    },
];

const PI_HEAD: &str = r#"// terax-pi-notifications-v2
import { spawn } from "node:child_process";
import type { ExtensionAPI } from "@earendil-works/pi-coding-agent";

export default function (pi: ExtensionAPI) {
  const cli = process.env.TERAX_CLI;
  if (!cli || !process.env.TERAX_PANE_ID) return;

  const attempt = <T>(read: () => T): T | undefined => {
    try {
      return read();
    } catch {
      return undefined;
    }
  };

  const send = (event: string, ctx: any, extra: Record<string, unknown> = {}) => {
    attempt(() => {
      const child = spawn(cli, ["hook", "pi", event], {
        stdio: ["pipe", "ignore", "ignore"],
        windowsHide: true,
      });
      child.on("error", () => {});
      child.stdin.on("error", () => {});
      child.stdin.end(
        JSON.stringify({
          session_id: attempt(() => ctx.sessionManager.getSessionId()),
          transcript_path: attempt(() => ctx.sessionManager.getSessionFile()),
          cwd: ctx.cwd,
          ...extra,
        }),
      );
    });
  };

  let lastMessage: string | undefined;
  const takeMessage = () => {
    const text = lastMessage;
    lastMessage = undefined;
    return text;
  };

  pi.on("message_end", (e: any) => {
    const message = e.message;
    if (message?.role !== "assistant") return;
    const text = attempt(() =>
      (Array.isArray(message.content) ? message.content : [])
        .filter((part: any) => part?.type === "text")
        .map((part: any) => part.text)
        .join(""),
    );
    if (text) lastMessage = text;
  });

"#;

/// The Pi extension: one handler per wanted entry of `PI_HOOKS`.
fn pi_extension() -> String {
    let mut out = String::from(PI_HEAD);
    for hook in PI_HOOKS.iter().filter(|hook| hook.wanted) {
        out.push_str(&format!(
            "  pi.on(\"{}\", (e: any, ctx: any) => send(\"{}\", ctx, {}));\n",
            hook.pi_event, hook.hook, hook.fields
        ));
    }
    out.push_str("}\n");
    out
}

mod owned;
mod status;
pub mod status_line;
mod voice;
pub(crate) use voice::{claude_voice, ClaudeVoice};

fn find(agent: &str) -> Result<&'static AgentSpec, String> {
    AGENTS
        .iter()
        .find(|s| s.agent == agent)
        .ok_or_else(|| format!("unknown agent {agent}"))
}

fn shell_for(style: Style, windows: bool) -> Dialect {
    match (style, windows) {
        (_, false) => Dialect::Posix,
        (Style::Claude, true) => Dialect::PowerShell,
        (Style::Codex | Style::Gemini | Style::Antigravity, true) => Dialect::Cmd,
    }
}

/// Runs the CLI Terax exposes through `TERAX_CLI`, and prints an empty JSON
/// object where there is none (outside Terax, or a stale path) because some
/// agents reject an empty stdout. No user data is interpolated.
fn hook_command(dialect: Dialect, agent: &str, event: &str) -> String {
    match dialect {
        Dialect::Posix => {
            format!(r#"[ -n "$TERAX_CLI" ] && "$TERAX_CLI" hook {agent} {event} || printf '{{}}'"#)
        }
        Dialect::Cmd => {
            format!(r#"if defined TERAX_CLI ("%TERAX_CLI%" hook {agent} {event}) else (echo {{}})"#)
        }
        Dialect::PowerShell => format!(
            r#"if ($env:TERAX_CLI) {{ & $env:TERAX_CLI hook {agent} {event} }} else {{ '{{}}' }}"#
        ),
    }
}

fn hook_group(spec: &AgentSpec, event: &EventSpec, windows: bool) -> Value {
    let command = hook_command(shell_for(spec.style, windows), spec.agent, event.event);
    let mut hook = json!({ "type": "command", "command": command });
    match spec.style {
        Style::Claude => {
            if windows {
                hook["shell"] = json!("powershell");
            }
            if let Some(timeout) = event.timeout {
                hook["timeout"] = json!(timeout);
            }
            if event.background {
                hook["async"] = json!(true);
            }
        }
        Style::Codex => {
            if windows {
                hook["commandWindows"] = hook["command"].clone();
            }
            if let Some(timeout) = event.timeout {
                hook["timeout"] = json!(timeout);
            }
            // Codex starts each hook through the login shell, which is too
            // slow to sit in front of every tool call.
            if event.background {
                hook["async"] = json!(true);
            }
        }
        Style::Gemini => {
            hook["name"] = json!("terax");
            if let Some(timeout) = event.timeout {
                hook["timeout"] = json!(u64::from(timeout) * 1000);
            }
        }
        Style::Antigravity => {
            if let Some(timeout) = event.timeout {
                hook["timeout"] = json!(timeout);
            }
        }
    }
    if spec.style == Style::Antigravity {
        // Non-tool events take a flat handler; tool events require a matcher group.
        return if matches!(event.event, "PreToolUse" | "PostToolUse") {
            json!({ "matcher": "*", "hooks": [hook] })
        } else {
            hook
        };
    }
    let mut group = json!({ "hooks": [hook] });
    if spec.style == Style::Gemini {
        group["matcher"] = json!("*");
    }
    group
}

#[cfg(test)]
fn group_is_ours(group: &Value) -> bool {
    AGENTS.iter().any(|spec| {
        spec.events
            .iter()
            .any(|event| owned::group(spec, event, group))
    })
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum Action {
    Install,
    Uninstall,
}

impl Action {
    fn parse(value: &str) -> Result<Self, String> {
        match value {
            "install" => Ok(Self::Install),
            "uninstall" => Ok(Self::Uninstall),
            other => Err(format!("unknown action {other}")),
        }
    }

    fn as_str(self) -> &'static str {
        match self {
            Self::Install => "install",
            Self::Uninstall => "uninstall",
        }
    }
}

fn blank(contents: Option<&str>) -> bool {
    contents.is_none_or(|text| text.trim().is_empty())
}

/// The config text after the action; `None` when the file would not exist.
fn json_after(
    spec: &AgentSpec,
    existing: Option<&str>,
    action: Action,
    windows: bool,
    path: &Path,
) -> Result<Option<String>, String> {
    if let Some(text) = existing.filter(|text| !text.trim().is_empty()) {
        agent_json::validate(text).map_err(|error| {
            format!(
                "{} is not valid JSON ({error}); refusing to edit",
                path.display()
            )
        })?;
    }
    let mut text = existing.filter(|_| !blank(existing)).map(str::to_string);
    let root_key = if spec.style == Style::Antigravity {
        "terax"
    } else {
        "hooks"
    };
    match action {
        Action::Install => {
            let created = text.is_none();
            let mut current = text.take().unwrap_or_else(|| "{}".to_string());
            for event in spec.events {
                let edited = if event.wanted {
                    let group = hook_group(spec, event, windows);
                    agent_json::upsert(&current, &[root_key, event.event], &group, &|g| {
                        owned::group(spec, event, g)
                    })
                } else {
                    agent_json::remove_matching(&current, &[root_key, event.event], &|g| {
                        owned::group(spec, event, g)
                    })
                };
                current = edited.map_err(|error| format!("{}: {error}", path.display()))?;
            }
            if created {
                current.push('\n');
            }
            Ok(Some(current))
        }
        Action::Uninstall => {
            let Some(mut current) = text else {
                return Ok(existing.map(str::to_string));
            };
            for event in spec.events {
                current = agent_json::remove_matching(&current, &[root_key, event.event], &|g| {
                    owned::group(spec, event, g)
                })
                .map_err(|error| format!("{}: {error}", path.display()))?;
            }
            Ok(Some(current))
        }
    }
}

fn pi_after(existing: Option<&str>, action: Action, path: &Path) -> Result<Option<String>, String> {
    let foreign =
        existing.is_some_and(|text| !text.trim().is_empty() && !text.contains(PI_EXTENSION_FAMILY));
    match action {
        Action::Install if foreign => Err(format!(
            "{} is not managed by Terax; refusing to overwrite",
            path.display()
        )),
        Action::Install => Ok(Some(pi_extension())),
        Action::Uninstall if foreign => Ok(existing.map(str::to_string)),
        Action::Uninstall => Ok(None),
    }
}

#[derive(Serialize, Debug, PartialEq, specta::Type)]
#[serde(rename_all = "camelCase")]
pub struct HooksPlan {
    pub agent: String,
    pub action: String,
    pub path: String,
    /// File contents now; `None` when the file does not exist.
    pub before: Option<String>,
    /// File contents after applying; `None` when the file would be removed.
    pub after: Option<String>,
    pub changed: bool,
}

fn home_path(dir: &str, file: &str) -> Result<PathBuf, String> {
    Ok(dirs::home_dir()
        .ok_or_else(|| "could not resolve home dir".to_string())?
        .join(dir)
        .join(file))
}

pub mod setup;

fn override_dir(agent: &str) -> Result<Option<PathBuf>, String> {
    let key = match agent {
        "claude" => "CLAUDE_CONFIG_DIR",
        "codex" => "CODEX_HOME",
        _ => return Ok(None),
    };
    let path = std::env::var_os(key)
        .filter(|v| !v.is_empty())
        .map(PathBuf::from);
    if path.as_ref().is_some_and(|p| !p.is_absolute()) {
        return Err(format!("Use an absolute path for {key}"));
    }
    Ok(path)
}

pub(super) fn config_path(agent: &str) -> Result<PathBuf, String> {
    if agent == "pi" {
        return home_path(PI_EXTENSION_DIR, PI_EXTENSION_FILE);
    }
    let spec = find(agent)?;
    if let Some(dir) = override_dir(agent)? {
        return Ok(dir.join(spec.file));
    }
    home_path(spec.dir, spec.file)
}

fn read_existing(path: &Path) -> Result<Option<String>, String> {
    match std::fs::read_to_string(path) {
        Ok(text) => Ok(Some(text)),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(None),
        Err(e) => Err(format!("read {}: {e}", path.display())),
    }
}

fn plan_at(
    agent: &str,
    action: Action,
    path: &Path,
    existing: Option<String>,
    windows: bool,
) -> Result<HooksPlan, String> {
    let after = if agent == "pi" {
        pi_after(existing.as_deref(), action, path)?
    } else {
        json_after(find(agent)?, existing.as_deref(), action, windows, path)?
    };
    let changed = after != existing;
    Ok(HooksPlan {
        agent: agent.to_string(),
        action: action.as_str().to_string(),
        path: path.display().to_string(),
        before: existing,
        after,
        changed,
    })
}

fn plan(agent: &str, action: Action) -> Result<HooksPlan, String> {
    let path = config_path(agent)?;
    let existing = read_existing(&path)?;
    plan_at(agent, action, &path, existing, cfg!(windows))
}

/// Writes through a symlink instead of replacing it (dotfile managers link
/// these files), and keeps the permissions the user chose.
fn write_target(path: &Path) -> Result<PathBuf, String> {
    match std::fs::symlink_metadata(path) {
        Ok(metadata) if metadata.file_type().is_symlink() => {
            std::fs::canonicalize(path).map_err(|e| format!("resolve {}: {e}", path.display()))
        }
        Ok(_) => Ok(path.to_path_buf()),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(path.to_path_buf()),
        Err(e) => Err(format!("inspect {}: {e}", path.display())),
    }
}

fn write_atomic(path: &Path, contents: &str) -> Result<(), String> {
    write_checked(path, contents, || Ok(()))
}

fn write_checked(
    path: &Path,
    contents: &str,
    check: impl FnOnce() -> Result<(), String>,
) -> Result<(), String> {
    let target = write_target(path)?;
    let dir = target
        .parent()
        .ok_or_else(|| format!("{} has no parent directory", target.display()))?;
    std::fs::create_dir_all(dir).map_err(|e| format!("create {}: {e}", dir.display()))?;
    let name = target
        .file_name()
        .map(|name| name.to_string_lossy().into_owned())
        .unwrap_or_default();
    let (mut file, tmp) = create_temp(dir, &name)?;
    let written = file
        .write_all(contents.as_bytes())
        .and_then(|()| file.sync_all());
    drop(file);
    if let Err(e) = written {
        let _ = std::fs::remove_file(&tmp);
        return Err(format!("write {}: {e}", tmp.display()));
    }
    // Widening to the target's mode is safe: the contents were private until now.
    if let Ok(metadata) = std::fs::metadata(&target) {
        std::fs::set_permissions(&tmp, metadata.permissions()).map_err(|e| {
            let _ = std::fs::remove_file(&tmp);
            format!("preserve permissions on {}: {e}", target.display())
        })?;
    }
    check().inspect_err(|_| {
        let _ = std::fs::remove_file(&tmp);
    })?;
    std::fs::rename(&tmp, &target).map_err(|e| {
        let _ = std::fs::remove_file(&tmp);
        format!("rename into {}: {e}", target.display())
    })
}

/// A fresh, private (0600 on Unix) sibling of the target, never shared with a
/// concurrent write.
fn create_temp(dir: &Path, name: &str) -> Result<(std::fs::File, PathBuf), String> {
    static NEXT: AtomicU64 = AtomicU64::new(0);
    let tmp = dir.join(format!(
        ".{name}.terax-tmp-{}-{}",
        std::process::id(),
        NEXT.fetch_add(1, Ordering::Relaxed)
    ));
    let mut options = std::fs::OpenOptions::new();
    options.write(true).create_new(true);
    #[cfg(unix)]
    std::os::unix::fs::OpenOptionsExt::mode(&mut options, 0o600);
    let file = options
        .open(&tmp)
        .map_err(|e| format!("create {}: {e}", tmp.display()))?;
    Ok((file, tmp))
}

fn apply_plan(plan: &HooksPlan) -> Result<(), String> {
    let path = PathBuf::from(&plan.path);
    if read_existing(&path)? != plan.before {
        return Err(format!(
            "{} changed since the preview; review the new diff first",
            path.display()
        ));
    }
    if !plan.changed {
        return Ok(());
    }
    match &plan.after {
        Some(contents) => write_atomic(&path, contents),
        None => {
            let target = write_target(&path)?;
            std::fs::remove_file(&target).map_err(|e| format!("remove {}: {e}", target.display()))
        }
    }
}

fn run_action(agent: &str, action: Action) -> Result<(), String> {
    if matches!(agent, "claude" | "codex") {
        return Err("Review alerts and coordination together using agent setup.".into());
    }
    apply_plan(&plan(agent, action)?)
}

#[tauri::command]
#[specta::specta]
pub async fn agent_enable_hooks(agent: String) -> Result<(), String> {
    super::fs::blocking(move || run_action(&agent, Action::Install)).await
}

#[tauri::command]
#[specta::specta]
pub async fn agent_disable_hooks(agent: String) -> Result<(), String> {
    super::fs::blocking(move || run_action(&agent, Action::Uninstall)).await
}

/// What installing or removing would change, for a diff preview.
#[tauri::command]
#[specta::specta]
pub async fn agent_hooks_plan(agent: String, action: String) -> Result<HooksPlan, String> {
    if matches!(agent.as_str(), "claude" | "codex") {
        return Err("Review alerts and coordination together using agent setup.".into());
    }
    let action = Action::parse(&action)?;
    super::fs::blocking(move || plan(&agent, action)).await
}

/// Applies a previewed plan; refused when the file changed after the preview.
#[tauri::command]
#[specta::specta]
pub async fn agent_hooks_apply(
    agent: String,
    action: String,
    before: Option<String>,
) -> Result<(), String> {
    if matches!(agent.as_str(), "claude" | "codex") {
        return Err("Review alerts and coordination together using agent setup.".into());
    }
    let action = Action::parse(&action)?;
    super::fs::blocking(move || {
        let current = plan(&agent, action)?;
        if current.before != before {
            return Err(format!(
                "{} changed since the preview; review the new diff first",
                current.path
            ));
        }
        apply_plan(&current)
    })
    .await
}

#[tauri::command]
#[specta::specta]
pub async fn agent_hooks_status(app: tauri::AppHandle, agent: String) -> bool {
    tauri::async_runtime::spawn_blocking(move || {
        if matches!(agent.as_str(), "claude" | "codex") {
            setup::installed(&app, &agent)
        } else {
            hooks_status(&agent)
        }
    })
    .await
    .unwrap_or(false)
}

/// True when every hook Terax installs is present and current.
fn hooks_status(agent: &str) -> bool {
    plan(agent, Action::Install).is_ok_and(|plan| !plan.changed)
}

// The raw OSC 777 bytes older hooks emitted. Kept so an old Windows hook
// config still pointing at `__terax_notify` keeps working until it is migrated.
#[cfg(any(windows, test))]
fn conout_marker(agent: &str, event: &str) -> String {
    format!("\x1b]777;notify;Terax;{agent};{event}\x07")
}

#[cfg(windows)]
pub fn emit_conout_marker(agent: &str, event: &str) {
    use std::io::Write;
    use windows_sys::Win32::System::Console::{AttachConsole, ATTACH_PARENT_PROCESS};

    if std::env::var_os("TERAX_TERMINAL").is_none() {
        return;
    }
    unsafe {
        AttachConsole(ATTACH_PARENT_PROCESS);
    }
    if let Ok(mut f) = std::fs::OpenOptions::new()
        .read(true)
        .write(true)
        .open("CONOUT$")
    {
        let _ = f.write_all(conout_marker(agent, event).as_bytes());
    }
}

#[cfg(test)]
#[path = "tests/agent.rs"]
mod tests;
