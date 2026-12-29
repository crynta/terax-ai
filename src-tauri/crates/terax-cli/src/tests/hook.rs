use super::*;
use serde_json::json;
use std::io::{BufRead, Cursor};
use std::net::TcpListener;
use std::time::Instant;

fn lookup(pairs: &'static [(&'static str, &'static str)]) -> impl Fn(&str) -> Option<String> {
    move |name| {
        pairs
            .iter()
            .find(|(key, _)| *key == name)
            .map(|(_, value)| (*value).to_string())
    }
}

fn args(values: &[&str]) -> Vec<OsString> {
    values.iter().map(OsString::from).collect()
}

#[test]
fn the_environment_requires_every_terax_variable() {
    let full: &[(&str, &str)] = &[
        ("TERAX_PANE_ID", "7"),
        ("TERAX_CONTROL_ADDR", "127.0.0.1:4000"),
        ("TERAX_CONTROL_TOKEN", "tok"),
    ];
    let environment = HookEnvironment::from_lookup(lookup(full)).unwrap();
    assert_eq!(environment.pane_id, 7);
    assert_eq!(environment.decision_secs, DEFAULT_DECISION_SECS);
    assert!(environment.wait_enabled);
    assert!(!environment.debug);

    for skip in 0..full.len() {
        let mut partial: Vec<(&'static str, &'static str)> = full.to_vec();
        partial.remove(skip);
        let partial: &'static [(&'static str, &'static str)] = Box::leak(partial.into());
        assert_eq!(
            HookEnvironment::from_lookup(lookup(partial)),
            None,
            "{skip}"
        );
    }
    assert_eq!(
        HookEnvironment::from_lookup(lookup(&[
            ("TERAX_PANE_ID", "x"),
            ("TERAX_CONTROL_ADDR", "a"),
            ("TERAX_CONTROL_TOKEN", "t"),
        ])),
        None
    );
}

#[test]
fn decision_wait_is_configurable_and_clamped() {
    let with = |timeout: &'static str, wait: &'static str| {
        let pairs: &'static [(&'static str, &'static str)] = Box::leak(
            vec![
                ("TERAX_PANE_ID", "1"),
                ("TERAX_CONTROL_ADDR", "a"),
                ("TERAX_CONTROL_TOKEN", "t"),
                ("TERAX_HOOK_TIMEOUT", timeout),
                ("TERAX_HOOK_WAIT", wait),
                ("TERAX_HOOK_DEBUG", "1"),
            ]
            .into(),
        );
        HookEnvironment::from_lookup(lookup(pairs)).unwrap()
    };
    assert_eq!(with("30", "1").decision_secs, 30);
    assert_eq!(with("0", "1").decision_secs, 1);
    assert_eq!(with("999999", "1").decision_secs, MAX_DECISION_SECS);
    assert_eq!(with("abc", "1").decision_secs, DEFAULT_DECISION_SECS);
    assert!(!with("30", "0").wait_enabled);
    assert!(with("30", "1").debug);
}

#[test]
fn arguments_are_validated_without_failing_loudly() {
    assert_eq!(
        parse_args(&args(&["claude", "Stop"])).unwrap(),
        (AgentName::Claude, "Stop".to_string())
    );
    assert!(parse_args(&args(&["nobody", "Stop"])).is_err());
    assert!(parse_args(&args(&["claude"])).is_err());
    assert!(parse_args(&args(&["claude", ""])).is_err());
    assert!(parse_args(&args(&["claude", "Stop;rm"])).is_err());
    assert!(parse_args(&args(&["claude", &"E".repeat(MAX_EVENT_NAME + 1)])).is_err());
}

#[test]
fn outside_terax_the_hook_prints_an_empty_object_and_does_nothing() {
    let mut out = Vec::new();
    run(
        &args(&["claude", "Stop"]),
        None,
        Box::new(Cursor::new(b"{}".to_vec())),
        &mut out,
    );
    assert_eq!(String::from_utf8(out).unwrap(), "{}\n");
}

#[test]
fn an_unreachable_app_never_fails_the_agent() {
    let environment = HookEnvironment {
        pane_id: 1,
        address: "127.0.0.1:1".into(),
        token: "a".repeat(64),
        decision_secs: 5,
        wait_enabled: true,
        debug: false,
        bridge: None,
    };
    let mut out = Vec::new();
    run(
        &args(&["claude", "PermissionRequest"]),
        Some(&environment),
        Box::new(Cursor::new(b"{}".to_vec())),
        &mut out,
    );
    assert_eq!(String::from_utf8(out).unwrap(), "{}\n");
}

#[test]
fn payload_reading_handles_every_input_shape() {
    let read = |bytes: &[u8]| read_payload(Box::new(Cursor::new(bytes.to_vec())));
    assert_eq!(read(br#"{"a":1}"#), json!({ "a": 1 }));
    assert_eq!(read(b"  {\"a\":1}\n\n"), json!({ "a": 1 }));
    assert_eq!(read(b""), Value::Null);
    assert_eq!(read(b"not json"), Value::Null);
    assert_eq!(read(b"{\"a\":"), Value::Null);

    let oversized = format!("{{\"a\":\"{}\"}}", "x".repeat(MAX_STDIN_BYTES));
    assert_eq!(read(oversized.as_bytes()), Value::Null);
}

#[test]
fn a_complete_object_does_not_wait_for_end_of_input() {
    struct Stalling(Cursor<Vec<u8>>);
    impl Read for Stalling {
        fn read(&mut self, buffer: &mut [u8]) -> std::io::Result<usize> {
            let read = self.0.read(buffer)?;
            if read == 0 {
                thread::sleep(Duration::from_secs(30));
            }
            Ok(read)
        }
    }
    let started = Instant::now();
    let value = read_payload(Box::new(Stalling(Cursor::new(br#"{"a":1}"#.to_vec()))));
    assert_eq!(value, json!({ "a": 1 }));
    assert!(started.elapsed() < Duration::from_secs(1));
}

#[test]
fn a_stalled_input_is_abandoned_at_the_deadline() {
    struct Never;
    impl Read for Never {
        fn read(&mut self, _: &mut [u8]) -> std::io::Result<usize> {
            thread::sleep(Duration::from_secs(30));
            Ok(0)
        }
    }
    let started = Instant::now();
    assert_eq!(read_payload(Box::new(Never)), Value::Null);
    assert!(started.elapsed() < STDIN_DEADLINE + Duration::from_secs(1));
}

fn environment_for(address: String) -> HookEnvironment {
    HookEnvironment {
        pane_id: 1,
        address,
        token: "a".repeat(64),
        decision_secs: 600,
        wait_enabled: true,
        debug: false,
        bridge: None,
    }
}

fn serve_once(script: impl FnOnce(TcpStream, ControlRequest) + Send + 'static) -> String {
    let listener = TcpListener::bind(("127.0.0.1", 0)).unwrap();
    let address = listener.local_addr().unwrap().to_string();
    thread::spawn(move || {
        let (stream, _) = listener.accept().unwrap();
        let mut line = String::new();
        BufReader::new(stream.try_clone().unwrap())
            .read_line(&mut line)
            .unwrap();
        script(stream, serde_json::from_str(&line).unwrap());
    });
    address
}

fn reply(stream: &mut TcpStream, request: &ControlRequest, result: Value) {
    let response = ControlResponse::success(request.id.clone(), result);
    let mut bytes = serde_json::to_vec(&response).unwrap();
    bytes.push(b'\n');
    stream.write_all(&bytes).unwrap();
}

fn run_permission(address: String) -> String {
    let mut out = Vec::new();
    run(
        &args(&["claude", "PermissionRequest"]),
        Some(&environment_for(address)),
        Box::new(Cursor::new(br#"{"tool_name":"Bash"}"#.to_vec())),
        &mut out,
    );
    String::from_utf8(out).unwrap()
}

#[test]
fn an_endpoint_that_never_answers_costs_the_first_response_wait_not_the_decision_wait() {
    let address = serve_once(|stream, _| {
        thread::sleep(Duration::from_secs(30));
        drop(stream);
    });
    let started = Instant::now();
    assert_eq!(run_permission(address), "{}\n");
    let elapsed = started.elapsed();
    assert!(elapsed >= FIRST_RESPONSE, "{elapsed:?}");
    assert!(
        elapsed < FIRST_RESPONSE + Duration::from_secs(2),
        "{elapsed:?}"
    );
}

#[test]
fn a_held_request_extends_the_wait_until_the_decision_arrives() {
    let address = serve_once(|mut stream, request| {
        reply(
            &mut stream,
            &request,
            json!({ "accepted": true, "held": true }),
        );
        thread::sleep(FIRST_RESPONSE + Duration::from_millis(500));
        reply(
            &mut stream,
            &request,
            json!({ "accepted": true, "decision": { "behavior": "allow" } }),
        );
    });
    let started = Instant::now();
    let output = run_permission(address);
    assert!(started.elapsed() >= FIRST_RESPONSE);
    let value: Value = serde_json::from_str(output.trim()).unwrap();
    assert_eq!(value["hookSpecificOutput"]["decision"]["behavior"], "allow");
}

#[test]
fn a_held_notice_is_ignored_when_no_decision_was_requested() {
    let address = serve_once(|mut stream, request| {
        reply(
            &mut stream,
            &request,
            json!({ "accepted": true, "held": true }),
        );
    });
    let started = Instant::now();
    let mut out = Vec::new();
    run(
        &args(&["claude", "Stop"]),
        Some(&environment_for(address)),
        Box::new(Cursor::new(b"{}".to_vec())),
        &mut out,
    );
    assert_eq!(String::from_utf8(out).unwrap(), "{}\n");
    assert!(started.elapsed() < Duration::from_secs(2));
}

#[test]
fn a_final_answer_without_a_hold_returns_at_once() {
    let address = serve_once(|mut stream, request| {
        reply(
            &mut stream,
            &request,
            json!({ "accepted": true, "decision": { "behavior": "deny", "message": "no" } }),
        );
    });
    let started = Instant::now();
    let output = run_permission(address);
    assert!(started.elapsed() < Duration::from_secs(2));
    let value: Value = serde_json::from_str(output.trim()).unwrap();
    assert_eq!(value["hookSpecificOutput"]["decision"]["message"], "no");
}

fn environment(address: String) -> HookEnvironment {
    HookEnvironment {
        pane_id: 4,
        address,
        token: "a".repeat(64),
        decision_secs: 5,
        wait_enabled: true,
        debug: false,
        bridge: None,
    }
}

fn input(bytes: impl Into<Vec<u8>>) -> Box<dyn Read + Send> {
    Box::new(Cursor::new(bytes.into()))
}

const NUMBERS: &str = r#"{"cwd":"/private/repo","cost":{"total_cost_usd":2},"session_id":"11111111-2222-4333-a444-555555555555","context_window":{"context_window_size":200000,"current_usage":{"input_tokens":1200}},"rate_limits":{"five_hour":{"used_percentage":7,"resets_at":1738425600}}}"#;

#[test]
fn the_status_line_sends_only_numbers_to_its_pane() {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let address = listener.local_addr().unwrap().to_string();
    let server = thread::spawn(move || {
        let (stream, _) = listener.accept().unwrap();
        let mut line = String::new();
        BufReader::new(stream.try_clone().unwrap())
            .read_line(&mut line)
            .unwrap();
        let request: ControlRequest = serde_json::from_str(&line).unwrap();
        let response = ControlResponse::success(request.id.clone(), json!({"accepted":true}));
        writeln!(&stream, "{}", serde_json::to_string(&response).unwrap()).unwrap();
        (line, request)
    });
    assert_eq!(
        status(Some(&environment(address)), input(NUMBERS)),
        Some(())
    );
    let (line, request) = server.join().unwrap();
    assert_eq!(request.method, METHOD_HOOK);
    assert_eq!(request.caller.pane_id, Some(4));
    assert_eq!(request.params["event"], "status");
    assert_eq!(request.params["payload"]["context_tokens"], 1200);
    assert!(!line.contains("private") && !line.contains("cost"));
}

#[test]
fn the_status_line_is_inert_without_terax_numbers_or_sane_input() {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    listener.set_nonblocking(true).unwrap();
    let env = environment(listener.local_addr().unwrap().to_string());
    assert_eq!(status(None, input(NUMBERS)), None);
    let huge = format!(
        r#"{{"padding":"{}",{}"#,
        "x".repeat(MAX_STATUS_BYTES),
        &NUMBERS[1..]
    );
    for bytes in ["", "not json", "{", "{}", r#"{"cwd":"/private"}"#, &huge] {
        assert_eq!(status(Some(&env), input(bytes)), None);
    }
    assert!(listener.accept().is_err(), "nothing was sent");
}

#[test]
fn a_dead_or_silent_app_holds_the_status_line_only_briefly() {
    // Accepts and never answers.
    let silent = TcpListener::bind("127.0.0.1:0").unwrap();
    for address in [
        "127.0.0.1:1".to_string(),
        silent.local_addr().unwrap().to_string(),
    ] {
        let started = Instant::now();
        assert_eq!(status(Some(&environment(address)), input(NUMBERS)), None);
        assert!(started.elapsed() < Duration::from_secs(3));
    }
    // Claude keeps stdin open and sends nothing.
    struct Silent;
    impl Read for Silent {
        fn read(&mut self, _: &mut [u8]) -> std::io::Result<usize> {
            thread::sleep(Duration::from_secs(30));
            Ok(0)
        }
    }
    let started = Instant::now();
    let env = environment("127.0.0.1:1".into());
    assert_eq!(status(Some(&env), Box::new(Silent)), None);
    assert!(started.elapsed() < Duration::from_secs(3));
}
