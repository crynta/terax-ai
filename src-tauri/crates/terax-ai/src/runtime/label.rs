use serde_json::Value;

fn clipped(text: &str, max: usize) -> String {
    if text.encode_utf16().count() <= max {
        return text.to_string();
    }
    let mut remaining = max - 1;
    let mut out: String = text
        .chars()
        .take_while(|c| {
            if c.len_utf16() > remaining {
                return false;
            }
            remaining -= c.len_utf16();
            true
        })
        .collect();
    out.push('…');
    out
}

pub(super) fn step_label(parts: &[Value]) -> Option<String> {
    if let Some((name, input)) = parts
        .iter()
        .rev()
        .find_map(|p| super::tool_name(p).map(|name| (name, &p["input"])))
    {
        let path = input["path"]
            .as_str()
            .unwrap_or("")
            .rsplit(['/', '\\'])
            .next()
            .unwrap_or("");
        let pattern = || clipped(input["pattern"].as_str().unwrap_or(""), 40);
        let command = || clipped(input["command"].as_str().unwrap_or(""), 60);
        return Some(match name {
            "read_file" => format!("Reading {path}"),
            "list_directory" => format!("Listing {path}"),
            "grep" => format!("Grepping {}", pattern()),
            "glob" => format!("Globbing {}", pattern()),
            "edit" | "multi_edit" => format!("Editing {path}"),
            "write_file" => format!("Writing {path}"),
            "create_directory" => format!("Creating {path}"),
            "bash_run" => format!("Running {}", command()),
            "bash_background" => format!("Spawning {}", command()),
            "bash_logs" => "Reading logs".into(),
            "bash_list" => "Listing background processes".into(),
            "bash_kill" => "Stopping background process".into(),
            "suggest_command" => format!("Suggesting {}", command()),
            "todo_write" => format!(
                "Updating plan ({} items)",
                input["todos"].as_array().map_or(0, Vec::len)
            ),
            "run_subagent" => format!(
                "Spawning {} subagent",
                input["type"].as_str().unwrap_or("subagent")
            ),
            _ => format!("Calling {name}"),
        });
    }
    parts
        .iter()
        .any(|p| p["type"] == "text" && p["text"].as_str().is_some_and(|t| !t.is_empty()))
        .then(|| "Writing".into())
}
