use serde_json::{Value, json};
use std::collections::HashSet;

fn tool_name(part: &Value) -> Option<&str> {
    let kind = part["type"].as_str()?;
    if kind == "dynamic-tool" {
        part["toolName"].as_str()
    } else {
        kind.strip_prefix("tool-")
    }
}

fn size(part: &Value) -> usize {
    if part["type"] == "text" {
        part["text"]
            .as_str()
            .map_or(0, |s| s.encode_utf16().count())
    } else if tool_name(part).is_some() {
        ["input", "output"]
            .iter()
            .filter_map(|k| part.get(k))
            .map(|v| v.to_string().encode_utf16().count())
            .sum()
    } else {
        64
    }
}

fn parts(message: &Value) -> &[Value] {
    message["parts"].as_array().map_or(&[], Vec::as_slice)
}

fn elide(part: &mut Value) -> bool {
    if !part.get("output").is_some_and(|v| v["__elided"] != true) {
        return false;
    }
    part["output"] = json!({"type":"text","value":"[elided to save context — see prior tool call in history]","__elided":true});
    true
}

/// The SDK stores all steps in one assistant message. A tool result belongs
/// between its call and the next assistant step, including after migration.
fn split_steps(messages: &mut Vec<Value>) {
    if !messages
        .iter()
        .any(|m| m["role"] == "assistant" && parts(m).iter().any(|p| p["type"] == "step-start"))
    {
        return;
    }
    let mut split = Vec::with_capacity(messages.len());
    for mut message in std::mem::take(messages) {
        if message["role"] != "assistant"
            || !parts(&message).iter().any(|p| p["type"] == "step-start")
        {
            split.push(message);
            continue;
        }
        let mut step = Vec::new();
        for part in std::mem::take(message["parts"].as_array_mut().unwrap()) {
            if part["type"] != "step-start" {
                step.push(part);
            } else if !step.is_empty() {
                let mut prior = message.clone();
                prior["parts"] = Value::Array(std::mem::take(&mut step));
                split.push(prior);
            }
        }
        if !step.is_empty() {
            message["parts"] = Value::Array(step);
            split.push(message);
        }
    }
    *messages = split;
}

fn has_results(message: &Value) -> bool {
    parts(message).iter().any(|p| {
        tool_name(p).is_some()
            && matches!(
                p["state"].as_str(),
                Some("output-available" | "output-error" | "output-denied")
            )
    })
}

/// Works on the outgoing copy. Durable history retains signatures and full tool output.
pub fn prepare_history(messages: &mut Vec<Value>, keeps_reasoning: bool, limit: u64) -> usize {
    split_steps(messages);
    let last_has_results = messages.last().is_some_and(has_results);
    let last = messages.len().saturating_sub(1);
    messages.retain_mut({
        let mut index = 0;
        move |m| {
            let preserve = keeps_reasoning || (index == last && !last_has_results);
            index += 1;
            if let Some(parts) = m.get_mut("parts").and_then(Value::as_array_mut) {
                if !preserve {
                    parts.retain(|p| p["type"] != "reasoning");
                }
                !parts.is_empty()
            } else {
                false
            }
        }
    });
    let mut bytes: usize = messages.iter().flat_map(parts).map(size).sum();
    let threshold = |percent: u64| (limit.saturating_mul(4).saturating_mul(percent) / 100) as usize;
    if bytes < threshold(55) {
        return 0;
    }
    let mut superseded = HashSet::new();
    let mut stale = false;
    for message in messages.iter_mut().rev() {
        for part in message["parts"].as_array_mut().into_iter().flatten().rev() {
            let Some(path) = part["input"]["path"].as_str() else {
                continue;
            };
            let output = &part["output"];
            if part["state"] != "output-available" || output.get("error").is_some() {
                continue;
            }
            match tool_name(part) {
                Some("read_file") => {
                    if superseded.contains(path) {
                        stale |= elide(part);
                    } else if output["content"].is_string()
                        && output.get("start_line").is_none()
                        && output["truncated"] != true
                    {
                        superseded.insert(path.to_owned());
                    }
                }
                Some("edit" | "multi_edit" | "write_file" | "create_directory")
                    if output["queued_for_plan_review"] != true =>
                {
                    superseded.insert(path.to_owned());
                }
                _ => {}
            }
        }
    }
    if stale {
        bytes = messages.iter().flat_map(parts).map(size).sum();
    }
    let mut dropped = usize::from(stale);
    if bytes < threshold(70) {
        return dropped;
    }
    // Each assistant step with tool results becomes two model messages.
    let mut tail = 0;
    let stop = messages
        .iter()
        .rposition(|m| {
            if tail >= 24 {
                return true;
            }
            tail += if has_results(m) { 2 } else { 1 };
            false
        })
        .map_or(0, |index| index + 1);
    for message in &mut messages[..stop] {
        if message["role"] == "system" {
            continue;
        }
        let mut touched = false;
        for p in message["parts"].as_array_mut().into_iter().flatten() {
            if tool_name(p).is_some() {
                let before = size(p);
                if elide(p) {
                    bytes = bytes - before + size(p);
                    touched = true;
                }
            }
        }
        if touched {
            dropped += 1;
        }
        if bytes < threshold(60) {
            break;
        }
    }
    dropped
}
