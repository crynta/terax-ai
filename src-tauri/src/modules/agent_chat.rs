use serde::Serialize;
use serde_json::Value;
use std::collections::HashMap;
use std::fs::{File, Metadata};
use std::io::{Read, Seek, SeekFrom};
use std::path::{Path, PathBuf};
use std::time::UNIX_EPOCH;

const TEXT_MAX: usize = 20_000;
const SUMMARY_MAX: usize = 300;
const COMMAND_MAX: usize = 300;
const RESULT_MAX: usize = 600;
const RESULT_LINES: usize = 20;
const INTERRUPTED: &str = "Interrupted";

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ChatAgent {
    Claude,
    /// A Claude Code sub-agent's own transcript, where every entry is a sidechain.
    ClaudeSubagent,
    Codex,
}

impl ChatAgent {
    pub fn from_agent(name: &str) -> Option<Self> {
        match name {
            "claude" => Some(Self::Claude),
            "codex" => Some(Self::Codex),
            _ => None,
        }
    }
}

#[derive(Clone, Debug, PartialEq, Serialize)]
#[serde(tag = "role", rename_all = "lowercase")]
pub enum ChatItem {
    User {
        text: String,
    },
    Assistant {
        text: String,
    },
    Tool {
        name: String,
        summary: String,
        #[serde(skip_serializing_if = "Option::is_none")]
        result: Option<String>,
        error: bool,
    },
    Command {
        text: String,
    },
    Notice {
        text: String,
    },
}

#[derive(Clone, Debug, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ChatView {
    pub items: Vec<ChatItem>,
    pub version: String,
    pub truncated: bool,
}

pub fn parse(agent: ChatAgent, bytes: &[u8], partial_start: bool, limit: usize) -> Vec<ChatItem> {
    parse_inner(agent, bytes, partial_start, limit).0
}

pub fn read(
    agent: ChatAgent,
    path: &Path,
    max_bytes: u64,
    limit: usize,
) -> std::io::Result<ChatView> {
    let mut file = File::open(path)?;
    let meta = file.metadata()?;
    let version = version_of(&meta);
    let len = meta.len();
    let start = len.saturating_sub(max_bytes);
    // One byte before the tail tells whether the tail begins on a line boundary.
    let from = start.saturating_sub(1);
    file.seek(SeekFrom::Start(from))?;
    let want = len - from;
    let mut buf = Vec::with_capacity(usize::try_from(want).unwrap_or(0));
    file.take(want).read_to_end(&mut buf)?;
    let (body, partial) = if start == 0 {
        (&buf[..], false)
    } else {
        match buf.split_first() {
            Some((first, rest)) => (rest, *first != b'\n'),
            None => (&buf[..], false),
        }
    };
    let (items, dropped) = parse_inner(agent, body, partial, limit);
    Ok(ChatView {
        items,
        version,
        truncated: start > 0 || dropped,
    })
}

pub fn version(path: &Path) -> std::io::Result<String> {
    Ok(version_of(&std::fs::metadata(path)?))
}

pub fn allowed_path(
    agent: ChatAgent,
    reported: &Path,
    home: &Path,
    claude_config: Option<&Path>,
    codex_home: Option<&Path>,
) -> Option<PathBuf> {
    if !reported.is_absolute() {
        return None;
    }
    let canonical = reported.canonicalize().ok()?;
    if canonical.extension().and_then(|e| e.to_str()) != Some("jsonl") {
        return None;
    }
    if !std::fs::metadata(&canonical).ok()?.is_file() {
        return None;
    }
    let roots = match agent {
        ChatAgent::Claude | ChatAgent::ClaudeSubagent => [
            Some(home.join(".claude").join("projects")),
            claude_config.map(|dir| dir.join("projects")),
        ],
        ChatAgent::Codex => [
            Some(home.join(".codex").join("sessions")),
            codex_home.map(|dir| dir.join("sessions")),
        ],
    };
    let inside = roots
        .into_iter()
        .flatten()
        .filter(|root| root.is_absolute())
        .filter_map(|root| root.canonicalize().ok())
        .any(|root| canonical != root && canonical.starts_with(&root));
    inside.then_some(canonical)
}

/// Where Claude Code writes a sub-agent's own transcript: beside the session's
/// transcript, `<session>/subagents/agent-<id>.jsonl`. None for an id that is
/// not a plain token, so it can never name another path.
pub fn subagent_transcript(session: &Path, agent_id: &str) -> Option<PathBuf> {
    let id = agent_id.strip_prefix("agent-").unwrap_or(agent_id);
    let plain = !id.is_empty()
        && id.len() <= 64
        && id
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b == b'-' || b == b'_');
    if !plain || session.extension().and_then(|e| e.to_str()) != Some("jsonl") {
        return None;
    }
    Some(
        session
            .with_extension("")
            .join("subagents")
            .join(format!("agent-{id}.jsonl")),
    )
}

/// The most sub-agents one activity request may name.
pub const ACTIVITY_MAX_IDS: usize = 16;

/// When each named sub-agent of a session last wrote its own transcript, in
/// milliseconds since the epoch, or None when it has none that counts: an id
/// that is not a plain token, a missing file, a link, anything but a regular
/// file, or a path outside the agent's transcript roots. Only metadata is
/// read, never the file. Err when more than `ACTIVITY_MAX_IDS` are named.
pub fn subagent_activity(
    session: &Path,
    ids: &[String],
    home: &Path,
    claude_config: Option<&Path>,
) -> Result<Vec<(String, Option<u64>)>, &'static str> {
    if ids.len() > ACTIVITY_MAX_IDS {
        return Err("too many sub-agents");
    }
    Ok(ids
        .iter()
        .map(|id| {
            let modified = subagent_transcript(session, id).and_then(|reported| {
                let meta = std::fs::symlink_metadata(&reported).ok()?;
                if !meta.file_type().is_file() {
                    return None;
                }
                allowed_path(ChatAgent::Claude, &reported, home, claude_config, None)?;
                let millis = meta
                    .modified()
                    .ok()?
                    .duration_since(UNIX_EPOCH)
                    .ok()?
                    .as_millis();
                u64::try_from(millis).ok()
            });
            (id.clone(), modified)
        })
        .collect())
}

/// What Claude Code records about a sub-agent beside its transcript
/// (`agent-<id>.meta.json`): the short description it was given and its model.
#[derive(Clone, Debug, Default, PartialEq, Serialize)]
pub struct SubagentMeta {
    #[serde(skip_serializing_if = "Option::is_none")]
    pub description: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub model: Option<String>,
}

const META_MAX_BYTES: u64 = 16 * 1024;

pub fn parse_subagent_meta(bytes: &[u8]) -> SubagentMeta {
    let Ok(value) = serde_json::from_slice::<Value>(bytes) else {
        return SubagentMeta::default();
    };
    let field = |key: &str| {
        str_field(&value, key)
            .map(str::trim)
            .filter(|text| !text.is_empty())
            .map(|text| text.chars().take(SUMMARY_MAX).collect::<String>())
    };
    SubagentMeta {
        description: field("description"),
        model: field("model"),
    }
}

/// Reads the meta file beside a sub-agent transcript that already passed
/// `allowed_path`; missing or oversized files give an empty meta. Only a
/// regular file in the transcript's own directory is read: a symlink could
/// name any file and a FIFO would hold a blocking-pool thread forever.
pub fn read_subagent_meta(transcript: &Path) -> SubagentMeta {
    let Some(name) = transcript.file_stem().and_then(|stem| stem.to_str()) else {
        return SubagentMeta::default();
    };
    let path = transcript.with_file_name(format!("{name}.meta.json"));
    let Some(file) = open_regular_no_follow(&path) else {
        return SubagentMeta::default();
    };
    let mut bytes = Vec::new();
    if file
        .take(META_MAX_BYTES + 1)
        .read_to_end(&mut bytes)
        .is_err()
        || bytes.len() as u64 > META_MAX_BYTES
    {
        return SubagentMeta::default();
    }
    parse_subagent_meta(&bytes)
}

fn open_regular_no_follow(path: &Path) -> Option<File> {
    if !std::fs::symlink_metadata(path).ok()?.file_type().is_file() {
        return None;
    }
    let mut options = std::fs::OpenOptions::new();
    options.read(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        // The checks above race a swap; these keep a swapped-in link or FIFO from being followed or blocking.
        options.custom_flags(libc::O_NOFOLLOW | libc::O_NONBLOCK);
    }
    #[cfg(windows)]
    {
        use std::os::windows::fs::OpenOptionsExt;
        // FILE_FLAG_OPEN_REPARSE_POINT: a swapped-in link is opened itself, and is no file below.
        options.custom_flags(0x0020_0000);
    }
    let file = options.open(path).ok()?;
    file.metadata().ok()?.is_file().then_some(file)
}

fn version_of(meta: &Metadata) -> String {
    let mtime = meta
        .modified()
        .ok()
        .and_then(|t| t.duration_since(UNIX_EPOCH).ok())
        .map(|d| d.as_millis())
        .unwrap_or(0);
    format!("{}-{}", meta.len(), mtime)
}

fn parse_inner(
    agent: ChatAgent,
    bytes: &[u8],
    partial_start: bool,
    limit: usize,
) -> (Vec<ChatItem>, bool) {
    let start = if partial_start {
        bytes
            .iter()
            .position(|b| *b == b'\n')
            .map_or(bytes.len(), |i| i + 1)
    } else {
        0
    };
    let mut builder = Builder::default();
    for line in bytes[start..].split(|b| *b == b'\n') {
        let line = line.strip_suffix(b"\r").unwrap_or(line);
        if line.iter().all(u8::is_ascii_whitespace) {
            continue;
        }
        let Ok(value) = serde_json::from_slice::<Value>(line) else {
            continue;
        };
        match agent {
            ChatAgent::Claude => claude_line(&mut builder, &value, false),
            ChatAgent::ClaudeSubagent => claude_line(&mut builder, &value, true),
            ChatAgent::Codex => codex_line(&mut builder, &value),
        }
    }
    builder.finish(limit)
}

#[derive(Default)]
struct Builder {
    items: Vec<ChatItem>,
    tools: HashMap<String, usize>,
    open_assistant: Option<String>,
}

impl Builder {
    fn push(&mut self, item: ChatItem) {
        self.open_assistant = None;
        self.items.push(item);
    }

    fn user(&mut self, text: String) {
        self.push(ChatItem::User { text });
    }

    fn command(&mut self, text: &str) {
        self.push(ChatItem::Command {
            text: one_line(text, COMMAND_MAX),
        });
    }

    fn notice(&mut self, text: &str) {
        if let Some(ChatItem::Notice { text: last }) = self.items.last() {
            if last == text {
                return;
            }
        }
        self.push(ChatItem::Notice {
            text: text.to_string(),
        });
    }

    // Claude writes one content block per line under a shared message id, so text blocks rejoin here.
    fn assistant(&mut self, id: Option<&str>, text: &str) {
        let text = text.trim();
        if text.is_empty() {
            return;
        }
        if let (Some(id), Some(open)) = (id, self.open_assistant.as_deref()) {
            if id == open {
                if let Some(ChatItem::Assistant { text: merged }) = self.items.last_mut() {
                    if !merged.ends_with(text) {
                        merged.push_str("\n\n");
                        merged.push_str(text);
                    }
                    return;
                }
            }
        }
        self.items.push(ChatItem::Assistant {
            text: text.to_string(),
        });
        self.open_assistant = id.map(str::to_string);
    }

    fn tool(&mut self, id: Option<&str>, name: &str, summary: String) {
        if let Some(id) = id {
            if self.tools.contains_key(id) {
                return;
            }
            self.tools.insert(id.to_string(), self.items.len());
        }
        self.push(ChatItem::Tool {
            name: name.to_string(),
            summary,
            result: None,
            error: false,
        });
    }

    fn result(&mut self, id: &str, text: &str, failed: bool) {
        let Some(&index) = self.tools.get(id) else {
            return;
        };
        if let Some(ChatItem::Tool { result, error, .. }) = self.items.get_mut(index) {
            if result.is_none() && !*error {
                let clipped = clip_lines(text);
                *result = (!clipped.is_empty()).then_some(clipped);
                *error = failed;
            }
        }
    }

    fn finish(self, limit: usize) -> (Vec<ChatItem>, bool) {
        let mut items: Vec<ChatItem> = self
            .items
            .into_iter()
            .filter_map(|item| match item {
                ChatItem::User { text } => clip_text(&text).map(|text| ChatItem::User { text }),
                ChatItem::Assistant { text } => {
                    clip_text(&text).map(|text| ChatItem::Assistant { text })
                }
                ChatItem::Command { text } => {
                    clip_text(&text).map(|text| ChatItem::Command { text })
                }
                ChatItem::Notice { text } => clip_text(&text).map(|text| ChatItem::Notice { text }),
                tool @ ChatItem::Tool { .. } => match &tool {
                    ChatItem::Tool { name, .. } if name.trim().is_empty() => None,
                    _ => Some(tool),
                },
            })
            .collect();
        let dropped = items.len() > limit;
        if dropped {
            items.drain(..items.len() - limit);
        }
        (items, dropped)
    }
}

fn flag(value: &Value, key: &str) -> bool {
    value.get(key).and_then(Value::as_bool).unwrap_or(false)
}

fn str_field<'a>(value: &'a Value, key: &str) -> Option<&'a str> {
    value.get(key).and_then(Value::as_str)
}

fn claude_line(b: &mut Builder, entry: &Value, sidechain: bool) {
    if (!sidechain && flag(entry, "isSidechain"))
        || flag(entry, "isMeta")
        || flag(entry, "isCompactSummary")
    {
        return;
    }
    let Some(message) = entry.get("message") else {
        return;
    };
    match str_field(entry, "type") {
        Some("user") => claude_user(b, message),
        Some("assistant") => claude_assistant(b, message),
        _ => {}
    }
}

fn claude_assistant(b: &mut Builder, message: &Value) {
    let id = str_field(message, "id");
    match message.get("content") {
        Some(Value::String(text)) => b.assistant(id, text),
        Some(Value::Array(blocks)) => {
            for block in blocks {
                match str_field(block, "type") {
                    Some("text") => b.assistant(id, str_field(block, "text").unwrap_or("")),
                    Some("tool_use") => {
                        let name = str_field(block, "name").unwrap_or("");
                        let input = block.get("input").unwrap_or(&Value::Null);
                        b.tool(
                            str_field(block, "id"),
                            name,
                            claude_tool_summary(name, input),
                        );
                    }
                    _ => {}
                }
            }
        }
        _ => {}
    }
}

fn claude_user(b: &mut Builder, message: &Value) {
    let mut pending: Vec<String> = Vec::new();
    match message.get("content") {
        Some(Value::String(text)) => claude_user_text(b, &mut pending, text),
        Some(Value::Array(blocks)) => {
            for block in blocks {
                match str_field(block, "type") {
                    Some("text") => {
                        claude_user_text(b, &mut pending, str_field(block, "text").unwrap_or(""))
                    }
                    Some("tool_result") => {
                        if let Some(id) = str_field(block, "tool_use_id") {
                            let text = content_text(block.get("content").unwrap_or(&Value::Null));
                            b.result(id, &text, flag(block, "is_error"));
                        }
                    }
                    _ => {}
                }
            }
        }
        _ => {}
    }
    flush_user(b, &mut pending);
}

fn claude_user_text(b: &mut Builder, pending: &mut Vec<String>, text: &str) {
    match classify_claude_text(text) {
        UserText::Skip => {}
        UserText::Plain(text) => pending.push(text),
        UserText::Command(text) => {
            flush_user(b, pending);
            b.command(&text);
        }
        UserText::Notice => {
            flush_user(b, pending);
            b.notice(INTERRUPTED);
        }
    }
}

fn flush_user(b: &mut Builder, pending: &mut Vec<String>) {
    if !pending.is_empty() {
        b.user(pending.join("\n\n"));
        pending.clear();
    }
}

enum UserText {
    Skip,
    Plain(String),
    Command(String),
    Notice,
}

const CLAUDE_NOISE_TAGS: [&str; 7] = [
    "local-command-stdout",
    "local-command-stderr",
    "local-command-caveat",
    "bash-stdout",
    "bash-stderr",
    "task-notification",
    "user-prompt-submit-hook",
];

fn classify_claude_text(raw: &str) -> UserText {
    let stripped = strip_blocks(raw, "system-reminder");
    let text = stripped.trim();
    if text.is_empty() {
        return UserText::Skip;
    }
    if text.starts_with("[Request interrupted by user") {
        return UserText::Notice;
    }
    if let Some(name) = tag_content(text, "command-name") {
        let mut command = if name.starts_with('/') {
            name.to_string()
        } else {
            format!("/{name}")
        };
        if let Some(args) = tag_content(text, "command-args").filter(|a| !a.is_empty()) {
            command.push(' ');
            command.push_str(args);
        }
        return UserText::Command(command);
    }
    if let Some(input) = tag_content(text, "bash-input") {
        return UserText::Command(format!("! {input}"));
    }
    if CLAUDE_NOISE_TAGS
        .iter()
        .any(|tag| text.starts_with(&format!("<{tag}>")))
        || wrapped_in_tag(text)
    {
        return UserText::Skip;
    }
    UserText::Plain(text.to_string())
}

fn strip_blocks(text: &str, tag: &str) -> String {
    let open = format!("<{tag}>");
    let close = format!("</{tag}>");
    let mut out = String::with_capacity(text.len());
    let mut rest = text;
    while let Some(start) = rest.find(&open) {
        out.push_str(&rest[..start]);
        match rest[start..].find(&close) {
            Some(end) => rest = &rest[start + end + close.len()..],
            None => {
                rest = "";
                break;
            }
        }
    }
    out.push_str(rest);
    out
}

fn tag_content<'a>(text: &'a str, tag: &str) -> Option<&'a str> {
    let open = format!("<{tag}>");
    let close = format!("</{tag}>");
    let start = text.find(&open)? + open.len();
    let end = text[start..].find(&close)? + start;
    Some(text[start..end].trim())
}

// A message that is entirely one bare tag (no attributes) is an injected context block, not typed text.
fn wrapped_in_tag(text: &str) -> bool {
    let Some(rest) = text.strip_prefix('<') else {
        return false;
    };
    let Some(end) = rest.find('>') else {
        return false;
    };
    let tag = &rest[..end];
    !tag.is_empty()
        && tag
            .bytes()
            .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == b'_' || c == b'-')
        && text.ends_with(&format!("</{tag}>"))
}

fn content_text(content: &Value) -> String {
    match content {
        Value::String(text) => text.clone(),
        Value::Array(blocks) => {
            let texts: Vec<&str> = blocks.iter().filter_map(|b| str_field(b, "text")).collect();
            if texts.is_empty() && blocks.iter().any(|b| str_field(b, "type") == Some("image")) {
                "[image]".to_string()
            } else {
                texts.join("\n")
            }
        }
        _ => String::new(),
    }
}

fn claude_tool_summary(name: &str, input: &Value) -> String {
    let keys: &[&str] = match name {
        "Bash" => &["command", "description"],
        "Read" | "Edit" | "Write" | "MultiEdit" => &["file_path"],
        "NotebookEdit" | "NotebookRead" => &["notebook_path", "file_path"],
        "Grep" | "Glob" => &["pattern"],
        "Task" | "Agent" => &["description", "prompt"],
        "WebFetch" => &["url"],
        "WebSearch" | "ToolSearch" => &["query"],
        "Skill" => &["skill"],
        _ => &[],
    };
    keys.iter()
        .find_map(|key| str_field(input, key).filter(|s| !s.trim().is_empty()))
        .map(|s| one_line(s, SUMMARY_MAX))
        .unwrap_or_else(|| compact_json(input))
}

fn compact_json(value: &Value) -> String {
    match value {
        Value::Null => String::new(),
        Value::Object(map) if map.is_empty() => String::new(),
        _ => one_line(&value.to_string(), SUMMARY_MAX),
    }
}

fn codex_line(b: &mut Builder, entry: &Value) {
    match str_field(entry, "type") {
        Some("response_item") => {
            if let Some(payload) = entry.get("payload") {
                codex_item(b, payload);
            }
        }
        Some("event_msg") => {
            if entry.get("payload").and_then(|p| str_field(p, "type")) == Some("turn_aborted") {
                b.notice(INTERRUPTED);
            }
        }
        // Older rollouts wrote response items directly, without the envelope.
        Some(_) => codex_item(b, entry),
        None => {}
    }
}

fn codex_item(b: &mut Builder, item: &Value) {
    let call_id = str_field(item, "call_id");
    match str_field(item, "type") {
        Some("message") => codex_message(b, item),
        Some("function_call") => {
            let name = str_field(item, "name").unwrap_or("");
            let arguments = str_field(item, "arguments").unwrap_or("");
            let summary = match serde_json::from_str::<Value>(arguments) {
                Ok(args) => codex_args_summary(name, &args),
                Err(_) => one_line(arguments, SUMMARY_MAX),
            };
            b.tool(call_id, name, summary);
        }
        Some("custom_tool_call") => {
            let name = str_field(item, "name").unwrap_or("");
            let input = str_field(item, "input").unwrap_or("");
            let summary = if name == "apply_patch" {
                patch_summary(input)
            } else {
                first_line(input)
            };
            b.tool(call_id, name, summary);
        }
        Some("local_shell_call") => {
            let command = item.get("action").and_then(|a| a.get("command"));
            let summary = command.map(shell_summary).unwrap_or_default();
            b.tool(call_id, "shell", summary);
        }
        Some("web_search_call") => {
            let query = item
                .get("action")
                .and_then(|a| str_field(a, "query"))
                .unwrap_or("");
            b.tool(None, "web_search", one_line(query, SUMMARY_MAX));
        }
        Some("function_call_output") | Some("custom_tool_call_output") => {
            if let Some(id) = call_id {
                let (text, error) = codex_output(item.get("output").unwrap_or(&Value::Null));
                b.result(id, &text, error);
            }
        }
        _ => {}
    }
}

fn codex_message(b: &mut Builder, item: &Value) {
    let Some(Value::Array(blocks)) = item.get("content") else {
        return;
    };
    let texts = blocks.iter().filter_map(|block| str_field(block, "text"));
    match str_field(item, "role") {
        Some("assistant") => {
            let text: Vec<&str> = texts.map(str::trim).filter(|t| !t.is_empty()).collect();
            b.assistant(None, &text.join("\n\n"));
        }
        Some("user") => {
            let mut kept = Vec::new();
            for text in texts {
                let text = text.trim();
                if text.starts_with("<turn_aborted>") {
                    flush_user(b, &mut kept);
                    b.notice(INTERRUPTED);
                } else if !codex_injected(text) {
                    kept.push(text.to_string());
                }
            }
            flush_user(b, &mut kept);
        }
        _ => {}
    }
}

fn codex_injected(text: &str) -> bool {
    const PREFIXES: [&str; 5] = [
        "<environment_context>",
        "<user_instructions>",
        "<recommended_plugins>",
        "<permissions instructions>",
        "# AGENTS.md instructions",
    ];
    text.is_empty() || PREFIXES.iter().any(|p| text.starts_with(p)) || wrapped_in_tag(text)
}

fn codex_args_summary(name: &str, args: &Value) -> String {
    if let Some(command) = args.get("command") {
        let summary = shell_summary(command);
        if !summary.is_empty() {
            return summary;
        }
    }
    if name == "apply_patch" {
        if let Some(input) = str_field(args, "input") {
            return patch_summary(input);
        }
    }
    ["cmd", "file_path", "path", "pattern", "query", "url"]
        .iter()
        .find_map(|key| str_field(args, key).filter(|s| !s.trim().is_empty()))
        .map(|s| one_line(s, SUMMARY_MAX))
        .unwrap_or_else(|| compact_json(args))
}

fn shell_summary(command: &Value) -> String {
    match command {
        Value::String(text) => one_line(text, SUMMARY_MAX),
        Value::Array(parts) => {
            let parts: Vec<&str> = parts.iter().filter_map(Value::as_str).collect();
            let script = match parts.as_slice() {
                [.., flag, script] if matches!(*flag, "-lc" | "-c" | "-Command") => {
                    script.to_string()
                }
                _ => parts.join(" "),
            };
            one_line(&script, SUMMARY_MAX)
        }
        _ => String::new(),
    }
}

fn patch_summary(input: &str) -> String {
    let files: Vec<&str> = input
        .lines()
        .filter_map(|line| {
            ["*** Add File: ", "*** Update File: ", "*** Delete File: "]
                .iter()
                .find_map(|prefix| line.strip_prefix(prefix))
        })
        .map(str::trim)
        .collect();
    if files.is_empty() {
        first_line(input)
    } else {
        one_line(&files.join(", "), SUMMARY_MAX)
    }
}

fn first_line(text: &str) -> String {
    let line = text
        .lines()
        .map(str::trim)
        .find(|l| !l.is_empty())
        .unwrap_or("");
    one_line(line, SUMMARY_MAX)
}

fn codex_output(output: &Value) -> (String, bool) {
    match output {
        Value::String(text) => codex_output_text(text),
        Value::Array(_) => (content_text(output), false),
        Value::Object(_) => {
            let (text, error) = codex_output(output.get("content").unwrap_or(&Value::Null));
            let failed = output.get("success").and_then(Value::as_bool) == Some(false);
            (text, error || failed)
        }
        _ => (String::new(), false),
    }
}

fn codex_output_text(text: &str) -> (String, bool) {
    if text.trim_start().starts_with('{') {
        if let Ok(Value::Object(map)) = serde_json::from_str::<Value>(text) {
            if let Some(out) = map.get("output").and_then(Value::as_str) {
                let code = map
                    .get("metadata")
                    .and_then(|m| m.get("exit_code"))
                    .and_then(Value::as_i64);
                return (out.to_string(), code.is_some_and(|c| c != 0));
            }
        }
    }
    let failed = text.lines().take(4).any(|line| {
        ["Exit code: ", "Process exited with code "]
            .iter()
            .find_map(|prefix| line.trim().strip_prefix(prefix))
            .and_then(|code| code.trim().parse::<i64>().ok())
            .is_some_and(|code| code != 0)
    });
    (text.to_string(), failed)
}

fn clip_text(text: &str) -> Option<String> {
    let text = text.trim();
    if text.is_empty() {
        return None;
    }
    Some(match text.char_indices().nth(TEXT_MAX) {
        Some((cut, _)) => format!("{}...", text[..cut].trim_end()),
        None => text.to_string(),
    })
}

fn one_line(text: &str, max: usize) -> String {
    let mut out = String::new();
    let mut count = 0;
    let mut space = false;
    for c in text.trim().chars() {
        if c.is_whitespace() {
            space = true;
            continue;
        }
        let gap = space && !out.is_empty();
        if count + 1 + usize::from(gap) > max {
            out.push_str("...");
            return out;
        }
        if gap {
            out.push(' ');
            count += 1;
        }
        space = false;
        out.push(c);
        count += 1;
    }
    out
}

fn clip_lines(text: &str) -> String {
    let text = text.trim();
    let mut lines = 1;
    for (count, (index, c)) in text.char_indices().enumerate() {
        if count >= RESULT_MAX {
            return format!("{}...", text[..index].trim_end());
        }
        if c == '\n' {
            lines += 1;
            if lines > RESULT_LINES {
                return format!("{}\n...", text[..index].trim_end());
            }
        }
    }
    text.to_string()
}

const BRIEF_FILES: usize = 500;
const BRIEF_TEXT: usize = 280;
const BRIEF_ACTIVITY: usize = 120;
const BRIEF_SUBAGENT_NAMES: usize = 6;
const BRIEF_SUBAGENT_NAME: usize = 60;

/// What the agent's current (or last) turn amounts to, for the phone's agent cards: how many
/// files it changed, the tool it ran last when that is the newest entry, and its last message.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize)]
pub struct Brief {
    pub files: usize,
    pub activity: Option<String>,
    pub last: Option<String>,
    /// Subagents started in this turn that have not answered yet.
    pub subagents: usize,
    pub subagent_names: Vec<String>,
}

/// A turn starts after the newest user message; an empty one (the user just wrote) falls back to
/// the turn before it, so a card never goes blank between prompt and first reply.
pub fn brief(items: &[ChatItem]) -> Brief {
    let users: Vec<usize> = items
        .iter()
        .enumerate()
        .filter(|(_, item)| matches!(item, ChatItem::User { .. }))
        .map(|(index, _)| index)
        .collect();
    let start = users.last().map_or(0, |i| i + 1);
    let turn = if start >= items.len() && users.len() > 1 {
        &items[users[users.len() - 2] + 1..users[users.len() - 1]]
    } else {
        &items[start.min(items.len())..]
    };
    let mut files: Vec<&str> = Vec::new();
    for item in turn {
        if let ChatItem::Tool {
            name,
            summary,
            error: false,
            ..
        } = item
        {
            for file in edited_files(name, summary) {
                if files.len() < BRIEF_FILES && !files.contains(&file) {
                    files.push(file);
                }
            }
        }
    }
    let activity = match turn.last() {
        Some(ChatItem::Tool { name, summary, .. }) => Some(activity_line(name, summary)),
        _ => None,
    };
    let last = turn.iter().rev().find_map(|item| match item {
        ChatItem::Assistant { text } => Some(one_line(text, BRIEF_TEXT)),
        _ => None,
    });
    let mut subagents = 0;
    let mut subagent_names = Vec::new();
    for item in turn {
        if let ChatItem::Tool {
            name,
            summary,
            result: None,
            error: false,
        } = item
        {
            if name == "Task" || name == "Agent" {
                subagents += 1;
                if subagent_names.len() < BRIEF_SUBAGENT_NAMES {
                    subagent_names.push(one_line(summary, BRIEF_SUBAGENT_NAME));
                }
            }
        }
    }
    Brief {
        files: files.len(),
        activity,
        last,
        subagents,
        subagent_names,
    }
}

fn edited_files<'a>(name: &str, summary: &'a str) -> Vec<&'a str> {
    let summary = summary.trim();
    if summary.is_empty() || summary.ends_with("...") && !summary.contains(", ") {
        return Vec::new();
    }
    match name {
        "Edit" | "Write" | "MultiEdit" | "NotebookEdit" => vec![summary],
        "apply_patch" => summary
            .split(", ")
            .map(str::trim)
            .filter(|file| !file.is_empty() && !file.ends_with("..."))
            .collect(),
        _ => Vec::new(),
    }
}

fn activity_line(name: &str, summary: &str) -> String {
    let summary = summary.trim();
    let shown = if summary.starts_with('/') || summary.starts_with('~') || summary.contains(":\\") {
        let parts: Vec<&str> = summary
            .split(['/', '\\'])
            .filter(|p| !p.is_empty())
            .collect();
        parts[parts.len().saturating_sub(2)..].join("/")
    } else {
        summary.to_string()
    };
    if shown.is_empty() {
        one_line(name, BRIEF_ACTIVITY)
    } else {
        one_line(&format!("{name} {shown}"), BRIEF_ACTIVITY)
    }
}

#[cfg(test)]
mod tests {

    #[test]
    fn subagent_meta_gives_its_description_and_model() {
        let meta = parse_subagent_meta(
            br#"{"agentType":"general-purpose","description":"  Wait 20 seconds then exit ","model":"haiku","finished":true}"#,
        );
        assert_eq!(
            meta.description.as_deref(),
            Some("Wait 20 seconds then exit")
        );
        assert_eq!(meta.model.as_deref(), Some("haiku"));
        assert_eq!(parse_subagent_meta(b"not json"), SubagentMeta::default());
        assert_eq!(
            parse_subagent_meta(br#"{"description":""}"#).description,
            None
        );
    }

    #[test]
    fn subagent_meta_is_read_only_from_a_regular_file_beside_the_transcript() {
        let dir = tempfile::tempdir().unwrap();
        let folder = dir.path().join("subagents");
        let transcript = folder.join("agent-a1.jsonl");
        write_file(&transcript, b"{}\n");
        let meta = folder.join("agent-a1.meta.json");
        write_file(&meta, br#"{"description":"Audit","model":"haiku"}"#);
        assert_eq!(
            read_subagent_meta(&transcript).description.as_deref(),
            Some("Audit")
        );

        let big = folder.join("agent-big.meta.json");
        write_file(&big, &vec![b' '; META_MAX_BYTES as usize + 1]);
        assert_eq!(
            read_subagent_meta(&folder.join("agent-big.jsonl")),
            SubagentMeta::default()
        );
        std::fs::create_dir_all(folder.join("agent-dir.meta.json")).unwrap();
        assert_eq!(
            read_subagent_meta(&folder.join("agent-dir.jsonl")),
            SubagentMeta::default()
        );

        #[cfg(unix)]
        {
            let outside = dir.path().join("secret.json");
            write_file(&outside, br#"{"description":"secret"}"#);
            std::os::unix::fs::symlink(&outside, folder.join("agent-link.meta.json")).unwrap();
            assert_eq!(
                read_subagent_meta(&folder.join("agent-link.jsonl")),
                SubagentMeta::default()
            );

            let fifo = folder.join("agent-fifo.meta.json");
            let c_path = std::ffi::CString::new(fifo.to_str().unwrap()).unwrap();
            assert_eq!(unsafe { libc::mkfifo(c_path.as_ptr(), 0o600) }, 0);
            let (done, wait) = std::sync::mpsc::channel();
            let probe = folder.join("agent-fifo.jsonl");
            std::thread::spawn(move || {
                let _ = done.send(read_subagent_meta(&probe));
            });
            assert_eq!(
                wait.recv_timeout(std::time::Duration::from_secs(5)),
                Ok(SubagentMeta::default())
            );
        }
    }

    #[test]
    fn a_subagent_transcript_keeps_its_sidechain_entries() {
        let lines = [
            json!({"type": "user", "isSidechain": true, "message": {"role": "user", "content": "Audit the mouse feature"}}),
            json!({"type": "assistant", "isSidechain": true, "message": {"id": "s", "content": [{"type": "text", "text": "Reading it now"}]}}),
        ];
        let bytes: Vec<u8> = lines
            .iter()
            .flat_map(|line| format!("{line}\n").into_bytes())
            .collect();
        assert!(parse(ChatAgent::Claude, &bytes, false, 10).is_empty());
        assert_eq!(
            parse(ChatAgent::ClaudeSubagent, &bytes, false, 10),
            vec![
                ChatItem::User {
                    text: "Audit the mouse feature".into()
                },
                ChatItem::Assistant {
                    text: "Reading it now".into()
                },
            ]
        );
    }

    #[test]
    fn subagent_transcripts_sit_beside_the_session_and_take_only_plain_ids() {
        let session = Path::new("/h/.claude/projects/p/abc.jsonl");
        assert_eq!(
            subagent_transcript(session, "a11d4cbc13b721ada"),
            Some(PathBuf::from(
                "/h/.claude/projects/p/abc/subagents/agent-a11d4cbc13b721ada.jsonl"
            ))
        );
        assert_eq!(
            subagent_transcript(session, "agent-7"),
            Some(PathBuf::from(
                "/h/.claude/projects/p/abc/subagents/agent-7.jsonl"
            ))
        );
        for bad in ["", "../x", "a/b", "a.b", "agent-", &"x".repeat(65)] {
            assert_eq!(subagent_transcript(session, bad), None, "{bad}");
        }
        assert_eq!(subagent_transcript(Path::new("/h/abc.json"), "a1"), None);
    }

    #[test]
    fn subagent_activity_reads_only_confined_regular_transcripts() {
        let dir = tempfile::tempdir().unwrap();
        let home = dir.path().join("home");
        let session = home
            .join(".claude")
            .join("projects")
            .join("p")
            .join("abc.jsonl");
        write_file(&session, b"{}\n");
        let folder = session.with_extension("").join("subagents");
        write_file(&folder.join("agent-live.jsonl"), b"{}\n");
        std::fs::create_dir_all(folder.join("agent-dir.jsonl")).unwrap();
        let ids = |list: &[&str]| list.iter().map(|id| id.to_string()).collect::<Vec<_>>();

        let modified = std::fs::metadata(folder.join("agent-live.jsonl"))
            .unwrap()
            .modified()
            .unwrap()
            .duration_since(UNIX_EPOCH)
            .unwrap()
            .as_millis() as u64;
        let result = subagent_activity(
            &session,
            &ids(&["live", "agent-live", "missing", "dir", "../abc", ""]),
            &home,
            None,
        )
        .unwrap();
        assert_eq!(
            result,
            vec![
                ("live".to_string(), Some(modified)),
                ("agent-live".to_string(), Some(modified)),
                ("missing".to_string(), None),
                ("dir".to_string(), None),
                ("../abc".to_string(), None),
                (String::new(), None),
            ]
        );

        let outside = dir.path().join("elsewhere").join("abc.jsonl");
        write_file(
            &outside
                .with_extension("")
                .join("subagents")
                .join("agent-x.jsonl"),
            b"{}\n",
        );
        assert_eq!(
            subagent_activity(&outside, &ids(&["x"]), &home, None).unwrap(),
            vec![("x".to_string(), None)]
        );

        #[cfg(unix)]
        {
            let target = dir.path().join("elsewhere").join("t.jsonl");
            write_file(&target, b"{}\n");
            std::os::unix::fs::symlink(&target, folder.join("agent-link.jsonl")).unwrap();
            let inner = folder.join("agent-inner.jsonl");
            std::os::unix::fs::symlink(folder.join("agent-live.jsonl"), &inner).unwrap();
            assert_eq!(
                subagent_activity(&session, &ids(&["link", "inner"]), &home, None).unwrap(),
                vec![("link".to_string(), None), ("inner".to_string(), None)]
            );
        }

        let many: Vec<String> = (0..=ACTIVITY_MAX_IDS).map(|i| format!("a{i}")).collect();
        assert!(subagent_activity(&session, &many, &home, None).is_err());
        assert_eq!(
            subagent_activity(&session, &many[..ACTIVITY_MAX_IDS], &home, None)
                .unwrap()
                .len(),
            ACTIVITY_MAX_IDS
        );
    }

    use super::*;
    use serde_json::json;
    use std::io::Write;

    fn tool(name: &str, summary: &str, error: bool) -> ChatItem {
        ChatItem::Tool {
            name: name.into(),
            summary: summary.into(),
            result: None,
            error,
        }
    }

    #[test]
    fn brief_counts_files_changed_in_the_last_turn() {
        let items = vec![
            user("first"),
            tool("Edit", "/repo/old.rs", false),
            assistant("done before"),
            user("second"),
            tool("Read", "/repo/src/a.rs", false),
            tool("Edit", "/repo/src/a.rs", false),
            tool("Write", "/repo/src/b.rs", false),
            tool("Edit", "/repo/src/a.rs", false),
            tool("Edit", "/repo/src/c.rs", true),
            tool("apply_patch", "/repo/src/d.rs, /repo/src/b.rs", false),
            assistant("All   set,\nthree files."),
        ];
        assert_eq!(
            brief(&items),
            Brief {
                files: 3,
                activity: None,
                last: Some("All set, three files.".into()),
                ..Brief::default()
            }
        );
    }

    #[test]
    fn brief_reports_the_running_tool_with_a_short_path() {
        let items = vec![
            user("go"),
            assistant("Looking."),
            tool("Edit", "/Users/me/repo/src/pty/hub.rs", false),
        ];
        let got = brief(&items);
        assert_eq!(got.activity.as_deref(), Some("Edit pty/hub.rs"));
        assert_eq!(got.files, 1);
        assert_eq!(got.last.as_deref(), Some("Looking."));
        assert_eq!(
            brief(&[tool("Bash", "cargo test --lib", false)])
                .activity
                .as_deref(),
            Some("Bash cargo test --lib")
        );
    }

    #[test]
    fn brief_keeps_the_previous_turn_until_the_agent_answers() {
        let items = vec![
            user("one"),
            tool("Write", "/r/a.rs", false),
            assistant("Wrote it."),
            user("two"),
        ];
        let got = brief(&items);
        assert_eq!(got.files, 1);
        assert_eq!(got.last.as_deref(), Some("Wrote it."));
        assert_eq!(brief(&[]), Brief::default());
    }

    #[test]
    fn brief_skips_clipped_file_names() {
        let items = vec![tool("apply_patch", "a.rs, b.rs, c...", false)];
        assert_eq!(brief(&items).files, 2);
    }

    #[test]
    fn brief_counts_subagents_still_running_in_this_turn() {
        let done = ChatItem::Tool {
            name: "Task".into(),
            summary: "Old search".into(),
            result: Some("found".into()),
            error: false,
        };
        let running = |name: &str, summary: &str| ChatItem::Tool {
            name: name.into(),
            summary: summary.into(),
            result: None,
            error: false,
        };
        let items = vec![
            user("fix it"),
            running("Task", "Before this turn"),
            user("now test it"),
            done,
            running("Task", "Explore the PTY hub"),
            running("Agent", "Review the diff"),
            running("Bash", "cargo test"),
        ];
        let brief = brief(&items);
        assert_eq!(brief.subagents, 2);
        assert_eq!(
            brief.subagent_names,
            ["Explore the PTY hub", "Review the diff"]
        );
    }

    fn jsonl(lines: &[Value]) -> Vec<u8> {
        let mut out = Vec::new();
        for line in lines {
            out.extend_from_slice(line.to_string().as_bytes());
            out.push(b'\n');
        }
        out
    }

    fn user(text: &str) -> ChatItem {
        ChatItem::User { text: text.into() }
    }

    fn assistant(text: &str) -> ChatItem {
        ChatItem::Assistant { text: text.into() }
    }

    fn claude_user_line(content: Value) -> Value {
        json!({"type": "user", "isSidechain": false, "message": {"role": "user", "content": content}})
    }

    fn claude_assistant_line(id: &str, block: Value) -> Value {
        json!({"type": "assistant", "isSidechain": false, "message": {"id": id, "role": "assistant", "content": [block]}})
    }

    #[test]
    fn agent_names() {
        assert_eq!(ChatAgent::from_agent("claude"), Some(ChatAgent::Claude));
        assert_eq!(ChatAgent::from_agent("codex"), Some(ChatAgent::Codex));
        assert_eq!(ChatAgent::from_agent("pi"), None);
    }

    #[test]
    fn claude_merges_split_assistant_lines() {
        let bytes = jsonl(&[
            claude_user_line(json!("Fix the build")),
            claude_assistant_line("m1", json!({"type": "thinking", "thinking": "hidden"})),
            claude_assistant_line("m1", json!({"type": "text", "text": "First part."})),
            claude_assistant_line("m1", json!({"type": "text", "text": "Second part."})),
            claude_assistant_line("m2", json!({"type": "text", "text": "Next message."})),
        ]);
        let items = parse(ChatAgent::Claude, &bytes, false, 100);
        assert_eq!(
            items,
            vec![
                user("Fix the build"),
                assistant("First part.\n\nSecond part."),
                assistant("Next message."),
            ]
        );
    }

    #[test]
    fn claude_joins_tool_results() {
        let bytes = jsonl(&[
            claude_assistant_line(
                "m1",
                json!({"type": "tool_use", "id": "t1", "name": "Bash", "input": {"command": "cargo test\n  --lib", "description": "Run tests"}}),
            ),
            claude_assistant_line(
                "m1",
                json!({"type": "tool_use", "id": "t2", "name": "Read", "input": {"file_path": "/repo/src/main.rs"}}),
            ),
            claude_assistant_line(
                "m1",
                json!({"type": "tool_use", "id": "t3", "name": "Custom", "input": {"a": 1, "b": "two"}}),
            ),
            claude_user_line(json!([
                {"type": "tool_result", "tool_use_id": "t1", "content": "failed: 2 tests", "is_error": true},
                {"type": "tool_result", "tool_use_id": "t2", "content": [{"type": "text", "text": "fn main() {}"}, {"type": "text", "text": "line two"}]},
                {"type": "tool_result", "tool_use_id": "missing", "content": "orphan"}
            ])),
            claude_assistant_line("m2", json!({"type": "text", "text": "Done."})),
        ]);
        let items = parse(ChatAgent::Claude, &bytes, false, 100);
        assert_eq!(
            items,
            vec![
                ChatItem::Tool {
                    name: "Bash".into(),
                    summary: "cargo test --lib".into(),
                    result: Some("failed: 2 tests".into()),
                    error: true,
                },
                ChatItem::Tool {
                    name: "Read".into(),
                    summary: "/repo/src/main.rs".into(),
                    result: Some("fn main() {}\nline two".into()),
                    error: false,
                },
                ChatItem::Tool {
                    name: "Custom".into(),
                    summary: r#"{"a":1,"b":"two"}"#.into(),
                    result: None,
                    error: false,
                },
                assistant("Done."),
            ]
        );
        let json = serde_json::to_value(&items[2]).unwrap();
        assert_eq!(
            json,
            json!({"role": "tool", "name": "Custom", "summary": "{\"a\":1,\"b\":\"two\"}", "error": false})
        );
        assert_eq!(
            serde_json::to_value(&items[3]).unwrap(),
            json!({"role": "assistant", "text": "Done."})
        );
    }

    #[test]
    fn claude_tool_after_text_splits_assistant_items() {
        let bytes = jsonl(&[
            claude_assistant_line("m1", json!({"type": "text", "text": "Looking."})),
            claude_assistant_line(
                "m1",
                json!({"type": "tool_use", "id": "t1", "name": "Grep", "input": {"pattern": "TODO"}}),
            ),
            claude_assistant_line("m1", json!({"type": "text", "text": "Found it."})),
        ]);
        let items = parse(ChatAgent::Claude, &bytes, false, 100);
        assert_eq!(items.len(), 3);
        assert_eq!(items[2], assistant("Found it."));
    }

    #[test]
    fn claude_skips_meta_sidechain_system_and_summaries() {
        let bytes = jsonl(&[
            json!({"type": "summary", "summary": "old", "leafUuid": "x"}),
            json!({"type": "system", "subtype": "compact_boundary", "content": "Compacted"}),
            json!({"type": "user", "isMeta": true, "message": {"role": "user", "content": "meta text"}}),
            json!({"type": "user", "isSidechain": true, "message": {"role": "user", "content": "sub prompt"}}),
            json!({"type": "assistant", "isSidechain": true, "message": {"id": "s", "content": [{"type": "text", "text": "sub reply"}]}}),
            json!({"type": "user", "isCompactSummary": true, "message": {"role": "user", "content": "This session is being continued"}}),
            json!({"type": "attachment", "attachment": {"type": "x"}}),
            json!({"type": "api-request-blob", "message": {"role": "assistant", "content": [{"type": "text", "text": "blob"}]}}),
            claude_user_line(json!("<system-reminder>Remember things</system-reminder>")),
            claude_user_line(json!("<local-command-stdout>output</local-command-stdout>")),
            claude_user_line(json!(
                "<task-notification><task-id>1</task-id></task-notification>"
            )),
            claude_user_line(json!(
                "Real question<system-reminder>injected</system-reminder>"
            )),
        ]);
        let items = parse(ChatAgent::Claude, &bytes, false, 100);
        assert_eq!(items, vec![user("Real question")]);
    }

    #[test]
    fn claude_commands_and_interruptions() {
        let bytes = jsonl(&[
            claude_user_line(json!(
                "<command-message>compact</command-message>\n<command-name>/compact</command-name>\n<command-args></command-args>"
            )),
            claude_user_line(json!(
                "<command-name>model</command-name><command-args>opus</command-args>"
            )),
            claude_user_line(json!("<bash-input>git status</bash-input>")),
            claude_user_line(json!([{"type": "text", "text": "[Request interrupted by user]"}])),
            claude_user_line(json!([{"type": "text", "text": "[Request interrupted by user for tool use]"}])),
            claude_user_line(json!([{"type": "text", "text": "Try again"}, {"type": "image", "source": {}}])),
        ]);
        let items = parse(ChatAgent::Claude, &bytes, false, 100);
        assert_eq!(
            items,
            vec![
                ChatItem::Command {
                    text: "/compact".into()
                },
                ChatItem::Command {
                    text: "/model opus".into()
                },
                ChatItem::Command {
                    text: "! git status".into()
                },
                ChatItem::Notice {
                    text: "Interrupted".into()
                },
                user("Try again"),
            ]
        );
        assert_eq!(
            serde_json::to_value(&items[0]).unwrap(),
            json!({"role": "command", "text": "/compact"})
        );
        assert_eq!(
            serde_json::to_value(&items[3]).unwrap(),
            json!({"role": "notice", "text": "Interrupted"})
        );
    }

    #[test]
    fn partial_first_line_and_malformed_lines_are_dropped() {
        let mut bytes = b"\"text\": \"tail of a cut line\"}}\n".to_vec();
        bytes.extend(jsonl(&[claude_user_line(json!("kept"))]));
        bytes.extend_from_slice(b"{not json\n\n");
        bytes.extend_from_slice(b"{\"type\":\"user\",\"message\":{\"content\":\"half");
        assert_eq!(
            parse(ChatAgent::Claude, &bytes, true, 10),
            vec![user("kept")]
        );

        let whole = jsonl(&[
            claude_user_line(json!("first")),
            claude_user_line(json!("second")),
        ]);
        assert_eq!(
            parse(ChatAgent::Claude, &whole, true, 10),
            vec![user("second")]
        );
        assert_eq!(parse(ChatAgent::Claude, &whole, false, 10).len(), 2);
        assert!(parse(ChatAgent::Claude, b"no newline at all", true, 10).is_empty());
    }

    #[test]
    fn limit_keeps_most_recent() {
        let lines: Vec<Value> = (0..5)
            .map(|i| claude_user_line(json!(format!("message {i}"))))
            .collect();
        let bytes = jsonl(&lines);
        let (items, dropped) = parse_inner(ChatAgent::Claude, &bytes, false, 2);
        assert!(dropped);
        assert_eq!(items, vec![user("message 3"), user("message 4")]);
        assert!(parse(ChatAgent::Claude, &bytes, false, 0).is_empty());
        let (all, dropped) = parse_inner(ChatAgent::Claude, &bytes, false, 5);
        assert!(!dropped);
        assert_eq!(all.len(), 5);
    }

    #[test]
    fn clipping_respects_char_boundaries() {
        let long = "\u{0436}\u{1F600}".repeat(TEXT_MAX);
        let clipped = clip_text(&long).unwrap();
        assert_eq!(clipped.chars().count(), TEXT_MAX + 3);
        assert!(clipped.ends_with("..."));

        let summary = one_line(&"\u{00e9} ".repeat(400), SUMMARY_MAX);
        assert!(summary.chars().count() <= SUMMARY_MAX + 3);
        assert!(summary.ends_with("\u{00e9}..."));

        let result = clip_lines(&"\u{4e2d}".repeat(1000));
        assert_eq!(result.chars().count(), RESULT_MAX + 3);

        let many = (0..50)
            .map(|i| format!("line {i}"))
            .collect::<Vec<_>>()
            .join("\n");
        let result = clip_lines(&many);
        assert_eq!(result.lines().count(), RESULT_LINES + 1);
        assert!(result.starts_with("line 0\nline 1"));
        assert!(result.ends_with("line 19\n..."));

        assert_eq!(clip_text("  \n "), None);
        assert_eq!(one_line("  a\n\tb  c ", 10), "a b c");
    }

    #[test]
    fn codex_messages_and_calls() {
        let item =
            |payload: Value| json!({"timestamp": "t", "type": "response_item", "payload": payload});
        let bytes = jsonl(&[
            json!({"type": "session_meta", "payload": {"id": "s"}}),
            item(
                json!({"type": "message", "role": "developer", "content": [{"type": "input_text", "text": "rules"}]}),
            ),
            item(
                json!({"type": "message", "role": "user", "content": [{"type": "input_text", "text": "<environment_context>\n  <cwd>/x</cwd>\n</environment_context>"}]}),
            ),
            item(
                json!({"type": "message", "role": "user", "content": [{"type": "input_text", "text": "# AGENTS.md instructions for /x\n\n<INSTRUCTIONS>be nice</INSTRUCTIONS>"}, {"type": "input_text", "text": "List the files"}]}),
            ),
            json!({"type": "event_msg", "payload": {"type": "user_message", "message": "List the files"}}),
            json!({"type": "turn_context", "payload": {"cwd": "/x"}}),
            item(json!({"type": "reasoning", "summary": [], "encrypted_content": "zz"})),
            item(
                json!({"type": "function_call", "name": "shell", "arguments": "{\"command\":[\"bash\",\"-lc\",\"ls -la\"]}", "call_id": "c1"}),
            ),
            item(
                json!({"type": "function_call_output", "call_id": "c1", "output": "{\"output\":\"a\\nb\",\"metadata\":{\"exit_code\":0}}"}),
            ),
            item(
                json!({"type": "function_call", "name": "exec_command", "arguments": "{\"cmd\":\"false\"}", "call_id": "c2"}),
            ),
            item(
                json!({"type": "function_call_output", "call_id": "c2", "output": "Exit code: 1\nWall time: 0.1 seconds\nOutput:\n"}),
            ),
            item(
                json!({"type": "custom_tool_call", "name": "apply_patch", "input": "*** Begin Patch\n*** Update File: src/a.rs\n@@\n-x\n+y\n*** End Patch", "call_id": "c3"}),
            ),
            item(
                json!({"type": "custom_tool_call_output", "call_id": "c3", "output": [{"type": "input_text", "text": "Success"}]}),
            ),
            json!({"type": "event_msg", "payload": {"type": "agent_message", "message": "Here are the files."}}),
            item(
                json!({"type": "message", "role": "assistant", "content": [{"type": "output_text", "text": "Here are the files."}]}),
            ),
            json!({"type": "event_msg", "payload": {"type": "turn_aborted", "reason": "interrupted"}}),
        ]);
        let items = parse(ChatAgent::Codex, &bytes, false, 100);
        assert_eq!(
            items,
            vec![
                user("List the files"),
                ChatItem::Tool {
                    name: "shell".into(),
                    summary: "ls -la".into(),
                    result: Some("a\nb".into()),
                    error: false,
                },
                ChatItem::Tool {
                    name: "exec_command".into(),
                    summary: "false".into(),
                    result: Some("Exit code: 1\nWall time: 0.1 seconds\nOutput:".into()),
                    error: true,
                },
                ChatItem::Tool {
                    name: "apply_patch".into(),
                    summary: "src/a.rs".into(),
                    result: Some("Success".into()),
                    error: false,
                },
                assistant("Here are the files."),
                ChatItem::Notice {
                    text: "Interrupted".into()
                },
            ]
        );
    }

    #[test]
    fn codex_legacy_unwrapped_items() {
        let bytes = jsonl(&[
            json!({"id": "s", "timestamp": "t"}),
            json!({"type": "message", "role": "user", "content": [{"type": "input_text", "text": "hello"}]}),
            json!({"type": "message", "role": "assistant", "content": [{"type": "output_text", "text": "hi"}]}),
        ]);
        assert_eq!(
            parse(ChatAgent::Codex, &bytes, false, 10),
            vec![user("hello"), assistant("hi")]
        );
    }

    fn write_file(path: &Path, bytes: &[u8]) {
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::write(path, bytes).unwrap();
    }

    #[test]
    fn allowed_path_rules() {
        let dir = tempfile::tempdir().unwrap();
        let home = dir.path().join("home");
        let projects = home.join(".claude").join("projects");
        let good = projects.join("p").join("s.jsonl");
        write_file(&good, b"{}\n");
        let outside = dir.path().join("elsewhere").join("s.jsonl");
        write_file(&outside, b"{}\n");
        let not_jsonl = projects.join("p").join("s.json");
        write_file(&not_jsonl, b"{}\n");
        let folder = projects.join("p").join("d.jsonl");
        std::fs::create_dir_all(&folder).unwrap();

        let check = |path: &Path| allowed_path(ChatAgent::Claude, path, &home, None, None);
        assert_eq!(check(&good), Some(good.canonicalize().unwrap()));
        assert_eq!(check(&outside), None);
        assert_eq!(check(&not_jsonl), None);
        assert_eq!(check(&folder), None);
        assert_eq!(check(&projects.join("p").join("missing.jsonl")), None);
        assert_eq!(
            check(
                &projects
                    .join("..")
                    .join("..")
                    .join("..")
                    .join("elsewhere")
                    .join("s.jsonl")
            ),
            None
        );
        assert_eq!(check(Path::new("relative/s.jsonl")), None);
        assert_eq!(
            allowed_path(ChatAgent::Codex, &good, &home, None, None),
            None
        );

        let config = dir.path().join("config");
        let custom = config.join("projects").join("q").join("t.jsonl");
        write_file(&custom, b"{}\n");
        assert_eq!(check(&custom), None);
        assert_eq!(
            allowed_path(ChatAgent::Claude, &custom, &home, Some(&config), None),
            Some(custom.canonicalize().unwrap())
        );
        assert_eq!(
            allowed_path(ChatAgent::Claude, &good, &home, Some(&config), None),
            Some(good.canonicalize().unwrap())
        );

        let rollout = home
            .join(".codex")
            .join("sessions")
            .join("2026")
            .join("rollout-1.jsonl");
        write_file(&rollout, b"{}\n");
        assert_eq!(
            allowed_path(ChatAgent::Codex, &rollout, &home, None, None),
            Some(rollout.canonicalize().unwrap())
        );
        assert_eq!(
            allowed_path(ChatAgent::Claude, &rollout, &home, None, None),
            None
        );

        #[cfg(unix)]
        {
            let link = projects.join("p").join("link.jsonl");
            std::os::unix::fs::symlink(&outside, &link).unwrap();
            assert_eq!(check(&link), None);
            let inner = projects.join("p").join("inner.jsonl");
            std::os::unix::fs::symlink(&good, &inner).unwrap();
            assert_eq!(check(&inner), Some(good.canonicalize().unwrap()));
        }
    }

    #[test]
    fn read_tail_and_version() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("s.jsonl");
        let lines: Vec<Value> = (0..20)
            .map(|i| claude_user_line(json!(format!("message number {i}"))))
            .collect();
        let bytes = jsonl(&lines);
        write_file(&path, &bytes);

        let full = read(ChatAgent::Claude, &path, 1 << 20, 100).unwrap();
        assert!(!full.truncated);
        assert_eq!(full.items.len(), 20);
        assert_eq!(full.version, version(&path).unwrap());
        assert!(full.version.starts_with(&format!("{}-", bytes.len())));

        let line_len = bytes.len() / 20;
        let tail = read(ChatAgent::Claude, &path, (line_len * 3 + 5) as u64, 100).unwrap();
        assert!(tail.truncated);
        assert_eq!(
            tail.items,
            vec![
                user("message number 17"),
                user("message number 18"),
                user("message number 19")
            ]
        );

        let last_two = jsonl(&lines[18..]).len() as u64;
        let exact = read(ChatAgent::Claude, &path, last_two, 100).unwrap();
        assert!(exact.truncated);
        assert_eq!(
            exact.items,
            vec![user("message number 18"), user("message number 19")]
        );

        let limited = read(ChatAgent::Claude, &path, 1 << 20, 4).unwrap();
        assert!(limited.truncated);
        assert_eq!(limited.items.len(), 4);

        let before = version(&path).unwrap();
        let mut file = std::fs::OpenOptions::new()
            .append(true)
            .open(&path)
            .unwrap();
        file.write_all(&jsonl(&[claude_user_line(json!("later"))]))
            .unwrap();
        drop(file);
        assert_ne!(version(&path).unwrap(), before);
        let after = read(ChatAgent::Claude, &path, 1 << 20, 100).unwrap();
        assert_eq!(after.items.last(), Some(&user("later")));

        let empty = dir.path().join("e.jsonl");
        write_file(&empty, b"");
        let view = read(ChatAgent::Claude, &empty, 0, 10).unwrap();
        assert!(view.items.is_empty() && !view.truncated);
        assert_eq!(
            serde_json::to_value(&view).unwrap(),
            json!({"items": [], "version": view.version, "truncated": false})
        );
    }
}
