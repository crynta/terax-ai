//! Bounded one-shot process runner shared by the shell tool and git.
//!
//! Costs two short-lived reader threads per call (the old runners used four)
//! and never waits on a pipe that a surviving grandchild keeps open: output is
//! collected with a grace deadline once the child is gone.

use std::io::{self, Read};
use std::process::Command;
use std::sync::{mpsc, Arc, Mutex};
use std::thread;
use std::time::{Duration, Instant};

use shared_child::SharedChild;

use super::group::ProcessGroup;

const READER_STACK: usize = 128 * 1024;
const READ_CHUNK: usize = 16 * 1024;
/// How long output may keep arriving after a child exited normally. A
/// backgrounded grandchild (`cmd &`) inherits the pipes and would otherwise
/// pin the caller until it exits.
const EXITED_DRAIN_GRACE: Duration = Duration::from_millis(750);
const CANCEL_POLL: Duration = Duration::from_millis(50);
const KILLED_DRAIN_GRACE: Duration = Duration::from_millis(500);

#[derive(Clone, Copy)]
pub struct Limits {
    pub stdout: usize,
    pub stderr: usize,
    /// Kill the child as soon as stdout passes its cap instead of letting it
    /// run on for output nobody will read.
    pub stop_on_stdout_cap: bool,
}

#[derive(Debug, Default)]
pub struct Captured {
    pub stdout: Vec<u8>,
    pub stderr: Vec<u8>,
    pub stdout_truncated: bool,
    pub(crate) stdout_eof: bool,
    pub stderr_truncated: bool,
    pub exit_code: Option<i32>,
    pub timed_out: bool,
}

#[derive(Default)]
struct Drained {
    bytes: Vec<u8>,
    truncated: bool,
    eof: bool,
}

struct Reader {
    shared: Arc<Mutex<Drained>>,
    done: mpsc::Receiver<()>,
}

/// Keeps reading past the cap so the child never blocks on a full pipe, unless
/// `on_cap` is given, which is called once when the cap is first exceeded.
fn drain<R: Read>(
    mut reader: R,
    cap: usize,
    shared: &Mutex<Drained>,
    mut on_cap: Option<Box<dyn FnOnce() + Send>>,
) {
    let mut buf = [0u8; READ_CHUNK];
    loop {
        match reader.read(&mut buf) {
            Ok(0) => {
                shared.lock().unwrap_or_else(|e| e.into_inner()).eof = true;
                break;
            }
            Err(error) if error.kind() == io::ErrorKind::Interrupted => continue,
            Err(_) => break,
            Ok(n) => {
                let mut out = shared.lock().unwrap_or_else(|e| e.into_inner());
                let take = cap.saturating_sub(out.bytes.len()).min(n);
                out.bytes.extend_from_slice(&buf[..take]);
                if take < n {
                    let first = !out.truncated;
                    out.truncated = true;
                    drop(out);
                    if let (true, Some(stop)) = (first, on_cap.take()) {
                        stop();
                    }
                }
            }
        }
    }
}

fn spawn_reader<R: Read + Send + 'static>(
    name: &'static str,
    reader: R,
    cap: usize,
    on_cap: Option<Box<dyn FnOnce() + Send>>,
) -> io::Result<Reader> {
    let shared = Arc::new(Mutex::new(Drained::default()));
    let (tx, done) = mpsc::channel();
    let writer = shared.clone();
    thread::Builder::new()
        .name(name.into())
        .stack_size(READER_STACK)
        .spawn(move || {
            drain(reader, cap, &writer, on_cap);
            let _ = tx.send(());
        })?;
    Ok(Reader { shared, done })
}

/// Waits for EOF up to `grace`, then returns whatever has arrived. The reader
/// stays bounded by `cap` and exits on its own when the pipe finally closes.
fn collect(reader: &Reader, grace: Duration) -> Drained {
    let _ = reader.done.recv_timeout(grace);
    let mut out = std::mem::take(&mut *reader.shared.lock().unwrap_or_else(|e| e.into_inner()));
    out.truncated |= !out.eof;
    out
}

/// `cmd` must already pipe stdout and stderr. Blocks the calling thread, so run
/// it on the blocking pool.
pub fn run(cmd: &mut Command, timeout: Duration, limits: Limits) -> io::Result<Captured> {
    run_with_input(cmd, timeout, limits, None)
}

/// Writes `input` to the child's stdin from a short thread, so the caller never
/// blocks on a child that reads none of it, then closes the pipe.
fn feed_stdin(child: &SharedChild, input: Vec<u8>) -> io::Result<()> {
    use std::io::Write;
    let Some(mut stdin) = child.take_stdin() else {
        return Err(io::Error::other("no stdin pipe"));
    };
    thread::Builder::new()
        .name("terax-cap-in".into())
        .stack_size(READER_STACK)
        .spawn(move || {
            let _ = stdin.write_all(&input);
        })
        .map(|_| ())
}

/// Like `run`, with optional bytes written to the child's stdin (`cmd` must
/// pipe stdin when `input` is given).
pub fn run_with_input(
    cmd: &mut Command,
    timeout: Duration,
    limits: Limits,
    input: Option<Vec<u8>>,
) -> io::Result<Captured> {
    run_with_cancellation(cmd, timeout, limits, input, None)
}

pub(crate) fn run_with_cancellation(
    cmd: &mut Command,
    timeout: Duration,
    limits: Limits,
    input: Option<Vec<u8>>,
    cancelled: Option<&dyn Fn() -> bool>,
) -> io::Result<Captured> {
    let cancellation = || io::Error::new(io::ErrorKind::Interrupted, "turn cancelled");
    if cancelled.is_some_and(|check| check()) {
        return Err(cancellation());
    }

    let group = if cancelled.is_some() {
        Some(Arc::new(ProcessGroup::spawn(cmd)?))
    } else {
        None
    };
    let child = match &group {
        Some(group) => Arc::clone(&group.child),
        None => {
            // A console window would also take the focus from ours.
            super::hide_console(cmd);
            Arc::new(SharedChild::spawn(cmd)?)
        }
    };
    let terminate = || {
        if let Some(group) = &group {
            group.finish()
        } else {
            let _ = child.kill();
            child.wait()
        }
    };
    let fail = |error| {
        let _ = terminate();
        error
    };
    let stdout = child
        .take_stdout()
        .ok_or_else(|| fail(io::Error::other("no stdout pipe")))?;
    let stderr = child
        .take_stderr()
        .ok_or_else(|| fail(io::Error::other("no stderr pipe")))?;
    let on_cap = limits.stop_on_stdout_cap.then(|| {
        let group = group.clone();
        let child = child.clone();
        Box::new(move || {
            if let Some(group) = group {
                group.kill();
            } else {
                let _ = child.kill();
            }
        }) as Box<dyn FnOnce() + Send>
    });
    let stdout_reader =
        spawn_reader("terax-cap-out", stdout, limits.stdout, on_cap).map_err(fail)?;
    let stderr_reader = spawn_reader("terax-cap-err", stderr, limits.stderr, None).map_err(fail)?;
    if let Some(input) = input {
        feed_stdin(&child, input).map_err(fail)?;
    }

    let (out, err, exit_code, timed_out) =
        if let (Some(group), Some(cancelled)) = (&group, cancelled) {
            let deadline = Instant::now() + timeout;
            let exited = loop {
                if cancelled() {
                    return Err(fail(cancellation()));
                }
                let remaining = deadline.saturating_duration_since(Instant::now());
                #[cfg(unix)]
                let exited = group.has_exited(false).map_err(fail)?;
                #[cfg(windows)]
                let exited = child.try_wait().map_err(fail)?.is_some();
                if exited || remaining.is_zero() {
                    break exited;
                }
                thread::sleep(CANCEL_POLL.min(remaining));
            };

            let mut timed_out = !exited;
            if exited {
                // Keep the process group owned until output collection finishes, even
                // after the root shell exits. Apply a single grace to both pipes.
                let drain_deadline = (Instant::now() + EXITED_DRAIN_GRACE).min(deadline);
                for reader in [&stdout_reader, &stderr_reader] {
                    loop {
                        if cancelled() {
                            return Err(fail(cancellation()));
                        }
                        let wait = drain_deadline.saturating_duration_since(Instant::now());
                        match reader.done.recv_timeout(CANCEL_POLL.min(wait)) {
                            Ok(()) | Err(mpsc::RecvTimeoutError::Disconnected) => break,
                            Err(mpsc::RecvTimeoutError::Timeout) if wait.is_zero() => {
                                timed_out = drain_deadline == deadline;
                                break;
                            }
                            Err(mpsc::RecvTimeoutError::Timeout) => {}
                        }
                    }
                }
            }
            if cancelled() {
                return Err(fail(cancellation()));
            }
            let status = group.finish()?;
            let grace = if !exited {
                KILLED_DRAIN_GRACE
            } else {
                Duration::ZERO
            };
            (
                collect(&stdout_reader, grace),
                collect(&stderr_reader, grace),
                if timed_out { None } else { status.code() },
                timed_out,
            )
        } else {
            let (exit_code, timed_out) = match child.wait_timeout(timeout).map_err(fail)? {
                Some(status) => (status.code(), false),
                None => {
                    let _ = terminate();
                    (None, true)
                }
            };
            let grace = if timed_out {
                KILLED_DRAIN_GRACE
            } else {
                EXITED_DRAIN_GRACE
            };
            (
                collect(&stdout_reader, grace),
                collect(&stderr_reader, grace),
                exit_code,
                timed_out,
            )
        };
    Ok(Captured {
        stdout: out.bytes,
        stderr: err.bytes,
        stdout_truncated: out.truncated,
        stdout_eof: out.eof,
        stderr_truncated: err.truncated,
        exit_code,
        timed_out,
    })
}

#[cfg(test)]
mod reader_tests {
    use super::*;

    #[test]
    fn incomplete_pipes_are_truncated_even_below_the_byte_cap() {
        struct Broken;
        impl Read for Broken {
            fn read(&mut self, _: &mut [u8]) -> io::Result<usize> {
                Err(io::Error::other("read failed"))
            }
        }

        let reader = spawn_reader("partial", b"A\n".as_slice().chain(Broken), 32, None).unwrap();
        let out = collect(&reader, Duration::from_secs(2));
        assert_eq!(out.bytes, b"A\n");
        assert!(out.truncated);
        assert!(!out.eof);

        let (_tx, done) = mpsc::channel();
        let pending = Reader {
            shared: Arc::default(),
            done,
        };
        let out = collect(&pending, Duration::ZERO);
        assert!(out.truncated && !out.eof);
    }

    #[test]
    fn collecting_after_observing_the_reader_signal_retains_eof() {
        let reader = spawn_reader("complete", b"A\n".as_slice(), 32, None).unwrap();
        reader.done.recv_timeout(Duration::from_secs(2)).unwrap();
        let out = collect(&reader, Duration::ZERO);
        assert_eq!(out.bytes, b"A\n");
        assert!(!out.truncated);
        assert!(out.eof);
    }
}

#[cfg(all(test, unix))]
mod tests {
    use super::*;
    use std::process::Stdio;
    use std::time::Instant;

    fn sh(script: &str) -> Command {
        let mut cmd = Command::new("/bin/sh");
        cmd.arg("-c")
            .arg(script)
            .stdin(Stdio::null())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped());
        cmd
    }

    const LIMITS: Limits = Limits {
        stdout: 1024,
        stderr: 1024,
        stop_on_stdout_cap: false,
    };

    #[test]
    fn captures_both_streams_and_the_exit_code() {
        let out = run(
            &mut sh("printf out; printf err >&2; exit 3"),
            Duration::from_secs(5),
            LIMITS,
        )
        .unwrap();
        assert_eq!(out.stdout, b"out");
        assert_eq!(out.stderr, b"err");
        assert_eq!(out.exit_code, Some(3));
        assert!(!out.timed_out);
    }

    #[test]
    fn caps_each_stream_and_reports_truncation_without_stalling_the_child() {
        let out = run(
            &mut sh("head -c 200000 /dev/zero; head -c 5000 /dev/zero >&2"),
            Duration::from_secs(10),
            LIMITS,
        )
        .unwrap();
        assert_eq!(out.stdout.len(), 1024);
        assert!(out.stdout_truncated);
        assert_eq!(out.stderr.len(), 1024);
        assert!(out.stderr_truncated);
        assert_eq!(out.exit_code, Some(0));
    }

    #[test]
    fn a_child_can_be_stopped_the_moment_it_exceeds_the_stdout_cap() {
        let started = Instant::now();
        let out = run(
            &mut sh("yes | head -c 100000000"),
            Duration::from_secs(30),
            Limits {
                stdout: 4096,
                stderr: 1024,
                stop_on_stdout_cap: true,
            },
        )
        .unwrap();
        assert!(out.stdout_truncated);
        assert_eq!(out.stdout.len(), 4096);
        assert!(!out.timed_out);
        assert!(started.elapsed() < Duration::from_secs(10));
    }

    #[test]
    fn kills_a_child_that_outlives_the_timeout() {
        let started = Instant::now();
        let out = run(&mut sh("sleep 30"), Duration::from_millis(200), LIMITS).unwrap();
        assert!(out.timed_out);
        assert_eq!(out.exit_code, None);
        assert!(started.elapsed() < Duration::from_secs(5));
    }

    #[test]
    fn a_backgrounded_grandchild_holding_the_pipes_does_not_pin_the_caller() {
        let started = Instant::now();
        let out = run(
            &mut sh("printf done; sleep 30 &"),
            Duration::from_secs(10),
            LIMITS,
        )
        .unwrap();
        assert_eq!(out.exit_code, Some(0));
        assert!(!out.timed_out);
        assert_eq!(out.stdout, b"done", "output written before exit is kept");
        assert!(
            started.elapsed() < Duration::from_secs(5),
            "returned after {:?}",
            started.elapsed()
        );
    }

    #[test]
    fn input_reaches_the_child_stdin_and_is_closed() {
        let mut cmd = Command::new("/bin/cat");
        cmd.stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped());
        let payload = vec![b'x'; 300_000];
        let out = run_with_input(
            &mut cmd,
            Duration::from_secs(10),
            Limits {
                stdout: 1_000_000,
                stderr: 1024,
                stop_on_stdout_cap: false,
            },
            Some(payload.clone()),
        )
        .unwrap();
        assert_eq!(out.exit_code, Some(0));
        assert_eq!(out.stdout, payload);
    }

    #[test]
    fn a_child_that_ignores_stdin_does_not_block_the_caller() {
        let mut cmd = sh("exit 0");
        cmd.stdin(Stdio::piped());
        let started = Instant::now();
        let out = run_with_input(
            &mut cmd,
            Duration::from_secs(10),
            LIMITS,
            Some(vec![0u8; 2_000_000]),
        )
        .unwrap();
        assert_eq!(out.exit_code, Some(0));
        assert!(started.elapsed() < Duration::from_secs(5));
    }

    #[test]
    fn spawn_failure_is_an_error() {
        let mut cmd = Command::new("/definitely/not/a/binary");
        cmd.stdout(Stdio::piped()).stderr(Stdio::piped());
        assert!(run(&mut cmd, Duration::from_secs(1), LIMITS).is_err());
    }
}

#[cfg(all(test, unix))]
#[path = "tests/cancellable_capture.rs"]
mod cancellable_capture_tests;

#[cfg(all(test, windows))]
mod windows_tests {
    use super::*;
    use std::process::Stdio;

    const CHILD: &str = "TERAX_TEST_CONSOLE_CHILD";
    const NAME: &str = "modules::proc::capture::windows_tests::a_program_gets_no_console_window";

    /// The window would flash, and take the focus from ours.
    #[test]
    fn a_program_gets_no_console_window() {
        if std::env::var_os(CHILD).is_some() {
            let window = unsafe { windows_sys::Win32::System::Console::GetConsoleWindow() };
            println!("window: {}", !window.is_null());
            return;
        }
        let mut cmd = Command::new(std::env::current_exe().unwrap());
        cmd.args(["--exact", NAME, "--nocapture"])
            .env(CHILD, "1")
            .stdin(Stdio::null())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped());
        let limits = Limits {
            stdout: 64 * 1024,
            stderr: 64 * 1024,
            stop_on_stdout_cap: false,
        };
        let out = run(&mut cmd, Duration::from_secs(60), limits).unwrap();
        let text = String::from_utf8_lossy(&out.stdout);
        assert!(text.contains("window: false"), "{text}");
    }
}
