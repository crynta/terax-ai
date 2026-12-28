use super::*;
use crate::modules::pty::PtyState;
use std::path::Path;
use std::sync::mpsc as std_mpsc;

const LIMIT: Duration = Duration::from_secs(10);

async fn until(condition: impl Fn() -> bool) {
    tokio::time::timeout(LIMIT, async {
        while !condition() {
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
    })
    .await
    .expect("pane lifetime fixture timed out");
}

#[cfg(windows)]
fn command(dir: &Path) -> CommandBuilder {
    std::fs::write(
        dir.join("shell.cmd"),
        "@echo off\r\n>ready echo ready\r\nset /p start=\r\n\"%ComSpec%\" /d /q /c worker.cmd\r\n",
    )
    .unwrap();
    std::fs::write(
        dir.join("worker.cmd"),
        "@echo off\r\n(\r\n>running echo running\r\nset /p finish=\r\n) >held\r\n",
    )
    .unwrap();
    let root = std::env::var_os("SystemRoot").unwrap();
    let system = Path::new(&root).join("System32");
    let interpreter = system.join("cmd.exe");
    assert!(interpreter.is_absolute());
    let mut cmd = CommandBuilder::new(&interpreter);
    cmd.env_clear();
    cmd.env("SystemRoot", root);
    cmd.env("ComSpec", interpreter);
    cmd.env("PATH", system);
    for key in ["TEMP", "TMP", "USERPROFILE"] {
        cmd.env(key, dir);
    }
    cmd.cwd(dir);
    cmd.args(["/d", "/q", "/c", "shell.cmd"]);
    cmd
}

#[cfg(windows)]
fn worker_holds_file(dir: &Path) -> std::io::Result<bool> {
    use std::os::windows::fs::OpenOptionsExt;
    use windows_sys::Win32::Foundation::ERROR_SHARING_VIOLATION;

    match std::fs::OpenOptions::new()
        .read(true)
        .share_mode(0)
        .open(dir.join("held"))
    {
        Ok(_) => Ok(false),
        Err(error) if error.raw_os_error() == Some(ERROR_SHARING_VIOLATION as i32) => Ok(true),
        Err(error) => Err(error),
    }
}

#[cfg(target_os = "macos")]
fn command(dir: &Path) -> CommandBuilder {
    let mut cmd = CommandBuilder::new("/bin/bash");
    cmd.env_clear();
    cmd.cwd(dir);
    cmd.args([
        "--noprofile",
        "--norc",
        "-c",
        r#"
        : > ready
        read -r -t 45 start || exit 2
        ( : > running; read -r -t 45 finish )
        exit $?
    "#,
    ]);
    cmd
}

#[cfg(target_os = "macos")]
#[derive(Debug)]
struct NoSignals;

#[cfg(target_os = "macos")]
impl ChildKiller for NoSignals {
    fn kill(&mut self) -> std::io::Result<()> {
        Ok(())
    }

    fn clone_killer(&self) -> Box<dyn ChildKiller + Send + Sync> {
        Box::new(Self)
    }
}

#[tokio::test]
async fn retained_pane_target_outlives_the_child_but_does_not_pin_the_session() {
    let dir = tempfile::tempdir().unwrap();
    let state = Arc::new(PtyState::default());
    let owner = Arc::<str>::from("main");
    let (done, reaped) = std_mpsc::channel();
    state
        .begin_open(1, owner.clone(), Some(7), || true)
        .unwrap();
    let registry = state.clone();
    let host = Host {
        id: 1,
        owner,
        hub: state.hub.clone(),
        class: PresentationClass::Hidden,
        signal: Arc::new(|_| {}),
        title: Box::new(|_| {}),
        notify: Arc::new(|_| {}),
        pane_id: Some(7),
        link: AgentLink::new(),
        close_agent: None,
        commit_open: Some(Box::new(move |session| {
            #[cfg(target_os = "macos")]
            {
                *session.killer.lock().unwrap() = Box::new(NoSignals);
            }
            registry.finish_open(1, session, || {})
        })),
        reap: Box::new(move || {
            let _ = done.send(());
        }),
        colors: None,
        #[cfg(feature = "native-vt")]
        native: None,
    };
    let session = spawn_with(host, PtySize::default(), || Ok(command(dir.path()))).unwrap();
    let weak = Arc::downgrade(&session);
    let target = state.pane_target(7, Some(1)).unwrap();
    assert!(Arc::ptr_eq(&target.link, &session.link));
    until(|| dir.path().join("ready").exists()).await;
    #[cfg(target_os = "macos")]
    assert!(!state.pane_has_process("main", 7));

    let (stop, _) = watch::channel(false);
    let send = |owner: &'static str| {
        tokio::time::timeout(
            LIMIT,
            state.write_owned(owner, 7, target.pty_id, b"go\r".to_vec(), stop.subscribe()),
        )
    };
    assert!(send("other").await.unwrap().is_err());
    send("main").await.unwrap().unwrap();
    until(|| dir.path().join("running").exists()).await;
    assert!(session.output.exit_deadline().is_none());
    #[cfg(windows)]
    {
        let session = session.clone();
        let path = dir.path().to_owned();
        let released = tokio::task::spawn_blocking(move || {
            let job = session
                ._job
                .as_ref()
                .expect("ConPTY shell must be enrolled");
            let master = session.master.lock().unwrap();
            if master.is_none() || !worker_holds_file(&path)? {
                return Err(std::io::Error::other(
                    "worker exited before job termination",
                ));
            }
            job.terminate();
            let start = std::time::Instant::now();
            while worker_holds_file(&path)? {
                if start.elapsed() >= LIMIT {
                    return Ok(false);
                }
                std::thread::sleep(Duration::from_millis(10));
            }
            Ok(true)
        })
        .await
        .unwrap()
        .unwrap();
        assert!(released, "worker still held its file with ConPTY open");
    }
    #[cfg(target_os = "macos")]
    {
        assert!(state.pane_has_process("main", 7));
        assert!(!state.pane_has_process("other", 7));
        send("main").await.unwrap().unwrap();
    }

    until(|| session.output.exit_deadline().is_some()).await;
    assert!(!session.finished.load(Ordering::Acquire));
    assert!(state.pane_target(7, Some(target.pty_id)).is_some());
    drop(state.take(target.pty_id).unwrap());
    assert!(state.pane_target(7, Some(target.pty_id)).is_none());
    session.close_output();
    reaped.recv_timeout(LIMIT).unwrap();
    #[cfg(target_os = "macos")]
    assert_eq!(session.output.summary().exit_code, Some(0));
    #[cfg(windows)]
    assert_eq!(session.output.summary().exit_code, Some(1));
    drop_session(session);
    assert!(weak.upgrade().is_none());
    assert_eq!(&*target.owner, "main");
    assert_eq!(stop.receiver_count(), 0);
}
