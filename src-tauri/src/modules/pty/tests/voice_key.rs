use super::*;
use crate::modules::pty::agent_detect::AgentLink;
use crate::modules::pty::hub::Hub;
use crate::modules::pty::presentation::PresentationClass;
use crate::modules::pty::session::{spawn_with, Host};
use portable_pty::{CommandBuilder, PtySize};
use std::io::{Read, Write};

const FAKE: &str = "TERAX_FAKE_CLAUDE";
const PACE: Pace = Pace {
    repeat: REPEAT,
    longest: LONGEST,
};

/// Not a test of its own: the program that the others run in a terminal. It
/// writes down each byte and when it came. `echo` draws a prompt that does not
/// listen, `ask` opens a question after ten presses, `leave` ends after ten.
#[test]
fn fake_claude() {
    let Ok(spec) = std::env::var(FAKE) else {
        return;
    };
    let (mode, path) = spec.split_once(':').unwrap();
    // SAFETY: plain terminal calls on the standard input of this process.
    unsafe {
        let mut settings = std::mem::zeroed();
        assert_eq!(libc::tcgetattr(0, &mut settings), 0);
        libc::cfmakeraw(&mut settings);
        assert_eq!(libc::tcsetattr(0, libc::TCSANOW, &settings), 0);
    }
    let mut log = std::fs::File::create(path).unwrap();
    let mut screen = std::io::stdout();
    write!(screen, "\x1b[2J\x1b[H\u{276f} ").unwrap();
    screen.flush().unwrap();
    writeln!(log, "ready 0").unwrap();
    let start = Instant::now();
    let mut presses = 0;
    let mut input = std::io::stdin().lock();
    let mut byte = [0];
    while input.read(&mut byte).is_ok_and(|read| read == 1) {
        writeln!(log, "{} {}", byte[0], start.elapsed().as_micros()).unwrap();
        presses += 1;
        if mode == "echo" {
            screen.write_all(&byte).unwrap();
        }
        if mode == "ask" && presses == 10 {
            write!(
                screen,
                "\x1b[2J\x1b[HMay I?\r\n\u{276f} 1. Yes\r\n  2. No\r\n"
            )
            .unwrap();
        }
        screen.flush().unwrap();
        if mode == "leave" && presses == 10 {
            std::process::exit(0);
        }
    }
}

struct Pane {
    session: Arc<Session>,
    link: Arc<AgentLink>,
    voice: Voice,
    log: std::path::PathBuf,
    _dir: tempfile::TempDir,
}

fn pane(mode: &str) -> Pane {
    let dir = tempfile::tempdir().unwrap();
    let log = dir.path().join("log");
    let link = AgentLink::new();
    let size = PtySize {
        rows: 24,
        cols: 80,
        ..PtySize::default()
    };
    let host = Host {
        id: 1,
        owner: "main".into(),
        hub: Hub::new(),
        class: PresentationClass::Hidden,
        signal: Arc::new(|_| {}),
        title: Box::new(|_| {}),
        notify: Arc::new(|_| {}),
        pane_id: Some(1),
        link: link.clone(),
        close_agent: None,
        commit_open: None,
        reap: Box::new(|| {}),
        colors: None,
        #[cfg(feature = "native-vt")]
        native: Some(crate::modules::pty::native::NativeModel::new(80, 24, None, false).unwrap()),
    };
    let spec = format!("{mode}:{}", log.display());
    let session = spawn_with(host, size, || {
        let mut command = CommandBuilder::new(std::env::current_exe().unwrap());
        command.args([
            "--exact",
            "modules::pty::voice_key::tests::fake_claude",
            "--nocapture",
        ]);
        command.env(FAKE, spec);
        Ok(command)
    })
    .unwrap();
    let pane = Pane {
        session,
        link,
        voice: Voice::default(),
        log,
        _dir: dir,
    };
    until("the program starts", || pane.log().is_some());
    pane
}

fn until(what: &str, done: impl Fn() -> bool) {
    let start = Instant::now();
    while !done() {
        assert!(start.elapsed() < Duration::from_secs(20), "{what}");
        std::thread::sleep(Duration::from_millis(5));
    }
}

impl Pane {
    fn log(&self) -> Option<Vec<(u8, u64)>> {
        let text = std::fs::read_to_string(&self.log).ok()?;
        let mut lines = text.lines();
        lines.next().filter(|line| *line == "ready 0")?;
        Some(
            lines
                .filter_map(|line| {
                    let (byte, at) = line.split_once(' ')?;
                    Some((byte.parse().ok()?, at.parse().ok()?))
                })
                .collect(),
        )
    }

    fn bytes(&self) -> Vec<u8> {
        self.log().unwrap().into_iter().map(|(b, _)| b).collect()
    }

    fn hold(&self, tap: bool, pace: Pace) -> Arc<Held> {
        let held = self.voice.start(&self.session, b" ".into(), tap, pace);
        held.unwrap()
    }

    fn pressed(&self, count: usize) {
        until("the key is pressed", || self.bytes().len() >= count);
    }

    fn write(&self, bytes: &[u8]) {
        tauri::async_runtime::block_on(self.session.write(bytes.into())).unwrap();
    }

    /// Nothing follows, and the reason is the expected one.
    fn ended(&self, held: &Held, end: VoiceEnd) {
        until("it ends", || held.ended.borrow().is_some());
        assert_eq!(*held.ended.borrow(), Some(end));
        std::thread::sleep(REPEAT * 2);
        let before = self.bytes();
        std::thread::sleep(REPEAT * 6);
        assert_eq!(self.bytes(), before);
    }
}

impl Drop for Pane {
    fn drop(&mut self) {
        self.session.close_output();
    }
}

/// The longest gap in milliseconds between two presses.
fn longest_gap(pane: &Pane) -> (usize, f64) {
    let log = pane.log().unwrap();
    let gaps = log.windows(2).map(|two| two[1].1 - two[0].1);
    (log.len(), gaps.max().unwrap() as f64 / 1000.0)
}

#[test]
fn the_key_repeats_steadily_until_it_is_stopped() {
    let pane = pane("listen");
    let held = pane.hold(false, PACE);
    pane.pressed(60);
    pane.voice.stop();
    pane.ended(&held, VoiceEnd::Stopped);
    let (count, gap) = longest_gap(&pane);
    assert!(pane.bytes().iter().all(|byte| *byte == b' '));
    println!("quiet: {count} presses, longest gap {gap:.1} ms");
}

#[test]
fn escape_reaches_claude_after_the_last_press() {
    let pane = pane("listen");
    for typed in [b"\x1b".as_slice(), b"x", b"\x1b[200~pasted\x1b[201~"] {
        let before = pane.bytes().len();
        let held = pane.hold(false, PACE);
        pane.pressed(before + 5);
        pane.write(typed);
        pane.ended(&held, VoiceEnd::Typed);
        assert!(pane.bytes().ends_with(typed));
    }
}

#[test]
fn another_window_the_mouse_and_a_released_key_do_not_stop_it() {
    let pane = pane("listen");
    let held = pane.hold(false, PACE);
    for quiet in [
        b"\x1b[O".as_slice(),
        b"\x1b[I",
        b"\x1b[<0;3;4M",
        b"\x1b[109;10:3u",
        b"\x1b[57441;2u",
        b"\x1b[1;1:3A",
    ] {
        pane.write(quiet);
        assert!(!held.over(), "{quiet:?}");
    }
    // A letter in the same protocol is typing.
    pane.write(b"\x1b[109;5u");
    pane.ended(&held, VoiceEnd::Typed);
}

#[test]
fn a_permission_or_a_question_stops_it() {
    let pane = pane("listen");
    let held = pane.hold(false, PACE);
    pane.pressed(5);
    pane.link.ask();
    pane.ended(&held, VoiceEnd::Asked);
}

#[cfg(feature = "native-vt")]
#[test]
fn a_question_on_the_screen_stops_it_without_any_hook() {
    let pane = pane("ask");
    let held = pane.hold(false, PACE);
    pane.ended(&held, VoiceEnd::Asked);
    let extra = pane.bytes().len() - 10;
    println!("presses after the question was drawn: {extra}");
    assert!(extra <= 2, "{extra} presses reached the question");
}

#[cfg(feature = "native-vt")]
#[test]
fn it_stops_when_the_presses_only_make_spaces() {
    let pane = pane("echo");
    let held = pane.hold(false, PACE);
    pane.ended(&held, VoiceEnd::Unheard);
    assert!(pane.bytes().len() < 40);
}

#[test]
fn it_stops_when_the_program_or_the_terminal_goes() {
    let gone = pane("leave");
    let held = gone.hold(false, PACE);
    gone.ended(&held, VoiceEnd::Closed);
    let closed = pane("listen");
    let held = closed.hold(false, PACE);
    closed.pressed(3);
    closed.session.close_output();
    closed.ended(&held, VoiceEnd::Closed);
}

#[test]
fn it_stops_when_the_agent_leaves_the_terminal() {
    let pane = pane("listen");
    pane.link.apply_hook(
        "claude",
        crate::modules::pty::agent_detect::HookIntent::Start,
    );
    let held = pane.hold(false, PACE);
    pane.pressed(3);
    pane.link.left();
    pane.ended(&held, VoiceEnd::Closed);
}

#[test]
fn it_stops_at_its_limit() {
    let pane = pane("listen");
    let pace = Pace {
        longest: Duration::from_millis(400),
        ..PACE
    };
    let held = pane.hold(false, pace);
    pane.ended(&held, VoiceEnd::Limit);
}

#[test]
fn only_one_terminal_is_held_at_a_time() {
    let (one, two) = (pane("listen"), pane("listen"));
    let first = one.hold(false, PACE);
    one.pressed(3);
    let held = one.voice.start(&two.session, b" ".into(), false, PACE);
    one.ended(&first, VoiceEnd::Stopped);
    two.pressed(3);
    one.voice.stop();
    two.ended(&held.unwrap(), VoiceEnd::Stopped);
}

#[test]
fn a_tap_is_pressed_once_to_start_and_once_to_stop() {
    let pane = pane("listen");
    let held = pane.hold(true, PACE);
    pane.pressed(1);
    std::thread::sleep(REPEAT * 4);
    assert_eq!(pane.bytes(), b" ");
    pane.voice.stop();
    pane.ended(&held, VoiceEnd::Stopped);
    assert_eq!(pane.bytes(), b"  ");
    // Claude ends a tapped recording itself when the person types.
    let held = pane.hold(true, PACE);
    pane.pressed(3);
    pane.write(b"x");
    pane.ended(&held, VoiceEnd::Typed);
    assert_eq!(pane.bytes(), b"   x");
}

#[test]
fn nothing_else_writes_into_a_prompt_with_dictated_words() {
    let pane = pane("listen");
    pane.write(b"\r");
    pane.session.submitted();
    assert!(pane.session.prompt_clean());
    pane.hold(false, PACE);
    assert!(!pane.session.prompt_clean());
}

#[test]
fn a_question_is_told_from_messages_and_the_prompt() {
    for yes in [
        "Do you want to proceed?\n❯ 1. Yes\n  2. Yes, and do not ask again\n  3. No",
        "  1. Yes\n❯ 2. No\n\nEsc to cancel",
        "│ ❯ 1. [ ] Tests │\n│   2. [ ] Docs  │",
    ] {
        assert!(asks(yes), "{yes}");
    }
    for no in [
        "❯ ",
        "❯ 1. fix the list\n  2. then the tests\n\n● Done\n\n───\n❯ \n───",
        "● Plan\n  1. One\n  2. Two\n❯ go on",
        "❯ 3.5 is the version",
        "",
    ] {
        assert!(!asks(no), "{no}");
    }
}

#[test]
fn a_multiplexer_or_a_shell_is_not_claude() {
    for yes in ["claude", "claude.exe", "node", "2.1.355"] {
        assert!(is_claude(yes), "{yes}");
    }
    for no in ["zsh", "tmux", "ssh", "vim", "2.1", "claude-old"] {
        assert!(!is_claude(no), "{no}");
    }
}

/// Run alone with `--ignored`: every core is busy, and the gaps are printed.
#[test]
#[ignore = "measures under load"]
fn the_repeat_under_load() {
    let stop = Arc::new(std::sync::atomic::AtomicBool::new(false));
    let cores = std::thread::available_parallelism().unwrap().get() * 2;
    let busy: Vec<_> = (0..cores)
        .map(|_| {
            let stop = stop.clone();
            std::thread::spawn(move || {
                let mut n = 0u64;
                while !stop.load(std::sync::atomic::Ordering::Relaxed) {
                    n = std::hint::black_box(n.wrapping_mul(31) + 7);
                }
            })
        })
        .collect();
    let pane = pane("listen");
    let held = pane.hold(false, PACE);
    std::thread::sleep(Duration::from_secs(20));
    pane.voice.stop();
    pane.ended(&held, VoiceEnd::Stopped);
    stop.store(true, std::sync::atomic::Ordering::Relaxed);
    busy.into_iter().for_each(|thread| thread.join().unwrap());
    let (count, gap) = longest_gap(&pane);
    println!("{cores} busy threads: {count} presses, longest gap {gap:.1} ms");
    assert!(gap < 120.0);
}
