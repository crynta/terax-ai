//! Orchestration connector for Google Antigravity via the official `agy acp` stdio server.
//! Never extracts credentials, overrides endpoints, or spoofs user-agent headers.
mod transport;

use super::*;
use serde_json::{json, Value};
use std::collections::{HashMap, VecDeque};
use std::path::PathBuf;
use std::time::Duration;
use tokio::sync::mpsc::{self, UnboundedReceiver, UnboundedSender};
use transport::Process;

const ENDPOINT: &str = "agy:acp";

pub(super) enum Work {
    Effect(Effect),
}

pub(super) type Sender = UnboundedSender<Work>;

type Emit = Box<dyn Fn(Input) + Send + Sync>;
type Report = Box<dyn Fn(ConnectorStatus) + Send + Sync>;

struct PendingPermission {
    rpc_id: Value,
    options: Vec<(PromptChoice, String)>,
}

enum SessionCmd {
    Prompt {
        message: MessageId,
        text: String,
        interrupt: bool,
    },
    Answer {
        key: PromptKey,
        answer: PromptAnswer,
    },
    Stop,
}

enum SetupReply {
    Message(Value),
    Stop,
    Failed(OrchError),
}

async fn await_reply(
    proc: &mut Process,
    cmd_rx: &mut UnboundedReceiver<SessionCmd>,
    expected_id: u64,
    closed_msg: &str,
) -> SetupReply {
    loop {
        tokio::select! {
            cmd = cmd_rx.recv() => {
                match cmd {
                    Some(SessionCmd::Stop) | None => return SetupReply::Stop,
                    Some(SessionCmd::Prompt { message, .. }) => {
                        return SetupReply::Failed(error(
                            Code::ConnectorDown,
                            format!("Antigravity session still starting (message {message})"),
                        ));
                    }
                    Some(SessionCmd::Answer { .. }) => continue,
                }
            }
            msg = proc.read() => {
                match msg {
                    Ok(Some(v)) if v.get("id").and_then(Value::as_u64) == Some(expected_id) => {
                        return SetupReply::Message(v);
                    }
                    Ok(Some(_)) => continue,
                    Ok(None) => return SetupReply::Failed(error(Code::ConnectorDown, closed_msg)),
                    Err(err) => return SetupReply::Failed(err),
                }
            }
        }
    }
}

async fn send_prompt(
    proc: &mut Process,
    emit: &Emit,
    agent_id: &AgentId,
    session_id: &str,
    message: MessageId,
    text: String,
) -> std::result::Result<u64, OrchError> {
    let prompt_id = proc.alloc_id();
    if let Err(err) = proc
        .send(&json!({
            "jsonrpc": "2.0",
            "id": prompt_id,
            "method": "session/prompt",
            "params": {
                "sessionId": session_id,
                "prompt": [{ "type": "text", "text": text }]
            }
        }))
        .await
    {
        emit(Input::SendFailed {
            agent: agent_id.clone(),
            message,
            error: err.clone(),
        });
        return Err(err);
    }
    // Acknowledge only after the complete frame has been written and flushed.
    emit(Input::Acknowledged {
        agent: agent_id.clone(),
        message,
    });
    emit(Input::Working(agent_id.clone()));
    Ok(prompt_id)
}

pub(super) fn failed(effect: Effect, err: OrchError) -> Input {
    match effect {
        Effect::Start { agent, .. } => Input::Ended {
            agent: agent.id,
            error: Some(err),
        },
        Effect::Stop(agent) => Input::StopFailed { agent, error: err },
        Effect::Send { agent, message, .. } => Input::SendFailed {
            agent,
            message,
            error: err,
        },
        Effect::Answer(key, _) => Input::AnswerFailed { key, error: err },
    }
}

pub(super) fn launch(app: AppHandle) -> Result<Sender> {
    let (tx, rx) = mpsc::unbounded_channel();
    std::thread::Builder::new()
        .name("orchestration-agy".into())
        .spawn(move || {
            let runtime = match tokio::runtime::Builder::new_current_thread()
                .enable_all()
                .build()
            {
                Ok(rt) => rt,
                Err(e) => {
                    log::warn!("Antigravity worker runtime failed: {e}");
                    return;
                }
            };
            let handle = app.clone();
            let emit: Emit = Box::new(move |input| {
                let _ = run(&handle, |r| {
                    if matches!(input, Input::Connected { .. }) {
                        r.engine.apply(input, now()).map(|_| ())
                    } else {
                        r.engine.observe(input, now())
                    }
                });
            });
            let handle_status = app.clone();
            let report: Report = Box::new(move |status| {
                let _ = run(&handle_status, |r| {
                    if let Some(s) = r
                        .engine
                        .state
                        .connectors
                        .iter_mut()
                        .find(|s| s.kind == AgentKind::Antigravity)
                    {
                        *s = status;
                    }
                    Ok(())
                });
            });
            runtime.block_on(drive(rx, emit, report));
        })
        .map_err(|e| error(Code::ConnectorDown, format!("Antigravity worker failed: {e}")))?;
    Ok(tx)
}

async fn check_status() -> (ConnectorStatus, Option<PathBuf>) {
    let Some(binary) = transport::resolve_binary() else {
        return (
            ConnectorStatus {
                kind: AgentKind::Antigravity,
                available: false,
                version: None,
                reason: Some(error(Code::NotInstalled, "Antigravity CLI (agy) not found")),
            },
            None,
        );
    };
    match transport::probe(&binary).await {
        Ok(version) => (
            ConnectorStatus {
                kind: AgentKind::Antigravity,
                available: true,
                version: Some(version),
                reason: None,
            },
            Some(binary),
        ),
        Err(err) => (
            ConnectorStatus {
                kind: AgentKind::Antigravity,
                available: false,
                version: None,
                reason: Some(err),
            },
            Some(binary),
        ),
    }
}

async fn drive(mut rx: UnboundedReceiver<Work>, emit: Emit, report: Report) {
    let (status, mut binary) = check_status().await;
    report(status);

    let emit = std::sync::Arc::new(emit);
    let mut sessions: HashMap<AgentId, UnboundedSender<SessionCmd>> = HashMap::new();
    let (session_reg_tx, mut session_reg_rx) = mpsc::unbounded_channel::<(String, AgentId)>();
    let mut session_owners: HashMap<String, AgentId> = HashMap::new();

    loop {
        let work = tokio::select! {
            reg = session_reg_rx.recv() => {
                if let Some((sid, agent_id)) = reg {
                    session_owners.insert(sid, agent_id);
                }
                continue;
            }
            item = rx.recv() => match item {
                Some(w) => w,
                None => break,
            }
        };
        match work {
            Work::Effect(Effect::Start { agent, prompt }) => {
                let Some(bin) = binary.clone().or_else(transport::resolve_binary) else {
                    emit(Input::Ended {
                        agent: agent.id,
                        error: Some(error(Code::NotInstalled, "Antigravity CLI (agy) not found")),
                    });
                    continue;
                };
                binary = Some(bin.clone());
                let (cmd_tx, cmd_rx) = mpsc::unbounded_channel();
                sessions.insert(agent.id.clone(), cmd_tx);
                let emit_task = emit.clone();
                let reg_tx = session_reg_tx.clone();
                tokio::spawn(async move {
                    run_session(bin, *agent, prompt, cmd_rx, emit_task, reg_tx).await;
                });
            }
            Work::Effect(Effect::Send {
                agent,
                message,
                text,
                interrupt,
            }) => {
                if let Some(tx) = sessions.get(&agent) {
                    if tx
                        .send(SessionCmd::Prompt {
                            message: message.clone(),
                            text,
                            interrupt,
                        })
                        .is_err()
                    {
                        sessions.remove(&agent);
                        emit(Input::SendFailed {
                            agent,
                            message,
                            error: error(Code::ConnectorDown, "Antigravity session closed"),
                        });
                    }
                } else {
                    emit(Input::SendFailed {
                        agent,
                        message,
                        error: error(Code::ConnectorDown, "Antigravity session not running"),
                    });
                }
            }
            Work::Effect(Effect::Answer(key, answer)) => {
                let owner = session_owners.get(&key.native).cloned();
                if let Some(tx) = owner.as_ref().and_then(|id| sessions.get(id)) {
                    if tx.send(SessionCmd::Answer { key: key.clone(), answer }).is_err() {
                        if let Some(id) = owner {
                            sessions.remove(&id);
                        }
                        emit(Input::AnswerFailed {
                            key,
                            error: error(Code::ConnectorDown, "Antigravity session closed"),
                        });
                    }
                } else {
                    emit(Input::AnswerFailed {
                        key,
                        error: error(Code::ConnectorDown, "Antigravity session not running"),
                    });
                }
            }
            Work::Effect(Effect::Stop(agent)) => {
                if let Some(tx) = sessions.remove(&agent) {
                    let _ = tx.send(SessionCmd::Stop);
                } else {
                    emit(Input::Ended { agent, error: None });
                }
            }
        }
        // Keep session_owners bounded as sessions drop.
        session_owners.retain(|_, owner| sessions.contains_key(owner));
    }
}

fn acp_mode_for(access: Option<AccessProfile>) -> &'static str {
    match access {
        Some(a) if a.fs == FsAccess::ReadOnly => "plan",
        Some(a) if a.approvals == ApprovalMode::Auto => "auto",
        Some(a) if a.approvals == ApprovalMode::AutoEdits => "accept-edits",
        _ => "default",
    }
}

fn permission_prompt(params: &Value) -> (PromptKind, Vec<(PromptChoice, String)>) {
    let tool = &params["toolCall"];
    let title = tool["title"]
        .as_str()
        .or_else(|| tool["name"].as_str())
        .unwrap_or("Antigravity action")
        .to_owned();
    let kind = tool["kind"].as_str().unwrap_or("");
    let prompt = match kind {
        "execute" => PromptKind::Command {
            command: tool["rawInput"]["command"]
                .as_str()
                .unwrap_or(&title)
                .to_owned(),
            cwd: tool["rawInput"]["cwd"].as_str().unwrap_or("").to_owned(),
            reason: tool["title"].as_str().map(str::to_owned),
        },
        "edit" | "delete" | "move" => {
            let paths = tool["locations"]
                .as_array()
                .into_iter()
                .flatten()
                .filter_map(|l| l["path"].as_str().map(str::to_owned))
                .collect::<Vec<_>>();
            PromptKind::FileChange {
                paths: if paths.is_empty() { vec![title.clone()] } else { paths },
                reason: None,
            }
        }
        _ => PromptKind::Tool {
            tool: title,
            input_preview: tool["rawInput"]
                .to_string()
                .chars()
                .take(400)
                .collect(),
        },
    };
    let mut mapped = Vec::new();
    for opt in params["options"].as_array().into_iter().flatten() {
        let Some(id) = opt["optionId"].as_str() else {
            continue;
        };
        let choice = match opt["kind"].as_str().unwrap_or("") {
            "allow_once" => PromptChoice::Allow,
            "allow_always" => PromptChoice::AllowForSession,
            "reject_once" | "reject_always" => PromptChoice::Deny,
            _ => continue,
        };
        if !mapped.iter().any(|(c, _)| *c == choice) {
            mapped.push((choice, id.to_owned()));
        }
    }
    if mapped.is_empty() {
        mapped.push((PromptChoice::Allow, "allow".into()));
        mapped.push((PromptChoice::Deny, "reject".into()));
    }
    (prompt, mapped)
}

fn select_option(options: &[(PromptChoice, String)], answer: &PromptAnswer) -> Value {
    let wanted = match answer {
        PromptAnswer::Allow => Some(PromptChoice::Allow),
        PromptAnswer::AllowForSession => Some(PromptChoice::AllowForSession),
        PromptAnswer::Deny { .. } => Some(PromptChoice::Deny),
        PromptAnswer::Answer { .. } => None,
    };
    if let Some(id) = wanted.and_then(|c| options.iter().find(|(k, _)| *k == c).map(|(_, id)| id)) {
        json!({ "outcome": { "outcome": "selected", "optionId": id } })
    } else if matches!(answer, PromptAnswer::AllowForSession) {
        if let Some((_, id)) = options.iter().find(|(k, _)| *k == PromptChoice::Allow) {
            return json!({ "outcome": { "outcome": "selected", "optionId": id } });
        }
        json!({ "outcome": { "outcome": "cancelled" } })
    } else {
        json!({ "outcome": { "outcome": "cancelled" } })
    }
}

async fn run_session(
    binary: PathBuf,
    agent: OrchAgent,
    initial_prompt: String,
    mut cmd_rx: UnboundedReceiver<SessionCmd>,
    emit: std::sync::Arc<Emit>,
    reg_tx: UnboundedSender<(String, AgentId)>,
) {
    let read_only = agent
        .access
        .is_some_and(|a| a.fs == FsAccess::ReadOnly);
    let mut proc = match Process::spawn(&binary, read_only, Some(&agent.cwd)).await {
        Ok(p) => p,
        Err(err) => {
            emit(Input::Ended {
                agent: agent.id,
                error: Some(err),
            });
            return;
        }
    };
    if let Err(err) = proc.initialize().await {
        proc.kill().await;
        emit(Input::Ended {
            agent: agent.id,
            error: Some(err),
        });
        return;
    }

    let new_id = proc.alloc_id();
    if let Err(err) = proc
        .send(&json!({
            "jsonrpc": "2.0",
            "id": new_id,
            "method": "session/new",
            "params": {
                "cwd": agent.cwd,
                "mcpServers": [],
            }
        }))
        .await
    {
        proc.kill().await;
        emit(Input::Ended {
            agent: agent.id,
            error: Some(err),
        });
        return;
    }

    let session_id = match await_reply(
        &mut proc,
        &mut cmd_rx,
        new_id,
        "Antigravity closed before creating a session",
    )
    .await
    {
        SetupReply::Message(msg) => {
            if let Some(err) = msg.get("error") {
                let message = err["message"]
                    .as_str()
                    .unwrap_or("Failed to start Antigravity session")
                    .to_owned();
                let code = if err["code"].as_i64() == Some(-32000) {
                    Code::AgentUnavailable
                } else {
                    Code::ConnectorDown
                };
                proc.kill().await;
                emit(Input::Ended {
                    agent: agent.id,
                    error: Some(error(code, message)),
                });
                return;
            }
            match msg["result"]["sessionId"].as_str() {
                Some(id) if !id.is_empty() => id.to_owned(),
                _ => {
                    proc.kill().await;
                    emit(Input::Ended {
                        agent: agent.id,
                        error: Some(error(
                            Code::ConnectorDown,
                            "Antigravity did not return a sessionId",
                        )),
                    });
                    return;
                }
            }
        }
        SetupReply::Stop => {
            proc.kill().await;
            emit(Input::Ended {
                agent: agent.id,
                error: None,
            });
            return;
        }
        SetupReply::Failed(err) => {
            proc.kill().await;
            emit(Input::Ended {
                agent: agent.id,
                error: Some(err),
            });
            return;
        }
    };

    let mode_id = acp_mode_for(agent.access);
    let set_mode_id = proc.alloc_id();
    if let Err(err) = proc
        .send(&json!({
            "jsonrpc": "2.0",
            "id": set_mode_id,
            "method": "session/set_mode",
            "params": { "sessionId": session_id, "modeId": mode_id }
        }))
        .await
    {
        proc.kill().await;
        emit(Input::Ended {
            agent: agent.id,
            error: Some(err),
        });
        return;
    }
    match await_reply(
        &mut proc,
        &mut cmd_rx,
        set_mode_id,
        "Antigravity closed before applying mode",
    )
    .await
    {
        SetupReply::Message(msg) if msg.get("error").is_none() => {}
        SetupReply::Message(msg) => {
            let message = msg["error"]["message"]
                .as_str()
                .unwrap_or("Antigravity rejected session mode")
                .to_owned();
            proc.kill().await;
            emit(Input::Ended {
                agent: agent.id,
                error: Some(error(Code::ConnectorDown, message)),
            });
            return;
        }
        SetupReply::Stop => {
            proc.kill().await;
            emit(Input::Ended {
                agent: agent.id,
                error: None,
            });
            return;
        }
        SetupReply::Failed(err) => {
            proc.kill().await;
            emit(Input::Ended {
                agent: agent.id,
                error: Some(err),
            });
            return;
        }
    }

    if let Some(model) = agent.model.as_deref().filter(|m| !m.is_empty()) {
        let model_id = proc.alloc_id();
        if let Err(err) = proc
            .send(&json!({
                "jsonrpc": "2.0",
                "id": model_id,
                "method": "session/set_model",
                "params": { "sessionId": session_id, "modelId": model }
            }))
            .await
        {
            proc.kill().await;
            emit(Input::Ended {
                agent: agent.id,
                error: Some(err),
            });
            return;
        }
        match await_reply(
            &mut proc,
            &mut cmd_rx,
            model_id,
            "Antigravity closed before applying model",
        )
        .await
        {
            SetupReply::Message(msg) if msg.get("error").is_none() => {}
            SetupReply::Message(msg) => {
                let message = msg["error"]["message"]
                    .as_str()
                    .unwrap_or("Antigravity rejected requested model")
                    .to_owned();
                proc.kill().await;
                emit(Input::Ended {
                    agent: agent.id,
                    error: Some(error(Code::ConnectorDown, message)),
                });
                return;
            }
            SetupReply::Stop => {
                proc.kill().await;
                emit(Input::Ended {
                    agent: agent.id,
                    error: None,
                });
                return;
            }
            SetupReply::Failed(err) => {
                proc.kill().await;
                emit(Input::Ended {
                    agent: agent.id,
                    error: Some(err),
                });
                return;
            }
        }
    }

    let _ = reg_tx.send((session_id.clone(), agent.id.clone()));
    emit(Input::Connected {
        agent: agent.id.clone(),
        session: Session {
            native: NativeRef::Antigravity {
                session_id: session_id.clone(),
            },
            endpoint: ENDPOINT.to_owned(),
            phase: AgentPhase::Working,
            access: agent.access,
        },
    });

    let initial_id = proc.alloc_id();
    let mut active_prompt = Some(initial_id);
    let mut cancelling_active = false;
    let mut queued_prompts: VecDeque<(MessageId, String)> = VecDeque::new();
    let mut turn_counter: u64 = 1;
    let mut turn_text = String::new();
    let mut pending_permissions: BTreeMap<PromptKey, PendingPermission> = BTreeMap::new();
    if let Err(err) = proc
        .send(&json!({
            "jsonrpc": "2.0",
            "id": initial_id,
            "method": "session/prompt",
            "params": {
                "sessionId": session_id,
                "prompt": [{ "type": "text", "text": initial_prompt }]
            }
        }))
        .await
    {
        proc.kill().await;
        emit(Input::Ended {
            agent: agent.id,
            error: Some(err),
        });
        return;
    }

    let mut exit_error: Option<OrchError> = None;
    loop {
        tokio::select! {
            cmd = cmd_rx.recv() => {
                match cmd {
                    Some(SessionCmd::Prompt { message, text, interrupt }) => {
                        if active_prompt.is_some() {
                            if interrupt {
                                queued_prompts.push_front((message, text));
                                if !cancelling_active {
                                    cancelling_active = true;
                                    if let Err(err) = proc.notify("session/cancel", json!({ "sessionId": session_id })).await {
                                        exit_error = Some(err);
                                        break;
                                    }
                                }
                            } else {
                                queued_prompts.push_back((message, text));
                            }
                            continue;
                        }
                        turn_text.clear();
                        match send_prompt(&mut proc, &emit, &agent.id, &session_id, message, text).await {
                            Ok(id) => {
                                active_prompt = Some(id);
                                cancelling_active = false;
                            }
                            Err(err) => {
                                exit_error = Some(err);
                                break;
                            }
                        }
                    }
                    Some(SessionCmd::Answer { key, answer }) => {
                        if let Some(pending) = pending_permissions.remove(&key) {
                            let outcome = select_option(&pending.options, &answer);
                            if let Err(err) = proc.send(&json!({
                                "jsonrpc": "2.0",
                                "id": pending.rpc_id,
                                "result": outcome,
                            })).await {
                                emit(Input::AnswerFailed { key, error: err.clone() });
                                exit_error = Some(err);
                                break;
                            }
                            emit(Input::Resolved(key));
                        } else {
                            emit(Input::AnswerFailed {
                                key,
                                error: error(Code::Internal, "Permission request already resolved"),
                            });
                        }
                    }
                    Some(SessionCmd::Stop) | None => {
                        let _ = proc.notify("session/cancel", json!({ "sessionId": session_id })).await;
                        break;
                    }
                }
            }
            msg = proc.read() => {
                match msg {
                    Ok(Some(v)) => {
                        if v.get("method").and_then(Value::as_str) == Some("session/update") {
                            let update = &v["params"]["update"];
                            if update["sessionUpdate"].as_str() == Some("agent_message_chunk") {
                                if let Some(chunk) = update["content"]["text"].as_str() {
                                    turn_text.push_str(chunk);
                                }
                            }
                            continue;
                        }
                        if v.get("method").and_then(Value::as_str) == Some("session/request_permission") {
                            if let Some(rpc_id) = v.get("id").cloned() {
                                let (prompt, options) = permission_prompt(&v["params"]);
                                let key = PromptKey {
                                    endpoint: ENDPOINT.to_owned(),
                                    native: session_id.clone(),
                                    request: rpc_id.to_string(),
                                };
                                let choices = options.iter().map(|(c, _)| *c).collect();
                                pending_permissions.insert(key.clone(), PendingPermission { rpc_id, options });
                                emit(Input::Prompt { key, prompt, choices });
                            }
                            continue;
                        }
                        if active_prompt.is_some()
                            && v.get("id").and_then(Value::as_u64) == active_prompt
                        {
                            active_prompt = None;
                            cancelling_active = false;
                            let native_turn = format!("agy-turn-{turn_counter}");
                            turn_counter += 1;
                            if let Some(err) = v.get("error") {
                                let msg = err["message"].as_str().unwrap_or("Antigravity turn failed").to_owned();
                                turn_text.clear();
                                emit(Input::CompletedTurn {
                                    agent: agent.id.clone(),
                                    native_turn,
                                    status: TurnStatus::Failed,
                                    text: msg,
                                });
                            } else {
                                let stop_reason = v["result"]["stopReason"].as_str().unwrap_or("end_turn");
                                let status = if stop_reason == "cancelled" {
                                    TurnStatus::Interrupted
                                } else {
                                    TurnStatus::Completed
                                };
                                emit(Input::CompletedTurn {
                                    agent: agent.id.clone(),
                                    native_turn,
                                    status,
                                    text: std::mem::take(&mut turn_text),
                                });
                            }
                            if let Some((message, text)) = queued_prompts.pop_front() {
                                match send_prompt(&mut proc, &emit, &agent.id, &session_id, message, text).await {
                                    Ok(id) => active_prompt = Some(id),
                                    Err(err) => {
                                        exit_error = Some(err);
                                        break;
                                    }
                                }
                            }
                        }
                    }
                    Ok(None) => {
                        exit_error = Some(error(Code::ConnectorDown, "Antigravity process exited"));
                        break;
                    }
                    Err(err) => {
                        exit_error = Some(err);
                        break;
                    }
                }
            }
        }
    }
    proc.kill().await;
    emit(Input::Ended {
        agent: agent.id,
        error: exit_error,
    });
}
