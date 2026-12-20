use super::*;
use crate::modules::git::testutil::TestRepo;

type Event = (String, Vec<&'static str>);

#[derive(Clone, Default)]
pub(super) struct FakeHost {
    watched: Arc<Mutex<BTreeSet<PathBuf>>>,
    events: Arc<Mutex<Vec<Event>>>,
}

impl Host for FakeHost {
    fn watch(&self, dirs: Vec<PathBuf>) -> std::result::Result<(), String> {
        self.watched.lock().unwrap().extend(dirs);
        Ok(())
    }

    fn unwatch(&self, dirs: &[PathBuf]) {
        let mut watched = self.watched.lock().unwrap();
        for dir in dirs {
            watched.remove(dir);
        }
    }

    fn emit(&self, payload: ChangedPayload) {
        self.events
            .lock()
            .unwrap()
            .push((payload.repo, payload.kinds));
    }
}

pub(super) fn engine_for(repo: &TestRepo) -> (Engine<FakeHost>, FakeHost, String, Layout) {
    let host = FakeHost::default();
    let engine = Engine {
        host: host.clone(),
        repos: HashMap::new(),
        rescans: 0,
        resyncs: 0,
    };
    let resolved = open_worktree(&repo.registry, &repo.path(), &repo.ws).unwrap();
    let layout = layout_for(&resolved).unwrap();
    (engine, host, resolved.git_path, layout)
}

pub(super) fn touched(dirs: &[&str]) -> HashSet<String> {
    dirs.iter().map(|d| d.to_string()).collect()
}

pub(super) fn events(host: &FakeHost) -> Vec<Vec<&'static str>> {
    std::mem::take(&mut *host.events.lock().unwrap())
        .into_iter()
        .map(|(_, kinds)| kinds)
        .collect()
}

#[test]
fn subscribing_watches_the_tree_git_dirs_and_refs_and_unsubscribing_releases_everything() {
    let repo = TestRepo::new();
    repo.write(".gitignore", "node_modules/\n");
    repo.write("src/lib/mod.rs", "x\n");
    repo.write("node_modules/pkg/index.js", "x\n");
    repo.commit_all("tree");
    repo.git(&["branch", "feature/deep"]);

    let (mut engine, host, key, layout) = engine_for(&repo);
    let info = engine.subscribe(key.clone(), layout.clone());
    assert!(info.watching && !info.truncated);
    let watched = host.watched.lock().unwrap().clone();
    let has = |path: PathBuf| watched.contains(&path);
    assert!(has(repo.root.clone()));
    assert!(has(repo.root.join("src/lib")));
    assert!(has(repo.root.join(".git")));
    assert!(has(repo.root.join(".git/refs/heads")));
    assert!(has(repo.root.join(".git/refs/heads/feature")));
    assert!(
        !has(repo.root.join("node_modules")),
        "ignored directories cost nothing"
    );
    assert!(!has(repo.root.join(".git/objects")));
    assert_eq!(info.watched_dirs as usize, watched.len());

    engine.subscribe(key.clone(), layout);
    assert_eq!(engine.unsubscribe(&key), 1, "still subscribed once");
    assert!(!host.watched.lock().unwrap().is_empty());
    assert_eq!(engine.unsubscribe(&key), 0);
    assert!(
        host.watched.lock().unwrap().is_empty(),
        "no subscribers, no OS watches"
    );
}

#[test]
fn committing_reports_head_index_and_refs_once() {
    let repo = TestRepo::new();
    let (mut engine, host, key, layout) = engine_for(&repo);
    engine.subscribe(key, layout.clone());

    repo.write("a.txt", "a\n");
    repo.commit_all("second");
    let heads = format!("{}/refs/heads", layout.common_dir);
    engine.flush(touched(&[&layout.git_dir, &heads]));
    assert_eq!(events(&host), vec![vec!["head", "index", "refs"]]);

    engine.flush(touched(&[&layout.git_dir]));
    assert!(
        events(&host).is_empty(),
        "nothing moved since the last report"
    );
}

#[test]
fn a_refs_only_change_can_move_the_checked_out_branch_tip() {
    let repo = TestRepo::new();
    repo.write("a.txt", "a\n");
    repo.commit_all("second");
    let (mut engine, host, key, layout) = engine_for(&repo);
    engine.subscribe(key, layout.clone());
    let heads = format!("{}/refs/heads", layout.common_dir);
    repo.git(&["update-ref", "HEAD", "HEAD^"]);
    engine.flush(touched(&[&heads]));
    assert_eq!(events(&host), vec![vec!["head", "refs"]]);
    engine.flush(touched(&[&layout.git_dir]));
    assert!(events(&host).is_empty());
}

#[test]
fn staging_alone_reports_only_the_index_and_noise_in_git_reports_nothing() {
    let repo = TestRepo::new();
    let (mut engine, host, key, layout) = engine_for(&repo);
    engine.subscribe(key, layout.clone());

    repo.write("a.txt", "a\n");
    repo.git(&["add", "a.txt"]);
    engine.flush(touched(&[&layout.git_dir]));
    assert_eq!(events(&host), vec![vec!["index"]]);

    std::fs::write(repo.root.join(".git/FETCH_HEAD"), "").unwrap();
    engine.flush(touched(&[&layout.git_dir]));
    assert!(events(&host).is_empty());
    engine.flush(touched(&[&format!("{}/objects/ab", layout.common_dir)]));
    assert!(events(&host).is_empty(), "object writes are not reported");
}

#[test]
fn worktree_edits_report_worktree_and_new_directories_are_picked_up() {
    let repo = TestRepo::new();
    repo.write(".gitignore", "node_modules/\n");
    repo.write("src/a.rs", "a\n");
    repo.commit_all("base");
    let (mut engine, host, key, layout) = engine_for(&repo);
    engine.subscribe(key, layout.clone());

    let src = repo.root.join("src");
    std::fs::create_dir_all(src.join("new/inner")).unwrap();
    std::fs::create_dir_all(src.join("node_modules/pkg")).unwrap();
    repo.write("src/new/inner/file.rs", "x\n");
    engine.flush(touched(&[&to_canon(&src)]));
    assert_eq!(events(&host), vec![vec!["worktree"]]);
    let watched = host.watched.lock().unwrap().clone();
    assert!(watched.contains(&src.join("new")));
    assert!(watched.contains(&src.join("new/inner")));
    assert!(!watched.contains(&src.join("node_modules")));

    std::fs::remove_dir_all(src.join("new")).unwrap();
    engine.flush(touched(&[&to_canon(&src)]));
    let watched = host.watched.lock().unwrap().clone();
    assert!(!watched.contains(&src.join("new")));
    assert!(!watched.contains(&src.join("new/inner")));
    assert!(watched.contains(&src));
}

#[test]
fn a_linked_worktree_watches_the_shared_refs_and_its_own_head() {
    let repo = TestRepo::new();
    let (_scratch_keep, scratch_root) = crate::modules::git::testutil::scratch();
    let linked = scratch_root.join("wt");
    repo.git(&[
        "worktree",
        "add",
        "-q",
        "-b",
        "task",
        &linked.to_string_lossy(),
    ]);
    repo.registry.authorize(&linked).unwrap();

    let host = FakeHost::default();
    let mut engine = Engine {
        host: host.clone(),
        repos: HashMap::new(),
        rescans: 0,
        resyncs: 0,
    };
    let resolved = open_worktree(&repo.registry, &linked.to_string_lossy(), &repo.ws).unwrap();
    let layout = layout_for(&resolved).unwrap();
    assert_ne!(layout.git_dir, layout.common_dir);
    engine.subscribe(resolved.git_path.clone(), layout.clone());
    let watched = host.watched.lock().unwrap().clone();
    assert!(watched.contains(&PathBuf::from(&layout.git_dir)));
    assert!(watched.contains(&PathBuf::from(&layout.common_dir)));
    assert!(watched.contains(&PathBuf::from(&layout.common_dir).join("refs/heads")));
    assert!(watched.contains(&linked));

    crate::modules::git::testutil::git_in(
        &linked,
        &["commit", "-q", "--allow-empty", "-m", "in task"],
    );
    let heads = format!("{}/refs/heads", layout.common_dir);
    engine.flush(touched(&[&layout.git_dir, &heads]));
    let reported = events(&host);
    assert_eq!(reported.len(), 1);
    assert!(reported[0].contains(&"head") && reported[0].contains(&"refs"));
}

#[derive(Default)]
struct LinkLog {
    messages: Mutex<Vec<String>>,
    retired: std::sync::atomic::AtomicBool,
    sent_after_retire: std::sync::atomic::AtomicU32,
    dead: std::sync::atomic::AtomicBool,
}

#[derive(Clone)]
struct FakeLink(Arc<LinkLog>);

impl Link for FakeLink {
    fn send(&self, msg: Msg) -> bool {
        use std::sync::atomic::Ordering::SeqCst;
        if self.0.dead.load(SeqCst) {
            return false;
        }
        if self.0.retired.load(SeqCst) {
            self.0.sent_after_retire.fetch_add(1, SeqCst);
        }
        let text = match msg {
            Msg::Subscribe { repo, .. } => format!("subscribe {repo}"),
            Msg::Unsubscribe { repo } => format!("unsubscribe {repo}"),
            Msg::Touched(_) => "touched".to_string(),
            Msg::Shutdown => "shutdown".to_string(),
        };
        self.0.messages.lock().unwrap().push(text);
        true
    }

    fn retire(self) {
        self.0
            .retired
            .store(true, std::sync::atomic::Ordering::SeqCst);
    }
}

fn lay() -> Layout {
    Layout {
        root: "/r".into(),
        git_dir: "/r/.git".into(),
        common_dir: "/r/.git".into(),
    }
}

fn attach(inner: &mut Inner<FakeLink>, key: &str, started: &mut Vec<FakeLink>) {
    inner
        .attach(key.to_string(), lay(), || {
            let link = FakeLink(Arc::new(LinkLog::default()));
            started.push(link.clone());
            Ok(link)
        })
        .unwrap();
}

#[test]
fn the_worker_lives_exactly_as_long_as_somebody_is_subscribed() {
    let mut inner = Inner::<FakeLink>::default();
    let mut started = Vec::new();
    attach(&mut inner, "/a", &mut started);
    attach(&mut inner, "/a", &mut started);
    attach(&mut inner, "/b", &mut started);
    assert_eq!(started.len(), 1, "one worker serves every repository");

    inner.release("/a");
    inner.release("/b");
    assert!(!started[0]
        .0
        .retired
        .load(std::sync::atomic::Ordering::SeqCst));
    inner.release("/a");
    assert!(started[0]
        .0
        .retired
        .load(std::sync::atomic::Ordering::SeqCst));
    assert!(inner.link.is_none() && inner.counts.is_empty());
}

#[test]
fn releasing_an_unknown_key_never_shuts_anything_down() {
    let mut inner = Inner::<FakeLink>::default();
    let mut started = Vec::new();
    attach(&mut inner, "/a", &mut started);
    inner.release("/never-subscribed");
    inner.release("/never-subscribed");
    assert!(!started[0]
        .0
        .retired
        .load(std::sync::atomic::Ordering::SeqCst));
    assert_eq!(inner.counts.get("/a"), Some(&1));
    assert_eq!(*started[0].0.messages.lock().unwrap(), vec!["subscribe /a"]);
}

#[test]
fn a_refused_subscriber_is_forgotten_without_telling_the_worker() {
    use std::sync::atomic::Ordering::SeqCst;
    let mut inner = Inner::<FakeLink>::default();
    let mut started = Vec::new();
    attach(&mut inner, "/a", &mut started);
    attach(&mut inner, "/a", &mut started);

    // The second subscription was refused by the worker: an `Unsubscribe`
    // would cancel the first one, which the worker did accept.
    inner.forget("/a");
    let log = &started[0].0;
    assert_eq!(
        *log.messages.lock().unwrap(),
        vec!["subscribe /a", "subscribe /a"],
        "nothing is sent for a subscriber the worker never held"
    );
    assert_eq!(inner.counts.get("/a"), Some(&1));
    assert!(!log.retired.load(SeqCst));

    inner.forget("/never-subscribed");
    assert_eq!(inner.counts.get("/a"), Some(&1));
    assert!(!log.retired.load(SeqCst));

    inner.forget("/a");
    assert!(log.retired.load(SeqCst), "nobody left: the worker goes");
    assert!(inner.link.is_none() && inner.counts.is_empty());
    assert_eq!(log.messages.lock().unwrap().len(), 2);
}

#[test]
fn a_touch_in_a_directory_the_repository_does_not_watch_reports_nothing() {
    let repo = TestRepo::new();
    repo.write(".gitignore", "build/\n");
    repo.write("src/a.rs", "a\n");
    repo.commit_all("base");
    std::fs::create_dir_all(repo.root.join("build/out")).unwrap();
    let (mut engine, host, key, layout) = engine_for(&repo);
    engine.subscribe(key, layout);
    assert!(!host
        .watched
        .lock()
        .unwrap()
        .contains(&repo.root.join("build")));

    // The shared watcher reports every directory anyone watches, such as
    // the explorer's view of an ignored build tree.
    engine.flush(touched(&[
        &to_canon(repo.root.join("build")),
        &to_canon(repo.root.join("build/out")),
    ]));
    assert!(events(&host).is_empty());
    assert_eq!((engine.rescans, engine.resyncs), (0, 0));

    engine.flush(touched(&[&to_canon(repo.root.join("src"))]));
    assert_eq!(events(&host), vec![vec!["worktree"]]);
    assert_eq!(engine.rescans, 1);
}

#[test]
fn a_subscriber_after_the_last_release_gets_a_live_worker_not_the_retired_one() {
    let mut inner = Inner::<FakeLink>::default();
    let mut started = Vec::new();
    attach(&mut inner, "/a", &mut started);
    inner.release("/a");
    attach(&mut inner, "/b", &mut started);
    assert_eq!(started.len(), 2);
    let first = &started[0].0;
    let second = &started[1].0;
    assert!(first.retired.load(std::sync::atomic::Ordering::SeqCst));
    assert_eq!(
        first
            .sent_after_retire
            .load(std::sync::atomic::Ordering::SeqCst),
        0
    );
    assert!(!second.retired.load(std::sync::atomic::Ordering::SeqCst));
    assert_eq!(*second.messages.lock().unwrap(), vec!["subscribe /b"]);
}

#[test]
fn concurrent_subscribers_and_releasers_never_reach_a_retired_worker() {
    let inner = Arc::new(Mutex::new(Inner::<FakeLink>::default()));
    let started: Arc<Mutex<Vec<FakeLink>>> = Arc::new(Mutex::new(Vec::new()));
    let threads: Vec<_> = (0..6)
        .map(|n| {
            let inner = inner.clone();
            let started = started.clone();
            std::thread::spawn(move || {
                let key = format!("/repo-{}", n % 3);
                for _ in 0..300 {
                    inner
                        .lock()
                        .unwrap()
                        .attach(key.clone(), lay(), || {
                            let link = FakeLink(Arc::new(LinkLog::default()));
                            started.lock().unwrap().push(link.clone());
                            Ok(link)
                        })
                        .unwrap();
                    inner.lock().unwrap().release(&key);
                }
            })
        })
        .collect();
    for t in threads {
        t.join().unwrap();
    }
    let inner = inner.lock().unwrap();
    assert!(inner.link.is_none() && inner.counts.is_empty());
    let started = started.lock().unwrap();
    assert!(!started.is_empty());
    for link in started.iter() {
        assert!(link.0.retired.load(std::sync::atomic::Ordering::SeqCst));
        assert_eq!(
            link.0
                .sent_after_retire
                .load(std::sync::atomic::Ordering::SeqCst),
            0
        );
    }
}

#[test]
fn a_dead_worker_is_replaced_and_its_counts_forgotten() {
    let mut inner = Inner::<FakeLink>::default();
    let mut started = Vec::new();
    attach(&mut inner, "/a", &mut started);
    started[0]
        .0
        .dead
        .store(true, std::sync::atomic::Ordering::SeqCst);
    let refused = inner.attach("/b".into(), lay(), || {
        Ok(FakeLink(Arc::new(LinkLog::default())))
    });
    assert!(refused.is_err());
    assert!(inner.link.is_none() && inner.counts.is_empty());
    attach(&mut inner, "/b", &mut started);
    assert_eq!(
        started.len(),
        2,
        "the next subscriber starts a fresh worker"
    );
}

#[test]
fn a_watch_is_released_by_its_key_after_the_worktree_is_gone() {
    let repo = TestRepo::new();
    let (_scratch_keep, scratch_root) = crate::modules::git::testutil::scratch();
    let linked = scratch_root.join("wt");
    repo.git(&[
        "worktree",
        "add",
        "-q",
        "-b",
        "gone",
        &linked.to_string_lossy(),
    ]);
    repo.registry.authorize(&linked).unwrap();

    let host = FakeHost::default();
    let mut engine = Engine {
        host: host.clone(),
        repos: HashMap::new(),
        rescans: 0,
        resyncs: 0,
    };
    let resolved = open_worktree(&repo.registry, &linked.to_string_lossy(), &repo.ws).unwrap();
    let layout = layout_for(&resolved).unwrap();
    let key = resolved.git_path.clone();
    engine.subscribe(key.clone(), layout);
    assert!(!host.watched.lock().unwrap().is_empty());

    // Normal flow: the worktree is removed, then the view unmounts.
    std::fs::remove_dir_all(&linked).unwrap();
    repo.git(&["worktree", "prune"]);
    assert!(open_worktree(&repo.registry, &linked.to_string_lossy(), &repo.ws).is_err());

    assert_eq!(engine.unsubscribe(&key), 0);
    assert!(
        host.watched.lock().unwrap().is_empty(),
        "every registered directory is released without touching git"
    );
}

#[test]
fn a_touch_only_looks_at_its_directory_and_that_directorys_children() {
    let repo = TestRepo::new();
    for dir in ["a/b/c", "a/d", "x/y/z"] {
        std::fs::create_dir_all(repo.root.join(dir)).unwrap();
        repo.write(&format!("{dir}/f.txt"), "x\n");
    }
    repo.commit_all("tree");
    let (mut engine, host, key, layout) = engine_for(&repo);
    engine.subscribe(key, layout);
    let watched =
        |h: &FakeHost, rel: &str| h.watched.lock().unwrap().contains(&repo.root.join(rel));
    assert!(watched(&host, "a/b/c"));

    // Two levels down vanish without their parent being reported.
    std::fs::remove_dir_all(repo.root.join("a/b/c")).unwrap();
    engine.flush(touched(&[&to_canon(&repo.root)]));
    assert!(
        watched(&host, "a/b/c"),
        "a root touch does not stat every descendant"
    );
    assert_eq!(engine.rescans, 1);

    // The parent's own report cleans it up.
    engine.flush(touched(&[&to_canon(repo.root.join("a/b"))]));
    assert!(!watched(&host, "a/b/c"));
    assert!(watched(&host, "a/b"));

    // A removed child takes its whole registered subtree with it.
    std::fs::remove_dir_all(repo.root.join("x")).unwrap();
    engine.flush(touched(&[&to_canon(&repo.root)]));
    assert!(!watched(&host, "x") && !watched(&host, "x/y") && !watched(&host, "x/y/z"));
}

#[test]
fn a_burst_wider_than_the_rescan_budget_is_answered_with_one_resync() {
    let repo = TestRepo::new();
    for i in 0..(MAX_RESCANS_PER_FLUSH + 10) {
        std::fs::create_dir_all(repo.root.join(format!("d{i:03}"))).unwrap();
    }
    let (mut engine, host, key, layout) = engine_for(&repo);
    engine.subscribe(key, layout);
    std::fs::create_dir_all(repo.root.join("brand-new/inner")).unwrap();
    std::fs::remove_dir_all(repo.root.join("d000")).unwrap();

    let dirs: Vec<String> = (1..(MAX_RESCANS_PER_FLUSH + 10))
        .map(|i| to_canon(repo.root.join(format!("d{i:03}"))))
        .collect();
    let refs: Vec<&str> = dirs.iter().map(String::as_str).collect();
    engine.flush(touched(&refs));
    assert_eq!((engine.rescans, engine.resyncs), (0, 1));
    let watched = host.watched.lock().unwrap().clone();
    assert!(watched.contains(&repo.root.join("brand-new/inner")));
    assert!(!watched.contains(&repo.root.join("d000")));
}

fn layout() -> Layout {
    Layout {
        root: "/w/repo".into(),
        git_dir: "/m/.git/worktrees/repo".into(),
        common_dir: "/m/.git".into(),
    }
}

#[test]
fn classifies_git_and_worktree_directories() {
    let l = layout();
    assert_eq!(
        classify(&l, "/m/.git/worktrees/repo"),
        Some(DirKind::GitDir)
    );
    assert_eq!(classify(&l, "/m/.git"), Some(DirKind::CommonDir));
    assert_eq!(classify(&l, "/m/.git/refs"), Some(DirKind::Refs));
    assert_eq!(
        classify(&l, "/m/.git/refs/heads/feature"),
        Some(DirKind::Refs)
    );
    assert_eq!(classify(&l, "/m/.git/objects/ab"), None);
    assert_eq!(classify(&l, "/m/.git/worktrees/repo/logs"), None);
    assert_eq!(classify(&l, "/w/repo"), Some(DirKind::Worktree));
    assert_eq!(classify(&l, "/w/repo/src/deep"), Some(DirKind::Worktree));
    assert_eq!(classify(&l, "/w/repository"), None);
    assert_eq!(classify(&l, "/elsewhere"), None);
}

#[test]
fn main_worktree_layout_has_one_git_directory() {
    let l = Layout {
        root: "/w/repo".into(),
        git_dir: "/w/repo/.git".into(),
        common_dir: "/w/repo/.git".into(),
    };
    assert_eq!(classify(&l, "/w/repo/.git"), Some(DirKind::GitDir));
    assert_eq!(classify(&l, "/w/repo/.git/refs/heads"), Some(DirKind::Refs));
    assert_eq!(classify(&l, "/w/repo/.git/hooks"), None);
    assert_eq!(classify(&l, "/w/repo/src"), Some(DirKind::Worktree));
}

#[test]
fn kinds_list_in_a_stable_order() {
    let kinds = Kinds {
        head: true,
        index: false,
        refs: true,
        worktree: true,
    };
    assert_eq!(kinds.names(), vec!["head", "refs", "worktree"]);
    assert!(Kinds::default().is_empty());
    assert!(!kinds.is_empty());
}

#[test]
fn stamps_report_only_the_files_that_moved() {
    let dir = tempfile::tempdir().unwrap();
    let root = std::fs::canonicalize(dir.path()).unwrap();
    std::fs::write(root.join("HEAD"), "ref: refs/heads/main\n").unwrap();
    std::fs::write(root.join("index"), "i").unwrap();
    let l = Layout {
        root: to_canon(&root),
        git_dir: to_canon(&root),
        common_dir: to_canon(&root),
    };
    let before = Stamps::read(&l);
    assert_eq!(Stamps::read(&l).diff(&before), Kinds::default());

    std::fs::write(root.join("index"), "a different index").unwrap();
    let moved = Stamps::read(&l).diff(&before);
    assert!(moved.index && !moved.head && !moved.refs);

    std::fs::write(root.join("packed-refs"), "# pack-refs\n").unwrap();
    assert!(Stamps::read(&l).diff(&before).refs);
}

#[test]
fn worktree_dirs_skip_ignored_and_git_directories_and_report_the_budget() {
    let dir = tempfile::tempdir().unwrap();
    let root = std::fs::canonicalize(dir.path()).unwrap();
    std::fs::create_dir_all(root.join(".git/objects")).unwrap();
    std::fs::create_dir_all(root.join("src/deep/er")).unwrap();
    std::fs::create_dir_all(root.join("node_modules/pkg")).unwrap();
    std::fs::create_dir_all(root.join("nested/ignored_here")).unwrap();
    std::fs::write(root.join(".gitignore"), "node_modules/\n").unwrap();
    std::fs::write(root.join("nested/.gitignore"), "ignored_here/\n").unwrap();

    let (dirs, truncated) = collect_worktree_dirs(&root, 100);
    assert!(!truncated);
    let rel: BTreeSet<String> = dirs
        .iter()
        .map(|d| {
            d.strip_prefix(&root)
                .unwrap()
                .to_string_lossy()
                .replace('\\', "/")
        })
        .collect();
    for expected in ["", "src", "src/deep", "src/deep/er", "nested"] {
        assert!(rel.contains(expected), "{expected} missing from {rel:?}");
    }
    for unexpected in [
        ".git",
        ".git/objects",
        "node_modules",
        "node_modules/pkg",
        "nested/ignored_here",
    ] {
        assert!(!rel.contains(unexpected), "{unexpected} should be skipped");
    }

    let (limited, cut) = collect_worktree_dirs(&root, 2);
    assert_eq!(limited.len(), 2);
    assert!(cut);
    assert_eq!(limited[0], root, "the root always comes first");
}

#[test]
fn ref_dirs_include_namespaces() {
    let dir = tempfile::tempdir().unwrap();
    let common = dir.path();
    std::fs::create_dir_all(common.join("refs/heads/feature")).unwrap();
    std::fs::create_dir_all(common.join("refs/remotes/origin")).unwrap();
    let dirs = collect_ref_dirs(common, 100);
    let rel: BTreeSet<_> = dirs
        .iter()
        .map(|d| {
            d.strip_prefix(common)
                .unwrap()
                .to_string_lossy()
                .replace('\\', "/")
        })
        .collect();
    for expected in [
        "refs",
        "refs/heads",
        "refs/heads/feature",
        "refs/remotes",
        "refs/remotes/origin",
    ] {
        assert!(rel.contains(expected), "{expected}");
    }
    assert_eq!(collect_ref_dirs(common, 2).len(), 2);
}
