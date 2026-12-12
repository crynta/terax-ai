use serde::Deserialize;
use serde_json::{Value, json};

mod compact;
pub use compact::prepare_history;

pub const PLAN: &str = include_str!("plan_mode_prompt.txt");

pub fn system(
    model: &str,
    memory: Option<&str>,
    persona: Option<(&str, &str)>,
    instructions: &str,
) -> String {
    let base = match model {
        "gpt-5.4-nano"
        | "gpt-4.1-mini"
        | "claude-haiku-4-5"
        | "gemini-2.5-flash"
        | "gemini-3-flash-preview"
        | "deepseek-flash"
        | "gpt-oss-120b"
        | "openai/gpt-oss-20b"
        | "openai/gpt-oss-120b"
        | "qwen/qwen3.8-27b"
        | "llama3.3-70b"
        | "llama-3.3-70b-versatile"
        | "qwen-3-32b"
        | "grok-build-0.1" => include_str!("system_prompt_lite.txt"),
        _ => include_str!("system_prompt.txt"),
    };
    let mut prompt = base.trim_end().to_string();
    for (title, content) in [
        ("PROJECT — TERAX.md".into(), memory.unwrap_or("")),
        (
            format!("ACTIVE AGENT — {}", persona.map_or("", |p| p.0)),
            persona.map_or("", |p| p.1),
        ),
        (
            "USER CUSTOM INSTRUCTIONS — follow unless they conflict with safety rules above".into(),
            instructions,
        ),
    ] {
        if !content.trim().is_empty() {
            prompt.push_str(&format!("\n\n## {title}\n{}", content.trim()));
        }
    }
    prompt
}

pub fn subagent(kind: &str) -> Result<&'static str, String> {
    match kind {
        "explore" => Ok(include_str!("explore.txt")),
        "security" => Ok(include_str!("security.txt")),
        "code-review" => Ok(include_str!("code-review.txt")),
        "general" => Ok(include_str!("general.txt")),
        _ => Err("unknown subagent type".into()),
    }
}

#[derive(Default, Deserialize, specta::Type)]
#[serde(rename_all = "camelCase", default)]
pub struct Environment {
    pub workspace_root: Option<String>,
    pub cwd: Option<String>,
    pub active_file: Option<String>,
    pub terminal_private: bool,
}

impl Environment {
    pub fn inject(&self, messages: &mut [Value]) {
        let mut lines = vec![];
        for (key, value) in [
            ("workspace_root", &self.workspace_root),
            ("active_terminal_cwd", &self.cwd),
            ("active_file", &self.active_file),
        ] {
            if let Some(value) = value.as_deref().filter(|s| !s.is_empty()) {
                lines.push(format!("{key}: {value}"));
            }
        }
        if self.terminal_private {
            lines.push("active_terminal_mode: private".into());
        }
        if lines.is_empty() {
            return;
        }
        if let Some(parts) = messages
            .iter_mut()
            .rev()
            .find(|m| m["role"] == "user")
            .and_then(|m| m.get_mut("parts"))
            .and_then(Value::as_array_mut)
        {
            let block = format!("<env>\n{}\n</env>", lines.join("\n"));
            if let Some(text) = parts.iter_mut().find(|p| p["type"] == "text") {
                text["text"] = format!("{block}\n\n{}", text["text"].as_str().unwrap_or("")).into();
            } else {
                parts.insert(0, json!({"type":"text","text":block}));
            }
        }
    }
}

#[derive(Deserialize, specta::Type)]
#[serde(
    tag = "kind",
    rename_all = "camelCase",
    rename_all_fields = "camelCase"
)]
pub enum Attachment {
    Selection {
        source: SelectionSource,
        text: String,
    },
    Text {
        name: String,
        media_type: String,
        text: String,
    },
    Image {
        name: String,
        media_type: String,
        url: String,
    },
}

#[derive(Deserialize, specta::Type)]
#[serde(rename_all = "lowercase")]
pub enum SelectionSource {
    Terminal,
    Editor,
}

pub fn user_message(id: String, text: &str, attachments: Vec<Attachment>) -> Result<Value, String> {
    let (mut selections, mut files, mut images) = (vec![], vec![], vec![]);
    for attachment in attachments {
        match attachment {
            Attachment::Selection { source, text } => {
                let source = match source {
                    SelectionSource::Editor => "editor",
                    SelectionSource::Terminal => "terminal",
                };
                selections.push(format!(
                    "<selection source=\"{source}\">\n{text}\n</selection>"
                ));
            }
            Attachment::Text {
                name,
                media_type,
                text,
            } => files.push(format!(
                "<file name=\"{name}\" mediaType=\"{media_type}\">\n{text}\n</file>"
            )),
            Attachment::Image {
                name,
                media_type,
                url,
            } => {
                if !media_type.starts_with("image/")
                    || !url.starts_with(&format!("data:{media_type};base64,"))
                {
                    return Err("image attachment requires inline image data".into());
                }
                images
                    .push(json!({"type":"file","mediaType":media_type,"filename":name,"url":url}));
            }
        }
    }
    selections.extend(files);
    if !text.trim().is_empty() {
        selections.push(text.trim().into());
    }
    let mut parts = vec![];
    if !selections.is_empty() {
        parts.push(json!({"type":"text","text":selections.join("\n\n")}));
    }
    parts.extend(images);
    if parts.is_empty() {
        return Err("empty assistant request".into());
    }
    Ok(json!({"role":"user","id":id,"parts":parts}))
}

#[cfg(test)]
mod tests;
