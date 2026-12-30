use super::*;
use std::process::{Command, Stdio};

#[test]
fn preflight_matches_tauris_data_folder() {
    use tauri::utils::config::AppDirectoriesOverride;
    let temp = tempfile::tempdir().unwrap();
    for override_path in [
        None,
        Some(AppDirectoriesOverride::Root(temp.path().into())),
        Some(AppDirectoriesOverride::Root(
            "$DATA/app.crynta.terax.test/agents-v010".into(),
        )),
    ] {
        let mut context = tauri::test::mock_context(tauri::test::noop_assets());
        context.config_mut().identifier = "app.crynta.terax.test".into();
        context.config_mut().app.app_directories_override = override_path;
        let dir = data_dir(context.config()).unwrap();
        let app = tauri::test::mock_builder().build(context).unwrap();
        assert_eq!(dir, app.path().app_data_dir().unwrap());
    }
}

#[test]
fn a_development_build_never_shares_the_installed_apps_folder() {
    let mut context: tauri::Context<tauri::test::MockRuntime> =
        tauri::test::mock_context(tauri::test::noop_assets());
    let config = context.config_mut();
    config.identifier = RELEASE.into();
    let installed = data_dir(config).unwrap();
    development(config);
    assert_eq!(config.identifier, "app.crynta.terax.dev");
    assert_ne!(data_dir(config).unwrap(), installed);
    // Previews and test builds already have their own.
    config.identifier = "app.crynta.terax.preview".into();
    development(config);
    assert_eq!(config.identifier, "app.crynta.terax.preview");
}

#[test]
fn only_existing_canonical_targets_reach_the_inbox() {
    let temp = tempfile::tempdir().unwrap();
    let file = temp.path().join("a file.txt");
    std::fs::write(&file, []).unwrap();
    let path = crate::fs::to_canon(file.canonicalize().unwrap());
    let dir = crate::fs::to_canon(temp.path().canonicalize().unwrap());
    let document = || LaunchTarget {
        files: vec![path.clone()],
        ..Default::default()
    };
    assert_eq!(checked_target(document()).unwrap().dir.as_ref(), Some(&dir));
    assert!(checked_target(LaunchTarget {
        dir: Some(path.clone()),
        ..Default::default()
    })
    .is_none());
    assert!(checked_target(LaunchTarget {
        dir: Some(".".into()),
        ..Default::default()
    })
    .is_none());
    std::fs::remove_file(file).unwrap();
    assert!(checked_target(document()).is_none());
}

#[test]
fn opened_focus_links_survive_a_handoff_with_or_without_documents() {
    let url = |raw| tauri::Url::parse(raw).unwrap();
    let focus = url("terax://focus?tty=ttys004&ignored=private");
    let mut target = crate::opened_targets(vec![
        focus.clone(),
        url("terax://focus?tty=../bad"),
        url("terax://run?tty=ttys005"),
    ]);
    let bytes = serde_json::to_string(&target).unwrap();
    assert!(!bytes.contains("private"));
    let checked = checked_target(serde_json::from_str(&bytes).unwrap()).unwrap();
    assert_eq!(checked.focus_ttys, ["/dev/ttys004"]);
    assert!(checked.files.is_empty());
    assert_eq!(checked.dir, None);
    target.focus_ttys.push("/dev/../bad".into());
    assert!(checked_target(target).is_none());

    let file = tempfile::NamedTempFile::new().unwrap();
    let file_url = tauri::Url::from_file_path(file.path()).unwrap();
    let mixed = crate::opened_targets(vec![file_url, focus]);
    let checked = checked_target(mixed).unwrap();
    assert_eq!(checked.focus_ttys, ["/dev/ttys004"]);
    assert_eq!(
        checked.files,
        [crate::fs::to_canon(file.path().canonicalize().unwrap())]
    );
}

#[test]
fn stale_focus_links_are_acknowledged_without_raising_the_window() {
    let links = ["/dev/ttys004".to_string(), "/dev/ttys007".to_string()];
    let mut tried = Vec::new();
    assert!(dispatch_activation(
        false,
        &links,
        || panic!("a focus-only request must wait for a matching pane"),
        || true,
        |tty| tried.push(tty.to_owned()),
    ));
    assert_eq!(tried, links);
    // Ordinary activation and opening a file still require a responsive window.
    assert!(!dispatch_activation(
        false,
        &[],
        || false,
        || unreachable!(),
        |_| unreachable!()
    ));
    assert!(!dispatch_activation(
        true,
        &links,
        || false,
        || unreachable!(),
        |_| unreachable!()
    ));
}

#[test]
fn opening_a_file_does_not_wait_for_the_focus_link() {
    let links = ["/dev/ttys004".to_string()];
    let (tx, rx) = std::sync::mpsc::sync_channel(1);
    let mut tried = Vec::new();
    assert!(dispatch_activation(
        true,
        &links,
        || true,
        || tx.send(()).is_ok(),
        |tty| {
            rx.try_recv()
                .expect("activation must already be acknowledged");
            tried.push(tty.to_owned());
        }
    ));
    assert_eq!(tried, links);
    assert!(!dispatch_activation(
        true,
        &links,
        || true,
        || false,
        |_| panic!("a timed-out launch must not move focus")
    ));
}

#[test]
fn ordinary_launches_keep_the_original_wire_format() {
    let original = r#"{"dir":null,"files":[]}"#;
    let target: LaunchTarget = serde_json::from_str(original).unwrap();
    assert_eq!(serde_json::to_string(&target).unwrap(), original);
    assert!(checked_target(target).unwrap().focus_ttys.is_empty());
}

#[test]
fn launch_handoff_is_private_and_checks_the_reply() {
    use std::net::TcpListener;
    let dir = tempfile::tempdir().unwrap();
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let ticket = ControlDescriptor {
        address: listener.local_addr().unwrap().to_string(),
        pid: std::process::id(),
        protocol: PROTOCOL_VERSION,
        token: format!("{}{}", "a".repeat(32), "b".repeat(32)),
        app_version: "test".into(),
    };
    let target = LaunchTarget {
        dir: Some("/a folder".into()),
        files: vec!["/a folder/a.txt".into()],
        focus_ttys: vec!["/dev/ttys012".into()],
    };
    let mut attempt = launch_attempts(dir.path(), &target);
    assert!(!attempt());
    std::fs::write(
        dir.path().join(ENDPOINT),
        serde_json::to_vec(&ticket).unwrap(),
    )
    .unwrap();
    std::thread::scope(|s| {
        s.spawn(|| {
            let mut first_id = None;
            for attempt in 0..3 {
                let (mut stream, _) = listener.accept().unwrap();
                let mut bytes = Vec::new();
                BufReader::new(&stream)
                    .read_until(b'\n', &mut bytes)
                    .unwrap();
                let request: ControlRequest = serde_json::from_slice(&bytes).unwrap();
                assert_eq!(
                    first_id.get_or_insert_with(|| request.id.clone()),
                    &request.id
                );
                assert_eq!(request.method, METHOD);
                assert_eq!(request.token, "a".repeat(32));
                assert!(request.params.is_null());
                if attempt == 0 {
                    stream.write_all(&[0; 32]).unwrap();
                    assert_eq!(stream.read(&mut [0]).unwrap(), 0);
                    continue;
                }
                assert_eq!(receive(&mut stream, &[b'b'; 32]).unwrap(), target);
                let id = if attempt == 2 {
                    request.id
                } else {
                    "wrong".into()
                };
                writeln!(
                    stream,
                    "{}",
                    serde_json::to_string(&ControlResponse::success(id, serde_json::Value::Null))
                        .unwrap()
                )
                .unwrap();
            }
        });
        assert!(!attempt());
        assert!(!attempt());
        assert!(attempt());
    });
}

// Only the unit-test binary runs. The winner holds its file until killed.
#[test]
fn contender() {
    let Some(path) = std::env::var_os("TERAX_TEST_CONTENDER") else {
        return;
    };
    let path = PathBuf::from(path);
    let id = std::process::id().to_string();
    std::fs::write(path.join(format!("{id}.ready")), []).unwrap();
    wait_for(|| path.join("go").exists());
    let lock = try_claim(&path).unwrap();
    std::fs::write(
        path.join(&id),
        if lock.is_some() { "owner" } else { "busy" },
    )
    .unwrap();
    if lock.is_some() {
        std::thread::sleep(Duration::from_secs(30));
    }
}

fn wait_for(mut ready: impl FnMut() -> bool) {
    let deadline = Instant::now() + Duration::from_secs(10);
    while !ready() {
        assert!(Instant::now() < deadline, "timed out waiting for contender");
        std::thread::sleep(Duration::from_millis(10));
    }
}

#[test]
fn processes_race_then_killed_holder_releases_the_same_file() {
    let root = tempfile::tempdir().unwrap();
    let dir = root.path();
    let spawn = || {
        Command::new(std::env::current_exe().unwrap())
            .args(["--exact", "instance::tests::contender"])
            .env("TERAX_TEST_CONTENDER", dir)
            .stdout(Stdio::null())
            .spawn()
            .unwrap()
    };
    let mut children = [spawn(), spawn()];
    wait_for(|| {
        children
            .iter()
            .all(|c| dir.join(format!("{}.ready", c.id())).exists())
    });
    std::fs::write(dir.join("go"), []).unwrap();
    let result = |pid: u32| std::fs::read_to_string(dir.join(pid.to_string())).unwrap_or_default();
    wait_for(|| children.iter().all(|c| !result(c.id()).is_empty()));
    let [a, b] = &mut children;
    let (owner, loser) = if result(a.id()) == "owner" {
        (a, b)
    } else {
        (b, a)
    };
    assert_eq!(result(owner.id()), "owner");
    assert_eq!(result(loser.id()), "busy");
    assert!(loser.wait().unwrap().success());
    assert!(try_claim(dir).unwrap().is_none());
    let _independent = try_claim(&dir.join("other")).unwrap().unwrap();
    owner.kill().unwrap();
    owner.wait().unwrap();
    assert!(dir.join(LOCK).is_file());
    assert!(try_claim(dir).unwrap().is_some());
}

#[test]
fn busy_owner_times_out_and_quitting_owner_can_be_replaced() {
    let dir = tempfile::tempdir().unwrap();
    let owner = try_claim(dir.path()).unwrap().unwrap();
    assert!(matches!(
        decide(dir.path(), Duration::from_millis(60), || false),
        Decision::Busy
    ));
    assert!(matches!(
        decide(dir.path(), Duration::from_secs(1), || true),
        Decision::Forwarded
    ));
    std::thread::scope(|s| {
        s.spawn(move || {
            std::thread::sleep(Duration::from_millis(80));
            drop(owner);
        });
        assert!(matches!(
            decide(dir.path(), Duration::from_secs(2), || false),
            Decision::Owner(Some(_))
        ));
    });
}

#[test]
fn a_folder_that_cannot_be_locked_still_starts() {
    let dir = tempfile::tempdir().unwrap();
    // A link is never followed. Windows cannot open a folder as a file.
    #[cfg(unix)]
    std::os::unix::fs::symlink("elsewhere", dir.path().join(LOCK)).unwrap();
    #[cfg(not(unix))]
    std::fs::create_dir(dir.path().join(LOCK)).unwrap();
    assert!(try_claim(dir.path()).is_err());
    assert!(!dir.path().join("elsewhere").exists());
    assert!(matches!(
        decide(dir.path(), Duration::ZERO, || false),
        Decision::Owner(None)
    ));
    // Unless a copy that is already running answers.
    assert!(matches!(
        decide(dir.path(), Duration::ZERO, || true),
        Decision::Forwarded
    ));
}

#[cfg(unix)]
#[test]
fn a_lock_file_without_write_access_still_keeps_a_second_copy_out() {
    use std::os::unix::fs::PermissionsExt;
    let dir = tempfile::tempdir().unwrap();
    let owner = try_claim(dir.path()).unwrap().unwrap();
    std::fs::set_permissions(dir.path().join(LOCK), PermissionsExt::from_mode(0o400)).unwrap();
    assert!(try_claim(dir.path()).unwrap().is_none());
    drop(owner);
    assert!(try_claim(dir.path()).unwrap().is_some());
}
