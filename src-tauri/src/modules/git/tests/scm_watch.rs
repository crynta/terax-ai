use super::tests::{engine_for, events, touched};
use super::*;
use crate::modules::git::{operations, testutil::TestRepo};
use crate::modules::scm::{reconcile_status, summary_from_info};
use crate::modules::state_stream::StateStream;
use terax_state::scm::{RefreshMode, RefreshQueue, ScmModel};
use terax_state::{Change, Response};

#[cfg(windows)]
#[path = "live_watch.rs"]
mod live;

const TOPIC: &str = "git:r1:files";

fn poll(stream: &StateStream, since: u64) -> Response {
    stream
        .test_hub()
        .begin_poll("test", since)
        .unwrap()
        .timeout()
        .unwrap()
}

fn publish(repo: &TestRepo, model: &mut ScmModel, stream: &StateStream) {
    let status = operations::status(&repo.registry, &repo.path(), &repo.ws).unwrap();
    let (_, files) = reconcile_status(model, model.summary.clone().unwrap(), status);
    if !files.upsert.is_empty() || !files.remove.is_empty() {
        stream.publish(TOPIC, Change::Entities(files));
    }
}

#[test]
fn watcher_events_publish_only_the_affected_status_entities() {
    let repo = TestRepo::new();
    repo.write("dir/a", "base a");
    repo.write("dir/b", "base b");
    repo.commit_all("initial tree");
    repo.write("dir/b", "already changed");

    let (mut engine, host, key, layout) = engine_for(&repo);
    engine.subscribe(key.clone(), layout.clone());
    let info = operations::resolve_repo(&repo.registry, &repo.path(), &repo.ws)
        .unwrap()
        .unwrap();
    let mut model = ScmModel::opened(summary_from_info(info));
    let stream = StateStream::default();
    let hub = stream.test_hub();
    hub.open_window("test");
    hub.set_subscribed("test", TOPIC.into(), true).unwrap();
    publish(&repo, &mut model, &stream);
    let initial = poll(&stream, 0);
    assert!(initial.snapshot);

    repo.write("dir/a", "new change");
    engine.flush(touched(&[&to_canon(repo.root.join("dir"))]));
    let mut queue = RefreshQueue::default();
    for _ in events(&host) {
        queue.request(Duration::ZERO, RefreshMode::Local, true);
    }
    assert_eq!(
        queue.take_due(Duration::from_millis(200)),
        Some(RefreshMode::Local)
    );
    publish(&repo, &mut model, &stream);
    let patch = poll(&stream, initial.rev);
    assert!(!patch.snapshot);
    assert_eq!(patch.frames.len(), 1);
    let Change::Entities(files) = &patch.frames[0].change else {
        panic!("expected a sparse status patch");
    };
    assert_eq!(
        files.upsert.keys().map(String::as_str).collect::<Vec<_>>(),
        ["dir/a"]
    );
    assert!(files.remove.is_empty());

    engine.unsubscribe(&key);
    hub.set_subscribed("test", TOPIC.into(), false).unwrap();
    stream.remove_topic(TOPIC);
    model = ScmModel::opened(model.summary.take().unwrap());
    repo.write("dir/b", "base b");
    engine.flush(touched(&[&to_canon(repo.root.join("dir"))]));
    assert!(events(&host).is_empty());

    engine.subscribe(key, layout);
    hub.set_subscribed("test", TOPIC.into(), true).unwrap();
    publish(&repo, &mut model, &stream);
    let reopened = poll(&stream, patch.rev);
    assert!(reopened.snapshot);
    assert_eq!(reopened.frames.len(), 1);
    let Change::Replace(files) = &reopened.frames[0].change else {
        panic!("expected a replacement snapshot after reopening");
    };
    assert!(files.get("dir/a").is_some());
    assert!(files.get("dir/b").is_none());
}

#[test]
fn a_thousand_worktree_changes_deliver_one_files_frame() {
    let repo = TestRepo::new();
    let (mut engine, host, key, layout) = engine_for(&repo);
    engine.subscribe(key, layout);
    let info = operations::resolve_repo(&repo.registry, &repo.path(), &repo.ws)
        .unwrap()
        .unwrap();
    let mut model = ScmModel::opened(summary_from_info(info));
    let stream = StateStream::default();
    let hub = stream.test_hub();
    hub.open_window("test");
    hub.set_subscribed("test", TOPIC.into(), true).unwrap();
    let initial = poll(&stream, 0);

    let mut queue = RefreshQueue::default();
    let root = to_canon(&repo.root);
    for i in 0..1000 {
        repo.write(&format!("new-{i}"), "new");
        engine.flush(touched(&[&root]));
        assert_eq!(events(&host), vec![vec!["worktree"]]);
        queue.request(Duration::from_millis(i / 10), RefreshMode::Local, true);
    }
    assert_eq!(queue.take_due(Duration::from_millis(199)), None);
    assert_eq!(
        queue.take_due(Duration::from_millis(200)),
        Some(RefreshMode::Local)
    );
    publish(&repo, &mut model, &stream);
    let patch = poll(&stream, initial.rev);
    assert_eq!(patch.frames.len(), 1);
    assert_eq!(model.files().len(), 1000);
    queue.completed(Duration::from_millis(200));
    assert_eq!(queue.take_due(Duration::from_secs(60)), None);
}

#[test]
fn watcher_changes_route_by_resolved_repo_and_preserve_matching_kind_order() {
    let kinds = ["index", "worktree"];
    assert_eq!(
        matching_kinds("/repo/a", &kinds, "/repo/a", None).collect::<Vec<_>>(),
        kinds
    );
    assert!(matching_kinds("/repo/a", &kinds, "/repo/b", None)
        .next()
        .is_none());
    assert!(
        matching_kinds("/repo/a", &kinds, "/repo/a", Some(&["refs", "head"]))
            .next()
            .is_none()
    );
    assert_eq!(
        matching_kinds(
            "/repo/a",
            &["head", "worktree"],
            "/repo/a",
            Some(&["refs", "head"])
        )
        .collect::<Vec<_>>(),
        ["head"]
    );
}
