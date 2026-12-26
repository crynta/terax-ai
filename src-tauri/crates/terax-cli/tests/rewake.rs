#![cfg(unix)]
use serde_json::json;
use std::io::{BufRead, BufReader, Write};
use std::net::TcpListener;
use std::process::{Command, Stdio};
use terax_control_protocol::{ControlRequest, ControlResponse};

#[test]
fn held_claude_wait_exits_two_only_for_a_wake() {
    for wake in [None, Some("[Terax msg_1] worker done")] {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let mut child = Command::new(env!("CARGO_BIN_EXE_terax-cli"))
            .args(["hook", "claude", "wait"])
            .env_remove("TERAX_WORKER_FILE")
            .env_remove("TERAX_MANAGED_WORKER")
            .env(
                "TERAX_CONTROL_ADDR",
                listener.local_addr().unwrap().to_string(),
            )
            .env("TERAX_CONTROL_TOKEN", "a".repeat(64))
            .env("TERAX_PANE_ID", "7")
            .stdin(Stdio::piped())
            .stderr(Stdio::piped())
            .stdout(Stdio::piped())
            .spawn()
            .unwrap();
        writeln!(child.stdin.take().unwrap(), "{}", json!({"hook_event_name":"Stop","session_id":"fixture","last_assistant_message":"private"})).unwrap();
        let (mut stream, _) = listener.accept().unwrap();
        let mut line = String::new();
        BufReader::new(&stream).read_line(&mut line).unwrap();
        let request: ControlRequest = serde_json::from_str(&line).unwrap();
        assert_eq!(request.params["tool"], "claude_wait");
        assert!(!line.contains("private"));
        let reply = |stream: &mut std::net::TcpStream, value| {
            let response = ControlResponse::success(request.id.clone(), value);
            writeln!(stream, "{}", serde_json::to_string(&response).unwrap()).unwrap();
        };
        reply(&mut stream, json!({"held":true}));
        std::thread::sleep(std::time::Duration::from_millis(100));
        assert!(child.try_wait().unwrap().is_none());
        #[cfg(target_os = "macos")]
        {
            let mut info = std::mem::MaybeUninit::<libc::proc_taskinfo>::uninit();
            let size = std::mem::size_of_val(&info) as i32;
            // Only inspect the fixture's own held CLI process.
            unsafe {
                assert_eq!(
                    libc::proc_pidinfo(
                        child.id() as i32,
                        libc::PROC_PIDTASKINFO,
                        0,
                        info.as_mut_ptr().cast(),
                        size
                    ),
                    size
                );
                let info = info.assume_init();
                eprintln!(
                    "held waiter: {} bytes RSS, {} threads",
                    info.pti_resident_size, info.pti_threadnum
                );
            }
        }
        reply(&mut stream, json!({"wake":wake}));
        let output = child.wait_with_output().unwrap();
        assert!(output.stdout.is_empty());
        assert_eq!(
            output.status.code(),
            Some(if wake.is_some() { 2 } else { 0 })
        );
        assert_eq!(
            output.stderr,
            wake.map(|s| format!("{s}\n"))
                .unwrap_or_default()
                .as_bytes()
        );
    }
}

#[test]
fn wait_outside_terax_is_silent() {
    let output = Command::new(env!("CARGO_BIN_EXE_terax-cli"))
        .args(["hook", "claude", "wait"])
        .env_remove("TERAX_PANE_ID")
        .output()
        .unwrap();
    assert!(output.status.success() && output.stdout.is_empty() && output.stderr.is_empty());
}
