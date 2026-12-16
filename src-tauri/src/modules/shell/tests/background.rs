use super::*;
use std::path::Path;
use std::time::{Duration, Instant};

fn wait_until(mut ready: impl FnMut() -> bool) {
    let deadline = Instant::now() + Duration::from_secs(4);
    while !ready() {
        assert!(
            Instant::now() < deadline,
            "background job did not reach expected state"
        );
        thread::sleep(Duration::from_millis(10));
    }
}

fn spawn_in(dir: &Path, command: &str) -> Arc<BackgroundProc> {
    spawn(
        command.into(),
        Some(dir.to_string_lossy().into_owned()),
        WorkspaceEnv::Local,
    )
    .unwrap()
}

#[test]
fn explicit_stop_kills_descendants_and_keeps_logs() {
    let dir = tempfile::tempdir().unwrap();
    let job = spawn_in(
        dir.path(),
        "(printf ready; sleep 2; printf leaked > leaked) & wait",
    );
    wait_until(|| job.read_logs(0).bytes == "ready");

    job.kill();
    wait_until(|| job.read_logs(0).exited);
    assert_eq!(job.read_logs(0).bytes, "ready");
    thread::sleep(Duration::from_millis(2200));
    assert!(!dir.path().join("leaked").exists());
}

#[test]
fn background_logs_are_available_after_normal_exit() {
    let dir = tempfile::tempdir().unwrap();
    let job = spawn_in(dir.path(), "printf final-output; exit 3");

    wait_until(|| job.read_logs(0).exited);
    let logs = job.read_logs(0);
    assert_eq!(logs.exit_code, Some(3));
    assert_eq!(logs.bytes, "final-output");
}
