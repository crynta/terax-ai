use super::*;
use std::io::Cursor;

#[test]
fn retrying_a_launch_only_repeats_a_failed_activation() {
    let state = ControlState::default();
    assert!(!state.launch_once("a", || false));
    assert!(state.launch_once("a", || {
        assert!(!state.launch_once("a", || panic!("duplicate in flight")));
        true
    }));
    assert!(state.launch_once("a", || panic!("already accepted")));
    assert!(state.launch_once("b", || true));
}

#[test]
fn a_concurrent_retry_receives_the_original_launch_result() {
    for accepted in [true, false] {
        let state = ControlState::default();
        thread::scope(|scope| {
            let mut retry = None;
            let result = state.launch_once("a", || {
                retry = Some(scope.spawn(|| state.launch_once("a", || panic!("duplicate launch"))));
                let deadline = Instant::now() + Duration::from_secs(2);
                while !matches!(
                    state.0.launches.lock().unwrap().get("a"),
                    Some(LaunchReceipt::Pending { waiters, .. }) if !waiters.is_empty()
                ) {
                    assert!(Instant::now() < deadline, "retry never joined the launch");
                    thread::yield_now();
                }
                accepted
            });
            assert_eq!(result, accepted);
            assert_eq!(retry.unwrap().join().unwrap(), accepted);
        });
    }
}

#[test]
fn a_panicking_launch_releases_its_waiters_and_allows_a_retry() {
    let state = ControlState::default();
    let (tx, rx) = mpsc::sync_channel(1);
    let result = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
        state.launch_once("a", || {
            {
                let mut launches = state.0.launches.lock().unwrap();
                let Some(LaunchReceipt::Pending { waiters, .. }) = launches.get_mut("a") else {
                    panic!("expected a pending launch");
                };
                waiters.push(tx);
            }
            panic!("activation failed");
        });
    }));
    assert!(result.is_err());
    assert_eq!(rx.try_recv(), Ok(false));
    assert!(state.launch_once("a", || true));
}

#[test]
fn launch_requires_its_own_ticket_and_stops_before_restart() {
    let state = ControlState::default();
    let mut request = ControlRequest {
        id: "request".into(),
        protocol: PROTOCOL_VERSION,
        method: crate::instance::METHOD.into(),
        token: "pane".into(),
        caller: Default::default(),
        params: json!({}),
    };
    assert!(state.launch_reply(&request).is_none());
    state
        .0
        .launch
        .set((PathBuf::new(), "ab".repeat(32)))
        .unwrap();
    assert!(state.launch_reply(&request).is_none());
    request.token = "ab".repeat(16);
    assert_eq!(
        state.launch_reply(&request).unwrap(),
        "ab".repeat(16).as_bytes()
    );
    request.protocol += 1;
    assert!(state.launch_reply(&request).is_none());
    request.protocol = PROTOCOL_VERSION;
    state.shutdown();
    assert!(state.launch_reply(&request).is_none());
}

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
#[cfg(unix)]
fn only_a_confirmed_bridge_output_commits_a_receipt() {
    for input in [b"".as_slice(), b"0".as_slice(), b"1".as_slice()] {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let mut client = TcpStream::connect(listener.local_addr().unwrap()).unwrap();
        let (mut server, _) = listener.accept().unwrap();
        client.write_all(input).unwrap();
        client.shutdown(std::net::Shutdown::Write).unwrap();
        assert_eq!(output_confirmed(&mut server), input == b"1");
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
fn shutdown_stops_advertising_shell_credentials() {
    let state = ControlState::default();
    assert!(state
        .0
        .runtime
        .set(RuntimeInfo {
            mcp_token: "test".into(),
            instance: None,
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
                mcp_token: "test".into(),
                instance: None,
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
                    serve_connection(&mut stream, &state, host.as_ref(), |request, _| {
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
            bridge: None,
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
            "claude",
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
            vec!["started:claude", "finished:"]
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

#[test]
fn moving_builds_refreshes_the_stable_bridge_and_per_instance_launcher() {
    let home = tempfile::tempdir().unwrap();
    let stable = home.path().join("bridges");
    std::fs::create_dir(&stable).unwrap();
    let old = home.path().join("old-build");
    let new = home.path().join("new-build");
    std::fs::write(&old, b"old CLI").unwrap();
    std::fs::write(&new, b"new CLI").unwrap();
    install_bridge_from(&stable, &old).unwrap();
    let descriptor = home.path().join("control.json");
    let bin = prepare_cli_launcher(&descriptor, &old).unwrap();
    install_bridge_from(&stable, &new).unwrap();
    prepare_cli_launcher(&descriptor, &new).unwrap();
    std::fs::remove_file(old).unwrap();
    assert_eq!(std::fs::read(stable.join("terax")).unwrap(), b"new CLI");
    assert_eq!(
        std::fs::read(bin.join(if cfg!(windows) { "terax.exe" } else { "terax" })).unwrap(),
        b"new CLI"
    );
}

#[cfg(unix)]
#[test]
fn stable_bridge_does_not_replace_a_foreign_link() {
    let home = tempfile::tempdir().unwrap();
    let source = home.path().join("source");
    let foreign = home.path().join("foreign");
    std::fs::write(&source, b"ours").unwrap();
    std::fs::write(&foreign, b"foreign").unwrap();
    std::os::unix::fs::symlink(&foreign, home.path().join("terax")).unwrap();
    assert!(install_bridge_from(home.path(), &source).is_err());
    assert_eq!(std::fs::read(foreign).unwrap(), b"foreign");
}

#[test]
#[cfg(any(target_os = "macos", target_os = "linux"))]
fn unix_door_rejects_forged_peer_before_credentials_and_preserves_token_requirement() {
    use crate::modules::agent_events::test_host::FakeHost;
    use std::os::unix::net::UnixStream;
    use terax_control_protocol::channel::unix::Socket;
    let state = ControlState::default();
    assert!(state
        .0
        .runtime
        .set(RuntimeInfo {
            mcp_token: "fixture-mcp".into(),
            instance: None,
            address: "127.0.0.1:0".into(),
            token: "fixture-desktop".into(),
            descriptor_path: PathBuf::from("unused-control.json"),
            cli_path: None,
            launcher_dir: None,
        })
        .is_ok());
    let host = FakeHost::new(true);
    let env = state.shell_env(3).unwrap();
    state.activate_shell(&env, 9, host.as_ref());
    for (index, (forged_pid, valid_token, valid_ancestor, expected)) in [
        (true, false, false, Some("caller_unknown")),
        (false, false, false, Some("unauthorized")),
        (false, true, false, Some("caller_unknown")),
        (false, true, true, None),
    ]
    .into_iter()
    .enumerate()
    {
        let (mut client, server) = UnixStream::pair().unwrap();
        let mut server = Socket::accept(server).unwrap();
        let request = ControlRequest {
            protocol: PROTOCOL_VERSION,
            id: format!(
                "{}-{index}",
                if forged_pid { 1 } else { std::process::id() }
            ),
            token: if valid_token {
                env.token.clone()
            } else {
                "invented".into()
            },
            method: METHOD_HOOK.into(),
            caller: terax_control_protocol::CallerContext { pane_id: Some(3) },
            params: json!({"agent":"claude","event":"Stop","payload":{
                "session_id":"fixture-session",
                "process":if valid_ancestor { (unsafe { libc::getppid() }) as u32 } else { std::process::id() }
            }}),
        };
        let mut bytes = serde_json::to_vec(&request).unwrap();
        bytes.push(b'\n');
        client.write_all(&bytes).unwrap();
        serve_connection(&mut server, &state, host.as_ref(), |_, _| {
            panic!("must not route")
        });
        let mut line = String::new();
        BufReader::new(client).read_line(&mut line).unwrap();
        let reply: Value = serde_json::from_str(&line).unwrap();
        if let Some(expected) = expected {
            assert_eq!(reply["error"]["code"], expected);
            assert!(host.events.lock().unwrap().is_empty());
        } else {
            assert_eq!(reply["result"]["accepted"], true);
            assert_eq!(host.events.lock().unwrap().len(), 1);
        }
    }
}

/// Claude's service, a session in it and the client in a pane are real
/// processes here, with Python in Claude's place.
#[cfg(any(target_os = "macos", target_os = "linux"))]
mod outlived {
    use super::*;
    use crate::modules::agent_events::test_host::FakeHost;
    use crate::modules::orchestration::background;
    use crate::modules::pty::agent_detect::{AgentLink, AgentSignal};
    use crate::modules::pty::PaneTarget;
    use std::os::unix::net::UnixListener;
    use std::process::{Child, Command, Stdio};
    use std::sync::Arc;
    use terax_control_protocol::channel::unix::{process, Socket};
    use terax_control_protocol::hook::{AgentEvent, HookKind, StatusReport};

    const SESSION: &str = "11111111-2222-4333-a444-555555555555";
    const BRIDGE: &str = "bridge-token";

    struct Host {
        fake: Arc<FakeHost>,
        home: PathBuf,
        binary: PathBuf,
        panes: Vec<(u32, u32, u32)>,
    }
    impl AgentHost for Host {
        fn attached(&self, r: &ControlRequest, stream: &dyn Channel) -> Option<(u32, u32)> {
            background::attached_in(r, stream, &self.home, &self.binary, self.panes.clone())
        }
        fn pane_hook(&self, _: &ControlRequest, _: &PaneTarget) -> Option<String> {
            panic!("a background session never becomes a lead without consent")
        }
        fn status_line(&self, pty_id: u32, report: &StatusReport) {
            self.fake.status_line(pty_id, report);
        }
        fn pane(&self, pane_id: u32, pty: Option<u32>) -> Option<PaneTarget> {
            self.fake.pane(pane_id, pty)
        }
        fn emit_event(&self, o: &str, e: &AgentEvent, l: &AgentLink, r: Option<u64>) {
            self.fake.emit_event(o, e, l, r);
        }
        fn emit_signal(&self, signal: AgentSignal) {
            self.fake.emit_signal(signal);
        }
    }

    struct Running(Child);
    impl Drop for Running {
        fn drop(&mut self) {
            let _ = self.0.kill();
            let _ = self.0.wait();
        }
    }
    fn python(dir: &Path, args: &[&str]) -> Running {
        Running(
            Command::new("python3")
                .args(args)
                .current_dir(dir)
                .stdin(Stdio::piped())
                .stdout(Stdio::null())
                .spawn()
                .unwrap(),
        )
    }
    /// macOS replaces the launcher with the real program shortly after.
    fn program(pid: u32) -> PathBuf {
        let mut last = None;
        for _ in 0..200 {
            let now = background::program(pid);
            if let Some(now) = now.clone().filter(|_| now == last) {
                return now;
            }
            last = now;
            thread::sleep(Duration::from_millis(25));
        }
        panic!("the program did not start")
    }

    fn register(home: &Path, pid: u32) {
        #[cfg(target_os = "macos")]
        let start = {
            let out = Command::new("/bin/ps")
                .env("LC_ALL", "C")
                .env("TZ", "UTC")
                .args(["-p", &pid.to_string(), "-o", "lstart="])
                .output()
                .unwrap();
            String::from_utf8_lossy(&out.stdout).trim().to_owned()
        };
        #[cfg(target_os = "linux")]
        let start = process(pid).unwrap().start.to_string();
        assert!(process(pid).is_ok());
        std::fs::create_dir_all(home.join("sessions")).unwrap();
        std::fs::create_dir_all(home.join("jobs/11111111")).unwrap();
        let record = json!({"pid":pid,"procStart":start,"sessionId":SESSION,
            "jobId":"11111111","kind":"bg","cwd":home,"name":"Synthetic"});
        std::fs::write(
            home.join(format!("sessions/{pid}.json")),
            record.to_string(),
        )
        .unwrap();
        let job = json!({"sessionId":SESSION,"state":"working"});
        std::fs::write(home.join("jobs/11111111/state.json"), job.to_string()).unwrap();
    }

    /// The session starts one hook for every line it is given.
    const SERVICE: &str = r#"
import subprocess, sys
for line in sys.stdin:
    subprocess.run([sys.executable, "-c", """
import json, os, socket, sys
r = json.loads(sys.argv[2])
r["id"] = str(os.getpid()) + "-hook"
if "process" in r["params"]["payload"]:
    r["params"]["payload"]["process"] = os.getppid()
s = socket.socket(socket.AF_UNIX)
s.connect(sys.argv[1])
s.sendall((json.dumps(r) + "\\n").encode())
s.recv(65536)
""", sys.argv[1], line])
"#;

    struct Stage {
        dir: tempfile::TempDir,
        listener: UnixListener,
        session: Running,
        state: ControlState,
        host: Host,
    }
    impl Stage {
        fn new() -> Self {
            let dir = tempfile::tempdir().unwrap();
            let path = dir.path().join("s");
            let listener = UnixListener::bind(&path).unwrap();
            std::fs::write(dir.path().join("attach"), "import sys\nsys.stdin.read()").unwrap();
            let session = python(dir.path(), &["-c", SERVICE, path.to_str().unwrap()]);
            let binary = program(session.0.id()).canonicalize().unwrap();
            register(dir.path(), session.0.id());
            let state = ControlState::default();
            let runtime = RuntimeInfo {
                mcp_token: BRIDGE.into(),
                instance: None,
                address: "127.0.0.1:0".into(),
                token: "desktop".into(),
                descriptor_path: PathBuf::from("unused"),
                cli_path: None,
                launcher_dir: None,
            };
            assert!(state.0.runtime.set(runtime).is_ok());
            let host = Host {
                fake: FakeHost::new(true),
                home: dir.path().to_owned(),
                binary,
                panes: vec![],
            };
            Self {
                dir,
                listener,
                session,
                state,
                host,
            }
        }
        fn client(&self, words: &[&str]) -> Running {
            let client = python(self.dir.path(), words);
            program(client.0.id());
            client
        }
        fn send(&mut self, token: &str, event: &str, payload: Value) -> ControlResponse {
            let request = json!({"protocol":PROTOCOL_VERSION,"id":"","token":token,
                "method":METHOD_HOOK,"caller":{},
                "params":{"agent":"claude","event":event,"payload":payload}});
            writeln!(self.session.0.stdin.as_mut().unwrap(), "{request}").unwrap();
            let (stream, _) = self.listener.accept().unwrap();
            let mut stream = Copied(Socket::accept(stream).unwrap(), Vec::new());
            assert!(serve_connection(
                &mut stream,
                &self.state,
                &self.host,
                |_, _| panic!("not a hook")
            ));
            serde_json::from_slice(&stream.1).unwrap()
        }
    }

    /// Keeps what was answered.
    struct Copied(Socket, Vec<u8>);
    impl Read for Copied {
        fn read(&mut self, b: &mut [u8]) -> std::io::Result<usize> {
            self.0.read(b)
        }
    }
    impl Write for Copied {
        fn write(&mut self, b: &[u8]) -> std::io::Result<usize> {
            self.1.extend_from_slice(b);
            self.0.write_all(b).map(|()| b.len())
        }
        fn flush(&mut self) -> std::io::Result<()> {
            self.0.flush()
        }
    }
    impl Channel for Copied {
        fn read_timeout(&self, t: Option<Duration>) -> std::io::Result<()> {
            self.0.read_timeout(t)
        }
        fn write_timeout(&self, t: Option<Duration>) -> std::io::Result<()> {
            self.0.write_timeout(t)
        }
        fn write_shared(&self, b: &[u8]) -> std::io::Result<()> {
            self.0.write_shared(b)
        }
        fn closed(&self) -> bool {
            self.0.closed()
        }
        fn peer_identity(
            &self,
            r: &ControlRequest,
        ) -> std::io::Result<Option<terax_control_protocol::channel::PeerIdentity>> {
            self.0.peer_identity(r)
        }
        fn verify(
            &self,
            r: &ControlRequest,
        ) -> std::io::Result<Option<terax_control_protocol::channel::PeerIdentity>> {
            self.0.verify(r)
        }
    }

    #[test]
    fn an_outlived_session_reaches_exactly_the_pane_that_shows_it() {
        let mut stage = Stage::new();
        let prompt = || json!({"session_id":SESSION,"prompt":"go","process":0});
        let status = |session: &str| {
            json!({"session_id":session,"context_tokens":5000,
                "five_hour":{"used_percentage":12.0,"resets_at":1}})
        };
        let accepted = |r: &ControlResponse| r.ok && r.result.as_ref().unwrap()["accepted"] == true;
        let kinds = |stage: &Stage| stage.host.fake.kinds();

        // Another token is refused before anything is looked at.
        for token in ["desktop", ""] {
            let refused = stage.send(token, "UserPromptSubmit", prompt());
            assert_eq!(refused.error.unwrap().code, "unauthorized");
        }
        // In no pane: nothing is told, but the account's limits count.
        assert!(!accepted(&stage.send(BRIDGE, "UserPromptSubmit", prompt())));
        assert!(accepted(&stage.send(BRIDGE, "status", status(SESSION))));
        assert!(kinds(&stage).is_empty());
        {
            let mut seen = stage.host.fake.statuses.lock().unwrap();
            let (pty, report) = seen.pop().unwrap();
            assert_eq!(pty, u32::MAX);
            assert_eq!((report.session_id, report.context_tokens), (None, None));
            assert_eq!(report.five_hour.unwrap().used_percentage, 12.0);
        }

        // Clients of another session, or that have moved on, are no evidence.
        let other = stage.client(&["attach", "22222222"]);
        let moved = stage.client(&["attach"]);
        stage.host.panes = vec![(3, 9, other.0.id()), (3, 9, moved.0.id())];
        assert!(!accepted(&stage.send(BRIDGE, "UserPromptSubmit", prompt())));
        assert!(kinds(&stage).is_empty());

        let client = stage.client(&["attach", "11111111"]);
        stage.host.panes.push((3, 9, client.0.id()));
        assert!(accepted(&stage.send(BRIDGE, "UserPromptSubmit", prompt())));
        assert_eq!(kinds(&stage), [HookKind::Prompt]);
        assert_eq!(
            *stage.host.fake.signals.lock().unwrap(),
            ["started:claude", "working:"]
        );
        stage.send(BRIDGE, "status", status(SESSION));
        assert_eq!(
            stage.host.fake.statuses.lock().unwrap().last().unwrap().0,
            9
        );
        // The process proves one session. It cannot speak for another.
        let mut foreign = prompt();
        foreign["session_id"] = "33333333-2222-4333-a444-555555555555".into();
        assert!(!accepted(&stage.send(BRIDGE, "UserPromptSubmit", foreign)));

        // Two panes with the same session: neither is certain.
        let twin = stage.client(&["attach", SESSION]);
        stage.host.panes.push((4, 10, twin.0.id()));
        assert!(!accepted(&stage.send(BRIDGE, "Stop", prompt())));
        drop((twin, client));
        assert!(!accepted(&stage.send(BRIDGE, "Stop", prompt())));
        assert_eq!(kinds(&stage), [HookKind::Prompt]);

        // Closing ends the way for everybody.
        stage.state.shutdown();
        let closed = stage.send(BRIDGE, "Stop", prompt());
        assert_eq!(closed.error.unwrap().code, "unauthorized");
    }
}

#[test]
#[cfg(unix)]
fn shells_get_the_cli_that_outlives_this_terax() {
    use std::os::unix::fs::PermissionsExt;
    let dir = tempfile::tempdir().unwrap();
    let source = dir.path().join("bundled");
    std::fs::write(&source, "new").unwrap();
    let bridge = dir.path().join("bridge");
    std::fs::create_dir(&bridge).unwrap();
    let state = ControlState::default();
    let runtime = RuntimeInfo {
        mcp_token: "bridge".into(),
        instance: Some(bridge.join("77.json")),
        address: "127.0.0.1:4312".into(),
        token: "a".repeat(64),
        descriptor_path: PathBuf::from("unused"),
        cli_path: Some(source.clone()),
        launcher_dir: Some(dir.path().join("run/77/bin")),
    };
    assert!(state.0.runtime.set(runtime).is_ok());
    let cli = || state.shell_env(1).unwrap().cli_path.unwrap();
    assert!(cli().ends_with("run/77/bin/terax"));
    install_bridge_from(&bridge, &source).unwrap();
    let lasting = bridge.join("terax");
    assert_eq!(cli(), lasting.to_string_lossy());

    // The same program stays as it is, another one or another mode does not.
    let changed = || std::fs::metadata(&lasting).unwrap().modified().unwrap();
    let old = SystemTime::UNIX_EPOCH + Duration::from_secs(1000);
    let age = || {
        let file = std::fs::File::options().write(true).open(&lasting).unwrap();
        file.set_modified(old).unwrap();
    };
    age();
    install_bridge_from(&bridge, &source).unwrap();
    assert_eq!(changed(), old);
    std::fs::set_permissions(&lasting, std::fs::Permissions::from_mode(0o755)).unwrap();
    install_bridge_from(&bridge, &source).unwrap();
    assert_ne!(changed(), old);
    age();
    std::fs::write(&source, "newer").unwrap();
    install_bridge_from(&bridge, &source).unwrap();
    assert_eq!(std::fs::read(&lasting).unwrap(), b"newer");

    // Only addresses of a Terax that is gone are swept.
    let own = bridge.join(format!("{}.json", std::process::id()));
    let gone = bridge.join(format!("{}.json", i32::MAX));
    let kept = bridge.join("claude.receipt");
    for file in [&own, &gone, &kept] {
        std::fs::write(file, "{}").unwrap();
    }
    sweep_stale_endpoints(&bridge);
    assert!(own.exists() && kept.exists() && lasting.exists() && !gone.exists());
}
