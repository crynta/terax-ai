use super::history::{WorktreeDivergence, WorktreeMergeReason, WorktreeMerged};
use super::state::WorktreeOperation;
use super::*;
use crate::modules::git::testutil::{git_command, git_in, scratch, TestRepo};
use std::fs;

fn add(repo: &TestRepo, root: &Path, branch: &str) -> PathBuf {
    let path = root.join(format!("checkout {branch} é"));
    repo.git(&[
        "worktree",
        "add",
        "-q",
        "-b",
        branch,
        path.to_str().unwrap(),
    ]);
    path
}

fn commit(dir: &Path, file: &str, body: &str) {
    fs::write(dir.join(file), body).unwrap();
    git_in(dir, &["add", "--", file]);
    git_in(dir, &["commit", "-qm", file]);
}

fn remote_head(repo: &TestRepo, name: &str) {
    let target = format!("refs/remotes/{name}/trunk");
    repo.git(&["update-ref", &target, "HEAD"]);
    repo.git(&[
        "symbolic-ref",
        &format!("refs/remotes/{name}/HEAD"),
        &target,
    ]);
}

async fn details(repo: &TestRepo, path: &Path) -> WorktreeDetails {
    let batch = Batch::prepare(
        &repo.registry,
        &repo.path(),
        &repo.ws,
        Some("refs/heads/main"),
        &[path.to_string_lossy().into_owned()],
    )
    .unwrap();
    let mut result = batch.run().await.unwrap().worktrees;
    assert_eq!(result.len(), 1);
    result.pop().unwrap()
}

#[test]
fn broken_remote_head_does_not_hide_checkout_dates_or_override_a_bad_choice() {
    let repo = TestRepo::new();
    let remote = repo.root.join(".git/refs/remotes/broken");
    fs::create_dir_all(&remote).unwrap();
    fs::write(remote.join("HEAD"), b"broken reference\n").unwrap();
    let date = repo
        .git(&["log", "-1", "--format=%ct"])
        .trim()
        .parse::<i64>()
        .unwrap();
    for selected in [None, Some("main")] {
        let listing = overview(&repo.registry, &repo.path(), &repo.ws, selected, None).unwrap();
        let WorktreeDefault::Unknown { reason, .. } = listing.default_branch else {
            panic!("invalid or unreadable default");
        };
        if selected.is_some() {
            assert_eq!(reason, "Choose a local or remote-tracking branch.");
        }
        assert_eq!(listing.worktrees[0].last_commit, Some(date));
    }
}

#[test]
fn a_missing_detached_commit_keeps_the_other_checkout_dates() {
    let repo = TestRepo::new();
    let (_keep, base) = scratch();
    let readable = base.join("readable");
    let missing = base.join("missing");
    for path in [&readable, &missing] {
        repo.git(&["worktree", "add", "-q", "--detach", path.to_str().unwrap()]);
    }
    commit(&readable, "local", "detached");
    let head = git_in(&readable, &["rev-parse", "HEAD"]);
    let date = git_in(&readable, &["log", "-1", "--format=%ct"]);
    let absent = "a".repeat(head.trim().len());
    let admin = git_in(&missing, &["rev-parse", "--absolute-git-dir"]);
    fs::write(Path::new(admin.trim()).join("HEAD"), format!("{absent}\n")).unwrap();

    let listing = overview(&repo.registry, &repo.path(), &repo.ws, None, None).unwrap();
    let date_for = |oid: &str| {
        listing
            .worktrees
            .iter()
            .find(|row| row.entry.detached && row.entry.head.as_deref() == Some(oid))
            .unwrap()
            .last_commit
    };
    assert_eq!(date_for(&absent), None);
    assert_eq!(date_for(head.trim()), Some(date.trim().parse().unwrap()));
}

#[test]
fn unstaging_an_addition_during_the_diff_never_reports_partial_line_totals() {
    let repo = TestRepo::new();
    repo.write("README.md", "updated\n");
    repo.write("new", "one line\n");
    let (root, entries) =
        worktree::listed_repository(&repo.registry, &repo.path(), &repo.ws).unwrap();
    for add in [&["add", "new"][..], &["add", "-N", "new"][..]] {
        repo.git(add);
        let (before, _) = state::status(&root, &entries[0]).unwrap();
        assert_eq!(state::line_totals(&root, &before, vec![]).unwrap().added, 2);
        repo.git(&["restore", "--staged", "--", "new"]);
        assert!(
            state::line_totals(&root, &before, vec![]).is_none(),
            "partial totals after {add:?} and reset"
        );
        assert!(repo.root.join("new").is_file());
    }
}

#[tokio::test]
async fn separate_git_directory_from_a_linked_root_needs_one_verified_main_checkout() {
    let repo = TestRepo::new();
    let (_keep, base) = scratch();
    let admin = base.join("git storage");
    repo.git(&["init", "-q", "--separate-git-dir", admin.to_str().unwrap()]);
    repo.write("edit", "local\n");
    let linked = add(&repo, &base, "linked");
    let root = linked.to_str().unwrap();
    let registry = WorkspaceRegistry::default();
    registry.authorize(&linked).unwrap();
    let listing = || worktree::listed_repository(&registry, root, &repo.ws).unwrap();
    let (_, entries) = listing();
    assert!(entries[0].is_main);
    assert!(
        !entries[0].exists && entries[0].access_error.is_some(),
        "{entries:?}"
    );
    assert!(!registry.is_authorized(&fs::canonicalize(&repo.root).unwrap()));

    let copy = base.join("copied checkout");
    fs::create_dir(&copy).unwrap();
    fs::copy(repo.root.join(".git"), copy.join(".git")).unwrap();
    registry.authorize(&copy).unwrap();
    let (_, entries) = listing();
    assert!(!entries[0].exists && entries[0].access_error.is_some());

    repo.git(&["config", "core.worktree", &repo.path()]);
    let (_, entries) = listing();
    assert!(!entries[0].exists && entries[0].access_error.is_some());
    registry.authorize(&repo.root).unwrap();
    let (source, entries) = listing();
    assert!(paths::same(Path::new(&entries[0].path), &repo.root));
    let common = common_dir(&source).unwrap();
    let (target, dir) = checkout(&registry, &source, &common, &entries[0]).unwrap();
    assert_eq!(dir, fs::canonicalize(&admin).unwrap());
    assert_eq!(target.local_path, fs::canonicalize(&repo.root).unwrap());
    let details = Batch::prepare(
        &registry,
        root,
        &repo.ws,
        Some("refs/heads/main"),
        &[repo.path()],
    )
    .unwrap()
    .run()
    .await
    .unwrap();
    assert_eq!(details.worktrees.len(), 1);
    assert_eq!(details.worktrees[0].changes.as_ref().unwrap().untracked, 1);
    assert!(!registry.is_authorized(&common));

    repo.git(&["config", "--unset", "core.worktree"]);
    let (_, rows) = listing();
    assert!(!rows[0].exists && rows[0].access_error.is_some());
}

#[test]
fn lists_handmade_locked_detached_and_missing_without_assuming_main_or_writing_files() {
    let repo = TestRepo::new();
    let (_keep, base) = scratch();
    let locked = add(&repo, &base, "locked");
    let reason = "données\nkeep this";
    repo.git(&[
        "worktree",
        "lock",
        "--reason",
        reason,
        locked.to_str().unwrap(),
    ]);
    let missing = add(&repo, &base, "missing");
    fs::remove_dir_all(&missing).unwrap();
    let detached = base.join("detached");
    repo.git(&[
        "worktree",
        "add",
        "-q",
        "--detach",
        detached.to_str().unwrap(),
    ]);
    let listing = || overview(&repo.registry, &repo.path(), &repo.ws, None, Some(&base)).unwrap();
    let result = listing();
    assert!(matches!(
        result.default_branch,
        WorktreeDefault::Unknown { .. }
    ));
    assert_eq!(result.worktrees.len(), 4);
    assert!(result.worktrees[0].entry.is_main);
    assert!(result
        .worktrees
        .iter()
        .all(|w| w.last_commit.is_some() && w.managed_by_terax == Some(false)));
    assert!(result
        .worktrees
        .iter()
        .any(|w| w.entry.detached && w.entry.branch.is_none()));
    assert!(result
        .worktrees
        .iter()
        .any(|w| w.entry.locked && w.entry.lock_reason.as_deref() == Some(reason)));
    assert!(result
        .worktrees
        .iter()
        .any(|w| !w.entry.exists && w.entry.prunable));
    assert!(!base.join(".terax").exists());
    remote_head(&repo, "one");
    assert!(
        matches!(listing().default_branch, WorktreeDefault::Known { reference, .. } if reference == "refs/remotes/one/trunk")
    );
    let invalid = overview(&repo.registry, &repo.path(), &repo.ws, Some("main"), None).unwrap();
    assert!(matches!(
        invalid.default_branch,
        WorktreeDefault::Unknown { .. }
    ));
    assert!(invalid
        .worktrees
        .iter()
        .all(|row| row.last_commit.is_some()));
    remote_head(&repo, "two");
    assert!(
        matches!(listing().default_branch, WorktreeDefault::Unknown { choices, .. } if choices.len() == 2)
    );
}

#[tokio::test]
async fn status_counts_files_once_per_column_and_does_not_refresh_the_index() {
    let repo = TestRepo::new();
    let (_keep, base) = scratch();
    let path = add(&repo, &base, "topic");
    git_in(&path, &["branch", "--set-upstream-to=main"]);
    commit(&path, "other", "branch\n");
    let folder = path.join("new");
    fs::create_dir(&folder).unwrap();
    fs::write(folder.join("un suivi.txt"), "a\nb").unwrap();
    fs::write(path.join("README.md"), "staged\n").unwrap();
    git_in(&path, &["add", "README.md"]);
    fs::write(path.join("README.md"), "unstaged\nsecond\n").unwrap();
    let index =
        PathBuf::from(git_in(&path, &["rev-parse", "--absolute-git-dir"]).trim()).join("index");
    let before = (
        fs::read(&index).unwrap(),
        index.metadata().unwrap().modified().unwrap(),
    );
    let row = details(&repo, &path).await;
    assert_eq!(row.unavailable, None);
    assert_eq!(row.comparison.merged, WorktreeMerged::No);
    let status = row.changes.unwrap();
    assert_eq!(
        (
            status.staged,
            status.unstaged,
            status.untracked,
            status.conflicted
        ),
        (1, 1, 1, 0)
    );
    let lines = status.lines.unwrap();
    assert_eq!((lines.added, lines.removed), (4, 1));
    assert_eq!(
        status.upstream_divergence,
        Some(WorktreeDivergence {
            ahead: 1,
            behind: 0
        })
    );
    assert_eq!(row.comparison.divergence, status.upstream_divergence);
    assert!(status.last_local_change.is_some());
    assert_eq!(
        before,
        (
            fs::read(&index).unwrap(),
            index.metadata().unwrap().modified().unwrap()
        )
    );
    assert!(!index.with_extension("lock").exists());
}

#[tokio::test]
async fn overlapping_untracked_and_tracked_paths_are_never_counted_twice() {
    let repo = TestRepo::new();
    repo.git(&["rm", "-q", "--cached", "README.md"]);
    let status = details(&repo, &repo.root).await.changes.unwrap();
    assert_eq!((status.staged, status.untracked), (1, 1));
    assert!(status.lines.is_none());

    repo.git(&["add", "README.md"]);
    repo.write("README.md", "updated\n");
    repo.write("new", "one line\n");
    let (root, entries) =
        worktree::listed_repository(&repo.registry, &repo.path(), &repo.ws).unwrap();
    let (before, _) = state::status(&root, &entries[0]).unwrap();
    repo.git(&["add", "new"]);
    let lines = state::line_totals(&root, &before, vec!["new".into()]).unwrap();
    assert_eq!((lines.files, lines.added, lines.removed), (2, 2, 1));
}

#[test]
fn a_cached_deletion_after_status_is_not_a_net_deletion() {
    let repo = TestRepo::new();
    repo.write("README.md", "updated\n");
    repo.git(&["add", "README.md"]);
    let (root, entries) =
        worktree::listed_repository(&repo.registry, &repo.path(), &repo.ws).unwrap();
    let (before, _) = state::status(&root, &entries[0]).unwrap();
    repo.git(&["rm", "-q", "--cached", "README.md"]);
    assert!(state::line_totals(&root, &before, vec![]).is_none());

    fs::remove_file(repo.root.join("README.md")).unwrap();
    let (deleted, _) = state::status(&root, &entries[0]).unwrap();
    let lines = state::line_totals(&root, &deleted, vec![]).unwrap();
    assert_eq!((lines.files, lines.added, lines.removed), (1, 0, 1));
}

#[tokio::test]
async fn binary_files_count_towards_the_untracked_scan_limit() {
    use crate::modules::git::review::{diff_summary, GitDiffScope, UNTRACKED_COUNT_FILES};

    let repo = TestRepo::new();
    for i in 0..UNTRACKED_COUNT_FILES {
        repo.write_bytes(&format!("{i}.bin"), &[0, 1, 2]);
    }
    let at_limit = details(&repo, &repo.root).await.changes.unwrap();
    assert_eq!(
        at_limit.lines.unwrap().binary as usize,
        UNTRACKED_COUNT_FILES
    );
    repo.write_bytes("extra.bin", &[0]);
    let beyond = details(&repo, &repo.root).await.changes.unwrap();
    assert_eq!(beyond.untracked as usize, UNTRACKED_COUNT_FILES + 1);
    assert!(beyond.lines.is_none());

    let summary = diff_summary(
        &repo.registry,
        &repo.path(),
        &GitDiffScope::Uncommitted,
        &repo.ws,
    )
    .unwrap();
    assert_eq!(summary.totals.binary as usize, UNTRACKED_COUNT_FILES);
    assert!(summary.files.last().unwrap().approximate);
}

#[tokio::test]
async fn protected_untracked_paths_keep_file_counts_without_a_content_summary() {
    let repo = TestRepo::new();
    repo.write("first", "ordinary\n");
    repo.write(".env", "SYNTHETIC=true\n");
    let status = details(&repo, &repo.root).await.changes.unwrap();
    assert_eq!(status.untracked, 2);
    assert!(status.lines.is_none());
    let summary = crate::modules::git::review::diff_summary(
        &repo.registry,
        &repo.path(),
        &crate::modules::git::review::GitDiffScope::Uncommitted,
        &repo.ws,
    )
    .unwrap();
    let entry = summary.files.iter().find(|f| f.path == ".env").unwrap();
    assert!(entry.approximate);
    assert_eq!(entry.added, 0);
}

#[tokio::test]
async fn ordinary_merge_squash_and_rebased_commits_have_distinct_evidence_from_partial_work() {
    let repo = TestRepo::new();
    let (_keep, base) = scratch();
    let topic = add(&repo, &base, "topic");
    commit(&topic, "one", "first\n");
    commit(&topic, "two", "second\n");
    commit(&repo.root, "unrelated", "earlier\n");
    let before = details(&repo, &topic).await.comparison;
    assert_eq!(before.merged, WorktreeMerged::No);
    assert_eq!(
        before.divergence,
        Some(WorktreeDivergence {
            ahead: 2,
            behind: 1
        })
    );
    repo.git(&["merge", "--squash", "topic"]);
    repo.git(&["commit", "-qm", "squash"]);
    commit(&repo.root, "unrelated", "later\n");
    let squash = details(&repo, &topic).await.comparison;
    assert_eq!(squash.merged, WorktreeMerged::Yes);
    assert_eq!(squash.reason, WorktreeMergeReason::EquivalentChanges);
    commit(&repo.root, "one", "first \n");
    let partial = details(&repo, &topic).await.comparison;
    assert_eq!(partial.merged, WorktreeMerged::Unknown);
    assert_eq!(partial.reason, WorktreeMergeReason::OverlappingChanges);

    let rebased = add(&repo, &base, "rebased");
    commit(&rebased, "three", "third\n");
    commit(&rebased, "four", "fourth\n");
    commit(&repo.root, "unrelated", "between\n");
    repo.git(&["cherry-pick", "rebased~2..rebased"]);
    assert_eq!(
        details(&repo, &rebased).await.comparison.reason,
        WorktreeMergeReason::EquivalentChanges
    );

    let normal = add(&repo, &base, "normal");
    commit(&normal, "five", "fifth\n");
    repo.git(&["merge", "--no-ff", "-m", "regular merge", "normal"]);
    let merged = details(&repo, &normal).await.comparison;
    assert_eq!(merged.merged, WorktreeMerged::Yes);
    assert_eq!(merged.reason, WorktreeMergeReason::Ancestor);
}

#[tokio::test]
async fn a_conflicting_merge_is_not_a_staged_and_unstaged_edit() {
    let repo = TestRepo::new();
    let (_keep, base) = scratch();
    let path = add(&repo, &base, "conflict");
    commit(&path, "README.md", "one\n");
    commit(&repo.root, "README.md", "two\n");
    assert!(!git_command(&path, &["merge", "main"])
        .output()
        .unwrap()
        .status
        .success());
    let row = details(&repo, &path).await;
    assert_eq!(row.operations, Some(vec![WorktreeOperation::Merge]));
    let status = row.changes.unwrap();
    assert_eq!(
        (status.staged, status.unstaged, status.conflicted),
        (0, 0, 1)
    );
    assert!(status.lines.is_none());
}

#[tokio::test]
async fn separate_git_directory_keeps_the_authorized_main_folder_for_details_and_size() {
    let repo = TestRepo::new();
    let (_keep, base) = scratch();
    let admin = base.join("git storage");
    repo.git(&["init", "-q", "--separate-git-dir", admin.to_str().unwrap()]);
    repo.write("edit", "local\n");
    let (root, entries) =
        worktree::listed_repository(&repo.registry, &repo.path(), &repo.ws).unwrap();
    assert_eq!(entries.len(), 1);
    assert!(entries[0].is_main);
    assert!(paths::same(Path::new(&entries[0].path), &repo.root));
    let common = common_dir(&root).unwrap();
    let (checkout, dir) = checkout(&repo.registry, &root, &common, &entries[0]).unwrap();
    assert_eq!(dir, fs::canonicalize(&admin).unwrap());
    assert_eq!(checkout.local_path, fs::canonicalize(&repo.root).unwrap());
    assert_eq!(
        details(&repo, &repo.root).await.changes.unwrap().untracked,
        1
    );
    assert!(!repo.registry.is_authorized(&dir));
}

#[tokio::test]
async fn bare_root_lists_real_linked_checkouts_without_inventing_a_status_for_itself() {
    let repo = TestRepo::new();
    let (_keep, base) = scratch();
    let bare = base.join("bare.git");
    git_in(
        &base,
        &[
            "clone",
            "-q",
            "--bare",
            &repo.path(),
            bare.to_str().unwrap(),
        ],
    );
    let linked = base.join("linked");
    git_in(
        &bare,
        &[
            "worktree",
            "add",
            "-q",
            "-b",
            "test",
            linked.to_str().unwrap(),
        ],
    );
    repo.registry.authorize(&bare).unwrap();
    let result = Batch::prepare(
        &repo.registry,
        bare.to_str().unwrap(),
        &repo.ws,
        Some("refs/heads/main"),
        &[],
    )
    .unwrap()
    .run()
    .await
    .unwrap();
    assert_eq!(result.worktrees.len(), 2);
    assert!(result.worktrees[0].changes.is_none());
    assert_eq!(result.worktrees[1].changes.as_ref().unwrap().unstaged, 0);

    let options = worktree::WorktreeRemovalOptions {
        default_ref: Some("refs/heads/main".into()),
        ..Default::default()
    };
    let preview = |path: &Path| {
        worktree::preview_removal(
            &repo.registry,
            bare.to_str().unwrap(),
            path.to_str().unwrap(),
            &options,
            &repo.ws,
            &base,
        )
    };
    assert!(preview(&bare).is_err());
    let review = preview(&linked).unwrap().review.unwrap();
    assert!(review.safe, "{review:?}");
    fs::write(linked.join("new"), "stashed from a linked checkout").unwrap();
    git_in(&linked, &["add", "--", "new"]);
    git_in(&linked, &["stash", "push", "-qm", "keep this"]);
    let preview = preview(&linked).unwrap();
    assert!(preview.blockers.contains(&worktree::RemoveBlocker::Stash));
    let review = preview.review.unwrap();
    assert_eq!(review.losses.len(), 1);
    let stash = git_in(&bare, &["rev-parse", "refs/stash"]);
    let result = worktree::remove_reviewed(
        &repo.registry,
        bare.to_str().unwrap(),
        linked.to_str().unwrap(),
        &worktree::WorktreeRemoveRequest {
            expected: review.state,
            accepted: review.losses,
        },
        &repo.ws,
        &base,
    )
    .unwrap();
    assert!(result.removed && !linked.exists());
    assert_eq!(git_in(&bare, &["rev-parse", "refs/stash"]), stash);
    assert_eq!(
        git_in(&bare, &["rev-parse", "test"]),
        repo.git(&["rev-parse", "HEAD"])
    );
}

#[tokio::test]
async fn gone_upstream_unborn_head_and_deleted_files_do_not_invent_zeroes_or_dates() {
    let repo = TestRepo::unborn();
    repo.write("first", "one\ntwo\n");
    repo.git(&["add", "first"]);
    let initial = details(&repo, &repo.root).await;
    assert_eq!(initial.comparison.reason, WorktreeMergeReason::NoCommit);
    assert_eq!(initial.changes.unwrap().lines.unwrap().added, 2);
    repo.commit_all("initial");
    let (_keep, base) = scratch();
    let path = add(&repo, &base, "local");
    repo.git(&["branch", "tracking"]);
    git_in(&path, &["branch", "--set-upstream-to=tracking"]);
    repo.git(&["update-ref", "-d", "refs/heads/tracking"]);
    fs::remove_file(path.join("first")).unwrap();
    let status = details(&repo, &path).await.changes.unwrap();
    assert!(status.upstream_divergence.is_none());
    assert_eq!(status.lines.unwrap().removed, 2);
    assert!(status.last_local_change.is_none());
}

#[tokio::test]
async fn one_missing_checkout_does_not_spoil_the_other_rows() {
    let repo = TestRepo::new();
    let (_keep, base) = scratch();
    let path = add(&repo, &base, "gone");
    fs::remove_dir_all(path).unwrap();
    let batch = Batch::prepare(&repo.registry, &repo.path(), &repo.ws, None, &[]).unwrap();
    let result = batch.run().await.unwrap();
    assert_eq!(result.worktrees.len(), 2);
    let primary = &result.worktrees[0];
    assert!(primary.changes.is_some());
    assert_eq!(primary.comparison.reason, WorktreeMergeReason::NoDefault);
    assert!(result.worktrees[1].changes.is_none());
    assert!(result.worktrees[1].unavailable.is_some());
    assert!(Batch::prepare(
        &repo.registry,
        &repo.path(),
        &WorkspaceEnv::Wsl {
            distro: "Ubuntu".into()
        },
        None,
        &[]
    )
    .is_err());
}

#[tokio::test]
async fn inspection_does_not_fetch_a_missing_blob_from_even_a_local_promisor() {
    let repo = TestRepo::new();
    let source = TestRepo::new();
    repo.git(&["remote", "add", "origin", &source.path()]);
    repo.git(&["config", "core.repositoryformatversion", "1"]);
    repo.git(&["config", "extensions.partialclone", "origin"]);
    repo.git(&["config", "remote.origin.promisor", "true"]);
    let blob = repo.git(&["rev-parse", "HEAD:README.md"]);
    let blob = blob.trim();
    assert!(history::oid(blob));
    assert_eq!(source.git(&["rev-parse", "HEAD:README.md"]).trim(), blob);
    let objects = repo.root.join(".git/objects");
    let missing = objects.join(&blob[..2]).join(&blob[2..]);
    #[cfg(windows)]
    {
        let writable = fs::metadata(repo.root.join("README.md"))
            .unwrap()
            .permissions();
        fs::set_permissions(&missing, writable).unwrap();
    }
    fs::remove_file(&missing).unwrap();
    repo.write("README.md", "a longer local edit\n");
    let row = details(&repo, &repo.root).await;
    assert!(row.changes.is_none_or(|changes| changes.lines.is_none()));
    assert!(!missing.exists());
    assert_eq!(fs::read_dir(objects.join("pack")).unwrap().count(), 0);
}

#[test]
fn an_authorized_subfolder_does_not_imply_access_to_the_repository() {
    let repo = TestRepo::new();
    repo.write("sub/file", "test");
    let sub = repo.root.join("sub");
    let registry = WorkspaceRegistry::default();
    registry.authorize(&sub).unwrap();
    let result = overview(&registry, sub.to_str().unwrap(), &repo.ws, None, None);
    assert!(matches!(result, Err(GitError::PathOutsideWorkspace(_))));
}

#[tokio::test]
async fn incomplete_history_and_a_disappearing_default_do_not_look_merged() {
    let repo = TestRepo::new();
    let (_keep, base) = scratch();
    let topic = add(&repo, &base, "local");
    commit(&topic, "only", "one\n");
    let shallow = repo.root.join(".git/shallow");
    fs::write(&shallow, repo.git(&["rev-parse", "HEAD"])).unwrap();
    let comparison = details(&repo, &topic).await.comparison;
    assert_eq!(comparison.reason, WorktreeMergeReason::ShallowHistory);
    assert_eq!(comparison.merged, WorktreeMerged::Unknown);
    assert_eq!(comparison.divergence, None);
    fs::remove_file(shallow).unwrap();
    let selected = Some("refs/heads/gone");
    let batch = Batch::prepare(&repo.registry, &repo.path(), &repo.ws, selected, &[]).unwrap();
    let result = batch.run().await.unwrap();
    assert!(matches!(
        result.default_branch,
        WorktreeDefault::Unknown { .. }
    ));
    assert!(result
        .worktrees
        .iter()
        .all(|w| w.comparison.reason == WorktreeMergeReason::NoDefault));
}

#[tokio::test]
#[ignore = "read-only measurement on a local repository"]
async fn measure_worktree_overview() {
    let path = std::env::var("TERAX_WORKTREE_BENCH_REPO").expect("set TERAX_WORKTREE_BENCH_REPO");
    let registry = WorkspaceRegistry::default();
    registry.authorize(&path).unwrap();
    let workspace = WorkspaceEnv::Local;
    let trace_count = || {
        std::env::var_os("GIT_TRACE2_EVENT")
            .and_then(|path| fs::read_to_string(path).ok())
            .map_or(0, |text| {
                text.lines()
                    .filter(|l| l.contains(r#""event":"start""#))
                    .count()
            })
    };
    for iteration in 1..=3 {
        let start = trace_count();
        let now = std::time::Instant::now();
        let result = overview(&registry, &path, &workspace, None, None).unwrap();
        let fast = now.elapsed();
        let listed = trace_count();
        let now = std::time::Instant::now();
        let details = Batch::prepare(&registry, &path, &workspace, None, &[])
            .unwrap()
            .run()
            .await
            .unwrap();
        let slow = now.elapsed();
        let finished = trace_count();
        let rows = &details.worktrees;
        assert_eq!(rows.len(), result.worktrees.len());
        let dirty = rows
            .iter()
            .filter_map(|row| row.changes.as_ref())
            .filter(|c| c.staged + c.unstaged + c.untracked + c.conflicted > 0)
            .count();
        let unavailable = rows.iter().filter(|row| row.unavailable.is_some()).count();
        let ahead = rows
            .iter()
            .filter(|row| row.comparison.divergence.is_some_and(|d| d.ahead > 0))
            .count();
        println!("run {iteration}: {} worktrees, {dirty} dirty, {ahead} ahead, {unavailable} unavailable, list {fast:?} ({} Git), details {slow:?} ({} Git)",
            rows.len(), listed - start, finished - listed);
    }
}
