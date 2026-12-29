use super::*;
use crate::modules::agent_events::{peer_closed, write_held};
use terax_control_protocol::channel::Channel;
use terax_control_protocol::hook::{
    decision_output, AgentName, HookDecision, DEFAULT_DECISION_SECS,
};

enum Reply {
    Output(Value),
    Held(PromptKey, mpsc::Receiver<PromptAnswer>),
}

fn unknown() -> OrchError {
    error(Code::CallerUnknown, "Unknown worker")
}

pub(crate) fn hook(
    app: &AppHandle,
    request: ControlRequest,
    stream: &dyn Channel,
) -> ControlResponse {
    let reject =
        || ControlResponse::failure(request.id.clone(), "caller_unknown", "Unknown worker");
    let Some(id) = request.params["agent"].as_str() else {
        return reject();
    };
    if !valid_agent(id) {
        return reject();
    }
    // Unknown clients must not bootstrap the orchestration service.
    let Ok(dir) = app.path().app_data_dir() else {
        return reject();
    };
    let path = dir.join("claude-workers").join(id).join("worker.json");
    let Some(file) = std::fs::read(path)
        .ok()
        .and_then(|b| serde_json::from_slice::<Value>(&b).ok())
    else {
        return reject();
    };
    if !file["token"]
        .as_str()
        .is_some_and(|t| control::constant_time_eq(t.as_bytes(), request.token.as_bytes()))
    {
        return reject();
    }
    if stream.verify(&request).is_err() {
        return reject();
    }
    let driver = Driver::App(app.clone());
    if driver
        .with(|core| drain(core, &dir.join("claude-workers").join(id), id))
        .is_err()
    {
        return reject();
    }
    serve(&driver, &request, stream)
}

pub(in crate::modules::orchestration) fn valid_agent(id: &str) -> bool {
    id.strip_prefix("ag_")
        .is_some_and(|s| s.len() == 12 && s.bytes().all(|b| b.is_ascii_hexdigit()))
}

pub(super) fn serve(
    driver: &Driver,
    request: &ControlRequest,
    stream: &dyn Channel,
) -> ControlResponse {
    let reply = driver.with(|core| observe(core, request, false));
    let output = match reply {
        Err(_) => {
            return ControlResponse::failure(request.id.clone(), "caller_unknown", "Unknown worker")
        }
        Ok(Reply::Output(output)) => output,
        Ok(Reply::Held(key, rx)) => {
            let mut answer = None;
            if write_held(stream, request).is_ok() {
                let deadline = Instant::now() + Duration::from_secs(DEFAULT_DECISION_SECS.into());
                while Instant::now() < deadline && !peer_closed(stream) {
                    match rx.recv_timeout(Duration::from_millis(200)) {
                        Ok(value) => {
                            answer = Some(value);
                            break;
                        }
                        Err(mpsc::RecvTimeoutError::Disconnected) => break,
                        Err(mpsc::RecvTimeoutError::Timeout) => {}
                    }
                }
            }
            let _ = driver.with(|core| {
                if let Some(b) = &mut core.connector.claude {
                    b.held.remove(&key);
                }
                apply(
                    core,
                    if answer.is_some() {
                        Input::Resolved(key.clone())
                    } else {
                        Input::TerminalOnly(key.clone())
                    },
                )
            });
            let decision = match answer {
                Some(PromptAnswer::Allow) => HookDecision::Allow { remember: None },
                Some(PromptAnswer::Deny { message }) => HookDecision::Deny {
                    message,
                    interrupt: false,
                },
                _ => HookDecision::Ask,
            };
            decision_output(
                AgentName::Claude,
                "PermissionRequest",
                &decision,
                &Value::Null,
            )
        }
    };
    ControlResponse::success(request.id.clone(), output)
}

fn resolve(core: &mut Core, key: PromptKey) -> Result<()> {
    if let Some(b) = &mut core.connector.claude {
        b.held.remove(&key);
    }
    apply(core, Input::Resolved(key))
}

pub(super) fn drain(core: &mut Core, dir: &Path, id: &str) -> Result<()> {
    if !valid_agent(id) || !dir.is_dir() {
        return Ok(());
    }
    let mut files = std::fs::read_dir(dir)
        .map_err(|_| unavailable())?
        .flatten()
        .map(|e| e.path())
        .filter(|path| {
            path.file_name()
                .and_then(|n| n.to_str())
                .is_some_and(|n| n.starts_with("final-") && n.ends_with(".json"))
        })
        .collect::<Vec<_>>();
    files.sort();
    if files.is_empty() {
        return Ok(());
    }
    let read = |path: &Path| -> Result<Value> {
        let file = std::fs::File::open(path).map_err(|_| unavailable())?;
        serde_json::from_reader(std::io::Read::take(file, 256 * 1024)).map_err(|_| unknown())
    };
    let worker = read(&dir.join("worker.json"))?;
    let token = worker["token"].as_str().ok_or_else(unknown)?;
    for path in files {
        let replay = (|| -> Result<()> {
            let data = read(&path)?;
            let event = data["id"]
                .as_str()
                .filter(|s| s.len() <= 128)
                .ok_or_else(unknown)?;
            let params = &data["params"];
            if params["agent"] != id
                || !matches!(
                    params["event"].as_str(),
                    Some("Stop" | "StopFailure" | "SessionEnd")
                )
            {
                return Err(unknown());
            }
            if !core.state.received_final(id, event) {
                let r = ControlRequest {
                    protocol: terax_control_protocol::PROTOCOL_VERSION,
                    id: event.into(),
                    token: token.into(),
                    caller: Default::default(),
                    method: "worker_hook".into(),
                    params: params.clone(),
                };
                observe(core, &r, true)?;
            }
            Ok(())
        })();
        if let Err(e) = replay {
            if e.code == Code::Internal {
                return Err(e);
            }
            log::warn!("Setting aside invalid Claude event for {id} ({:?})", e.code);
            let name = format!(
                "rejected-{id}-{}",
                control::generate_token().map_err(|_| unavailable())?
            );
            if let Err(err) = std::fs::rename(&path, dir.parent().ok_or_else(unknown)?.join(name)) {
                log::warn!("Failed to quarantine event: {err}");
            }
            continue;
        }
        // Only unlink after the result, wake and receipt were committed together.
        std::fs::remove_file(path).map_err(|_| unavailable())?;
    }
    Ok(())
}

fn observe(core: &mut Core, r: &ControlRequest, replay: bool) -> Result<Reply> {
    let id = r.params["agent"].as_str().ok_or_else(unknown)?;
    let event = r.params["event"].as_str().ok_or_else(unknown)?;
    let p = &r.params["payload"];
    let sid = p["session_id"]
        .as_str()
        .filter(|s| valid_thread_id(s))
        .ok_or_else(unknown)?;
    // A saved event keeps its file until this succeeds.
    let report = if replay { apply } else { observed };
    let a = core.state.agent(id)?;
    if !live(a)
        || r.token.len() != 64
        || !core.state.worker_hash(id).is_some_and(|hash| {
            control::constant_time_eq(hash.as_bytes(), launch::digest(&r.token).as_bytes())
        })
    {
        return Err(unknown());
    }
    if event == "LaunchWithheld" {
        // A slow or mismatched receipt must not leave a worker waiting for
        // an assignment the CLI refused to send. Never bind a disputed UUID.
        if a.phase != AgentPhase::Starting {
            return Err(unknown());
        }
        apply(core, Input::WorkerBlocked {
            agent: id.into(),
            error: error(Code::AgentUnavailable, "Terax could not verify the launch in time. The task was withheld. Check Claude Code before retrying."),
        })?;
        return Ok(Reply::Output(json!({})));
    }
    let process = p["process"]
        .as_u64()
        .and_then(|n| u32::try_from(n).ok())
        .unwrap_or(0);
    let native = session(a).unwrap_or(sid).to_owned();
    let bound = core.state.hook_session(id);
    let current = bound.map_or(native.as_str(), |(s, _)| s.as_str());
    let rotate = current != sid
        && event == "SessionStart"
        && matches!(p["source"].as_str(), Some("clear" | "resume" | "compact"))
        && process > 1
        && bound.is_some_and(|(_, pid)| *pid == process);
    if current != sid && !rotate {
        return Err(unknown());
    }
    let remember = rotate || (bound.is_none() && process > 1);
    if a.native.is_none()
        && p.get("cwd").is_some_and(|v| {
            let Some(cwd) = v.as_str() else { return true };
            Path::new(cwd) != Path::new(&a.cwd)
                && !std::fs::canonicalize(cwd).is_ok_and(|reported| {
                    std::fs::canonicalize(&a.cwd).is_ok_and(|actual| actual == reported)
                })
        })
    {
        return Err(unknown());
    }
    if core.state.received_final(id, &r.id) {
        return Ok(Reply::Output(json!({})));
    }
    let b = core.connector.claude.as_mut().ok_or_else(unknown)?;
    if !b.accept_request(&r.id) && !replay {
        return Err(unknown());
    }
    if !matches!(
        event,
        "SessionStart"
            | "UserPromptSubmit"
            | "PermissionRequest"
            | "PostToolUse"
            | "PostToolUseFailure"
            | "Stop"
            | "StopFailure"
            | "SessionEnd"
    ) {
        return Err(unknown());
    }
    if a.native.is_none() || a.observed != Observed::Live {
        report(
            core,
            binding(
                id,
                &native,
                if event == "SessionStart" {
                    AgentPhase::Starting
                } else {
                    AgentPhase::Working
                },
            ),
        )?;
    }
    if remember {
        report(
            core,
            Input::HookSession {
                agent: id.into(),
                session: sid.into(),
                pid: process,
            },
        )?;
    }
    if !replay && (p["permission_mode"].is_string() || event == "SessionStart") {
        report(
            core,
            Input::ClaudeMode {
                agent: id.into(),
                mode: LeadMode::from_claude(p["permission_mode"].as_str()),
            },
        )?;
    }
    let sid = native.as_str();
    let agent = id.to_owned();
    let output = json!({});
    // Claude may omit tool_use_id on PermissionRequest. Only correlate a unique
    // exact tool and input pair in that case, never the most recent prompt.
    let fingerprint = || {
        format!(
            "input:{}:",
            launch::digest(&json!([p["tool_name"], p["tool_input"]]).to_string())
        )
    };
    let key = PromptKey {
        endpoint: ENDPOINT.into(),
        native: sid.into(),
        request: p["tool_use_id"]
            .as_str()
            .map(|s| format!("id:{s}"))
            .unwrap_or_else(|| format!("{}{}", fingerprint(), r.id)),
    };
    let phase = core.state.agent(id)?.phase;
    let commit = |core: &mut Core, observation| {
        report(
            core,
            Input::WorkerFinal {
                agent: id.into(),
                event: r.id.clone(),
                observation: Box::new(observation),
            },
        )
    };
    match event {
        "SessionEnd" if matches!(p["reason"].as_str(), Some("clear" | "resume" | "compact")) => {}
        "SessionEnd" => commit(core, Input::Ended { agent, error: None })?,
        "UserPromptSubmit" => {
            if let Some((mid, text)) = p["prompt"]
                .as_str()
                .and_then(|s| s.strip_prefix("[Terax "))
                .and_then(|s| s.split_once("] "))
            {
                if core.state.paste_matches(id, mid, text) {
                    report(
                        core,
                        Input::Acknowledged {
                            agent: agent.clone(),
                            message: mid.into(),
                        },
                    )?;
                }
            }
            report(core, Input::Working(agent))?;
        }
        "PermissionRequest" if core.state.reader_only(id) => {
            return Ok(Reply::Output(decision_output(
                AgentName::Claude,
                event,
                &HookDecision::Deny {
                    message: Some("This worker can only read files in the current folder.".into()),
                    interrupt: false,
                },
                &Value::Null,
            )));
        }
        "PermissionRequest" => {
            let tool = p["tool_name"].as_str().unwrap_or("Tool").to_owned();
            let input_preview = p
                .get("tool_input")
                .filter(|v| !v.is_null())
                .map(Value::to_string)
                .unwrap_or_default();
            let mut choices = vec![PromptChoice::Deny, PromptChoice::OpenTerminal];
            if p["tool_input_cut"] != true
                && !input_preview.is_empty()
                && !input_preview.contains('…')
            {
                choices.insert(0, PromptChoice::Allow);
            }
            let prompt = PromptKind::Tool {
                tool,
                input_preview,
            };
            apply(
                core,
                Input::Prompt {
                    key: key.clone(),
                    prompt,
                    choices,
                },
            )?;
            if !core.state.has_prompt(&key) {
                return Ok(Reply::Output(output));
            }
            let (tx, rx) = mpsc::sync_channel(1);
            let held = &mut core.connector.claude.as_mut().unwrap().held;
            if !held.contains_key(&key) {
                held.insert(key.clone(), tx);
                return Ok(Reply::Held(key, rx));
            }
        }
        "PostToolUse" | "PostToolUseFailure" => {
            if matches!(phase, AgentPhase::NeedsApproval | AgentPhase::NeedsInput)
                && !core.state.prompts().any(|prompt| prompt.agent == id)
            {
                // A restart drops held connections. Claude can still complete the tool in its own terminal.
                report(core, Input::Working(agent))?;
            } else if core.state.has_prompt(&key) {
                resolve(core, key)?;
            } else if p["tool_input_cut"] != true
                && p["tool_name"].is_string()
                && !p["tool_input"].is_null()
            {
                let prefix = fingerprint();
                let matches: Vec<_> = core
                    .state
                    .prompt_keys()
                    .filter(|k| {
                        k.endpoint == ENDPOINT && k.native == sid && k.request.starts_with(&prefix)
                    })
                    .take(2)
                    .cloned()
                    .collect();
                if let [key] = matches.as_slice() {
                    resolve(core, key.clone())?;
                }
            }
        }
        "Stop" | "StopFailure" if phase != AgentPhase::Stopping => {
            // The start of this turn may still wait for the disk.
            let unseen = replay || core.holding();
            if phase == AgentPhase::Starting || (phase == AgentPhase::Idle && unseen) {
                report(core, Input::Working(agent.clone()))?;
            }
            if phase == AgentPhase::Idle && !unseen {
                return Ok(Reply::Output(output));
            }
            if let Some(mid) = core.state.pending_continuation(id) {
                let message = mid.to_owned();
                let evidence = if p["stop_hook_active"] == true {
                    Input::Acknowledged {
                        agent: agent.clone(),
                        message,
                    }
                } else {
                    Input::SendFailed {
                        agent: agent.clone(),
                        message,
                        error: error(
                            Code::AgentUnavailable,
                            "Claude did not confirm the continuation",
                        ),
                    }
                };
                report(core, evidence)?;
            }
            if !unseen && event == "Stop" && p["stop_hook_active"] == false {
                if let Some((message, text)) = core.state.stop_message(id) {
                    let delivery = Input::WorkerFinal {
                        agent: agent.clone(),
                        event: r.id.clone(),
                        observation: Box::new(Input::StopDelivery {
                            agent: agent.clone(),
                            message: message.clone(),
                        }),
                    };
                    // Unrecorded, the same message would come a second time.
                    match apply(core, delivery) {
                        Err(_) if core.unsaved() => {}
                        sent => {
                            sent?;
                            return Ok(Reply::Output(json!({
                                "decision": "block",
                                "reason": format!("[Terax {message}] {text}"),
                            })));
                        }
                    }
                }
            }
            let text = p["last_assistant_message"]
                .as_str()
                .unwrap_or_default()
                .into();
            let status = if event == "Stop" {
                TurnStatus::Completed
            } else {
                TurnStatus::Failed
            };
            commit(
                core,
                Input::Finished {
                    agent,
                    status,
                    text,
                    continued: false,
                },
            )?;
        }
        _ => {}
    }
    Ok(Reply::Output(output))
}
