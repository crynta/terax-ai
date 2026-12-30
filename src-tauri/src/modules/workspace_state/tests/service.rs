use super::*;
use terax_state::workspace::TabKind;

#[cfg(any(target_os = "macos", target_os = "linux"))]
impl WorkspaceService {
    pub(crate) fn for_pty_test(root: &Path) -> (Self, u32) {
        let service = Self::default();
        let mut s = session(root.join(WORKSPACE_STORE_NAME));
        let tab = &s.model.spaces()[0].tabs[0];
        let TabKind::Terminal(t) = &tab.kind else {
            panic!()
        };
        let leaf = t.active_leaf_id;
        s.model
            .apply_pane(
                tab.id,
                PaneAction::SetCwd {
                    leaf_id: leaf,
                    cwd: root.to_str().unwrap().into(),
                },
            )
            .unwrap();
        s.scheduled = true;
        *service.0.session.lock().unwrap() = Some(s);
        (service, leaf)
    }
}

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
        path: Some(path),
        pending_plan: None,
        generation: 1,
        saved: 0,
        deadline: Instant::now(),
        scheduled: false,
        published_diffs: HashSet::new(),
        agent_tabs: Default::default(),
    }
}

#[cfg(unix)]
#[test]
fn disconnected_volumes_keep_their_saved_directories() {
    for root in ["/Volumes", "/media", "/run/media", "/mnt"] {
        let path = format!("{root}/terax-offline-{}/project", std::process::id());
        assert!(!local_drive(Path::new(&path)));
        assert!(!missing_local_directory(&path), "{path}");
    }
    assert!(local_drive(Path::new("/media-projects")));

    // The saved path can reach the same mount through a parent link.
    let temp = tempfile::tempdir().unwrap();
    let alias = temp.path().join("system");
    std::os::unix::fs::symlink("/", &alias).unwrap();
    let path = alias.join(format!("mnt/terax-offline-{}/project", std::process::id()));
    assert!(!missing_local_directory(&fs::to_canon(path)));
}

#[test]
fn only_missing_local_directories_and_files_need_recovery() {
    let dir = tempfile::tempdir().unwrap();
    let saved = dir.path().join("saved");
    let path = fs::to_canon(&saved);
    assert!(missing_local_directory(&path));
    std::fs::create_dir(&saved).unwrap();
    assert!(!missing_local_directory(&path));
    std::fs::remove_dir(&saved).unwrap();
    std::fs::write(&saved, b"file").unwrap();
    assert!(missing_local_directory(&path));
    assert!(missing_local_directory(&fs::to_canon(saved.join("child"))));
    assert!(!missing_local_directory("//offline/share/project"));
    assert!(!missing_local_directory(r"\\offline\share\project"));
    assert!(!missing_local_directory("relative"));
}

#[test]
fn a_disconnected_link_is_not_a_deleted_project() {
    let temp = tempfile::tempdir().unwrap();
    let link = temp.path().join("drive");
    let volume = temp.path().join("offline");
    #[cfg(unix)]
    std::os::unix::fs::symlink(&volume, &link).unwrap();
    #[cfg(windows)]
    if let Err(error) = std::os::windows::fs::symlink_dir(&volume, &link) {
        assert_eq!(error.raw_os_error(), Some(1314), "{error}");
        return;
    }
    assert!(!missing_local_directory(&fs::to_canon(&link)));
    assert!(!missing_local_directory(&fs::to_canon(
        link.join("project")
    )));
}

#[test]
fn restored_working_directory_survives_a_second_launch_only_with_a_valid_home() {
    let temp = tempfile::tempdir().unwrap();
    let project = temp.path().join("old project");
    let home = temp.path().join("maison été");
    let store = temp.path().join(WORKSPACE_STORE_NAME);
    std::fs::create_dir(&project).unwrap();
    let mut model = Workspace::new();
    persistence::boot_workspace(
        &mut model,
        BootOptions {
            explicit_launch_dir: Some(fs::to_canon(&project)),
            ..BootOptions::default()
        },
    )
    .unwrap();
    let saved = persistence::save_workspace(&model).unwrap();
    let (_, repaired) = restore_workspace(&saved, None).unwrap();
    assert!(!repaired);
    std::fs::write(&store, saved).unwrap();
    std::fs::remove_dir(&project).unwrap();

    let restart = |expected: Option<String>| {
        let saved = std::fs::read(&store).unwrap();
        let (mut restored, repaired) =
            restore_workspace(&saved, local_directory(&home).as_deref()).unwrap();
        assert!(repaired);
        persistence::boot_workspace(&mut restored, BootOptions::default()).unwrap();
        let bytes = persistence::save_workspace(&restored).unwrap();
        let reopened = persistence::load_workspace(&bytes).unwrap();
        assert_eq!(reopened.spaces()[0].meta.root, expected);
        assert_eq!(
            persistence::restored_cwds(&reopened),
            expected
                .map(|path| (WorkspaceEnv::Local, path))
                .into_iter()
                .collect::<Vec<_>>()
        );
    };
    restart(None);
    std::fs::write(&home, "not a directory").unwrap();
    restart(None);
    std::fs::remove_file(&home).unwrap();
    std::fs::create_dir(&home).unwrap();
    restart(Some(fs::to_canon(&home)));
    assert!(local_directory(Path::new(".")).is_none());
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

#[cfg(any(target_os = "macos", target_os = "linux"))]
#[test]
fn folder_commit_checks_the_live_leaf_and_preserves_a_newer_prompt() {
    let temp = tempfile::tempdir().unwrap();
    let (service, leaf) = WorkspaceService::for_pty_test(temp.path());
    let stream = StateStream::default();
    let initial = service.pane_folder(leaf).unwrap();
    let replace = |leaf, old, new, live| service.replace_folder(&stream, leaf, old, new, || live);
    assert!(!replace(leaf, Some(&initial), "/closed", false));
    assert!(!replace(u32::MAX, None, "/missing", true));
    assert!(replace(leaf, Some(&initial), "/prompt", true));
    assert!(!replace(leaf, Some(&initial), "/late", true));
    assert_eq!(service.pane_folder(leaf).as_deref(), Some("/prompt"));
    service.flush().unwrap();
    let bytes = std::fs::read(temp.path().join(WORKSPACE_STORE_NAME)).unwrap();
    let saved = persistence::load_workspace(&bytes).unwrap();
    assert_eq!(
        persistence::restored_cwds(&saved),
        [(WorkspaceEnv::Local, "/prompt".into())]
    );
}

#[cfg(any(target_os = "macos", target_os = "linux"))]
#[test]
fn foreground_cwd_of_a_private_pane_stays_out_of_the_store() {
    let temp = tempfile::tempdir().unwrap();
    let (service, _) = WorkspaceService::for_pty_test(temp.path());
    let leaf = service
        .with_session(|s| {
            s.model
                .apply(
                    WorkspaceCommand::OpenTab {
                        space_id: s.model.active_id().unwrap().into(),
                        tab: OpenTab::Terminal {
                            cwd: Some("/start".into()),
                            blocks: false,
                            private: true,
                        },
                        activate: true,
                    },
                    1.0,
                )
                .unwrap();
            Ok(resolve_control_context(&s.model, None)
                .unwrap()
                .pane_id
                .unwrap())
        })
        .unwrap();
    assert!(service.replace_folder(
        &StateStream::default(),
        leaf,
        Some("/start"),
        "/private-job",
        || true
    ));
    assert_eq!(service.pane_folder(leaf).as_deref(), Some("/private-job"));
    service.flush().unwrap();
    let disk = std::fs::read_to_string(temp.path().join(WORKSPACE_STORE_NAME)).unwrap();
    assert!(!disk.contains("private-job"));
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

#[test]
fn large_diff_is_recovered_from_a_snapshot_without_republishing_on_editor_changes() {
    use terax_state::Change;

    let mut session = session("unused".into());
    open_files(&mut session.model, &["/launch/app.rs".into()]).unwrap();
    let editor = session.model.spaces()[0].tabs[1].id;
    let ids = ["default".to_owned()];
    let body = "x".repeat(600 * 1024);
    let diff = session
        .model
        .apply(
            WorkspaceCommand::OpenTab {
                space_id: ids[0].clone(),
                activate: true,
                tab: OpenTab::AiDiff {
                    path: "/launch/app.rs".into(),
                    original_content: body.clone(),
                    proposed_content: body.clone(),
                    approval_id: "approval-1".into(),
                    is_new_file: false,
                },
            },
            0.0,
        )
        .unwrap()
        .unwrap();
    let stream = StateStream::default();
    let hub = stream.test_hub();
    let diff_topic = format!("workspace-diff:{diff}");
    assert!(session.publish(&stream, &ids));
    hub.open_window("main");
    for topic in ["space:default", diff_topic.as_str()] {
        hub.set_subscribed("main", topic.into(), true).unwrap();
    }
    let poll = |rev| hub.begin_poll("main", rev).unwrap().timeout().unwrap();
    let initial = poll(0);
    assert!(initial.snapshot);
    let diff_body = Change::Replace(serde_json::json!({
        "originalContent": body, "proposedContent": body,
    }));
    assert_eq!(
        initial
            .frames
            .iter()
            .find(|frame| frame.topic == diff_topic)
            .unwrap()
            .change,
        diff_body
    );

    session
        .model
        .apply(
            WorkspaceCommand::SetEditorDirty {
                tab_id: editor,
                dirty: true,
            },
            1.0,
        )
        .unwrap();
    assert!(session.publish(&stream, &ids));
    let update = poll(initial.rev);
    assert!(!update.snapshot);
    assert_eq!(update.frames.len(), 1);
    assert_eq!(update.frames[0].topic, "space:default");
    let Change::Replace(space) = &update.frames[0].change else {
        panic!("expected space metadata");
    };
    assert_eq!(space["tabs"][1]["dirty"], true);
    assert!(space["tabs"][2].get("originalContent").is_none());
    let recovery = poll(initial.rev);
    assert!(recovery.snapshot);
    assert_eq!(
        recovery
            .frames
            .iter()
            .find(|frame| frame.topic == diff_topic)
            .unwrap()
            .change,
        diff_body
    );

    let policy = ClosePolicy {
        confirm_running_terminal: false,
    };
    let plan = session
        .model
        .close_plan(CloseTarget::Tab { tab_id: diff }, policy, |_| false)
        .unwrap();
    session.model.apply_close(plan, policy, |_| false).unwrap();
    assert!(session.publish(&stream, &ids));
    let removal = poll(recovery.rev);
    assert_eq!(
        removal
            .frames
            .iter()
            .find(|frame| frame.topic == diff_topic)
            .unwrap()
            .change,
        Change::Replace(serde_json::Value::Null)
    );
}

#[test]
fn failed_autosave_retries_without_another_change_or_explicit_flush() {
    let temp = tempfile::tempdir().unwrap();
    let parent = temp.path().join("blocked");
    let path = parent.join(WORKSPACE_STORE_NAME);
    std::fs::write(&parent, "occupied").unwrap();
    let service = WorkspaceService::default();
    {
        let mut slot = service.0.session.lock().unwrap();
        service.changed(slot.insert(session(path.clone())));
    }
    // Hold the obstruction past the initial deadline. The old timer stops
    // after that attempt and has no reason to write after the path recovers.
    std::thread::sleep(DEBOUNCE + FIRST_RETRY);
    assert!(service
        .with_session(|s| Ok(s.scheduled && s.saved == 0))
        .unwrap());
    std::fs::remove_file(parent).unwrap();

    let timeout = Instant::now() + Duration::from_secs(10);
    loop {
        if service
            .with_session(|s| Ok(!s.scheduled && s.saved == s.generation))
            .unwrap()
        {
            break;
        }
        assert!(Instant::now() < timeout, "idle autosave did not retry");
        std::thread::sleep(Duration::from_millis(25));
    }
    assert!(persistence::load_workspace(&std::fs::read(path).unwrap()).is_ok());
}

#[cfg(target_os = "linux")]
#[test]
fn workspace_write_creates_its_store_directory_and_replaces_existing_content() {
    let temp = tempfile::tempdir().unwrap();
    let path = temp.path().join("new-app-store").join(WORKSPACE_STORE_NAME);
    write_workspace(&path, b"first").unwrap();
    assert_eq!(std::fs::read(&path).unwrap(), b"first");
    write_workspace(&path, b"second").unwrap();
    assert_eq!(std::fs::read(path).unwrap(), b"second");
}

#[test]
fn control_caller_stays_in_its_inactive_space() {
    let mut session = session("unused".into());
    let original = &session.model.spaces()[0];
    let caller_space = original.meta.id.clone();
    let caller_tab = &original.tabs[0];
    let caller_tab_id = caller_tab.id;
    let TabKind::Terminal(caller) = &caller_tab.kind else {
        panic!("startup should create a terminal");
    };
    let pane = caller.active_leaf_id;

    session
        .model
        .apply(
            WorkspaceCommand::CreateSpace {
                name: "Other".into(),
                root: None,
                env: WorkspaceEnv::Local,
            },
            2.0,
        )
        .unwrap();
    let other = session
        .model
        .spaces()
        .iter()
        .find(|space| space.meta.id != caller_space)
        .unwrap()
        .meta
        .id
        .clone();
    session
        .model
        .apply(
            WorkspaceCommand::SwitchSpace {
                space_id: other.clone(),
            },
            3.0,
        )
        .unwrap();

    let matched = resolve_control_context(&session.model, Some(pane)).unwrap();
    assert_eq!(matched.space_id, caller_space);
    assert_eq!(matched.tab_id, Some(caller_tab_id));
    assert_eq!(matched.pane_id, Some(pane));
    assert_eq!(matched.source, "caller");
    let fallback = resolve_control_context(&session.model, None).unwrap();
    assert_eq!(fallback.space_id, other);
    assert_eq!(fallback.source, "active");
}

#[test]
fn agent_tab_is_unique_and_bound_only_to_its_original_leaf() {
    let mut s = session("unused".into());
    let open = |s: &mut Session| s.open_agent("ag1".into(), "/launch".into()).unwrap().0;
    let tab = open(&mut s);
    let (_, leaf) = s.agent_tabs["ag1"];
    assert_eq!(open(&mut s), tab);
    assert_eq!(s.model.spaces()[0].tabs.len(), 2);
    assert_eq!(
        terminal_leaf(&s.model, tab, leaf).unwrap().0.active_leaf_id,
        leaf
    );
    assert_eq!(s.agent_tabs.len(), 1);
}

#[test]
fn a_damaged_or_newer_file_is_kept_and_the_next_save_starts_a_new_one() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join(WORKSPACE_STORE_NAME);
    for (bytes, label) in [
        (&b"{broken"[..], "damaged"),
        (&br#"{"schemaVersion":9,"spaces":[]}"#[..], "newer"),
    ] {
        std::fs::write(&path, bytes).unwrap();
        let (model, writable) = saved_workspace(&path, None);
        assert!(model.spaces().is_empty() && writable);
        assert!(!path.exists());
        let kept = std::fs::read_dir(dir.path())
            .unwrap()
            .map(|e| e.unwrap().path())
            .find(|p| p.to_string_lossy().contains(label))
            .unwrap();
        assert_eq!(std::fs::read(kept).unwrap(), bytes);
    }
}

#[test]
fn an_unreadable_file_is_never_overwritten() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join(WORKSPACE_STORE_NAME);
    // A folder in its place cannot be read as a file.
    std::fs::create_dir(&path).unwrap();
    let (_, writable) = saved_workspace(&path, None);
    assert!(!writable);
    let service = WorkspaceService::default();
    let mut unsaved = session(path.clone());
    unsaved.path = None;
    unsaved.generation = 1;
    *service.0.session.lock().unwrap() = Some(unsaved);
    service.flush().unwrap();
    assert!(path.is_dir());
    assert_eq!(service.with_session(|s| Ok(s.saved)).unwrap(), 1);
}
