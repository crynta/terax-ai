use super::fixture;
use crate::modules::pty::{
    agent_detect::AgentLink,
    hub::{Command, Endpoint, Reply},
    session::{self, Host, Session},
    wire::{decode_frames, Ack, Frame, StreamRequest},
    PresentationClass, PtyState,
};
use portable_pty::PtySize;
use std::sync::{mpsc, Arc};
use std::time::{Duration, Instant};

const OWNER: &str = "test-window";
const PANE: u32 = 7;
const ID: u32 = 1;
const TIMEOUT: Duration = Duration::from_secs(15);

struct Response(mpsc::Sender<(u16, Vec<u8>)>);

impl Reply for Response {
    fn send(self: Box<Self>, status: u16, body: Vec<u8>) {
        let _ = self.0.send((status, body));
    }
}

struct Terminal {
    state: Arc<PtyState>,
    token: u64,
    deadline: Instant,
    output: Vec<u8>,
    code: Option<i32>,
    reaped: mpsc::Receiver<()>,
    _dir: tempfile::TempDir,
}

impl Terminal {
    fn open(scenario: &str) -> Self {
        let dir = tempfile::Builder::new()
            .prefix("test shell é ")
            .tempdir()
            .unwrap();
        let command = fixture::command(dir.path(), scenario);
        let state = Arc::new(PtyState::default());
        let (tx, rx) = mpsc::channel();
        state.hub.submit(Command::OpenStream {
            label: OWNER.into(),
            reply: Box::new(move |token| tx.send(token).unwrap()),
        });
        let token = rx.recv_timeout(TIMEOUT).unwrap().unwrap();
        state
            .begin_open(ID, OWNER.into(), Some(PANE), || true)
            .unwrap();
        let registrar = state.clone();
        let reaper = Arc::downgrade(&state);
        let (done, reaped) = mpsc::channel();
        session::spawn_with(
            Host {
                id: ID,
                owner: OWNER.into(),
                hub: state.hub.clone(),
                class: PresentationClass::Focused,
                signal: Arc::new(|_| {}),
                notify: Arc::new(|_| {}),
                pane_id: Some(PANE),
                link: AgentLink::new(),
                close_agent: None,
                commit_open: Some(Box::new(move |s| registrar.finish_open(ID, s, || {}))),
                reap: Box::new(move || {
                    if let Some(s) = reaper.upgrade().and_then(|state| state.take(ID)) {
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
            || Ok(command),
        )
        .unwrap();
        assert_eq!(state.pane_pty(OWNER, PANE), Some(ID));
        Self {
            state,
            token,
            deadline: Instant::now() + TIMEOUT,
            output: Vec::new(),
            code: None,
            reaped,
            _dir: dir,
        }
    }

    fn session(&self) -> Arc<Session> {
        self.state.sessions.read().unwrap()[&ID].clone()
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

    fn poll(&mut self) {
        assert!(self.code.is_none(), "test client exited early");
        let (tx, rx) = mpsc::channel();
        self.state.hub.submit(Command::Request {
            label: OWNER.into(),
            endpoint: Endpoint::Poll,
            request: StreamRequest {
                token: self.token,
                acks: vec![Ack {
                    id: ID,
                    bytes: self.output.len() as u64,
                }],
            },
            reply: Box::new(Response(tx)),
        });
        let (status, body) = rx.recv_timeout(self.remaining()).unwrap();
        assert_eq!(status, 200);
        for frame in decode_frames(&body).unwrap() {
            assert!(self.code.is_none(), "output after exit");
            match frame {
                Frame::Data {
                    id: ID,
                    offset,
                    payload,
                } => {
                    assert_eq!(offset, self.output.len() as u64);
                    assert!(self.output.len() + payload.len() <= 128 * 1024);
                    self.output.extend_from_slice(payload);
                }
                Frame::Exit { id: ID, code } => self.code = Some(code),
                Frame::Sync { id: ID } => {}
                _ => panic!("unexpected PTY frame"),
            }
        }
    }

    fn expect(&mut self, text: &str) {
        while !self
            .output
            .windows(text.len())
            .any(|w| w == text.as_bytes())
        {
            self.poll();
        }
    }

    fn assert_reaped(&self) {
        self.reaped.recv_timeout(self.remaining()).unwrap();
        assert!(self.state.sessions.read().unwrap().is_empty());
        assert!(self.state.pending_opens.lock().unwrap().is_empty());
    }

    fn finish(mut self, code: i32) {
        while self.code.is_none() {
            self.poll();
        }
        assert_eq!(self.code, Some(code));
        self.assert_reaped();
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
    direct.write(b"leave\r").await;
    direct.expect("disconnected");
    direct.finish(255);

    let mut shell = Terminal::open("typed");
    shell.write(fixture::TYPED).await;
    shell.expect("guest-started");
    shell.write(b"leave\r").await;
    shell.expect("disconnected");
    #[cfg(windows)]
    shell.write(b"echo shell-%SHELL_PROOF%\r").await;
    #[cfg(unix)]
    shell.write(b"echo shell-$SHELL_PROOF\r").await;
    shell.expect("shell-retained");
    shell.write(b"exit 0\r").await;
    shell.finish(0);
}
