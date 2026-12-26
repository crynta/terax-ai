use super::*;
use crate::modules::git::{
    commands_review as commands,
    review::GitDiffScope,
    testutil::{git_in, scratch},
};
use crate::modules::{explorer::ExplorerState, fs::index::FileIndexState, scm};
use tauri::async_runtime::block_on;
use tauri::{test, Listener};

const WAIT: Duration = Duration::from_secs(10);

fn expect_status(stream: &StateStream, branch: &str, staged: usize, unstaged: usize) {
    let deadline = Instant::now() + WAIT;
    let mut revision = 0;
    loop {
        let response = tauri::async_runtime::block_on(async {
            let mut next = stream.test_hub().begin_poll("test", revision).unwrap();
            tokio::time::timeout(
                deadline.saturating_duration_since(Instant::now()),
                next.ready(),
            )
            .await
            .expect("SCM refresh timed out")
            .unwrap()
        });
        revision = response.rev;
        for frame in response.frames {
            if let Change::Replace(value) = frame.change {
                assert!(value["localError"].is_null());
                if value["isLoading"] == false
                    && value["branch"] == branch
                    && value["stagedCount"] == staged
                    && value["unstagedCount"] == unstaged
                {
                    return;
                }
            }
        }
    }
}

#[test]
#[ignore = "requires a Windows desktop and the native filesystem watcher"]
fn external_changes_reach_live_scm_and_working_diffs() {
    let profile = tempfile::tempdir().unwrap();
    let mut context = test::mock_context(test::noop_assets());
    context.config_mut().identifier = "app.crynta.terax.git-watch-test".into();
    context.config_mut().app.app_directories_override = Some(
        tauri::utils::config::AppDirectoriesOverride::Root(profile.path().into()),
    );
    let app = tauri::Builder::<tauri::Wry>::default()
        .any_thread()
        .manage(StateStream::default())
        .manage(scm::ScmState::default())
        .manage(ExplorerState::default())
        .manage(WorkspaceRegistry::default())
        .manage(GitWatchState::default())
        .manage(FsWatchState::default())
        .manage(FileIndexState::default())
        .build(context)
        .unwrap();
    let handle = app.handle();
    let repo = TestRepo::new();
    let file = "README.md";
    let nested = "tracked/nested/file.txt";
    repo.write(nested, "before\n");
    repo.commit_all("track nested file");
    let sha = repo.git(&["rev-parse", "HEAD"]);
    repo.git(&["switch", "-c", "other"]);
    repo.write(file, "other branch\n");
    repo.commit_all("other version");
    repo.git(&["switch", "main"]);

    let registry = app.state::<WorkspaceRegistry>();
    registry.authorize(&repo.root).unwrap();
    let stream = app.state::<StateStream>();
    let hub = stream.test_hub();
    hub.open_window("test");
    let (send, receive) = mpsc::channel();
    let listener = app.listen(EVENT, move |event| {
        let payload = serde_json::from_str::<serde_json::Value>(event.payload()).unwrap();
        let _ = send.send(payload);
    });
    let id = scm::subscribe_decorations(handle, &repo.path(), &repo.ws, "test")
        .unwrap()
        .unwrap();
    hub.set_subscribed("test", format!("git:{id}"), true)
        .unwrap();
    expect_status(&stream, "main", 0, 0);
    let watches = app.state::<GitWatchState>();
    stream.page_started("diff", handle);
    let watch = block_on(commands::git_watch(
        repo.path(),
        None,
        handle.clone(),
        stream.admit_open("diff").unwrap(),
    ))
    .unwrap();
    assert!(watch.watching && !watch.truncated);
    assert_eq!(watches.lock().counts.get(&watch.repo), Some(&2));
    assert!(
        matches!(
            receive.recv_timeout(Duration::from_secs(1)),
            Err(mpsc::RecvTimeoutError::Timeout)
        ),
        "opening a clean checkout triggered a refresh"
    );
    let changed = |kind: &str| {
        let deadline = Instant::now() + WAIT;
        loop {
            let event = receive
                .recv_timeout(deadline.saturating_duration_since(Instant::now()))
                .unwrap();
            assert_eq!(event["repo"], watch.repo);
            if event["kinds"].as_array().unwrap().iter().any(|k| k == kind) {
                break;
            }
        }
    };
    let diff = |staged| {
        operations::diff_content(&registry, &repo.path(), file, staged, None, &repo.ws).unwrap()
    };
    let fixed = || {
        operations::commit_file_diff(&registry, &repo.path(), sha.trim(), file, None, &repo.ws)
            .unwrap()
            .modified_content
    };
    let initial = fixed();
    let shell = PathBuf::from(std::env::var_os("SystemRoot").unwrap())
        .join("System32")
        .join("cmd.exe");
    assert!(std::process::Command::new(shell)
        .args(["/d", "/c", "echo", "shell"])
        .stdout(std::fs::File::create(repo.root.join(file)).unwrap())
        .current_dir(&repo.root)
        .status()
        .unwrap()
        .success());
    changed("worktree");
    expect_status(&stream, "main", 0, 1);
    assert_eq!(diff(false).modified_content.trim(), "shell");
    repo.write(file, "external\n");
    changed("worktree");
    assert_eq!(diff(false).modified_content, "external\n");
    repo.write("save.tmp", "editor\n");
    std::fs::rename(repo.root.join("save.tmp"), repo.root.join(file)).unwrap();
    changed("worktree");
    assert_eq!(diff(false).modified_content, "editor\n");
    repo.git(&["add", file]);
    changed("index");
    expect_status(&stream, "main", 1, 0);
    assert_eq!(diff(true).modified_content, "editor\n");
    repo.git(&["restore", "--staged", file]);
    changed("index");
    expect_status(&stream, "main", 0, 1);
    repo.git(&["restore", file]);
    repo.git(&["switch", "other"]);
    changed("head");
    expect_status(&stream, "other", 0, 0);
    assert_eq!(diff(false).original_content, "other branch\n");
    assert_eq!(fixed(), initial);

    for n in 0..100 {
        repo.write(file, &format!("write {n}\n"));
    }
    changed("worktree");
    expect_status(&stream, "other", 0, 1);
    assert_eq!(diff(false).modified_content, "write 99\n");
    let extra = receive.try_iter().count();
    assert!(receive.recv_timeout(Duration::from_secs(2)).is_err());
    let (_scratch, sibling) = scratch();
    let replacement = sibling.join("replacement");
    std::fs::create_dir(&replacement).unwrap();
    std::fs::write(replacement.join("file.txt"), "before\n").unwrap();
    let dir = repo.root.join("tracked/nested");
    std::fs::rename(&dir, sibling.join("previous")).unwrap();
    std::fs::rename(replacement, &dir).unwrap();
    changed("worktree");
    let deadline = Instant::now() + WAIT;
    while receive.recv_timeout(Duration::from_secs(1)).is_ok() {
        assert!(Instant::now() < deadline, "directory swap never settled");
    }
    std::fs::write(sibling.join("previous/file.txt"), "moved\n").unwrap();
    assert!(
        matches!(
            receive.recv_timeout(Duration::from_secs(1)),
            Err(mpsc::RecvTimeoutError::Timeout)
        ),
        "the old directory still sends events to the checkout"
    );
    let mut existing = std::fs::OpenOptions::new()
        .write(true)
        .open(repo.root.join(nested))
        .unwrap();
    std::io::Write::write_all(&mut existing, b"edited\n").unwrap();
    drop(existing);
    let update = receive
        .recv_timeout(WAIT)
        .expect("missed edit in replacement directory");
    assert_eq!(update["repo"], watch.repo);
    assert!(update["kinds"]
        .as_array()
        .unwrap()
        .iter()
        .any(|k| k == "worktree"));
    expect_status(&stream, "other", 0, 2);
    let update =
        operations::diff_content(&registry, &repo.path(), nested, false, None, &repo.ws).unwrap();
    assert_eq!(update.modified_content, "edited\n");
    stream.page_started("diff", handle);
    assert_eq!(watches.lock().counts.get(&watch.repo), Some(&1));
    scm::unsubscribe_decorations(handle, &id, "test");
    expect_idle(handle);
    check_linked_readers(handle, &receive);
    check_deleted_file_teardown(handle, &repo);
    app.unlisten(listener);
    println!(
        "100 writes, {} burst events, none during idle, zero subscriptions left",
        1 + extra
    );
}

fn check_deleted_file_teardown(app: &AppHandle, repo: &TestRepo) {
    use crate::modules::fs::watch::{fs_watch_add, fs_watch_remove};
    repo.write("preview/file", "before\n");
    let dir = repo.root.join("preview");
    let paths = vec![to_canon(&dir)];
    let files = Some(vec![to_canon(dir.join("file"))]);
    block_on(fs_watch_add(
        app.clone(),
        paths.clone(),
        files.clone(),
        None,
    ))
    .unwrap();
    assert!(!app.state::<FsWatchState>().idle_for_test());
    std::fs::rename(dir, repo.root.join("retired")).unwrap();
    block_on(fs_watch_remove(app.clone(), paths, files, None)).unwrap();
    assert!(app.state::<FsWatchState>().idle_for_test());
}

fn expect_idle(app: &AppHandle) {
    let state = app.state::<GitWatchState>();
    let inner = state.lock();
    assert!(inner.link.is_none() && inner.counts.is_empty());
    drop(inner);
    let deadline = Instant::now() + WAIT;
    while !app.state::<FsWatchState>().idle_for_test() {
        assert!(
            Instant::now() < deadline,
            "directory watches or taps leaked"
        );
        std::thread::sleep(Duration::from_millis(10));
    }
}

fn check_linked_readers(app: &AppHandle, events: &mpsc::Receiver<serde_json::Value>) {
    let source = TestRepo::new();
    let (_scratch, base) = scratch();
    let file = "README.md";
    let roots = ["left", "right", "other"].map(|name| {
        let path = base.join(name).join("same checkout");
        std::fs::create_dir_all(&path).unwrap();
        if name == "other" {
            git_in(&path, &["init", "-q", "-b", "main"]);
            std::fs::write(path.join(file), "separate\n").unwrap();
            git_in(&path, &["add", file]);
            git_in(&path, &["commit", "-qm", "unrelated"]);
        } else {
            source.git(&["worktree", "add", "-q", "-b", name, &to_canon(&path)]);
        }
        app.state::<WorkspaceRegistry>().authorize(&path).unwrap();
        path
    });
    let stream = app.state::<StateStream>();
    let start = || stream.admit_open("readers").unwrap();
    let watch =
        |path: &Path, doc| block_on(commands::git_watch(to_canon(path), None, app.clone(), doc));
    stream.page_started("readers", app);
    let stale = start();
    stream.page_started("readers", app);
    assert_eq!(
        watch(&roots[0], stale).unwrap_err(),
        "state stream document is no longer current"
    );
    expect_idle(app);
    let keys = roots.each_ref().map(|root| {
        let info = watch(root, start()).unwrap();
        assert!(info.watching && !info.truncated);
        info.repo
    });
    assert_eq!(keys.iter().collect::<HashSet<_>>().len(), roots.len());
    for (index, root) in roots.iter().enumerate() {
        std::fs::write(root.join(file), format!("writer {index}\n")).unwrap();
        let event = events.recv_timeout(WAIT).unwrap();
        assert_eq!(event["repo"], keys[index]);
        assert_eq!(event["kinds"], serde_json::json!(["worktree"]));
    }
    for (index, root) in roots.iter().enumerate() {
        let row = block_on(commands::git_diff_file(
            to_canon(root),
            GitDiffScope::Unstaged,
            file.into(),
            None,
            Some(true),
            None,
            app.clone(),
        ))
        .unwrap();
        assert!(!row.unchanged && !row.truncated);
        assert_eq!(row.contents.unwrap().modified, format!("writer {index}\n"));
    }
    git_in(&roots[0], &["add", file]);
    let staged = events.recv_timeout(WAIT).unwrap();
    assert_eq!(staged["repo"], keys[0]);
    assert_eq!(staged["kinds"], serde_json::json!(["index"]));
    stream.page_started("readers", app);
    expect_idle(app);
    println!("Three checkouts, one delayed registration rejected, no watches left");
}
