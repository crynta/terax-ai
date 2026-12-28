use super::fixture;
use super::launch::Origin;
use crate::modules::pty::{
    agent_detect::AgentLink,
    hub::{Command, Endpoint, Reply},
    session::{self, Host, Session},
    wire::{decode_frames, Ack, Frame, StreamRequest},
    PaneTarget, PresentationClass, PtyState,
};
use portable_pty::PtySize;
use std::sync::{mpsc, Arc};
use std::time::{Duration, Instant};

const OWNER: &str = "test-window";
const PANE: u32 = 7;
const TIMEOUT: Duration = Duration::from_secs(15);

struct Response(mpsc::Sender<(u16, Vec<u8>)>);

impl Reply for Response {
    fn send(self: Box<Self>, status: u16, body: Vec<u8>) {
        let _ = self.0.send((status, body));
    }
}

#[derive(Default)]
struct Output {
    received: u64,
    bytes: Vec<u8>,
}

impl Output {
    fn offset(&self) -> u64 {
        self.received
    }

    fn push(&mut self, offset: u64, payload: &[u8], marker: &[u8]) -> bool {
        assert_eq!(offset, self.offset());
        self.received += payload.len() as u64;
        if marker.is_empty() {
            return false;
        }
        self.bytes.extend_from_slice(payload);
        let found = memchr::memmem::find(&self.bytes, marker).is_some();
        let keep = if found { 0 } else { marker.len() - 1 };
        self.bytes.drain(..self.bytes.len().saturating_sub(keep));
        found
    }
}

struct Terminal {
    state: Arc<PtyState>,
    origin: Origin,
    owner: &'static str,
    deadline: Instant,
    output: Output,
    code: Option<i32>,
    reaped: mpsc::Receiver<()>,
    _dir: tempfile::TempDir,
}

impl Terminal {
    fn open(scenario: &str) -> Self {
        Self::start(Arc::new(PtyState::default()), OWNER, scenario, false).unwrap()
    }

    fn start(
        state: Arc<PtyState>,
        owner: &'static str,
        scenario: &str,
        cancel_during_open: bool,
    ) -> Result<Self, String> {
        let (tx, rx) = mpsc::channel();
        state.hub.submit(Command::OpenStream {
            label: owner.into(),
            reply: Box::new(move |token| tx.send(token).unwrap()),
        });
        let token = rx.recv_timeout(TIMEOUT).unwrap().unwrap();
        Self::start_on_stream(state, owner, scenario, cancel_during_open, token)
    }

    fn start_on_stream(
        state: Arc<PtyState>,
        owner: &'static str,
        scenario: &str,
        cancel_during_open: bool,
        token: u64,
    ) -> Result<Self, String> {
        let dir = tempfile::Builder::new()
            .prefix("test shell é ")
            .tempdir()
            .unwrap();
        let launch = fixture::command(dir.path(), scenario);
        let id = state
            .next_id
            .fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        let (command, origin) = launch.bind(id, token);
        state
            .begin_open(id, owner.into(), Some(PANE), || true)
            .unwrap();
        let registrar = state.clone();
        let reaper = Arc::downgrade(&state);
        let (done, reaped) = mpsc::channel();
        let result = session::spawn_with(
            Host {
                id,
                owner: owner.into(),
                hub: state.hub.clone(),
                class: PresentationClass::Focused,
                signal: Arc::new(|_| {}),
                title: Box::new(|_| {}),
                notify: Arc::new(|_| {}),
                pane_id: Some(PANE),
                link: AgentLink::new(),
                close_agent: None,
                commit_open: Some(Box::new(move |s| {
                    if cancel_during_open {
                        registrar.close_owned_pane(owner, PANE);
                    }
                    registrar.finish_open(id, s, || {})
                })),
                reap: Box::new(move || {
                    if let Some(s) = reaper.upgrade().and_then(|state| state.take(id)) {
                        session::drop_session(s);
                    }
                    let _ = done.send(());
                }),
                colors: None,
                #[cfg(feature = "native-vt")]
                native: None,
            },
            PtySize {
                cols: 80,
                rows: 24,
                ..Default::default()
            },
            || {
                if scenario == "missing" {
                    Err("fixture unavailable".into())
                } else {
                    Ok(command)
                }
            },
        );
        state.cancel_open(id);
        if cancel_during_open {
            reaped.recv_timeout(TIMEOUT).unwrap();
        }
        result?;
        assert_eq!(state.pane_pty(owner, PANE), Some(id));
        Ok(Self {
            origin,
            owner,
            state,
            deadline: Instant::now() + TIMEOUT,
            output: Output::default(),
            code: None,
            reaped,
            _dir: dir,
        })
    }

    fn session(&self) -> Arc<Session> {
        self.state.sessions.read().unwrap()[&self.origin.id].clone()
    }

    fn local_target(&self) -> Option<PaneTarget> {
        self.origin.local_target(&self.state, self.owner, PANE)
    }

    fn remaining(&self) -> Duration {
        self.deadline
            .checked_duration_since(Instant::now())
            .expect("PTY test timed out")
    }

    async fn write(&self, bytes: &[u8]) {
        tokio::time::timeout(self.remaining(), self.session().write(bytes.to_vec()))
            .await
            .unwrap()
            .unwrap();
    }

    fn poll(&mut self, marker: &[u8]) -> bool {
        assert!(self.code.is_none(), "test client exited early");
        let (tx, rx) = mpsc::channel();
        self.state.hub.submit(Command::Request {
            label: self.owner.into(),
            endpoint: Endpoint::Poll,
            request: StreamRequest {
                token: self.origin.token,
                acks: vec![Ack {
                    id: self.origin.id,
                    bytes: self.output.offset(),
                }],
            },
            reply: Box::new(Response(tx)),
        });
        let (status, body) = rx.recv_timeout(self.remaining()).unwrap();
        assert_eq!(status, 200);
        let mut found = false;
        for frame in decode_frames(&body).unwrap() {
            assert!(self.code.is_none(), "output after exit");
            match frame {
                Frame::Data {
                    id,
                    offset,
                    payload,
                } if id == self.origin.id => {
                    found |= self.output.push(offset, payload, marker);
                }
                Frame::Exit { id, code } if id == self.origin.id => self.code = Some(code),
                Frame::Sync { id } if id == self.origin.id => {}
                _ => panic!("unexpected PTY frame"),
            }
        }
        found
    }

    fn expect(&mut self, text: &str) {
        while !self.poll(text.as_bytes()) {}
        self.output.bytes.clear();
    }

    async fn expect_local_shell(&mut self) {
        #[cfg(windows)]
        self.write(b"echo shell-%SHELL_PROOF%\r").await;
        #[cfg(unix)]
        self.write(b"echo shell-$SHELL_PROOF\r").await;
        self.expect("shell-retained");
    }

    fn assert_reaped(&self) {
        self.reaped.recv_timeout(self.remaining()).unwrap();
        assert!(!self
            .state
            .sessions
            .read()
            .unwrap()
            .contains_key(&self.origin.id));
        assert!(!self
            .state
            .pending_opens
            .lock()
            .unwrap()
            .contains_key(&self.origin.id));
    }

    fn finish(mut self, code: i32) {
        while self.code.is_none() {
            self.poll(&[]);
        }
        assert_eq!(self.code, Some(code));
        self.assert_reaped();
    }
}

#[test]
fn one_large_response_preserves_the_marker_and_cumulative_ack() {
    let mut output = Output::default();
    let chunk = [b'.'; 64 * 1024];
    let mut found = output.push(0, b"stream-", b"stream-start");
    found |= output.push(7, b"start", b"stream-start");
    for i in 0..7 {
        found |= output.push(12 + i * 65536, &chunk, b"stream-start");
    }
    assert!(found);
    assert_eq!(output.offset(), 12 + 7 * 65536);
    assert!(output.bytes.len() <= 128 * 1024);
    assert!(output.push(12 + 7 * 65536, b"done", b"done"));
}

#[test]
fn an_error_before_commit_releases_the_pending_open() {
    let state = Arc::new(PtyState::default());
    let result = Terminal::start(state.clone(), OWNER, "missing", false);
    assert_eq!(result.err().as_deref(), Some("fixture unavailable"));
    assert!(state.sessions.read().unwrap().is_empty());
    assert!(state.pending_opens.lock().unwrap().is_empty());
}

#[test]
fn every_direct_client_uses_the_same_pty_only_authentication_policy() {
    let dir = tempfile::tempdir().unwrap();
    for scenario in [
        "trusted",
        "first",
        "changed",
        "failed",
        "stream",
        "disconnect",
        "slow",
    ] {
        let cmd = fixture::command(dir.path(), scenario).command;
        assert!(cmd
            .get_argv()
            .windows(2)
            .any(|a| a == ["-o", "IdentityAgent=none"]));
        assert_eq!(
            cmd.get_env("SSH_ASKPASS_REQUIRE"),
            Some(std::ffi::OsStr::new("never"))
        );
        assert!(cmd.get_env("SSH_ASKPASS").is_none());
        assert!(cmd.get_env("SSH_AUTH_SOCK").is_none());
    }
}

#[tokio::test]
async fn first_contact_can_be_declined_or_cancelled_at_the_prompt() {
    let mut declined = Terminal::open("first");
    declined.expect("trust-request");
    declined.write(b"no\r").await;
    declined.expect("declined");
    declined.finish(255);

    let mut cancelled = Terminal::open("first");
    cancelled.expect("trust-request");
    cancelled.state.close_owned_pane(OWNER, PANE);
    cancelled.assert_reaped();
}

#[test]
fn closing_while_the_client_starts_never_publishes_the_session() {
    let state = Arc::new(PtyState::default());
    let result = Terminal::start(state.clone(), OWNER, "first", true);
    assert_eq!(
        result.err().as_deref(),
        Some("PTY owner was destroyed during open")
    );
    assert!(state.sessions.read().unwrap().is_empty());
    assert!(state.pending_opens.lock().unwrap().is_empty());
}

#[tokio::test]
async fn a_closed_shell_cannot_target_a_dedicated_pane_on_the_same_stream() {
    let mut shell = Terminal::open("typed");
    shell.expect_local_shell().await;
    let state = shell.state.clone();
    let token = shell.origin.token;
    assert_eq!(shell.local_target().unwrap().pty_id, shell.origin.id);
    state.close_owned_pane(OWNER, PANE);
    shell.assert_reaped();

    let mut guest = Terminal::start_on_stream(state, OWNER, "first", false, token).unwrap();
    guest.expect("trust-request");
    assert!(guest.state.hub.tokens().authorizes(OWNER, token));
    assert_eq!(guest.state.pane_pty(OWNER, PANE), Some(guest.origin.id));
    assert_ne!(shell.origin.id, guest.origin.id);
    assert!(shell.local_target().is_none());
    assert!(guest.local_target().is_none());
    guest.write(b"no\r").await;
    guest.expect("declined");
    guest.finish(255);
}

#[tokio::test]
async fn only_the_current_local_launch_can_target_the_workspace() {
    let shell = Terminal::open("typed");
    let state = shell.state.clone();
    let mut guest = Terminal::start(state.clone(), "other", "first", false).unwrap();
    guest.expect("trust-request");
    assert_eq!(shell.local_target().unwrap().pty_id, shell.origin.id);
    assert_eq!(state.pane_pty("other", PANE), Some(guest.origin.id));
    assert!(shell.origin.local_target(&state, "other", PANE).is_none());
    assert!(shell.origin.local_target(&state, OWNER, PANE + 1).is_none());
    let guest_before = guest.local_target();
    state.hub.submit(Command::ResetWebview {
        label: OWNER.into(),
    });
    let (tx, rx) = mpsc::channel();
    state.hub.submit(Command::Request {
        label: OWNER.into(),
        endpoint: Endpoint::Ack,
        request: StreamRequest {
            token: shell.origin.token,
            acks: Vec::new(),
        },
        reply: Box::new(Response(tx)),
    });
    assert_eq!(rx.recv_timeout(TIMEOUT).unwrap().0, 403);
    assert_eq!(state.pane_pty(OWNER, PANE), Some(shell.origin.id));
    let after_reload = shell.local_target();
    state.close_owned_pane(OWNER, PANE);
    shell.assert_reaped();
    let replacement = Terminal::start(state, OWNER, "typed", false).unwrap();
    assert!(shell.local_target().is_none());
    assert_eq!(
        replacement.local_target().unwrap().pty_id,
        replacement.origin.id
    );
    let guest_after = guest.local_target();
    guest.write(b"no\r").await;
    guest.expect("declined");
    guest.finish(255);
    replacement.write(b"exit 0\r").await;
    replacement.finish(0);
    assert!(guest_before.is_none() && guest_after.is_none());
    assert!(after_reload.is_none());
}

#[cfg(feature = "native-vt")]
#[tokio::test]
async fn identical_terminal_metadata_does_not_make_an_ssh_launch_local() {
    use terax_vt::{RenderBridge, TerminalEvent};

    struct Batch<'a> {
        source: &'a Terminal,
        events: Vec<TerminalEvent>,
        file_link: Vec<u8>,
    }

    fn parse<'a>(source: &'a Terminal, uri: &str) -> Batch<'a> {
        let mut vt = terax_vt::Terminal::new(80, 4, 0).unwrap();
        vt.write(format!("\x1b]7;{uri}\x07\x1b]2;project\x07\x1b]133;A\x07").as_bytes());
        vt.write(format!("\x1b]8;;{uri}\x1b\\x\x1b]8;;\x1b\\").as_bytes());
        let (events, dropped) = vt.take_events();
        assert_eq!(dropped, 0);
        assert!(events.contains(&TerminalEvent::Pwd(uri.as_bytes().to_vec())));
        assert!(events.contains(&TerminalEvent::Title(b"project".to_vec())));
        assert!(events
            .iter()
            .any(|e| matches!(e, TerminalEvent::SemanticPrompt { .. })));
        let mut bridge = RenderBridge::new().unwrap();
        let frame = bridge.capture(&mut vt).unwrap();
        assert_eq!(&*frame.links[0], uri.as_bytes());
        Batch {
            source,
            events,
            file_link: frame.links[0].to_vec(),
        }
    }

    fn dispatch(batch: Batch<'_>, apply: impl FnOnce(u32, &[TerminalEvent], &[u8])) {
        if let Some(target) = batch.source.local_target() {
            apply(target.pty_id, &batch.events, &batch.file_link);
        }
    }

    let shell = Terminal::open("typed");
    let mut guest = Terminal::start(shell.state.clone(), "other", "disconnect", false).unwrap();
    guest.expect("guest-started");
    for host in ["", "localhost", "guest"] {
        let uri = format!("file://{host}/same/checkout");
        let remote = parse(&guest, &uri);
        let local = parse(&shell, &uri);
        let mut updates = Vec::new();
        let mut record = |id, events: &[TerminalEvent], file: &[u8]| {
            for event in events {
                if let TerminalEvent::Pwd(cwd) = event {
                    updates.push((id, cwd.clone(), file.to_vec()));
                }
            }
        };
        dispatch(local, &mut record);
        dispatch(remote, record);
        assert_eq!(
            updates,
            [(shell.origin.id, uri.as_bytes().to_vec(), uri.into_bytes())]
        );
    }
    guest.write(b"leave\r").await;
    guest.expect("disconnected");
    guest.finish(255);
    shell.write(b"exit 0\r").await;
    shell.finish(0);
}

#[tokio::test]
async fn closing_a_busy_client_cannot_retarget_input_to_a_reused_pane() {
    let local = Terminal::open("typed");
    let state = local.state.clone();
    let other = "other-window";
    let mut busy = Terminal::start(state.clone(), other, "stream", false).unwrap();
    busy.expect("stream-start");
    state.close_owned_pane(other, PANE);
    busy.assert_reaped();
    let mut next = Terminal::start(state.clone(), other, "first", false).unwrap();
    next.expect("trust-request");
    assert_eq!(state.pane_pty(OWNER, PANE), Some(local.origin.id));
    assert_eq!(state.pane_pty(other, PANE), Some(next.origin.id));
    assert!(state.pane_target(PANE, Some(busy.origin.id)).is_none());
    let (_tx, cancel) = tokio::sync::watch::channel(false);
    for (owner, target) in [
        (other, busy.origin.id),
        (OWNER, next.origin.id),
        (other, local.origin.id),
    ] {
        assert!(state
            .write_owned(owner, PANE, target, b"wrong\r".to_vec(), cancel.clone())
            .await
            .is_err());
    }
    state
        .write_owned(other, PANE, next.origin.id, b"no\r".to_vec(), cancel)
        .await
        .unwrap();
    next.expect("declined");
    next.finish(255);
    local.write(b"exit 0\r").await;
    local.finish(0);
    assert!(state.sessions.read().unwrap().is_empty());
}

#[test]
fn refused_host_or_authentication_delivers_failure_then_exits() {
    for (scenario, reason) in [
        ("changed", "host-refused"),
        ("failed", "authentication-refused"),
    ] {
        let mut terminal = Terminal::open(scenario);
        terminal.expect(reason);
        terminal.finish(255);
    }
}

#[tokio::test]
async fn trusted_session_accepts_unicode_resize_and_full_screen_input() {
    let mut terminal = Terminal::open("trusted");
    terminal.expect("guest-ready");
    terminal.write("café λ".as_bytes()).await;
    terminal.expect("echo-café λ");
    terminal
        .session()
        .resize(PtySize {
            cols: 96,
            rows: 31,
            ..Default::default()
        })
        .unwrap();
    terminal.write(b"r").await;
    terminal.expect("full-screen");
    terminal.write(b"\x1b[A").await;
    terminal.expect("key-accepted");
    terminal.finish(0);
}

#[tokio::test]
async fn a_slow_reader_receives_input_in_order() {
    let mut terminal = Terminal::open("slow");
    terminal.expect("ready-to-buffer");
    for i in 0..32 {
        terminal.write(&[b'A' + i % 26; 1024]).await;
    }
    terminal.expect("input-complete");
    terminal.finish(0);
}

#[tokio::test]
async fn only_a_client_started_inside_a_shell_returns_to_that_shell() {
    let mut direct = Terminal::open("disconnect");
    direct.expect("guest-started");
    let target = direct.local_target();
    direct.write(b"leave\r").await;
    direct.expect("disconnected");
    direct.finish(255);
    assert!(target.is_none());

    let mut shell = Terminal::open("typed");
    shell.write(fixture::TYPED).await;
    shell.expect("guest-started");
    assert_eq!(shell.local_target().unwrap().pty_id, shell.origin.id);
    shell.write(b"leave\r").await;
    shell.expect("disconnected");
    shell.expect_local_shell().await;
    assert_eq!(shell.local_target().unwrap().pty_id, shell.origin.id);
    shell.write(b"exit 0\r").await;
    shell.finish(0);
}
