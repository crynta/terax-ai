use std::{collections::HashSet, sync::OnceLock};

use regex::Regex;
use serde_json::Value;

use super::storage;

pub(super) async fn expand(app: &tauri::AppHandle, text: String) -> Result<String, String> {
    let text = command(text)?;
    if !text.contains('#') {
        return Ok(text);
    }
    Ok(expand_snippets(
        &text,
        &storage::ai_snippets_load(app.clone()).await?,
    ))
}

fn command(text: String) -> Result<String, String> {
    let trimmed = text.trim();
    let Some(command) = trimmed.strip_prefix(['#', '/']) else {
        return Ok(text);
    };
    let (name, args) = command
        .split_once(char::is_whitespace)
        .unwrap_or((command, ""));
    let prompt = match name {
        "init" => include_str!("prompts/init.txt").trim().to_owned(),
        "claude-code" if !args.trim().is_empty() => include_str!("prompts/managed.txt")
            .trim()
            .replace("{request}", args.trim()),
        "claude-code" => return Err("Usage: /claude-code <request>".to_owned()),
        _ => return Ok(text),
    };
    Ok(format!("<terax-command name=\"{name}\" />\n\n{prompt}"))
}

fn expand_snippets(text: &str, snippets: &[Value]) -> String {
    static TOKENS: OnceLock<Regex> = OnceLock::new();
    let tokens = TOKENS.get_or_init(|| Regex::new(r"(?i)(^|\s)#([a-z0-9][a-z0-9-]*)\b").unwrap());
    let mut blocks = Vec::new();
    let mut seen = HashSet::new();
    let body = tokens.replace_all(text, |capture: &regex::Captures<'_>| {
        let selected = snippets.iter().find(|s| {
            s["handle"]
                .as_str()
                .is_some_and(|h| h.eq_ignore_ascii_case(&capture[2]))
        });
        let Some((handle, content)) =
            selected.and_then(|s| Some((s["handle"].as_str()?, s["content"].as_str()?)))
        else {
            return capture[0].to_owned();
        };
        if seen.insert(handle) {
            blocks.push(format!(
                "<snippet name=\"{handle}\">\n{content}\n</snippet>"
            ));
        }
        capture[1].to_owned()
    });
    if !body.trim().is_empty() {
        blocks.push(body.trim().to_owned());
    }
    blocks.join("\n\n")
}

#[cfg(test)]
#[path = "tests/composer.rs"]
mod tests;
