//! Phone access through the user's own server: `ssh -R` forwards a loopback
//! port on that server to the page server here, and the server's web proxy
//! publishes it at a fixed https address. The link carries the same one-time
//! pairing key as the quick tunnel's, in its fragment.

use std::io::{BufRead, BufReader};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::mpsc::{self, Receiver, RecvTimeoutError};
use std::sync::{Arc, Mutex};
use std::thread;
use std::time::{Duration, Instant};

use shared_child::SharedChild;

use super::{Reach, TunnelInfo, TunnelKind, TunnelState};
use crate::modules::lsp;

/// The forward is in place once ssh reports it (`forward_ready`). An ssh that does not say so but
/// is still up after its own `ConnectTimeout` and this margin has it too: `ExitOnForwardFailure`
/// ends it when the server refuses the forward.
const READY_FALLBACK: Duration = Duration::from_secs(15);
const READY_POLL: Duration = Duration::from_millis(100);
/// A session that lasted this long was a working one: the next failure retries from the shortest
/// pause. A shorter one keeps backing off, so a server that drops the session at once is not
/// asked again every few seconds.
const STABLE_AFTER: Duration = Duration::from_secs(60);
const MAX_HOST_LEN: usize = 253;
const MAX_URL_LEN: usize = 2048;
const STDERR_TAIL_CHARS: usize = 300;
const STDERR_DRAIN_TIMEOUT: Duration = Duration::from_secs(1);
const BACKOFF_BASE_SECS: u64 = 3;
const BACKOFF_MAX_SECS: u64 = 60;
/// How long the relay's public address is tried before the panel says it does not open.
const CHECK_FOR: Duration = Duration::from_secs(20);
const CHECK_RETRY: Duration = Duration::from_secs(2);
const DETAIL_CONNECTING: &str = "Connecting over SSH";

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct RelayConfig {
    pub host: String,
    pub ssh_port: Option<u16>,
    pub remote_port: u16,
    pub public_url: String,
}

/// An ssh destination: a `~/.ssh/config` alias, a host name or address, with
/// an optional `user@`. Nothing ssh could read as an option or a shell could
/// expand gets through.
fn valid_host(host: &str) -> bool {
    let charset = |part: &str| {
        !part.is_empty()
            && part
                .bytes()
                .all(|byte| byte.is_ascii_alphanumeric() || matches!(byte, b'.' | b'_' | b'-'))
    };
    if host.is_empty() || host.len() > MAX_HOST_LEN || host.starts_with('-') {
        return false;
    }
    match host.split_once('@') {
        Some((user, name)) => charset(user) && charset(name) && !name.starts_with('-'),
        None => charset(host),
    }
}

pub fn validate(
    host: &str,
    ssh_port: Option<u16>,
    remote_port: u16,
    public_url: &str,
) -> Result<RelayConfig, String> {
    if !valid_host(host) {
        return Err(
            "The SSH host must be an alias from ~/.ssh/config or user@host, without spaces or symbols."
                .into(),
        );
    }
    if ssh_port == Some(0) {
        return Err("The SSH port must be between 1 and 65535.".into());
    }
    if remote_port < 1024 {
        return Err("The remote port must be between 1024 and 65535.".into());
    }
    Ok(RelayConfig {
        host: host.to_string(),
        ssh_port,
        remote_port,
        public_url: normalize_public_url(public_url).ok_or(
            "The public address must be an https origin such as https://term.example.com.",
        )?,
    })
}

/// A bare https origin (host and optional port), or `None`.
pub fn normalize_public_url(url: &str) -> Option<String> {
    if url.len() > MAX_URL_LEN {
        return None;
    }
    let authority = url.strip_prefix("https://")?.trim_end_matches('/');
    let valid = !authority.is_empty()
        && !authority.starts_with(['.', '-', ':'])
        && authority
            .bytes()
            .all(|byte| byte.is_ascii_alphanumeric() || matches!(byte, b'.' | b'-' | b':'));
    valid.then(|| format!("https://{authority}"))
}

pub fn ssh_args(config: &RelayConfig, local_port: u16) -> Vec<String> {
    let mut args: Vec<String> = [
        "-N",
        "-T",
        // Verbose only to hear when the server accepted the forward; those lines stay out of the log tail.
        "-v",
        "-o",
        "BatchMode=yes",
        "-o",
        "ExitOnForwardFailure=yes",
        "-o",
        "ServerAliveInterval=15",
        "-o",
        "ServerAliveCountMax=3",
        "-o",
        "ConnectTimeout=10",
        "-o",
        "ControlMaster=no",
        "-o",
        "ControlPath=none",
    ]
    .into_iter()
    .map(String::from)
    .collect();
    if let Some(port) = config.ssh_port {
        args.extend(["-p".into(), port.to_string()]);
    }
    args.push("-R".into());
    args.push(format!(
        "127.0.0.1:{}:127.0.0.1:{local_port}",
        config.remote_port
    ));
    args.push(config.host.clone());
    args
}

pub fn find_ssh() -> Option<PathBuf> {
    let system = Path::new("/usr/bin/ssh");
    if cfg!(unix) && system.is_file() {
        return Some(system.to_path_buf());
    }
    lsp::env::resolve_binary("ssh")
}

fn command(ssh: &Path, config: &RelayConfig, local_port: u16) -> Command {
    let mut command = Command::new(ssh);
    command
        .args(ssh_args(config, local_port))
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::piped());
    command
}

/// The pause before restart `attempt` (from 0): 3 s doubling to a minute.
pub fn backoff(attempt: u32) -> Duration {
    let factor = 1_u64.checked_shl(attempt.min(16)).unwrap_or(u64::MAX);
    Duration::from_secs(
        BACKOFF_BASE_SECS
            .saturating_mul(factor)
            .min(BACKOFF_MAX_SECS),
    )
}

/// How a supervisor's backoff pause ended.
#[derive(Debug, PartialEq, Eq)]
pub enum Pause {
    Elapsed,
    /// The user asked to retry now (`mobile_retry_tunnel`).
    RetryNow,
    /// Phone access stopped or restarted: the sender was dropped.
    Stop,
}

/// Drops retry requests left over from an earlier pause. Called before the
/// failed state is published, which is when the panel can send a new one.
pub fn forget_retries(signal: &Receiver<()>) {
    while signal.try_recv().is_ok() {}
}

pub fn pause(signal: &Receiver<()>, delay: Duration) -> Pause {
    match signal.recv_timeout(delay) {
        Ok(()) => Pause::RetryNow,
        Err(RecvTimeoutError::Timeout) => Pause::Elapsed,
        Err(RecvTimeoutError::Disconnected) => Pause::Stop,
    }
}

/// ssh `-v` reports the server accepting this forward: "remote forward success for: listen
/// 127.0.0.1:18022, connect 127.0.0.1:50123".
pub fn forward_ready(line: &str, remote_port: u16) -> bool {
    line.contains("remote forward success for: listen")
        && line.contains(&format!(":{remote_port},"))
}

/// Lines ssh `-v` adds that say nothing about a failure: kept out of the tail the panel shows.
pub fn verbose_noise(line: &str) -> bool {
    let line = line.trim_start();
    [
        "debug",
        "OpenSSH_",
        "Authenticated to ",
        "Transferred: ",
        "Bytes per second",
    ]
    .iter()
    .any(|prefix| line.starts_with(prefix))
}

/// Keeps the last `STDERR_TAIL_CHARS` characters of a process's stderr.
pub fn push_tail(tail: &mut String, line: &str) {
    let line = line.trim();
    if line.is_empty() {
        return;
    }
    if !tail.is_empty() {
        tail.push('\n');
    }
    tail.push_str(line);
    let excess = tail.chars().count().saturating_sub(STDERR_TAIL_CHARS);
    if excess > 0 {
        let cut = tail
            .char_indices()
            .nth(excess)
            .map_or(tail.len(), |(index, _)| index);
        tail.drain(..cut);
    }
}

/// ssh's own words plus what to do about the failures a first setup meets.
pub fn explain(tail: &str, config: &RelayConfig) -> String {
    let host = &config.host;
    let port = config
        .ssh_port
        .map(|port| format!(" -p {port}"))
        .unwrap_or_default();
    let hint = if tail.contains("Host key verification failed") {
        format!("Terax does not accept new host keys on its own: run `ssh{port} {host}` once in a terminal and confirm the key.")
    } else if tail.contains("Permission denied") {
        "Terax signs in with keys only: add your public key to the server, or name an IdentityFile for this host in ~/.ssh/config (a key with a passphrase needs ssh-agent).".to_string()
    } else if tail.contains("remote port forwarding failed") {
        format!(
            "Port {0} on the server is taken or forwarding is off (AllowTcpForwarding). If Terax quit unexpectedly, its old ssh may still hold the port: run `pkill -f 'ssh .*-R 127.0.0.1:{0}:'` on this Mac.",
            config.remote_port
        )
    } else if tail.contains("Could not resolve hostname") {
        "Check the host name, or the Host alias in ~/.ssh/config.".to_string()
    } else {
        return tail.to_string();
    };
    format!("{tail}\n{hint}")
}

/// The note shown beside a relay link whose public address did not open the page.
pub fn unreachable_note(public_url: &str, remote_port: u16, reason: &str) -> String {
    format!(
        "SSH is connected, but {public_url} did not open the page ({reason}). Check that the server's web proxy forwards it to 127.0.0.1:{remote_port}."
    )
}

/// Supervises one ssh reverse tunnel: restarts it with backoff whenever it
/// exits, until phone access stops or is restarted.
pub struct RelayRun {
    pub reach: Reach,
    pub ssh: PathBuf,
    pub config: RelayConfig,
    /// Disconnected when phone access stops; a message ends only a backoff pause.
    pub stop: Receiver<()>,
}

impl RelayRun {
    pub fn run(self) {
        let mut attempt = 0_u32;
        loop {
            let Some(error) = self.connect(&mut attempt) else {
                return;
            };
            let delay = backoff(attempt);
            log::warn!("phone access: ssh relay ended: {error}");
            forget_retries(&self.stop);
            let failed = self.reach.update(|server| {
                server.tunnel_child = None;
                server.tunnel = TunnelInfo {
                    state: TunnelState::Failed,
                    kind: TunnelKind::Relay,
                    public_url: Some(self.config.public_url.clone()),
                    error: Some(error),
                    detail: Some(format!("Retrying in {} s", delay.as_secs())),
                };
            });
            if !failed {
                return;
            }
            if pause(&self.stop, delay) == Pause::Stop {
                return;
            }
            attempt = attempt.saturating_add(1);
            if !self.reach.update(|server| server.tunnel = self.starting()) {
                return;
            }
        }
    }

    pub fn starting(&self) -> TunnelInfo {
        TunnelInfo {
            state: TunnelState::Starting,
            kind: TunnelKind::Relay,
            public_url: Some(self.config.public_url.clone()),
            error: None,
            detail: Some(DETAIL_CONNECTING.into()),
        }
    }

    /// Runs one ssh session; `None` means phone access stopped and the loop must end.
    fn connect(&self, attempt: &mut u32) -> Option<String> {
        let mut command = command(&self.ssh, &self.config, self.reach.port);
        let child = match SharedChild::spawn(&mut command) {
            Ok(child) => Arc::new(child),
            Err(error) => return Some(format!("start ssh: {error}")),
        };
        let tail = Arc::new(Mutex::new(String::new()));
        let (drained, drained_rx) = mpsc::channel::<()>();
        let (forwarded, forwarded_rx) = mpsc::channel::<()>();
        if let Some(stderr) = child.take_stderr() {
            let tail = tail.clone();
            let remote_port = self.config.remote_port;
            let _ = thread::Builder::new()
                .name("terax-mobile-relay-log".into())
                .stack_size(64 * 1024)
                .spawn(move || {
                    let _drained = drained;
                    for line in BufReader::new(stderr).lines() {
                        let Ok(line) = line else { break };
                        if forward_ready(&line, remote_port) {
                            let _ = forwarded.send(());
                        }
                        if !verbose_noise(&line) {
                            push_tail(&mut tail.lock().expect("relay log poisoned"), &line);
                        }
                    }
                });
        }
        let stored = self
            .reach
            .update_quiet(|server| server.tunnel_child = Some(child.clone()));
        if !stored {
            let _ = child.kill();
            let _ = child.wait();
            return None;
        }
        let spawned = Instant::now();
        let early = loop {
            match child.wait_timeout(READY_POLL) {
                Ok(None) => {}
                Ok(Some(status)) => break Some(Ok(status)),
                Err(error) => break Some(Err(error)),
            }
            if forwarded_rx.try_recv().is_ok() || spawned.elapsed() >= READY_FALLBACK {
                break None;
            }
            if !self.reach.current() {
                let _ = child.kill();
                let _ = child.wait();
                return None;
            }
        };
        let status = match early {
            None => {
                let url = self.config.public_url.clone();
                let ready = self.reach.update(|server| {
                    server.tunnel = TunnelInfo {
                        state: TunnelState::Ready,
                        kind: TunnelKind::Relay,
                        public_url: Some(url),
                        error: None,
                        detail: None,
                    };
                    server.refresh_pairing(super::now_ms());
                });
                if !ready {
                    let _ = child.kill();
                    let _ = child.wait();
                    return None;
                }
                let ready_at = Instant::now();
                self.check_public_address();
                let status = child.wait();
                if ready_at.elapsed() >= STABLE_AFTER {
                    *attempt = 0;
                }
                status
            }
            Some(ended) => ended,
        };
        let _ = drained_rx.recv_timeout(STDERR_DRAIN_TIMEOUT);
        if !self.reach.current() {
            return None;
        }
        let tail = std::mem::take(&mut *tail.lock().expect("relay log poisoned"));
        Some(match (tail.is_empty(), status) {
            (false, _) => explain(&tail, &self.config),
            (true, Ok(status)) => format!("ssh exited ({status})"),
            (true, Err(error)) => format!("ssh wait failed: {error}"),
        })
    }

    /// The forward is up; whether the server's proxy publishes it is the
    /// user's setup, so a failure is a note beside the link, not a restart.
    fn check_public_address(&self) {
        let reach = self.reach.clone();
        let url = self.config.public_url.clone();
        let remote_port = self.config.remote_port;
        tauri::async_runtime::spawn(async move {
            let started = std::time::Instant::now();
            let mut reason = String::new();
            while started.elapsed() < CHECK_FOR {
                if !reach.current() {
                    return;
                }
                match super::tunnel::serves_page_unpinned(&url).await {
                    Ok(()) => return,
                    Err(error) => reason = error,
                }
                tokio::time::sleep(CHECK_RETRY).await;
            }
            log::warn!("phone access: relay address does not open the page: {reason}");
            reach.update(|server| {
                if server.tunnel.state == TunnelState::Ready
                    && server.tunnel.public_url.as_deref() == Some(url.as_str())
                {
                    server.tunnel.error = Some(unreachable_note(&url, remote_port, &reason));
                }
            });
        });
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn config() -> RelayConfig {
        validate("oracle", None, 18022, "https://term.svvs.dev/").expect("valid relay")
    }

    #[test]
    fn explains_the_failures_a_first_setup_meets() {
        let config = validate("oracle", Some(2222), 18022, "https://term.svvs.dev").unwrap();
        let unknown = explain("Host key verification failed.", &config);
        assert!(unknown.starts_with("Host key verification failed.\n"));
        assert!(unknown.contains("`ssh -p 2222 oracle`"));
        assert!(explain("user@x: Permission denied (publickey).", &config).contains("keys only"));
        assert!(explain(
            "Error: remote port forwarding failed for listen port 18022",
            &config
        )
        .contains("pkill -f 'ssh .*-R 127.0.0.1:18022:'"));
        assert!(
            explain("ssh: Could not resolve hostname oracle: nodename", &config)
                .contains("Host alias")
        );
        assert_eq!(explain("Connection reset", &config), "Connection reset");
        let plain = validate("oracle", None, 18022, "https://term.svvs.dev").unwrap();
        assert!(explain("Host key verification failed.", &plain).contains("`ssh oracle`"));
    }

    #[test]
    fn hears_the_server_accept_this_forward_and_keeps_verbose_lines_out_of_the_tail() {
        let line =
            "debug1: remote forward success for: listen 127.0.0.1:18022, connect 127.0.0.1:50123";
        assert!(forward_ready(line, 18022));
        assert!(!forward_ready(line, 18023));
        assert!(!forward_ready(
            "debug1: remote forward failure for: listen 127.0.0.1:18022, connect 127.0.0.1:50123",
            18022
        ));
        assert!(verbose_noise(line));
        assert!(verbose_noise("OpenSSH_9.8p1, LibreSSL 3.3.6"));
        assert!(verbose_noise(
            "Authenticated to oracle ([1.2.3.4]:22) using \"publickey\"."
        ));
        assert!(!verbose_noise("me@oracle: Permission denied (publickey)."));
        assert!(!verbose_noise(
            "Error: remote port forwarding failed for listen port 18022"
        ));
    }

    #[test]
    fn builds_the_exact_reverse_tunnel_command() {
        assert_eq!(
            ssh_args(&config(), 50123),
            [
                "-N",
                "-T",
                "-v",
                "-o",
                "BatchMode=yes",
                "-o",
                "ExitOnForwardFailure=yes",
                "-o",
                "ServerAliveInterval=15",
                "-o",
                "ServerAliveCountMax=3",
                "-o",
                "ConnectTimeout=10",
                "-o",
                "ControlMaster=no",
                "-o",
                "ControlPath=none",
                "-R",
                "127.0.0.1:18022:127.0.0.1:50123",
                "oracle",
            ]
        );
    }

    #[test]
    fn an_ssh_port_goes_before_the_forward_and_the_host_stays_last() {
        let config = validate("me@1.2.3.4", Some(2222), 18022, "https://x.dev").unwrap();
        let args = ssh_args(&config, 4000);
        let port = args.iter().position(|arg| arg == "-p").expect("-p");
        assert_eq!(args[port + 1], "2222");
        assert!(port < args.iter().position(|arg| arg == "-R").unwrap());
        assert_eq!(args.last().map(String::as_str), Some("me@1.2.3.4"));
        // After the value-less -N, -T and -v, every flag carries a value.
        assert_eq!(&args[..3], ["-N", "-T", "-v"]);
        let mut rest = args[3..args.len() - 1].iter();
        while let Some(flag) = rest.next() {
            assert!(matches!(flag.as_str(), "-o" | "-p" | "-R"), "{flag}");
            let value = rest.next().expect("every flag has its value");
            assert!(!value.starts_with('-'), "{value}");
        }
    }

    #[test]
    fn host_cannot_inject_options_or_shell_syntax() {
        for host in [
            "",
            "-oProxyCommand=x",
            "-",
            "a b",
            "a;b",
            "a$(b)",
            "a`b`",
            "a/b",
            "a\nb",
            "host:22",
            "@host",
            "user@",
            "user@-oProxyCommand=x",
            "a@b@c",
            "a=b",
            "a'b",
            "a\"b",
            "a|b",
            "ü.example",
            &"a".repeat(254),
        ] {
            assert!(
                validate(host, None, 18022, "https://x.dev").is_err(),
                "{host:?}"
            );
        }
        for host in [
            "oracle",
            "ubuntu@1.2.3.4",
            "my_host.example-1.com",
            "deploy-user@box",
        ] {
            assert!(
                validate(host, None, 18022, "https://x.dev").is_ok(),
                "{host:?}"
            );
        }
        assert!(validate(&"a".repeat(253), None, 18022, "https://x.dev").is_ok());
    }

    #[test]
    fn ports_are_checked() {
        assert!(validate("oracle", None, 0, "https://x.dev").is_err());
        assert!(validate("oracle", None, 1023, "https://x.dev").is_err());
        assert!(validate("oracle", None, 1024, "https://x.dev").is_ok());
        assert!(validate("oracle", None, 65535, "https://x.dev").is_ok());
        assert!(validate("oracle", Some(0), 18022, "https://x.dev").is_err());
        assert!(validate("oracle", Some(22), 18022, "https://x.dev").is_ok());
        assert!(validate("oracle", Some(65535), 18022, "https://x.dev").is_ok());
    }

    #[test]
    fn public_url_is_a_bare_https_origin() {
        assert_eq!(config().public_url, "https://term.svvs.dev");
        assert_eq!(
            validate("oracle", None, 18022, "https://term.svvs.dev:8443///")
                .expect("port")
                .public_url,
            "https://term.svvs.dev:8443"
        );
        for url in [
            "http://term.svvs.dev",
            "https://",
            "https:///",
            "term.svvs.dev",
            "https://term.svvs.dev/path",
            "https://term.svvs.dev?x=1",
            "https://term.svvs.dev#k=1",
            "https://term svvs.dev",
            "https://term.svvs.dev\"",
            "https://term.svvs.dev'",
            "https://user@term.svvs.dev",
            " https://term.svvs.dev",
        ] {
            assert!(validate("oracle", None, 18022, url).is_err(), "{url:?}");
        }
    }

    #[test]
    fn a_retry_ends_only_the_pause_and_stale_ones_are_forgotten() {
        let (sender, signal) = mpsc::channel::<()>();
        assert_eq!(pause(&signal, Duration::from_millis(5)), Pause::Elapsed);
        sender.send(()).unwrap();
        assert_eq!(pause(&signal, Duration::from_secs(60)), Pause::RetryNow);
        sender.send(()).unwrap();
        sender.send(()).unwrap();
        forget_retries(&signal);
        assert_eq!(pause(&signal, Duration::from_millis(5)), Pause::Elapsed);
        drop(sender);
        assert_eq!(pause(&signal, Duration::from_secs(60)), Pause::Stop);
    }

    #[test]
    fn backoff_doubles_from_three_seconds_and_caps_at_a_minute() {
        let secs: Vec<u64> = (0..8).map(|attempt| backoff(attempt).as_secs()).collect();
        assert_eq!(secs, [3, 6, 12, 24, 48, 60, 60, 60]);
        assert_eq!(backoff(u32::MAX).as_secs(), 60);
    }

    #[test]
    fn stderr_tail_keeps_the_last_characters() {
        let mut tail = String::new();
        push_tail(&mut tail, "  ");
        assert!(tail.is_empty());
        push_tail(&mut tail, "first");
        push_tail(&mut tail, "second");
        assert_eq!(tail, "first\nsecond");
        push_tail(&mut tail, &"\u{e9}".repeat(400));
        assert_eq!(tail.chars().count(), 300);
        assert!(tail.chars().all(|c| c == '\u{e9}'));
    }

    #[test]
    fn an_unreachable_relay_note_names_the_forward_to_check() {
        let note = unreachable_note("https://x.dev", 18022, "tunnel answered HTTP 502");
        assert!(note.contains("https://x.dev"));
        assert!(note.contains("127.0.0.1:18022"));
        assert!(note.contains("HTTP 502"));
    }
}
