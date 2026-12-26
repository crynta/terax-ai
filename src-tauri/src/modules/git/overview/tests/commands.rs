use super::*;
use std::sync::{mpsc, LazyLock, Mutex};
use std::time::{Duration, Instant};
use tauri::{async_runtime::block_on, test, WebviewWindowBuilder};

type Gate = (mpsc::Sender<()>, mpsc::Receiver<()>);

#[derive(Default)]
struct Activity {
    calls: usize,
    active: usize,
    peak: usize,
    pause: Option<Gate>,
}

static ROOTS: OnceLock<HashSet<String>> = OnceLock::new();
static ACTIVITY: LazyLock<Mutex<Activity>> = LazyLock::new(Mutex::default);

pub(in super::super) struct Call;

pub(in super::super) fn track(root: &Path) -> Option<Call> {
    if !ROOTS.get()?.contains(&display_path(root)) {
        return None;
    }
    let mut state = ACTIVITY.lock().unwrap();
    state.calls += 1;
    state.active += 1;
    state.peak = state.peak.max(state.active);
    Some(Call)
}

impl Drop for Call {
    fn drop(&mut self) {
        let gate = {
            let mut state = ACTIVITY.lock().unwrap();
            state.active -= 1;
            state.pause.take()
        };
        if let Some((ready, release)) = gate {
            ready.send(()).unwrap();
            release.recv_timeout(Duration::from_secs(30)).unwrap();
        }
    }
}

fn metrics(step: &str, start: Instant) -> u128 {
    let us = start.elapsed().as_micros();
    let Activity {
        calls,
        active,
        peak,
        ..
    } = std::mem::take(&mut *ACTIVITY.lock().unwrap());
    assert_eq!(active, 0);
    assert!(peak <= WORKERS);
    if step == "idle" {
        assert_eq!(calls, 0);
    } else {
        assert!(calls > 0);
    }
    println!("worktrees step={step} us={us} calls={calls} peak={peak}");
    us
}

fn snapshot(dirs: &[PathBuf]) -> Vec<(Vec<u8>, SystemTime)> {
    let mut values = Vec::new();
    for dir in dirs {
        for name in ["index.lock", "HEAD.lock", "config.lock", "FETCH_HEAD"] {
            assert!(!dir.join(name).exists(), "unexpected {name}");
        }
        for name in ["index", "HEAD", "config"] {
            if name == "config" && dir != &dirs[0] {
                continue;
            }
            let file = dir.join(name);
            values.push((
                fs::read(&file).unwrap(),
                file.metadata().unwrap().modified().unwrap(),
            ));
        }
    }
    values
}

#[test]
#[ignore = "requires an isolated Windows runner with WebView2"]
fn worktree_command_measurement() {
    assert_eq!(
        std::env::var("RUNNER_ENVIRONMENT").as_deref(),
        Ok("github-hosted")
    );
    for name in [
        "WEBVIEW2_USER_DATA_FOLDER",
        "WEBVIEW2_ADDITIONAL_BROWSER_ARGUMENTS",
        "WEBVIEW2_BROWSER_EXECUTABLE_FOLDER",
    ] {
        assert!(std::env::var_os(name).is_none());
    }
    let profile = tempfile::tempdir().unwrap();
    let mut context = test::mock_context(test::noop_assets());
    context.config_mut().identifier = "app.crynta.terax.worktree-test".into();
    context.config_mut().app.app_directories_override = Some(
        tauri::utils::config::AppDirectoriesOverride::Root(profile.path().into()),
    );
    let app = tauri::Builder::<tauri::Wry>::default()
        .any_thread()
        .manage(StateStream::default())
        .manage(WorkspaceRegistry::default())
        .build(context)
        .unwrap();
    let web = WebviewWindowBuilder::new(&app, "fixture", Default::default())
        .visible(false)
        .data_directory(profile.path().join("view"))
        .additional_browser_args(
            "--disable-background-networking --disable-component-update --no-first-run",
        )
        .build()
        .unwrap();
    let stream = app.state::<StateStream>();
    stream.page_started(web.label(), &Demand);
    let token = stream.open_for_test(web.label(), &Demand);
    let registry = app.state::<WorkspaceRegistry>();
    let repo = TestRepo::new();
    repo.git(&[
        "remote",
        "add",
        "origin",
        "https://example.invalid/synthetic.git",
    ]);
    repo.git(&["update-ref", "refs/remotes/origin/main", "HEAD"]);
    let (_scratch, base) = scratch();
    let mut dirs = vec![repo.root.join(".git")];
    let mut paths = vec![display_path(&repo.root)];
    registry.authorize(&repo.root).unwrap();
    for i in 1..30 {
        let root = base.join(format!("project {i}")).join("checkout");
        fs::create_dir_all(root.parent().unwrap()).unwrap();
        let path = display_path(&root);
        repo.git(&["worktree", "add", "-q", "-b", &format!("lane{i}"), &path]);
        if i <= 15 {
            git_in(&root, &["branch", "--set-upstream-to", "origin/main"]);
        }
        let admin = git_in(&root, &["rev-parse", "--absolute-git-dir"]);
        dirs.push(PathBuf::from(admin.trim()));
        registry.authorize(&root).unwrap();
        paths.push(path);
    }
    let monitor = base.join("monitor");
    fs::write(&monitor, "#!/bin/sh\n: > \"$0-ran\"\n").unwrap();
    repo.git(&["config", "core.fsmonitor", &display_path(&monitor)]);
    let before = snapshot(&dirs);
    assert_eq!(before.len(), 61);
    ROOTS.set(paths.iter().cloned().collect()).unwrap();
    let list = || {
        block_on(git_worktree_overview(
            repo.path(),
            None,
            "list".into(),
            token.clone(),
            web.clone(),
        ))
        .unwrap()
    };
    let read = |roots| {
        block_on(git_worktree_details(
            repo.path(),
            roots,
            Some("refs/heads/main".into()),
            None,
            "read".into(),
            token.clone(),
            web.clone(),
        ))
    };
    let size = || {
        block_on(git_worktree_size(
            repo.path(),
            paths[1].clone(),
            None,
            "size".into(),
            token.clone(),
            web.clone(),
        ))
        .unwrap()
    };

    let start = Instant::now();
    assert_eq!(list().len(), paths.len());
    metrics("first", start);
    let selected = |step, path: &str| {
        let start = Instant::now();
        let one = read(vec![path.to_owned()]).unwrap();
        let us = metrics(step, start);
        assert_eq!(one.worktrees.len(), 1);
        assert_eq!(one.worktrees[0].path, path);
        assert!(one.worktrees[0].status_snapshot.is_some());
        us
    };
    selected("warmup", &paths[1]);
    let mut samples: [u128; 20] = std::array::from_fn(|_| selected("selected", &paths[1]));
    samples.sort_unstable();
    println!(
        "worktrees selected_n=20 p50_us={} p95_us={}",
        u128::midpoint(samples[9], samples[10]),
        samples[18]
    );
    let start = Instant::now();
    let rows = list();
    metrics("list", start);
    assert_eq!(rows.len(), 30);
    let listed: HashSet<_> = rows.into_iter().map(|row| row.path.unwrap()).collect();
    assert_eq!(&listed, ROOTS.get().unwrap());
    let start = Instant::now();
    let all = read(paths.clone()).unwrap();
    metrics("all", start);
    assert_eq!(all.worktrees.len(), paths.len());
    let mut tracked = 0;
    for (row, path) in all.worktrees.into_iter().zip(&paths) {
        assert_eq!(&row.path, path);
        let counts = row.status_snapshot.unwrap().changes;
        assert_eq!(
            (
                counts.staged,
                counts.unstaged,
                counts.untracked,
                counts.conflicted
            ),
            (0, 0, 0, 0)
        );
        tracked += usize::from(counts.upstream.is_some());
    }
    assert_eq!(tracked, 15);
    let start = Instant::now();
    assert_eq!(size(), WorktreeSize { files: 1, bytes: 7 });
    metrics("size", start);
    assert!(before == snapshot(&dirs));

    let (ready, entered) = mpsc::channel();
    let (release, barrier) = mpsc::channel();
    ACTIVITY.lock().unwrap().pause = Some((ready, barrier));
    std::thread::scope(|s| {
        let pending = s.spawn(|| read(vec![paths[1].clone()]));
        entered.recv_timeout(Duration::from_secs(30)).unwrap();
        let start = Instant::now();
        git_worktree_cancel("read".into(), token.clone(), web.clone());
        assert!(pending.join().unwrap().unwrap_err().contains("cancelled"));
        metrics("request_cancel", start);
        selected("reuse", &paths[2]);
        release.send(()).unwrap();
    });
    block_on(request::wait_until_idle());
    let start = Instant::now();
    std::thread::sleep(Duration::from_secs(2));
    metrics("idle", start);
    assert!(before == snapshot(&dirs));
    assert!(!base.join("monitor-ran").exists());
    stream.close(web.label(), &Demand);
    let exit_code = app.run_return(move |_, event| {
        if matches!(event, tauri::RunEvent::Ready) {
            web.destroy().unwrap();
        }
    });
    assert_eq!(exit_code, 0);
    let view = profile.path().canonicalize().unwrap().join("view");
    assert_eq!(view.canonicalize().unwrap(), view);
    let deadline = Instant::now() + Duration::from_secs(5);
    while let Err(error) = fs::remove_dir_all(&view) {
        if !matches!(error.raw_os_error(), Some(5 | 32 | 145)) || Instant::now() >= deadline {
            panic!("Could not release the WebView2 test profile: {error}");
        }
        std::thread::sleep(Duration::from_millis(50));
    }
    profile.close().unwrap();
}
