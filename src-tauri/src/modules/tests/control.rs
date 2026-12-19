use super::*;
use std::io::Cursor;

fn open_params(path: String) -> OpenParams {
    OpenParams {
        path,
        line: None,
        column: None,
        focus: true,
    }
}

fn read_error(bytes: Vec<u8>) -> ReadRequestError {
    match read_request(&mut Cursor::new(bytes)) {
        Ok(_) => panic!("request was unexpectedly accepted"),
        Err(error) => error,
    }
}

#[test]
fn request_ids_are_bounded_and_log_safe() {
    assert!(valid_request_id("1234-55_test.ok"));
    assert!(!valid_request_id(""));
    assert!(!valid_request_id("has a space"));
    assert!(!valid_request_id("line\nbreak"));
    assert!(!valid_request_id(&"x".repeat(129)));
}

#[test]
fn token_comparison_checks_every_byte() {
    assert!(constant_time_eq(b"abcdef", b"abcdef"));
    assert!(!constant_time_eq(b"abcdef", b"abcdeg"));
    assert!(!constant_time_eq(b"short", b"longer"));
}

#[test]
fn request_reader_enforces_framing_and_size_boundaries() {
    let mut exact = vec![b' '; MAX_MESSAGE_BYTES];
    exact[MAX_MESSAGE_BYTES - 1] = b'\n';
    let error = read_error(exact);
    assert_eq!(error.code, "invalid_json");

    let mut oversized = vec![b' '; MAX_MESSAGE_BYTES];
    oversized.push(b'\n');
    let error = read_error(oversized);
    assert_eq!(error.code, "message_too_large");

    let error = read_error(b"{}".to_vec());
    assert_eq!(error.code, "invalid_request");
}

#[test]
fn request_reader_preserves_a_safe_id_for_shape_errors() {
    let bytes = br#"{"id":"shape-test","protocol":"bad"}
"#;
    let error = read_error(bytes.to_vec());
    assert_eq!(error.code, "invalid_json");
    assert_eq!(error.response_id, "shape-test");
}

#[test]
fn open_target_validation_rejects_invalid_bounds_and_directories() {
    let error = normalize_open_target(open_params(String::new())).expect_err("reject empty");
    assert_eq!(error.0, "invalid_params");

    let error = normalize_open_target(open_params("x".repeat(16 * 1024 + 1)))
        .expect_err("reject oversized path");
    assert_eq!(error.0, "invalid_params");

    let mut params = open_params("unused".into());
    params.line = Some(0);
    let error = normalize_open_target(params).expect_err("reject zero line");
    assert_eq!(error.0, "invalid_params");

    let temp = tempfile::tempdir().expect("temp directory");
    let error = normalize_open_target(open_params(temp.path().to_string_lossy().into_owned()))
        .expect_err("reject directory");
    assert_eq!(error.0, "not_a_file");
}

#[test]
fn open_authorization_is_read_only() {
    let authorized = tempfile::tempdir().expect("authorized directory");
    let outside = tempfile::tempdir().expect("outside directory");
    let outside_file = outside.path().join("outside.rs");
    std::fs::write(&outside_file, b"fn main() {}\n").expect("write outside file");
    let outside_file = std::fs::canonicalize(outside_file).expect("canonical outside file");
    let registry = workspace::WorkspaceRegistry::default();
    registry
        .authorize(authorized.path())
        .expect("authorize workspace");

    let error =
        require_authorized_open_target(&registry, &outside_file).expect_err("reject outside file");

    assert_eq!(error.0, "path_not_accessible");
    assert!(!registry.is_authorized(&outside_file));
}

#[test]
fn launch_target_validation_accepts_only_directories() {
    let temp = tempfile::tempdir().expect("temp directory");
    let dir = normalize_launch_target(&temp.path().to_string_lossy()).expect("accept directory");
    assert_eq!(dir, std::fs::canonicalize(temp.path()).expect("canonical directory"));

    let file = temp.path().join("launch.txt");
    std::fs::write(&file, b"launch").expect("write launch file");
    let error = normalize_launch_target(&file.to_string_lossy()).expect_err("reject file");
    assert_eq!(error.0, "not_a_directory");

    let error = normalize_launch_target("").expect_err("reject empty");
    assert_eq!(error.0, "invalid_params");
}

#[test]
fn launch_method_is_reserved_for_the_descriptor_token() {
    assert!(!METHODS.contains(&METHOD_LAUNCH));
}

#[test]
fn only_live_descriptors_of_this_protocol_are_contacted() {
    let descriptor = ControlDescriptor {
        protocol: PROTOCOL_VERSION,
        address: "127.0.0.1:4312".into(),
        token: "a".repeat(64),
        pid: 7,
        app_version: "0.1.0".into(),
    };
    let bytes = serde_json::to_vec(&descriptor).expect("encode descriptor");
    assert!(live_descriptor(&bytes, |pid| pid == 7).is_some());
    assert!(live_descriptor(&bytes, |_| false).is_none());
    assert!(live_descriptor(b"not a descriptor", |_| true).is_none());

    let stale = serde_json::to_vec(&ControlDescriptor {
        protocol: PROTOCOL_VERSION + 1,
        ..descriptor
    })
    .expect("encode stale descriptor");
    assert!(live_descriptor(&stale, |_| true).is_none());
}

#[test]
fn shutdown_stops_advertising_shell_credentials() {
    let state = ControlState::default();
    assert!(state
        .0
        .runtime
        .set(RuntimeInfo {
            address: "127.0.0.1:4312".into(),
            token: "a".repeat(64),
            descriptor_path: PathBuf::from("unused-control.json"),
            cli_path: None,
            launcher_dir: None,
        })
        .is_ok());
    assert!(state.shell_env(7).is_some());
    state.shutdown();
    assert!(state.shell_env(7).is_none());
}

#[test]
fn launcher_cleanup_preserves_live_pids_and_expires_other_stale_entries() {
    let now = SystemTime::UNIX_EPOCH + STALE_LAUNCHER_MAX_AGE * 2;
    assert!(!launcher_dir_is_stale(
        "42",
        Some(SystemTime::UNIX_EPOCH),
        now,
        |pid| pid == 42
    ));
    assert!(launcher_dir_is_stale("43", Some(now), now, |_| false));
    assert!(launcher_dir_is_stale(
        "invalid",
        Some(SystemTime::UNIX_EPOCH),
        now,
        |_| true
    ));
    assert!(!launcher_dir_is_stale("invalid", Some(now), now, |_| true));
}

#[test]
fn stale_pid_launcher_directories_are_removed() {
    let temp = tempfile::tempdir().expect("temp directory");
    let descriptor = temp.path().join("control.json");
    let stale = temp.path().join("run").join(u32::MAX.to_string());
    std::fs::create_dir_all(stale.join("bin")).expect("create stale launcher");

    sweep_stale_launcher_dirs(&descriptor);

    assert!(!stale.exists());
}

#[test]
fn launcher_exposes_the_public_command() {
    let temp = tempfile::tempdir().expect("temp directory");
    let cli = temp.path().join(if cfg!(windows) {
        "terax-cli.exe"
    } else {
        "terax-cli"
    });
    std::fs::write(&cli, b"cli").expect("write fake CLI");
    let descriptor = temp.path().join("control.json");

    let bin_dir = prepare_cli_launcher(&descriptor, &cli).expect("prepare launcher");
    let launcher = bin_dir.join(if cfg!(windows) { "terax.exe" } else { "terax" });
    assert_eq!(std::fs::read(&launcher).expect("read launcher"), b"cli");

    remove_launcher_dir(&bin_dir);
    assert!(!launcher.exists());
}

#[test]
fn descriptor_cleanup_preserves_a_newer_instance() {
    let temp = tempfile::tempdir().expect("temp directory");
    let path = temp.path().join("control.json");
    let descriptor = ControlDescriptor {
        protocol: PROTOCOL_VERSION,
        address: "127.0.0.1:4312".into(),
        token: "b".repeat(64),
        pid: 22,
        app_version: "test".into(),
    };
    write_descriptor(&path, &descriptor).expect("write descriptor");

    remove_own_descriptor(&path, &"a".repeat(64));
    assert!(path.exists());

    remove_own_descriptor(&path, &descriptor.token);
    assert!(!path.exists());
}

mod hook_end_to_end {
    use super::*;
    use crate::modules::agent_events::test_host::FakeHost;
    use serde_json::json;
    use std::ffi::OsString;
    use std::sync::Arc;
    use terax_cli::hook::{run, HookEnvironment};
    use terax_control_protocol::hook::{HookDecision, HookKind};

    const TOKEN: &str = "a1b2c3d4e5f60718293a4b5c6d7e8f90a1b2c3d4e5f60718293a4b5c6d7e8f90";

    struct Server {
        state: ControlState,
        host: Arc<FakeHost>,
        address: String,
        token: String,
    }

    fn serve() -> Server {
        let state = ControlState::default();
        assert!(state
            .0
            .runtime
            .set(RuntimeInfo {
                address: "127.0.0.1:0".into(),
                token: TOKEN.into(),
                descriptor_path: PathBuf::from("unused-control.json"),
                cli_path: None,
                launcher_dir: None,
            })
            .is_ok());
        let host = FakeHost::new(true);
        let env = state.shell_env(3).unwrap();
        state.activate_shell(&env, 9, host.as_ref());
        let listener = TcpListener::bind(("127.0.0.1", 0)).expect("bind");
        let address = listener.local_addr().expect("address").to_string();
        let (accept_state, accept_host) = (state.clone(), host.clone());
        thread::spawn(move || {
            for stream in listener.incoming() {
                let Ok(mut stream) = stream else { break };
                let (state, host) = (accept_state.clone(), accept_host.clone());
                thread::spawn(move || {
                    serve_connection(&mut stream, &state, host.as_ref(), |request| {
                        ControlResponse::failure(request.id, "unknown_method", "unknown")
                    });
                });
            }
        });
        Server {
            state,
            host,
            address,
            token: env.token,
        }
    }

    fn environment(server: &Server, token: &str) -> HookEnvironment {
        HookEnvironment {
            pane_id: 3,
            address: server.address.clone(),
            token: token.into(),
            decision_secs: 30,
            wait_enabled: true,
            debug: false,
        }
    }

    fn invoke(environment: &HookEnvironment, agent: &str, event: &str, payload: Value) -> String {
        let args: Vec<OsString> = vec![agent.into(), event.into()];
        let mut out = Vec::new();
        run(
            &args,
            Some(environment),
            Box::new(Cursor::new(payload.to_string().into_bytes())),
            &mut out,
        );
        String::from_utf8(out).expect("utf-8 output")
    }

    #[test]
    fn desktop_credentials_cannot_impersonate_a_pane_hook() {
        let server = serve();
        let request = ControlRequest {
            protocol: PROTOCOL_VERSION,
            id: "desktop-hook".into(),
            token: TOKEN.into(),
            method: METHOD_HOOK.into(),
            params: json!({}),
            caller: terax_control_protocol::CallerContext { pane_id: Some(3) },
        };
        assert!(authenticate(&request, &server.state, server.host.as_ref()).is_err());
    }

    #[test]
    fn pane_credentials_bind_generation_caller_methods_and_recent_request_ids() {
        let server = serve();
        let mut request = ControlRequest {
            protocol: PROTOCOL_VERSION,
            id: "hook-1".into(),
            token: server.token.clone(),
            method: METHOD_HOOK.into(),
            params: json!({}),
            caller: terax_control_protocol::CallerContext { pane_id: Some(3) },
        };
        request.caller.pane_id = Some(4);
        assert!(authenticate(&request, &server.state, server.host.as_ref()).is_err());
        request.caller.pane_id = Some(3);
        request.method = "future_privileged_method".into();
        assert!(authenticate(&request, &server.state, server.host.as_ref()).is_err());
        request.method = METHOD_HOOK.into();
        assert_eq!(
            authenticate(&request, &server.state, server.host.as_ref()).unwrap(),
            Some(9)
        );
        assert_eq!(
            authenticate(&request, &server.state, server.host.as_ref())
                .unwrap_err()
                .error
                .unwrap()
                .code,
            "duplicate_request"
        );
        request.id = "hook-2".into();
        server.host.live.lock().unwrap().as_mut().unwrap().pty_id = 10;
        assert!(authenticate(&request, &server.state, server.host.as_ref()).is_err());
        let fresh = server.state.shell_env(3).unwrap();
        assert_ne!(fresh.token, server.token);
        server
            .state
            .activate_shell(&fresh, 10, server.host.as_ref());
        request.token = fresh.token;
        assert_eq!(
            authenticate(&request, &server.state, server.host.as_ref()).unwrap(),
            Some(10)
        );
        request.id = "hook-3".into();
        *server.host.live.lock().unwrap() = None;
        assert!(authenticate(&request, &server.state, server.host.as_ref()).is_err());
        request.token = TOKEN.into();
        request.method = METHOD_PING.into();
        assert_eq!(
            authenticate(&request, &server.state, server.host.as_ref()).unwrap(),
            None
        );
    }

    #[test]
    fn a_live_pane_retains_cli_access_and_replay_storage_is_bounded() {
        let server = serve();
        let mut request = ControlRequest {
            protocol: PROTOCOL_VERSION,
            id: "cli".into(),
            token: server.token.clone(),
            method: METHOD_OPEN.into(),
            params: json!({}),
            caller: terax_control_protocol::CallerContext { pane_id: Some(3) },
        };
        for method in [
            METHOD_OPEN,
            METHOD_IDENTIFY,
            METHOD_PING,
            METHOD_CAPABILITIES,
        ] {
            request.method = method.into();
            assert!(authenticate(&request, &server.state, server.host.as_ref()).is_ok());
        }
        request.method = METHOD_HOOK.into();
        for id in 0..RECENT_HOOK_IDS + 2 {
            request.id = format!("hook-{id}");
            assert!(authenticate(&request, &server.state, server.host.as_ref()).is_ok());
        }
        let panes = server.state.0.panes.lock().unwrap();
        let credential = &panes.get(&3).unwrap()[0];
        assert_eq!(credential.seen.len(), RECENT_HOOK_IDS);
        assert_eq!(credential.order.len(), RECENT_HOOK_IDS);
    }

    #[test]
    fn startup_cli_waits_for_publication_and_failed_spawns_never_authenticate() {
        for succeeds in [true, false] {
            let server = serve();
            let env = server.state.shell_env(3).unwrap();
            let pending = server.state.pending_shell(&env);
            let request = ControlRequest {
                protocol: PROTOCOL_VERSION,
                id: "startup".into(),
                token: env.token.clone(),
                method: METHOD_PING.into(),
                params: json!({}),
                caller: terax_control_protocol::CallerContext { pane_id: Some(3) },
            };
            let (began_tx, began_rx) = mpsc::channel();
            let (done_tx, done_rx) = mpsc::channel();
            let (state, host) = (server.state.clone(), server.host.clone());
            let worker = thread::spawn(move || {
                began_tx.send(()).unwrap();
                done_tx
                    .send(authenticate(&request, &state, host.as_ref()))
                    .unwrap();
            });
            began_rx.recv().unwrap();
            assert!(done_rx.recv_timeout(Duration::from_millis(100)).is_err());
            if succeeds {
                server.state.activate_shell(&env, 9, server.host.as_ref());
            }
            drop(pending);
            assert_eq!(done_rx.recv().unwrap().is_ok(), succeeds);
            worker.join().unwrap();
            assert!(server.state.0.starting.lock().unwrap().is_empty());
        }
    }

    #[test]
    fn a_generation_change_after_authentication_cannot_emit_or_register_a_decision() {
        let server = serve();
        server.state.hooks().broker.set_window_ready("main", true);
        let request = ControlRequest {
            protocol: PROTOCOL_VERSION,
            id: "generation-race".into(),
            token: server.token.clone(),
            method: METHOD_HOOK.into(),
            params: json!({"agent":"claude", "event":"PermissionRequest", "payload":{}, "wait_secs":1}),
            caller: terax_control_protocol::CallerContext { pane_id: Some(3) },
        };
        let pty = authenticate(&request, &server.state, server.host.as_ref())
            .unwrap()
            .unwrap();
        assert_eq!(pty, 9);
        server.host.live.lock().unwrap().as_mut().unwrap().pty_id = 10;
        let listener = TcpListener::bind(("127.0.0.1", 0)).unwrap();
        let _client = TcpStream::connect(listener.local_addr().unwrap()).unwrap();
        let (stream, _) = listener.accept().unwrap();
        let response = agent_events::handle_bound(
            &stream,
            &request,
            server.state.hooks(),
            server.host.as_ref(),
            pty,
        );
        assert_eq!(response.error.unwrap().code, "unauthorized");
        assert!(server.host.events.lock().unwrap().is_empty());
        assert!(server.host.signals.lock().unwrap().is_empty());
        assert_eq!(server.state.hooks().broker.pending_count(), 0);
    }

    #[test]
    fn a_cli_hook_becomes_a_structured_event() {
        let server = serve();
        let output = invoke(
            &environment(&server, &server.token),
            "codex",
            "Stop",
            json!({
                "session_id": "sess-1",
                "transcript_path": null,
                "cwd": "/repo",
                "last_assistant_message": "All done",
                "tool_response": "x".repeat(300_000),
            }),
        );
        assert_eq!(output, "{}\n");

        let events = server.host.events.lock().unwrap();
        assert_eq!(events.len(), 1);
        assert_eq!((events[0].pane_id, events[0].pty_id), (3, 9));
        assert_eq!(events[0].facts.kind, HookKind::Stop);
        assert_eq!(events[0].facts.session_id.as_deref(), Some("sess-1"));
        assert_eq!(events[0].facts.cwd.as_deref(), Some("/repo"));
        assert_eq!(events[0].facts.message.as_deref(), Some("All done"));
        assert_eq!(
            *server.host.signals.lock().unwrap(),
            vec!["started:codex", "finished:"]
        );
    }

    #[test]
    fn a_wrong_token_is_rejected_without_an_event() {
        let server = serve();
        let output = invoke(
            &environment(&server, &"b".repeat(64)),
            "claude",
            "Stop",
            json!({ "session_id": "s" }),
        );
        assert_eq!(output, "{}\n");
        assert!(server.host.events.lock().unwrap().is_empty());
    }

    #[test]
    fn a_pane_without_a_terminal_is_rejected() {
        let server = serve();
        let mut environment = environment(&server, &server.token);
        environment.pane_id = 99;
        invoke(&environment, "claude", "Stop", json!({}));
        assert!(server.host.events.lock().unwrap().is_empty());
    }

    #[test]
    fn a_permission_round_trip_returns_the_agent_decision_json() {
        let server = serve();
        server.state.hooks().broker.set_window_ready("main", true);
        let (state, host) = (server.state.clone(), server.host.clone());
        let ui = thread::spawn(move || {
            let id = loop {
                let id = host
                    .events
                    .lock()
                    .unwrap()
                    .iter()
                    .find_map(|event| event.facts.permission.as_ref()?.request_id.clone());
                if let Some(id) = id {
                    break id;
                }
                thread::sleep(Duration::from_millis(5));
            };
            let decision = HookDecision::Allow { remember: Some(0) };
            assert!(state.hooks().broker.resolve("main", &id, decision));
        });
        let output = invoke(
            &environment(&server, &server.token),
            "claude",
            "PermissionRequest",
            json!({
                "session_id": "s",
                "tool_name": "Bash",
                "tool_input": { "command": "npm test" },
                "permission_suggestions": [
                    { "type": "addRules", "behavior": "allow", "destination": "session",
                      "rules": [{ "toolName": "Bash", "ruleContent": "npm test" }] }
                ],
            }),
        );
        ui.join().unwrap();
        let value: Value = serde_json::from_str(output.trim()).expect("decision json");
        let decision = &value["hookSpecificOutput"]["decision"];
        assert_eq!(
            value["hookSpecificOutput"]["hookEventName"],
            "PermissionRequest"
        );
        assert_eq!(decision["behavior"], "allow");
        assert_eq!(decision["updatedPermissions"][0]["destination"], "session");
        assert_eq!(
            server.host.kinds(),
            vec![HookKind::PermissionRequest, HookKind::PermissionResolved]
        );
    }

    #[test]
    fn a_permission_with_no_ui_falls_back_to_the_agent_prompt() {
        let server = serve();
        let started = std::time::Instant::now();
        let output = invoke(
            &environment(&server, &server.token),
            "claude",
            "PermissionRequest",
            json!({ "tool_name": "Bash" }),
        );
        assert_eq!(output, "{}\n");
        assert!(started.elapsed() < Duration::from_secs(5));
    }
}

#[cfg(unix)]
#[test]
fn descriptor_is_private_to_the_current_user() {
    use std::os::unix::fs::PermissionsExt;

    let temp = tempfile::tempdir().expect("temp directory");
    let path = temp.path().join("control.json");
    let descriptor = ControlDescriptor {
        protocol: PROTOCOL_VERSION,
        address: "127.0.0.1:4312".into(),
        token: "a".repeat(64),
        pid: 11,
        app_version: "test".into(),
    };
    write_descriptor(&path, &descriptor).expect("write descriptor");

    let mode = std::fs::metadata(path)
        .expect("descriptor metadata")
        .permissions()
        .mode()
        & 0o777;
    assert_eq!(mode, 0o600);
}
