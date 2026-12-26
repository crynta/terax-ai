use super::launch::Launch;
use portable_pty::CommandBuilder;
use std::io::{self, IsTerminal, Read, Write};
use std::path::Path;

pub(super) const TYPED: &[u8] =
    b"ssh-fixture --exact modules::pty::ssh::fixture::client --ignored --nocapture\r";

pub(super) fn command(dir: &Path, scenario: &str) -> Launch {
    if scenario != "typed" {
        return super::launch::tests::direct_command(dir, scenario);
    }
    let binary = std::env::current_exe().unwrap();
    let local = dir.join(format!("ssh-fixture{}", std::env::consts::EXE_SUFFIX));
    #[cfg(unix)]
    std::os::unix::fs::symlink(&binary, &local).unwrap();
    #[cfg(windows)]
    if std::fs::hard_link(&binary, &local).is_err() {
        std::fs::copy(&binary, local).unwrap();
    }
    #[cfg(windows)]
    let mut cmd = {
        let path = std::path::PathBuf::from(std::env::var_os("SystemRoot").unwrap())
            .join("System32")
            .join("cmd.exe");
        assert!(path.is_absolute());
        let mut cmd = CommandBuilder::new(path);
        cmd.args(["/d", "/q"]);
        cmd
    };
    #[cfg(unix)]
    let mut cmd = {
        let mut cmd = CommandBuilder::new("/bin/sh");
        cmd.arg("-i");
        cmd
    };
    cmd.env_clear();
    cmd.env("PATH", dir);
    cmd.env("SHELL_PROOF", "retained");
    #[cfg(windows)]
    cmd.env("PATHEXT", ".EXE");
    cmd.cwd(dir);
    cmd.env("HOME", dir);
    cmd.env("TERM", "xterm-256color");
    cmd.env("PTY_FIXTURE", scenario);
    #[cfg(windows)]
    {
        cmd.env("SystemRoot", std::env::var_os("SystemRoot").unwrap());
        cmd.env("USERPROFILE", dir);
    }
    Launch::shell(cmd)
}

fn emit(message: &str) {
    print!("\r\n{message}\r\n");
    io::stdout().flush().unwrap();
}

fn receive(expected: &[u8]) {
    let mut bytes = vec![0; expected.len()];
    io::stdin().read_exact(&mut bytes).unwrap();
    assert!(bytes == expected);
}

#[cfg(unix)]
fn raw_input() {
    unsafe {
        let mut attr = std::mem::zeroed();
        assert_eq!(libc::tcgetattr(libc::STDIN_FILENO, &mut attr), 0);
        libc::cfmakeraw(&mut attr);
        assert_eq!(libc::tcsetattr(libc::STDIN_FILENO, libc::TCSANOW, &attr), 0);
    }
}

#[cfg(windows)]
fn raw_input() {
    use windows_sys::Win32::System::Console::*;
    unsafe {
        let input = GetStdHandle(STD_INPUT_HANDLE);
        let output = GetStdHandle(STD_OUTPUT_HANDLE);
        let mut mode = 0;
        assert_ne!(GetConsoleMode(input, &mut mode), 0);
        mode = (mode & !(ENABLE_ECHO_INPUT | ENABLE_LINE_INPUT)) | ENABLE_VIRTUAL_TERMINAL_INPUT;
        assert_ne!(SetConsoleMode(input, mode), 0);
        assert_ne!(GetConsoleMode(output, &mut mode), 0);
        assert_ne!(
            SetConsoleMode(output, mode | ENABLE_VIRTUAL_TERMINAL_PROCESSING),
            0
        );
    }
}

#[cfg(unix)]
fn size() -> (u16, u16) {
    unsafe {
        let mut size: libc::winsize = std::mem::zeroed();
        assert_eq!(
            libc::ioctl(libc::STDOUT_FILENO, libc::TIOCGWINSZ, &mut size),
            0
        );
        (size.ws_col, size.ws_row)
    }
}

#[cfg(windows)]
fn size() -> (u16, u16) {
    use windows_sys::Win32::System::Console::*;
    unsafe {
        let mut info = std::mem::zeroed();
        assert_ne!(
            GetConsoleScreenBufferInfo(GetStdHandle(STD_OUTPUT_HANDLE), &mut info),
            0
        );
        let rect = info.srWindow;
        (
            (rect.Right - rect.Left + 1) as u16,
            (rect.Bottom - rect.Top + 1) as u16,
        )
    }
}

#[test]
#[ignore = "spawned inside a test PTY"]
fn client() {
    let Ok(scenario) = std::env::var("PTY_FIXTURE") else {
        return;
    };
    assert!(io::stdin().is_terminal() && io::stdout().is_terminal());
    #[cfg(unix)]
    assert_eq!(unsafe { libc::tcgetpgrp(libc::STDIN_FILENO) }, unsafe {
        libc::getpgrp()
    });
    if scenario != "typed" {
        assert!(std::env::var_os("SSH_AUTH_SOCK").is_none());
        assert!(std::env::var_os("SSH_ASKPASS").is_none());
        assert_eq!(std::env::var("SSH_ASKPASS_REQUIRE").as_deref(), Ok("never"));
    }
    match scenario.as_str() {
        "first" => {
            emit("trust-request");
            let mut answer = String::new();
            io::stdin().read_line(&mut answer).unwrap();
            assert!(answer.trim() == "no");
            emit("declined");
        }
        "changed" => emit("host-refused"),
        "failed" => emit("authentication-refused"),
        "stream" => {
            emit("stream-start");
            let chunk = [b'.'; 4096];
            for _ in 0..1024 {
                if io::stdout().write_all(&chunk).is_err() {
                    return;
                }
            }
        }
        "typed" | "disconnect" => {
            emit("guest-started");
            let mut input = String::new();
            io::stdin().read_line(&mut input).unwrap();
            assert!(input.trim() == "leave");
            emit("disconnected");
        }
        "trusted" => {
            raw_input();
            assert_eq!(size(), (80, 24));
            emit("guest-ready");
            receive("café λ".as_bytes());
            emit("echo-café λ");
            receive(b"r");
            assert_eq!(size(), (96, 31));
            emit("\x1b[?1049h\x1b[2J\x1b[Hfull-screen");
            receive(b"\x1b[A");
            emit("\x1b[?1049lkey-accepted");
            return;
        }
        "slow" => {
            raw_input();
            emit("ready-to-buffer");
            std::thread::sleep(std::time::Duration::from_millis(100));
            for i in 0..32 {
                receive(&[b'A' + i % 26; 1024]);
            }
            emit("input-complete");
            return;
        }
        _ => panic!("unknown fixture"),
    }
    std::process::exit(255);
}
