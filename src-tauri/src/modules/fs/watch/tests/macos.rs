use super::*;
use crate::modules::fs::index::FileIndexState;
use crate::modules::fs::to_canon;
use plan::Batch;
use std::sync::mpsc::{self, Receiver};
use std::sync::{Arc, RwLock};
use std::time::{Duration, Instant};

struct Fixture {
    backend: FsEvents,
    sink: Sink,
    rx: Receiver<Batch>,
    set: WatchSet,
}

impl Fixture {
    fn new() -> Self {
        let (tx, rx) = mpsc::channel();
        let sink = Sink {
            tx,
            dirs: Arc::new(RwLock::new(Arc::new(plan::DirSet::new()))),
            index: FileIndexState::default(),
        };
        Self {
            backend: FsEvents::new(sink.clone()).unwrap(),
            sink,
            rx,
            set: WatchSet::default(),
        }
    }

    fn watch_unsettled(&mut self, dir: &Path) {
        let canonical = std::fs::canonicalize(dir).unwrap();
        self.set.add_dir(to_canon(&canonical), canonical);
        *self.sink.dirs.write().unwrap() = Arc::new(self.set.snapshot());
        self.backend.sync(&self.set);
    }

    fn watch(&mut self, dir: &Path) {
        self.watch_unsettled(dir);
        // FSEvents attaches asynchronously; let the stream become live.
        std::thread::sleep(Duration::from_millis(300));
    }

    fn drain(&self, wait: Duration) -> Vec<String> {
        let deadline = Instant::now() + wait;
        let mut dirs = Vec::new();
        while let Some(left) = deadline.checked_duration_since(Instant::now()) {
            if let Ok(batch) = self.rx.recv_timeout(left.min(Duration::from_millis(100))) {
                dirs.extend(batch.dirs);
            }
        }
        dirs.sort();
        dirs.dedup();
        dirs
    }
}

fn canon(path: &Path) -> String {
    to_canon(std::fs::canonicalize(path).unwrap())
}

#[test]
fn changes_in_a_watched_directory_report_that_directory_only() {
    let root = tempfile::tempdir().unwrap();
    std::fs::create_dir_all(root.path().join("src/nested")).unwrap();
    std::fs::create_dir_all(root.path().join("node_modules/pkg")).unwrap();
    let mut fx = Fixture::new();
    fx.watch(&root.path().join("src"));
    fx.drain(Duration::from_millis(300));

    std::fs::write(root.path().join("src/a.txt"), "one").unwrap();
    assert_eq!(
        fx.drain(Duration::from_millis(900)),
        vec![canon(&root.path().join("src"))]
    );

    // Content edits of an existing file are directory events too.
    std::fs::write(root.path().join("src/a.txt"), "two, longer").unwrap();
    assert_eq!(
        fx.drain(Duration::from_millis(900)),
        vec![canon(&root.path().join("src"))]
    );

    // A subdirectory nobody expanded is not reported.
    std::fs::write(root.path().join("src/nested/b.txt"), "x").unwrap();
    assert!(fx.drain(Duration::from_millis(900)).is_empty());
}

#[test]
fn a_burst_of_file_events_collapses_to_one_directory_report() {
    let root = tempfile::tempdir().unwrap();
    std::fs::create_dir_all(root.path().join("out")).unwrap();
    let mut fx = Fixture::new();
    fx.watch(root.path());
    fx.drain(Duration::from_millis(300));

    for i in 0..1500 {
        std::fs::write(root.path().join(format!("out/f{i}.txt")), "x").unwrap();
    }
    std::fs::write(root.path().join("top.txt"), "x").unwrap();
    let reported = fx.drain(Duration::from_millis(1200));
    assert_eq!(reported, vec![canon(root.path())]);
}

#[test]
fn heavy_directories_under_a_root_are_excluded_unless_something_in_them_is_watched() {
    let root = tempfile::tempdir().unwrap();
    std::fs::create_dir_all(root.path().join("node_modules/pkg")).unwrap();
    std::fs::create_dir_all(root.path().join("src")).unwrap();
    let mut fx = Fixture::new();
    fx.watch(root.path());
    fx.watch(&root.path().join("src"));
    let spec = fx.backend.spec.clone().expect("stream running");
    assert_eq!(spec.roots, vec![canon(root.path())]);
    assert_eq!(
        spec.exclusions,
        vec![format!("{}/node_modules", canon(root.path()))]
    );

    fx.watch(&root.path().join("node_modules/pkg"));
    let spec = fx.backend.spec.clone().expect("stream restarted");
    assert!(
        spec.exclusions.is_empty(),
        "a watched directory inside is not excluded"
    );
    std::fs::write(root.path().join("node_modules/pkg/index.js"), "x").unwrap();
    assert!(fx
        .drain(Duration::from_millis(900))
        .contains(&canon(&root.path().join("node_modules/pkg"))));
}

#[test]
fn the_stream_is_rebuilt_only_when_the_covering_roots_change() {
    let root = tempfile::tempdir().unwrap();
    std::fs::create_dir_all(root.path().join("a/b")).unwrap();
    let mut fx = Fixture::new();
    fx.watch(root.path());
    let first = fx.backend.stream.as_ref().map(|s| s.raw as usize);
    fx.watch(&root.path().join("a"));
    fx.watch(&root.path().join("a/b"));
    assert_eq!(
        fx.backend.stream.as_ref().map(|s| s.raw as usize),
        first,
        "nested directories are covered by the existing stream"
    );
    fx.set.remove_dir(&canon(root.path()));
    fx.backend.sync(&fx.set);
    assert_eq!(
        fx.backend.spec.as_ref().map(|s| s.roots.clone()),
        Some(vec![canon(&root.path().join("a"))])
    );
}

#[test]
fn a_change_landing_while_the_stream_is_replaced_is_still_reported() {
    let root = tempfile::tempdir().unwrap();
    std::fs::create_dir_all(root.path().join("a")).unwrap();
    std::fs::create_dir_all(root.path().join("b")).unwrap();
    let mut fx = Fixture::new();
    fx.watch(&root.path().join("a"));
    fx.drain(Duration::from_millis(300));

    // The write is still inside FSEvents' coalescing window when the
    // stream is torn down for a new root; a stream that started "now"
    // would never hear of it.
    std::fs::write(root.path().join("a/during.txt"), "x").unwrap();
    // Long enough for the system to number the event, far short of the
    // latency that would deliver it.
    std::thread::sleep(Duration::from_millis(30));
    fx.watch_unsettled(&root.path().join("b"));
    assert_ne!(fx.backend.stream.as_ref().map(|s| s.raw as usize), None);
    let reported = fx.drain(Duration::from_millis(1500));
    assert!(
        reported.contains(&canon(&root.path().join("a"))),
        "lost the change: {reported:?}"
    );

    // The replacement is an ordinary live stream afterwards.
    std::fs::write(root.path().join("b/after.txt"), "x").unwrap();
    assert!(fx
        .drain(Duration::from_millis(900))
        .contains(&canon(&root.path().join("b"))));
}

#[test]
fn every_stream_reports_a_usable_resume_point() {
    let root = tempfile::tempdir().unwrap();
    let mut fx = Fixture::new();
    let before = unsafe { FSEventsGetCurrentEventId() };
    fx.watch(root.path());
    let latest = fx.backend.stream.as_ref().unwrap().latest_event_id();
    assert_ne!(latest, fs::kFSEventStreamEventIdSinceNow, "no sentinel");
    assert!(latest >= before && latest <= unsafe { FSEventsGetCurrentEventId() });
    std::fs::write(root.path().join("a.txt"), "x").unwrap();
    fx.drain(Duration::from_millis(600));
    assert!(fx.backend.stream.as_ref().unwrap().latest_event_id() > latest);
}

#[test]
fn a_resume_point_survives_a_failed_start_and_is_dropped_when_nothing_is_watched() {
    let root = tempfile::tempdir().unwrap();
    std::fs::create_dir_all(root.path().join("a")).unwrap();
    let mut fx = Fixture::new();
    fx.watch(&root.path().join("a"));
    let latest = fx.backend.stream.as_ref().unwrap().latest_event_id();
    // Replacing the stream remembers where the old one stopped...
    fx.backend.stream = None;
    fx.backend.resume_from = Some(latest);
    fx.backend.spec = None;
    fx.backend.sync(&fx.set);
    assert!(fx.backend.stream.is_some());
    assert_eq!(fx.backend.resume_from, None, "consumed by a running stream");
    // ...and unwatching everything forgets it: there is no gap to cover.
    fx.set.remove_dir(&canon(&root.path().join("a")));
    fx.backend.resume_from = Some(latest);
    fx.backend.sync(&fx.set);
    assert!(fx.backend.stream.is_none());
    assert_eq!(fx.backend.resume_from, None);
}

#[test]
fn failed_replacement_keeps_the_live_roots_and_exclusions_until_retry() {
    let root = tempfile::tempdir().unwrap();
    let repo = root.path().join("repo");
    let refs = repo.join(".git/refs");
    let sibling = root.path().join("repo-other");
    std::fs::create_dir_all(&refs).unwrap();
    std::fs::create_dir(&sibling).unwrap();
    let repo = std::fs::canonicalize(repo).unwrap();
    let refs = std::fs::canonicalize(refs).unwrap();
    let sibling = std::fs::canonicalize(sibling).unwrap();
    let mut fx = Fixture::new();
    fx.watch_unsettled(&repo);
    let active = fx.backend.stream.as_ref().unwrap().raw;
    let spec = fx.backend.spec.clone().unwrap();
    assert_eq!(spec.exclusions, vec![canon(&repo.join(".git"))]);

    // An unrepresentable root deterministically fails conversion to a CFArray.
    // The other roots must not be accepted as a partial replacement.
    let bad = format!("{}/bad\0root", canon(root.path()));
    fx.set.add_dir(bad.clone(), bad.clone().into());
    fx.set.add_dir(canon(&refs), refs.clone());
    fx.watch_unsettled(&sibling);
    for _ in 0..2 {
        assert_eq!(fx.backend.stream.as_ref().unwrap().raw, active);
        assert_eq!(fx.backend.spec.as_ref(), Some(&spec));
        assert!(fx.backend.covers(std::slice::from_ref(&repo)));
        assert!(!fx.backend.covers(std::slice::from_ref(&sibling)));
        assert!(!fx.backend.covers(std::slice::from_ref(&refs)));
        assert!(!fx.backend.covers(&[repo.clone(), sibling.clone()]));
        assert!(fx.backend.resume_from.is_some());
        fx.backend.sync(&fx.set);
    }

    fx.set.remove_dir(&bad);
    *fx.sink.dirs.write().unwrap() = Arc::new(fx.set.snapshot());
    fx.backend.sync(&fx.set);
    assert!(fx.backend.covers(&[repo, sibling, refs]));
    assert_eq!(fx.backend.resume_from, None);
}

#[test]
fn failed_start_without_any_usable_root_preserves_the_previous_stream() {
    let root = tempfile::tempdir().unwrap();
    let mut fx = Fixture::new();
    fx.watch_unsettled(root.path());
    let active = fx.backend.stream.as_ref().unwrap().raw;
    let mut unavailable = WatchSet::default();
    unavailable.add_dir("/bad\0root".into(), "/bad\0root".into());
    fx.backend.sync(&unavailable);
    assert_eq!(fx.backend.stream.as_ref().unwrap().raw, active);
    assert!(fx
        .backend
        .covers(&[std::fs::canonicalize(root.path()).unwrap()]));

    fx.backend.sync(&WatchSet::default());
    assert!(fx.backend.stream.is_none());
    assert!(fx.backend.spec.is_none());
    assert!(fx.backend.resume_from.is_none());
}

#[test]
fn unwatching_everything_stops_the_stream() {
    let root = tempfile::tempdir().unwrap();
    let mut fx = Fixture::new();
    fx.watch(root.path());
    assert!(fx.backend.stream.is_some());
    fx.set.remove_dir(&canon(root.path()));
    fx.backend.sync(&fx.set);
    assert!(fx.backend.stream.is_none());
    std::fs::write(root.path().join("late.txt"), "x").unwrap();
    assert!(fx.drain(Duration::from_millis(600)).is_empty());
}
