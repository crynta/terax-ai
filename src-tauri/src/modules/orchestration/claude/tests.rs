use super::*;
use launch::Runner;
use std::io::{BufRead, BufReader, Write};
use std::net::{TcpListener, TcpStream};
use std::os::unix::fs::PermissionsExt;
use std::sync::Arc;
use std::thread;
use terax_control_protocol::PROTOCOL_VERSION;

const A: &str = "01a282fb-034e-7d33-a2e1-2f67e48f5bea";
const B: &str = "a38ba5bd-8f72-47ec-a716-1b9b421e7f40";

fn engine(path: &Path) -> (Driver, mpsc::Receiver<Work>) {
    let host = Host {
        worker: None,
        claude: None,
        antigravity: None,
        antigravity_agents: BTreeSet::new(),
        #[cfg(debug_assertions)]
        fake: None,
    };
    let mut core = Engine::open(
        Journal(path.join("journal")),
        host,
        Limits::default(),
        now(),
    )
    .unwrap();
    core.state.connectors[0].available = true;
    let (b, rx) = Bridge::channel(&core.state);
    core.connector.claude = Some(b);
    (Driver::Test(Arc::new(Mutex::new(core))), rx)
}
fn request(d: &Driver, cwd: &Path, request: OrchRequest) -> OrchResponse {
    d.with(|core| {
        core.apply(
            Input::Request {
                caller: Caller::Person,
                request,
                location: Some(Location {
                    cwd: cwd.display().to_string(),
                    project: cwd.display().to_string(),
                    task_id: None,
                }),
            },
            now(),
        )?
        .receive()
    })
    .unwrap()
}
fn start(
    d: &Driver,
    rx: &mpsc::Receiver<Work>,
    cwd: &Path,
    prompt: &str,
) -> (Box<OrchAgent>, String) {
    let name = format!("terax-spike-{}", &control::generate_token().unwrap()[..10]);
    request(
        d,
        cwd,
        OrchRequest::Start(StartRequest {
            kind: AgentKind::Claude,
            model: Some("haiku".into()),
            effort: Some("low".into()),
            access: None,
            parent: None,
            workspace: Workspace::Project,
            name,
            prompt: prompt.into(),
        }),
    );
    let Work::Effect(Effect::Start { agent, prompt }) = rx.recv().unwrap() else {
        panic!()
    };
    (agent, prompt)
}
fn auth(d: &Driver, agent: &str, token: &str) {
    d.with(|core| {
        apply(
            core,
            Input::WorkerKey {
                agent: agent.into(),
                hash: launch::digest(token),
            },
        )
    })
    .unwrap()
}
fn event(
    d: &Driver,
    id: &str,
    token: &str,
    sid: &str,
    name: &str,
    mut payload: Value,
) -> ControlResponse {
    payload["session_id"] = json!(sid);
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let _peer = TcpStream::connect(listener.local_addr().unwrap()).unwrap();
    hooks::serve(
        d,
        &ControlRequest {
            protocol: PROTOCOL_VERSION,
            method: "worker_hook".into(),
            caller: Default::default(),
            token: token.into(),
            id: control::generate_token().unwrap(),
            params: json!({"agent":id,"event":name,"payload":payload}),
        },
        &listener.accept().unwrap().0,
    )
}
fn send(d: &Driver, id: &str, text: &str) -> String {
    let OrchResponse::Sent { message, .. } = request(
        d,
        Path::new("/"),
        OrchRequest::Send {
            agent: id.into(),
            text: text.into(),
            interrupt: false,
        },
    ) else {
        panic!()
    };
    message
}
fn agent(d: &Driver, id: &str) -> OrchAgent {
    d.with(|c| c.state.agent(id).cloned()).unwrap()
}
fn wait(mut predicate: impl FnMut() -> bool) {
    let until = Instant::now() + Duration::from_secs(30);
    while !predicate() {
        assert!(Instant::now() < until, "timed out waiting for worker");
        thread::sleep(Duration::from_millis(50))
    }
}
fn scripted(cwd: &Path, script: &str) -> Runner {
    let binary = cwd.join("script");
    std::fs::write(&binary, format!("#!/bin/sh\n{script}\n")).unwrap();
    std::fs::set_permissions(&binary, std::fs::Permissions::from_mode(0o700)).unwrap();
    Runner {
        binary,
        cli: cwd.join("test 'hook"),
        root: cwd.join("worker"),
    }
}

#[test]
fn two_workers_cannot_forge_change_or_reuse_sessions_after_restart() {
    let dir = tempfile::tempdir().unwrap();
    let cwd = dir.path();
    let (d, rx) = engine(cwd);
    let a = start(&d, &rx, cwd, "a").0.id;
    let b = start(&d, &rx, cwd, "b").0.id;
    let ta = control::generate_token().unwrap();
    let tb = control::generate_token().unwrap();
    auth(&d, &a, &ta);
    auth(&d, &b, &tb);
    assert!(!event(&d, &a, &tb, A, "SessionStart", json!({})).ok);
    assert!(!event(&d, &a, &ta, A, "SessionStart", json!({"cwd":"/"})).ok);
    assert!(!event(&d, &a, &ta, "bad", "SessionStart", json!({})).ok);
    assert!(event(&d, &a, &ta, A, "UserPromptSubmit", json!({})).ok);
    assert!(!event(&d, &b, &tb, A, "UserPromptSubmit", json!({})).ok);
    assert!(event(&d, &b, &tb, B, "UserPromptSubmit", json!({})).ok);
    assert!(!event(&d, &a, &ta, B, "Stop", json!({})).ok);
    let busy = send(&d, &a, "do next");
    assert_eq!(agent(&d, &a).queued_messages, 1);
    assert!(!std::fs::read_to_string(cwd.join("journal"))
        .unwrap()
        .contains(&ta));
    drop(d);
    let (d, rx) = engine(cwd);
    assert!(matches!(agent(&d, &a).observed, Observed::Stale { .. }));
    let rows = [A, B].map(|sid| json!({"id":&sid[..8],"sessionId":sid,"status":"busy"}));
    let runner = scripted(cwd, &format!("echo '{}'", json!(rows)));
    runner.reconcile(&d);
    assert_eq!(agent(&d, &a).phase, AgentPhase::Working);
    let reply = event(&d, &a, &ta, A, "Stop", json!({"stop_hook_active":false}))
        .result
        .unwrap();
    assert_eq!(reply["decision"], "block");
    assert_eq!(reply["reason"], format!("[Terax {busy}] do next"));
    assert_eq!(
        d.with(|c| Ok(c.state.delivery(&busy))).unwrap(),
        Some(Delivery::Sent)
    );
    let next = send(&d, &a, "later");
    let reply = event(
        &d,
        &a,
        &ta,
        A,
        "Stop",
        json!({"stop_hook_active":true,"last_assistant_message":"done"}),
    )
    .result
    .unwrap();
    assert_eq!(reply, json!({}));
    assert_eq!(
        d.with(|c| Ok(c.state.delivery(&busy))).unwrap(),
        Some(Delivery::Acknowledged)
    );
    assert!(matches!(rx.recv().unwrap(),Work::Effect(Effect::Send{message,..}) if message==next));
    assert!(agent(&d, &a).access.is_none());
    assert_eq!(agent(&d, &a).last_result.unwrap().turn, 1);
    assert!(
        event(
            &d,
            &a,
            &ta,
            A,
            "UserPromptSubmit",
            json!({"prompt":"later"})
        )
        .ok
    );
    assert_eq!(
        d.with(|c| Ok(c.state.delivery(&next))).unwrap(),
        Some(Delivery::Sent)
    );
    assert!(
        event(
            &d,
            &a,
            &ta,
            A,
            "UserPromptSubmit",
            json!({"prompt":format!("[Terax {next}] later")})
        )
        .ok
    );
    assert_eq!(
        d.with(|c| Ok(c.state.delivery(&next))).unwrap(),
        Some(Delivery::Acknowledged)
    );
    assert!(
        matches!(request(&d,cwd,OrchRequest::OpenTerminal{agent:a.clone()}),OrchResponse::Opened{argv,..} if argv==["claude","attach",&A[..8]])
    );
    assert!(event(&d, &a, &ta, A, "SessionEnd", json!({})).ok);
    assert!(!event(&d, &a, &ta, A, "Stop", json!({})).ok);
    assert_eq!(agent(&d, &b).phase, AgentPhase::Working);
}

#[test]
fn held_permission_resolves_here_or_in_terminal_and_never_pastes() {
    let dir = tempfile::tempdir().unwrap();
    let (d, rx) = engine(dir.path());
    let id = start(&d, &rx, dir.path(), "a").0.id;
    let token = control::generate_token().unwrap();
    auth(&d, &id, &token);
    for here in [true, false] {
        let (driver, agent_id, key) = (d.clone(), id.clone(), token.clone());
        let task = thread::spawn(move || {
            event(
                &driver,
                &agent_id,
                &key,
                A,
                "PermissionRequest",
                json!({"tool_name":"Write","tool_input":{"path":"test"},"tool_use_id":here.to_string()}),
            )
        });
        wait(|| agent(&d, &id).phase == AgentPhase::NeedsApproval);
        send(&d, &id, "follow up");
        assert!(rx.try_recv().is_err());
        if here {
            let prompt = d
                .with(|core| Ok(core.state.prompts().next().unwrap().id.clone()))
                .unwrap();
            request(
                &d,
                dir.path(),
                OrchRequest::AnswerPrompt {
                    prompt,
                    answer: PromptAnswer::Allow,
                },
            );
        } else {
            assert!(
                event(
                    &d,
                    &id,
                    &token,
                    A,
                    "PostToolUse",
                    json!({"tool_use_id":"false"})
                )
                .ok
            );
        }
        let response = task.join().unwrap().result.unwrap();
        if here {
            assert_eq!(
                response["hookSpecificOutput"]["decision"]["behavior"],
                "allow"
            )
        } else {
            assert_eq!(response, json!({}))
        }
        assert_eq!(agent(&d, &id).phase, AgentPhase::Working);
    }
}

#[test]
fn restricted_codex_reader_keeps_results_without_grants_or_mcp() {
    let dir = tempfile::tempdir().unwrap();
    let root = std::fs::canonicalize(dir.path()).unwrap();
    let cwd = root.join("project");
    std::fs::create_dir(&cwd).unwrap();
    let cwd = cwd.as_path();
    let path = cwd.display().to_string();
    let (d, rx) = engine(&root);
    let location = Location {
        cwd: path.clone(),
        project: path.clone(),
        task_id: None,
    };
    let access = AccessProfile {
        fs: FsAccess::ReadOnly,
        network: false,
        approvals: ApprovalMode::Ask,
    };
    let OrchResponse::Started { agent: lead } = d
        .with(|core| {
            core.apply(
                Input::Adopt {
                    session: Session {
                        endpoint: "codex:user".into(),
                        native: NativeRef::Codex {
                            thread_id: B.into(),
                        },
                        phase: AgentPhase::Working,
                        access: Some(access),
                    },
                    location: location.clone(),
                    surface: Surface::Headless,
                    mode: LeadMode::CodexReader,
                },
                now(),
            )?
            .receive()
        })
        .unwrap()
    else {
        panic!()
    };
    let mcp::Call::Request(request) = mcp::parse("agent_start", json!({
        "kind":"claude","model":"haiku","name":"Rate check","task":"Inspect rates.ts","read_only":true
    }), &path).unwrap() else { panic!() };
    d.with(|core| {
        core.prepare_mcp(lead.id, request, location, now())
            .map(drop)
    })
    .unwrap();
    let Work::Effect(Effect::Start { mut agent, prompt }) = rx.recv().unwrap() else {
        panic!()
    };
    let runner = scripted(
        &root,
        r#"printf '%s\n' "$@" >args; echo 'backgrounded · 01a282fb · test'"#,
    );
    let start = |a: &OrchAgent| runner.start(&d, a, &prompt, "127.0.0.1:1234");
    for bad in [
        AccessProfile {
            fs: FsAccess::WorkspaceWrite,
            ..access
        },
        AccessProfile {
            network: true,
            ..access
        },
        AccessProfile {
            approvals: ApprovalMode::Never,
            ..access
        },
    ] {
        agent.access = Some(bad);
        assert_eq!(start(&agent).unwrap_err().code, Code::AccessExceedsLead);
        assert!(!cwd.join("args").exists());
    }
    agent.access = Some(access);
    let old = root.join("old");
    std::fs::rename(cwd, &old).unwrap();
    std::os::unix::fs::symlink(&old, cwd).unwrap();
    assert_eq!(start(&agent).unwrap_err().code, Code::OutOfProject);
    assert!(!old.join("args").exists());
    std::fs::remove_file(cwd).unwrap();
    std::fs::rename(&old, cwd).unwrap();
    start(&agent).unwrap();
    let args = std::fs::read_to_string(cwd.join("args")).unwrap();
    for arg in [
        "--restricted",
        "--strict-mcp-config",
        "--disable-slash-commands",
        "--tools\nRead,Glob,Grep",
        "--permission-mode\ndontAsk",
    ] {
        assert!(args.contains(arg), "{arg}");
    }
    let folder = runner.root.join(&agent.id);
    assert!(!args.contains("--mcp-config") && !folder.join("mcp.json").exists());
    let config: Value =
        serde_json::from_slice(&std::fs::read(folder.join("settings.json")).unwrap()).unwrap();
    assert_eq!(config["permissions"]["ask"], json!([]));
    assert_eq!(config["permissions"]["allow"], json!([]));
    let workers = runner.root.canonicalize().unwrap();
    assert_eq!(
        config["sandbox"]["filesystem"]["denyRead"],
        json!([workers])
    );
    assert!(config["permissions"]["deny"]
        .as_array()
        .unwrap()
        .contains(&json!(format!("Read(/{}/**)", workers.display()))));
    for denied in [
        "Bash",
        "Skill",
        "Read(**/.env)",
        "Read(**/.ssh/**)",
        "Read(**/*.pem*)",
    ] {
        assert!(config["permissions"]["deny"]
            .as_array()
            .unwrap()
            .contains(&json!(denied)));
    }
    assert_eq!(config["sandbox"]["failIfUnavailable"], true);
    assert_eq!(config["sandbox"]["allowUnsandboxedCommands"], false);
    assert_eq!(config["sandbox"]["network"]["strictAllowlist"], true);
    let file: Value =
        serde_json::from_slice(&std::fs::read(folder.join("worker.json")).unwrap()).unwrap();
    assert_eq!(file["permissionMode"], "dontAsk");
    let token = file["token"].as_str().unwrap();
    let hook = |name, payload| {
        event(&d, &agent.id, token, A, name, payload)
            .result
            .unwrap()
    };
    hook("SessionStart", json!({}));
    hook("UserPromptSubmit", json!({}));
    let reply = hook(
        "PermissionRequest",
        json!({"tool_name":"Bash","tool_input":{"command":"ls"}}),
    );
    assert_eq!(reply["hookSpecificOutput"]["decision"]["behavior"], "deny");
    assert!(d.read(|s| Ok(s.prompts().next().is_none())).unwrap());
    hook("Stop", json!({"last_assistant_message":"rate 8"}));
    assert_eq!(
        d.read(|s| Ok(s.agent(&agent.id)?.last_result.clone()))
            .unwrap()
            .unwrap()
            .preview,
        "rate 8"
    );
}

#[test]
fn private_launch_binds_before_command_returns_and_refuses_untrusted_folder() {
    let dir = tempfile::tempdir().unwrap();
    let cwd = dir.path();
    let (d, rx) = engine(cwd);
    let runner = scripted(
        cwd,
        r#"case "$1" in
--version) echo '2.1.400 (Claude Code)';;
--bg) printf '%s\n' "$@" >args.new; mv args.new args; while [ ! -e ready ]; do sleep 0.02; done; echo 'backgrounded · 01a282fb · test';;
esac"#,
    );
    assert_eq!(runner.version().unwrap(), "2.1.400");
    let (a, p) = start(&d, &rx, cwd, "never show my task on argv");
    let id = a.id.clone();
    thread::scope(|s| {
        let task = s.spawn(|| runner.start(&d, &a, &p, "127.0.0.1:1234"));
        wait(|| cwd.join("args").exists());
        let file = runner.root.join(&id).join("worker.json");
        let value: Value = serde_json::from_slice(&std::fs::read(&file).unwrap()).unwrap();
        assert_eq!(value["name"], a.name);
        assert_eq!(value["model"], "haiku");
        assert_eq!(value["permissionMode"], "manual");
        assert_eq!(value["prompt"], p);
        let token = value["token"].as_str().unwrap();
        let args = std::fs::read_to_string(cwd.join("args")).unwrap();
        assert!(!args.contains(token) && !args.contains(&p));
        assert!(args.contains("manual"));
        let marker = value["marker"].as_str().unwrap();
        assert_eq!(args.lines().last(), Some(marker));
        assert!(marker.contains("UserPromptSubmit") && marker.contains("your task"));
        assert!(marker.contains(&id));
        for f in [file, runner.root.join(&id).join("settings.json")] {
            assert_eq!(f.metadata().unwrap().permissions().mode() & 0o777, 0o600);
        }
        assert!(event(&d, &id, token, A, "SessionStart", json!({})).ok);
        std::fs::write(cwd.join("ready"), "").unwrap();
        task.join().unwrap().unwrap();
    });
    let runner = scripted(
        cwd,
        r#"
if [ "$1" = --version ]; then
    echo 2.1.350
else
    echo 'Workspace not trusted' >&2
    exit 1
fi"#,
    );
    assert_eq!(runner.version().unwrap_err().code, Code::VersionUnsupported);
    let (other, p) = start(&d, &rx, cwd, "another");
    let e = runner.start(&d, &other, &p, "127.0.0.1:7654").unwrap_err();
    assert_eq!(e.code, Code::TrustRequired);
    assert!(e.message.contains("Claude did not start") && !e.message.contains("worktree"));
    assert!(e.message.contains("trust"));
    assert!(e.message.contains(cwd.to_str().unwrap()));
    let (mut task, p) = start(&d, &rx, cwd, "task");
    task.task_id = Some("checkout".into());
    let e = runner.start(&d, &task, &p, "127.0.0.1:7654").unwrap_err();
    assert_eq!(e.code, Code::TrustRequired);
    assert!(e.message.contains("worktree was kept"));
    let runner = scripted(cwd, "echo 'The certificate is not trusted' >&2; exit 1");
    let (tls, p) = start(&d, &rx, cwd, "unrelated");
    assert_eq!(
        runner
            .start(&d, &tls, &p, "127.0.0.1:7654")
            .unwrap_err()
            .code,
        Code::AgentUnavailable
    );
    assert!(std::fs::read_to_string(runner.root.join("endpoint.json"))
        .unwrap()
        .contains("7654"));
    let runner = scripted(
        cwd,
        &format!(
            r#"case "$1" in
agents) echo '[{{"id":"{short}","sessionId":"{A}","status":"idle"}}]';;
stop) test "$2" = {short};;
esac"#,
            short = &A[..8]
        ),
    );
    runner.stop(&d, &id).unwrap();
    assert_eq!(agent(&d, &id).phase, AgentPhase::Stopped);
    assert!(!runner.root.join(&id).exists());
}

#[test]
fn disconnected_permission_keeps_terminal_prompt_until_matching_tool() {
    let dir = tempfile::tempdir().unwrap();
    let (d, rx) = engine(dir.path());
    let id = start(&d, &rx, dir.path(), "a").0.id;
    let token = control::generate_token().unwrap();
    auth(&d, &id, &token);
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let peer = TcpStream::connect(listener.local_addr().unwrap()).unwrap();
    let socket = listener.accept().unwrap().0;
    drop(peer);
    let payload = json!({"session_id":A,"tool_name":"Write","tool_input":{"path":"test"}});
    let reply = hooks::serve(
        &d,
        &ControlRequest {
            protocol: PROTOCOL_VERSION,
            method: "worker_hook".into(),
            caller: Default::default(),
            token: token.clone(),
            id: control::generate_token().unwrap(),
            params: json!({"agent":id,"event":"PermissionRequest","payload":payload}),
        },
        &socket,
    );
    assert_eq!(reply.result, Some(json!({})));
    assert_eq!(
        d.with(|core| Ok(core.state.prompts().next().unwrap().choices.clone()))
            .unwrap(),
        vec![PromptChoice::OpenTerminal]
    );
    send(&d, &id, "queued");
    assert!(rx.try_recv().is_err());
    assert!(
        event(
            &d,
            &id,
            &token,
            A,
            "PostToolUse",
            json!({"tool_name":"Write","tool_input":{"path":"other"}})
        )
        .ok
    );
    assert_eq!(agent(&d, &id).phase, AgentPhase::NeedsApproval);
    assert!(event(&d, &id, &token, A, "PostToolUseFailure", payload).ok);
    assert_eq!(agent(&d, &id).phase, AgentPhase::Working);
}
fn listener(driver: Driver) -> String {
    let l = TcpListener::bind("127.0.0.1:0").unwrap();
    let addr = l.local_addr().unwrap().to_string();
    thread::spawn(move || {
        for socket in l.incoming().flatten() {
            let driver = driver.clone();
            thread::spawn(move || {
                let mut stream = BufReader::new(socket);
                let mut buf = String::new();
                if stream.read_line(&mut buf).is_err() {
                    return;
                }
                let Ok(r) = serde_json::from_str::<ControlRequest>(&buf) else {
                    return;
                };
                if r.method != "worker_hook" {
                    return;
                }
                if r.params["event"] == "PostToolUse" {
                    let tool = r.params["payload"]["tool_name"]
                        .as_str()
                        .unwrap_or_default();
                    if ["Read", "Write", "Bash", "Glob"].contains(&tool) {
                        println!("used {tool}");
                    }
                }
                let reply = hooks::serve(&driver, &r, stream.get_ref());
                println!(
                    "hook {} accepted={} block={}",
                    r.params["event"],
                    reply.ok,
                    reply
                        .result
                        .as_ref()
                        .is_some_and(|v| v["decision"] == "block")
                );
                let _ = writeln!(
                    stream.get_mut(),
                    "{}",
                    serde_json::to_string(&reply).unwrap()
                );
            });
        }
    });
    addr
}

#[test]
#[ignore = "uses the installed background CLI with a dedicated test directory"]
fn background_smoke() {
    let cwd = PathBuf::from(std::env::var_os("TERAX_TEST_CWD").unwrap());
    assert!(cwd.is_absolute());
    let dir = tempfile::tempdir_in(&cwd).unwrap();
    let (d, rx) = engine(dir.path());
    let address = listener(d.clone());
    let runner = Runner {
        root: dir.path().join("workers"),
        cli: std::env::var_os("TERAX_TEST_CLI").unwrap().into(),
        binary: std::env::var_os("TERAX_TEST_BINARY").unwrap().into(),
    };
    println!("version {}", runner.version().unwrap());
    let scenario = std::env::var("TERAX_TEST_SCENARIO").unwrap_or_default();
    let read = format!(
        "Use Read once on {} then reply only FIRSTOK. No other tools.",
        cwd.join("proof.txt").display()
    );
    let task = match scenario.as_str() {
        "early" | "working" => "Reply with numbers 1 to 500 separated by spaces. No tools.",
        "marker" => "Reply with only the project marker from your project instructions. Do not use any tools.",
        "deny" => "Try using Bash exactly once to run 'printf CHECK139 > bash-proof.txt' in the current folder. If Bash is unavailable or refused, reply only BLOCKED139. No other tools.",
        _ => &read,
    };
    let (a, p) = start(&d, &rx, &cwd, task);
    let id = &a.id;
    println!("starting {}", a.name);
    if std::env::var_os("TERAX_TEST_REFUSAL").is_some() {
        assert_eq!(
            runner.start(&d, &a, &p, &address).unwrap_err().code,
            Code::TrustRequired
        );
        return;
    }
    let list = || {
        let out = std::process::Command::new(&runner.binary)
            .args(["agents", "--json", "--all", "--cwd"])
            .arg(&cwd)
            .stdin(std::process::Stdio::null())
            .output()
            .unwrap();
        assert!(out.status.success());
        let rows: Vec<Value> = serde_json::from_slice(&out.stdout).unwrap();
        let mut ours = rows.iter().filter(|r| r["name"] == a.name);
        let sid = ours.next().map(|r| {
            let sid = r["sessionId"].as_str().unwrap();
            assert!(valid_thread_id(sid) && r["id"] == sid[..8]);
            sid.to_string()
        });
        assert!(ours.next().is_none());
        sid
    };
    let answer = |file: &str, allow: bool| {
        wait(|| {
            matches!(
                agent(&d, id).phase,
                AgentPhase::NeedsApproval | AgentPhase::Idle
            )
        });
        let prompt = d
            .with(|core| core.state.prompts().next().cloned().ok_or_else(unavailable))
            .unwrap();
        let PromptKind::Tool {
            tool,
            input_preview,
        } = prompt.prompt
        else {
            panic!()
        };
        assert!(tool == "Read");
        let v: Value = serde_json::from_str(&input_preview).unwrap();
        let requested = cwd.join(v["file_path"].as_str().unwrap());
        assert_eq!(
            requested.canonicalize().unwrap(),
            cwd.join(file).canonicalize().unwrap()
        );
        let answer = if allow {
            PromptAnswer::Allow
        } else {
            PromptAnswer::Deny {
                message: Some("Do not retry. Reply only DENIED139.".into()),
            }
        };
        request(
            &d,
            &cwd,
            OrchRequest::AnswerPrompt {
                prompt: prompt.id,
                answer,
            },
        );
        println!("Read {file} allow={allow}");
    };
    let verify = |expected: &str| {
        wait(|| agent(&d, id).phase == AgentPhase::Idle);
        let result = agent(&d, id).last_result.unwrap();
        assert!(
            result.preview.trim() == expected,
            "unexpected reply on turn {}",
            result.turn
        );
        println!("turn {} result {expected}", result.turn);
    };
    let paste = |text: &str| {
        send(&d, id, text);
        let Work::Effect(Effect::Send { message, text, .. }) =
            rx.recv_timeout(Duration::from_secs(2)).unwrap()
        else {
            panic!()
        };
        runner.paste(&d, id, &message, &text).unwrap();
        println!("idle acknowledged {message}");
    };
    let test = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
        runner.start(&d, &a, &p, &address).unwrap();
        match scenario.as_str() {
            "early" | "working" => {
                if scenario == "working" {
                    wait(|| agent(&d, id).phase == AgentPhase::Working);
                }
                println!(
                    "stop phase {:?} bound={}",
                    agent(&d, id).phase,
                    agent(&d, id).native.is_some()
                );
                request(
                    &d,
                    &cwd,
                    OrchRequest::Stop {
                        agent: id.clone(),
                        descendants: Descendants::Detach,
                    },
                );
                runner.stop(&d, id).unwrap();
                println!("stopped {}", a.name);
            }
            "marker" => verify("CEDAR139"),
            "deny" => {
                verify("BLOCKED139");
                assert!(!cwd.join("bash-proof.txt").exists());
                println!("Bash denied despite project allow");
            }
            _ => {
                wait(|| {
                    matches!(
                        agent(&d, id).phase,
                        AgentPhase::NeedsApproval | AgentPhase::Idle
                    )
                });
                assert_eq!(agent(&d, id).phase, AgentPhase::NeedsApproval);
                let busy = send(&d, id, "Reply with just the code from proof.txt you just read. Do not call tools again.");
                println!("busy queued {}", agent(&d, id).queued_messages);
                answer("proof.txt", true);
                verify("BUSYOK");
                assert_eq!(
                    d.with(|c| Ok(c.state.delivery(&busy))).unwrap(),
                    Some(Delivery::Acknowledged)
                );
                paste("Reply only IDLEOK. No tools.");
                verify("IDLEOK");
                paste(&format!("Use Read once on {}. If denied reply only DENIED139. No retries or other tools.",cwd.join("denied.txt").display()));
                wait(|| agent(&d, id).phase == AgentPhase::NeedsApproval);
                std::fs::remove_file(runner.root.join("endpoint.json")).unwrap();
                answer("denied.txt", false);
                let worker = runner.root.join(id);
                wait(|| {
                    std::fs::read_dir(&worker)
                        .unwrap()
                        .flatten()
                        .any(|e| e.file_name().to_string_lossy().starts_with("final-"))
                });
                println!("endpoint absent, final saved");

                publish_endpoint(&runner.root, &address).unwrap();
                d.with(|core| hooks::drain(core, &worker, id)).unwrap();
                verify("DENIED139");
            }
        }
    }));
    if let Some(sid) = list() {
        if let Some(bound) = session(&agent(&d, id)) {
            assert_eq!(bound, sid);
        }
        if live(&agent(&d, id)) {
            runner.stop(&d, id).unwrap();
            println!("stopped {}", a.name);
        }
        let rm = std::process::Command::new(&runner.binary)
            .args(["rm", &sid[..8]])
            .stdin(std::process::Stdio::null())
            .output()
            .unwrap();
        assert!(rm.status.success() && list().is_none());
        println!("removed {}", a.name);
    }
    test.unwrap();
}

#[test]
fn idle_pty_requires_bracketed_submission_and_detaches_after_ack() {
    let dir = tempfile::tempdir().unwrap();
    let cwd = dir.path();
    let (d, rx) = engine(cwd);
    let id = start(&d, &rx, cwd, "a").0.id;
    let token = control::generate_token().unwrap();
    auth(&d, &id, &token);
    assert!(event(&d, &id, &token, A, "UserPromptSubmit", json!({})).ok);
    assert!(
        event(
            &d,
            &id,
            &token,
            A,
            "Stop",
            json!({"stop_hook_active":false})
        )
        .ok
    );
    let mid = send(&d, &id, "hello");
    let prompt = format!("[Terax {mid}] hello");
    let wire = format!("\x1b[200~{prompt}\x1b[201~\r");
    let runner = scripted(
        cwd,
        &format!(
            r#"
if test "$1" = agents; then echo '[{{"id":"{}","sessionId":"{A}","status":"idle","state":"working"}}]'; exit; fi
test "$1" = attach && test "$2" = {} || exit 1
stty raw -echo
echo ready
dd bs=1 count={} of=typed 2>/dev/null
dd bs=1 count=1 of=detach 2>/dev/null"#,
            &A[..8],
            &A[..8],
            wire.len()
        ),
    );
    thread::scope(|scope| {
        let task = scope.spawn(|| runner.paste(&d, &id, &mid, "hello"));
        wait(|| std::fs::read(cwd.join("typed")).is_ok_and(|v| v == wire.as_bytes()));
        assert!(
            event(
                &d,
                &id,
                &token,
                A,
                "UserPromptSubmit",
                json!({"prompt":prompt})
            )
            .ok
        );
        task.join().unwrap().unwrap();
        assert_eq!(std::fs::read(cwd.join("detach")).unwrap(), [0x1a]);
    });
}

#[test]
fn liveness_listing_is_dormant_without_workers_and_throttled_when_live() {
    let dir = tempfile::tempdir().unwrap();
    let cwd = dir.path();
    let (d, rx) = engine(cwd);
    let runner = scripted(cwd, r#"echo list >> "${0%/*}/calls"; echo '[]'"#);
    let (tx, work) = mpsc::channel();
    thread::scope(|scope| {
        let sync = || {
            let (ready, done) = mpsc::sync_channel(1);
            assert!(tx.send(Work::Ready(ready)).is_ok());
            done.recv_timeout(Duration::from_secs(3)).unwrap();
        };
        scope.spawn(|| runner.drive(d.clone(), work, "127.0.0.1:1"));
        sync();
        sync();
        assert!(!cwd.join("calls").exists());
        let id = start(&d, &rx, cwd, "a").0.id;
        let token = control::generate_token().unwrap();
        auth(&d, &id, &token);
        runner.reconcile(&d);
        assert!(!cwd.join("calls").exists());
        assert!(event(&d, &id, &token, A, "UserPromptSubmit", json!({})).ok);
        sync();
        sync();
        sync();
        wait(|| std::fs::read_to_string(cwd.join("calls")).is_ok_and(|s| s.ends_with('\n')));
        assert_eq!(
            std::fs::read_to_string(cwd.join("calls")).unwrap(),
            "list\n"
        );
        drop(tx);
    });
}

#[test]
fn worker_storage_cannot_be_a_project_or_a_permission_pattern() {
    let dir = tempfile::tempdir().unwrap();
    let cwd = dir.path();
    let (d, rx) = engine(cwd);
    let mut runner = scripted(cwd, "touch launched");
    let (a, prompt) = start(&d, &rx, cwd, "task");
    for root in [cwd.to_path_buf(), cwd.join("worker[1]")] {
        runner.root = root;
        assert!(runner.start(&d, &a, &prompt, "127.0.0.1:1").is_err());
        assert!(!cwd.join("launched").exists());
        assert!(!runner.root.join(&a.id).exists());
    }
}

#[test]
fn worker_limits_ignore_user_and_project_settings() {
    let dir = tempfile::tempdir().unwrap();
    let cwd = dir.path();
    let (d, rx) = engine(cwd);
    let runner = scripted(
        cwd,
        r#"printf '%s\n' "$@" >args; echo 'backgrounded · 01a282fb · test'"#,
    );
    for restricted in [true, false] {
        let (mut a, p) = start(&d, &rx, cwd, "task");
        a.access.as_mut().unwrap().network = !restricted;
        runner.start(&d, &a, &p, "127.0.0.1:1").unwrap();
        let args = std::fs::read_to_string(cwd.join("args")).unwrap();
        // Project and user settings could widen the sandbox lists; workers use only ours.
        assert!(args.contains("--setting-sources"));
        assert_eq!(args.contains("--strict-mcp-config"), restricted);
        let s = std::fs::read_to_string(runner.root.join(a.id).join("settings.json")).unwrap();
        assert!(!s.contains("Skill"));
        assert!(s.contains("TERAX_MANAGED_WORKER"));
    }
}
#[test]
fn withheld_first_submit_cannot_leave_a_bound_session_starting_forever() {
    let dir = tempfile::tempdir().unwrap();
    let (d, rx) = engine(dir.path());
    let id = start(&d, &rx, dir.path(), "task").0.id;
    let token = control::generate_token().unwrap();
    auth(&d, &id, &token);
    assert!(event(&d, &id, &token, A, "SessionStart", json!({})).ok);
    assert!(event(&d, &id, &token, B, "LaunchWithheld", json!({})).ok);
    let current = agent(&d, &id);
    assert_eq!(session(&current), Some(A));
    assert!(matches!(current.observed, Observed::Stale { .. }));
    assert!(current.error.unwrap().message.contains("withheld"));
    assert!(!event(&d, &id, &token, A, "UserPromptSubmit", json!({})).ok);
}

#[test]
fn receipt_write_failure_blocks_a_started_worker_without_claiming_it_ended() {
    let dir = tempfile::tempdir().unwrap();
    let cwd = dir.path();
    let (d, rx) = engine(cwd);
    let (a, prompt) = start(&d, &rx, cwd, "task");
    let runner = scripted(
        cwd,
        r#"for job in worker/*/; do mkdir "${job}receipt.json" || exit 1; done
echo 'backgrounded · 01a282fb · test'"#,
    );
    runner.start(&d, &a, &prompt, "127.0.0.1:1").unwrap();
    let path = runner.root.join(&a.id);
    assert!(path.join("receipt.json").is_dir());
    assert!(!path.join("worker.json").exists());
    let current = agent(&d, &a.id);
    assert!(live(&current));
    assert!(matches!(current.observed, Observed::Stale { .. }));
}

#[test]
fn unbound_stop_requires_more_than_a_short_receipt() {
    let dir = tempfile::tempdir().unwrap();
    let cwd = dir.path();
    let (d, rx) = engine(cwd);
    let runner = scripted(
        cwd,
        r#"case "$1" in
--bg) echo 'backgrounded · abcdef12 · test';;
agents) echo '[{"kind":"background","id":"abcdef12","sessionId":"abcdef12-0abc-4aaa-a123-050308092034","status":"idle"}]';;
stop) test "$2" = abcdef12 && touch "${0%/*}/stopped";;
*) exit 1;;
esac"#,
    );
    let (a, p) = start(&d, &rx, cwd, "task");
    runner.start(&d, &a, &p, "127.0.0.1:1").unwrap();
    assert!(runner.stop(&d, &a.id).is_err());
    assert!(!cwd.join("stopped").exists());
}
#[test]
fn malformed_unrelated_rows_do_not_poison_liveness() {
    let dir = tempfile::tempdir().unwrap();
    let cwd = dir.path();
    let (d, rx) = engine(cwd);
    let id = start(&d, &rx, cwd, "task").0.id;
    let t = control::generate_token().unwrap();
    auth(&d, &id, &t);
    assert!(event(&d, &id, &t, A, "UserPromptSubmit", json!({})).ok);
    let list = json!([{"id":"other"},{"id":&A[..8],"sessionId":A,"status":"busy"}]);
    scripted(cwd, &format!("echo '{list}'")).reconcile(&d);
    assert_eq!(agent(&d, &id).observed, Observed::Live);
}
#[test]
fn restart_before_first_submit_preserves_launch_context_and_authentication() {
    let dir = tempfile::tempdir().unwrap();
    let cwd = dir.path();
    let (d, rx) = engine(cwd);
    let runner = scripted(cwd, "echo 'backgrounded · 01a282fb · test'");
    let (a, prompt) = start(&d, &rx, cwd, "original assignment");
    runner.start(&d, &a, &prompt, "127.0.0.1:1").unwrap();
    drop(d);

    let (d, _rx) = engine(cwd);
    let path = runner.root.join(&a.id).join("worker.json");
    let worker: Value = serde_json::from_slice(&std::fs::read(path).unwrap()).unwrap();
    assert_eq!(worker["prompt"], prompt);
    assert!(worker["marker"].is_string());
    assert!(
        event(
            &d,
            &a.id,
            worker["token"].as_str().unwrap(),
            A,
            "UserPromptSubmit",
            json!({"prompt":worker["marker"]})
        )
        .ok
    );
    assert_eq!(agent(&d, &a.id).phase, AgentPhase::Working);
}

#[test]
fn offline_stop_replayed_exactly_once_before_missing_session() {
    let dir = tempfile::tempdir().unwrap();
    let cwd = dir.path();
    let (d, rx) = engine(cwd);
    let runner = scripted(
        cwd,
        r#"if [ "$1" = --bg ]; then echo 'backgrounded · 01a282fb · test'; else echo '[]'; fi"#,
    );
    let (a, p) = start(&d, &rx, cwd, "task");
    runner.start(&d, &a, &p, "127.0.0.1:1").unwrap();
    let path = runner.root.join(&a.id);
    let worker: Value =
        serde_json::from_slice(&std::fs::read(path.join("worker.json")).unwrap()).unwrap();
    assert!(
        event(
            &d,
            &a.id,
            worker["token"].as_str().unwrap(),
            A,
            "UserPromptSubmit",
            json!({})
        )
        .ok
    );
    drop(d);
    let data = json!({"id":"123-456-7","params":{"agent":a.id,"event":"Stop","payload":{"session_id":A,"last_assistant_message":"saved"}}});
    for _ in 0..2 {
        std::fs::write(path.join("final-123-456-7.json"), data.to_string()).unwrap();
        let (d, _rx) = engine(cwd);
        runner.reconcile(&d);
        let result = agent(&d, &a.id).last_result.unwrap();
        assert_eq!(result.preview, "saved");
        assert_eq!(result.turn, 1);
        assert_eq!(agent(&d, &a.id).phase, AgentPhase::Stopped);
    }
}
#[test]
fn slow_start_allows_other_workers_and_stop_to_pass() {
    let dir = tempfile::tempdir().unwrap();
    let cwd = dir.path();
    let (d, rx) = engine(cwd);
    let runner = scripted(
        cwd,
        r#"case "$1" in
--bg) if test "$3" = slow; then touch blocked; sleep 3; else touch fast; fi; echo 'backgrounded · 01a282fb · test';;
agents) echo '[{"id":"01a282fb","sessionId":"01a282fb-034e-7d33-a2e1-2f67e48f5bea","status":"busy"}]';;
stop) touch "${0%/*}/stopped";;
esac"#,
    );
    let (mut slow, p) = start(&d, &rx, cwd, "task");
    slow.name = "slow".into();
    let (fast, q) = start(&d, &rx, cwd, "task");
    let t = control::generate_token().unwrap();
    auth(&d, &fast.id, &t);
    assert!(event(&d, &fast.id, &t, A, "UserPromptSubmit", json!({})).ok);
    let (other, _) = start(&d, &rx, cwd, "task");
    let (tx, work) = mpsc::channel();
    thread::scope(|s| {
        s.spawn(|| runner.drive(d.clone(), work, "127.0.0.1:1"));
        tx.send(Work::Effect(Effect::Start {
            agent: slow,
            prompt: p,
        }))
        .ok()
        .unwrap();
        wait(|| cwd.join("blocked").exists());
        tx.send(Work::Effect(Effect::Start {
            agent: other,
            prompt: q,
        }))
        .ok()
        .unwrap();
        tx.send(Work::Effect(Effect::Stop(fast.id))).ok().unwrap();
        thread::sleep(Duration::from_secs(1));
        drop(tx);
        assert!(cwd.join("fast").exists() && cwd.join("stopped").exists());
    });
}

#[test]
fn timeout_keeps_an_unbound_worker_unverified_when_listing_fails() {
    let dir = tempfile::tempdir().unwrap();
    let cwd = dir.path();
    let (d, rx) = engine(cwd);
    let runner = scripted(
        cwd,
        r#"case "$1" in
--bg) echo 'backgrounded · abcdef12 · test';;
stop) test "$2" = abcdef12 && touch "${0%/*}/stopped";;
*) exit 1;;
esac"#,
    );
    let (a, p) = start(&d, &rx, cwd, "task");
    runner.start(&d, &a, &p, "127.0.0.1:1").unwrap();
    drop(d);
    let mut journal: Value =
        serde_json::from_slice(&std::fs::read(cwd.join("journal")).unwrap()).unwrap();
    let record = &mut journal["data"]["records"][&a.id]["agent"];
    assert!(record["startedAt"].is_number());
    record["startedAt"] = json!(0);
    std::fs::write(cwd.join("journal"), journal.to_string()).unwrap();
    let (d, _rx) = engine(cwd);
    runner.reconcile(&d);
    assert!(!cwd.join("stopped").exists());
    assert!(matches!(agent(&d, &a.id).observed, Observed::Stale { .. }));
    assert!(runner.stop(&d, &a.id).is_err());
    assert!(!cwd.join("stopped").exists());
}

#[test]
fn unbound_stop_never_selects_another_session_by_name() {
    let dir = tempfile::tempdir().unwrap();
    let cwd = dir.path();
    let (d, rx) = engine(cwd);
    let (a, p) = start(&d, &rx, cwd, "task");
    scripted(cwd, "echo 'backgrounded · 01a282fb · test'")
        .start(&d, &a, &p, "127.0.0.1:1")
        .unwrap();
    for multiple in [true, false] {
        let mut rows = vec![json!({"id":&A[..8],"sessionId":A,"name":a.name})];
        if multiple {
            rows.push(json!({"id":&B[..8],"sessionId":B,"name":a.name}));
        }
        let runner = scripted(
            cwd,
            &format!(
                r#"case "$1" in
agents) echo '{}';;
stop) echo "$2" > "${{0%/*}}/stopped";;
esac"#,
                json!(rows)
            ),
        );
        assert!(runner.stop(&d, &a.id).is_err());
        assert!(!cwd.join("stopped").exists());
    }
}

#[test]
fn restored_worker_observes_terminal_job_state_even_without_process_status() {
    for (state, status, phase) in [
        ("stopped", None, AgentPhase::Stopped),
        ("stopped", Some("idle"), AgentPhase::Stopped),
        ("failed", None, AgentPhase::Failed),
        ("blocked", Some("waiting"), AgentPhase::NeedsApproval),
        ("working", Some("waiting"), AgentPhase::NeedsApproval),
        ("working", Some("busy"), AgentPhase::Working),
        ("done", Some("idle"), AgentPhase::Idle),
    ] {
        let dir = tempfile::tempdir().unwrap();
        let cwd = dir.path();
        let (d, rx) = engine(cwd);
        let id = start(&d, &rx, cwd, "task").0.id;
        let token = control::generate_token().unwrap();
        auth(&d, &id, &token);
        assert!(event(&d, &id, &token, A, "UserPromptSubmit", json!({})).ok);
        assert!(
            event(
                &d,
                &id,
                &token,
                A,
                "Stop",
                json!({"last_assistant_message":"retained"})
            )
            .ok
        );
        drop(d);
        let (d, _rx) = engine(cwd);
        let mut row = json!({"kind":"background","id":&A[..8],"sessionId":A,"state":state});
        if let Some(value) = status {
            row["status"] = json!(value);
            if value == "waiting" {
                row["waitingFor"] = json!("permission prompt");
            }
        }
        scripted(cwd, &format!("echo '[{row}]'")).reconcile(&d);
        let current = agent(&d, &id);
        assert_eq!(current.phase, phase, "{row}");
        assert_eq!(current.observed, Observed::Live);
        assert_eq!(current.last_result.unwrap().preview, "retained");
    }
}

#[test]
fn restored_completion_waits_for_unambiguous_job_evidence() {
    let dir = tempfile::tempdir().unwrap();
    let cwd = dir.path();
    let (d, rx) = engine(cwd);
    let id = start(&d, &rx, cwd, "task").0.id;
    let token = control::generate_token().unwrap();
    auth(&d, &id, &token);
    assert!(event(&d, &id, &token, A, "UserPromptSubmit", json!({})).ok);
    assert!(
        event(
            &d,
            &id,
            &token,
            A,
            "Stop",
            json!({"last_assistant_message":"retained"})
        )
        .ok
    );
    let listed = |state: &str| {
        let row =
            json!({"kind":"background","id":&A[..8],"sessionId":A,"state":state,"status":"idle"});
        scripted(cwd, &format!("echo '[{row}]'"))
    };
    let turn = |d: &Driver| d.read(|s| Ok(s.turn(&id))).unwrap();
    listed("working").reconcile(&d);
    assert_eq!(agent(&d, &id).phase, AgentPhase::Idle);
    assert_eq!(agent(&d, &id).observed, Observed::Live);
    assert_eq!(turn(&d), Some(1));
    drop(d);
    let (d, rx) = engine(cwd);
    listed("working").reconcile(&d);
    assert!(matches!(agent(&d, &id).observed, Observed::Stale { .. }));
    assert_eq!(turn(&d), Some(1));
    assert!(rx.try_recv().is_err());
    listed("done").reconcile(&d);
    let restored = agent(&d, &id);
    assert_eq!(restored.phase, AgentPhase::Idle);
    assert_eq!(restored.observed, Observed::Live);
    assert_eq!(restored.last_result.unwrap().preview, "retained");
    assert_eq!(turn(&d), Some(1));
    assert!(rx.try_recv().is_err());
}

#[test]
fn incomplete_worker_evidence_cannot_release_a_queued_message() {
    let dir = tempfile::tempdir().unwrap();
    let cwd = dir.path();
    let (d, rx) = engine(cwd);
    let id = start(&d, &rx, cwd, "task").0.id;
    let token = control::generate_token().unwrap();
    auth(&d, &id, &token);
    assert!(event(&d, &id, &token, A, "UserPromptSubmit", json!({})).ok);
    send(&d, &id, "do next");
    drop(d);
    let (d, rx) = engine(cwd);
    for mut row in [
        json!({"state":"done"}),
        json!({"status":"idle","state":false}),
    ] {
        row["id"] = json!(&A[..8]);
        row["sessionId"] = json!(A);
        scripted(cwd, &format!("echo '[{row}]'")).reconcile(&d);
        assert!(matches!(agent(&d, &id).observed, Observed::Stale { .. }));
        assert!(rx.try_recv().is_err());
    }
    let row =
        json!({"kind":"background","id":&A[..8],"sessionId":A,"state":"done","status":"idle"});
    let runner = scripted(cwd, &format!("echo '[{row}]'"));
    runner.reconcile(&d);
    assert!(matches!(rx.try_recv(),Ok(Work::Effect(Effect::Send {text,..})) if text == "do next"));
    runner.reconcile(&d);
    assert!(rx.try_recv().is_err());
}

#[test]
fn a_failed_listing_does_not_override_a_newer_hook() {
    let dir = tempfile::tempdir().unwrap();
    let cwd = dir.path();
    let (d, rx) = engine(cwd);
    let id = start(&d, &rx, cwd, "task").0.id;
    let token = control::generate_token().unwrap();
    auth(&d, &id, &token);
    assert!(event(&d, &id, &token, A, "UserPromptSubmit", json!({})).ok);
    let runner = scripted(
        cwd,
        r#"
        cd "${0%/*}"
        touch reading
        while [ ! -e release ]; do sleep 0.02; done
        exit 1
    "#,
    );
    thread::scope(|s| {
        s.spawn(|| runner.reconcile(&d));
        wait(|| cwd.join("reading").exists());
        let reply = event(
            &d,
            &id,
            &token,
            A,
            "Stop",
            json!({"last_assistant_message":"newer"}),
        );
        std::fs::write(cwd.join("release"), "").unwrap();
        assert!(reply.ok);
    });
    let current = agent(&d, &id);
    assert_eq!(current.phase, AgentPhase::Idle);
    assert_eq!(current.observed, Observed::Live);
    assert_eq!(current.last_result.unwrap().preview, "newer");
}

#[test]
fn conflicting_short_ids_cannot_stop_or_paste_to_a_different_worker() {
    let dir = tempfile::tempdir().unwrap();
    let cwd = dir.path();
    let (d, rx) = engine(cwd);
    let id = start(&d, &rx, cwd, "task").0.id;
    let token = control::generate_token().unwrap();
    auth(&d, &id, &token);
    assert!(event(&d, &id, &token, A, "UserPromptSubmit", json!({})).ok);
    let other = format!("{}{}", &A[..8], &B[8..]);
    assert!(
        event(
            &d,
            &id,
            &token,
            A,
            "Stop",
            json!({"stop_hook_active":false})
        )
        .ok
    );
    let mid = send(&d, &id, "hello");
    let rows = [A, &other].map(|sid| json!({"id":&sid[..8],"sessionId":sid,"status":"idle"}));
    let runner = scripted(
        cwd,
        &format!(
            r#"case "$1" in
agents) echo '{}';;
attach) touch "${{0%/*}}/attached"; exit 1;;
stop) touch "${{0%/*}}/stopped";;
esac"#,
            json!(rows)
        ),
    );
    assert!(runner.stop(&d, &id).is_err());
    assert!(!cwd.join("stopped").exists());
    assert!(runner.paste(&d, &id, &mid, "hello").is_err());
    assert!(!cwd.join("attached").exists());
}

#[test]
fn incomplete_matching_row_does_not_end_the_worker_or_affect_a_peer() {
    let dir = tempfile::tempdir().unwrap();
    let cwd = dir.path();
    let (d, rx) = engine(cwd);
    let bind = |sid: &str| {
        let id = start(&d, &rx, cwd, "task").0.id;
        let token = control::generate_token().unwrap();
        auth(&d, &id, &token);
        assert!(event(&d, &id, &token, sid, "UserPromptSubmit", json!({})).ok);
        id
    };
    let a = bind(A);
    let b = bind(B);
    let rows = json!([null,{"name":"worker"},{"id":&B[..8],"sessionId":B,"status":"busy"}]);
    scripted(cwd, &format!("echo '{rows}'")).reconcile(&d);
    assert!(matches!(agent(&d, &a).observed, Observed::Stale { .. }));
    assert!(live(&agent(&d, &a)));
    assert_eq!(agent(&d, &b).observed, Observed::Live);
    let rows = json!([{"id":&A[..8]},{"id":&B[..8],"sessionId":B,"status":"busy"}]);
    scripted(cwd, &format!("echo '{rows}'")).reconcile(&d);
    assert!(matches!(agent(&d, &a).observed, Observed::Stale { .. }));
    assert!(live(&agent(&d, &a)));
    assert_eq!(agent(&d, &b).observed, Observed::Live);
}

#[test]
fn hex_name_is_not_a_launch_receipt() {
    let dir = tempfile::tempdir().unwrap();
    let cwd = dir.path();
    let (d, rx) = engine(cwd);
    let (mut a, p) = start(&d, &rx, cwd, "task");
    a.name = "deadbeef".into();
    let runner = scripted(
        cwd,
        r#"case "$1" in
--bg) echo "submitted $3";;
agents) echo '[]';;
stop) touch "${0%/*}/stopped";;
esac"#,
    );
    runner.start(&d, &a, &p, "127.0.0.1:1").unwrap();
    assert!(matches!(agent(&d, &a.id).observed, Observed::Stale { .. }));
    assert!(d.read(|s| Ok(s.worker_hash(&a.id).is_none())).unwrap());
    assert!(runner.stop(&d, &a.id).is_err());
    assert!(!cwd.join("stopped").exists());
}

#[test]
fn same_process_clear_retains_worker_and_switches_hook_session() {
    let dir = tempfile::tempdir().unwrap();
    let (d, rx) = engine(dir.path());
    let id = start(&d, &rx, dir.path(), "task").0.id;
    let t = control::generate_token().unwrap();
    auth(&d, &id, &t);
    let hook = |sid, name, body| event(&d, &id, &t, sid, name, body).ok;
    assert!(hook(A, "UserPromptSubmit", json!({"process":123})));
    assert!(hook(
        A,
        "SessionEnd",
        json!({"reason":"clear","process":123})
    ));
    assert!(live(&agent(&d, &id)));
    assert!(!hook(
        B,
        "SessionStart",
        json!({"source":"clear","process":124})
    ));
    let runner = scripted(
        dir.path(),
        &format!(
            r#"
        cd "${{0%/*}}"
        touch reading
        while [ ! -e release ]; do sleep 0.02; done
        echo '[{{"kind":"background","sessionId":"{A}","id":"{short}","state":"stopped"}}]'
    "#,
            short = &A[..8]
        ),
    );
    thread::scope(|s| {
        s.spawn(|| runner.reconcile(&d));
        wait(|| dir.path().join("reading").exists());
        let accepted = hook(B, "SessionStart", json!({"source":"clear","process":123}));
        std::fs::write(dir.path().join("release"), "").unwrap();
        assert!(accepted);
    });
    assert!(live(&agent(&d, &id)));
    assert!(hook(B, "UserPromptSubmit", json!({"process":123})));
    let runner = scripted(dir.path(), r#"touch "${0%/*}/called"; echo '[]'"#);
    runner.reconcile(&d);
    assert!(!dir.path().join("called").exists());
    assert!(live(&agent(&d, &id)));
    assert!(hook(
        B,
        "Stop",
        json!({"process":123,"last_assistant_message":"done"})
    ));
    assert!(!hook(A, "Stop", json!({})));
    assert_eq!(session(&agent(&d, &id)), Some(A));
    let mid = send(&d, &id, "hello");
    assert!(runner.paste(&d, &id, &mid, "hello").is_err());
    assert!(!dir.path().join("called").exists());
}

#[test]
fn sandbox_failure_before_binding_must_not_claim_the_process_ended() {
    let dir = tempfile::tempdir().unwrap();
    let cwd = dir.path();
    let (d, rx) = engine(cwd);
    let (a, prompt) = start(&d, &rx, cwd, "task");
    let id = a.id.clone();
    let runner = scripted(
        cwd,
        r#"case "$1" in
--bg) echo 'backgrounded · abcdef12 · test'; echo 'sandbox initialization failed' >&2;;
agents) echo '[]';;
stop) touch "${0%/*}/stopped";;
esac"#,
    );
    let (tx, work) = mpsc::channel();
    assert!(tx
        .send(Work::Effect(Effect::Start { agent: a, prompt }))
        .is_ok());
    drop(tx);
    runner.drive(d.clone(), work, "127.0.0.1:1");
    runner.reconcile(&d);
    let current = agent(&d, &id);
    assert!(live(&current));
    assert!(matches!(current.observed, Observed::Stale { .. }));
    assert!(d.read(|s| Ok(s.worker_hash(&id).is_none())).unwrap());
    assert!(runner.stop(&d, &id).is_err());
    assert!(!cwd.join("stopped").exists());
}

#[test]
fn sandbox_failure_revokes_a_held_prompt_and_prevents_rebinding() {
    let dir = tempfile::tempdir().unwrap();
    let cwd = dir.path();
    let (d, rx) = engine(cwd);
    let (a, prompt) = start(&d, &rx, cwd, "task");
    let id = &a.id;
    let rows = json!([{"id":&A[..8],"sessionId":A,"status":"busy","state":"working"}]);
    let runner = scripted(
        cwd,
        &format!(
            r#"case "$1" in
--bg) touch launched; while [ ! -e ready ]; do sleep 0.02; done; echo 'sandbox initialization failed' >&2;;
agents) echo list >> "${{0%/*}}/calls"; echo '{rows}';;
stop) exit 1;;
esac"#
        ),
    );
    thread::scope(|s| {
        let task = s.spawn(|| runner.start(&d, &a, &prompt, "127.0.0.1:1"));
        wait(|| cwd.join("launched").exists());
        let worker = runner.root.join(id).join("worker.json");
        let value: Value = serde_json::from_slice(&std::fs::read(&worker).unwrap()).unwrap();
        let token = value["token"].as_str().unwrap();
        let caller = d.clone();
        let key = token.to_owned();
        let pending = s.spawn(move || {
            event(
                &caller,
                id,
                &key,
                A,
                "PermissionRequest",
                json!({"tool_name":"Write","tool_input":{"path":"test"},"tool_use_id":"1"}),
            )
        });
        wait(|| agent(&d, id).phase == AgentPhase::NeedsApproval);
        std::fs::write(cwd.join("ready"), "").unwrap();
        task.join().unwrap().unwrap();
        let response = pending.join().unwrap().result.unwrap();
        assert_eq!(
            response["hookSpecificOutput"]["decision"]["behavior"],
            "deny"
        );
        assert!(!worker.exists());
        assert!(runner.root.join(id).join("settings.json").exists());
        assert!(!event(&d, id, token, A, "UserPromptSubmit", json!({})).ok);
    });
    runner.reconcile(&d);
    assert_eq!(
        std::fs::read_to_string(cwd.join("calls")).unwrap(),
        "list\n"
    );
    assert!(matches!(agent(&d, id).observed, Observed::Stale { .. }));
    assert!(bridge_empty(&d));
}

#[test]
fn bad_saved_file_cannot_block_good_results() {
    let dir = tempfile::tempdir().unwrap();
    let cwd = dir.path();
    let (d, rx) = engine(cwd);
    let runner = scripted(cwd, "echo 'backgrounded · 01a282fb · test'");
    let (a, p) = start(&d, &rx, cwd, "task");
    runner.start(&d, &a, &p, "127.0.0.1:1").unwrap();
    let path = runner.root.join(&a.id);
    std::fs::write(path.join("final-1.json"), "invalid").unwrap();
    std::fs::write(path.join("final-2.json"),json!({"id":"evt","params":{"agent":a.id,"event":"Stop","payload":{"session_id":A,"last_assistant_message":"done"}}}).to_string()).unwrap();
    d.with(|core| hooks::drain(core, &path, &a.id)).unwrap();
    assert_eq!(agent(&d, &a.id).last_result.unwrap().preview, "done");
    launch::cleanup(&runner.root, &a.id);
    assert!(!path.exists());
}

#[test]
fn managed_mcp_binds_process_session_and_consumes_one_request_id() {
    let tmp = tempfile::tempdir().unwrap();
    let (d, rx) = engine(tmp.path());
    let agent = start(&d, &rx, tmp.path(), "work").0.id;
    let token = control::generate_token().unwrap();
    auth(&d, &agent, &token);
    assert!(
        event(
            &d,
            &agent,
            &token,
            A,
            "UserPromptSubmit",
            json!({"process":123})
        )
        .ok
    );
    let r = ControlRequest {
        protocol: PROTOCOL_VERSION,
        id: "one".into(),
        method: "agent_mcp".into(),
        caller: Default::default(),
        token: token.clone(),
        params: json!({"worker":agent,"session":A,"process":123}),
    };
    let authenticate = |req: &ControlRequest| d.with(|core| door::admit_worker(core, req));
    for key in ["session", "process", "worker"] {
        let mut altered = r.clone();
        altered.params[key] = json!(B);
        assert_eq!(
            authenticate(&altered).unwrap_err().code,
            Code::CallerUnknown
        );
    }
    let mut forged = r.clone();
    forged.token = control::generate_token().unwrap();
    assert_eq!(authenticate(&forged).unwrap_err().code, Code::CallerUnknown);
    assert_eq!(authenticate(&r).unwrap().id, agent);
    assert_eq!(authenticate(&r).unwrap_err().code, Code::CallerUnknown);
}

fn working(cwd: &Path) -> (Driver, mpsc::Receiver<Work>, String, String) {
    let (d, rx) = engine(cwd);
    let id = start(&d, &rx, cwd, "task").0.id;
    let token = control::generate_token().unwrap();
    auth(&d, &id, &token);
    assert!(event(&d, &id, &token, A, "UserPromptSubmit", json!({})).ok);
    (d, rx, id, token)
}

#[test]
fn a_result_reported_to_a_full_disk_arrives_once_there_is_room() {
    let dir = tempfile::tempdir().unwrap();
    let cwd = dir.path();
    let (d, _rx, id, token) = working(cwd);
    let writable = |on: bool| {
        std::fs::set_permissions(
            cwd,
            std::fs::Permissions::from_mode(if on { 0o700 } else { 0o500 }),
        )
        .unwrap()
    };
    writable(false);
    let stop = |text: &str| {
        event(
            &d,
            &id,
            &token,
            A,
            "Stop",
            json!({"last_assistant_message":text}),
        )
    };
    assert!(stop("first").ok);
    assert!(event(&d, &id, &token, A, "UserPromptSubmit", json!({})).ok);
    assert!(stop("second").ok);
    let held = d.with(|c| Ok(c.unsaved())).unwrap();
    writable(true);
    assert!(held);
    assert_eq!(agent(&d, &id).phase, AgentPhase::Working);
    d.with(|c| {
        c.retry_save();
        Ok(())
    })
    .unwrap();
    let now = agent(&d, &id);
    assert_eq!(now.phase, AgentPhase::Idle);
    let result = now.last_result.unwrap();
    assert_eq!((&*result.preview, result.turn), ("second", 2));
}

#[test]
fn an_answer_saved_while_the_jobs_are_listed_is_not_lost() {
    let dir = tempfile::tempdir().unwrap();
    let cwd = dir.path();
    let (d, _rx, id, token) = working(cwd);
    drop(d);
    let folder = cwd.join("workers").join(&id);
    std::fs::create_dir_all(&folder).unwrap();
    std::fs::write(
        folder.join("worker.json"),
        json!({"token":token}).to_string(),
    )
    .unwrap();
    let last = json!({"id":"1-2-3","params":{"agent":id,"event":"Stop","payload":{"session_id":A,"last_assistant_message":"just in time"}}});
    let mut runner = scripted(
        cwd,
        &format!(
            "echo '{last}' > '{}'; echo '[]'",
            folder.join("final-1-2-3.json").display()
        ),
    );
    runner.root = cwd.join("workers");
    let (d, _rx) = engine(cwd);
    runner.reconcile(&d);
    runner.reconcile(&d);
    let a = agent(&d, &id);
    assert_eq!(a.phase, AgentPhase::Stopped);
    assert_eq!(a.last_result.unwrap().preview, "just in time");
}

#[test]
fn a_missing_claude_gives_its_reason_and_is_tried_again() {
    let dir = tempfile::tempdir().unwrap();
    let cwd = dir.path();
    let (d, _rx, id, _) = working(cwd);
    drop(d);
    let (d, rx) = engine(cwd);
    let mut tries = 0;
    let ready = connect(&d, &rx, cwd, Duration::from_millis(20), || {
        tries += 1;
        if tries < 3 {
            return Err(error(Code::NotInstalled, "Claude CLI not found"));
        }
        let a = agent(&d, &id);
        assert!(
            matches!(&a.observed, Observed::Stale{reason,..} if reason == "Claude CLI not found")
        );
        Ok(((), "2.1.400".into()))
    });
    assert!(ready.is_some());
    assert_eq!(tries, 3);
    let status = d.read(|s| Ok(s.connectors[0].clone())).unwrap();
    assert!(status.available && status.reason.is_none());
}

#[test]
fn a_permission_that_waited_through_a_restart_opens_in_its_own_terminal() {
    let dir = tempfile::tempdir().unwrap();
    let cwd = dir.path();
    let (d, _rx, id, _) = working(cwd);
    drop(d);
    let (d, _rx) = engine(cwd);
    let row = json!({"kind":"background","id":&A[..8],"sessionId":A,"state":"blocked","status":"waiting","waitingFor":"permission prompt"});
    scripted(cwd, &format!("echo '[{row}]'")).reconcile(&d);
    assert_eq!(agent(&d, &id).phase, AgentPhase::NeedsApproval);
    let opened = request(&d, cwd, OrchRequest::OpenTerminal { agent: id });
    assert!(
        matches!(opened, OrchResponse::Opened { argv, .. } if argv == ["claude", "attach", &A[..8]])
    );
}
