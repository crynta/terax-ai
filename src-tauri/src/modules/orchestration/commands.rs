use super::*;
use tauri::Webview;

async fn request(
    webview: Webview,
    #[cfg_attr(not(unix), allow(unused_mut))] mut request: OrchRequest,
) -> Result<OrchResponse> {
    if webview.label() != "main" {
        return Err(error(Code::NotFound, "Main window only"));
    }
    let app = webview.app_handle().clone();
    tauri::async_runtime::spawn_blocking(move || {
        let location = match &request {
            OrchRequest::Start(start) => Some(location::resolve(&app, &start.workspace)?),
            _ => None,
        };
        #[cfg(unix)]
        probe(&app, &mut request)?;
        run(&app, |runtime| {
            #[cfg(unix)]
            let remove = match &request {
                OrchRequest::Remove { agent } => Some(agent.clone()),
                _ => None,
            };
            let writing = match &request {
                OrchRequest::Send { agent, .. } => Some(super::super::attention::subject(
                    &runtime.engine.state,
                    runtime.engine.state.agent(agent)?,
                )),
                _ => None,
            };
            let reply = runtime.engine.apply(
                Input::Request {
                    caller: Caller::Person,
                    request,
                    location,
                },
                now(),
            )?;
            if let Some(key) = writing {
                app.state::<super::super::state_stream::StateStream>()
                    .attention_update(|l| l.person_sent(&key));
            }
            #[cfg(unix)]
            if let (Some(agent), Some(worker)) = (remove, &runtime.engine.connector.worker) {
                let _ = worker.send(codex::Work::Forget(agent));
            }
            Ok(reply)
        })?
        .receive()
    })
    .await
    .map_err(|e| error(Code::Internal, e.to_string()))?
}

fn unexpected() -> OrchError {
    error(Code::Internal, "Unexpected orchestration response")
}

#[derive(serde::Serialize, specta::Type)]
pub struct OrchSent {
    message: String,
    delivery: Delivery,
}

#[derive(serde::Serialize, specta::Type)]
pub struct OrchReadResult {
    result: Option<TurnResult>,
    text: String,
    truncated: bool,
}

#[derive(serde::Serialize, specta::Type)]
#[serde(rename_all = "camelCase")]
pub struct OrchTerminal {
    tab_id: u32,
}

#[tauri::command]
#[specta::specta]
pub async fn orch_start(webview: Webview, request: StartRequest) -> Result<OrchAgent> {
    match self::request(webview, OrchRequest::Start(request)).await? {
        OrchResponse::Started { agent } => Ok(*agent),
        _ => Err(unexpected()),
    }
}
#[tauri::command]
#[specta::specta]
pub async fn orch_send(
    webview: Webview,
    agent: String,
    text: String,
    interrupt: bool,
) -> Result<OrchSent> {
    match request(
        webview,
        OrchRequest::Send {
            agent,
            text,
            interrupt,
        },
    )
    .await?
    {
        OrchResponse::Sent { message, delivery } => Ok(OrchSent { message, delivery }),
        _ => Err(unexpected()),
    }
}
#[tauri::command]
#[specta::specta]
pub async fn orch_read(
    webview: Webview,
    agent: String,
    turn: Option<u32>,
) -> Result<OrchReadResult> {
    match request(
        webview,
        OrchRequest::Read {
            agent,
            turn,
            max_bytes: None,
        },
    )
    .await?
    {
        OrchResponse::ReadResult {
            result,
            text,
            truncated,
            ..
        } => Ok(OrchReadResult {
            result,
            text,
            truncated,
        }),
        _ => Err(unexpected()),
    }
}
#[tauri::command]
#[specta::specta]
pub async fn orch_stop(
    webview: Webview,
    agent: String,
    descendants: Descendants,
) -> Result<Vec<String>> {
    match request(webview, OrchRequest::Stop { agent, descendants }).await? {
        OrchResponse::Stopped { agents } => Ok(agents),
        _ => Err(unexpected()),
    }
}
#[tauri::command]
#[specta::specta]
pub async fn orch_remove(webview: Webview, agent: String) -> Result<()> {
    request(webview, OrchRequest::Remove { agent })
        .await
        .map(drop)
}
#[tauri::command]
#[specta::specta]
pub async fn orch_answer_prompt(
    webview: Webview,
    prompt: String,
    answer: PromptAnswer,
) -> Result<()> {
    request(webview, OrchRequest::AnswerPrompt { prompt, answer })
        .await
        .map(drop)
}
#[tauri::command]
#[specta::specta]
pub async fn orch_open_terminal(webview: Webview, agent: String) -> Result<OrchTerminal> {
    let app = webview.app_handle().clone();
    let OrchResponse::Opened { cwd, .. } = request(
        webview,
        OrchRequest::OpenTerminal {
            agent: agent.clone(),
        },
    )
    .await?
    else {
        return Err(unexpected());
    };
    tauri::async_runtime::spawn_blocking(move || {
        location::resolve(&app, &Workspace::Cwd { path: cwd.clone() })?;
        let tab_id = crate::modules::workspace_state::open_agent_tab(&app, agent, cwd)
            .map_err(|e| error(Code::AgentUnavailable, e))?;
        Ok(OrchTerminal { tab_id })
    })
    .await
    .map_err(|e| error(Code::Internal, e.to_string()))?
}

#[cfg(unix)]
pub(super) fn probe(app: &AppHandle, request: &mut OrchRequest) -> Result<()> {
    if let OrchRequest::OpenTerminal { agent } = request {
        let retry = run(app, |r| {
            let a = r.engine.state.agent(agent)?;
            Ok(a.parent.is_some()
                && a.kind == AgentKind::Codex
                && matches!(a.observed, Observed::Stale { .. }))
        })?;
        if retry {
            codex::query(&codex::sender(app)?, |tx| {
                codex::Work::Recheck(agent.clone(), tx)
            })?;
        }
    }
    if matches!(request,OrchRequest::Start(s) if s.kind==AgentKind::Claude) {
        let (tx, rx) = std::sync::mpsc::sync_channel(1);
        let probing = run(app, |r| {
            Ok(r.engine.connector.claude.as_ref().is_some_and(|b| {
                !r.engine
                    .state
                    .connectors
                    .iter()
                    .any(|s| s.kind == AgentKind::Claude && s.available)
                    && b.ready(tx)
            }))
        })?;
        if probing {
            let _ = rx.recv_timeout(std::time::Duration::from_secs(12));
        }
    }
    if let OrchRequest::Send { agent, .. } = request {
        let waiting = run(app, |r| {
            let a = r.engine.state.agent(agent)?;
            Ok(a.parent.is_some()
                && a.kind == AgentKind::Codex
                && matches!(a.observed, Observed::Stale { .. }))
        })?;
        if waiting {
            // The message is kept either way and goes out once the service is back.
            let _ = codex::sender_for_work(app);
        }
    }
    if let OrchRequest::Start(start) = request {
        if start.kind == AgentKind::Codex {
            if run(app, |r| Ok(r.engine.connector.worker.is_some()))? {
                let sender = codex::sender_for_work(app)?;
                codex::select(start, &codex::query(&sender, codex::Work::Models)?)?;
            }
        } else if start.kind == AgentKind::Claude {
            let efforts = claude::launch::efforts();
            normalize_claude(&mut start.model, &mut start.effort, efforts);
            if let Some(level) = &start.effort {
                if !efforts.is_empty() && !efforts.contains(level) {
                    return Err(error(
                        Code::InvalidRequest,
                        format!("Choose a Claude effort from {}", efforts.join(", ")),
                    ));
                }
            }
        }
    }
    Ok(())
}

#[cfg(unix)]
fn normalize_claude(model: &mut Option<String>, effort: &mut Option<String>, efforts: &[String]) {
    let Some(name) = model else { return };
    if effort.is_none() {
        if let Some((id, level)) = name.rsplit_once(' ') {
            if let Some(found) = efforts.iter().find(|e| e.eq_ignore_ascii_case(level)) {
                *effort = Some(found.clone());
                *name = id.to_owned();
            }
        }
    }
    let lower = name.to_ascii_lowercase();
    if let Some((family, version)) = lower.split_once(' ') {
        if CLAUDE_MODELS.contains(&family)
            && version
                .split('.')
                .all(|n| !n.is_empty() && n.bytes().all(|b| b.is_ascii_digit()))
        {
            *name = format!("claude-{family}-{}", version.replace('.', "-"));
        }
    } else if CLAUDE_MODELS.contains(&lower.as_str()) {
        *name = lower;
    }
}

#[cfg(all(test, unix))]
#[test]
fn human_opus_name_uses_the_cli_id_and_separate_effort() {
    let mut name = Some("Opus 5.5 high".into());
    let mut effort = None;
    normalize_claude(&mut name, &mut effort, &["high".into()]);
    assert_eq!(name.as_deref(), Some("claude-opus-5-5"));
    assert_eq!(effort.as_deref(), Some("high"));
}
