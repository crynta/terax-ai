//! Live checks against real cloudflared and ssh. Ignored by default, they need
//! the network (and for the relay an ssh server): `cargo test --locked live_ -- --ignored`.
//! Relay: `TERAX_LIVE_SSH_HOST`, `TERAX_LIVE_SSH_PORT` and optionally
//! `TERAX_LIVE_KNOWN_HOSTS` (a known_hosts file holding that server's key).

use std::io::{BufRead, BufReader, Read, Write};
use std::net::{TcpListener, TcpStream};
use std::process::Stdio;
use std::sync::mpsc;
use std::thread;
use std::time::{Duration, Instant};

use super::relay::{self, RelayConfig};
use super::tunnel::{self, Attempt, LogEvent, Reachability, Step};

const BODY: &str = "{\"name\":\"Terax live check\"}";

/// A page server stand-in: answers every request with the manifest body.
fn serve() -> u16 {
    let listener = TcpListener::bind("127.0.0.1:0").expect("bind");
    let port = listener.local_addr().expect("addr").port();
    thread::spawn(move || {
        for stream in listener.incoming().flatten() {
            thread::spawn(move || answer(stream));
        }
    });
    port
}

fn answer(mut stream: TcpStream) {
    let _ = stream.set_read_timeout(Some(Duration::from_secs(5)));
    let mut buf = [0_u8; 4096];
    let _ = stream.read(&mut buf);
    let reply = format!(
        "HTTP/1.1 200 OK\r\nContent-Type: application/manifest+json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{BODY}",
        BODY.len()
    );
    let _ = stream.write_all(reply.as_bytes());
}

fn get(port: u16) -> Result<String, String> {
    let mut stream = TcpStream::connect(("127.0.0.1", port)).map_err(|error| error.to_string())?;
    stream
        .set_read_timeout(Some(Duration::from_secs(5)))
        .map_err(|error| error.to_string())?;
    stream
        .write_all(b"GET /manifest.webmanifest HTTP/1.1\r\nHost: x\r\nConnection: close\r\n\r\n")
        .map_err(|error| error.to_string())?;
    let mut reply = String::new();
    stream
        .read_to_string(&mut reply)
        .map_err(|error| error.to_string())?;
    Ok(reply)
}

#[test]
#[ignore = "live: starts a real cloudflared quick tunnel"]
fn live_quick_tunnel_becomes_reachable_through_the_real_checks() {
    let binary = tunnel::find_cloudflared().expect("cloudflared installed");
    let port = serve();
    let mut child = tunnel::command(&binary, port, false)
        .spawn()
        .expect("spawn cloudflared");
    let stderr = child.stderr.take().expect("stderr");
    let (tx, rx) = mpsc::channel::<String>();
    thread::spawn(move || {
        for line in BufReader::new(stderr).lines().map_while(Result::ok) {
            if tx.send(line).is_err() {
                return;
            }
        }
    });
    let runtime = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .expect("runtime");
    let mut attempt = Attempt::new(false);
    let deadline = Instant::now() + Duration::from_secs(150);
    let outcome = loop {
        let Ok(line) = rx.recv_timeout(deadline.saturating_duration_since(Instant::now())) else {
            break Err(format!("timed out, step state {attempt:?}"));
        };
        let mut done = None;
        for event in tunnel::classify(&line) {
            let quic = matches!(event, LogEvent::QuicFailure);
            match attempt.on_event(event) {
                Step::Probe(url) => {
                    eprintln!("probing {url}");
                    let started = Instant::now();
                    let reach = runtime.block_on(tunnel::wait_reachable(&url, || true));
                    eprintln!("reachability {reach:?} after {:?}", started.elapsed());
                    let result = match reach {
                        Reachability::Reachable => Ok(()),
                        other => Err(format!("{other:?}")),
                    };
                    done = Some(match attempt.on_probe(result) {
                        Step::Ready => Ok(url),
                        other => Err(format!("after probe: {other:?}")),
                    });
                }
                Step::SwitchToHttp2 if quic => {
                    eprintln!("QUIC failed here; supervisor would retry over HTTP/2")
                }
                Step::Fail(error) => done = Some(Err(error)),
                _ => {}
            }
        }
        if let Some(done) = done {
            break done;
        }
    };
    let _ = child.kill();
    let _ = child.wait();
    let url = outcome.expect("tunnel ready");
    assert!(url.starts_with("https://") && url.ends_with(".trycloudflare.com"));
}

fn relay_from_env(remote_port: u16) -> Option<(RelayConfig, Option<String>)> {
    let host = std::env::var("TERAX_LIVE_SSH_HOST").ok()?;
    let ssh_port = std::env::var("TERAX_LIVE_SSH_PORT")
        .ok()
        .and_then(|port| port.parse().ok());
    let config = relay::validate(&host, ssh_port, remote_port, "https://relay.example.com")
        .expect("valid relay settings");
    Some((config, std::env::var("TERAX_LIVE_KNOWN_HOSTS").ok()))
}

fn ssh_command(
    config: &RelayConfig,
    local: u16,
    known_hosts: Option<&str>,
) -> std::process::Command {
    let mut args = relay::ssh_args(config, local);
    if let Some(file) = known_hosts {
        // Only the test points ssh at its own known_hosts, so the user's file is not touched.
        args.splice(
            0..0,
            ["-o".to_string(), format!("UserKnownHostsFile={file}")],
        );
    }
    let mut command = std::process::Command::new(relay::find_ssh().expect("ssh"));
    command
        .args(args)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::piped());
    command
}

#[test]
#[ignore = "live: needs TERAX_LIVE_SSH_HOST and a reachable ssh server"]
fn live_relay_forwards_the_page_server_through_ssh() {
    let remote_port = 18_000 + (std::process::id() % 1000) as u16;
    let Some((config, known_hosts)) = relay_from_env(remote_port) else {
        panic!("set TERAX_LIVE_SSH_HOST");
    };
    let local = serve();
    let mut child = ssh_command(&config, local, known_hosts.as_deref())
        .spawn()
        .expect("spawn ssh");
    let stderr = child.stderr.take().expect("stderr");
    let (forwarded, ready) = mpsc::channel();
    let log = thread::spawn(move || {
        let mut log = String::new();
        for line in BufReader::new(stderr).lines().map_while(Result::ok) {
            if relay::forward_ready(&line, remote_port) {
                let _ = forwarded.send(());
            }
            log.push_str(&line);
            log.push('\n');
        }
        log
    });
    let up = ready.recv_timeout(Duration::from_secs(15)).is_ok();
    let reply = if up {
        get(remote_port)
    } else {
        Err("ssh did not report the forward".into())
    };
    let _ = child.kill();
    let _ = child.wait();
    let stderr = log.join().unwrap_or_default();
    let reply = reply.unwrap_or_else(|error| panic!("{error}; ssh said: {stderr}"));
    assert!(reply.starts_with("HTTP/1.1 200"), "{reply}");
    assert!(reply.ends_with(BODY), "{reply}");
}

#[test]
#[ignore = "live: needs TERAX_LIVE_SSH_HOST and a reachable ssh server"]
fn live_relay_to_an_unknown_host_key_fails_fast_with_a_readable_reason() {
    let Some((config, _)) = relay_from_env(18_999) else {
        panic!("set TERAX_LIVE_SSH_HOST");
    };
    let started = Instant::now();
    let output = ssh_command(&config, serve(), Some("/dev/null"))
        .output()
        .expect("run ssh");
    assert!(!output.status.success());
    assert!(started.elapsed() < Duration::from_secs(15));
    let mut tail = String::new();
    for line in String::from_utf8_lossy(&output.stderr).lines() {
        relay::push_tail(&mut tail, line);
    }
    let shown = relay::explain(&tail, &config);
    eprintln!("panel would show: {shown}");
    assert!(shown.contains("Host key verification failed"), "{shown}");
    assert!(
        shown.contains("in a terminal and confirm the key"),
        "{shown}"
    );
}
