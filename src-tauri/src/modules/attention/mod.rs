use super::state_stream::StateStream;
use serde::{Deserialize, Serialize};
use specta::Type;
use std::time::{Instant, SystemTime, UNIX_EPOCH};
use tauri::{Manager, Webview};
mod flags;
mod ledger;
mod service;
mod sources;
use ledger::*;
pub(crate) use service::Service;
pub(super) use sources::subject;

pub(super) fn now() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_millis() as u64
}

pub const TOPIC: &str = "attention";

#[derive(Serialize, Type, Default)]
#[serde(rename_all = "camelCase")]
pub struct Attention {
    seq: u64,
    away_since: Option<u64>,
    needs_count: usize,
    lines: Vec<AttentionLine>,
    working: Vec<AttentionWorking>,
    quiet: Vec<String>,
    unchecked: Vec<String>,
}

#[derive(Serialize, Type)]
pub struct AttentionWorking {
    key: String,
    name: String,
    since: u64,
}

#[derive(Serialize, Type, Clone)]
#[serde(rename_all = "camelCase")]
pub struct AttentionLine {
    id: String,
    project_root: String,
    subject: String,
    group: AttentionGroup,
    kind: AttentionKind,
    version: u64,
    at: u64,
    text: String,
    says: AttentionSource,
    clauses: Vec<AttentionClause>,
    target: AttentionTarget,
    /// The open tab of this session, null until it is checked.
    tab_id: Option<u32>,
    since_seen: u64,
    /// Its flags are muted.
    muted: bool,
}

#[derive(Serialize, Type, Clone)]
pub struct AttentionClause {
    kind: AttentionKind,
    at: u64,
    text: String,
    says: AttentionSource,
}

#[derive(Serialize, Type, Clone, Debug, PartialEq, Eq, PartialOrd, Ord)]
#[serde(rename_all = "camelCase")]
pub enum AttentionGroup {
    Needs,
    New,
}

#[derive(Serialize, Deserialize, Type, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Debug)]
#[serde(rename_all = "camelCase")]
pub enum AttentionKind {
    Approval,
    Question,
    Failed,
    Lost,
    Undelivered,
    Orphan,
    NeedsYou,
    Ready,
    Finished,
    WorkersBack,
}

#[derive(Serialize, Type, Clone)]
#[serde(rename_all = "camelCase")]
pub enum AttentionSource {
    Provider,
    Agent,
}

#[derive(Serialize, Type, Clone, PartialEq, Eq)]
#[serde(
    tag = "kind",
    rename_all = "camelCase",
    rename_all_fields = "camelCase"
)]
pub enum AttentionTarget {
    Pane {
        tab_id: u32,
        leaf_id: u32,
        pty_id: u32,
    },
    Agent {
        agent: String,
    },
    Prompt {
        agent: String,
        prompt: String,
    },
    Session {
        key: String,
    },
    BackgroundConsent {
        request: String,
        name: String,
    },
}

#[derive(Deserialize, Type)]
#[serde(
    tag = "kind",
    rename_all = "camelCase",
    rename_all_fields = "camelCase",
    deny_unknown_fields
)]
pub enum AttentionScope {
    All,
    Project { project_root: String },
    Line { id: String },
}

#[tauri::command]
#[specta::specta]
pub async fn attention_seen(webview: Webview, id: String, version: u64) -> Result<(), String> {
    change(webview, move |l| {
        l.seen(id, version);
        Ok(())
    })
    .await
}
#[tauri::command]
#[specta::specta]
pub async fn attention_skip(
    webview: Webview,
    scope: AttentionScope,
    seq: u64,
) -> Result<Option<u64>, String> {
    change(webview, move |l| Ok(l.skip(scope, seq, Instant::now()))).await
}
#[tauri::command]
#[specta::specta]
pub async fn attention_undo(webview: Webview, token: u64) -> Result<(), String> {
    change(webview, move |l| l.undo(token, Instant::now())).await
}
#[tauri::command]
#[specta::specta]
pub async fn attention_dismiss(webview: Webview, id: String) -> Result<(), String> {
    change(webview, move |l| l.dismiss(id)).await
}
#[tauri::command]
#[specta::specta]
pub async fn attention_mute(webview: Webview, subject: String, muted: bool) -> Result<(), String> {
    change(webview, move |l| l.mute(subject, muted, now())).await
}

async fn change<T: Send + 'static>(
    webview: Webview,
    action: impl FnOnce(&mut Ledger) -> Result<T, String> + Send + 'static,
) -> Result<T, String> {
    if webview.label() != "main" {
        return Err("Main window only".into());
    }
    let app = webview.app_handle().clone();
    tauri::async_runtime::spawn_blocking(move || {
        let stream = app.state::<StateStream>();
        let result = stream.attention_update(action)?;
        stream.attention.flush()?;
        Ok(result)
    })
    .await
    .map_err(|_| "Attention unavailable")?
}

pub(super) fn preserve_prompt(quitting: bool, attach: bool, live_job: bool) -> bool {
    quitting || attach || live_job
}

// These observations only retain an unchecked prompt; they never grant authority.
#[cfg(unix)]
pub(crate) fn attach_process(pid: u32) -> bool {
    use std::process::{Command, Stdio};
    let mut cmd = Command::new("/bin/ps");
    cmd.args(["-p", &pid.to_string(), "-o", "comm=,args="])
        .stdin(Stdio::null());
    crate::modules::proc::capture::run(
        &mut cmd,
        std::time::Duration::from_millis(250),
        crate::modules::proc::capture::Limits {
            stdout: 4096,
            stderr: 256,
            stop_on_stdout_cap: true,
        },
    )
    .is_ok_and(|out| !out.timed_out && attach_command(&String::from_utf8_lossy(&out.stdout)))
}
#[cfg(any(unix, test))]
fn attach_command(text: &str) -> bool {
    let mut words = text.split_whitespace();
    let executable = words.next().unwrap_or_default();
    let command = words.next().unwrap_or_default();
    std::path::Path::new(executable)
        .file_name()
        .is_some_and(|n| n == "claude")
        && std::path::Path::new(command)
            .file_name()
            .is_some_and(|n| n == "claude")
        && words.next() == Some("attach")
}
pub(super) fn background_session(id: &str) -> bool {
    if !terax_orchestrator::valid_thread_id(id) {
        return false;
    }
    crate::modules::agent::config_path("claude")
        .ok()
        .and_then(|p| p.parent().map(std::path::Path::to_path_buf))
        .is_some_and(|home| {
            crate::modules::found::claude_restart_sessions(&home)
                .iter()
                .any(|r| r.0 == id)
        })
}

#[cfg(test)]
mod tests;
