use super::*;
use serde_json::json;

fn fixture(home: &Path, pid: u32) {
    let session = "11111111-2222-4333-a444-555555555555";
    #[cfg(target_os = "macos")]
    let out = std::process::Command::new("/bin/ps")
        .env("LC_ALL", "C")
        .env("TZ", "UTC")
        .args(["-p", &pid.to_string(), "-o", "lstart="])
        .output()
        .unwrap();
    #[cfg(target_os = "macos")]
    let start = String::from_utf8_lossy(&out.stdout).trim().to_owned();
    #[cfg(target_os = "linux")]
    let start = process(pid).unwrap().start.to_string();
    std::fs::create_dir_all(home.join("sessions")).unwrap();
    std::fs::create_dir_all(home.join("jobs/11111111")).unwrap();
    std::fs::write(
        home.join(format!("sessions/{pid}.json")),
        json!({
            "pid":pid,"procStart":start,"sessionId":session,
            "jobId":"11111111","kind":"bg","cwd":home,"name":"Synthetic"
        })
        .to_string(),
    )
    .unwrap();
    std::fs::write(
        home.join("jobs/11111111/state.json"),
        json!({"sessionId":session,"state":"running"}).to_string(),
    )
    .unwrap();
}
#[test]
fn background_identity_requires_real_ancestor_binary_registry_start_and_job() {
    let home = tempfile::tempdir().unwrap();
    let peer = std::process::id();
    let own = process(peer).unwrap();
    let parent = own.parent;
    fixture(home.path(), parent);
    let binary = executable(parent).unwrap().canonicalize().unwrap();
    let resolve = || resolve_process(peer, own.start, home.path(), &binary);
    let (id, _) = resolve().unwrap().unwrap();
    assert_eq!(id.pid, parent);
    assert!(resolve_process(peer, own.start + 1, home.path(), &binary).is_err());
    assert!(resolve_process(peer, own.start, home.path(), Path::new("/wrong-claude")).is_err());
    let registry = home.path().join(format!("sessions/{parent}.json"));
    let original = std::fs::read_to_string(&registry).unwrap();
    for (field, value) in [
        ("pid", json!(peer)),
        ("procStart", json!("stale")),
        ("jobId", json!("../../..")),
        ("sessionId", json!("successor")),
    ] {
        let mut record: serde_json::Value = serde_json::from_str(&original).unwrap();
        record[field] = value;
        std::fs::write(&registry, record.to_string()).unwrap();
        assert!(resolve().is_err(), "{field}");
    }
    std::fs::write(&registry, original).unwrap();
    std::fs::write(
        home.path().join("jobs/11111111/state.json"),
        json!({"sessionId":"another-session","state":"running"}).to_string(),
    )
    .unwrap();
    assert!(resolve().is_err());
}
#[test]
fn background_registry_cannot_select_a_sibling_or_the_peer_itself() {
    let home = tempfile::tempdir().unwrap();
    let peer = std::process::id();
    fixture(home.path(), peer);
    let native = process(peer).unwrap();
    assert!(
        resolve_process(peer, native.start, home.path(), &executable(peer).unwrap())
            .unwrap()
            .is_none()
    );
    let mut child = std::process::Command::new("/bin/sleep")
        .arg("30")
        .spawn()
        .unwrap();
    fixture(home.path(), child.id());
    assert!(resolve_process(
        peer,
        native.start,
        home.path(),
        &executable(child.id()).unwrap()
    )
    .unwrap()
    .is_none());
    child.kill().unwrap();
    child.wait().unwrap();
}
#[tokio::test]
async fn background_exit_watch_expires_on_native_exit_without_a_timer() {
    let mut child = std::process::Command::new("/bin/sleep")
        .arg("30")
        .spawn()
        .unwrap();
    let id = Identity {
        pid: child.id(),
        start: process(child.id()).unwrap().start,
        session: "s".into(),
        job: "j".into(),
        cwd: "/p".into(),
    };
    let fd = watch(&id).unwrap();
    // SAFETY: AsyncFd owns the descriptor.
    let watch = unsafe {
        tokio::io::unix::AsyncFd::register_with_interest(fd, tokio::io::Interest::READABLE)
    }
    .unwrap();
    child.kill().unwrap();
    child.wait().unwrap();
    let _ready = tokio::time::timeout(std::time::Duration::from_secs(2), watch.readable())
        .await
        .unwrap()
        .unwrap();
    assert!(!id.live());
}

#[test]
fn background_unix_peer_cannot_name_another_process() {
    use std::io::{BufRead, BufReader, Write};
    use std::os::unix::net::UnixListener;
    use terax_control_protocol::channel::{unix::Socket, Channel};
    let home = tempfile::tempdir().unwrap();
    let path = home.path().join("control.sock");
    let listener = UnixListener::bind(&path).unwrap();
    fixture(home.path(), std::process::id());
    let mut child = std::process::Command::new("python3").args(["-c", r#"
import json, os, socket, sys
s = socket.socket(socket.AF_UNIX)
s.connect(sys.argv[1])
s.sendall((json.dumps({'protocol': 1, 'id': str(os.getpid()) + '-fixture', 'token': 'fixture', 'method': 'agent_mcp', 'caller': {}, 'params': {'process': os.getppid()}}) + '\n').encode())
s.recv(1)
"#]).arg(&path).spawn().unwrap();
    let (stream, _) = listener.accept().unwrap();
    let mut stream = Socket::accept(stream).unwrap();
    let mut line = String::new();
    BufReader::new(&mut stream).read_line(&mut line).unwrap();
    let mut request: ControlRequest = serde_json::from_str(&line).unwrap();
    let peer = stream.verify(&request).unwrap().unwrap();
    assert_eq!(peer.pid(), child.id());
    let (id, _) = resolve(
        peer,
        home.path(),
        &executable(std::process::id())
            .unwrap()
            .canonicalize()
            .unwrap(),
    )
    .unwrap()
    .unwrap();
    assert_eq!(id.pid, std::process::id());
    request.id = format!("{}-forged", std::process::id());
    assert!(stream.verify(&request).is_err());
    stream.write_all(b"x").unwrap();
    assert!(child.wait().unwrap().success());
}

#[test]
fn background_registry_start_uses_kernel_generation_not_a_pid() {
    #[cfg(target_os = "macos")]
    {
        let native = 1_577_836_800_123_456;
        assert!(registry_start("Wed Jan  1 00:00:00 2020", native));
        assert!(!registry_start("Wed Jan  1 00:00:01 2020", native));
        assert!(!registry_start("", native));
    }
    #[cfg(target_os = "linux")]
    {
        assert!(registry_start("123456", 123456));
        assert!(!registry_start("123455", 123456));
    }
}
