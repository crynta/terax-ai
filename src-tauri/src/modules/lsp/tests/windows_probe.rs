use super::{lsp_detect, lsp_probe, session, LspDetection, LspState};
use crate::modules::proc::{capture, hide_console};
use std::io::Write;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::{atomic::Ordering, mpsc};
use std::time::Duration;
use std::{env, fs};
use tauri::async_runtime::block_on;
use tauri::ipc::{Channel, InvokeResponseBody};
use tauri::{test, Manager};

const CHILD: &str = "TERAX_TEST_LSP_PROBE";
const BIN: &str = "outils été";
const PROJECT: &str = "projet α";
const SHIM: &str = "@echo off\r\n\
    if not \"%~1\"==\"--stdio\" exit /b 31\r\n\
    if not exist fixture.txt exit /b 32\r\n\
    echo Content-Length: 2\r\n\
    echo(\r\n\
    echo {}\r\n\
    set /p header=\r\n\
    if not \"%header%\"==\"Content-Length: 2\" exit /b 33\r\n\
    exit /b 0\r\n";

#[test]
fn installed_shim_survives_an_editor_reload() {
    if let Some(directory) = env::var_os(CHILD) {
        exercise_probe(Path::new(&directory));
        return;
    }
    let sandbox = tempfile::tempdir().unwrap();
    let root = sandbox.path();
    let bin = root.join(BIN);
    let project = root.join(PROJECT);
    fs::create_dir(&bin).unwrap();
    fs::create_dir(&project).unwrap();
    fs::write(project.join("fixture.txt"), "").unwrap();
    let system = PathBuf::from(env::var_os("SystemRoot").unwrap());
    let mut child = Command::new(env::current_exe().unwrap());
    child
        .args([
            "--exact",
            "modules::lsp::windows_probe::installed_shim_survives_an_editor_reload",
            "--nocapture",
        ])
        .env_clear()
        .env(CHILD, root)
        .env("SystemRoot", &system)
        .env("WINDIR", &system)
        .env("ComSpec", system.join("System32").join("cmd.exe"))
        .env("TEMP", root)
        .env("TMP", root)
        .env("USERPROFILE", root)
        .env("APPDATA", root)
        .env("LOCALAPPDATA", root)
        .env("PATHEXT", ".COM;.EXE;.BAT;.CMD")
        .env("PATH", &bin)
        .current_dir(root)
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    hide_console(&mut child);
    let output = capture::run_with_cancellation(
        &mut child,
        Duration::from_secs(30),
        capture::Limits {
            stdout: 4096,
            stderr: 4096,
            stop_on_stdout_cap: true,
        },
        None,
        Some(&|| false),
    )
    .unwrap();
    assert!(!output.timed_out);
    assert_eq!(
        output.exit_code,
        Some(0),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    assert!(root.join("passed").is_file());
    sandbox.close().unwrap();
}

fn exercise_probe(root: &Path) {
    let bin = root.join(BIN);
    let project = root.join(PROJECT);
    assert_eq!(env::var_os("PATH").unwrap(), bin.as_os_str());
    assert!(root.is_absolute() && project.join("fixture.txt").is_file());
    assert_eq!(
        fs::canonicalize(env::current_dir().unwrap()).unwrap(),
        fs::canonicalize(root).unwrap()
    );
    let mut context = test::mock_context(test::noop_assets());
    context.config_mut().identifier = "app.crynta.terax.lsp-test".into();
    context.config_mut().app.app_directories_override = Some(
        tauri::utils::config::AppDirectoriesOverride::Root(root.join("app")),
    );
    let app = tauri::Builder::<tauri::Wry>::default()
        .any_thread()
        .manage(LspState::default())
        .build(context)
        .unwrap();
    for extension in ["cmd", "bat"] {
        let command = format!("fixture-{extension}");
        let probe = || block_on(lsp_probe(app.handle().clone(), command.clone(), false));
        let detect = || {
            block_on(lsp_detect(
                app.handle().clone(),
                LspDetection::Command(command.clone()),
            ))
        };
        if extension == "cmd" {
            assert!(probe().is_none());
        } else {
            assert!(detect().is_none());
        }
        let shim = bin.join(format!("{command}.{extension}"));
        fs::File::create_new(&shim)
            .unwrap()
            .write_all(SHIM.as_bytes())
            .unwrap();
        let found = if extension == "cmd" {
            block_on(lsp_detect(
                app.handle().clone(),
                LspDetection::Recheck {
                    recheck: command.clone(),
                },
            ))
            .expect("fresh Settings detection")
        } else {
            probe().expect("Settings seeded a miss before the editor first asked")
        };
        assert_eq!(
            fs::canonicalize(&found).unwrap(),
            fs::canonicalize(&shim).unwrap()
        );
        app.state::<LspState>().close_window("main");
        let current = probe().expect("the editor kept a miss after Settings found the shim");
        assert_eq!(current, found);
        exercise_session(
            app.handle(),
            Path::new(&current),
            &project,
            extension == "bat",
        );
        fs::remove_file(&shim).unwrap();
        assert!(detect().is_none());
        assert!(probe().is_none());
    }
    fs::File::create_new(root.join("passed")).unwrap();
}

fn exercise_session(app: &tauri::AppHandle, shim: &Path, root: &Path, cancel: bool) {
    let state = app.state::<LspState>();
    let id = state.next_id.fetch_add(1, Ordering::Relaxed);
    state.reserve(id, "main".into(), None).unwrap();
    let (ready, messages) = mpsc::channel();
    let (closed, exits) = mpsc::channel();
    let session = session::spawn(
        id,
        app.clone(),
        shim,
        &["--stdio".into()],
        &Default::default(),
        root,
        None,
        Channel::new(move |body| {
            ready.send(body).unwrap();
            Ok(())
        }),
        Channel::new(move |body| {
            closed.send(body).unwrap();
            Ok(())
        }),
    )
    .unwrap();
    state.publish(id, session);
    let timeout = Duration::from_secs(5);
    assert!(
        matches!(messages.recv_timeout(timeout).unwrap(), InvokeResponseBody::Raw(body) if body == b"{}")
    );
    let session = state.session("main", id).unwrap().unwrap();
    if cancel {
        state.close_window("main");
        assert!(state.session("main", id).unwrap().is_none());
    } else {
        session.write_message("{}").unwrap();
    }
    let exit = exits
        .recv_timeout(timeout)
        .unwrap()
        .deserialize::<serde_json::Value>()
        .unwrap();
    if !cancel {
        assert_eq!(exit["code"], 0);
    }
    assert!(state.sessions.read().unwrap().is_empty());
}
