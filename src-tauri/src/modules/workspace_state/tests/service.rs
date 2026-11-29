use super::*;
use terax_state::workspace::TabKind;

fn session(path: PathBuf) -> Session {
    let mut model = Workspace::new();
    persistence::boot_workspace(
        &mut model,
        BootOptions {
            explicit_launch_dir: Some("/launch".into()),
            launch_dir: None,
            home: None,
            restored_home: None,
            default_env: WorkspaceEnv::Local,
            now: 1.0,
        },
    )
    .unwrap();
    Session {
        model,
        path,
        pending_plan: None,
        generation: 1,
        saved: 0,
        deadline: Instant::now(),
        scheduled: false,
    }
}

#[test]
fn cli_files_open_after_restore_pin_and_dedupe_in_arrival_order() {
    let mut session = session("unused".into());
    let files = ["/launch/main.rs".to_owned(), "/launch/GUIDE.MDX".into()];
    open_files(&mut session.model, &files).unwrap();
    open_files(&mut session.model, &files).unwrap();
    let space = &session.model.spaces()[0];
    assert_eq!(space.tabs.len(), 3);
    assert!(
        matches!(&space.tabs[1].kind, TabKind::Editor { path, preview: false, .. } if path == &files[0])
    );
    assert!(matches!(&space.tabs[2].kind, TabKind::Markdown { path, .. } if path == &files[1]));
    assert_eq!(space.active_tab_id, Some(space.tabs[2].id));
}

#[test]
fn failed_flush_remains_retryable_and_replaces_the_previous_generation() {
    let temp = tempfile::tempdir().unwrap();
    let parent = temp.path().join("blocked");
    let path = parent.join(WORKSPACE_STORE_NAME);
    let service = WorkspaceService::default();
    *service.0.session.lock().unwrap() = Some(session(path.clone()));
    std::fs::write(&parent, "occupied").unwrap();
    assert!(service.flush().is_err());
    assert_eq!(service.0.session.lock().unwrap().as_ref().unwrap().saved, 0);
    std::fs::remove_file(parent).unwrap();
    service.flush().unwrap();
    service
        .with_session(|s| {
            open_files(&mut s.model, &["/launch/main.rs".into()])?;
            s.generation += 1;
            Ok(())
        })
        .unwrap();
    service.flush().unwrap();
    let restored = persistence::load_workspace(&std::fs::read(path).unwrap()).unwrap();
    assert_eq!(restored.spaces()[0].tabs.len(), 2);
    assert_eq!(service.0.session.lock().unwrap().as_ref().unwrap().saved, 2);
}

#[test]
fn a_burst_saves_the_latest_generation_and_goes_idle() {
    let temp = tempfile::tempdir().unwrap();
    let path = temp.path().join(WORKSPACE_STORE_NAME);
    let service = WorkspaceService::default();
    *service.0.session.lock().unwrap() = Some(session(path.clone()));
    service
        .with_session(|s| {
            service.changed(s);
            open_files(&mut s.model, &["/launch/notes.md".into()])?;
            service.changed(s);
            assert!(s.scheduled);
            assert!(!path.exists());
            Ok(())
        })
        .unwrap();
    let timeout = Instant::now() + DEBOUNCE + Duration::from_secs(10);
    loop {
        let saved = service
            .with_session(|s| Ok(!s.scheduled && s.saved == s.generation))
            .unwrap();
        if saved {
            break;
        }
        assert!(Instant::now() < timeout, "debounced save did not complete");
        std::thread::sleep(Duration::from_millis(25));
    }
    let restored = persistence::load_workspace(&std::fs::read(path).unwrap()).unwrap();
    assert!(
        matches!(&restored.spaces()[0].tabs[1].kind, TabKind::Markdown { path, .. } if path == "/launch/notes.md")
    );
}
