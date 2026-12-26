//! Claude's own service keeps a session going after Terax has closed. The
//! commands that session was started with must reach the next Terax.
#![cfg(unix)]
use serde_json::{json, Value};
use std::io::{BufRead, BufReader, Write};
use std::net::{TcpListener, TcpStream};
use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use terax_control_protocol::{ControlRequest, ControlResponse};

const STATUS: &str =
    r#"[ -x "$TERAX_CLI" ] && "$TERAX_CLI" hook claude status >/dev/null 2>&1; true"#;
const HOOK: &str =
    r#"[ -n "$TERAX_CLI" ] && "$TERAX_CLI" hook claude PermissionRequest || printf '{}'"#;

struct Bridge(tempfile::TempDir);
impl Bridge {
    fn new() -> Self {
        let dir = tempfile::tempdir().unwrap();
        std::fs::copy(env!("CARGO_BIN_EXE_terax-cli"), dir.path().join("terax")).unwrap();
        Self(dir)
    }
    fn cli(&self) -> PathBuf {
        self.0.path().join("terax")
    }
    fn publish(&self, listener: &TcpListener, token: &str, mode: u32) {
        let pid = std::process::id();
        let path = self.0.path().join(format!("{pid}.json"));
        let address = listener.local_addr().unwrap().to_string();
        let text =
            json!({"protocol":1,"address":address,"token":token,"pid":pid,"app_version":"next"});
        std::fs::write(&path, text.to_string()).unwrap();
        std::fs::set_permissions(&path, std::fs::Permissions::from_mode(mode)).unwrap();
    }
}

fn gone() -> String {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    listener.local_addr().unwrap().to_string()
}

/// What Claude runs, with the environment of the Terax that has closed.
fn claude_runs(command: &str, cli: &Path, address: &str, input: &Value) -> Child {
    let mut child = Command::new("/bin/sh")
        .args(["-c", command])
        .env_clear()
        .env("TERAX_CLI", cli)
        .env("TERAX_CONTROL_ADDR", address)
        .env("TERAX_CONTROL_TOKEN", "a".repeat(64))
        .env("TERAX_PANE_ID", "7")
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .unwrap();
    writeln!(child.stdin.take().unwrap(), "{input}").unwrap();
    child
}

fn receive(listener: &TcpListener) -> (TcpStream, ControlRequest) {
    let (stream, _) = listener.accept().unwrap();
    let mut line = String::new();
    BufReader::new(&stream).read_line(&mut line).unwrap();
    (stream, serde_json::from_str(&line).unwrap())
}

fn answer(mut stream: &TcpStream, response: &ControlResponse) {
    writeln!(stream, "{}", serde_json::to_string(response).unwrap()).unwrap();
}

#[test]
fn a_session_that_outlived_its_terax_reports_to_the_next_one_without_naming_a_pane() {
    let bridge = Bridge::new();
    let next = TcpListener::bind("127.0.0.1:0").unwrap();
    bridge.publish(&next, &"b".repeat(64), 0o600);

    let limits =
        json!({"session_id":"s","rate_limits":{"five_hour":{"used_percentage":12,"resets_at":1}}});
    let child = claude_runs(STATUS, &bridge.cli(), &gone(), &limits);
    let (stream, request) = receive(&next);
    assert_eq!(request.token, "b".repeat(64));
    assert_eq!(request.caller.pane_id, None);
    assert_eq!(
        request.params["payload"]["five_hour"]["used_percentage"],
        12.0
    );
    answer(
        &stream,
        &ControlResponse::success(request.id, json!({"accepted":true})),
    );
    let out = child.wait_with_output().unwrap();
    assert!(out.status.success() && out.stdout.is_empty() && out.stderr.is_empty());

    let ask = json!({"session_id":"s","tool_name":"Bash","tool_input":{"command":"ls"}});
    let child = claude_runs(HOOK, &bridge.cli(), &gone(), &ask);
    let (stream, request) = receive(&next);
    assert_eq!(request.caller.pane_id, None);
    assert_eq!(request.params["event"], "PermissionRequest");
    let held = ControlResponse::success(request.id.clone(), json!({"accepted":true,"held":true}));
    answer(&stream, &held);
    let allow = json!({"accepted":true,"decision":{"behavior":"allow"}});
    answer(&stream, &ControlResponse::success(request.id, allow));
    let out = child.wait_with_output().unwrap();
    assert!(String::from_utf8_lossy(&out.stdout).contains("\"allow\""));
}

#[test]
fn a_pane_that_closed_moves_the_hook_to_the_verified_way_of_the_same_terax() {
    let bridge = Bridge::new();
    let terax = TcpListener::bind("127.0.0.1:0").unwrap();
    bridge.publish(&terax, &"b".repeat(64), 0o600);
    let address = terax.local_addr().unwrap().to_string();
    let child = claude_runs(HOOK, &bridge.cli(), &address, &json!({"session_id":"s"}));
    let (stream, first) = receive(&terax);
    assert_eq!(
        (first.caller.pane_id, &*first.token),
        (Some(7), &*"a".repeat(64))
    );
    let refused = ControlResponse::failure(first.id.clone(), "unauthorized", "expired");
    answer(&stream, &refused);
    let (stream, second) = receive(&terax);
    assert_eq!(
        (second.caller.pane_id, &*second.token),
        (None, &*"b".repeat(64))
    );
    assert_ne!(first.id, second.id);
    answer(
        &stream,
        &ControlResponse::success(second.id, json!({"accepted":false})),
    );
    let out = child.wait_with_output().unwrap();
    assert_eq!(String::from_utf8_lossy(&out.stdout).trim(), "{}");
}

#[test]
fn nothing_is_sent_to_a_readable_address_file_or_to_another_build() {
    let next = TcpListener::bind("127.0.0.1:0").unwrap();
    next.set_nonblocking(true).unwrap();
    let (own, other) = (Bridge::new(), Bridge::new());
    own.publish(&next, &"b".repeat(64), 0o644);
    other.publish(&next, &"b".repeat(64), 0o600);
    let child = claude_runs(HOOK, &own.cli(), &gone(), &json!({"session_id":"s"}));
    let out = child.wait_with_output().unwrap();
    assert_eq!(String::from_utf8_lossy(&out.stdout).trim(), "{}");
    assert!(next.accept().is_err());
}
