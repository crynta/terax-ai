use super::*;
use std::process::Stdio;

const LIMITS: Limits = Limits {
    stdout: 1024,
    stderr: 1024,
    stop_on_stdout_cap: false,
};

fn command(dir: &std::path::Path) -> Command {
    let mut cmd = Command::new("/bin/sh");
    cmd.args([
        "-c",
        "(sleep 2; printf leaked > leaked) & printf '%s\n' \"$$\" > shell-pid; exit 0",
    ])
    .current_dir(dir)
    .stdin(Stdio::null())
    .stdout(Stdio::piped())
    .stderr(Stdio::piped());
    cmd
}

#[test]
fn stop_during_output_drain_kills_the_remaining_process_group() {
    let dir = tempfile::tempdir().unwrap();
    let already_observed_exit = std::cell::Cell::new(false);
    let stop_after_shell_exit = || {
        let Ok(pid) = std::fs::read_to_string(dir.path().join("shell-pid")) else {
            return false;
        };
        let Ok(pid) = pid.trim().parse::<libc::id_t>() else {
            return false;
        };
        let mut info: libc::siginfo_t = unsafe { std::mem::zeroed() };
        let rc = unsafe {
            libc::waitid(
                libc::P_PID,
                pid,
                &mut info,
                libc::WEXITED | libc::WNOWAIT | libc::WNOHANG,
            )
        };
        rc == 0 && info.si_signo == libc::SIGCHLD && already_observed_exit.replace(true)
    };
    let result = run_with_cancellation(
        &mut command(dir.path()),
        Duration::from_secs(4),
        LIMITS,
        None,
        Some(&stop_after_shell_exit),
    );
    assert_eq!(result.unwrap_err().kind(), io::ErrorKind::Interrupted);
    thread::sleep(Duration::from_millis(2200));
    assert!(!dir.path().join("leaked").exists());
}

#[test]
fn output_drain_respects_the_command_timeout_after_the_shell_exits() {
    let dir = tempfile::tempdir().unwrap();
    let result = run_with_cancellation(
        &mut command(dir.path()),
        Duration::from_millis(500),
        LIMITS,
        None,
        Some(&|| false),
    )
    .unwrap();
    assert!(result.timed_out);
    assert_eq!(result.exit_code, None);
}
