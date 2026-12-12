use super::*;
use crate::modules::state_stream::Document;

/// Scope a tool host to the space active when its turn was admitted.
pub(crate) fn active_space(app: &AppHandle, env: &WorkspaceEnv) -> Option<String> {
    app.state::<WorkspaceService>()
        .with_session(|session| Ok(current_space(&session.model, env)?.to_owned()))
        .ok()
}

fn current_space<'a>(model: &'a Workspace, env: &WorkspaceEnv) -> Result<&'a str, String> {
    model
        .spaces()
        .iter()
        .find(|space| Some(space.meta.id.as_str()) == model.active_id() && &space.meta.env == env)
        .map(|space| space.meta.id.as_str())
        .ok_or_else(|| "the assistant workspace is no longer active".into())
}

pub(crate) fn open_tab(
    app: &AppHandle,
    document: &Document,
    space: &str,
    env: &WorkspaceEnv,
    tab: OpenTab,
) -> Result<(TabId, Option<u32>), String> {
    let service = app.state::<WorkspaceService>();
    let stream = app.state::<StateStream>();
    stream.with_document(document, || {
        service.with_session(|session| {
            if current_space(&session.model, env)? != space {
                return Err("the assistant workspace is no longer active".into());
            }
            let command = WorkspaceCommand::OpenTab {
                space_id: space.to_owned(),
                tab,
                activate: true,
            };
            let id = session
                .model
                .apply(command, now())
                .map_err(|error| format!("{error:?}"))?
                .ok_or("the assistant could not open the tab")?;
            let leaf = session
                .model
                .space_for_tab(id)
                .and_then(|space| space.tabs.iter().find(|tab| tab.id == id))
                .and_then(|tab| match &tab.kind {
                    TabKind::Terminal(terminal) => Some(terminal.active_leaf_id),
                    _ => None,
                });
            if session.publish(&stream, &[space.to_owned()]) {
                service.changed(session);
            }
            Ok((id, leaf))
        })
    })?
}

/// Close only the provisioned leaf. A user may have split or moved its tab
/// while the agent was warming up.
pub(crate) fn close_provisional_leaf(app: &AppHandle, tab: TabId, leaf: u32) {
    let service = app.state::<WorkspaceService>();
    let _ = service.with_session(|session| {
        if terminal_leaf(&session.model, tab, leaf).is_none() {
            return Ok(());
        }
        let policy = ClosePolicy {
            confirm_running_terminal: false,
        };
        let plan = session
            .model
            .close_plan(CloseTarget::Leaf { leaf_id: leaf }, policy, |_| false)
            .map_err(|error| format!("{error:?}"))?;
        let outcome = session
            .model
            .apply_close(plan, policy, |_| false)
            .map_err(|error| format!("{error:?}"))?;
        session.publish(&app.state::<StateStream>(), &outcome.affected_space_ids);
        service.changed(session);
        Ok(())
    });
    app.state::<PtyState>().close_owned_pane("main", leaf);
}

pub(crate) fn check_agent_leaf(
    app: &AppHandle,
    space: &str,
    env: &WorkspaceEnv,
    tab: TabId,
    leaf: u32,
) -> Result<(), String> {
    app.state::<WorkspaceService>().with_session(|session| {
        let (terminal, actual_space) = terminal_leaf(&session.model, tab, leaf)
            .ok_or("agent terminal is no longer available")?;
        if actual_space.id != space || &actual_space.env != env {
            return Err("agent terminal has moved to another workspace".into());
        }
        if terminal.private {
            return Err("agent terminal is in Privacy mode".into());
        }
        Ok(())
    })
}

/// Read a native terminal under the workspace lock so a Privacy toggle and
/// a buffer read are ordered. Managed reads bind to the exact PTY generation.
pub(crate) fn terminal_tail(
    app: &AppHandle,
    document: &Document,
    space: &str,
    env: &WorkspaceEnv,
    managed: Option<(TabId, u32, u32)>,
) -> Result<serde_json::Value, String> {
    app.state::<StateStream>().with_document(document, || {
        app.state::<WorkspaceService>().with_session(|session| {
            read_terminal_tail(&session.model, space, env, managed, |leaf, expected| {
                app.state::<PtyState>().owned_tail("main", leaf, expected)
            })
        })
    })?
}

fn read_terminal_tail(
    model: &Workspace,
    space: &str,
    env: &WorkspaceEnv,
    managed: Option<(TabId, u32, u32)>,
    read: impl FnOnce(u32, Option<u32>) -> Result<Option<String>, String>,
) -> Result<serde_json::Value, String> {
    let (leaf, expected, private) = match managed {
        Some((tab, leaf, pty)) => {
            let (terminal, actual_space) =
                terminal_leaf(model, tab, leaf).ok_or("agent terminal is no longer available")?;
            if actual_space.id != space || &actual_space.env != env {
                return Err("agent terminal has moved to another workspace".into());
            }
            (leaf, Some(pty), terminal.private)
        }
        None => {
            let active = current_space(model, env)?;
            if active != space {
                return Err("the assistant workspace is no longer active".into());
            }
            let view = model.space_view(active).ok_or("invalid workspace")?;
            let terminal = view.tabs.iter().find_map(|tab| {
                if Some(tab.id) == view.active_tab_id {
                    if let TabKind::Terminal(terminal) = &tab.kind {
                        return Some(terminal);
                    }
                }
                None
            });
            let Some(terminal) = terminal else {
                return Ok(serde_json::json!({"output":""}));
            };
            (terminal.active_leaf_id, None, terminal.private)
        }
    };
    if private {
        return Ok(serde_json::json!({"private":true}));
    }
    let output = read(leaf, expected)?;
    Ok(serde_json::json!({"output":output.unwrap_or_default()}))
}

#[cfg(test)]
#[path = "tests/assistant.rs"]
mod tests;
