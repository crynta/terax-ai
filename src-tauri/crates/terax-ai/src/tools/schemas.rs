use super::subagent_allowed;
use serde_json::{Value, json};

fn definition(name: &str, description: &str, properties: Value, required: &[&str]) -> Value {
    json!({
        "name": name,
        "description": description,
        "parameters": {"type": "object", "properties": properties, "required": required},
    })
}

fn integer(min: u64, max: u64) -> Value {
    json!({"type":"integer","minimum":min,"maximum":max})
}

pub fn definitions(read_only: bool) -> Vec<Value> {
    let text = json!({"type":"string"});
    let path = json!({"type":"string","description":"Absolute path, or relative to the active terminal cwd."});
    let edit = json!({"old_string":text,"new_string":text,"replace_all":{"type":"boolean"}});
    let nonempty = json!({"type":"string","minLength":1});
    let handle = integer(0, u32::MAX.into());
    let tools = vec![
        definition(
            "read_file",
            "Read a UTF-8 text file. Defaults to the first 2000 lines, capped at 25,600 UTF-16 code units. Use the offset and byte_offset in next to continue, or offset and limit for line ranges. byte_offset counts UTF-8 bytes within the starting line. Refuses binary, oversized, and sensitive files. Repeated full reads can return unchanged.",
            json!({"path":path,"offset":integer(0, u64::MAX),"byte_offset":integer(0,u64::MAX),"limit":integer(1,10000)}),
            &["path"],
        ),
        definition(
            "list_directory",
            "List immediate entries in a directory. Hidden entries are omitted.",
            json!({"path":path}),
            &["path"],
        ),
        definition(
            "grep",
            "Search file contents using a Rust regular expression. Honors .gitignore. Defaults to 30 results and clips long lines to 160 characters. Root defaults to workspace root, then active cwd.",
            json!({"pattern":text,"root":path,"glob":{"type":"array","items":text},"case_insensitive":{"type":"boolean"},"max_results":integer(1,500)}),
            &["pattern"],
        ),
        definition(
            "glob",
            "Find files by globset pattern over relative paths (for example **/*.ts). Honors .gitignore. Root defaults to workspace root, then active cwd.",
            json!({"pattern":text,"root":path,"max_results":integer(1,2000)}),
            &["pattern"],
        ),
        definition(
            "write_file",
            "Create or overwrite a file after approval. Prefer edit or multi_edit for targeted changes.",
            json!({"path":path,"content":text}),
            &["path", "content"],
        ),
        definition(
            "edit",
            "Replace an exact string in a file after approval. Requires read_file first and a unique old_string unless replace_all is true.",
            json!({"path":path,"old_string":text,"new_string":text,"replace_all":{"type":"boolean"}}),
            &["path", "old_string", "new_string"],
        ),
        definition(
            "multi_edit",
            "Apply sequential replacements to one file atomically after approval. Requires read_file first. Any missing or ambiguous match aborts the batch.",
            json!({"path":path,"edits":{"type":"array","minItems":1,"items":{"type":"object","properties":edit,"required":["old_string","new_string"]}}}),
            &["path", "edits"],
        ),
        definition(
            "create_directory",
            "Create a directory and missing parents after approval.",
            json!({"path":path}),
            &["path"],
        ),
        definition(
            "bash_run",
            "Run a short foreground shell command after approval. Cwd persists within the agent shell session. Use bash_background for long-running tasks and avoid interactive programs.",
            json!({"command":text,"timeout_secs":integer(1,300)}),
            &["command"],
        ),
        definition(
            "bash_background",
            "Start a background process after approval. Read its ring buffer with bash_logs and stop it with bash_kill.",
            json!({"command":text,"cwd":{"type":["string","null"]}}),
            &["command"],
        ),
        definition(
            "bash_logs",
            "Read background output. Use next_offset from the prior response as since_offset to tail incrementally.",
            json!({"handle":handle,"since_offset":integer(0,u64::MAX)}),
            &["handle"],
        ),
        definition(
            "bash_list",
            "List running and exited background processes. Always check for an existing matching process before starting one.",
            json!({}),
            &[],
        ),
        definition(
            "bash_kill",
            "Stop a background process by handle. Idempotent if unknown or exited.",
            json!({"handle":handle}),
            &["handle"],
        ),
        definition(
            "suggest_command",
            "Propose a single command for the user to insert at the terminal prompt without executing.",
            json!({"command":text,"explanation":text}),
            &["command"],
        ),
        definition(
            "get_terminal_output",
            "Return the active terminal's scrollback tail. Defaults to 80 lines and refuses terminals in Privacy mode.",
            json!({"lines":integer(1,2000)}),
            &[],
        ),
        definition(
            "open_preview",
            "Open an in-app preview of a localhost development server. Use a full HTTP or HTTPS loopback URL.",
            json!({"url":{"type":"string","format":"uri"}}),
            &["url"],
        ),
        definition(
            "spawn_coding_agent",
            "Start a Claude Code agent bound to this session after approval. Provide a self-contained prompt. Use send_to_agent if a managed agent is already active.",
            json!({"prompt":nonempty}),
            &["prompt"],
        ),
        definition(
            "send_to_agent",
            "Send a follow-up instruction to the managed agent after approval. Read its latest output first.",
            json!({"instruction":nonempty}),
            &["instruction"],
        ),
        definition(
            "read_agent_output",
            "Inspect the managed agent's state, round limits, and terminal output. Defaults to 120 lines.",
            json!({"lines":integer(1,400)}),
            &[],
        ),
        definition(
            "run_subagent",
            "Delegate a self-contained read-only investigation to an isolated subagent with fresh history. Choose explore to trace the codebase, code-review to review changes, security for a defensive audit, or general for other read-only research.",
            json!({"type":{"type":"string","enum":["explore","code-review","security","general"]},"prompt":text,"description":text}),
            &["type", "prompt"],
        ),
        definition(
            "todo_write",
            "Replace the full task list. Reuse item IDs across calls and keep at most one item in progress.",
            json!({"todos":{"type":"array","items":{"type":"object","properties":{"id":text,"title":nonempty,"description":text,"status":{"type":"string","enum":["pending","in_progress","completed"]}},"required":["title","status"]}}}),
            &["todos"],
        ),
    ];
    tools
        .into_iter()
        .filter(|tool| !read_only || tool["name"].as_str().is_some_and(subagent_allowed))
        .collect()
}
