use super::*;
use std::io::Cursor;

fn args(values: &[&str]) -> Vec<OsString> {
    values.iter().map(OsString::from).collect()
}

#[test]
fn parses_transport_commands() {
    let config = parse_args(args(&["ping", "--json"])).expect("parse ping");
    assert!(config.json);
    assert_eq!(
        config.action,
        Action::Request {
            method: METHOD_PING,
            params: json!({}),
        }
    );
}

#[test]
fn rejects_unknown_options() {
    let error = parse_args(args(&["ping", "--wat"])).expect_err("reject option");
    assert_eq!(error.exit, EXIT_USAGE);
}

#[test]
fn json_flag_parsing_respects_the_option_separator() {
    let mut values = args(&["open", "--json", "--", "--json"]);
    assert!(extract_json_flag(&mut values));
    assert_eq!(values, args(&["open", "--", "--json"]));
}

#[test]
fn rejects_zero_line_before_reading_path() {
    let error =
        parse_args(args(&["open", "--line", "0", "missing.rs"])).expect_err("reject zero line");
    assert_eq!(error.code, "usage");
}

#[test]
fn parses_file_shorthand_with_line_and_focus_policy() {
    let file = tempfile::NamedTempFile::new().expect("temp file");
    let config = parse_args(vec![
        file.path().as_os_str().to_owned(),
        "--line".into(),
        "7".into(),
        "--no-focus".into(),
    ])
    .expect("parse open shorthand");
    let Action::Request { method, params } = config.action else {
        panic!("expected request action");
    };
    assert_eq!(method, METHOD_OPEN);
    assert_eq!(params["line"], 7);
    assert_eq!(params["focus"], false);
    assert_eq!(
        params["path"],
        std::fs::canonicalize(file.path())
            .expect("canonical temp path")
            .to_string_lossy()
            .as_ref()
    );
}

#[test]
fn help_is_the_default() {
    assert_eq!(
        parse_args(Vec::new()).expect("parse default").action,
        Action::Help
    );
}

#[test]
fn request_ids_are_safe_ascii() {
    let id = request_id();
    assert!(id.bytes().all(|byte| byte.is_ascii_digit() || byte == b'-'));
}

#[test]
fn endpoint_validation_rejects_non_loopback_addresses() {
    assert!(parse_loopback_address("127.0.0.1:4312").is_ok());
    assert!(parse_loopback_address("[::1]:4312").is_ok());
    let error = parse_loopback_address("192.0.2.1:4312").expect_err("reject remote endpoint");
    assert_eq!(error.code, "invalid_endpoint");
}

#[test]
fn endpoint_validation_requires_a_full_random_token() {
    let descriptor = ControlDescriptor {
        protocol: PROTOCOL_VERSION,
        address: "127.0.0.1:4312".into(),
        token: "short".into(),
        pid: 1,
        app_version: "test".into(),
    };
    let Err(error) = validate_endpoint(descriptor, false) else {
        panic!("accepted invalid token");
    };
    assert_eq!(error.code, "invalid_endpoint");
}

#[test]
fn endpoint_validation_rejects_a_stale_descriptor_process() {
    let descriptor = ControlDescriptor {
        protocol: PROTOCOL_VERSION,
        address: "127.0.0.1:4312".into(),
        token: "a".repeat(64),
        pid: u32::MAX,
        app_version: "test".into(),
    };
    let Err(error) = validate_endpoint(descriptor, true) else {
        panic!("accepted stale process");
    };
    assert_eq!(error.code, "invalid_endpoint");
    assert!(process_is_alive(std::process::id()));
}

#[test]
fn endpoint_validation_rejects_a_protocol_mismatch() {
    let descriptor = ControlDescriptor {
        protocol: PROTOCOL_VERSION + 1,
        address: "127.0.0.1:4312".into(),
        token: "a".repeat(64),
        pid: 1,
        app_version: "test".into(),
    };
    let Err(error) = validate_endpoint(descriptor, false) else {
        panic!("accepted foreign protocol");
    };
    assert_eq!(error.code, "unsupported_protocol");
}

#[test]
fn loopback_parsing_rejects_hostnames_and_remote_hosts() {
    let error = parse_loopback_address("localhost:4312").expect_err("reject hostname");
    assert_eq!(error.code, "invalid_endpoint");
    let error = parse_loopback_address("127.0.0.1").expect_err("reject missing port");
    assert_eq!(error.code, "invalid_endpoint");
}

#[test]
fn protocol_framing_round_trips_one_bounded_json_message() {
    let request = ControlRequest {
        protocol: PROTOCOL_VERSION,
        id: "transport-test".into(),
        token: "test-token".into(),
        method: METHOD_PING.into(),
        params: json!({}),
        caller: CallerContext::default(),
    };
    let response = ControlResponse::success(request.id.clone(), json!({ "pong": true }));
    let mut bytes = serde_json::to_vec(&response).expect("encode response");
    bytes.push(b'\n');
    let response = read_response(&mut Cursor::new(bytes), &request).expect("read response");
    assert_eq!(response.result, Some(json!({ "pong": true })));
}

#[test]
fn protocol_framing_rejects_oversized_responses() {
    let request = ControlRequest {
        protocol: PROTOCOL_VERSION,
        id: "size-test".into(),
        token: "test-token".into(),
        method: METHOD_PING.into(),
        params: json!({}),
        caller: CallerContext::default(),
    };
    let bytes = vec![b'x'; MAX_MESSAGE_BYTES + 1];
    let error = read_response(&mut Cursor::new(bytes), &request).expect_err("reject response");
    assert_eq!(error.code, "message_too_large");
}

#[test]
fn protocol_framing_accepts_server_errors_without_a_parsed_request_id() {
    let request = ControlRequest {
        protocol: PROTOCOL_VERSION,
        id: "busy-test".into(),
        token: "test-token".into(),
        method: METHOD_PING.into(),
        params: json!({}),
        caller: CallerContext::default(),
    };
    let response = ControlResponse::failure(SERVER_RESPONSE_ID, "server_busy", "busy");
    let mut bytes = serde_json::to_vec(&response).expect("encode response");
    bytes.push(b'\n');
    let response = read_response(&mut Cursor::new(bytes), &request).expect("read response");
    assert!(!response.ok);
}
