//! Supervises cloudflared for one phone access start: publishes the link once
//! an edge connection is registered and the address is confirmed to serve the
//! page (`tunnel::wait_reachable`), falls back from QUIC to HTTP/2, follows
//! edge reconnects, and starts a new tunnel with backoff when one fails.

use std::io::{BufRead, BufReader};
use std::sync::atomic::Ordering;
use std::sync::mpsc::{self, Receiver, RecvTimeoutError};
use std::sync::Arc;
use std::thread;
use std::time::Instant;

use shared_child::SharedChild;

use super::tunnel::{self, Attempt, LogEvent, Reachability, Step};
use super::{now_ms, relay, Reach, TunnelInfo, TunnelKind, TunnelState};

pub const DETAIL_CONNECTING: &str = "Connecting to Cloudflare";
const DETAIL_HTTP2: &str = "Trying another connection";
const DETAIL_CHECKING: &str = "Waiting for the address to go live";
const DETAIL_RECONNECTING: &str = "Reconnecting to Cloudflare";

enum End {
    Gone,
    Http2,
    Failed(String),
}

pub fn starting(detail: &str) -> TunnelInfo {
    TunnelInfo {
        state: TunnelState::Starting,
        kind: TunnelKind::Quick,
        detail: Some(detail.into()),
        ..TunnelInfo::default()
    }
}

/// The note beside a link whose address could not be checked at all.
pub fn unconfirmed_note(reason: &str) -> String {
    format!("Terax could not confirm this address works yet ({reason}). If the phone cannot open it, turn phone access off and on for a new one.")
}

fn failed(error: String, retry_in: std::time::Duration) -> TunnelInfo {
    TunnelInfo {
        state: TunnelState::Failed,
        kind: TunnelKind::Quick,
        error: Some(error),
        detail: Some(format!("Retrying in {} s", retry_in.as_secs())),
        ..TunnelInfo::default()
    }
}

pub struct QuickRun {
    pub reach: Reach,
    /// Disconnected when phone access stops; a message ends only a backoff pause.
    pub stop: Receiver<()>,
}

impl QuickRun {
    pub fn run(self) {
        let Some(binary) = tunnel::find_cloudflared() else {
            self.reach.update(|server| {
                server.tunnel = TunnelInfo {
                    state: TunnelState::Missing,
                    kind: TunnelKind::Quick,
                    ..TunnelInfo::default()
                };
            });
            return;
        };
        let http2 = &self.reach.state.0.quick_http2;
        let mut attempt = 0_u32;
        loop {
            match self.session(&binary, http2.load(Ordering::Acquire), &mut attempt) {
                End::Gone => return,
                End::Http2 => {
                    log::info!("phone access: QUIC to Cloudflare failed, using HTTP/2");
                    http2.store(true, Ordering::Release);
                    if !self
                        .reach
                        .update(|server| server.tunnel = starting(DETAIL_HTTP2))
                    {
                        return;
                    }
                }
                End::Failed(error) => {
                    let delay = relay::backoff(attempt);
                    log::warn!("phone access: cloudflared failed: {error}");
                    relay::forget_retries(&self.stop);
                    if !self
                        .reach
                        .update(|server| server.tunnel = failed(error, delay))
                    {
                        return;
                    }
                    if relay::pause(&self.stop, delay) == relay::Pause::Stop {
                        return;
                    }
                    attempt = attempt.saturating_add(1);
                    if !self
                        .reach
                        .update(|server| server.tunnel = starting(DETAIL_CONNECTING))
                    {
                        return;
                    }
                }
            }
        }
    }

    fn session(&self, binary: &std::path::Path, http2: bool, attempt: &mut u32) -> End {
        let mut command = tunnel::command(binary, self.reach.port, http2);
        let child = match SharedChild::spawn(&mut command) {
            Ok(child) => Arc::new(child),
            Err(error) => return End::Failed(format!("start cloudflared: {error}")),
        };
        let (events_tx, events) = mpsc::channel::<LogEvent>();
        if let Some(stderr) = child.take_stderr() {
            let spawned = thread::Builder::new()
                .name("terax-mobile-tunnel-log".into())
                .stack_size(64 * 1024)
                .spawn(move || {
                    for line in BufReader::new(stderr).lines() {
                        let Ok(line) = line else { break };
                        for event in tunnel::classify(&line) {
                            if events_tx.send(event).is_err() {
                                return;
                            }
                        }
                    }
                });
            if let Err(error) = spawned {
                let _ = child.kill();
                let _ = child.wait();
                return End::Failed(format!("read cloudflared output: {error}"));
            }
        }
        let stored = self
            .reach
            .update_quiet(|server| server.tunnel_child = Some(child.clone()));
        let end = if stored {
            self.watch(&child, &events, http2, attempt)
        } else {
            End::Gone
        };
        let _ = child.kill();
        let _ = child.wait();
        self.reach.update_quiet(|server| {
            if server
                .tunnel_child
                .as_ref()
                .is_some_and(|current| Arc::ptr_eq(current, &child))
            {
                server.tunnel_child = None;
            }
        });
        end
    }

    fn watch(
        &self,
        child: &Arc<SharedChild>,
        events: &Receiver<LogEvent>,
        http2: bool,
        attempt: &mut u32,
    ) -> End {
        let mut run = Attempt::new(http2);
        let mut deadline = Some(Instant::now() + tunnel::CONNECT_TIMEOUT);
        let mut note: Option<String> = None;
        loop {
            let received = match deadline {
                Some(at) => events.recv_timeout(at.saturating_duration_since(Instant::now())),
                None => events.recv().map_err(|_| RecvTimeoutError::Disconnected),
            };
            let mut step = match received {
                Ok(event) => run.on_event(event),
                Err(RecvTimeoutError::Timeout) => {
                    deadline = None;
                    run.on_timeout()
                }
                Err(RecvTimeoutError::Disconnected) => {
                    return if self.reach.current() {
                        End::Failed(run.on_exit())
                    } else {
                        End::Gone
                    };
                }
            };
            if let Step::Probe(url) = &step {
                let checking = self.reach.update(|server| {
                    server.tunnel.detail = Some(DETAIL_CHECKING.into());
                });
                if !checking {
                    return End::Gone;
                }
                let alive = {
                    let (reach, child) = (self.reach.clone(), child.clone());
                    move || reach.current() && matches!(child.try_wait(), Ok(None))
                };
                step = match probe(url.clone(), alive) {
                    Reachability::Reachable => run.on_probe(Ok(())),
                    Reachability::Unconfirmed(reason) => {
                        log::warn!(
                            "phone access: could not confirm the tunnel address works: {reason}"
                        );
                        note = Some(unconfirmed_note(&reason));
                        run.on_probe(Ok(()))
                    }
                    Reachability::Unreachable(reason) => run.on_probe(Err(reason)),
                    Reachability::Cancelled if self.reach.current() => Step::Fail(run.on_exit()),
                    Reachability::Cancelled => return End::Gone,
                };
            }
            match step {
                Step::Wait | Step::Probe(_) => {}
                Step::Ready => {
                    let Some(url) = run.url().map(str::to_string) else {
                        continue;
                    };
                    let error = note.clone();
                    let ready = self.reach.update(|server| {
                        server.tunnel = TunnelInfo {
                            state: TunnelState::Ready,
                            kind: TunnelKind::Quick,
                            public_url: Some(url),
                            error,
                            detail: None,
                        };
                        server.refresh_pairing(now_ms());
                    });
                    if !ready {
                        return End::Gone;
                    }
                    *attempt = 0;
                    deadline = None;
                }
                Step::Reconnecting => {
                    let updated = self.reach.update(|server| {
                        server.tunnel.state = TunnelState::Starting;
                        server.tunnel.detail = Some(DETAIL_RECONNECTING.into());
                    });
                    if !updated {
                        return End::Gone;
                    }
                    deadline = Some(Instant::now() + tunnel::RECONNECT_GRACE);
                }
                Step::SwitchToHttp2 => return End::Http2,
                Step::Fail(error) => return End::Failed(error),
            }
        }
    }
}

/// Runs the check as a task on the async runtime (its future stays off this
/// thread's small stack) and waits for its outcome.
fn probe(url: String, alive: impl Fn() -> bool + Send + 'static) -> Reachability {
    let (sender, outcome) = mpsc::sync_channel(1);
    tauri::async_runtime::spawn(async move {
        let _ = sender.send(tunnel::wait_reachable(&url, alive).await);
    });
    outcome.recv().unwrap_or(Reachability::Cancelled)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_failed_tunnel_says_when_it_retries() {
        let info = failed("boom".into(), relay::backoff(1));
        assert!(info.state == TunnelState::Failed);
        assert_eq!(info.detail.as_deref(), Some("Retrying in 6 s"));
        assert_eq!(info.kind, TunnelKind::Quick);
        let json = serde_json::to_value(starting(DETAIL_CONNECTING)).unwrap();
        assert_eq!(
            json,
            serde_json::json!({
                "state": "starting",
                "kind": "quick",
                "publicUrl": null,
                "error": null,
                "detail": "Connecting to Cloudflare",
            })
        );
        assert!(unconfirmed_note("x").contains("turn phone access off and on"));
    }
}
