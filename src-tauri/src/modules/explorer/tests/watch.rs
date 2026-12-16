use super::*;
use crate::modules::state_stream::StateStream;
use std::collections::BTreeSet;
use std::path::Path;
use terax_state::explorer::{Entry, Explorer, Preferences};
use terax_state::{Change, Entities};

const TOPIC: &str = "explorer:test-root";

fn read_listing(path: &str, git_decorations: bool) -> Vec<Entry> {
    super::super::tree::read_dir_unsorted(Path::new(path), true, git_decorations)
        .unwrap()
        .into_iter()
        .map(|entry| Entry {
            name: entry.name,
            kind: entry.kind,
            gitignored: entry.gitignored,
            size: entry.size,
            mtime: entry.mtime,
        })
        .collect()
}

fn initial(dir: &Path) -> (Shared, Explorer, StateStream, u64) {
    let raw = to_canon(dir);
    let mut set = WatchSet::default();
    assert!(set.add_dir(raw.clone(), dir.to_owned()));
    let baseline = ListingSnapshot::read(dir, &plan::listing_signature);
    set.record_listing(&raw, baseline.signature);
    set.record_listing_stamp(&raw, baseline.stamp);
    let shared = Shared {
        set: Mutex::new(set),
        dirs: Arc::new(RwLock::new(Arc::new(DirSet::new()))),
    };

    let mut explorer = Explorer::new(raw.clone(), Preferences::default());
    let mut initial = Entities::default();
    explorer.reconcile(&raw, Ok(read_listing(&raw, false)), &mut initial);
    let stream = StateStream::default();
    stream.publish(TOPIC, Change::Entities(initial));
    let hub = stream.test_hub();
    hub.open_window("window");
    assert!(hub.set_subscribed("window", TOPIC.into(), true).unwrap());
    let revision = hub.begin_poll("window", 0).unwrap().timeout().unwrap().rev;
    (shared, explorer, stream, revision)
}

fn drain(pending: Pending, shared: &Shared, model: &mut Explorer, stream: &StateStream) {
    let mut delta = Entities::default();
    for dir in resolve_changes(pending, shared).report {
        model.reconcile(&dir, Ok(read_listing(&dir, false)), &mut delta);
    }
    if !delta.upsert.is_empty() || !delta.remove.is_empty() {
        stream.publish(TOPIC, Change::Entities(delta));
    }
}

#[test]
fn one_native_listing_change_only_publishes_affected_rows() {
    let dir = tempfile::tempdir().unwrap();
    let dir = dir.path().canonicalize().unwrap();
    std::fs::write(dir.join("before"), "").unwrap();
    std::fs::write(dir.join("untouched"), "").unwrap();
    let (shared, mut model, stream, revision) = initial(&dir);
    let (tx, rx) = mpsc::channel();
    let mut backend = PlatformBackend::new(Sink {
        tx,
        dirs: shared.dirs.clone(),
        index: FileIndexState::default(),
    })
    .unwrap();
    {
        let set = shared.set.lock().unwrap();
        *shared.dirs.write().unwrap() = Arc::new(set.snapshot());
        backend.sync(&set);
    }
    std::fs::rename(dir.join("before"), dir.join("after")).unwrap();
    let deadline = Instant::now() + Duration::from_secs(5);
    let response = loop {
        let event = rx
            .recv_timeout(deadline.saturating_duration_since(Instant::now()))
            .expect("the platform watcher must report the rename");
        let mut pending = Pending::default();
        pending.merge(event);
        drain(pending, &shared, &mut model, &stream);
        let response = stream
            .test_hub()
            .begin_poll("window", revision)
            .unwrap()
            .timeout()
            .unwrap();
        if !response.frames.is_empty() {
            break response;
        }
    };
    let [frame] = response.frames.as_slice() else {
        panic!("expected one delta frame")
    };
    let Change::Entities(delta) = &frame.change else {
        panic!("expected an entity delta")
    };
    assert_eq!(delta.remove, BTreeSet::from([to_canon(dir.join("before"))]));
    assert_eq!(
        delta.upsert.keys().cloned().collect::<BTreeSet<_>>(),
        BTreeSet::from([to_canon(&dir), to_canon(dir.join("after"))])
    );
}

#[test]
fn thousand_native_changes_in_one_burst_publish_one_bounded_delta() {
    let dir = tempfile::tempdir().unwrap();
    let dir = dir.path().canonicalize().unwrap();
    std::fs::write(dir.join("0"), "").unwrap();
    let (shared, mut model, stream, revision) = initial(&dir);
    let mut pending = Pending::default();
    let key = to_canon(&dir);
    for i in 1..=1000 {
        std::fs::rename(dir.join((i - 1).to_string()), dir.join(i.to_string())).unwrap();
        pending.merge(Batch {
            dirs: vec![key.clone()],
            listing: plan::ListingChange {
                forced: true,
                ..Default::default()
            },
            ..Batch::default()
        });
    }
    drain(pending, &shared, &mut model, &stream);
    let response = stream
        .test_hub()
        .begin_poll("window", revision)
        .unwrap()
        .timeout()
        .unwrap();
    assert!(!response.snapshot);
    let [frame] = response.frames.as_slice() else {
        panic!("expected one delta frame")
    };
    let Change::Entities(delta) = &frame.change else {
        panic!("expected an entity delta")
    };
    assert_eq!(delta.remove, BTreeSet::from([to_canon(dir.join("0"))]));
    assert_eq!(
        delta.upsert.keys().cloned().collect::<BTreeSet<_>>(),
        BTreeSet::from([key, to_canon(dir.join("1000"))])
    );
}

#[test]
fn editing_gitignore_updates_the_affected_row_decoration() {
    let temp = tempfile::tempdir().unwrap();
    let dir = temp.path().canonicalize().unwrap();
    let raw = to_canon(&dir);
    std::fs::create_dir(dir.join(".git")).unwrap();
    std::fs::write(dir.join(".gitignore"), "# baseline\n").unwrap();
    std::fs::write(dir.join("note.txt"), "").unwrap();
    let (shared, _, _, _) = initial(&dir);
    let mut tree = Explorer::new(
        raw.clone(),
        Preferences {
            show_hidden: false,
            git_decorations: true,
        },
    );
    tree.reconcile(&raw, Ok(read_listing(&raw, true)), &mut Entities::default());

    std::fs::write(dir.join(".gitignore"), "note.txt\n").unwrap();
    let mut pending = Pending::default();
    pending.merge(Batch {
        dirs: vec![raw.clone()],
        listing: plan::ListingChange {
            content_only: true,
            forced: false,
        },
        ..Batch::default()
    });
    assert_eq!(
        resolve_changes(pending, &shared).report.as_slice(),
        std::slice::from_ref(&raw)
    );
    let mut delta = Entities::default();
    tree.reconcile(&raw, Ok(read_listing(&raw, true)), &mut delta);
    let path = to_canon(dir.join("note.txt"));
    assert_eq!(delta.upsert.len(), 1);
    assert_eq!(delta.upsert[&path]["entry"]["gitignored"], true);
}
