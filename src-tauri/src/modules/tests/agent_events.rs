use super::*;
use serde_json::Value;
use std::io::{BufRead, BufReader, Read, Write};
use std::net::TcpListener;
use std::sync::Arc;
use std::thread;
use terax_control_protocol::{CallerContext, PROTOCOL_VERSION};

use super::test_host::FakeHost;

fn request(
    agent: &str,
    event: &str,
    payload: Value,
    wait: Option<u32>,
    pane: Option<u32>,
) -> ControlRequest {
    ControlRequest {
        protocol: PROTOCOL_VERSION,
        id: "req-1".into(),
        token: String::new(),
        method: "hook".into(),
        params: json!(HookParams {
            agent: agent.into(),
            event: event.into(),
            payload,
            wait_secs: wait,
        }),
        caller: CallerContext { pane_id: pane },
    }
}

fn socket_pair() -> (TcpStream, TcpStream) {
    let listener = TcpListener::bind(("127.0.0.1", 0)).unwrap();
    let client = TcpStream::connect(listener.local_addr().unwrap()).unwrap();
    let (server, _) = listener.accept().unwrap();
    (server, client)
}

fn result(response: &ControlResponse) -> HookResult {
    assert!(response.ok, "{:?}", response.error);
    serde_json::from_value(response.result.clone().unwrap()).unwrap()
}

#[test]
fn observed_hooks_emit_one_event_and_the_matching_legacy_signals() {
    let host = FakeHost::new(true);
    let state = HookState::default();
    let (server, _client) = socket_pair();
    let prompt = request(
        "claude",
        "UserPromptSubmit",
        json!({ "session_id": "s", "prompt": "go" }),
        None,
        Some(3),
    );
    assert_eq!(
        result(&handle(&server, &prompt, &state, host.as_ref())),
        HookResult {
            accepted: true,
            decision: None,
            held: false
        }
    );
    let stop = request(
        "claude",
        "Stop",
        json!({ "last_assistant_message": "done" }),
        None,
        Some(3),
    );
    handle(&server, &stop, &state, host.as_ref());

    assert_eq!(host.kinds(), vec![HookKind::Prompt, HookKind::Stop]);
    let events = host.events.lock().unwrap();
    assert_eq!((events[0].pane_id, events[0].pty_id), (3, 9));
    assert_eq!(events[0].facts.session_id.as_deref(), Some("s"));
    assert_eq!(events[1].facts.message.as_deref(), Some("done"));
    assert_eq!(
        *host.signals.lock().unwrap(),
        vec!["started:claude", "working:", "finished:"]
    );
}

#[test]
fn helper_hooks_cannot_drive_the_lead_or_emit_a_legacy_transition() {
    let host = FakeHost::new(true);
    let state = HookState::default();
    let (server, _client) = socket_pair();
    let deliver = |event, payload| {
        let r = request("claude", event, payload, None, Some(3));
        if event != "UserPromptSubmit" {
            assert!(claude_helper(&r));
        }
        handle_bound(&server, &r, &state, host.as_ref(), 9)
    };
    deliver("UserPromptSubmit", json!({"session_id":"s","prompt":"go"}));
    deliver("SubagentStart", json!({"session_id":"s","agent_id":"a"}));
    deliver(
        "PostToolUse",
        json!({"session_id":"s","tool_name":"Agent",
        "tool_input":{"description":"Count","prompt":"PRIVATE"},"tool_response":{"agentId":"a"}}),
    );
    deliver(
        "SubagentStop",
        json!({"session_id":"s","agent_id":"a","last_assistant_message":"PRIVATE"}),
    );
    deliver("Stop", json!({"session_id":"s","agent_id":"a"}));
    assert_eq!(
        host.kinds(),
        [
            HookKind::Prompt,
            HookKind::SubagentStart,
            HookKind::ToolEnd,
            HookKind::SubagentStop
        ]
    );
    assert_eq!(
        *host.signals.lock().unwrap(),
        ["started:claude", "working:"]
    );
    assert!(!serde_json::to_string(&*host.events.lock().unwrap())
        .unwrap()
        .contains("PRIVATE"));

    let ask = request(
        "claude",
        "PermissionRequest",
        json!({"session_id":"s","agent_id":"a","tool_name":"Bash"}),
        None,
        Some(3),
    );
    assert!(!claude_helper(&ask));
    handle_bound(&server, &ask, &state, host.as_ref(), 9);
    assert_eq!(host.kinds().last(), Some(&HookKind::PermissionRequest));
}

#[test]
fn requests_are_rejected_before_any_side_effect() {
    let host = FakeHost::new(true);
    let state = HookState::default();
    let (server, _client) = socket_pair();
    let code = |request: ControlRequest| {
        handle(&server, &request, &state, host.as_ref())
            .error
            .unwrap()
            .code
    };
    assert_eq!(
        code(request("claude", "Stop", json!({}), None, None)),
        "unknown_pane"
    );
    assert_eq!(
        code(request("claude", "Stop", json!({}), None, Some(77))),
        "unknown_pane"
    );
    assert_eq!(
        code(request("nobody", "Stop", json!({}), None, Some(3))),
        "invalid_params"
    );
    let mut malformed = request("claude", "Stop", json!({}), None, Some(3));
    malformed.params = json!({ "agent": 5 });
    assert_eq!(code(malformed), "invalid_params");
    assert!(host.events.lock().unwrap().is_empty());
    assert!(host.signals.lock().unwrap().is_empty());

    *host.live.lock().unwrap() = None;
    assert_eq!(
        code(request("claude", "Stop", json!({}), None, Some(3))),
        "unknown_pane"
    );
}

#[test]
fn unsupported_events_are_accepted_without_effect() {
    let host = FakeHost::new(true);
    let state = HookState::default();
    let (server, _client) = socket_pair();
    let response = handle(
        &server,
        &request("claude", "PreCompact", json!({}), None, Some(3)),
        &state,
        host.as_ref(),
    );
    assert!(!result(&response).accepted);
    assert!(host.events.lock().unwrap().is_empty());
}

#[test]
fn late_tool_and_session_end_hooks_never_revive_an_exited_agent() {
    let host = FakeHost::new(true);
    let state = HookState::default();
    let (server, _client) = socket_pair();
    for event in ["PostToolUse", "PreToolUse", "SessionEnd"] {
        handle(
            &server,
            &request(
                "claude",
                event,
                json!({ "tool_name": "Bash" }),
                None,
                Some(3),
            ),
            &state,
            host.as_ref(),
        );
    }
    assert!(host.signals.lock().unwrap().is_empty());
    assert_eq!(host.events.lock().unwrap().len(), 3);
}

#[test]
fn permission_without_a_ui_falls_through_immediately() {
    let host = FakeHost::new(true);
    let state = HookState::default();
    let (server, _client) = socket_pair();
    let started = Instant::now();
    let response = handle(
        &server,
        &request(
            "claude",
            "PermissionRequest",
            json!({ "tool_name": "Bash" }),
            Some(600),
            Some(3),
        ),
        &state,
        host.as_ref(),
    );
    assert_eq!(result(&response).decision, None);
    assert!(started.elapsed() < Duration::from_secs(1));
    let events = host.events.lock().unwrap();
    assert_eq!(events.len(), 1);
    assert_eq!(
        events[0].facts.permission.as_ref().unwrap().request_id,
        None
    );
    assert_eq!(
        *host.signals.lock().unwrap(),
        vec!["started:claude", "attention:"]
    );
}

#[test]
fn the_ui_can_answer_a_pending_permission() {
    let host = FakeHost::new(true);
    let state = Arc::new(HookState::default());
    state.broker.set_window_ready("main", true);
    let (server, _client) = socket_pair();

    let answering = {
        let host = host.clone();
        let state = state.clone();
        thread::spawn(move || {
            let id = loop {
                let id = host
                    .events
                    .lock()
                    .unwrap()
                    .iter()
                    .find_map(|e| e.facts.permission.as_ref()?.request_id.clone());
                if let Some(id) = id {
                    break id;
                }
                thread::sleep(Duration::from_millis(5));
            };
            assert!(!state.broker.resolve("settings", &id, HookDecision::Ask));
            assert!(state.broker.resolve(
                "main",
                &id,
                HookDecision::Deny {
                    message: Some("no".into()),
                    interrupt: false
                }
            ));
            assert!(!state.broker.resolve("main", &id, HookDecision::Ask));
        })
    };
    let response = handle(
        &server,
        &request(
            "claude",
            "PermissionRequest",
            json!({ "tool_name": "Bash", "tool_input": { "command": "ls" } }),
            Some(30),
            Some(3),
        ),
        &state,
        host.as_ref(),
    );
    answering.join().unwrap();
    assert_eq!(
        result(&response).decision,
        Some(HookDecision::Deny {
            message: Some("no".into()),
            interrupt: false
        })
    );
    assert_eq!(
        host.kinds(),
        vec![HookKind::PermissionRequest, HookKind::PermissionResolved]
    );
    let events = host.events.lock().unwrap();
    let resolved = events[1].facts.permission.as_ref().unwrap();
    assert_eq!(resolved.outcome.as_deref(), Some("deny"));
    assert_eq!(resolved.input_preview, "ls");
    assert_eq!(state.broker.len(), 0);
}

#[test]
fn an_agent_that_goes_away_cancels_its_pending_permission() {
    let host = FakeHost::new(true);
    let state = HookState::default();
    state.broker.set_window_ready("main", true);
    let (server, client) = socket_pair();
    let closer = thread::spawn(move || {
        thread::sleep(Duration::from_millis(300));
        drop(client);
    });
    let response = handle(
        &server,
        &request(
            "claude",
            "PermissionRequest",
            json!({ "tool_name": "Bash" }),
            Some(30),
            Some(3),
        ),
        &state,
        host.as_ref(),
    );
    closer.join().unwrap();
    assert_eq!(result(&response).decision, Some(HookDecision::Ask));
    let events = host.events.lock().unwrap();
    assert_eq!(
        events[1]
            .facts
            .permission
            .as_ref()
            .unwrap()
            .outcome
            .as_deref(),
        Some("agent-gone")
    );
    assert_eq!(state.broker.len(), 0);
}

#[test]
fn a_closed_pane_cancels_its_pending_permission() {
    let host = FakeHost::new(true);
    let state = HookState::default();
    state.broker.set_window_ready("main", true);
    let (server, _client) = socket_pair();
    let closer = {
        let host = host.clone();
        thread::spawn(move || {
            thread::sleep(Duration::from_millis(300));
            *host.live.lock().unwrap() = None;
        })
    };
    let response = handle(
        &server,
        &request(
            "claude",
            "PermissionRequest",
            json!({ "tool_name": "Bash" }),
            Some(30),
            Some(3),
        ),
        &state,
        host.as_ref(),
    );
    closer.join().unwrap();
    assert_eq!(result(&response).decision, Some(HookDecision::Ask));
    let events = host.events.lock().unwrap();
    assert_eq!(
        events[1]
            .facts
            .permission
            .as_ref()
            .unwrap()
            .outcome
            .as_deref(),
        Some("pane-closed")
    );
}

#[test]
fn the_ui_going_away_releases_waiting_agents() {
    let host = FakeHost::new(true);
    let state = Arc::new(HookState::default());
    state.broker.set_window_ready("main", true);
    let (server, _client) = socket_pair();
    let withdrawn = {
        let state = state.clone();
        thread::spawn(move || {
            thread::sleep(Duration::from_millis(300));
            state.broker.set_window_ready("main", false);
        })
    };
    let response = handle(
        &server,
        &request(
            "claude",
            "PermissionRequest",
            json!({ "tool_name": "Bash" }),
            Some(30),
            Some(3),
        ),
        &state,
        host.as_ref(),
    );
    withdrawn.join().unwrap();
    assert_eq!(result(&response).decision, Some(HookDecision::Ask));
}

#[test]
fn only_decision_capable_events_wait() {
    let host = FakeHost::new(true);
    let state = HookState::default();
    state.broker.set_window_ready("main", true);
    let (server, _client) = socket_pair();
    let started = Instant::now();
    for (agent, event) in [
        ("gemini", "Notification"),
        ("claude", "PreToolUse"),
        ("pi", "PermissionRequest"),
    ] {
        let payload = json!({ "tool_name": "Bash", "notification_type": "ToolPermission" });
        let response = handle(
            &server,
            &request(agent, event, payload, Some(30), Some(3)),
            &state,
            host.as_ref(),
        );
        assert_eq!(result(&response).decision, None, "{agent} {event}");
    }
    assert!(started.elapsed() < Duration::from_secs(1));
}

#[test]
fn the_broker_caps_pending_requests_globally_and_per_pane() {
    let broker = DecisionBroker::default();
    broker.set_window_ready("main", true);
    let mut held = Vec::new();
    for _ in 0..MAX_PENDING_PER_PANE {
        held.push(broker.register(1, "main").unwrap());
    }
    assert_eq!(broker.register(1, "main").unwrap_err(), Busy::Pane);
    for pane in 2..2 + (MAX_PENDING_DECISIONS - MAX_PENDING_PER_PANE) as u32 {
        held.push(broker.register(pane, "main").unwrap());
    }
    assert_eq!(broker.register(99, "main").unwrap_err(), Busy::Global);
    let (id, _) = held.pop().unwrap();
    broker.discard(&id);
    assert!(broker.register(99, "main").is_ok());
}

#[test]
fn request_ids_are_unguessable_and_unique() {
    let broker = DecisionBroker::default();
    broker.set_window_ready("main", true);
    let (first, _a) = broker.register(1, "main").unwrap();
    let (second, _b) = broker.register(1, "main").unwrap();
    assert_ne!(first, second);
    assert_eq!(first.len(), 34);
    assert!(first.starts_with("d-"));
    assert!(first[2..].bytes().all(|b| b.is_ascii_hexdigit()));
}

#[test]
fn waiting_ends_on_answer_cancel_or_timeout() {
    let (sender, receiver) = mpsc::sync_channel(1);
    sender.send(HookDecision::Ask).unwrap();
    assert_eq!(
        await_decision(
            &receiver,
            Duration::from_secs(5),
            Duration::from_millis(5),
            || None
        ),
        Verdict::Decided(HookDecision::Ask)
    );
    let (_sender, receiver) = mpsc::sync_channel::<HookDecision>(1);
    assert_eq!(
        await_decision(
            &receiver,
            Duration::from_millis(30),
            Duration::from_millis(5),
            || None
        ),
        Verdict::Cancelled(Cancel::Timeout)
    );
    let mut ticks = 0;
    assert_eq!(
        await_decision(
            &receiver,
            Duration::from_secs(5),
            Duration::from_millis(5),
            || {
                ticks += 1;
                (ticks == 3).then_some(Cancel::PaneClosed)
            }
        ),
        Verdict::Cancelled(Cancel::PaneClosed)
    );
    drop(_sender);
    assert_eq!(
        await_decision(
            &receiver,
            Duration::from_secs(5),
            Duration::from_millis(5),
            || None
        ),
        Verdict::Cancelled(Cancel::UiGone)
    );
}

#[test]
fn the_limiter_throttles_floods_and_recovers() {
    let mut limiter = HookLimiter::default();
    let start = Instant::now();
    let allowed = (0..500).filter(|_| limiter.allow(1, start)).count();
    assert_eq!(allowed, BUCKET_CAPACITY as usize);
    assert!(limiter.allow(2, start));
    assert!(!limiter.allow(1, start));
    assert!(limiter.allow(1, start + Duration::from_secs(1)));
}

#[test]
fn a_flood_of_tool_events_is_dropped_but_turn_boundaries_are_not() {
    let host = FakeHost::new(true);
    let state = HookState::default();
    let (server, _client) = socket_pair();
    let mut dropped = 0;
    for _ in 0..300 {
        let response = handle(
            &server,
            &request(
                "claude",
                "PostToolUse",
                json!({ "tool_name": "Bash" }),
                None,
                Some(3),
            ),
            &state,
            host.as_ref(),
        );
        if !result(&response).accepted {
            dropped += 1;
        }
    }
    assert!(dropped >= 150);
    let stop = handle(
        &server,
        &request("claude", "Stop", json!({}), None, Some(3)),
        &state,
        host.as_ref(),
    );
    assert!(result(&stop).accepted);
}

#[test]
fn hook_kinds_map_to_legacy_intents() {
    let facts = |kind: HookKind, notification: Option<&str>| {
        let mut facts = HookFacts::new(kind);
        facts.notification_type = notification.map(str::to_string);
        facts
    };
    let table = [
        (HookKind::SessionStart, None, HookIntent::Start),
        (HookKind::Prompt, None, HookIntent::Working),
        (HookKind::ToolStart, None, HookIntent::Activity),
        (HookKind::ToolEnd, None, HookIntent::Activity),
        (HookKind::SubagentStart, None, HookIntent::Activity),
        (HookKind::SubagentStop, None, HookIntent::Activity),
        (HookKind::PermissionRequest, None, HookIntent::Attention),
        (HookKind::StopFailure, None, HookIntent::Attention),
        (HookKind::Notification, None, HookIntent::Attention),
        (
            HookKind::Notification,
            Some("permission_prompt"),
            HookIntent::Attention,
        ),
        (
            HookKind::Notification,
            Some("idle_prompt"),
            HookIntent::Quiet,
        ),
        (
            HookKind::Notification,
            Some("auth_success"),
            HookIntent::Quiet,
        ),
        (
            HookKind::Notification,
            Some("agent_completed"),
            HookIntent::Quiet,
        ),
        (HookKind::Stop, None, HookIntent::Finished),
        (HookKind::Interrupt, None, HookIntent::Finished),
        (HookKind::SessionEnd, None, HookIntent::Quiet),
    ];
    for (kind, notification, expected) in table {
        assert_eq!(
            intent_for(&facts(kind, notification)),
            expected,
            "{kind:?} {notification:?}"
        );
    }
}

#[test]
fn peer_close_is_detected_without_consuming_data() {
    let (mut server, mut client) = socket_pair();
    assert!(!peer_closed(&server));
    client.write_all(b"x").unwrap();
    thread::sleep(Duration::from_millis(50));
    assert!(!peer_closed(&server));
    let mut byte = [0u8; 1];
    server.read_exact(&mut byte).unwrap();
    assert_eq!(&byte, b"x");
    drop(client);
    thread::sleep(Duration::from_millis(50));
    assert!(peer_closed(&server));
}

#[test]
fn a_held_notice_precedes_the_final_decision() {
    let host = FakeHost::new(true);
    let state = Arc::new(HookState::default());
    state.broker.set_window_ready("main", true);
    let (server, client) = socket_pair();
    let serving = {
        let (host, state) = (host.clone(), state.clone());
        thread::spawn(move || {
            handle(
                &server,
                &request(
                    "claude",
                    "PermissionRequest",
                    json!({ "tool_name": "Bash" }),
                    Some(30),
                    Some(3),
                ),
                &state,
                host.as_ref(),
            )
        })
    };

    let mut line = String::new();
    BufReader::new(client).read_line(&mut line).unwrap();
    let interim: ControlResponse = serde_json::from_str(&line).unwrap();
    assert_eq!(interim.id, "req-1");
    assert_eq!(
        result(&interim),
        HookResult {
            accepted: true,
            held: true,
            decision: None
        }
    );

    let id = loop {
        let id = host
            .events
            .lock()
            .unwrap()
            .iter()
            .find_map(|e| e.facts.permission.as_ref()?.request_id.clone());
        if let Some(id) = id {
            break id;
        }
        thread::sleep(Duration::from_millis(5));
    };
    assert!(state
        .broker
        .resolve("main", &id, HookDecision::Allow { remember: None }));
    let last = serving.join().unwrap();
    assert_eq!(
        result(&last),
        HookResult {
            accepted: true,
            held: false,
            decision: Some(HookDecision::Allow { remember: None })
        }
    );
}

#[test]
fn requests_that_do_not_wait_send_a_single_final_answer() {
    let host = FakeHost::new(true);
    let state = HookState::default();
    let (server, mut client) = socket_pair();
    let response = handle(
        &server,
        &request("claude", "Stop", json!({}), None, Some(3)),
        &state,
        host.as_ref(),
    );
    assert!(!result(&response).held);
    drop(server);
    let mut written = Vec::new();
    client.read_to_end(&mut written).unwrap();
    assert!(written.is_empty());
}

#[test]
fn a_late_tool_hook_never_hides_a_pending_permission() {
    let host = FakeHost::new(true);
    let state = HookState::default();
    let (server, _client) = socket_pair();
    for (event, payload) in [
        ("UserPromptSubmit", json!({ "prompt": "go" })),
        (
            "PermissionRequest",
            json!({ "tool_name": "Bash", "tool_input": { "command": "ls" } }),
        ),
        // Background hooks lose the race against the synchronous one.
        (
            "PreToolUse",
            json!({ "tool_name": "Bash", "tool_input": { "command": "ls" } }),
        ),
        (
            "PostToolUse",
            json!({ "tool_name": "Read", "tool_input": { "file_path": "/a" } }),
        ),
    ] {
        handle(
            &server,
            &request("claude", event, payload, None, Some(3)),
            &state,
            host.as_ref(),
        );
    }
    assert_eq!(
        *host.signals.lock().unwrap(),
        vec!["started:claude", "working:", "attention:"]
    );
    assert_eq!(host.events.lock().unwrap().len(), 4);
}

#[test]
fn readiness_is_tracked_per_window() {
    let broker = DecisionBroker::default();
    assert!(!broker.ui_ready("main"));
    broker.set_window_ready("main", true);
    assert!(broker.ui_ready("main"));
    assert!(!broker.ui_ready("settings"));
    assert_eq!(
        broker.register(2, "settings").unwrap_err(),
        Busy::UiUnavailable
    );

    let (_main_id, main_receiver) = broker.register(1, "main").unwrap();
    broker.set_window_ready("settings", true);
    let (other_id, other_receiver) = broker.register(2, "settings").unwrap();
    // A reload of one window releases only the agents waiting on it.
    broker.set_window_ready("settings", false);
    assert!(matches!(
        other_receiver.try_recv(),
        Err(mpsc::TryRecvError::Disconnected)
    ));
    assert!(matches!(
        main_receiver.try_recv(),
        Err(mpsc::TryRecvError::Empty)
    ));
    assert!(broker.ui_ready("main"));
    assert_eq!(broker.len(), 1);
    assert_eq!(
        broker.register(2, "settings").unwrap_err(),
        Busy::UiUnavailable
    );
    broker.set_window_ready("settings", true);
    assert!(!broker.resolve("settings", &other_id, HookDecision::Ask));

    broker.reset_all();
    assert!(!broker.ui_ready("main"));
    assert_eq!(broker.len(), 0);
}

#[test]
fn a_window_that_is_not_ready_does_not_hold_agents_of_other_windows() {
    let host = FakeHost::new(true);
    let state = HookState::default();
    // Another window announced decisions; the pane's own window did not.
    state.broker.set_window_ready("settings", true);
    let (server, _client) = socket_pair();
    let started = Instant::now();
    let response = handle(
        &server,
        &request(
            "claude",
            "PermissionRequest",
            json!({ "tool_name": "Bash" }),
            Some(30),
            Some(3),
        ),
        &state,
        host.as_ref(),
    );
    assert_eq!(result(&response).decision, None);
    assert!(started.elapsed() < Duration::from_secs(1));
}

#[test]
fn a_page_reload_releases_a_waiting_agent() {
    let host = FakeHost::new(true);
    let state = Arc::new(HookState::default());
    state.broker.set_window_ready("main", true);
    let (server, _client) = socket_pair();
    let reload = {
        let state = state.clone();
        thread::spawn(move || {
            thread::sleep(Duration::from_millis(300));
            state.broker.set_window_ready("main", false);
        })
    };
    let response = handle(
        &server,
        &request(
            "claude",
            "PermissionRequest",
            json!({ "tool_name": "Bash" }),
            Some(30),
            Some(3),
        ),
        &state,
        host.as_ref(),
    );
    reload.join().unwrap();
    assert_eq!(result(&response).decision, Some(HookDecision::Ask));
}

#[test]
fn unclear_ancestry_preserves_installed_hooks() {
    let host = FakeHost::new(true);
    let state = HookState::default();
    let (server, _client) = socket_pair();
    let hook = request(
        "codex",
        "SessionStart",
        json!({"session_id":"other-thread"}),
        None,
        Some(3),
    );
    let response = handle_bound(&server, &hook, &state, host.as_ref(), 9);
    assert!(host.pane(3, Some(9)).unwrap().link.is_hooked());
    assert!(result(&response).accepted);
    assert_eq!(host.kinds().len(), 1);
}

#[test]
#[cfg(unix)]
fn typed_codex_keeps_details_and_hook_binding() {
    let host = FakeHost::new(true);
    let state = HookState::default();
    let (server, _client) = socket_pair();
    let mut child = std::process::Command::new("sleep")
        .arg("4")
        .spawn()
        .unwrap();
    let mut hook = request(
        "codex",
        "UserPromptSubmit",
        json!({"session_id":"local","prompt":"go"}),
        None,
        Some(3),
    );
    hook.id = format!("{}-123-1", child.id());
    let response = handle_bound(&server, &hook, &state, host.as_ref(), 9);
    let _ = child.kill();
    child.wait().unwrap();
    assert!(result(&response).accepted);
    assert_eq!(host.kinds(), vec![HookKind::Prompt]);
    assert!(host.pane(3, Some(9)).unwrap().link.is_hooked());
}

#[test]
fn status_numbers_reach_the_pane_without_touching_the_agent() {
    let host = FakeHost::new(true);
    let state = HookState::default();
    let (server, _client) = socket_pair();
    let status = |payload: Value, pane| request("claude", "status", payload, None, Some(pane));
    let numbers = json!({ "session_id": "s", "context_tokens": 5_000, "extra": "ignored" });
    for _ in 0..50 {
        handle(&server, &status(numbers.clone(), 3), &state, host.as_ref());
    }
    let seen = host.statuses.lock().unwrap().len();
    assert!(
        (10..20).contains(&seen),
        "one session is rate limited: {seen}"
    );
    assert_eq!(host.statuses.lock().unwrap()[0].0, 9);
    assert!(host.kinds().is_empty() && host.signals.lock().unwrap().is_empty());

    // Turn boundaries of the same pane are not starved by it.
    handle(
        &server,
        &request("claude", "Stop", json!({}), None, Some(3)),
        &state,
        host.as_ref(),
    );
    assert_eq!(host.kinds(), vec![HookKind::Stop]);

    let state = HookState::default();
    let count = host.statuses.lock().unwrap().len();
    let garbage = handle(&server, &status(json!([1, "x"]), 3), &state, host.as_ref());
    assert!(garbage.ok);
    assert!(!handle(&server, &status(numbers, 4), &state, host.as_ref()).ok);
    assert_eq!(host.statuses.lock().unwrap().len(), count);
}
