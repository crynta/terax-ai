use super::*;

#[test]
fn cancellable_wsl_command_reports_unconfirmed_guest_termination() {
    let cancelled = || Err(io::Error::new(io::ErrorKind::Interrupted, "turn cancelled"));
    assert_eq!(
        shell_output(cancelled(), true).err().as_deref(),
        Some("turn cancelled; the WSL workload may still be running")
    );
    assert_eq!(
        shell_output(cancelled(), false).err().as_deref(),
        Some("turn cancelled")
    );
}

#[test]
fn wsl_timeout_preserves_command_output_and_reports_unconfirmed_guest_termination() {
    let timed_out = || {
        Ok(capture::Captured {
            stdout: b"partial output".to_vec(),
            stderr: b"command stderr".to_vec(),
            timed_out: true,
            ..Default::default()
        })
    };
    let output = shell_output(timed_out(), true).unwrap();
    assert!(output.timed_out);
    assert_eq!(output.stdout, "partial output");
    assert_eq!(
        output.stderr,
        "command stderr\nCommand timed out; the WSL workload may still be running."
    );
    assert_eq!(
        shell_output(timed_out(), false).unwrap().stderr,
        "command stderr"
    );
}
