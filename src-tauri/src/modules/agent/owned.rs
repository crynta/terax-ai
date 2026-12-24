//! Exact configurations emitted by Terax; never infer ownership from a substring.
//! Historical generators: b021c071, 89e399a4, 1b877c39, 73fda1ae, 1bfe961c.
use super::*;

pub(super) fn group(spec: &AgentSpec, event: &EventSpec, value: &Value) -> bool {
    for windows in [false, true] {
        let current = hook_group(spec, event, windows);
        if value == &current || value == &setup::reviewed_group(spec, event, windows) {
            return true;
        }
        // Permission timeout was 660 before the decision limit became 900.
        if event.event == "PermissionRequest" {
            let mut old = current.clone();
            old["hooks"][0]["timeout"] = json!(660);
            if value == &old {
                return true;
            }
        }
        // Tool hooks were synchronous in the first CLI-hook installer.
        if event.background {
            let mut old = current;
            old["hooks"][0].as_object_mut().unwrap().remove("async");
            if value == &old {
                return true;
            }
        }
    }
    let marker = match (spec.agent, event.event) {
        ("claude" | "codex", "UserPromptSubmit") | ("gemini", "BeforeAgent") => "working",
        ("claude" | "gemini", "Notification") | ("codex", "PermissionRequest") => "attention",
        ("claude" | "codex", "Stop") | ("gemini", "AfterAgent") => "finished",
        _ => return false,
    };
    let command = if spec.agent == "claude" {
        format!(
            r#"[ -n "$TERAX_TERMINAL" ] && printf '{{"terminalSequence":"\\u001b]777;notify;Terax;{marker}\\u0007"}}' || true"#
        )
    } else {
        format!(
            r#"[ -n "$TERAX_TERMINAL" ] && printf '\033]777;notify;Terax;{};{marker}\007' > /dev/tty; printf '{{}}'"#,
            spec.agent
        )
    };
    let wrap = |command: String| {
        let mut group = json!({"hooks":[{"type":"command","command":command}]});
        if spec.style == Style::Gemini {
            group["matcher"] = json!("*");
        }
        group
    };
    if value == &wrap(command) {
        return true;
    }
    // Pre-terminalSequence Claude form retained in b021c071's migration fixture.
    if spec.agent == "claude" && event.event == "Notification" && value == &wrap(
        r#"[ -n "$TERAX_TERMINAL" ] && printf '\033]777;terax;notify\033\\' > /dev/tty || true"#.into()) {
        return true;
    }
    // Windows OSC helper used a variable installation path. Accept the exact
    // generated grammar, including the executable basename, with no suffix code.
    if spec.agent != "claude" {
        if let Some(command) = value.pointer("/hooks/0/command").and_then(Value::as_str) {
            let suffix = format!("\" __terax_notify {} {marker}", spec.agent);
            if let Some(path) = command
                .strip_prefix('"')
                .and_then(|s| s.strip_suffix(&suffix))
            {
                let base = path.rsplit(['/', '\\']).next();
                if base == Some("terax.exe")
                    && !path.contains(['"', '\r', '\n'])
                    && value == &wrap(command.into())
                {
                    return true;
                }
            }
        }
    }
    false
}
