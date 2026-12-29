use super::*;
use futures_util::{SinkExt, StreamExt};
use tokio::net::{UnixListener, UnixStream};
use tokio_tungstenite::{accept_async, tungstenite::Message, WebSocketStream};

type Socket = WebSocketStream<UnixStream>;
const A: &str = "01a282fb-034e-7d33-a2e1-2f67e48f5bea";
const B: &str = "01a282fb-034e-7d33-a2e1-2f67e48f5beb";

async fn send(s: &mut Socket, v: Value) {
    s.send(Message::Text(v.to_string().into())).await.unwrap()
}
async fn read(s: &mut Socket) -> Value {
    let msg = tokio::time::timeout(Duration::from_secs(5), s.next())
        .await
        .unwrap()
        .unwrap()
        .unwrap();
    serde_json::from_str(msg.to_text().unwrap()).unwrap()
}
async fn rpc(s: &mut Socket, method: &str, result: Value) -> Value {
    let r = read(s).await;
    assert_eq!(r["method"], method);
    send(s, json!({"id":r["id"],"result":result})).await;
    r["params"].clone()
}
async fn accept(l: &UnixListener) -> Socket {
    let mut s = accept_async(l.accept().await.unwrap().0).await.unwrap();
    rpc(
        &mut s,
        "initialize",
        json!({"userAgent":"codex-tui/0.190.2 (test)"}),
    )
    .await;
    assert_eq!(read(&mut s).await["method"], "initialized");
    s
}
fn agent(id: &str, cwd: &str) -> Box<OrchAgent> {
    let mut state = State::default();
    state.connectors = vec![ConnectorStatus {
        kind: AgentKind::Codex,
        available: true,
        reason: None,
        version: None,
    }];
    let transition = state
        .reduce(
            Input::Request {
                caller: Caller::Person,
                request: OrchRequest::Start(StartRequest {
                    kind: AgentKind::Codex,
                    name: "test".into(),
                    prompt: "hello".into(),
                    workspace: Workspace::Project,
                    model: Some("gpt-6.2-sol".into()),
                    effort: Some("low".into()),
                    access: Some(AccessProfile {
                        fs: FsAccess::ReadOnly,
                        network: false,
                        approvals: ApprovalMode::AutoEdits,
                    }),
                    parent: None,
                }),
                location: Some(Location {
                    project: cwd.into(),
                    cwd: cwd.into(),
                    task_id: None,
                }),
            },
            1,
        )
        .unwrap();
    let Effect::Start { mut agent, .. } = transition.effects.into_iter().next().unwrap() else {
        panic!()
    };
    agent.id = id.into();
    agent
}

struct Harness {
    tx: Sender,
    events: UnboundedReceiver<Input>,
    reports: UnboundedReceiver<Result<String>>,
}
impl Harness {
    fn new(endpoint: Endpoint) -> Self {
        Self::with_ack(endpoint, |_| true)
    }
    fn with_ack(endpoint: Endpoint, ack: impl Fn(&Input) -> bool + Send + Sync + 'static) -> Self {
        let (tx, rx) = mpsc::unbounded_channel();
        let (sink, events) = mpsc::unbounded_channel();
        let (report, reports) = mpsc::unbounded_channel();
        let w = Worker {
            launch: None,
            threads: Default::default(),
            demand: false,
            rx,
            emit: Box::new(move |i| {
                let accepted = ack(&i);
                sink.send(i).is_ok() && accepted
            }),
            report: Box::new(move |r| {
                let _ = report.send(r);
            }),
        };
        tokio::spawn(w.drive(endpoint));
        Self {
            tx,
            events,
            reports,
        }
    }
    fn effect(&self, e: Effect) {
        self.tx.send(Work::Effect(e)).unwrap()
    }
    async fn next(&mut self) -> Input {
        tokio::time::timeout(Duration::from_secs(45), self.events.recv())
            .await
            .unwrap()
            .unwrap()
    }
    async fn start_worker(&mut self, s: &mut Socket) {
        let mut worker = agent(A, "/project");
        worker.parent = Some("parent".into());
        self.effect(Effect::Start {
            agent: worker,
            prompt: "test".into(),
        });
        rpc(s, "thread/start", session(A, "idle")).await;
        assert!(matches!(self.next().await, Input::Connected { .. }));
        rpc(s, "thread/name/set", json!({})).await;
        rpc(s, "turn/start", json!({"turn":{"id":"t"}})).await;
        assert!(matches!(self.next().await, Input::Working(_)));
    }
    async fn start(&mut self, s: &mut Socket, id: &str) {
        self.effect(Effect::Start {
            agent: agent(id, "/project"),
            prompt: "hello".into(),
        });
        let p = rpc(s, "thread/start", session(id, "idle")).await;
        assert_eq!(p["cwd"], "/project");
        assert_eq!(p["sandbox"], "read-only");
        assert_eq!(p["approvalPolicy"], "on-request");
        assert!(
            matches!(self.next().await,Input::Connected{agent,session} if agent==id && session.access.unwrap().fs==FsAccess::ReadOnly)
        );
        assert_eq!(rpc(s, "thread/name/set", json!({})).await["name"], "test");
        let p = rpc(s, "turn/start", json!({"turn":{"id":"t"}})).await;
        assert_eq!(p["cwd"], "/project");
        assert_eq!(p["effort"], "low");
        send(s, turn(id)).await;
        assert!(matches!(self.next().await,Input::Working(a) if a==id));
    }
}
fn turn(id: &str) -> Value {
    json!({"method":"turn/started","params":{"threadId":id,"turn":{"id":"t","status":"inProgress"}}})
}
fn session(id: &str, status: &str) -> Value {
    json!({"thread":{"id":id,"status":{"type":status}},"sandbox":{"type":"readOnly","networkAccess":false},
        "approvalPolicy":"on-request","approvalsReviewer":"user","cwd":"/project"})
}

fn server() -> (tempfile::TempDir, UnixListener, Harness) {
    let temp = tempfile::tempdir().unwrap();
    let path = temp.path().join("s");
    let listener = UnixListener::bind(&path).unwrap();
    (temp, listener, Harness::new(Endpoint::Owned(path)))
}

#[tokio::test]
async fn version_refused_before_any_thread() {
    let (_dir, l, mut h) = server();
    let mut s = accept_async(l.accept().await.unwrap().0).await.unwrap();
    rpc(
        &mut s,
        "initialize",
        json!({"userAgent":"codex-tui/0.177.9"}),
    )
    .await;
    let e = h.reports.recv().await.unwrap().unwrap_err();
    assert_eq!(e.code, Code::VersionUnsupported);
    assert!(e.message.contains("0.177.9"));
    assert!(s.next().await.is_none_or(|m| m.is_err()));
}

#[tokio::test]
async fn shared_approvals_parallel_threads_and_stop_failure() {
    let (_dir, l, mut h) = server();
    let mut s = accept(&l).await;
    h.start(&mut s, A).await;
    send(&mut s, turn(B)).await;
    send(&mut s, json!({"method":"unknown","params":{"threadId":A}})).await;
    h.start(&mut s, B).await;
    for id in [0, 1] {
        send(&mut s,json!({"method":"item/commandExecution/requestApproval","id":id,"params":{"threadId":A,"turnId":"t","cwd":"/project","command":"echo 1","extra":42}})).await;
    }
    let Input::Prompt { key, .. } = h.next().await else {
        panic!()
    };
    send(&mut s, turn(A)).await;
    let Input::Prompt { key: other, .. } = h.next().await else {
        panic!()
    };
    assert_ne!(key, other);
    h.effect(Effect::Answer(key.clone(), PromptAnswer::Allow));
    assert_eq!(
        read(&mut s).await,
        json!({"id":0,"result":{"decision":"accept"}})
    );
    for (id, expected) in [(1, other), (0, key)] {
        send(
            &mut s,
            json!({"method":"serverRequest/resolved","params":{"threadId":A,"requestId":id}}),
        )
        .await;
        assert!(matches!(h.next().await,Input::Resolved(k) if k==expected));
    }
    send(&mut s,json!({"method":"thread/tokenUsage/updated","params":{"threadId":B,"tokenUsage":{"last":{"totalTokens":15},"total":{"totalTokens":45},"modelContextWindow":100}}})).await;
    assert!(
        matches!(h.next().await,Input::Usage{agent,usage} if agent==B && usage.context_tokens==Some(15) && usage.total_tokens==Some(45))
    );
    h.effect(Effect::Stop(B.into()));
    let r = read(&mut s).await;
    assert_eq!(r["params"], json!({"threadId":B,"turnId":"t"}));
    send(
        &mut s,
        json!({"id":r["id"],"error":{"code":-32000,"message":"busy"}}),
    )
    .await;
    assert!(matches!(h.next().await,Input::StopFailed{agent,..} if agent==B));
    h.effect(Effect::Stop(B.into()));
    rpc(&mut s, "turn/interrupt", json!({})).await;
    rpc(
        &mut s,
        "thread/unsubscribe",
        json!({"status":"unsubscribed"}),
    )
    .await;
    assert!(matches!(h.next().await,Input::Ended{agent,error:None} if agent==B));
}

#[tokio::test]
async fn idle_codex_lead_starts_a_turn_and_requires_matching_client_evidence() {
    let (_dir, listener, mut h) = server();
    let mut socket = accept(&listener).await;
    h.start(&mut socket, A).await;
    send(&mut socket, json!({"method":"turn/completed","params":{"threadId":A,"turn":{"id":"t","status":"completed"}}})).await;
    assert!(matches!(h.next().await, Input::CompletedTurn { .. }));
    h.effect(Effect::Send {
        agent: A.into(),
        message: "wake".into(),
        text: "done".into(),
        interrupt: false,
    });
    let params = rpc(&mut socket, "turn/start", json!({"turn":{"id":"next"}})).await;
    assert_eq!(params["clientUserMessageId"], "wake");
    assert!(matches!(h.next().await, Input::Working(_)));
    for id in ["other", "wake", "wake"] {
        send(&mut socket, json!({"method":"item/completed","params":{"threadId":A,"turnId":"next","item":{"type":"userMessage","clientId":id}}})).await;
    }
    assert!(matches!(h.next().await, Input::Acknowledged {message, ..} if message == "wake"));
    send(&mut socket, json!({"method":"turn/completed","params":{"threadId":A,"turn":{"id":"next","status":"completed"}}})).await;
    assert!(matches!(h.next().await, Input::CompletedTurn { .. }));
}

#[tokio::test]
async fn steer_waits_for_matching_item_and_requeues_stale_turn() {
    let (_dir, l, mut h) = server();
    let mut s = accept(&l).await;
    h.start(&mut s, A).await;
    let message = |id: &str| Effect::Send {
        agent: A.into(),
        message: id.into(),
        text: "same".into(),
        interrupt: false,
    };
    h.effect(message("one"));
    let p = rpc(&mut s, "turn/steer", json!({"turnId":"t"})).await;
    assert_eq!(p["expectedTurnId"], "t");
    assert_eq!(p["clientUserMessageId"], "one");
    for id in ["other", "one"] {
        send(&mut s,json!({"method":"item/completed","params":{"threadId":A,"turnId":"t","item":{"type":"userMessage","clientId":id}}})).await;
    }
    assert!(matches!(h.next().await,Input::Acknowledged{message,..} if message=="one"));
    h.effect(message("two"));
    let req = read(&mut s).await;
    send(
        &mut s,
        json!({"id":req["id"],"error":{"code":-32600,"message":"unexpected turn id"}}),
    )
    .await;
    assert!(matches!(h.next().await,Input::Requeue{message,..} if message=="two"));
    let p = rpc(&mut s, "thread/resume", session(A, "active")).await;
    assert_eq!(p["threadId"], A);
    rpc(
        &mut s,
        "thread/turns/list",
        json!({"data":[{"id":"new","status":"inProgress"}]}),
    )
    .await;
    assert!(
        matches!(h.next().await,Input::Connected{session,..} if session.phase==AgentPhase::Working)
    );
    h.effect(message("two"));
    assert_eq!(
        rpc(&mut s, "turn/steer", json!({"turnId":"new"})).await["expectedTurnId"],
        "new"
    );
}

#[tokio::test]
async fn disconnect_recovers_finished_turn_without_listing_threads() {
    let (_dir, l, mut h) = server();
    let mut s = accept(&l).await;
    h.start(&mut s, A).await;
    drop(s);
    assert!(matches!(h.next().await, Input::Disconnected { .. }));
    let mut s = accept(&l).await;
    let p = rpc(&mut s, "thread/resume", session(A, "idle")).await;
    assert_eq!(
        p,
        json!({"threadId":A,"cwd":"/project","excludeTurns":true})
    );
    rpc(&mut s,"thread/turns/list",json!({"data":[{"id":"t","status":"completed","items":[{"type":"agentMessage","text":"done"}]}]})).await;
    assert!(matches!(h.next().await, Input::Connected { .. }));
    assert!(
        matches!(h.next().await,Input::CompletedTurn{agent,text,..} if agent==A && text=="done")
    );
}

#[tokio::test]
#[ignore = "requires a private test server and isolated working directory"]
async fn owned_smoke() {
    let cwd = std::env::var("TERAX_TEST_CWD").unwrap();
    let mut h = Harness::new(Endpoint::Owned(
        std::env::var_os("TERAX_TEST_SOCKET").unwrap().into(),
    ));
    println!("version {}", h.reports.recv().await.unwrap().unwrap());
    let mut launch = agent("owned", &cwd);
    launch.access = Some(AccessProfile {
        fs: FsAccess::WorkspaceWrite,
        approvals: ApprovalMode::Ask,
        network: false,
    });
    h.effect(Effect::Start{agent:launch,prompt:"Request escalated permission to run exactly /bin/echo OWNED_OK once. Reply only OWNED_OK. No other actions.".into()});
    let mut approved = false;
    let mut done = false;
    let mut acknowledged = false;
    loop {
        match h.next().await {
            Input::Connected { session, .. } => println!(
                "bound {:?} {:?} {:?}",
                session.native, session.phase, session.access
            ),
            Input::Working(_) => println!("working"),
            Input::Prompt {
                key,
                prompt: PromptKind::Command { command, .. },
                ..
            } => {
                println!("approve {command}");
                assert!(matches!(
                    command.as_str(),
                    "/bin/echo OWNED_OK"
                        | "/bin/zsh -lc '/bin/echo OWNED_OK'"
                        | "/bin/bash -lc '/bin/echo OWNED_OK'"
                ));
                h.effect(Effect::Answer(key, PromptAnswer::Allow));
                approved = true;
            }
            Input::Resolved(_) => println!("resolved"),
            Input::CompletedTurn { status, text, .. } => {
                println!("result {status:?} {text}");
                assert_eq!(text.trim(), "OWNED_OK");
                assert!(approved);
                if done {
                    assert!(acknowledged);
                    h.effect(Effect::Stop("owned".into()));
                } else {
                    done = true;
                    h.effect(Effect::Send {
                        agent: "owned".into(),
                        message: "msg_000000000001".into(),
                        text: "Reply only OWNED_OK.".into(),
                        interrupt: false,
                    });
                }
            }
            Input::Ended { error, .. } => {
                assert_eq!(error, None);
                assert!(done);
                println!("stopped");
                break;
            }
            Input::Acknowledged { message, .. } => {
                println!("acknowledged {message}");
                acknowledged = true;
            }
            Input::Usage { .. } => {}
            other => panic!("unexpected {other:?}"),
        }
    }
}

#[test]
fn unknown_effective_policy_is_not_the_requested_access() {
    let mut reply = session(A, "idle");
    reply["approvalsReviewer"] = Value::Null;
    assert_eq!(protocol::effective(&reply), None);
    reply["approvalsReviewer"] = json!("user");
    reply["sandbox"] = json!({"type":"workspaceWrite"});
    assert_eq!(protocol::effective(&reply), None);
    reply["sandbox"] = json!({"type":"dangerFullAccess"});
    assert_eq!(protocol::effective(&reply).unwrap().fs, FsAccess::Full);
    assert!(protocol::effective(&reply).unwrap().network);
}

#[tokio::test]
async fn no_reconnect_without_demand_and_explicit_retry_works() {
    let (_dir, l, mut h) = server();
    let s = accept(&l).await;
    assert!(h.reports.recv().await.unwrap().is_ok());
    drop(s);
    assert!(matches!(h.next().await, Input::Disconnected { .. }));
    assert!(h.reports.recv().await.unwrap().is_err());
    assert!(
        tokio::time::timeout(Duration::from_millis(1150), l.accept())
            .await
            .is_err()
    );
    let (tx, rx) = std::sync::mpsc::sync_channel(1);
    h.tx.send(Work::Probe(tx)).unwrap();
    let _s = accept(&l).await;
    assert!(h.reports.recv().await.unwrap().is_ok());
    assert_eq!(rx.try_recv(), Ok(Ok(())));
}

#[tokio::test]
async fn immediate_stop_uses_turn_start_reply_before_notification() {
    let (_dir, l, mut h) = server();
    let mut s = accept(&l).await;
    h.effect(Effect::Start {
        agent: agent(A, "/project"),
        prompt: "hello".into(),
    });
    rpc(&mut s, "thread/start", session(A, "idle")).await;
    assert!(matches!(h.next().await, Input::Connected { .. }));
    rpc(&mut s, "thread/name/set", json!({})).await;
    h.effect(Effect::Stop(A.into()));
    rpc(
        &mut s,
        "turn/start",
        json!({"turn":{"id":"t","status":"inProgress"}}),
    )
    .await;
    assert!(matches!(h.next().await, Input::Working(_)));
    assert_eq!(
        rpc(&mut s, "turn/interrupt", json!({})).await["turnId"],
        "t"
    );
    rpc(
        &mut s,
        "thread/unsubscribe",
        json!({"status":"unsubscribed"}),
    )
    .await;
    assert!(matches!(h.next().await, Input::Ended { error: None, .. }));
}

#[test]
fn granular_without_command_prompts_allows_a_verified_list_and_read_only_haiku() {
    let mut state = State::default();
    state.connectors.push(ConnectorStatus {
        kind: AgentKind::Claude,
        available: true,
        version: None,
        reason: None,
    });
    let location = Location {
        project: "/project".into(),
        cwd: "/project".into(),
        task_id: None,
    };
    let mut reply = session(A, "active");
    reply["approvalsReviewer"] = json!("auto_review");
    reply["sandbox"] = json!({"type":"workspaceWrite","networkAccess":false});
    reply["approvalPolicy"] = json!({"granular":{
        "sandbox_approval":false,"rules":false,"request_permissions":true,
        "skill_approval":false,"mcp_elicitations":true
    }});
    for (tool, arguments) in [
        ("agent_list", json!({})),
        (
            "agent_start",
            json!({"kind":"claude","name":"Rate check","task":"Check rates","model":"claude-haiku-5-5","read_only":true}),
        ),
    ] {
        let call = join::Call {
            key: join::Key {
                endpoint: ENDPOINT.into(),
                thread: A.into(),
                call: "launch".into(),
            },
            turn: "turn".into(),
            project: "/project".into(),
            server: "terax".into(),
            tool: tool.into(),
            arguments,
        };
        reply["thread"]["turns"] = json!([{"id":"turn","status":"inProgress","items":[{
            "type":"mcpToolCall","id":"launch","server":"terax","tool":tool,
            "status":"inProgress","arguments":call.arguments
        }]}]);
        let verified = active_call(&reply, &call, "/project").unwrap();
        assert_eq!(verified.mode, LeadMode::CodexReader);
        assert_eq!(verified.session.access.unwrap().fs, FsAccess::ReadOnly);
        assert!(protocol::worker_access(&reply).is_none());
        let adopted = state
            .reduce(
                Input::Adopt {
                    session: verified.session,
                    mode: verified.mode,
                    location: location.clone(),
                    surface: Surface::Headless,
                },
                1,
            )
            .unwrap();
        let OrchResponse::Started { agent } = adopted.response else {
            panic!()
        };
        let mcp::Call::Request(request) = mcp::parse(tool, call.arguments, &location.cwd).unwrap()
        else {
            panic!()
        };
        let out = adopted
            .state
            .reduce(
                Input::Request {
                    caller: Caller::Agent { id: agent.id },
                    request,
                    location: Some(location.clone()),
                },
                2,
            )
            .unwrap();
        state = out.state;
        if tool == "agent_list" {
            assert!(matches!(out.response, OrchResponse::Listed { .. }) && out.effects.is_empty());
        } else {
            let [Effect::Start { agent, .. }] = &out.effects[..] else {
                panic!()
            };
            assert!(state.reader_only(&agent.id));
            assert_eq!(agent.model.as_deref(), Some("claude-haiku-5-5"));
            assert_eq!(agent.kind, AgentKind::Claude);
        }
    }
}

#[test]
fn verified_granular_codex_leads_keep_their_sandbox_and_reviewer() {
    let call = join::Call {
        key: join::Key {
            endpoint: ENDPOINT.into(),
            thread: A.into(),
            call: "launch".into(),
        },
        turn: "turn".into(),
        project: "/project".into(),
        server: "terax".into(),
        tool: "agent_start".into(),
        arguments: json!({"kind":"claude","name":"Rate check","task":"Check rates","read_only":true}),
    };
    let mut reply = session(A, "active");
    reply["thread"]["turns"] = json!([{"id":"turn","status":"inProgress","items":[{
        "type":"mcpToolCall","id":"launch","server":"terax","tool":"agent_start",
        "status":"inProgress","arguments":call.arguments
    }]}]);
    for reviewer in ["user", "auto_review", "guardian_subagent"] {
        reply["approvalsReviewer"] = json!(reviewer);
        for granular in [
            json!({"sandbox_approval":true,"rules":true,"mcp_elicitations":true}),
            json!({"sandbox_approval":true,"rules":true,"mcp_elicitations":true,"request_permissions":true,"skill_approval":false}),
            json!({"sandbox_approval":true,"rules":true,"mcp_elicitations":true,"request_permissions":false,"skill_approval":false}),
        ] {
            reply["approvalPolicy"] = json!({"granular":granular});
            let access = active_call(&reply, &call, "/project")
                .unwrap()
                .session
                .access
                .unwrap();
            assert_eq!(
                access,
                AccessProfile {
                    fs: FsAccess::ReadOnly,
                    network: false,
                    approvals: if reviewer == "auto_review" {
                        ApprovalMode::Auto
                    } else {
                        ApprovalMode::Ask
                    }
                }
            );
            let lead = resumed_lead(&reply, A, "/project").unwrap();
            assert_eq!(lead.mode, LeadMode::Standard);
            assert_eq!(lead.session.access, Some(access));
            assert!(protocol::worker_access(&reply).is_none());
            assert!(active_call(&reply, &call, "/other").is_err());
        }
    }
    reply["sandbox"] =
        json!({"type":"workspaceWrite","networkAccess":true,"writableRoots":["/extra"]});
    let lead = active_call(&reply, &call, "/project")
        .unwrap()
        .session
        .access
        .unwrap();
    assert_eq!(lead.fs, FsAccess::WorkspaceWrite);
    let worker = cap_access(
        AccessProfile {
            fs: FsAccess::Full,
            network: false,
            approvals: ApprovalMode::Never,
        },
        lead,
        false,
    );
    assert_eq!(
        worker,
        AccessProfile {
            fs: FsAccess::WorkspaceWrite,
            network: false,
            approvals: ApprovalMode::Ask
        }
    );
    let launch = protocol::launch_policy(worker, true);
    assert_eq!(launch["approvalPolicy"], "untrusted");
    assert_eq!(launch["approvalsReviewer"], "user");
    assert_eq!(
        launch["config"]["sandbox_workspace_write.writable_roots"],
        json!([])
    );
    assert_eq!(
        launch["config"]["sandbox_workspace_write.network_access"],
        false
    );
    let policy = reply["approvalPolicy"].clone();
    for key in ["sandbox_approval", "rules", "mcp_elicitations"] {
        reply["approvalPolicy"] = policy.clone();
        reply["approvalPolicy"]["granular"][key] = json!(false);
        assert_eq!(
            active_call(&reply, &call, "/project").unwrap().mode,
            LeadMode::CodexReader
        );
        assert_eq!(
            resumed_lead(&reply, A, "/project").unwrap().mode,
            LeadMode::CodexReader
        );
    }
    for bad in [
        json!({"granular":{}}),
        json!({"granular":true}),
        json!({"granular":{"sandbox_approval":1,"rules":true,"mcp_elicitations":true}}),
        json!({"granular":{"sandbox_approval":true,"rules":true,"mcp_elicitations":true,"request_permissions":null}}),
        json!({"granular":{"sandbox_approval":true,"rules":true,"mcp_elicitations":true,"other":true}}),
        json!({"granular":policy["granular"],"other":{}}),
    ] {
        reply["approvalPolicy"] = bad;
        assert!(active_call(&reply, &call, "/project").is_err());
    }
    reply["approvalPolicy"] = policy;
    reply["approvalsReviewer"] = json!("unknown");
    assert!(active_call(&reply, &call, "/project").is_err());
    reply["approvalsReviewer"] = json!("user");
    reply["thread"]["turns"][0]["items"][0]["arguments"]["read_only"] = json!(false);
    assert!(active_call(&reply, &call, "/project").is_err());
}

#[test]
fn only_live_exact_calls_can_be_adopted() {
    let call = join::Call {
        key: join::Key {
            endpoint: ENDPOINT.into(),
            thread: A.into(),
            call: "call".into(),
        },
        turn: "turn".into(),
        project: "/project".into(),
        server: "terax".into(),
        tool: "agent_list".into(),
        arguments: json!({}),
    };
    let mut v = session(A, "active");
    v["thread"]["turns"] = json!([{"id":"turn","status":"inProgress","items":[{"type":"mcpToolCall","id":"call","server":"terax","tool":"agent_list","status":"inProgress","arguments":{}}]}]);
    assert!(active_call(&v, &call, "/project").is_ok());
    assert!(active_call(&v, &call, "/other").is_err());
    for key in ["id", "server", "tool", "arguments", "status", "type"] {
        let mut bad = v.clone();
        bad["thread"]["turns"][0]["items"][0][key] = json!("completed");
        assert!(active_call(&bad, &call, "/project").is_err());
    }
    v["thread"]["turns"][0]["status"] = json!("completed");
    assert!(active_call(&v, &call, "/project").is_err());
}

#[test]
fn model_selection_uses_advertised_efforts_and_lists_ambiguous_names() {
    let models = ["gpt-42-astra", "gpt-43-astra"].map(|s| Model {
        id: s.into(),
        efforts: vec!["new".into()],
        default: true,
    });
    let mut r = StartRequest {
        kind: AgentKind::Codex,
        name: "test".into(),
        prompt: "test".into(),
        workspace: Workspace::Project,
        model: Some("Astra new".into()),
        effort: None,
        parent: None,
        access: None,
    };
    let err = select(&mut r, &models).unwrap_err();
    assert!(models.iter().all(|m| err.message.contains(&m.id)));
    assert_eq!(r.effort.as_deref(), Some("new"));
    r.model = Some(models[1].id.clone());
    r.effort = Some("high".into());
    assert!(select(&mut r, &models).unwrap_err().message.contains("new"));
    r.effort = Some("new".into());
    select(&mut r, &models).unwrap();
}

#[tokio::test]
async fn model_list_paginates_and_caches_on_one_connection() {
    let (_dir, l, h) = server();
    let mut s = accept(&l).await;
    let tx = h.tx.clone();
    let listing = tokio::task::spawn_blocking(move || {
        for _ in 0..2 {
            let models = query(&tx, Work::Models).unwrap();
            assert_eq!(models.len(), 2);
            assert!(models[0].default);
            assert_eq!(models[1].efforts, ["future"]);
        }
    });
    let first = rpc(
        &mut s,
        "model/list",
        json!({"data":[{"model":"alpha","isDefault":true}],"nextCursor":"page2"}),
    )
    .await;
    assert!(first["cursor"].is_null());
    let second=rpc(&mut s,"model/list",json!({"data":[{"model":"beta","supportedReasoningEfforts":[{"reasoningEffort":"future"}]}]})).await;
    assert_eq!(second["cursor"], "page2");
    tokio::time::timeout(Duration::from_secs(2), listing)
        .await
        .unwrap()
        .unwrap();
}

#[test]
fn resume_requires_the_exact_loaded_thread_and_current_access() {
    let mut v = session(A, "idle");
    let lead = resumed_lead(&v, A, "/project").unwrap();
    assert!(lead.turn.is_none() && lead.session.phase == AgentPhase::Idle);
    assert!(resumed_lead(&v, B, "/project").is_err());
    assert!(resumed_lead(&v, A, "/different").is_err());
    assert!(resumed_lead(&session(A, "notLoaded"), A, "/project").is_err());
    v["sandbox"] = Value::Null;
    assert!(resumed_lead(&v, A, "/project").is_err());
    let mut busy = session(A, "active");
    assert!(resumed_lead(&busy, A, "/project").is_err());
    busy["thread"]["turns"] = json!([{"id":"turn","status":"inProgress"}]);
    assert_eq!(
        resumed_lead(&busy, A, "/project").unwrap().turn.as_deref(),
        Some("turn")
    );
}

#[test]
fn worker_start_excludes_inherited_write_grants() {
    let mut worker = agent(A, "/project");
    let policy = AccessProfile {
        fs: FsAccess::WorkspaceWrite,
        network: false,
        approvals: ApprovalMode::Ask,
    };
    let lead = protocol::start(&worker, policy);
    assert!(lead["config"]
        .get("sandbox_workspace_write.writable_roots")
        .is_none());
    worker.parent = Some("parent".into());
    let params = protocol::start(&worker, policy);
    let config = &params["config"];
    assert_eq!(config["sandbox_workspace_write.writable_roots"], json!([]));
    assert_eq!(config["sandbox_workspace_write.network_access"], false);
    assert_eq!(
        config["sandbox_workspace_write.exclude_tmpdir_env_var"],
        true
    );
    assert_eq!(config["sandbox_workspace_write.exclude_slash_tmp"], true);
}

#[tokio::test]
async fn reconnect_reapplies_the_workers_policy_before_reading_any_results() {
    let (_dir, l, mut h) = server();
    let mut s = accept(&l).await;
    let mut worker = agent(A, "/project");
    worker.parent = Some("parent".into());
    worker.access = Some(AccessProfile {
        fs: FsAccess::WorkspaceWrite,
        network: false,
        approvals: ApprovalMode::Ask,
    });
    h.effect(Effect::Start {
        agent: worker,
        prompt: "test".into(),
    });
    let mut reply = session(A, "idle");
    reply["approvalPolicy"] = json!("untrusted");
    reply["sandbox"] = json!({"type":"workspaceWrite","networkAccess":false,"writableRoots":[],
        "excludeTmpdirEnvVar":true,"excludeSlashTmp":true});
    let start = rpc(&mut s, "thread/start", reply.clone()).await;
    assert!(matches!(h.next().await, Input::Connected { session, .. } if session.access.is_some()));
    rpc(&mut s, "thread/name/set", json!({})).await;
    rpc(&mut s, "turn/start", json!({"turn":{"id":"t"}})).await;
    assert!(matches!(h.next().await, Input::Working(_)));
    drop(s);
    assert!(matches!(h.next().await, Input::Disconnected { .. }));
    let mut s = accept(&l).await;
    reply["sandbox"]["writableRoots"] = json!(["/another-project"]);
    let resume = rpc(&mut s, "thread/resume", reply).await;
    for key in ["sandbox", "config", "approvalsReviewer", "approvalPolicy"] {
        assert_eq!(resume[key], start[key], "{key}");
    }
    assert!(matches!(h.next().await, Input::WorkerStale(_)));
    h.effect(Effect::Send {
        agent: A.into(),
        message: "one".into(),
        text: "private".into(),
        interrupt: false,
    });
    assert!(
        matches!(h.next().await, Input::Requeue { agent, message } if agent == A && message == "one")
    );
    // A blocked worker must not disconnect the daemon for other projects.
    h.start(&mut s, B).await;
    drop(s);
    assert!(matches!(h.next().await, Input::Disconnected { .. }));
    let mut s = accept(&l).await;
    let mut online = session(A, "idle");
    online["sandbox"]["networkAccess"] = json!(true);
    rpc(&mut s, "thread/resume", online).await;
    assert!(matches!(h.next().await, Input::WorkerStale(_)));
    rpc(&mut s, "thread/resume", session(B, "idle")).await;
    rpc(&mut s, "thread/turns/list", json!({"data":[]})).await;
    assert!(matches!(h.next().await, Input::Connected { agent, .. } if agent == B));
    let tx = h.tx.clone();
    let retry =
        tokio::task::spawn_blocking(move || query(&tx, |reply| Work::Recheck(A.into(), reply)));
    // The person changed the approval policy. Only the sandbox had to be repaired.
    let verified = session(A, "idle");
    let retry_params = rpc(&mut s, "thread/resume", verified).await;
    assert_eq!(retry_params["approvalPolicy"], "untrusted");
    rpc(&mut s, "thread/turns/list", json!({"data":[{"id":"t","status":"completed","items":[{"type":"agentMessage","text":"restored"}]}]})).await;
    retry.await.unwrap().unwrap();
    assert!(
        matches!(h.next().await, Input::Connected { agent, session } if agent == A && session.access.unwrap().approvals == ApprovalMode::AutoEdits)
    );
    assert!(matches!(h.next().await, Input::CompletedTurn { text, .. } if text == "restored"));
}

#[test]
fn verified_codex_policy_sets_the_offline_worker_ceiling() {
    for (policy, reviewer, expected) in [
        ("untrusted", "user", ApprovalMode::Ask),
        ("on-request", "user", ApprovalMode::AutoEdits),
        ("on-request", "auto_review", ApprovalMode::Auto),
        ("never", "user", ApprovalMode::Auto),
    ] {
        let mut reply = session(A, "active");
        reply["approvalPolicy"] = json!(policy);
        reply["approvalsReviewer"] = json!(reviewer);
        assert_eq!(protocol::lead_access(&reply).unwrap().0.approvals, expected);
    }
}

#[test]
fn managed_permission_expansion_requires_the_native_terminal() {
    let mut worker = agent(A, "/project");
    worker.parent = Some("parent".into());
    let mut t = Thread::new(&worker, A.into(), None);
    t.active = Some("t".into());
    let request = json!({"method":"item/permissions/requestApproval","id":9,"params":{
        "threadId": A, "turnId":"t", "permissions":{"network":{"enabled":true}}
    }});
    let (tx, rx) = std::sync::mpsc::channel();
    t.event(request, &move |input| tx.send(input).is_ok());
    let Input::Prompt { choices, .. } = rx.try_recv().unwrap() else {
        panic!()
    };
    assert_eq!(choices, [PromptChoice::Deny, PromptChoice::OpenTerminal]);
    let req = &t.requests["9"];
    assert!(req.answer(&PromptAnswer::Allow).is_err());
    let deny = req.answer(&PromptAnswer::Deny { message: None }).unwrap();
    assert_eq!(deny["result"]["permissions"], json!({}));
}

#[test]
fn worker_policy_requires_positive_evidence_of_restricted_writes() {
    let mut reply = session(A, "idle");
    assert!(protocol::worker_access(&reply).is_some());
    reply["sandbox"] = json!({"type":"workspaceWrite","networkAccess":false,"writableRoots":[],
        "excludeTmpdirEnvVar":true,"excludeSlashTmp":true});
    assert!(protocol::worker_access(&reply).is_some());
    for (field, invalid) in [
        ("writableRoots", json!(["/outside"])),
        ("networkAccess", json!(true)),
        ("excludeSlashTmp", json!(false)),
        ("excludeTmpdirEnvVar", json!(false)),
    ] {
        for value in [invalid, Value::Null] {
            let mut bad = reply.clone();
            bad["sandbox"][field] = value;
            assert!(protocol::worker_access(&bad).is_none());
        }
    }
    assert!(protocol::effective(&reply).is_some());
}

#[tokio::test]
async fn rejected_worker_rebind_keeps_a_concurrent_send_off_the_wire() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("s");
    let listener = UnixListener::bind(&path).unwrap();
    let mut h = Harness::with_ack(
        Endpoint::Owned(path),
        |i| !matches!(i, Input::Connected { session, .. } if session.phase == AgentPhase::Idle),
    );
    let mut s = accept(&listener).await;
    h.start_worker(&mut s).await;
    drop(s);
    assert!(matches!(h.next().await, Input::Disconnected { .. }));
    let mut s = accept(&listener).await;
    rpc(&mut s, "thread/resume", session(A, "idle")).await;
    h.effect(Effect::Send {
        agent: A.into(),
        message: "unsent".into(),
        text: "keep me".into(),
        interrupt: false,
    });
    rpc(&mut s, "thread/turns/list", json!({"data":[]})).await;
    assert!(matches!(h.next().await, Input::Connected { .. }));
    assert!(matches!(h.next().await, Input::Requeue { message, .. } if message == "unsent"));
    h.start(&mut s, B).await;
}

#[tokio::test]
async fn ambiguous_steer_errors_do_not_start_a_second_submission() {
    let (_dir, l, mut h) = server();
    let mut s = accept(&l).await;
    h.start_worker(&mut s).await;
    for (n, code, reason) in [
        ("one", -32600, "failed to return response"),
        (
            "legacy",
            -32600,
            "unexpected turn id while committing reply",
        ),
        ("two", -32603, "no active turn to steer"),
        (
            "three",
            -32600,
            "no active turn to steer after transport failure",
        ),
        (
            "four",
            -32600,
            "expected active turn id `other` but found `live`",
        ),
    ] {
        h.effect(Effect::Send {
            agent: A.into(),
            message: n.into(),
            text: "follow up".into(),
            interrupt: false,
        });
        let steer = read(&mut s).await;
        assert_eq!(steer["method"], "turn/steer");
        send(
            &mut s,
            json!({"id":steer["id"],"error":{"code":code,"message":reason}}),
        )
        .await;
        assert!(
            matches!(h.next().await,Input::SendFailed{message,error,..} if message==n && error.code!=Code::TargetBusyAtPrompt)
        );
    }
}

#[tokio::test]
async fn busy_worker_resume_failure_does_not_discard_the_requeued_message() {
    let (_dir, l, mut h) = server();
    let mut s = accept(&l).await;
    h.start_worker(&mut s).await;
    h.effect(Effect::Send {
        agent: A.into(),
        message: "one".into(),
        text: "keep me".into(),
        interrupt: false,
    });
    let steer = read(&mut s).await;
    assert_eq!(steer["method"], "turn/steer");
    send(
        &mut s,
        json!({"id":steer["id"],"error":{"code":-32600,"message":"no active turn to steer"}}),
    )
    .await;
    assert!(matches!(h.next().await, Input::Requeue { message, .. } if message == "one"));
    rpc(&mut s, "thread/resume", session(A, "active")).await;
    let history = read(&mut s).await;
    assert_eq!(history["method"], "thread/turns/list");
    send(
        &mut s,
        json!({"id":history["id"],"error":{"code":-32600,"message":"unavailable"}}),
    )
    .await;
    assert!(matches!(h.next().await, Input::WorkerStale(id) if id == A));
    h.start(&mut s, B).await;
}

#[test]
fn a_command_loses_only_the_exact_login_shell_around_it() {
    let shown = |command: &str| {
        let p = json!({"command":command,"cwd":"/p"});
        let method = "item/commandExecution/requestApproval";
        match protocol::Request::parse(&json!(1), method, &p, vec![], true) {
            Some((_, PromptKind::Command { command, .. }, _)) => command,
            _ => panic!(),
        }
    };
    assert_eq!(
        shown("/bin/zsh -lc 'pwd -P && git status'"),
        "pwd -P && git status"
    );
    assert_eq!(shown("/bin/bash -lc \"echo it's fine\""), "echo it's fine");
    for same in [
        "cargo test",
        "/bin/zsh -lc ls",
        "/bin/zsh -lc ''",
        "/bin/zsh -lc 'a' 'b'",
        "/bin/zsh -lc 'a'\\''b'",
        "/bin/zsh -lc \"echo $HOME\"",
        "/tmp/zsh -lc 'ls'",
        "sudo /bin/zsh -lc 'ls'",
    ] {
        assert_eq!(shown(same), same);
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn a_missing_service_gives_its_reason_and_work_can_start_it() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("s");
    let mut h = Harness::new(Endpoint::Owned(path.clone()));
    assert!(h.reports.recv().await.unwrap().is_err());

    let tx = h.tx.clone();
    let refused = tokio::task::spawn_blocking(move || {
        (query(&tx, Work::Models).unwrap_err(), reach(&tx, None))
    });
    let (models, looked) = refused.await.unwrap();
    assert!(models.message.contains("not running"), "{}", models.message);
    assert_eq!(looked, Err(models));

    let (ready, mut listening) = mpsc::unbounded_channel();
    let runtime = tokio::runtime::Handle::current();
    let tx = h.tx.clone();
    let started = tokio::task::spawn_blocking(move || {
        reach(
            &tx,
            Some(&|| {
                let _inside = runtime.enter();
                ready.send(UnixListener::bind(&path).unwrap()).unwrap();
                Ok(())
            }),
        )
    });
    let _s = accept(&listening.recv().await.unwrap()).await;
    assert_eq!(started.await.unwrap(), Ok(()));
}

#[test]
fn a_service_that_cannot_start_reports_the_start_failure() {
    let (tx, mut rx) = mpsc::unbounded_channel();
    std::thread::spawn(move || {
        while let Some(Work::Probe(done)) = rx.blocking_recv() {
            let _ = done.send(Err(down()));
        }
    });
    let failure = error(Code::NotInstalled, "Codex is not installed");
    let start = || Err(failure.clone());
    assert_eq!(reach(&tx, Some(&start)), Err(failure.clone()));
}

#[test]
fn an_old_service_is_never_restarted() {
    let (tx, mut rx) = mpsc::unbounded_channel();
    std::thread::spawn(move || {
        while let Some(Work::Probe(done)) = rx.blocking_recv() {
            let _ = done.send(Err(error(Code::VersionUnsupported, "Update Codex")));
        }
    });
    let start = || panic!("must not start");
    assert_eq!(
        reach(&tx, Some(&start)).unwrap_err().code,
        Code::VersionUnsupported
    );
}

#[tokio::test]
async fn a_reached_limit_ends_the_turn_with_its_reason_and_the_worker_goes_on() {
    let (_dir, l, mut h) = server();
    let mut s = accept(&l).await;
    h.start_worker(&mut s).await;
    // The order real Codex sends: the status first, the reason with the turn.
    send(&mut s, turn(A)).await;
    send(
        &mut s,
        json!({"method":"item/completed","params":{"threadId":A,"turnId":"t",
            "item":{"type":"agentMessage","id":"m","text":"Two of three files are done."}}}),
    )
    .await;
    send(
        &mut s,
        json!({"method":"thread/status/changed","params":{"threadId":A,"status":{"type":"systemError"}}}),
    )
    .await;
    send(
        &mut s,
        json!({"method":"turn/completed","params":{"threadId":A,"turn":{"id":"t","items":[],"status":"failed",
            "error":{"message":"You've hit your usage limit. Try again at 7:10 PM.","codexErrorInfo":"usageLimitExceeded","additionalDetails":null}}}}),
    )
    .await;
    let Input::CompletedTurn { status, text, .. } = h.next().await else {
        panic!("the turn must end, not the worker")
    };
    assert_eq!(status, TurnStatus::Failed);
    assert_eq!(
        text,
        "Two of three files are done.\n\nYou've hit your usage limit. Try again at 7:10 PM."
    );
    h.effect(Effect::Send {
        agent: A.into(),
        message: "m1".into(),
        text: "go on".into(),
        interrupt: false,
    });
    let p = rpc(&mut s, "turn/start", json!({"turn":{"id":"t2"}})).await;
    assert_eq!(p["threadId"], A);
}

#[tokio::test]
async fn a_worker_codex_dropped_from_memory_is_loaded_again() {
    let (_dir, l, mut h) = server();
    let mut s = accept(&l).await;
    h.start_worker(&mut s).await;
    let done =
        json!({"id":"t","status":"completed","items":[{"type":"agentMessage","text":"done"}]});
    send(&mut s, turn(A)).await;
    send(
        &mut s,
        json!({"method":"turn/completed","params":{"threadId":A,"turn":done}}),
    )
    .await;
    assert!(matches!(h.next().await, Input::CompletedTurn { .. }));
    let unloaded = json!({"method":"thread/status/changed","params":{"threadId":A,"status":{"type":"notLoaded"}}});
    send(&mut s, unloaded.clone()).await;
    // The reply can still name the state from before it was loaded.
    let resume = rpc(&mut s, "thread/resume", session(A, "notLoaded")).await;
    assert_eq!(resume["threadId"], A);
    assert_eq!(resume["sandbox"], "read-only");
    rpc(&mut s, "thread/turns/list", json!({"data":[done]})).await;
    assert!(
        matches!(h.next().await, Input::Connected { session, .. } if session.phase == AgentPhase::Idle)
    );
    h.effect(Effect::Send {
        agent: A.into(),
        message: "m1".into(),
        text: "go on".into(),
        interrupt: false,
    });
    rpc(&mut s, "turn/start", json!({"turn":{"id":"t2"}})).await;
    assert!(matches!(h.next().await, Input::Working(_)));
    // Dropped again right away: it is not loaded over and over.
    send(&mut s, unloaded).await;
    assert!(
        matches!(h.next().await, Input::Connected { session, .. } if session.phase == AgentPhase::Lost)
    );
}
