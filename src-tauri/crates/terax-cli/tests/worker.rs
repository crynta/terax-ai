#![cfg(unix)]
use serde_json::{json, Value};
use std::io::{BufRead, BufReader, Read, Write};
use std::net::TcpListener;
use std::process::{Command, Stdio};
use terax_control_protocol::{ControlRequest, ControlResponse};

#[test]
fn worker_follows_endpoint_after_restart_and_never_uses_pane_credentials() {
    let dir = tempfile::tempdir().unwrap();
    let worker = dir.path().join("ag_000000000001");
    std::fs::create_dir(&worker).unwrap();
    let launch = worker.join("worker.json");
    let endpoint = dir.path().join("endpoint.json");
    let token = "a".repeat(64);
    std::fs::write(
        &launch,
        json!({"agent":"ag_000000000001","token":token,"marker":"initial","prompt":"secret task"})
            .to_string(),
    )
    .unwrap();
    let pane = TcpListener::bind("127.0.0.1:0").unwrap();
    pane.set_nonblocking(true).unwrap();
    let receipt = worker.join("receipt.json");
    let submit = |prompt: &str| {
        let mut child = Command::new(env!("CARGO_BIN_EXE_terax-cli"))
            .args(["hook", "claude", "UserPromptSubmit"])
            .env("TERAX_WORKER_FILE", &launch)
            .env("TERAX_CONTROL_ADDR", pane.local_addr().unwrap().to_string())
            .env("TERAX_CONTROL_TOKEN", "b".repeat(64))
            .env("TERAX_PANE_ID", "1")
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .spawn()
            .unwrap();
        writeln!(
            child.stdin.take().unwrap(),
            "{}",
            json!({"prompt":prompt, "session_id":"01234567-034e-7d33-a2e1-2f67e48f5bea"})
        )
        .unwrap();
        let out = child.wait_with_output().unwrap();
        assert!(out.status.success());
        serde_json::from_slice::<Value>(&out.stdout).unwrap()
    };
    for (prompt, accepted, id) in [
        ("initial", true, None),
        ("initial", true, Some("deadbeef")),
        ("initial", true, Some("01234567")),
        ("other", true, None),
        ("initial", false, Some("01234567")),
    ] {
        std::fs::write(&receipt, json!({"id":id}).to_string()).unwrap();
        let withheld = prompt == "initial" && id != Some("01234567");
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        std::fs::write(
            &endpoint,
            json!({"address":listener.local_addr().unwrap().to_string(),"pid":std::process::id()})
                .to_string(),
        )
        .unwrap();
        std::thread::scope(|s| {
            let client = s.spawn(|| submit(prompt));
            let (mut socket, _) = listener.accept().unwrap();
            let mut line = String::new();
            BufReader::new(&socket).read_line(&mut line).unwrap();
            let r: ControlRequest = serde_json::from_str(&line).unwrap();
            assert_eq!(r.method, "worker_hook");
            assert_eq!(
                r.params["event"],
                if withheld {
                    "LaunchWithheld"
                } else {
                    "UserPromptSubmit"
                }
            );
            assert_eq!(r.token, token);
            assert!(!line.contains("secret task"));
            writeln!(
                socket,
                "{}",
                serde_json::to_string(&if accepted {
                    ControlResponse::success(r.id, json!({}))
                } else {
                    ControlResponse::failure(r.id, "caller_unknown", "unverified")
                })
                .unwrap()
            )
            .unwrap();
            let output = client.join().unwrap();
            if !accepted || withheld {
                assert_eq!(output["decision"], "block");
                assert!(!output.to_string().contains("secret task"));
            } else if prompt == "initial" {
                assert_eq!(
                    output["hookSpecificOutput"]["additionalContext"],
                    "secret task"
                );
            } else {
                assert_eq!(output, json!({}));
            }
        });
    }
    std::fs::remove_file(endpoint).unwrap();
    let refused = submit("initial");
    assert_eq!(refused["decision"], "block");
    assert!(!refused.to_string().contains("secret task"));
    assert!(pane.accept().is_err());
}

#[test]
fn offline_initial_prompt_is_withheld_but_final_events_survive_missing_endpoint() {
    use std::os::unix::fs::PermissionsExt;
    let tmp = tempfile::tempdir().unwrap();
    let dir = tmp.path().join("ag_000000000001");
    std::fs::create_dir(&dir).unwrap();
    let file = dir.join("worker.json");
    std::fs::write(&file,json!({"agent":"ag_000000000001","marker":"go","prompt":"real task","token":"a".repeat(64)}).to_string()).unwrap();
    let run = |event: &str| {
        let mut child = Command::new(env!("CARGO_BIN_EXE_terax-cli"))
            .args(["hook", "claude", event])
            .env("TERAX_WORKER_FILE", &file)
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .spawn()
            .unwrap();
        writeln!(
            child.stdin.take().unwrap(),
            "{}",
            if event == "StopFailure" {
                json!({"session_id":"s","error_details":"Requested model unavailable"})
            } else {
                json!({"session_id":"s","prompt":"go","last_assistant_message":"done"})
            }
        )
        .unwrap();
        serde_json::from_slice::<Value>(&child.wait_with_output().unwrap().stdout).unwrap()
    };
    for event in ["Stop", "StopFailure", "SessionEnd"] {
        assert_eq!(run(event), json!({}));
    }
    let events: Vec<_> = std::fs::read_dir(&dir)
        .unwrap()
        .flatten()
        .filter(|e| e.path() != file)
        .collect();
    assert_eq!(events.len(), 3);
    for f in events {
        assert_eq!(f.metadata().unwrap().permissions().mode() & 0o777, 0o600);
        let body = std::fs::read_to_string(f.path()).unwrap();
        assert!(!body.contains(&"a".repeat(64)));
        let event: Value = serde_json::from_str(&body).unwrap();
        assert!(event["id"].is_string());
        if event["params"]["event"] == "StopFailure" {
            assert_eq!(
                event["params"]["payload"]["last_assistant_message"],
                "Requested model unavailable"
            );
        }
    }
    let refused = run("UserPromptSubmit");
    assert_eq!(refused["decision"], "block");
    assert!(!refused.to_string().contains("real task"));
}

#[test]
fn installed_worker_hook_never_contacts_inherited_pane() {
    let pane = TcpListener::bind("127.0.0.1:0").unwrap();
    pane.set_nonblocking(true).unwrap();
    let output = Command::new(env!("CARGO_BIN_EXE_terax-cli"))
        .args(["hook", "claude", "PermissionRequest"])
        .env_remove("TERAX_WORKER_FILE")
        .env("TERAX_MANAGED_WORKER", "1")
        .env("TERAX_CONTROL_ADDR", pane.local_addr().unwrap().to_string())
        .env("TERAX_CONTROL_TOKEN", "b".repeat(64))
        .env("TERAX_PANE_ID", "1")
        .stdin(Stdio::null())
        .output()
        .unwrap();
    assert!(output.status.success());
    assert!(pane.accept().is_err());
}
#[test]
fn refused_final_is_not_saved() {
    let tmp = tempfile::tempdir().unwrap();
    let dir = tmp.path().join("ag_000000000001");
    std::fs::create_dir(&dir).unwrap();
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let file = dir.join("worker.json");
    std::fs::write(
        &file,
        json!({"agent":"ag_000000000001","token":"a".repeat(64)}).to_string(),
    )
    .unwrap();
    std::fs::write(
        tmp.path().join("endpoint.json"),
        json!({"address":listener.local_addr().unwrap().to_string(),"pid":std::process::id()})
            .to_string(),
    )
    .unwrap();
    let mut child = Command::new(env!("CARGO_BIN_EXE_terax-cli"))
        .args(["hook", "claude", "Stop"])
        .env("TERAX_WORKER_FILE", &file)
        .stdin(Stdio::null())
        .spawn()
        .unwrap();
    let (mut socket, _) = listener.accept().unwrap();
    let mut line = String::new();
    BufReader::new(&socket).read_line(&mut line).unwrap();
    let r: ControlRequest = serde_json::from_str(&line).unwrap();
    writeln!(
        socket,
        "{}",
        serde_json::to_string(&ControlResponse::failure(r.id, "refused", "no")).unwrap()
    )
    .unwrap();
    child.wait().unwrap();
    assert_eq!(std::fs::read_dir(dir).unwrap().count(), 1);
}
#[test]
fn mcp_is_quiet_and_refuses_unbound_calls() {
    let mut child = Command::new(env!("CARGO_BIN_EXE_terax-cli"))
        .arg("mcp")
        .env_clear()
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .spawn()
        .unwrap();
    let mut stdin = child.stdin.take().unwrap();
    for (i, method) in ["initialize", "tools/list", "tools/call"]
        .iter()
        .enumerate()
    {
        writeln!(stdin,"{}",json!({"jsonrpc":"2.0","id":i,"method":method,"params":{"name":"agent_list","arguments":{},"protocolVersion":"2025-06-18"}})).unwrap();
    }
    drop(stdin);
    let out = child.wait_with_output().unwrap();
    let responses: Vec<Value> = String::from_utf8(out.stdout)
        .unwrap()
        .lines()
        .map(|s| serde_json::from_str(s).unwrap())
        .collect();
    assert_eq!(responses.len(), 3);
    assert_eq!(responses[1]["result"]["tools"].as_array().unwrap().len(), 0);
    assert_eq!(responses[2]["result"]["isError"], true);
    let message = responses[2]["result"]["content"][0]["text"]
        .as_str()
        .unwrap();
    assert!(!message.contains("caller_unknown"));
    assert!(message.contains("Settings → Agents") && message.contains("before retrying"));
}

#[test]
fn daemon_uses_only_the_private_descriptor_beside_this_launcher() {
    use std::os::unix::fs::PermissionsExt;
    let dir = tempfile::tempdir().unwrap();
    let exe = dir.path().join("terax");
    let source = env!("CARGO_BIN_EXE_terax-cli");
    if std::fs::hard_link(source, &exe).is_err() {
        std::fs::copy(source, &exe).unwrap();
    }
    let file = dir.path().join("mcp.json");
    let socket = TcpListener::bind("127.0.0.1:0").unwrap();
    socket.set_nonblocking(true).unwrap();
    let address = socket.local_addr().unwrap().to_string();
    std::fs::write(&file,json!({"protocol":terax_control_protocol::PROTOCOL_VERSION,"address":address,"pid":std::process::id(),"token":"a".repeat(64),"app_version":"1"}).to_string()).unwrap();
    for (mode, result, ack) in [
        (
            0o600,
            json!({"text":"OK","error":false,"receipt":true}),
            true,
        ),
        (0o600, json!({"text":"OK","error":false}), false),
        (
            0o600,
            json!({"text":"failed","error":true,"receipt":true}),
            false,
        ),
        (0o644, Value::Null, false),
    ] {
        std::fs::set_permissions(&file, std::fs::Permissions::from_mode(mode)).unwrap();
        let mut child = Command::new(&exe)
            .arg("mcp")
            .env_clear()
            .env("TERAX_PANE_ID", "55")
            .env("TERAX_CONTROL_TOKEN", "b".repeat(64))
            .env("TERAX_CONTROL_ADDR", &address)
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .spawn()
            .unwrap();
        writeln!(child.stdin.take().unwrap(),"{}",json!({"jsonrpc":"2.0","id":1,"method":"tools/call","params":{"name":"agent_list","arguments":{},"_meta":{"threadId":"id"}}})).unwrap();
        let deadline = std::time::Instant::now() + std::time::Duration::from_secs(5);
        while child.try_wait().unwrap().is_none() {
            if let Ok((mut stream, _)) = socket.accept() {
                assert_eq!(mode, 0o600);
                stream.set_nonblocking(false).unwrap();
                stream
                    .set_read_timeout(Some(std::time::Duration::from_secs(3)))
                    .unwrap();
                let mut line = String::new();
                BufReader::new(&stream).read_line(&mut line).unwrap();
                let req: ControlRequest = serde_json::from_str(&line).unwrap();
                assert_eq!(req.caller.pane_id, None);
                assert_eq!(req.token, "a".repeat(64));
                let out = ControlResponse::success(req.id, result.clone());
                writeln!(stream, "{}", serde_json::to_string(&out).unwrap()).unwrap();
                let mut byte = [0];
                if ack {
                    stream.read_exact(&mut byte).unwrap();
                    assert_eq!(byte, *b"1");
                    stream.write_all(b"1").unwrap();
                }
                assert_eq!(stream.read(&mut byte).unwrap(), 0);
            }
            assert!(std::time::Instant::now() < deadline);
            std::thread::sleep(std::time::Duration::from_millis(10));
        }
        let response: Value =
            serde_json::from_slice(&child.wait_with_output().unwrap().stdout).unwrap();
        if mode == 0o600 {
            assert_eq!(
                response,
                json!({
                    "jsonrpc":"2.0","id":1,
                    "result":{"isError":result["error"],"content":[{"type":"text","text":result["text"]}]}
                })
            );
        } else {
            assert_eq!(response["result"]["isError"], true);
        }
    }
}

#[test]
fn configured_child_rediscovers_the_app_after_restart() {
    use std::fs;
    use std::os::unix::fs::PermissionsExt;
    let dir = tempfile::tempdir().unwrap();
    let exe = dir.path().join("terax");
    fs::copy(env!("CARGO_BIN_EXE_terax-cli"), &exe).unwrap();
    let mut child = Command::new(&exe)
        .args(["mcp", "codex"])
        .env_clear()
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .unwrap();
    let mut input = child.stdin.take().unwrap();
    let mut output = BufReader::new(child.stdout.take().unwrap());
    let mut list = || {
        writeln!(
            input,
            "{}",
            json!({"jsonrpc":"2.0","id":1,"method":"tools/list"})
        )
        .unwrap();
        let mut line = String::new();
        output.read_line(&mut line).unwrap();
        serde_json::from_str::<Value>(&line).unwrap()["result"]["tools"]
            .as_array()
            .unwrap()
            .len()
    };
    assert_eq!(list(), 0);
    for (pid, key) in [(std::process::id(), "a"), (child.id(), "b")] {
        let file = dir.path().join(format!("{pid}.json"));
        let socket = TcpListener::bind("127.0.0.1:0").unwrap();
        let descriptor = terax_control_protocol::ControlDescriptor {
            pid,
            protocol: terax_control_protocol::PROTOCOL_VERSION,
            token: key.repeat(64),
            address: socket.local_addr().unwrap().to_string(),
            app_version: "1".into(),
        };
        fs::write(&file, serde_json::to_vec(&descriptor).unwrap()).unwrap();
        fs::set_permissions(&file, fs::Permissions::from_mode(0o644)).unwrap();
        assert_eq!(list(), 0);
        fs::set_permissions(&file, fs::Permissions::from_mode(0o600)).unwrap();
        socket.set_nonblocking(true).unwrap();
        std::thread::scope(|scope| {
            let task = scope.spawn(&mut list);
            while !task.is_finished() {
                if let Ok((mut stream, _)) = socket.accept() {
                    stream.set_nonblocking(false).unwrap();
                    let mut line = String::new();
                    BufReader::new(&stream).read_line(&mut line).unwrap();
                    let req: ControlRequest = serde_json::from_str(&line).unwrap();
                    assert!(req.token == descriptor.token);
                    let out = ControlResponse::success(req.id, json!({}));
                    writeln!(stream, "{}", serde_json::to_string(&out).unwrap()).unwrap();
                }
                std::thread::sleep(std::time::Duration::from_millis(5));
            }
            assert_eq!(task.join().unwrap(), 7);
        });
        fs::remove_file(file).unwrap();
        assert_eq!(list(), 0);
    }
    drop(input);
    let out = child.wait_with_output().unwrap();
    assert!(out.status.success() && out.stderr.is_empty());
}
