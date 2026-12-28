#[cfg(feature = "native-vt")]
mod native_tests {
    include!("native_session.rs");
}

#[cfg(target_os = "linux")]
mod pane_inventory {
    include!("pane_inventory.rs");
}

use super::*;
use crate::modules::pty::hub::{Endpoint, Reply};
use crate::modules::pty::wire::{decode_frames, Ack, Frame, StreamRequest};
use std::sync::mpsc as std_mpsc;

struct ChannelReply(std_mpsc::Sender<(u16, Vec<u8>)>);

impl Reply for ChannelReply {
    fn send(self: Box<Self>, status: u16, body: Vec<u8>) {
        let _ = self.0.send((status, body));
    }
}

/// A stand-in for the frontend: opens a stream, polls, acknowledges what
/// it received after every response, and records what arrived.
struct Frontend {
    hub: Hub,
    label: Arc<str>,
    token: u64,
    received: Vec<u8>,
    acked: u64,
    exit: Option<i32>,
    max_in_flight: u64,
    frames_after_exit: usize,
}

impl Frontend {
    fn open(hub: &Hub, label: &str) -> Self {
        let (tx, rx) = std_mpsc::channel();
        let label: Arc<str> = Arc::from(label);
        hub.submit(Command::OpenStream {
            label: label.clone(),
            reply: Box::new(move |token| tx.send(token).unwrap()),
        });
        Self {
            hub: hub.clone(),
            label,
            token: rx.recv_timeout(Duration::from_secs(5)).unwrap().unwrap(),
            received: Vec::new(),
            acked: 0,
            exit: None,
            max_in_flight: 0,
            frames_after_exit: 0,
        }
    }

    fn poll_once(&mut self, id: u32, acks: Vec<Ack>) -> Vec<Vec<u8>> {
        let (tx, rx) = std_mpsc::channel();
        self.hub.submit(Command::Request {
            label: self.label.clone(),
            endpoint: Endpoint::Poll,
            request: StreamRequest {
                token: self.token,
                acks,
            },
            reply: Box::new(ChannelReply(tx)),
        });
        let (status, body) = rx
            .recv_timeout(Duration::from_secs(10))
            .expect("a response within 10 s");
        assert_eq!(status, 200);
        let mut payloads = Vec::new();
        for frame in decode_frames(&body).unwrap() {
            match frame {
                Frame::Data {
                    id: i,
                    offset,
                    payload,
                } if i == id => {
                    assert_eq!(self.exit, None, "no data after the exit frame");
                    assert_eq!(offset, self.received.len() as u64, "gapless stream");
                    self.received.extend_from_slice(payload);
                    payloads.push(payload.to_vec());
                }
                Frame::Exit { id: i, code } if i == id => self.exit = Some(code),
                Frame::Sync { .. } => {}
                other => panic!("unexpected frame {other:?}"),
            }
            if self.exit.is_some() {
                self.frames_after_exit += 1;
            }
        }
        payloads
    }

    /// Polls (acknowledging everything received so far) until exit.
    fn run_until_exit(&mut self, id: u32, session: &Session) {
        let mut acks = vec![Ack { id, bytes: 0 }];
        while self.exit.is_none() {
            self.poll_once(id, std::mem::take(&mut acks));
            let in_flight = session.output.diagnostics().in_flight_bytes as u64;
            self.max_in_flight = self.max_in_flight.max(in_flight);
            let end = self.received.len() as u64;
            if end > self.acked {
                self.acked = end;
                acks.push(Ack { id, bytes: end });
            }
        }
    }
}

fn host(id: u32, hub: &Hub) -> (Host, std_mpsc::Receiver<()>) {
    let (reaped, reaped_rx) = std_mpsc::channel();
    (
        Host {
            id,
            owner: Arc::from("main"),
            hub: hub.clone(),
            class: PresentationClass::Focused,
            signal: Arc::new(|_| {}),
            title: Box::new(|_| {}),
            notify: Arc::new(|_| {}),
            pane_id: None,
            link: AgentLink::new(),
            close_agent: None,
            commit_open: None,
            reap: Box::new(move || {
                let _ = reaped.send(());
            }),
            colors: None,
            #[cfg(feature = "native-vt")]
            native: None,
        },
        reaped_rx,
    )
}

fn sh(script: &str) -> CommandBuilder {
    let mut command = CommandBuilder::new("/bin/sh");
    command.arg("-c");
    command.arg(script);
    command
}

fn start(script: &str) -> (Hub, Arc<Session>, Frontend, std_mpsc::Receiver<()>) {
    let hub = Hub::new();
    let frontend = Frontend::open(&hub, "main");
    let (host, reaped) = host(1, &hub);
    let session = spawn_with(host, PtySize::default(), || Ok(sh(script))).unwrap();
    (hub, session, frontend, reaped)
}

#[cfg(any(target_os = "macos", target_os = "linux"))]
#[test]
fn real_pty_follows_foreground_cwd_and_returns_to_the_prompt() {
    let temp = tempfile::tempdir().unwrap();
    let root = temp.path().canonicalize().unwrap();
    let first = root.join("first");
    let second = root.join("second");
    std::fs::create_dir(&first).unwrap();
    std::fs::create_dir(&second).unwrap();
    let hub = Hub::new();
    let mut frontend = Frontend::open(&hub, "main");
    let (mut host, reaped) = host(1, &hub);
    let (service, leaf) = crate::modules::workspace_state::WorkspaceService::for_pty_test(&root);
    let reader = service.clone();
    let writer = service.clone();
    let stream = crate::modules::state_stream::StateStream::default();
    host.pane_id = Some(leaf);
    host.commit_open = Some(Box::new(move |session| {
        let _ = session.cwd.set(super::super::cwd::Pane {
            service: reader,
            leaf,
            overriding: AtomicBool::new(false),
            replace: Box::new(move |old, new| {
                writer.replace_folder(&stream, leaf, old, new, || true)
            }),
        });
        Ok(())
    }));
    let session = spawn_with(host, PtySize::default(), || {
        let mut shell = CommandBuilder::new("/bin/bash");
        shell.cwd(&root);
        shell.args(["--noprofile", "--norc", "-i", "-c", r#"
            prompt() { printf '\033]133;D\007\033]7;file://localhost%s\007\033]133;A\007\033]133;B\007' "$PWD"; }
            prompt
            printf '\033]133;C\007'
            cd first && /bin/sh -c 'printf ready; read line'
            cd ..
            prompt
            read line
            printf '\033]133;C\007'
            /bin/sh -c 'cd first; printf started; read line; cd ../second; printf changed; read line'
            prompt
            read line
        "#]);
        Ok(shell)
    })
    .unwrap();
    let mut acks = vec![Ack { id: 1, bytes: 0 }];
    while !String::from_utf8_lossy(&frontend.received).contains("ready") {
        frontend.poll_once(1, std::mem::take(&mut acks));
        acks.push(Ack {
            id: 1,
            bytes: frontend.received.len() as u64,
        });
    }
    assert_ne!(session.foreground_pid().unwrap() as u32, session.shell_pid);
    let enter = || tauri::async_runtime::block_on(session.write(vec![b'\r'])).unwrap();
    for path in [&first, &root, &first, &second, &root] {
        let start = Instant::now();
        loop {
            let cwd = session.link.display.lock().unwrap().cwd.clone();
            if cwd.as_deref() == path.to_str()
                && service.pane_folder(leaf).as_deref() == path.to_str()
            {
                break;
            }
            assert!(
                start.elapsed() < Duration::from_secs(5),
                "expected {path:?}, got {cwd:?}"
            );
            thread::sleep(Duration::from_millis(10));
        }
        enter();
    }
    frontend.run_until_exit(1, &session);
    assert_eq!(frontend.exit, Some(0));
    reaped.recv_timeout(Duration::from_secs(5)).unwrap();
}

#[test]
fn spawned_wsl_session_stores_the_login_shell_instead_of_the_launcher() {
    use std::os::unix::fs::PermissionsExt;

    let directory = tempfile::tempdir().unwrap();
    let launcher = directory.path().join("wsl.exe");
    std::fs::write(&launcher, "#!/bin/sh\nexit 0\n").unwrap();
    std::fs::set_permissions(&launcher, std::fs::Permissions::from_mode(0o755)).unwrap();

    for shell in ["/usr/bin/pwsh", "/bin/bash", "/usr/bin/fish"] {
        let hub = Hub::new();
        let mut frontend = Frontend::open(&hub, "main");
        let (host, reaped) = host(1, &hub);
        let session = spawn_with(host, PtySize::default(), || {
            let mut command = CommandBuilder::new("wsl.exe");
            command.env("PATH", directory.path());
            command.env("TERAX_WSL_LOGIN_SHELL", shell);
            Ok(command)
        })
        .unwrap();
        frontend.run_until_exit(1, &session);
        reaped.recv_timeout(Duration::from_secs(5)).unwrap();
        assert_eq!(frontend.exit, Some(0));
        assert_eq!(session.shell_program, shell);
    }
}

#[test]
fn output_arrives_in_order_and_the_exit_frame_follows_every_data_frame() {
    let (_hub, session, mut frontend, reaped) =
        start("printf hello; sleep 0.05; printf ' world'; exit 7");
    frontend.run_until_exit(1, &session);
    assert_eq!(frontend.exit, Some(7));
    assert_eq!(String::from_utf8_lossy(&frontend.received), "hello world");
    assert_eq!(
        frontend.frames_after_exit, 1,
        "nothing follows the exit frame"
    );
    reaped.recv_timeout(Duration::from_secs(5)).unwrap();
    assert!(session.finished.load(Ordering::Acquire));
}

#[test]
fn a_four_mebibyte_flood_is_flow_controlled_and_complete() {
    let (_hub, session, mut frontend, reaped) =
        start("dd if=/dev/zero bs=65536 count=64 2>/dev/null");
    frontend.run_until_exit(1, &session);
    assert_eq!(frontend.exit, Some(0));
    assert_eq!(frontend.received.len(), 4 * 1024 * 1024);
    assert!(frontend.received.iter().all(|byte| *byte == 0));
    assert!(
        frontend.max_in_flight <= super::super::output::MAX_IN_FLIGHT_BYTES as u64,
        "in flight {}",
        frontend.max_in_flight
    );
    reaped.recv_timeout(Duration::from_secs(5)).unwrap();
}

#[test]
fn output_before_the_receiver_attaches_is_held_not_dropped() {
    let (_hub, session, mut frontend, reaped) = start("printf early; exit 0");
    // The shell is long gone before the frontend announces itself.
    thread::sleep(Duration::from_millis(300));
    assert!(frontend.received.is_empty());
    assert!(!session.finished.load(Ordering::Acquire));
    frontend.run_until_exit(1, &session);
    assert_eq!(String::from_utf8_lossy(&frontend.received), "early");
    assert_eq!(frontend.exit, Some(0));
    reaped.recv_timeout(Duration::from_secs(5)).unwrap();
}

#[test]
fn a_stalled_parser_cannot_pin_a_flood_forever_when_the_session_is_closed() {
    let (_hub, session, mut frontend, reaped) = start("yes");
    // Attach and read one response, then stop acknowledging entirely.
    frontend.poll_once(1, vec![Ack { id: 1, bytes: 0 }]);
    thread::sleep(Duration::from_millis(200));
    let diagnostics = session.output.diagnostics();
    assert!(diagnostics.in_flight_bytes > 0);
    assert!(
        diagnostics.in_flight_bytes + diagnostics.pending_bytes
            <= super::super::output::MAX_BUFFERED_BYTES,
        "backpressure bounds the queue: {} + {}",
        diagnostics.in_flight_bytes,
        diagnostics.pending_bytes
    );
    // What `pty_close` does: close output, kill, then drop the session.
    // Dropping the master hangs up the terminal, which also frees a child
    // blocked on a full output buffer that SIGHUP alone cannot reach.
    session.close_output();
    let _ = session.killer.lock().unwrap().kill();
    drop(session);
    reaped.recv_timeout(Duration::from_secs(10)).unwrap();
}

#[test]
fn writes_are_ordered_through_the_single_writer_thread() {
    let runtime = tokio::runtime::Builder::new_current_thread()
        .build()
        .unwrap();
    let (_hub, session, mut frontend, reaped) = start("stty raw -echo; printf ready; cat");
    let mut acks = vec![Ack { id: 1, bytes: 0 }];
    let poll = |frontend: &mut Frontend, acks: &mut Vec<Ack>| {
        frontend.poll_once(1, std::mem::take(acks));
        acks.push(Ack {
            id: 1,
            bytes: frontend.received.len() as u64,
        });
    };
    let deadline = Instant::now() + Duration::from_secs(10);
    while frontend.received != b"ready" && Instant::now() < deadline {
        poll(&mut frontend, &mut acks);
    }
    // Concurrent callers each wait for their own completion; the writer
    // thread applies them in submission order.
    runtime.block_on(async {
        for chunk in [&b"one "[..], b"two ", b"three"] {
            session.write(chunk.to_vec()).await.unwrap();
        }
    });
    while frontend.received.len() < "readyone two three".len() && Instant::now() < deadline {
        poll(&mut frontend, &mut acks);
    }
    assert_eq!(
        String::from_utf8_lossy(&frontend.received),
        "readyone two three"
    );
    session.close_output();
    let _ = session.killer.lock().unwrap().kill();
    reaped.recv_timeout(Duration::from_secs(10)).unwrap();
}

#[test]
fn terminal_replies_use_the_ordered_input_queue() {
    let (_hub, session, mut frontend, reaped) =
        start("stty raw -echo; printf '\\033[c'; dd bs=1 count=12 2>/dev/null | od -An -c; exit 0");
    frontend.run_until_exit(1, &session);
    let text = String::from_utf8_lossy(&frontend.received).to_string();
    // The DA1 query is answered, not displayed; the reply reached stdin.
    assert!(!text.contains('\u{1b}'), "{text:?}");
    assert!(text.contains('?') && text.contains('c'), "{text:?}");
    reaped.recv_timeout(Duration::from_secs(5)).unwrap();
}

fn theme(background: [u8; 3]) -> TerminalColors {
    TerminalColors {
        foreground: [0xfb, 0xfb, 0xfb],
        background,
        cursor: [0xff, 0xff, 0xff],
        palette: [[0; 3]; 16],
    }
}

#[test]
fn colour_queries_get_the_live_theme_before_the_program_gives_up() {
    let hub = Hub::new();
    let mut frontend = Frontend::open(&hub, "main");
    let (mut host, reaped) = host(1, &hub);
    host.colors = Some(theme([0x09, 0x0b, 0x0c]));
    // Two background queries each followed by DA1, the way agent CLIs
    // probe; the theme changes between them (36 + 37 bytes of reply).
    let script = "stty raw -echo; \
            printf '\\033]11;?\\007\\033[c'; \
            dd bs=1 count=36 2>/dev/null | cat -v; \
            dd bs=1 count=1 of=/dev/null 2>/dev/null; \
            printf '\\033]11;?\\033\\\\\\033[c'; \
            dd bs=1 count=37 2>/dev/null | cat -v; exit 0";
    let session = spawn_with(host, PtySize::default(), || Ok(sh(script))).unwrap();
    let first = "^[]11;rgb:0909/0b0b/0c0c^G^[[?62;22;52c";
    let deadline = Instant::now() + Duration::from_secs(10);
    while frontend.received.len() < first.len() && Instant::now() < deadline {
        frontend.poll_once(1, vec![Ack { id: 1, bytes: 0 }]);
    }
    assert_eq!(String::from_utf8_lossy(&frontend.received), first);
    session.set_colors(theme([0xff, 0xff, 0xff])).unwrap();
    let runtime = tokio::runtime::Builder::new_current_thread()
        .build()
        .unwrap();
    runtime.block_on(session.write(vec![b'!'])).unwrap();
    frontend.run_until_exit(1, &session);
    let text = String::from_utf8_lossy(&frontend.received).to_string();
    assert!(!text.contains('\u{1b}'), "a query leaked as text: {text:?}");
    let second = "^[]11;rgb:ffff/ffff/ffff^[\\^[[?62;22;52c";
    assert_eq!(text.trim(), format!("{first}{second}"));
    reaped.recv_timeout(Duration::from_secs(5)).unwrap();
}

#[test]
fn dropping_the_session_kills_the_child() {
    let hub = Hub::new();
    let (host, _reaped) = host(2, &hub);
    let session = spawn_with(host, PtySize::default(), || Ok(sh("sleep 30"))).unwrap();
    let pid = session.shell_pid as i32;
    assert!(pid > 0);
    assert_eq!(unsafe { libc::kill(pid, 0) }, 0, "child alive before drop");
    drop(session);
    let deadline = Instant::now() + Duration::from_secs(5);
    let mut exited = false;
    while Instant::now() < deadline {
        let mut status = 0;
        let waited = unsafe { libc::waitpid(pid, &mut status, libc::WNOHANG) };
        // The waiter thread may have reaped it first (ECHILD) or we did.
        if waited == pid || (waited == -1 && unsafe { libc::kill(pid, 0) } != 0) {
            exited = true;
            break;
        }
        thread::sleep(Duration::from_millis(20));
    }
    assert!(exited, "child still running 5 s after Session drop");
}

#[test]
fn a_shell_that_exits_instantly_is_reaped_after_delivery() {
    let (_hub, session, mut frontend, reaped) = start("exit 0");
    thread::sleep(Duration::from_millis(100));
    assert!(
        !session.finished.load(Ordering::Acquire),
        "exit is held for the frontend"
    );
    frontend.run_until_exit(1, &session);
    assert_eq!(frontend.exit, Some(0));
    reaped.recv_timeout(Duration::from_secs(5)).unwrap();
    drop_session(session);
}

/// A reader parked in `push` because the frontend has not caught up.
fn blocked_reader(output: &Arc<OutputQueue>) -> (thread::JoinHandle<()>, std_mpsc::Receiver<bool>) {
    use crate::modules::pty::output::MAX_IN_FLIGHT_BYTES;
    assert!(output.push(&vec![0; MAX_IN_FLIGHT_BYTES]));
    let mut sent = Vec::new();
    output
        .take_into(&mut sent, usize::MAX, Instant::now())
        .unwrap();
    assert!(output.push(&vec![0; MAX_IN_FLIGHT_BYTES]));
    let (done, pushed) = std_mpsc::channel();
    let output = output.clone();
    let reader = thread::spawn(move || {
        done.send(output.push(&[1; 4096])).unwrap();
    });
    assert!(
        pushed.recv_timeout(Duration::from_millis(100)).is_err(),
        "the reader must be waiting for credit"
    );
    (reader, pushed)
}

#[test]
fn closing_the_console_does_not_wait_for_the_frontend_while_holding_the_lifecycle_lock() {
    let output = Arc::new(OutputQueue::new(None));
    let (reader, pushed) = blocked_reader(&output);
    let lifecycle = Arc::new(Mutex::new(()));
    // Stands in for ClosePseudoConsole: it returns only once the reader has
    // taken what conhost still holds. No acknowledgement ever arrives.
    let (closed, closed_rx) = std_mpsc::channel();
    let closer = {
        let (output, lifecycle) = (output.clone(), lifecycle.clone());
        thread::spawn(move || {
            close_pseudoconsole(&output, &lifecycle, || {
                let drained = pushed.recv_timeout(Duration::from_secs(5)).is_ok();
                closed.send(drained).unwrap();
            });
        })
    };
    assert_eq!(
        closed_rx.recv_timeout(Duration::from_secs(10)),
        Ok(true),
        "the close waited on a reader that was blocked on credit"
    );
    closer.join().unwrap();
    reader.join().unwrap();
    // The lock is free again right away for the next terminal.
    let started = Instant::now();
    drop(lock_lifecycle(&lifecycle));
    assert!(started.elapsed() < Duration::from_secs(1));
}

#[test]
fn the_reader_is_released_before_the_lifecycle_lock_is_taken() {
    let output = Arc::new(OutputQueue::new(None));
    let (reader, pushed) = blocked_reader(&output);
    let lifecycle = Arc::new(Mutex::new(()));
    // Another terminal is mid-spawn and holds the lock.
    let spawning = lock_lifecycle(&lifecycle);
    let closer = {
        let (output, lifecycle) = (output.clone(), lifecycle.clone());
        thread::spawn(move || close_pseudoconsole(&output, &lifecycle, || {}))
    };
    assert_eq!(
        pushed.recv_timeout(Duration::from_secs(5)),
        Ok(true),
        "the reader stays blocked while the closer queues for the lock"
    );
    assert!(!closer.is_finished(), "the close still waits its turn");
    drop(spawning);
    closer.join().unwrap();
    reader.join().unwrap();
}

#[test]
fn the_close_runs_exactly_once_and_under_the_lock() {
    let output = OutputQueue::new(None);
    let lifecycle = Mutex::new(());
    let mut ran = 0;
    close_pseudoconsole(&output, &lifecycle, || {
        ran += 1;
        assert!(lifecycle.try_lock().is_err(), "the close holds the lock");
    });
    assert_eq!(ran, 1);
    assert!(lifecycle.try_lock().is_ok(), "released afterwards");
}

#[test]
fn a_panic_during_a_close_does_not_poison_later_terminals() {
    let output = OutputQueue::new(None);
    let lifecycle = Mutex::new(());
    let panicked = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
        close_pseudoconsole(&output, &lifecycle, || panic!("conhost vanished"));
    }));
    assert!(panicked.is_err());
    assert!(lifecycle.is_poisoned());
    let mut ran = false;
    close_pseudoconsole(&output, &lifecycle, || ran = true);
    assert!(ran);
    drop(lock_lifecycle(&lifecycle));
}
