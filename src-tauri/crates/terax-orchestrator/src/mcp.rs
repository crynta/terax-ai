use super::*;
use serde_json::{json, Value};

#[derive(Deserialize)]
#[serde(
    tag = "tool",
    content = "args",
    rename_all = "snake_case",
    deny_unknown_fields
)]
#[allow(clippy::enum_variant_names)]
enum Tool {
    AgentStart {
        kind: AgentKind,
        name: String,
        task: String,
        worktree: Option<String>,
        model: Option<String>,
        effort: Option<String>,
        #[serde(default)]
        read_only: bool,
        #[serde(default)]
        network: bool,
    },
    AgentSend {
        agent: String,
        text: String,
    },
    AgentWait {
        agent: String,
        seconds: Option<u32>,
        after: Option<u64>,
    },
    AgentRead {
        agent: String,
        turn: Option<u32>,
    },
    AgentList {},
    AgentFlag {
        kind: FlagKind,
        text: Option<String>,
    },
    AgentStop {
        agent: String,
    },
}
#[derive(Deserialize, Clone, Copy, PartialEq, Debug)]
#[serde(rename_all = "snake_case")]
pub enum FlagKind {
    NeedsYou,
    Ready,
    Clear,
}

pub enum Call {
    Request(OrchRequest),
    Flag(FlagKind, String),
}

fn sentence(s: &str) -> bool {
    !s.is_empty() && s.trim() == s && s.chars().count() <= 140 && !s.chars().any(|c| {
        c.is_control()
            || matches!(c,'\u{2028}'..='\u{202e}'|'\u{2066}'..='\u{2069}'|'\u{200b}'..='\u{200f}')
    }) && !s.char_indices().any(|(i, c)| {
        matches!(c, '.' | '?' | '!' | '。' | '？' | '！')
            && s[i + c.len_utf8()..].starts_with(char::is_whitespace)
    })
}
pub fn parse(tool: &str, args: Value, cwd: &str) -> Result<Call> {
    let bad = || {
        error(
            Code::InvalidRequest,
            "Check tool name and arguments. Wait accepts 1 to 50 seconds.",
        )
    };
    if !args.is_object() || args.get("turn").is_some_and(Value::is_null) {
        return Err(bad());
    }
    let tool: Tool = serde_json::from_value(json!({"tool":tool,"args":args})).map_err(|_| bad())?;
    Ok(Call::Request(match tool {
        Tool::AgentFlag { kind, text } => {
            let text = text.unwrap_or_default();
            if if kind == FlagKind::Clear {
                !text.is_empty()
            } else {
                !sentence(&text)
            } {
                return Err(error(
                    Code::InvalidRequest,
                    "Use one plain sentence of up to 140 characters. Omit text for clear.",
                ));
            }
            return Ok(Call::Flag(kind, text));
        }
        Tool::AgentStart {
            kind,
            name,
            task,
            worktree,
            model,
            effort,
            read_only,
            network,
        } if matches!(
            kind,
            AgentKind::Claude | AgentKind::Codex | AgentKind::Antigravity
        ) => {
            policy::check_worker_network(network)?;
            OrchRequest::Start(StartRequest {
                kind,
                name,
                prompt: task,
                model,
                effort,
                workspace: worktree.map_or_else(
                    || Workspace::Cwd { path: cwd.into() },
                    |name| Workspace::NewTask { name },
                ),
                parent: None,
                access: Some(AccessProfile {
                    fs: if read_only {
                        FsAccess::ReadOnly
                    } else {
                        FsAccess::WorkspaceWrite
                    },
                    network: false,
                    // This is a request ceiling. Only the reducer has verified parent access.
                    approvals: ApprovalMode::Auto,
                }),
            })
        }
        Tool::AgentSend { agent, text } => OrchRequest::Send {
            agent,
            text,
            interrupt: false,
        },
        Tool::AgentWait {
            agent,
            seconds,
            after,
        } if (1..=50).contains(&seconds.unwrap_or(50)) => OrchRequest::Wait {
            agents: vec![agent],
            timeout_secs: seconds.unwrap_or(50),
            after,
        },
        Tool::AgentRead { agent, turn } if turn != Some(0) => OrchRequest::Read {
            agent,
            turn,
            max_bytes: None,
        },
        Tool::AgentList {} => OrchRequest::List {
            include_ended: false,
        },
        Tool::AgentStop { agent } => OrchRequest::Stop {
            agent,
            descendants: Descendants::Detach,
        },
        _ => return Err(bad()),
    }))
}

pub struct ReplyContext {
    access: Option<AccessProfile>,
    missing_result: Option<(AgentPhase, Option<Code>)>,
    reader_only: bool,
    manual: bool,
    queued: Option<(AgentId, u32, bool)>,
}

impl ReplyContext {
    // Capture only routing facts while the request is authorized. A long wait must
    // release the engine lock before receiving or formatting the response.
    pub fn capture(state: &State, caller: &OrchAgent, reply: &Reply) -> Self {
        let access = match reply {
            Reply::Ready(OrchResponse::Started { agent }) => state.launch_access(&agent.id),
            _ => None,
        };
        // A failed launch can end before any turn. Ended workers are absent
        // from agent_list. Only return the verified state and a stable code.
        let missing_result = match reply {
            Reply::Ready(OrchResponse::ReadResult {
                agent,
                result: None,
                ..
            }) => state
                .visible(Some(caller), agent)
                .ok()
                .filter(|a| a.observed == Observed::Live)
                .map(|a| (a.phase, a.error.as_ref().map(|e| e.code))),
            _ => None,
        };
        let queued = match reply {
            Reply::Ready(response @ (OrchResponse::Listed { .. } | OrchResponse::ReadResult { .. })) => state
                .queued_results(&caller.id)
                .find(|(id, result, _)| {
                    !matches!(response, OrchResponse::ReadResult {agent, result: Some(read), ..} if agent == id && read.turn == result.turn)
                        && state.visible(Some(caller), id).is_ok()
                })
                .map(|(id, result, manual)| (id.to_owned(), result.turn, manual)),
            _ => None,
        };
        Self {
            access,
            missing_result,
            reader_only: state.reader_only(&caller.id),
            manual: state.requires_result_read(caller),
            queued,
        }
    }

    fn guidance(&self) -> &'static str {
        if self.manual {
            "Background results stay queued. Use agent_read when ready or agent_wait if blocked. Do not poll."
        } else {
            "Terax attempts to notify the lead when ready. Continue working or use agent_wait if blocked. Do not poll."
        }
    }
}

pub fn render(response: &OrchResponse, context: ReplyContext) -> String {
    let mut output = match response {
        OrchResponse::Started { agent } if context.reader_only => format!(
            "Launch requested for Claude reader {} ({}). Startup is unconfirmed. Read-only files in the current folder. No shell, writes, network or delegation. {}",
            agent.id, agent.name, context.guidance()
        ),
        OrchResponse::Started { agent } => format!(
            "Launch requested for {} ({}). Startup is unconfirmed. Launch access {}. {}",
            agent.id,
            agent.name,
            json!(context.access),
            context.guidance()
        ),
        OrchResponse::Sent { delivery, .. } => format!("Message {delivery:?}."),
        OrchResponse::Stopped { agents } => format!("Stop requested for {}.", agents.join(", ")),
        OrchResponse::ReadResult { agent, result: None, .. } => {
            let status = match context.missing_result {
                Some((phase, Some(code))) if ended(phase) => format!("{phase:?} ({})",json!(code)),
                Some((phase, _)) => format!("{phase:?}"),
                None => "Unverified".into(),
            };
            format!("{agent} {status}. No matching result. Check Agents before retrying. Do not poll.")
        }
        OrchResponse::ReadResult {
            agent,
            result: Some(result),
            text,
            truncated,
        } => format!(
            "{agent} turn {} {:?}{}\n{text}",
            result.turn,
            result.status,
            if *truncated { " [truncated]" } else { "" }
        ),
        OrchResponse::Listed { agents } => agents
            .iter()
            .map(|a| {
                let status = if a.observed == Observed::Live {
                    format!("{:?}", a.phase)
                } else {
                    "Unverified".into()
                };
                format!("{} {:?} {} {status}", a.id, a.kind, a.name)
            })
            .collect::<Vec<_>>()
            .join("\n"),
        OrchResponse::Waited {
            cursor,
            timed_out,
            events,
        } => {
            if *timed_out {
                return format!(
                    "No new event during this wait. Cursor {cursor}. {}",
                    if context.manual {
                        "Use agent_read later for queued results. Do not poll."
                    } else {
                        "Use agent_read for a result retained after disconnect, or continue working. Do not poll."
                    }
                );
            }
            let mut lines = vec![format!(
                "Cursor {cursor}. Pass this as after on your next wait."
            )];
            for event in events {
                lines.push(match event {
                    OrchEvent::TurnFinished { agent, result, .. } => format!(
                        "{agent} turn {} {:?}{}: {}",
                        result.turn,
                        result.status,
                        if result.truncated {
                            " [preview, use agent_read for the latest result]"
                        } else {
                            ""
                        },
                        result.preview
                    ),
                    OrchEvent::PhaseChanged { agent, phase, .. } => {
                        let request = match phase {
                            AgentPhase::NeedsApproval => "approval",
                            AgentPhase::NeedsInput => "input",
                            _ => continue,
                        };
                        format!("{agent} requested {request}. Check Agents for pending decisions.")
                    }
                    OrchEvent::Ended { agent, phase, .. } => format!("{agent} ended ({phase:?}). Use agent_read for the last result or failure status."),
                    OrchEvent::MessageFailed { agent, error, .. } if matches!(error.code, Code::ConnectorDown | Code::Timeout | Code::AgentUnavailable | Code::AlreadyEnded) => format!(
                        "Delivery to {agent} is unconfirmed. Verify the destination before resending. Use agent_list to find retained results."
                    ),
                    OrchEvent::MessageFailed { agent, error, .. } => format!(
                        "Message to {agent} failed. {} Check agent_list before retrying.",
                        error.message
                    ),
                    _ => continue,
                });
            }
            lines.join("\n")
        }
        _ => unreachable!("person-only response"),
    };
    if context.reader_only && matches!(response, OrchResponse::Listed { .. }) {
        output.push_str("\nThis caller can launch only a Claude reader in the current folder. Set kind=claude and read_only=true. Omit worktree.");
    }
    // Allow room for the bounded request ID, JSON envelope, receipt and next-turn hint.
    // Logs can expand sixfold when encoded as a JSON string.
    const MAX_TEXT: usize = terax_control_protocol::MAX_MESSAGE_BYTES - 512;
    if output.len() > MAX_TEXT / 6 {
        let mut remaining = MAX_TEXT;
        for (index, ch) in output.char_indices() {
            let bytes = match ch {
                '"' | '\\' | '\n' | '\r' | '\t' | '\u{8}' | '\u{c}' => 2,
                '\0'..='\u{1f}' => 6,
                _ => ch.len_utf8(),
            };
            if bytes > remaining {
                output.truncate(index);
                output.push_str(" [truncated]");
                break;
            }
            remaining -= bytes;
        }
    }
    if let Some((id, turn, manual)) = context.queued {
        let label = if manual {
            "Delivery unconfirmed. Result retained"
        } else {
            "Queued result"
        };
        output.push_str(&format!(
            "\n{label}: use agent_read with agent={id} turn={turn}."
        ));
    }
    output
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn worker_start_accepts_only_offline_requests() {
        for kind in ["claude", "codex"] {
            let mut args = json!({"kind":kind,"name":"review","task":"check","read_only":true});
            for network in [None, Some(false)] {
                if let Some(value) = network {
                    args["network"] = json!(value);
                }
                let Call::Request(OrchRequest::Start(req)) =
                    parse("agent_start", args.clone(), "/").unwrap()
                else {
                    panic!()
                };
                assert_eq!(
                    req.access,
                    Some(AccessProfile {
                        fs: FsAccess::ReadOnly,
                        network: false,
                        approvals: ApprovalMode::Auto,
                    })
                );
            }
            args["network"] = json!(true);
            let err = parse("agent_start", args.clone(), "/").err().unwrap();
            assert_eq!(err.code, Code::InvalidRequest);
            assert!(err.message.contains("network"));
            for invalid in [json!("false"), json!(null), json!(1)] {
                args["network"] = invalid;
                assert!(parse("agent_start", args.clone(), "/").is_err());
            }
        }
    }

    #[test]
    fn person_actions_and_caller_overrides_are_refused() {
        for (tool, args) in [
            ("agent_answer", json!({})),
            (
                "agent_start",
                json!({"kind":"claude","name":"n","task":"t","parent":"ag_a"}),
            ),
            ("agent_list", json!({"agent":"a"})),
            (
                "agent_send",
                json!({"agent":"a","text":"t","interrupt":true}),
            ),
            ("agent_wait", json!({"agent":"a","seconds":51})),
            ("agent_read", json!({"agent":"a","turn":0})),
            ("agent_read", json!({"agent":"a","turn":null})),
            ("agent_read", json!({"agent":"a","turn":-1})),
            ("agent_read", json!({"agent":"a","turn":1,"caller":"other"})),
        ] {
            assert!(parse(tool, args, "/").is_err());
        }
    }
    #[test]
    fn flag_is_one_bounded_sentence_from_the_caller_only() {
        let parse_flag = |v| parse("agent_flag", v, "/");
        assert!(parse_flag(json!({"kind":"clear"})).is_ok());
        assert!(parse_flag(json!({"kind":"ready","text":"ł".repeat(140)})).is_ok());
        for v in [
            json!({"kind":"ready","text":"x".repeat(141)}),
            json!({"kind":"ready","text":"one. Two."}),
            json!({"kind":"needs_you","text":"decision\nnow"}),
            json!({"kind":"ready","text":"x","agent":"a"}),
            json!({"kind":"needs_you"}),
            json!({"kind":"clear","text":"x"}),
        ] {
            assert!(parse_flag(v).is_err());
        }
    }

    #[test]
    fn encoded_result_preserves_the_next_hint_under_the_wire_limit() {
        for ch in ['"', '\\', '\0', 'é'] {
            let response = OrchResponse::ReadResult {
                agent: "ag_000000000001".into(),
                result: Some(TurnResult {
                    turn: 2,
                    status: TurnStatus::Completed,
                    preview: String::new(),
                    truncated: true,
                    at: 1,
                }),
                text: ch.to_string().repeat(32768 / ch.len_utf8()),
                truncated: false,
            };
            let output = render(
                &response,
                ReplyContext {
                    manual: true,
                    missing_result: None,
                    reader_only: false,
                    access: None,
                    queued: Some(("ag_000000000001".into(), 1, false)),
                },
            );
            assert!(output.ends_with("turn=1."));
            assert_eq!(output.contains("[truncated]"), ch != 'é');
            let frame = terax_control_protocol::ControlResponse::success(
                "a".repeat(128),
                json!({"error":false,"text":output,"receipt":true}),
            );
            assert!(
                serde_json::to_vec(&frame).unwrap().len()
                    < terax_control_protocol::MAX_MESSAGE_BYTES
            );
        }
    }

    #[test]
    fn timeout_reports_only_observed_events() {
        for manual in [true, false] {
            let s = render(
                &OrchResponse::Waited {
                    events: vec![],
                    cursor: 7,
                    timed_out: true,
                },
                ReplyContext {
                    manual,
                    missing_result: None,
                    reader_only: false,
                    access: None,
                    queued: None,
                },
            );
            assert!(s.contains("Do not poll") && s.contains("7"));
            assert!(s.contains("agent_read"));
            assert!(!s.contains("automatically") && !s.contains("Still working"));
        }
    }

    #[test]
    fn a_lost_reply_is_not_proof_of_failure() {
        for code in [
            Code::ConnectorDown,
            Code::Timeout,
            Code::AgentUnavailable,
            Code::AlreadyEnded,
        ] {
            let response = OrchResponse::Waited {
                cursor: 3,
                timed_out: false,
                events: vec![OrchEvent::MessageFailed {
                    seq: 3,
                    agent: "lead".into(),
                    message: "m".into(),
                    error: error(code, "raw connector detail"),
                }],
            };
            let text = render(
                &response,
                ReplyContext {
                    manual: false,
                    missing_result: None,
                    reader_only: false,
                    access: None,
                    queued: None,
                },
            );
            assert!(
                text.contains("unconfirmed")
                    && !text.contains("raw connector detail")
                    && !text.contains("failed")
            );
        }
    }
}
