use std::fs;
use std::sync::OnceLock;
use std::time::{Duration, SystemTime};

use super::history::WorktreeDivergence;
use super::{state, Batch, Request, WorktreeDetails, WorktreeOperation};
use crate::modules::git::testutil::{git_command, TestRepo};

fn inspect(repo: &TestRepo) -> WorktreeDetails {
    let request = Request::start(&repo.path(), "state".into()).unwrap();
    let job = &request.job;
    let batch = Batch::prepare(job, &repo.registry, &repo.path(), &repo.ws, None).unwrap();
    batch
        .detail(
            job,
            &repo.registry,
            batch.catalog.repo.git_path.clone(),
            &OnceLock::new(),
        )
        .unwrap()
        .detail
}

#[test]
fn a_merge_conflict_is_counted_separately_from_a_partially_staged_edit() {
    let repo = TestRepo::new();
    repo.git(&["checkout", "-qb", "peer"]);
    repo.write("README.md", "peer\n");
    repo.commit_all("peer edit");
    repo.git(&["checkout", "-q", "main"]);
    repo.write("README.md", "main\n");
    repo.commit_all("main edit");
    repo.write("partial", "original\n");
    repo.commit_all("local file");
    repo.git(&["remote", "add", "origin", "."]);
    repo.git(&["update-ref", "refs/remotes/origin/peer", "peer"]);
    repo.git(&["branch", "--set-upstream-to=origin/peer"]);
    let merge = git_command(&repo.root, &["merge", "--no-edit", "peer"])
        .output()
        .unwrap();
    assert_eq!(merge.status.code(), Some(1));
    repo.write("partial", "index\n");
    repo.write("staged only", "new\n");
    repo.git(&["add", "partial", "staged only"]);
    repo.write("partial", "working copy\n");
    repo.write("new/one", "one\n");
    repo.write("new/two", "two\n");

    let detail = inspect(&repo);
    assert_eq!(detail.operations, Some(vec![WorktreeOperation::Merge]));
    let changes = detail.status_snapshot.unwrap().changes;
    assert!(!changes.submodule_contents_skipped);
    assert_eq!(
        (
            changes.staged,
            changes.unstaged,
            changes.untracked,
            changes.conflicted
        ),
        (2, 1, 2, 1)
    );
    assert_eq!(changes.upstream.as_deref(), Some("origin/peer"));
    assert_eq!(
        changes.upstream_divergence,
        Some(WorktreeDivergence {
            ahead: 2,
            behind: 1
        })
    );

    repo.git(&["update-ref", "-d", "refs/remotes/origin/peer"]);
    let gone = inspect(&repo).status_snapshot.unwrap().changes;
    assert_eq!(gone.upstream.as_deref(), Some("origin/peer"));
    assert_eq!(gone.upstream_divergence, None);
    assert!(!repo.exists(".git/FETCH_HEAD"));
}

#[test]
fn unborn_and_detached_checkouts_keep_their_own_state() {
    let repo = TestRepo::unborn();
    repo.write("first", "initial\n");
    repo.git(&["add", "first"]);
    let unborn = inspect(&repo);
    assert_eq!(unborn.head, None);
    assert_eq!(unborn.status_snapshot.unwrap().changes.staged, 1);

    let commit = repo.commit_all("initial");
    repo.git(&["checkout", "-q", "--detach"]);
    fs::remove_file(repo.root.join("first")).unwrap();
    let detached = inspect(&repo);
    assert_eq!(detached.head, Some(commit));
    let changes = detached.status_snapshot.unwrap().changes;
    assert_eq!(changes.unstaged, 1);
    assert_eq!(changes.upstream, None);
    assert_eq!(changes.upstream_divergence, None);
}

#[test]
fn operation_markers_distinguish_mailbox_and_suppress_duplicate_sequencers() {
    use WorktreeOperation::*;
    for (marker, expected) in [
        ("rebase-merge/interactive", Rebase),
        ("rebase-apply/rebasing", Rebase),
        ("rebase-apply/applying", ApplyMailbox),
        ("sequencer/todo", Sequencer),
        ("CHERRY_PICK_HEAD", CherryPick),
        ("REVERT_HEAD", Revert),
        ("BISECT_LOG", Bisect),
    ] {
        let dir = tempfile::tempdir().unwrap();
        let write = |name: &str| {
            let path = dir.path().join(name);
            fs::create_dir_all(path.parent().unwrap()).unwrap();
            fs::write(path, "").unwrap();
        };
        write(marker);
        match expected {
            CherryPick | Revert => write("sequencer/todo"),
            Bisect => write("BISECT_START"),
            _ => {}
        }
        assert_eq!(
            state::operations(dir.path()).unwrap(),
            [expected],
            "{marker}"
        );
    }
}

#[test]
fn inspection_does_not_refresh_the_index_or_run_the_filesystem_monitor() {
    let repo = TestRepo::new();
    fs::File::options()
        .write(true)
        .open(repo.root.join("README.md"))
        .unwrap()
        .set_modified(SystemTime::UNIX_EPOCH + Duration::from_secs(946_684_800))
        .unwrap();
    repo.write(".git/monitor", "#!/bin/sh\n: > .git/monitor-ran\n");
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        fs::set_permissions(
            repo.root.join(".git/monitor"),
            fs::Permissions::from_mode(0o700),
        )
        .unwrap();
    }
    repo.git(&["config", "core.fsmonitor", ".git/monitor"]);
    let snapshot = || {
        ["index", "HEAD", "config"].map(|name| {
            let file = repo.root.join(".git").join(name);
            (
                fs::read(&file).unwrap(),
                fs::metadata(file).unwrap().modified().unwrap(),
            )
        })
    };
    let before = snapshot();
    let detail = inspect(&repo);
    assert_eq!(detail.status_snapshot.unwrap().changes.unstaged, 0);
    assert_eq!(detail.operations, Some(Vec::new()));
    assert_eq!(snapshot(), before);
    for name in [
        "monitor-ran",
        "index.lock",
        "HEAD.lock",
        "config.lock",
        "FETCH_HEAD",
    ] {
        assert!(!repo.exists(&format!(".git/{name}")), "{name}");
    }
}

thread_local! {
    pub(super) static BEFORE_STATUS: std::cell::Cell<fn(&std::path::Path)> = const { std::cell::Cell::new(|_| {}) };
}

#[test]
fn status_cannot_run_a_configured_filter_after_attributes_change() {
    for driver in ["clean", "process"] {
        late_filter(driver, true);
    }
    late_filter("clean", false);
}

fn late_filter(driver: &str, edit: bool) {
    let repo = TestRepo::new();
    repo.write(".gitattributes", "");
    repo.git(&[
        "config",
        &format!("filter.fixture.{driver}"),
        "git version > .git/filter-ran",
    ]);
    assert!(inspect(&repo).status_snapshot.is_some());
    if edit {
        repo.write("README.md", "# edit\n");
        fs::File::options()
            .write(true)
            .open(repo.root.join("README.md"))
            .unwrap()
            .set_modified(SystemTime::UNIX_EPOCH + Duration::from_secs(946_684_800))
            .unwrap();
    }
    BEFORE_STATUS.with(|hook| {
        hook.set(|root| {
            fs::write(root.join(".gitattributes"), "README.md filter=fixture\n").unwrap();
        })
    });
    let detail = inspect(&repo);
    assert_eq!(
        fs::read_to_string(repo.root.join(".gitattributes")).unwrap(),
        "README.md filter=fixture\n"
    );
    assert!(!repo.exists(".git/filter-ran"));
    assert!(detail.status_snapshot.is_none());
    assert!(detail.unavailable.is_some());
}

#[test]
fn filtered_paths_are_declined_even_when_the_driver_name_looks_like_an_attribute_state() {
    let repo = TestRepo::new();
    repo.write("README.md", "modified\n");
    #[cfg(windows)]
    let _exclusive = {
        use std::os::windows::fs::OpenOptionsExt;
        fs::File::options()
            .read(true)
            .share_mode(0)
            .open(repo.root.join("README.md"))
            .unwrap()
    };
    for driver in ["fixture", "unset", "unspecified"] {
        repo.write(".gitattributes", &format!("README.md filter={driver}\n"));
        let detail = inspect(&repo);
        assert!(detail.status_snapshot.is_none(), "{driver}");
        assert!(
            detail
                .unavailable
                .as_deref()
                .is_some_and(|error| error.contains("filter")),
            "{driver}"
        );
    }
}
