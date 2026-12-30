mod registry;

use std::sync::atomic::Ordering;
use std::sync::Arc;

use portable_pty::{CommandBuilder, PtySize};
use tauri::Manager;

use super::session::{self, Host};
use super::{PresentationClass, PtyState, Session, TerminalColors, WorkspaceRegistry};
use crate::modules::remote::Workspace;
use registry::Connections;

const MAIN: &str = "main";
const CLOSED: &str = "SSH session ended";

#[derive(serde::Deserialize, specta::Type)]
#[serde(deny_unknown_fields)]
pub struct SshTerminal {
    id: u32,
    stream: String,
}

#[derive(serde::Deserialize, specta::Type)]
#[serde(rename_all = "camelCase", tag = "kind", deny_unknown_fields)]
pub enum SshTerminalUpdate {
    Resize { cols: u16, rows: u16 },
    Colors { colors: TerminalColors },
    Close,
}

fn size(cols: u16, rows: u16) -> Result<PtySize, String> {
    if cols == 0 || rows == 0 {
        return Err("Invalid SSH terminal size".into());
    }
    Ok(PtySize {
        cols,
        rows,
        ..PtySize::default()
    })
}

fn connections(webview: &tauri::Webview) -> Result<Connections, String> {
    webview
        .try_state::<Connections>()
        .map(|state| state.inner().clone())
        .ok_or_else(|| CLOSED.into())
}

pub(crate) fn close_window(app: &tauri::AppHandle, label: &str) -> usize {
    if label == MAIN {
        if let Some(connections) = app.try_state::<Connections>() {
            return connections.clear();
        }
    }
    0
}

pub(crate) fn stream_changed(webview: &tauri::Webview) {
    if webview.label() == MAIN {
        if let Some(connections) = webview.try_state::<Connections>() {
            connections.discard_stale();
        }
    }
}

fn launch(
    connections: Connections,
    id: u32,
    workspace: Arc<Workspace>,
    size: PtySize,
    colors: Option<TerminalColors>,
    build: impl FnOnce() -> Result<CommandBuilder, String>,
) -> Result<(), String> {
    let commit = connections.clone();
    let reap = connections.clone();
    let host = Host {
        id,
        owner: Arc::from(MAIN),
        hub: connections.hub.clone(),
        class: PresentationClass::Focused,
        signal: Arc::new(|_| {}),
        title: Box::new(|_| {}),
        notify: Arc::new(|_| {}),
        // Remote output cannot bind a local pane, agent or control endpoint.
        pane_id: None,
        link: Arc::default(),
        close_agent: Some(Arc::new(move |_| workspace.disconnect())),
        commit_open: Some(Box::new(move |session| commit.publish(id, session))),
        reap: Box::new(move || reap.exited(id)),
        colors,
        #[cfg(feature = "native-vt")]
        native: None,
    };
    let command = build()?;
    connections.pending(id)?;
    session::spawn_remote(host, size, command)
        .map(|_| ())
        .map_err(|_| "Could not start the SSH terminal".into())
}

#[tauri::command]
#[specta::specta]
pub async fn ssh_terminal_open(
    webview: tauri::Webview,
    stream: String,
    host: String,
    root: String,
    cols: u16,
    rows: u16,
    colors: Option<TerminalColors>,
) -> Result<u32, String> {
    let state = webview.state::<PtyState>();
    let token = registry::authorize(&state.hub, webview.label(), &stream)?;
    let size = size(cols, rows)?;
    let workspace = Arc::new(Workspace::new(host, root)?);
    if webview.try_state::<Connections>().is_none() {
        webview.manage(Connections::new(state.hub.clone()));
    }
    let connections = connections(&webview)?;
    let id = state.next_id.fetch_add(1, Ordering::Relaxed);
    connections.reserve(id, token, workspace.clone())?;
    let cleanup = connections.clone();
    let opened = tauri::async_runtime::spawn_blocking(move || {
        launch(connections, id, workspace.clone(), size, colors, || {
            workspace.terminal(&webview.state::<WorkspaceRegistry>())
        })
    })
    .await
    .unwrap_or_else(|_| Err("Could not start the SSH terminal".into()));
    if let Err(error) = opened {
        cleanup.cancel(id);
        return Err(error);
    }
    Ok(id)
}

#[tauri::command]
#[specta::specta]
pub async fn ssh_terminal_update(
    webview: tauri::Webview,
    terminal: SshTerminal,
    update: SshTerminalUpdate,
) -> Result<(), String> {
    let sessions = connections(&webview)?;
    let token = registry::authorize(&sessions.hub, webview.label(), &terminal.stream)?;
    if matches!(update, SshTerminalUpdate::Close) {
        return sessions.close(terminal.id, token);
    }
    tauri::async_runtime::spawn_blocking(move || {
        let session = sessions.session(terminal.id, token)?;
        match update {
            SshTerminalUpdate::Resize { cols, rows } => session.resize(size(cols, rows)?),
            SshTerminalUpdate::Colors { colors } => session.set_colors(colors),
            SshTerminalUpdate::Close => unreachable!(),
        }
        .map_err(|_| CLOSED.to_string())
    })
    .await
    .map_err(|_| CLOSED.to_string())?
}

#[tauri::command]
pub async fn ssh_terminal_write(
    webview: tauri::Webview,
    request: tauri::ipc::Request<'_>,
) -> Result<(), String> {
    let header = |name: &'static str| {
        request
            .headers()
            .get(name)
            .and_then(|v| v.to_str().ok())
            .ok_or(CLOSED)
    };
    let id = header("x-pty-id")?.parse().map_err(|_| CLOSED)?;
    let sessions = connections(&webview)?;
    let token = registry::authorize(&sessions.hub, webview.label(), header("x-pty-stream")?)?;
    let tauri::ipc::InvokeBody::Raw(bytes) = request.body() else {
        return Err("Expected terminal input".into());
    };
    sessions
        .session(id, token)?
        .write(bytes.clone())
        .await
        .map_err(|_| CLOSED.into())
}

#[cfg(test)]
mod tests;
