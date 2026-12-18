use super::removal::{RemovalOutcome, WorktreeLoss, WorktreeRemovalOptions, WorktreeRemoveRequest};
use super::*;
use crate::modules::git::overview::history::{WorktreeMergeReason, WorktreeMerged};
use crate::modules::git::overview::state::WorktreeOperation;
use crate::modules::git::testutil::{git_command, git_in, scratch, TestRepo};
use std::fs;

struct Fixture {
    repo: TestRepo,
    _temp: tempfile::TempDir,
    home: PathBuf,
    path: PathBuf,
}

impl Fixture {
    fn new() -> Self {
        let repo = TestRepo::new();
        repo.write(".gitignore", ".env\nsecrets/\ntarget/\n");
        repo.commit_all("ignore local data");
        let (temp, home) = scratch();
        let path = home.join("independent ü");
        repo.git(&["worktree", "add", "-qb", "topic", path.to_str().unwrap()]);
        Self {
            repo,
            _temp: temp,
            home,
            path,
        }
    }

    fn git(&self, args: &[&str]) -> String {
        git_in(&self.path, args)
    }

    fn write(&self, name: &str, data: &str) {
        let file = self.path.join(name);
        fs::create_dir_all(file.parent().unwrap()).unwrap();
        fs::write(file, data).unwrap();
    }

    fn admin(&self) -> PathBuf {
        PathBuf::from(self.git(&["rev-parse", "--absolute-git-dir"]).trim())
    }

    fn options(&self, delete_branch: bool) -> WorktreeRemovalOptions {
        WorktreeRemovalOptions {
            default_ref: Some("refs/heads/main".into()),
            delete_branch,
        }
    }

    fn run(&self, intent: Removal<'_>) -> WorktreeRemoveReport {
        remove(
            &self.repo.registry,
            &self.repo.path(),
            self.path.to_str().unwrap(),
            intent,
            &self.repo.ws,
        )
        .unwrap()
    }

    fn preview(&self, delete_branch: bool) -> WorktreeRemoveReport {
        self.run(Removal::Preview {
            home: &self.home,
            options: &self.options(delete_branch),
        })
    }

    fn request(&self, delete_branch: bool) -> WorktreeRemoveRequest {
        let review = self.preview(delete_branch).review.unwrap();
        WorktreeRemoveRequest {
            expected: review.state,
            accepted: review.losses,
        }
    }

    fn confirm(&self, request: &WorktreeRemoveRequest) -> WorktreeRemoveReport {
        self.run(Removal::Confirm {
            home: &self.home,
            request,
        })
    }

    fn assert_blocked(&self, blocker: RemoveBlocker) {
        let result = self.confirm(&self.request(false));
        assert!(result.blockers.contains(&blocker), "{result:?}");
        assert!(!result.removed && self.path.is_dir());
        assert_eq!(result.review.unwrap().outcome, RemovalOutcome::Blocked);
    }
}

#[test]
fn preview_is_passive_and_removal_keeps_the_branch_unless_explicitly_chosen() {
    let f = Fixture::new();
    let preview = f.preview(false);
    assert!(preview.review.as_ref().unwrap().safe, "{preview:?}");
    assert!(!f.home.join(".terax").exists());
    assert!(!f.repo.root.join(".git/terax-tasks.lock").exists());
    let mut request = f.request(false);
    request.expected.options.delete_branch = true;
    let changed = f.confirm(&request);
    assert!(!changed.removed);
    assert_eq!(changed.review.unwrap().outcome, RemovalOutcome::Changed);
    let result = f.confirm(&f.request(false));
    assert!(result.removed && !f.path.exists(), "{result:?}");
    assert_eq!(result.review.unwrap().branch_deleted, Some(false));
    assert_eq!(
        f.repo.git(&["rev-parse", "topic"]),
        f.repo.git(&["rev-parse", "HEAD"])
    );
}

#[test]
fn a_linked_root_can_remove_itself_without_reading_or_granting_the_main_checkout() {
    let f = Fixture::new();
    f.repo.write(".env", "synthetic");
    f.write(".env", "synthetic");
    let registry = WorkspaceRegistry::default();
    registry.authorize(&f.path).unwrap();
    let root = f.path.to_str().unwrap();
    let review = preview_removal(&registry, root, root, &f.options(true), &f.repo.ws, &f.home)
        .unwrap()
        .review
        .unwrap();
    assert_eq!(
        review.losses,
        vec![WorktreeLoss::Ignored {
            path: ".env".into()
        }]
    );
    let request = WorktreeRemoveRequest {
        expected: review.state,
        accepted: review.losses,
    };
    let result = remove_reviewed(&registry, root, root, &request, &f.repo.ws, &f.home).unwrap();
    assert!(
        result.removed && result.review.as_ref().unwrap().branch_deleted == Some(true),
        "{result:?}"
    );
    assert!(!f.path.exists());
    assert!(!registry.is_authorized(&fs::canonicalize(&f.repo.root).unwrap()));
    assert_eq!(
        fs::read_to_string(f.repo.root.join(".env")).unwrap(),
        "synthetic"
    );
}

#[test]
fn every_file_and_unique_commit_needs_its_own_consent() {
    let f = Fixture::new();
    f.write("first", "only here");
    f.git(&["add", "first"]);
    f.git(&["commit", "-qm", "unique"]);
    let head = f.git(&["rev-parse", "HEAD"]).trim().to_owned();
    f.write("README.md", "dirty");
    f.write("new/file.txt", "untracked");
    f.write("secrets/.env", "ignored");
    f.write("secrets/another", "also ignored");
    f.write("target/cache", "regenerable");
    let report = f.preview(false);
    assert_eq!(report.unmerged_commits, 1, "{report:?}");
    assert_eq!(
        (
            report.dirty_total,
            report.untracked_count,
            report.ignored_total
        ),
        (1, 1, 2)
    );
    let mut request = f.request(false);
    assert_eq!(request.accepted.len(), 5, "{request:?}");
    assert!(request
        .accepted
        .contains(&WorktreeLoss::Commit { oid: head }));
    let declined = request.accepted.pop().unwrap();
    let blocked = f.confirm(&request);
    assert_eq!(blocked.review.unwrap().outcome, RemovalOutcome::Blocked);
    assert!(f.path.join("secrets/.env").is_file());
    request.accepted.push(declined);
    let removed = f.confirm(&request);
    assert!(removed.removed, "{removed:?}");
    assert!(!f.path.exists());
}

#[test]
fn same_name_same_length_edit_in_each_data_class_invalidates_consent() {
    let f = Fixture::new();
    for file in ["README.md", "new", ".env"] {
        f.write(file, "old");
        let request = f.request(false);
        f.write(file, "new");
        let report = f.confirm(&request);
        assert!(!report.removed);
        let review = report.review.unwrap();
        assert_eq!(review.outcome, RemovalOutcome::Changed, "{file}");
        assert_ne!(review.state.fingerprint, request.expected.fingerprint);
        assert_eq!(fs::read_to_string(f.path.join(file)).unwrap(), "new");
    }
    let before_stage = f.request(false);
    f.git(&["add", "README.md"]);
    assert_eq!(
        f.confirm(&before_stage).review.unwrap().outcome,
        RemovalOutcome::Changed
    );
    let before_commit = f.request(true);
    f.git(&["commit", "-qm", "different HEAD"]);
    let updated = f.confirm(&before_commit);
    assert!(!updated.removed);
    let review = updated.review.unwrap();
    assert_eq!(review.outcome, RemovalOutcome::Changed);
    assert_ne!(review.state.head, before_commit.expected.head);
}

#[test]
fn permission_changes_invalidate_both_the_preview_and_the_final_checkout_check() {
    let f = Fixture::new();
    f.write("local", "work");
    let path = f.path.join("local");
    let original = fs::metadata(&path).unwrap().permissions();
    let mut changed = original.clone();
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        changed.set_mode(original.mode() | 0o100);
    }
    #[cfg(windows)]
    changed.set_readonly(true);

    let request = f.request(false);
    let backup = recovery::Backup::prepare(&f.path, &f.admin()).unwrap();
    fs::set_permissions(&path, changed).unwrap();
    let updated = f.request(false);
    let unchanged = backup.unchanged(&f.path).unwrap();
    fs::set_permissions(&path, original).unwrap();
    assert_ne!(updated.expected.fingerprint, request.expected.fingerprint);
    assert!(!unchanged);
}

#[test]
fn a_git_clean_permission_change_requires_a_new_review() {
    let f = Fixture::new();
    let path = f.path.join("README.md");
    let alias = f.home.join("other name");
    fs::hard_link(&path, &alias).unwrap();
    let original = fs::metadata(&path).unwrap().permissions();
    let mut changed = original.clone();
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        // Git tracks the executable bit but not group read access.
        changed.set_mode(original.mode() ^ 0o040);
    }
    #[cfg(windows)]
    changed.set_readonly(true);

    let request = f.request(false);
    fs::set_permissions(&alias, changed).unwrap();
    let changed_mode = f.request(false);
    assert!(f
        .git(&["--no-optional-locks", "status", "--porcelain"])
        .is_empty());
    fs::set_permissions(&alias, original).unwrap();
    assert_ne!(
        changed_mode.expected.fingerprint,
        request.expected.fingerprint
    );
    let report = f.confirm(&changed_mode);
    assert!(!report.removed && path.is_file(), "{report:?}");
    assert_eq!(report.review.unwrap().outcome, RemovalOutcome::Changed);
}

#[test]
fn a_new_empty_directory_requires_a_new_review() {
    let f = Fixture::new();
    let request = f.request(false);
    let notes = f.path.join("notes");
    fs::create_dir(&notes).unwrap();
    let result = f.confirm(&request);
    assert!(!result.removed && notes.is_dir(), "{result:?}");
    let review = result.review.unwrap();
    assert_eq!(review.outcome, RemovalOutcome::Changed);
    assert_ne!(review.state.fingerprint, request.expected.fingerprint);
    assert!(f.confirm(&f.request(false)).removed);
}

#[test]
fn a_reset_detached_commit_needs_consent_until_another_ref_preserves_it() {
    let f = Fixture::new();
    f.git(&["switch", "-q", "--detach"]);
    f.write("README.md", "detached work\n");
    f.git(&["commit", "-qam", "only in reflog"]);
    let oid = f.git(&["rev-parse", "HEAD"]).trim().to_owned();
    f.git(&["reset", "--hard", "main"]);
    let mut request = f.request(false);
    assert_eq!(
        request.accepted,
        vec![WorktreeLoss::Commit { oid: oid.clone() }]
    );
    request.accepted.clear();
    assert_eq!(
        f.confirm(&request).review.unwrap().outcome,
        RemovalOutcome::Blocked
    );
    f.repo.git(&["branch", "keep", &oid]);
    let changed = f.confirm(&request);
    assert_eq!(changed.review.unwrap().outcome, RemovalOutcome::Changed);
    assert!(f.preview(false).review.unwrap().safe);
    assert!(f.confirm(&f.request(false)).removed);
    assert_eq!(f.repo.git(&["rev-parse", "keep"]).trim(), oid);
}

#[test]
fn a_private_ref_is_not_a_surviving_copy_of_a_detached_commit() {
    let f = Fixture::new();
    f.git(&["switch", "-q", "--detach"]);
    f.write("README.md", "detached work\n");
    f.git(&["commit", "-qam", "private work"]);
    let oid = f.git(&["rev-parse", "HEAD"]).trim().to_owned();
    f.git(&["update-ref", "refs/worktree/snapshot/original", &oid]);
    f.git(&["reset", "--hard", "main"]);
    let mut request = f.request(false);
    assert_eq!(
        request.accepted,
        vec![WorktreeLoss::Commit { oid: oid.clone() }]
    );
    request.accepted.clear();
    assert!(!f.confirm(&request).removed);
    f.repo.git(&["tag", "keep", &oid]);
    assert!(f.preview(false).review.unwrap().safe);
    assert!(f.confirm(&f.request(false)).removed);
    assert_eq!(f.repo.git(&["rev-parse", "keep"]).trim(), oid);
}

#[test]
fn private_tips_and_private_reflogs_can_hold_commits_never_checked_out() {
    let f = Fixture::new();
    let commit = |name| {
        f.git(&["commit-tree", "HEAD^{tree}", "-p", "HEAD", "-m", name])
            .trim()
            .to_owned()
    };
    let tip = commit("only a rewritten ref");
    let log = commit("only a private reflog");
    let other = commit("not in this worktree");
    f.git(&["update-ref", "refs/rewritten/topic", &tip]);
    f.git(&["update-ref", "--create-reflog", "refs/worktree/local", &log]);
    f.git(&["update-ref", "refs/worktree/local", "main"]);
    f.repo.git(&["update-ref", "refs/worktree/local", &other]);
    let mut request = f.request(true);
    assert_eq!(request.accepted.len(), 2, "{request:?}");
    assert!(request
        .accepted
        .contains(&WorktreeLoss::Commit { oid: tip }));
    assert!(request
        .accepted
        .contains(&WorktreeLoss::Commit { oid: log }));
    request.accepted.pop();
    assert!(!f.confirm(&request).removed);
    assert_eq!(
        f.repo.git(&["rev-parse", "refs/worktree/local"]).trim(),
        other
    );
}

fn old_reflog_tip(f: &Fixture, name: &str) -> String {
    let oid = f
        .git(&["commit-tree", "HEAD^{tree}", "-p", "HEAD", "-m", name])
        .trim()
        .to_owned();
    f.git(&[
        "-c",
        "core.logAllRefUpdates=false",
        "update-ref",
        name,
        &oid,
    ]);
    f.git(&["update-ref", "--create-reflog", name, "main", &oid]);
    assert_eq!(
        f.git(&["reflog", "show", "--format=%H", name]),
        f.git(&["rev-parse", "main"])
    );
    oid
}

#[test]
fn the_old_side_of_a_first_reflog_entry_can_be_the_only_copy() {
    let f = Fixture::new();
    let local = old_reflog_tip(&f, "refs/worktree/private");
    // Make the first branch log entry before attaching the checkout. Its
    // private HEAD log must not supply a second copy of this commit.
    f.git(&["switch", "-q", "--detach"]);
    f.repo.git(&["branch", "-D", "topic"]);
    let branch = old_reflog_tip(&f, "refs/heads/topic");
    assert_ne!(local, branch);
    f.git(&["switch", "-q", "topic"]);
    let private = WorktreeLoss::Commit { oid: local.clone() };
    let shared = WorktreeLoss::Commit {
        oid: branch.clone(),
    };
    assert_eq!(f.request(false).accepted, vec![private.clone()]);
    let mut request = f.request(true);
    assert_eq!(request.accepted.len(), 2, "{request:?}");
    assert!(request.accepted.contains(&private));
    assert!(request.accepted.contains(&shared));
    request.accepted.retain(|loss| loss != &shared);
    assert!(!f.confirm(&request).removed);
    f.repo.git(&["tag", "keep-old", &branch]);
    assert_eq!(f.request(true).accepted, vec![private]);
    f.repo.git(&["tag", "keep-private", &local]);
    assert!(f.preview(true).review.unwrap().safe);
}

#[test]
fn a_stash_is_branch_specific_and_survives_removal() {
    let f = Fixture::new();
    f.repo.write("README.md", "main work");
    f.repo.git(&["stash", "push", "-m", "topic: not this one"]);
    f.write("README.md", "stash1");
    f.git(&["stash", "push", "-m", "révision"]);
    f.write("README.md", "stash2");
    f.git(&["stash", "push"]);
    let before = f.git(&["stash", "list", "--format=%H"]);
    let mut request = f.request(false);
    assert_eq!(request.accepted.len(), 2, "{request:?}");
    assert!(request
        .accepted
        .iter()
        .all(|l| matches!(l, WorktreeLoss::Stash { .. })));
    request.accepted.clear();
    assert!(!f.confirm(&request).removed);
    assert!(f.confirm(&f.request(false)).removed);
    assert_eq!(f.repo.git(&["stash", "list", "--format=%H"]), before);
}

#[test]
fn unknown_default_or_overlapping_changes_can_never_be_forced() {
    let f = Fixture::new();
    let preview = f.run(Removal::Preview {
        home: &f.home,
        options: &WorktreeRemovalOptions::default(),
    });
    let review = preview.review.unwrap();
    assert!(!review.safe && review.comparison.merged == WorktreeMerged::Unknown);
    assert!(
        !f.confirm(&WorktreeRemoveRequest {
            expected: review.state,
            accepted: review.losses
        })
        .removed
    );
    f.write("README.md", "branch");
    f.git(&["commit", "-qam", "branch"]);
    f.repo.write("README.md", "default");
    f.repo.commit_all("default");
    f.assert_blocked(RemoveBlocker::UnknownMerge);
}

#[test]
fn squash_preserves_content_but_deleting_the_branch_loses_the_original_commits() {
    let f = Fixture::new();
    for name in ["one", "two"] {
        f.write(name, name);
        f.git(&["add", name]);
        f.git(&["commit", "-qm", name]);
    }
    f.repo.git(&["merge", "--squash", "topic"]);
    f.repo.git(&["commit", "-qm", "squash"]);
    let review = f.preview(false).review.unwrap();
    assert!(review.safe, "{review:?}");
    assert_eq!(
        review.comparison.reason,
        WorktreeMergeReason::EquivalentChanges
    );
    assert_eq!(review.unique_commits.len(), 2);
    assert!(review.losses.is_empty());
    let head = f.git(&["rev-parse", "HEAD"]).trim().to_owned();
    f.repo
        .git(&["update-ref", "refs/remotes/origin/topic", &head]);
    let request = f.request(true);
    assert!(request.accepted.is_empty());
    let removed = f.confirm(&request);
    assert!(
        removed.removed && removed.review.as_ref().unwrap().branch_deleted == Some(true),
        "{removed:?}"
    );
    assert!(
        !git_command(&f.repo.root, &["show-ref", "--verify", "refs/heads/topic"])
            .output()
            .unwrap()
            .status
            .success()
    );
    assert_eq!(
        f.repo
            .git(&["rev-parse", "refs/remotes/origin/topic"])
            .trim(),
        head
    );
}

#[test]
fn detached_unreachable_commit_and_missing_folder_have_separate_named_risks() {
    let f = Fixture::new();
    f.git(&["switch", "--detach"]);
    f.write("README.md", "unreachable");
    f.git(&["commit", "-qam", "detached"]);
    let report = f.preview(false);
    assert_eq!(report.unmerged_commits, 1);
    assert!(report.branch.is_none());
    assert_eq!(report.review.unwrap().losses.len(), 1);
    assert!(!f.confirm(&f.request(true)).removed);
    let other = f.home.join("offline");
    f.repo
        .git(&["worktree", "add", "-qb", "offline", other.to_str().unwrap()]);
    fs::remove_dir_all(&other).unwrap();
    fs::remove_dir_all(&f.path).unwrap();
    let mut request = f.request(false);
    assert!(request
        .accepted
        .iter()
        .any(|loss| matches!(loss, WorktreeLoss::MissingFolder { .. })));
    let accepted = std::mem::take(&mut request.accepted);
    assert!(!f.confirm(&request).removed);
    request.accepted = accepted;
    let result = f.confirm(&request);
    assert!(result.removed, "{result:?}");
    assert!(f
        .repo
        .git(&["worktree", "list", "--porcelain"])
        .contains("refs/heads/offline"));
}

#[test]
fn locks_and_operations_are_not_named_losses() {
    let f = Fixture::new();
    let dir = f.admin();
    let before = f.request(false);
    f.repo.git(&[
        "worktree",
        "lock",
        "--reason",
        "mine",
        f.path.to_str().unwrap(),
    ]);
    assert_eq!(
        f.confirm(&before).review.unwrap().outcome,
        RemovalOutcome::Changed
    );
    f.assert_blocked(RemoveBlocker::Locked);
    f.repo
        .git(&["worktree", "unlock", f.path.to_str().unwrap()]);
    for (marker, operation) in [
        ("MERGE_HEAD", WorktreeOperation::Merge),
        ("CHERRY_PICK_HEAD", WorktreeOperation::CherryPick),
        ("BISECT_LOG", WorktreeOperation::Bisect),
        ("rebase-merge", WorktreeOperation::Rebase),
    ] {
        let file = dir.join(marker);
        if marker == "rebase-merge" {
            fs::create_dir(&file).unwrap();
        } else {
            fs::write(&file, f.repo.git(&["rev-parse", "HEAD"])).unwrap();
        }
        assert!(f
            .preview(false)
            .review
            .unwrap()
            .operations
            .contains(&operation));
        f.assert_blocked(RemoveBlocker::Operation);
        if file.is_dir() {
            fs::remove_dir(file).unwrap();
        } else {
            fs::remove_file(file).unwrap();
        }
    }
}

#[test]
fn task_checkouts_use_the_archive_flow_and_a_broken_store_fails_closed() {
    use crate::modules::git::task_worktree::{create, TaskCreateRequest};
    let mut f = Fixture::new();
    let task = create(
        &f.repo.registry,
        &f.repo.path(),
        &TaskCreateRequest {
            name: "managed".into(),
            base: None,
        },
        &f.repo.ws,
        &f.home,
    )
    .unwrap()
    .task;
    f.path = task.path.into();
    f.assert_blocked(RemoveBlocker::ManagedByTerax);
    let dest = f.home.join("moved");
    f.repo.git(&[
        "worktree",
        "move",
        "--",
        f.path.to_str().unwrap(),
        dest.to_str().unwrap(),
    ]);
    f.path = dest;
    f.assert_blocked(RemoveBlocker::ManagedByTerax);
    fs::write(f.home.join(".terax/task-worktrees.json"), "{").unwrap();
    f.assert_blocked(RemoveBlocker::Inconclusive);
}

#[test]
fn submodule_local_edits_are_never_discarded_even_when_config_hides_them() {
    let source = TestRepo::new();
    let f = Fixture::new();
    f.git(&[
        "-c",
        "protocol.file.allow=always",
        "submodule",
        "add",
        "-q",
        "--",
        &source.path(),
        "child",
    ]);
    f.git(&["commit", "-qm", "link a submodule"]);
    f.git(&["config", "submodule.child.ignore", "all"]);
    f.write("child/README.md", "local work");
    let report = f.preview(false);
    assert_eq!(report.review.unwrap().submodules, vec!["child"]);
    f.assert_blocked(RemoveBlocker::Submodule);
    assert_eq!(
        fs::read_to_string(f.path.join("child/README.md")).unwrap(),
        "local work"
    );
}

#[test]
fn assume_unchanged_unreadable_or_truncated_evidence_blocks_a_confirmed_removal() {
    let f = Fixture::new();
    f.git(&["update-index", "--assume-unchanged", "README.md"]);
    f.write("README.md", "invisible to status");
    f.assert_blocked(RemoveBlocker::Inconclusive);
    f.git(&["update-index", "--no-assume-unchanged", "README.md"]);
    f.write(".env", "ignored");
    let intent = Removal::Confirm {
        home: &f.home,
        request: &f.request(false),
    };
    let report = remove_inner(
        &f.repo.registry,
        &f.repo.path(),
        f.path.to_str().unwrap(),
        intent,
        &f.repo.ws,
        RemoveLimits {
            ignored_listing_bytes: 2,
            ..RemoveLimits::default()
        },
    )
    .unwrap();
    assert!(report.blockers.contains(&RemoveBlocker::Inconclusive) && !report.removed);
}

#[test]
fn collapsed_caches_share_the_ignored_entry_limit_on_preview_and_confirmation() {
    let f = Fixture::new();
    f.write("target/debug/a", "a");
    f.write("target/debug/b", "b");
    f.write("secrets/local", "keep");
    let request = f.request(false);
    for intent in [
        Removal::Preview {
            home: &f.home,
            options: &request.expected.options,
        },
        Removal::Confirm {
            home: &f.home,
            request: &request,
        },
    ] {
        let report = remove_inner(
            &f.repo.registry,
            &f.repo.path(),
            f.path.to_str().unwrap(),
            intent,
            &f.repo.ws,
            RemoveLimits {
                ignored_entries: 5,
                ..RemoveLimits::default()
            },
        )
        .unwrap();
        assert!(
            report.blockers.contains(&RemoveBlocker::Inconclusive),
            "{report:?}"
        );
        assert!(!report.removed);
        assert_eq!(report.ignored_regenerable, 0);
    }
    assert!(f.path.join("secrets/local").exists());
    assert!(f.path.join("target/debug/a").exists());
}

#[test]
fn main_another_repository_and_an_unregistered_folder_are_never_removal_targets() {
    let f = Fixture::new();
    let foreign = TestRepo::new();
    let request = f.request(false);
    let intent = || Removal::Confirm {
        home: &f.home,
        request: &request,
    };
    for path in [&f.repo.root, &foreign.root, &f.home] {
        assert!(remove(
            &f.repo.registry,
            &f.repo.path(),
            path.to_str().unwrap(),
            intent(),
            &f.repo.ws
        )
        .is_err());
        assert!(path.exists());
    }
    fs::write(
        f.path.join(".git"),
        format!("gitdir: {}/.git\n", foreign.path()),
    )
    .unwrap();
    assert!(remove(
        &f.repo.registry,
        &f.repo.path(),
        f.path.to_str().unwrap(),
        intent(),
        &f.repo.ws
    )
    .is_err());
    assert!(foreign.root.join("README.md").is_file());
    assert!(f.path.is_dir());
}

#[test]
fn another_directory_cannot_be_substituted_after_preview() {
    let f = Fixture::new();
    let request = f.request(false);
    let moved = f.home.join("real");
    fs::rename(&f.path, &moved).unwrap();
    #[cfg(unix)]
    std::os::unix::fs::symlink(&moved, &f.path).unwrap();
    #[cfg(windows)]
    if let Err(e) = std::os::windows::fs::symlink_dir(&moved, &f.path) {
        if e.raw_os_error() != Some(1314) {
            panic!("symlink: {e}");
        }
        fs::create_dir(&f.path).unwrap();
    }
    assert!(remove(
        &f.repo.registry,
        &f.repo.path(),
        f.path.to_str().unwrap(),
        Removal::Confirm {
            home: &f.home,
            request: &request
        },
        &f.repo.ws
    )
    .is_err());
    assert_eq!(
        fs::read_to_string(moved.join("README.md")).unwrap(),
        "# demo\n"
    );
}

#[test]
fn nested_repository_and_its_private_commits_are_protected() {
    let f = Fixture::new();
    let nested = f.path.join("nested");
    fs::create_dir(&nested).unwrap();
    git_in(&nested, &["init", "-q", "-b", "inside"]);
    f.write("nested/valuable", "not in the outer repository");
    git_in(&nested, &["add", "valuable"]);
    git_in(&nested, &["commit", "-qm", "local only"]);
    f.assert_blocked(RemoveBlocker::NestedRepository);
    assert!(nested.join("valuable").exists());
}

#[test]
fn stale_local_ref_is_not_deleted_even_after_the_checkout_is_gone() {
    let f = Fixture::new();
    let repo = repository(&f.repo.registry, &f.repo.path(), &f.repo.ws).unwrap();
    let entry = list_entries(&repo).unwrap().pop().unwrap();
    let review = f.preview(true).review.unwrap();
    assert!(f.confirm(&f.request(false)).removed);
    f.repo.write("new", "new commit");
    let head = f.repo.commit_all("advanced");
    f.repo.git(&["branch", "-f", "topic", "HEAD"]);
    assert!(removal::delete_branch(&repo, &entry, review.branch_log.as_ref()).is_err());
    assert_eq!(f.repo.git(&["rev-parse", "topic"]).trim(), head.trim());
}

#[test]
fn returning_to_the_reviewed_tip_does_not_authorize_deleting_a_changed_reflog() {
    let f = Fixture::new();
    let repo = repository(&f.repo.registry, &f.repo.path(), &f.repo.ws).unwrap();
    let entry = list_entries(&repo).unwrap().pop().unwrap();
    let review = f.preview(true).review.unwrap();
    assert!(review.safe);
    assert!(f.confirm(&f.request(false)).removed);
    let late = f
        .repo
        .git(&["commit-tree", "HEAD^{tree}", "-p", "HEAD", "-m", "late"]);
    let branch = "refs/heads/topic";
    f.repo.git(&["update-ref", branch, late.trim(), "main"]);
    f.repo.git(&["update-ref", branch, "main", late.trim()]);
    assert!(removal::delete_branch(&repo, &entry, review.branch_log.as_ref()).is_err());
    assert_eq!(f.repo.git(&["rev-parse", "topic@{1}"]), late);
    assert!(!f.repo.root.join(".git/refs/heads/topic.lock").exists());
    f.repo.git(&["update-ref", branch, late.trim(), "main"]);
}

#[test]
fn a_truncated_private_reflog_cannot_be_approved() {
    let f = Fixture::new();
    let log = f.admin().join("logs/HEAD");
    fs::write(&log, b"truncated").unwrap();
    f.assert_blocked(RemoveBlocker::Inconclusive);
    assert_eq!(fs::read(log).unwrap(), b"truncated");
}

#[test]
fn a_paused_rebase_reserves_the_branch_after_its_own_checkout_was_removed() {
    let f = Fixture::new();
    f.write("README.md", "conflict from topic\n");
    f.git(&["commit", "-qam", "topic"]);
    let repo = repository(&f.repo.registry, &f.repo.path(), &f.repo.ws).unwrap();
    let entry = list_entries(&repo).unwrap().pop().unwrap();
    let review = f.preview(true).review.unwrap();
    assert!(f.confirm(&f.request(false)).removed);

    let other = f.home.join("rebase");
    f.repo
        .git(&["worktree", "add", "-q", other.to_str().unwrap(), "topic"]);
    f.repo.write("README.md", "conflict from main\n");
    f.repo.commit_all("main");
    assert!(!git_command(&other, &["rebase", "main"])
        .output()
        .unwrap()
        .status
        .success());
    assert!(list_entries(&repo).unwrap().iter().any(|e| e.detached));
    let before = f.repo.git(&["rev-parse", "refs/heads/topic"]);
    assert!(removal::delete_branch(&repo, &entry, review.branch_log.as_ref()).is_err());
    assert_eq!(f.repo.git(&["rev-parse", "refs/heads/topic"]), before);
    git_in(&other, &["rebase", "--abort"]);
    assert_eq!(git_in(&other, &["rev-parse", "HEAD"]), before);
}

#[test]
fn preview_checks_other_worktrees_for_bisect_and_rebase_reservations() {
    let f = Fixture::new();
    let common = f.repo.root.join(".git");
    let start = common.join("BISECT_START");
    fs::write(&start, "topic\n").unwrap();
    assert!(f
        .preview(true)
        .blockers
        .contains(&RemoveBlocker::BranchInUse));
    assert!(f.preview(false).review.unwrap().safe);
    fs::remove_file(start).unwrap();

    let rebase = common.join("rebase-merge");
    fs::create_dir(&rebase).unwrap();
    fs::write(rebase.join("head-name"), "refs/heads/main\n").unwrap();
    let oid = f.repo.git(&["rev-parse", "main"]);
    let updates = rebase.join("update-refs");
    fs::write(
        &updates,
        format!("refs/heads/topic\n{oid}{}\n", "0".repeat(oid.trim().len())),
    )
    .unwrap();
    assert!(f
        .preview(true)
        .blockers
        .contains(&RemoveBlocker::BranchInUse));
    fs::remove_file(updates).unwrap();
    assert!(f.preview(true).review.unwrap().safe);
    fs::remove_file(rebase.join("head-name")).unwrap();
    let blocked = f.confirm(&f.request(true));
    assert!(blocked.blockers.contains(&RemoveBlocker::Inconclusive));
    assert!(!blocked.removed && f.path.exists());
}

#[test]
fn branch_used_in_another_checkout_cannot_be_deleted() {
    let f = Fixture::new();
    f.repo.git(&[
        "worktree",
        "add",
        "--force",
        f.home.join("other").to_str().unwrap(),
        "topic",
    ]);
    let report = f.confirm(&f.request(true));
    assert!(report.blockers.contains(&RemoveBlocker::BranchInUse));
    assert!(!report.removed);
    assert!(f.confirm(&f.request(false)).removed);
}

#[cfg(windows)]
#[test]
fn a_windows_sharing_violation_reports_the_path_and_is_retryable() {
    use std::os::windows::fs::OpenOptionsExt;
    let f = Fixture::new();
    let request = f.request(false);
    let held = fs::OpenOptions::new()
        .read(true)
        .share_mode(1)
        .open(f.path.join("README.md"))
        .unwrap();
    let report = f.confirm(&request);
    assert!(!report.removed);
    let review = report.review.unwrap();
    assert_eq!(review.outcome, RemovalOutcome::Interrupted);
    let left = review.remainder.unwrap();
    assert_eq!(
        (left.registered, left.folder_exists),
        (Some(true), Some(true))
    );
    assert!(
        left.message.contains("README.md") && left.remaining_paths.contains(&"README.md".into())
    );
    drop(held);
    assert!(f.confirm(&request).removed);
}

#[test]
fn a_save_between_inspection_and_rename_requires_a_new_review() {
    let f = Fixture::new();
    f.write("approved", "old work");
    let admin = f.admin();
    let common = fs::canonicalize(f.repo.root.join(".git")).unwrap();
    let mut backup = recovery::Backup::prepare(&f.path, &admin).unwrap();
    let request = f.request(false);
    let mut report = f.preview(false);
    backup.verify(&f.path, &common).unwrap();
    f.write("late", "not approved");
    assert!(backup
        .persist(&common, report.review.as_ref().unwrap())
        .unwrap());
    let held = backup.hold(&f.path).unwrap();
    assert!(!backup.unchanged(&held).unwrap());
    backup.finish(false, &f.path, &common, &mut report).unwrap();
    let result = f.confirm(&request);
    let review = result.review.unwrap();
    assert_eq!(review.outcome, RemovalOutcome::Changed);
    assert!(review.losses.contains(&WorktreeLoss::Untracked {
        path: "late".into()
    }));
    assert_eq!(
        fs::read_to_string(f.path.join("late")).unwrap(),
        "not approved"
    );
}

#[test]
fn preview_checks_the_number_of_distinct_recovery_objects_without_creating_refs() {
    use std::io::Write;
    use std::process::Stdio;

    let f = Fixture::new();
    // Import one pack instead of creating thousands of working files and loose objects.
    let mut import = git_command(&f.repo.root, &["fast-import", "--quiet"])
        .stdin(Stdio::piped())
        .spawn()
        .unwrap();
    let mut input = std::io::BufWriter::new(import.stdin.take().unwrap());
    write!(
        input,
        "commit refs/heads/batch\ncommitter A <a@example.org> 1000000000 +0000\ndata 4\ntest\n"
    )
    .unwrap();
    for i in 0..4096 {
        write!(input, "M 100644 inline staged-{i}\ndata 4\n{i:04}\n").unwrap();
    }
    write!(input, "\ndone\n").unwrap();
    drop(input);
    assert!(import.wait().unwrap().success());
    f.git(&["read-tree", "batch"]);
    fs::rename(&f.path, f.home.join("offline")).unwrap();
    let preview = f.preview(false);
    assert!(preview.blockers.contains(&RemoveBlocker::Inconclusive));
    assert!(preview
        .inconclusive
        .iter()
        .any(|message| message.contains("recovery objects")));
    let blocked = f.confirm(&f.request(false));
    assert_eq!(blocked.review.unwrap().outcome, RemovalOutcome::Blocked);
    assert!(f
        .repo
        .git(&["for-each-ref", "refs/terax/recovery/"])
        .is_empty());

    // 4,095 distinct blobs plus HEAD fits, even with a repeated blob.
    fs::rename(f.home.join("offline"), &f.path).unwrap();
    let first = f.git(&["rev-parse", "batch:staged-0"]);
    f.git(&[
        "update-index",
        "--cacheinfo",
        "100644",
        first.trim(),
        "staged-1",
    ]);
    fs::rename(&f.path, f.home.join("offline")).unwrap();
    let preview = f.preview(false);
    assert!(
        !preview.blockers.contains(&RemoveBlocker::Inconclusive),
        "{:?}",
        preview.inconclusive
    );
    assert!(f
        .repo
        .git(&["for-each-ref", "refs/terax/recovery/"])
        .is_empty());
}

#[test]
fn a_late_save_before_unregistration_requires_another_review() {
    use std::io::Write;
    let f = Fixture::new();
    f.write("approved", "old work");
    let repo = repository(&f.repo.registry, &f.repo.path(), &f.repo.ws).unwrap();
    let entries = list_entries(&repo).unwrap();
    let common = common_dir(&repo).unwrap();
    let entry = paths::removal_target(&entries, &f.path, &common).unwrap();
    let backup = recovery::Backup::prepare(&f.path, &f.admin()).unwrap();
    let mut report = f.preview(false);
    assert!(report
        .review
        .as_mut()
        .unwrap()
        .confirm(&f.request(false), &report.blockers));
    let mut writer = fs::OpenOptions::new()
        .append(true)
        .open(f.path.join("approved"))
        .unwrap();
    writer.write_all(b" and new work").unwrap();
    drop(writer);
    let mut result = execute_removal(
        &f.repo.registry,
        &repo,
        entry,
        &common,
        report,
        Some(backup),
        false,
    )
    .unwrap();
    assert!(!result.removed, "{result:?}");
    assert_eq!(
        result.review.as_ref().unwrap().outcome,
        RemovalOutcome::Changed
    );
    result.recycle_checkout(|_| panic!("a changed checkout must not go to Trash"));
    assert_eq!(f.git(&["branch", "--show-current"]).trim(), "topic");
    assert_eq!(
        fs::read_to_string(f.path.join("approved")).unwrap(),
        "old work and new work"
    );
    assert!(f
        .repo
        .git(&["for-each-ref", "refs/terax/recovery/"])
        .is_empty());
}

#[test]
fn a_late_save_survives_unregistration() {
    let f = Fixture::new();
    f.write("approved", "old work");
    let mut result = f.confirm(&f.request(false));
    assert!(result.removed && !f.path.exists(), "{result:?}");
    let path = PathBuf::from(
        result
            .review
            .as_ref()
            .unwrap()
            .recovery_path
            .as_ref()
            .unwrap(),
    );
    fs::write(path.join("approved"), "old work and new work").unwrap();
    let trash = f.home.join("test-trash");
    result.recycle_checkout(|folder| {
        assert_eq!(folder, path.parent().unwrap());
        fs::rename(folder, &trash).is_ok()
    });
    assert!(result.review.unwrap().recovery_path.is_none());
    // A restore must work without recreating a deleted temporary directory.
    fs::rename(&trash, path.parent().unwrap()).unwrap();
    assert_eq!(
        fs::read_to_string(path.join("approved")).unwrap(),
        "old work and new work"
    );
}

#[test]
#[cfg(windows)]
fn a_writer_opened_after_preflight_keeps_the_checkout_until_retry() {
    use std::os::windows::fs::OpenOptionsExt;
    let f = Fixture::new();
    f.write("approved", "original data");
    let request = f.request(false);
    let mut report = f.preview(false);
    let common = f.repo.root.join(".git");
    let admin = f.admin();
    let backup = recovery::Backup::prepare(&f.path, &admin).unwrap();
    let writer = fs::OpenOptions::new()
        .append(true)
        .share_mode(1)
        .open(f.path.join("approved"))
        .unwrap();
    assert!(backup.unregister(&f.path, &common, &mut report).is_err());
    assert_eq!(f.admin(), admin);
    assert!(admin.join("index").is_file());
    assert!(f
        .repo
        .git(&["for-each-ref", "refs/terax/recovery/"])
        .is_empty());
    drop(writer);
    assert_eq!(
        fs::read_to_string(f.path.join("approved")).unwrap(),
        "original data"
    );
    assert!(f.confirm(&request).removed);
}

#[test]
fn unavailable_trash_keeps_the_checkout_at_the_reported_path() {
    let f = Fixture::new();
    f.write("approved", "original data");
    let mut report = f.confirm(&f.request(false));
    assert!(report.removed);
    let mut attempted = false;
    report.recycle_checkout(|_| {
        attempted = true;
        false
    });
    assert!(attempted);
    let path = PathBuf::from(report.review.unwrap().recovery_path.unwrap());
    assert_eq!(
        fs::read_to_string(path.join("approved")).unwrap(),
        "original data"
    );
}

#[test]
fn recycling_stops_if_the_private_folder_changes_or_gains_another_file() {
    let f = Fixture::new();
    let mut report = f.confirm(&f.request(false));
    let saved = report.saved_checkout.as_ref().unwrap().path.clone();
    let folder = saved.parent().unwrap();
    let other = folder.join("unrelated");
    fs::write(&other, "keep me").unwrap();
    report.recycle_checkout(|_| panic!("unexpected sibling"));
    assert_eq!(fs::read_to_string(&other).unwrap(), "keep me");

    let original = f.home.join("original-container");
    let moved = f.home.join("moved");
    fs::rename(&saved, &moved).unwrap();
    fs::rename(folder, &original).unwrap();
    fs::create_dir(folder).unwrap();
    fs::rename(moved, &saved).unwrap();
    report.recycle_checkout(|_| panic!("different container"));
    assert!(report.review.unwrap().recovery_path.is_some());
    assert!(saved.join("README.md").is_file());
}

#[test]
fn a_replacement_at_the_recovery_path_is_never_sent_to_trash() {
    let f = Fixture::new();
    let mut report = f.confirm(&f.request(false));
    let saved = PathBuf::from(
        report
            .review
            .as_ref()
            .unwrap()
            .recovery_path
            .as_ref()
            .unwrap(),
    );
    fs::rename(&saved, f.home.join("kept")).unwrap();
    fs::create_dir(&saved).unwrap();
    fs::write(saved.join("new"), "new data").unwrap();
    report.recycle_checkout(|_| panic!("different checkout"));
    assert_eq!(fs::read_to_string(saved.join("new")).unwrap(), "new data");
    assert!(f.home.join("kept/README.md").is_file());
}

#[test]
fn recreating_the_original_path_stops_removal_and_keeps_both_trees() {
    let f = Fixture::new();
    let repo = repository(&f.repo.registry, &f.repo.path(), &f.repo.ws).unwrap();
    let entries = list_entries(&repo).unwrap();
    let common = common_dir(&repo).unwrap();
    let entry = paths::removal_target(&entries, &f.path, &common).unwrap();
    let mut result = f.preview(false);
    let mut backup = recovery::Backup::prepare(&f.path, &f.admin()).unwrap();
    assert!(backup
        .persist(&common, result.review.as_ref().unwrap())
        .unwrap());
    let path = backup.hold(&f.path).unwrap();
    f.write("new", "replacement");
    let error = backup
        .finish(false, &f.path, &common, &mut result)
        .unwrap_err();
    recovery::interrupted(&repo, entry, &mut result, error.to_string());
    assert!(!result.removed);
    result.recycle_checkout(|_| panic!("interrupted removals must retain the recovery directory"));
    let review = result.review.unwrap();
    assert_eq!(review.outcome, RemovalOutcome::Interrupted);
    assert!(paths::same(
        Path::new(review.recovery_path.as_ref().unwrap()),
        &path
    ));
    assert_eq!(
        fs::read_to_string(f.path.join("new")).unwrap(),
        "replacement"
    );
    assert!(path.join("README.md").is_file());
    assert!(!f.path.join(".git").exists());
}

#[test]
fn an_admin_change_before_git_runs_does_not_get_rolled_back() {
    let f = Fixture::new();
    let admin = f.admin();
    let common = f.repo.root.join(".git");
    let mut report = f.preview(false);
    let mut backup = recovery::Backup::prepare(&f.path, &admin).unwrap();
    fs::remove_file(admin.join("index")).unwrap();
    fs::write(admin.join("index.lock"), b"new work").unwrap();
    assert!(backup
        .persist(&common, report.review.as_ref().unwrap())
        .is_err());
    backup.finish(false, &f.path, &common, &mut report).unwrap();
    assert!(f.path.join("README.md").is_file());
    assert!(!admin.join("index").exists());
    assert_eq!(fs::read(admin.join("index.lock")).unwrap(), b"new work");
    assert!(report.review.unwrap().metadata_path.is_none());
}

#[test]
fn the_held_checkout_cannot_stage_a_new_version_after_unregistration() {
    let f = Fixture::new();
    let admin = f.admin();
    let common = f.repo.root.join(".git");
    let mut report = f.preview(false);
    let mut backup = recovery::Backup::prepare(&f.path, &admin).unwrap();
    assert!(backup
        .persist(&common, report.review.as_ref().unwrap())
        .unwrap());
    let held = backup.hold(&f.path).unwrap();
    fs::write(held.join("README.md"), "save after review\n").unwrap();
    let writer = git_command(&held, &["update-index", "--", "README.md"])
        .output()
        .unwrap();
    assert!(
        !writer.status.success(),
        "a late writer updated the live index"
    );
    assert!(!admin.exists());
    backup.finish(false, &f.path, &common, &mut report).unwrap();
    assert_eq!(
        fs::read_to_string(f.path.join("README.md")).unwrap(),
        "save after review\n"
    );
    assert_eq!(
        f.git(&["show", ":README.md"]),
        f.git(&["show", "HEAD:README.md"])
    );
    assert!(f
        .repo
        .git(&["for-each-ref", "refs/terax/recovery/"])
        .is_empty());
}

#[test]
fn moving_the_branch_during_preparation_keeps_the_checkout_registered() {
    let f = Fixture::new();
    let repo = repository(&f.repo.registry, &f.repo.path(), &f.repo.ws).unwrap();
    let entries = list_entries(&repo).unwrap();
    let common = common_dir(&repo).unwrap();
    let entry = paths::removal_target(&entries, &f.path, &common).unwrap();
    let report = f.preview(false);
    let backup = recovery::Backup::prepare(&f.path, &f.admin()).unwrap();
    let new = f
        .repo
        .git(&["commit-tree", "HEAD^{tree}", "-p", "HEAD", "-m", "late"]);
    f.repo.git(&["update-ref", "refs/heads/topic", new.trim()]);
    let result = execute_removal(
        &f.repo.registry,
        &repo,
        entry,
        &common,
        report,
        Some(backup),
        false,
    )
    .unwrap();
    assert!(!result.removed);
    assert_eq!(result.review.unwrap().outcome, RemovalOutcome::Changed);
    assert_eq!(f.git(&["rev-parse", "HEAD"]), new);
    assert!(f
        .repo
        .git(&["for-each-ref", "refs/terax/recovery/"])
        .is_empty());
}

#[test]
fn failed_index_rollback_keeps_the_staged_version_outside_the_checkout() {
    let f = Fixture::new();
    let private = old_reflog_tip(&f, "refs/worktree/private");
    f.write("README.md", "staged only\n");
    f.git(&["add", "--", "README.md"]);
    f.write("README.md", "later edit\n");
    let admin = f.admin();
    let common = f.repo.root.join(".git");
    let index = fs::read(admin.join("index")).unwrap();
    let mut report = f.preview(false);
    let mut backup = recovery::Backup::prepare(&f.path, &admin).unwrap();
    assert!(backup
        .persist(&common, report.review.as_ref().unwrap())
        .unwrap());
    backup.hold(&f.path).unwrap();
    // A concurrent Git operation has reused the registration path.
    assert!(!admin.exists());
    fs::create_dir(&admin).unwrap();
    let other = fs::read(common.join("index")).unwrap();
    fs::write(admin.join("index"), &other).unwrap();
    assert!(backup.finish(false, &f.path, &common, &mut report).is_err());
    let review = report.review.unwrap();
    assert!(review.recovery_path.is_none());
    let copy = PathBuf::from(review.metadata_path.unwrap());
    let prefix = review.recovery_ref_prefix.unwrap();
    assert!(prefix.starts_with("refs/terax/recovery/"));
    assert!(!f.repo.git(&["for-each-ref", &prefix]).is_empty());
    assert_eq!(fs::read(copy.join("index")).unwrap(), index);
    assert_eq!(fs::read(admin.join("index")).unwrap(), other);
    assert_eq!(fs::read(f.path.join("README.md")).unwrap(), b"later edit\n");
    let git_dir = format!("--git-dir={}", copy.display());
    f.repo.git(&["gc", "--prune=now"]);
    assert_eq!(
        f.repo.git(&[&git_dir, "show", ":README.md"]),
        "staged only\n"
    );
    assert_eq!(f.repo.git(&["cat-file", "-t", &private]).trim(), "commit");
}

#[test]
fn a_missing_checkout_can_recover_its_registration_without_recreating_the_folder() {
    let f = Fixture::new();
    f.write("README.md", "staged only\n");
    f.git(&["add", "--", "README.md"]);
    let admin = f.admin();
    let common = f.repo.root.join(".git");
    let index = fs::read(admin.join("index")).unwrap();
    fs::remove_dir_all(&f.path).unwrap();
    let mut report = f.preview(false);
    let mut backup = recovery::Backup::prepare(&f.path, &admin).unwrap();
    assert!(backup
        .persist(&common, report.review.as_ref().unwrap())
        .unwrap());
    assert!(!admin.exists());
    backup.finish(false, &f.path, &common, &mut report).unwrap();
    assert!(!f.path.exists());
    assert_eq!(fs::read(admin.join("index")).unwrap(), index);
    assert!(report.review.unwrap().metadata_path.is_none());
    assert!(f
        .repo
        .git(&["for-each-ref", "refs/terax/recovery/"])
        .is_empty());
    assert!(f.confirm(&f.request(false)).removed);
    assert!(f
        .repo
        .git(&["for-each-ref", "refs/terax/recovery/"])
        .is_empty());
    assert!(!fs::read_dir(common).unwrap().any(|entry| entry
        .unwrap()
        .file_name()
        .to_string_lossy()
        .starts_with("terax-recovery-")));
}

fn saved_registration(common: &Path, admin: &Path) -> PathBuf {
    let container = fs::read_dir(common)
        .unwrap()
        .map(|e| e.unwrap().path())
        .find(|p| {
            p.file_name()
                .unwrap()
                .to_string_lossy()
                .starts_with("terax-recovery-")
        })
        .unwrap();
    container.join(admin.file_name().unwrap())
}

#[test]
fn failed_rollback_keeps_late_private_commits_even_when_the_index_did_not_change() {
    let f = Fixture::new();
    f.git(&["switch", "-q", "--detach"]);
    let admin = f.admin();
    let common = f.repo.root.join(".git");
    let index = fs::read(admin.join("index")).unwrap();
    let mut report = f.preview(false);
    let mut backup = recovery::Backup::prepare(&f.path, &admin).unwrap();
    assert!(backup
        .persist(&common, report.review.as_ref().unwrap())
        .unwrap());
    let saved = saved_registration(&common, &admin);
    let git_dir = format!("--git-dir={}", saved.display());
    let commit = |message| {
        f.repo
            .git(&["commit-tree", "HEAD^{tree}", "-p", "HEAD", "-m", message])
    };
    // These updates leave the reviewed HEAD and index byte-for-byte unchanged.
    let log = commit("late reset");
    let private = commit("late ref");
    f.repo.git(&[&git_dir, "update-ref", "HEAD", log.trim()]);
    f.repo.git(&[&git_dir, "update-ref", "HEAD", "main"]);
    f.repo.git(&[
        &git_dir,
        "-c",
        "core.logAllRefUpdates=false",
        "update-ref",
        "refs/rewritten/late",
        private.trim(),
    ]);
    assert_eq!(fs::read(saved.join("index")).unwrap(), index);
    assert!(!saved.join("logs/refs/rewritten/late").exists());
    // Another checkout took the original registration name. Do not replace it.
    fs::create_dir(&admin).unwrap();
    assert!(backup.finish(false, &f.path, &common, &mut report).is_err());
    let review = report.review.unwrap();
    assert!(paths::same(
        Path::new(&review.metadata_path.unwrap()),
        &saved
    ));
    let prefix = review.recovery_ref_prefix.unwrap();
    assert!(fs::read_dir(&admin).unwrap().next().is_none());
    f.repo.git(&["gc", "--prune=now"]);
    let pinned = f
        .repo
        .git(&["for-each-ref", "--format=%(objectname)", &prefix]);
    for oid in [log.trim(), private.trim()] {
        assert!(
            pinned.lines().any(|tip| tip == oid),
            "lost {oid} in {pinned}"
        );
        assert_eq!(f.repo.git(&["cat-file", "-t", oid]).trim(), "commit");
    }
}

#[test]
fn changed_recovery_metadata_is_never_discarded_with_the_registration() {
    let f = Fixture::new();
    let admin = f.admin();
    let common = f.repo.root.join(".git");
    let mut report = f.preview(false);
    let mut backup = recovery::Backup::prepare(&f.path, &admin).unwrap();
    assert!(backup
        .persist(&common, report.review.as_ref().unwrap())
        .unwrap());
    let held = backup.hold(&f.path).unwrap();
    let saved = saved_registration(&common, &admin);
    let git_dir = format!("--git-dir={}", saved.display());
    let work_tree = format!("--work-tree={}", held.display());
    fs::write(held.join("README.md"), b"last staged edit\n").unwrap();
    f.repo
        .git(&[&git_dir, &work_tree, "add", "--", "README.md"]);
    let index = fs::read(saved.join("index")).unwrap();
    fs::write(held.join("README.md"), b"new working copy\n").unwrap();
    fs::write(saved.join("new"), b"leave me").unwrap();
    assert!(backup.finish(true, &f.path, &common, &mut report).is_err());
    assert!(report.review.unwrap().metadata_path.is_some());
    assert_eq!(fs::read(saved.join("new")).unwrap(), b"leave me");
    assert_eq!(fs::read(saved.join("index")).unwrap(), index);
    f.repo.git(&["gc", "--prune=now"]);
    assert_eq!(
        f.repo.git(&[&git_dir, "show", ":README.md"]),
        "last staged edit\n"
    );
}

#[test]
fn prune_cannot_drop_the_index_while_the_checkout_is_being_moved() {
    let f = Fixture::new();
    f.write("README.md", "staged before removal\n");
    f.git(&["add", "--", "README.md"]);
    f.write("README.md", "unsaved in the index\n");
    let admin = f.admin();
    let common = f.repo.root.join(".git");
    let mut report = f.preview(false);
    let mut backup = recovery::Backup::prepare(&f.path, &admin).unwrap();
    assert!(backup
        .persist(&common, report.review.as_ref().unwrap())
        .unwrap());
    // Simulate an interrupted move. No file in the checkout was moved.
    assert!(f.path.join("README.md").is_file());
    f.repo.git(&["worktree", "prune", "--expire=now"]);
    f.repo.git(&["gc", "--prune=now"]);
    backup.finish(false, &f.path, &common, &mut report).unwrap();
    assert_eq!(f.git(&["show", ":README.md"]), "staged before removal\n");
    assert_eq!(
        fs::read(f.path.join("README.md")).unwrap(),
        b"unsaved in the index\n"
    );
    assert!(f
        .repo
        .git(&["for-each-ref", "refs/terax/recovery/"])
        .is_empty());
}

#[test]
fn rollback_can_recreate_the_parent_of_the_last_registration() {
    let f = Fixture::new();
    f.write("held.txt", "survives");
    let admin = f.admin();
    let common = fs::canonicalize(f.repo.root.join(".git")).unwrap();
    let mut backup = recovery::Backup::prepare(&f.path, &admin).unwrap();
    let old = f.request(false);
    let mut report = f.preview(false);
    assert!(backup
        .persist(&common, report.review.as_ref().unwrap())
        .unwrap());
    backup.hold(&f.path).unwrap();
    // Git can remove the empty worktrees/ directory when pruning.
    fs::remove_dir(admin.parent().unwrap()).unwrap();
    backup.finish(false, &f.path, &common, &mut report).unwrap();
    assert_eq!(f.admin(), admin);
    assert_eq!(fs::read(f.path.join("held.txt")).unwrap(), b"survives");
    assert_eq!(f.git(&["branch", "--show-current"]).trim(), "topic");
    assert!(f.confirm(&old).removed);
}

#[test]
fn recovery_never_writes_to_a_replacement_directory() {
    let f = Fixture::new();
    let admin = f.admin();
    let common = f.repo.root.join(".git");
    let mut report = f.preview(false);
    let mut backup = recovery::Backup::prepare(&f.path, &admin).unwrap();
    assert!(backup
        .persist(&common, report.review.as_ref().unwrap())
        .unwrap());
    let held = backup.hold(&f.path).unwrap();
    fs::create_dir(&f.path).unwrap();
    let replacement = same_file::Handle::from_path(&f.path).unwrap();
    assert!(backup.finish(false, &f.path, &common, &mut report).is_err());
    assert_eq!(same_file::Handle::from_path(&f.path).unwrap(), replacement);
    assert!(fs::read_dir(&f.path).unwrap().next().is_none());
    let review = report.review.unwrap();
    assert!(paths::same(
        Path::new(&review.recovery_path.unwrap()),
        &held
    ));
    assert!(held.join("README.md").is_file());
    assert!(Path::new(&review.metadata_path.unwrap())
        .join("index")
        .is_file());
    assert!(review.recovery_ref_prefix.is_some());
}

#[test]
fn a_new_ignored_file_after_preview_is_not_covered_by_a_previous_approval() {
    let f = Fixture::new();
    f.write("secrets/a", "old");
    let request = f.request(false);
    f.write("secrets/b", "new");
    let review = f.confirm(&request).review.unwrap();
    assert_eq!(review.outcome, RemovalOutcome::Changed);
    assert!(review.losses.contains(&WorktreeLoss::Ignored {
        path: "secrets/b".into()
    }));
    assert!(f.path.join("secrets/b").exists());
    let partial = WorktreeRemoveRequest {
        expected: review.state,
        accepted: request.accepted,
    };
    assert_eq!(
        f.confirm(&partial).review.unwrap().outcome,
        RemovalOutcome::Blocked
    );
}

#[test]
fn choosing_delete_for_a_squash_requires_consent_for_the_unreachable_commit_ids() {
    let f = Fixture::new();
    f.write("README.md", "one");
    f.git(&["commit", "-qam", "one"]);
    f.write("README.md", "two");
    f.git(&["commit", "-qam", "two"]);
    f.repo.git(&["merge", "--squash", "topic"]);
    f.repo.git(&["commit", "-qm", "squashed"]);
    let mut request = f.request(true);
    assert_eq!(request.accepted.len(), 2);
    request.accepted.remove(0);
    assert!(!f.confirm(&request).removed);
    assert_eq!(
        f.confirm(&f.request(true)).review.unwrap().branch_deleted,
        Some(true)
    );
}

#[test]
fn a_preview_for_one_worktree_cannot_remove_a_different_one_at_the_same_commit() {
    let f = Fixture::new();
    let other = f.home.join("second");
    f.repo
        .git(&["worktree", "add", "-q", "--detach", other.to_str().unwrap()]);
    let result = remove(
        &f.repo.registry,
        &f.repo.path(),
        other.to_str().unwrap(),
        Removal::Confirm {
            home: &f.home,
            request: &f.request(false),
        },
        &f.repo.ws,
    )
    .unwrap();
    assert!(!result.removed && other.is_dir() && f.path.is_dir());
    assert_eq!(result.review.unwrap().outcome, RemovalOutcome::Changed);
}

#[test]
fn a_removed_link_or_symlink_never_takes_its_destination_with_it() {
    let f = Fixture::new();
    let dest = f.home.join("outside");
    fs::create_dir(&dest).unwrap();
    fs::write(dest.join("keep"), "valuable").unwrap();
    let link = f.path.join("out");
    #[cfg(unix)]
    std::os::unix::fs::symlink(&dest, &link).unwrap();
    #[cfg(windows)]
    if let Err(e) = std::os::windows::fs::symlink_dir(&dest, &link) {
        if e.raw_os_error() == Some(1314) {
            return;
        }
        panic!("symlink: {e}");
    }
    assert!(paths::child(&f.path, "out/keep").is_err());
    let request = f.request(false);
    let result = f.confirm(&request);
    assert!(
        result.removed
            || !result.inconclusive.is_empty()
            || result
                .review
                .as_ref()
                .is_some_and(|r| r.outcome == RemovalOutcome::Interrupted)
    );
    assert_eq!(fs::read_to_string(dest.join("keep")).unwrap(), "valuable");
}

#[cfg(windows)]
#[test]
fn long_windows_files_accept_the_same_worktree_with_different_drive_and_file_case() {
    let f = Fixture::new();
    let long = format!("{}local.txt", "long directory name/".repeat(15));
    f.write(&long, "a change");
    assert!(f.path.join(&long).as_os_str().len() > 260);
    let request = f.request(false);
    assert_eq!(
        request.accepted,
        vec![WorktreeLoss::Untracked { path: long }]
    );
    let other_case = f.path.to_string_lossy().to_uppercase();
    let result = remove(
        &f.repo.registry,
        &f.repo.path(),
        &other_case,
        Removal::Confirm {
            home: &f.home,
            request: &request,
        },
        &f.repo.ws,
    )
    .unwrap();
    assert!(result.removed, "{result:?}");
    assert!(!f.path.exists());
}

#[cfg(windows)]
#[test]
fn an_inaccessible_long_root_is_still_listed_and_never_treated_as_clean() {
    let mut f = Fixture::new();
    f.repo.git(&["config", "core.longpaths", "true"]);
    let parent = (0..5).fold(f.home.clone(), |base, i| {
        base.join(format!("long directory {i} {}", "x".repeat(34)))
    });
    fs::create_dir_all(&parent).unwrap();
    let moved = parent.join("Later Étape");
    f.repo.git(&[
        "worktree",
        "move",
        "--",
        f.path.to_str().unwrap(),
        moved.to_str().unwrap(),
    ]);
    f.path = moved;
    f.write("valuable.txt", "a change");
    let report = f.preview(false);
    assert!(
        report.review.as_ref().is_some_and(|r| !r.safe),
        "{report:?}"
    );
    if report.untracked_count == 0 {
        assert!(
            report
                .inconclusive
                .iter()
                .any(|e| e.contains("shorter path")),
            "{report:?}"
        );
    }
    let mut request = f.request(false);
    request.accepted.clear();
    assert!(!f.confirm(&request).removed);
    assert!(f.path.join("valuable.txt").is_file());
}

#[test]
fn wsl_removal_never_resolves_a_linux_path_as_a_local_checkout() {
    let f = Fixture::new();
    let ws = WorkspaceEnv::Wsl {
        distro: "Ubuntu".into(),
    };
    let error = remove(
        &f.repo.registry,
        &f.repo.path(),
        f.path.to_str().unwrap(),
        Removal::Confirm {
            home: &f.home,
            request: &f.request(false),
        },
        &ws,
    )
    .unwrap_err();
    assert!(matches!(error, GitError::Unsupported(_)));
    assert!(f.path.exists());
}

#[test]
#[cfg(unix)]
fn non_utf8_sibling_does_not_block_inspection_or_missing_checkout_removal() {
    use std::os::unix::ffi::OsStrExt;
    let f = Fixture::new();
    // A registration can come from another filesystem. APFS itself cannot
    // create the non-UTF-8 directory, but Git still lists its backlink.
    let other = f.home.join("other");
    f.repo
        .git(&["worktree", "add", "-q", "--detach", other.to_str().unwrap()]);
    let gitdir =
        PathBuf::from(git_in(&other, &["rev-parse", "--absolute-git-dir"]).trim()).join("gitdir");
    let raw = f.home.join(std::ffi::OsStr::from_bytes(b"other-\xff"));
    let backlink = [raw.join(".git").as_os_str().as_bytes(), b"\n"].concat();
    fs::write(&gitdir, &backlink).unwrap();
    let listing = list(&f.repo.registry, &f.repo.path(), &f.repo.ws).unwrap();
    let unavailable = listing.iter().find(|e| e.access_error.is_some()).unwrap();
    assert_eq!(unavailable.location(), raw);
    assert!(preview_removal(
        &f.repo.registry,
        &f.repo.path(),
        &unavailable.path,
        &f.options(false),
        &f.repo.ws,
        &f.home
    )
    .is_err());
    let report = inspect_removal(
        &f.repo.registry,
        &f.repo.path(),
        f.path.to_str().unwrap(),
        &f.repo.ws,
        &[],
    )
    .unwrap();
    assert!(report.blockers.is_empty(), "{report:?}");
    fs::remove_dir_all(&f.path).unwrap();
    let report = f.confirm(&f.request(false));
    assert!(report.removed, "{report:?}");
    assert_eq!(fs::read(gitdir).unwrap(), backlink);
    assert!(other.join(".git").is_file());
}

#[test]
fn incomplete_sibling_registration_does_not_hide_a_valid_missing_checkout() {
    let f = Fixture::new();
    let orphan = f.admin().parent().unwrap().join("unfinished");
    fs::create_dir(&orphan).unwrap();
    fs::remove_dir_all(&f.path).unwrap();
    let request = f.request(false);
    assert!(matches!(
        request.accepted.as_slice(),
        [WorktreeLoss::MissingFolder { .. }]
    ));
    let report = f.confirm(&request);
    assert!(report.removed, "{report:?}");
    assert!(orphan.is_dir());
}

#[test]
fn a_missing_folder_can_still_have_staged_work_in_its_own_index() {
    let f = Fixture::new();
    f.write("added file", "only in the index\n");
    f.git(&["add", "--", "added file"]);
    let admin = f.admin();
    f.repo.write("main-only", "staged elsewhere\n");
    f.repo.git(&["add", "--", "main-only"]);
    fs::remove_dir_all(&f.path).unwrap();

    let mut request = f.request(false);
    assert_eq!(request.accepted.len(), 2, "{request:?}");
    assert!(request.accepted.contains(&WorktreeLoss::Changed {
        path: "added file".into(),
        from: None,
    }));
    request
        .accepted
        .retain(|loss| matches!(loss, WorktreeLoss::MissingFolder { .. }));
    let report = f.confirm(&request);
    assert!(!report.removed && admin.join("index").is_file());
    assert_eq!(report.review.unwrap().outcome, RemovalOutcome::Blocked);
    assert!(f.confirm(&f.request(false)).removed);
    assert_eq!(
        f.repo.git(&["diff", "--cached", "--name-only"]).trim(),
        "main-only"
    );
}

#[test]
fn a_registered_worktree_nested_in_an_ignored_cache_protects_its_parent() {
    let f = Fixture::new();
    let before = f.request(false);
    let nested = f.path.join("target").join("linked");
    f.repo
        .git(&["worktree", "add", "-qb", "nested", nested.to_str().unwrap()]);
    for present in [true, false] {
        if !present {
            fs::remove_dir_all(&nested).unwrap();
        }
        let result = remove_reviewed(
            &f.repo.registry,
            &f.repo.path(),
            f.path.to_str().unwrap(),
            &before,
            &f.repo.ws,
            &f.home,
        );
        assert!(result.unwrap_err().to_string().contains("another worktree"));
        assert!(f.path.join("README.md").is_file());
        assert_eq!(nested.exists(), present);
    }
    assert!(!f.repo.root.join(".git/terax-tasks.lock").exists());
}

#[test]
fn git_storage_is_never_a_removal_target() {
    let f = Fixture::new();
    let private = f.repo.root.join(".git/embedded");
    f.repo.git(&[
        "worktree",
        "add",
        "-qb",
        "private",
        private.to_str().unwrap(),
    ]);
    let result = preview_removal(
        &f.repo.registry,
        &f.repo.path(),
        private.to_str().unwrap(),
        &f.options(false),
        &f.repo.ws,
        &f.home,
    );
    assert!(result.unwrap_err().to_string().contains("Git data"));
    assert!(private.join(".git").is_file());
}

#[test]
fn replacing_a_folder_with_identical_files_invalidates_the_approval() {
    let f = Fixture::new();
    let approval = f.request(false);
    let old = f.home.join("old");
    fs::rename(&f.path, &old).unwrap();
    fs::create_dir(&f.path).unwrap();
    for file in [".git", ".gitignore", "README.md"] {
        fs::copy(old.join(file), f.path.join(file)).unwrap();
    }
    let report = f.confirm(&approval);
    assert!(!report.removed);
    let review = report.review.unwrap();
    assert_eq!(review.outcome, RemovalOutcome::Changed);
    assert!(review.safe);
    assert_ne!(review.state.fingerprint, approval.expected.fingerprint);
    assert!(f.path.join("README.md").is_file() && old.join("README.md").is_file());
}

#[test]
fn recovery_metadata_cannot_be_used_after_the_index_changes() {
    let f = Fixture::new();
    let dir = f.admin();
    let common = fs::canonicalize(f.repo.root.join(".git")).unwrap();
    let report = f.preview(false);
    let mut backup = recovery::Backup::prepare(&f.path, &dir).unwrap();
    backup.verify(&f.path, &common).unwrap();
    f.write("README.md", "staged later");
    f.git(&["add", "--", "README.md"]);
    assert!(backup.verify(&f.path, &common).is_err());
    assert!(!backup
        .persist(&common, report.review.as_ref().unwrap())
        .unwrap());
    assert_eq!(f.git(&["show", ":README.md"]), "staged later");
}

#[test]
fn ignored_cache_with_a_bare_backup_is_never_disposable() {
    let f = Fixture::new();
    let private = f.path.join("target/backup.git");
    fs::create_dir_all(&private).unwrap();
    git_in(&private, &["init", "-q", "--bare"]);
    f.assert_blocked(RemoveBlocker::Inconclusive);
    assert!(private.join("HEAD").is_file());
    assert!(recovery::Backup::prepare(&f.path, &f.admin()).is_err());
}

#[test]
fn an_ignored_cache_cannot_hide_a_nested_checkout() {
    let f = Fixture::new();
    let nested = f.path.join("target/local");
    fs::create_dir_all(&nested).unwrap();
    git_in(&nested, &["init", "-q", "-b", "inside"]);
    f.write("target/local/data", "private work");
    let preview = f.preview(false);
    assert!(!preview.review.unwrap().safe);
    assert!(preview
        .inconclusive
        .iter()
        .any(|e| e.contains("nested Git repository")));
    f.assert_blocked(RemoveBlocker::Inconclusive);
    assert!(nested.join("data").exists());
}
