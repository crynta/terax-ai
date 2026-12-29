//! The real binary: Claude shows what a status line prints and blanks the line
//! when it fails, so every path is silent and succeeds.
#![cfg(unix)]
use std::io::{BufRead, BufReader, Write};
use std::net::TcpListener;
use std::process::{Command, Stdio};
use terax_control_protocol::{ControlRequest, ControlResponse};

const INPUT: &str = r#"{"context_window":{"context_window_size":200000},"cwd":"/private"}"#;

#[test]
fn the_status_line_is_silent_everywhere_and_managed_workers_send_nothing() {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    listener.set_nonblocking(true).unwrap();
    let address = listener.local_addr().unwrap().to_string();
    for marker in [
        None,
        Some("TERAX_WORKER_FILE"),
        Some("TERAX_MANAGED_WORKER"),
    ] {
        let mut command = Command::new(env!("CARGO_BIN_EXE_terax-cli"));
        command
            .args(["hook", "claude", "status"])
            .env_clear()
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped());
        // Without a marker this is a shell outside Terax.
        if let Some(marker) = marker {
            command
                .env(marker, "/nowhere/worker.json")
                .env("TERAX_CONTROL_ADDR", &address)
                .env("TERAX_CONTROL_TOKEN", "a".repeat(64))
                .env("TERAX_PANE_ID", "7")
                .env("TERAX_HOOK_DEBUG", "1");
        }
        let mut child = command.spawn().unwrap();
        let _ = child.stdin.take().unwrap().write_all(INPUT.as_bytes());
        let out = child.wait_with_output().unwrap();
        assert!(out.status.success(), "{marker:?}");
        assert!(out.stdout.is_empty() && out.stderr.is_empty(), "{marker:?}");
        assert!(listener.accept().is_err(), "{marker:?} connected");
    }
}

#[test]
fn inside_a_terax_pane_the_status_line_reports_and_prints_nothing() {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let mut child = Command::new(env!("CARGO_BIN_EXE_terax-cli"))
        .args(["hook", "claude", "status"])
        .env_clear()
        .env(
            "TERAX_CONTROL_ADDR",
            listener.local_addr().unwrap().to_string(),
        )
        .env("TERAX_CONTROL_TOKEN", "a".repeat(64))
        .env("TERAX_PANE_ID", "7")
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .unwrap();
    child
        .stdin
        .take()
        .unwrap()
        .write_all(INPUT.as_bytes())
        .unwrap();
    let (stream, _) = listener.accept().unwrap();
    let mut line = String::new();
    BufReader::new(&stream).read_line(&mut line).unwrap();
    let request: ControlRequest = serde_json::from_str(&line).unwrap();
    assert_eq!(request.params["payload"]["context_window"], 200_000);
    assert!(!line.contains("private"));
    let response = ControlResponse::success(request.id.clone(), serde_json::json!({}));
    writeln!(&stream, "{}", serde_json::to_string(&response).unwrap()).unwrap();
    let out = child.wait_with_output().unwrap();
    assert!(out.status.success() && out.stdout.is_empty() && out.stderr.is_empty());
}
