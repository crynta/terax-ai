//! Exercise the public Git services with local bare remotes and real hook exits.

use std::io::Write;
use std::path::Path;

use super::{branch, git_in, operations, with_remote, GitError, TestRepo};
use crate::modules::git::review::{ApplyMode, GitDiffScope};
use crate::modules::git::review_tests::{apply, file_diff, hunks, numbered};

fn install_hook(git_dir: &Path, name: &str, body: &str) {
    let hooks = git_dir.join("hooks");
    std::fs::create_dir_all(&hooks).unwrap();
    let mut options = std::fs::OpenOptions::new();
    options.create_new(true).write(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        options.mode(0o700);
    }
    let mut file = options.open(hooks.join(name)).unwrap();
    writeln!(file, "#!/bin/sh\n{body}").unwrap();
}

#[test]
fn only_the_selected_hunk_reaches_the_remote() {
    let repo = TestRepo::new();
    let (_keep, remote) = with_remote(&repo);
    let base = numbered(30, "row");
    repo.write("two.txt", &base);
    repo.commit_all("two distant changes");
    let selected = base.replace("row3\n", "first\n");
    let edited = selected.replace("row25\n", "last\n");
    repo.write("two.txt", &edited);
    repo.write("other.txt", "untracked\n");

    let paths = ["two.txt".into()];
    operations::stage(&repo.registry, &repo.path(), &paths, &repo.ws).unwrap();
    assert_eq!(repo.staged("two.txt"), edited);
    operations::unstage(&repo.registry, &repo.path(), &paths, &repo.ws).unwrap();
    assert_eq!(repo.staged("two.txt"), base);

    let diff = file_diff(&repo, &GitDiffScope::Unstaged, "two.txt");
    assert_eq!(diff.hunks.len(), 2);
    let outcome = apply(
        &repo,
        GitDiffScope::Unstaged,
        "two.txt",
        ApplyMode::Stage,
        hunks(std::slice::from_ref(&diff.hunks[0].id)),
    );
    assert!(outcome.applied, "{:?}", outcome.refusal);
    assert_eq!(repo.staged("two.txt"), selected);
    let commit =
        operations::commit(&repo.registry, &repo.path(), "first edit", false, &repo.ws).unwrap();
    assert_eq!(repo.git(&["rev-parse", "HEAD"]).trim(), commit.commit_sha);
    assert_eq!(commit.summary, "first edit");

    let push = operations::push(&repo.registry, &repo.path(), true, &repo.ws).unwrap();
    assert!(push.pushed);
    assert_eq!(push.remote.as_deref(), Some("origin"));
    assert_eq!(push.branch.as_deref(), Some("main"));
    assert_eq!(
        git_in(&remote, &["rev-parse", "refs/heads/main"]).trim(),
        commit.commit_sha
    );
    assert_eq!(git_in(&remote, &["show", "main:two.txt"]), selected);
    assert_eq!(repo.git(&["rev-parse", "@{u}"]).trim(), commit.commit_sha);
    assert_eq!(repo.read("two.txt"), edited);
    assert_eq!(
        repo.git(&["status", "--porcelain"]),
        " M two.txt\n?? other.txt\n"
    );
}

#[test]
fn a_branch_change_in_post_commit_cannot_report_the_peer_commit_as_new() {
    let repo = TestRepo::new();
    let before = repo.git(&["rev-parse", "HEAD"]);
    repo.git(&["branch", "peer"]);
    repo.write("README.md", "main edit\n");
    operations::stage(
        &repo.registry,
        &repo.path(),
        &["README.md".into()],
        &repo.ws,
    )
    .unwrap();
    install_hook(
        &repo.root.join(".git"),
        "post-commit",
        "git symbolic-ref HEAD refs/heads/peer",
    );

    let result = operations::commit(&repo.registry, &repo.path(), "main edit", false, &repo.ws);
    let main = repo.git(&["rev-parse", "refs/heads/main"]);
    assert_ne!(main, before);
    assert_eq!(repo.git(&["rev-parse", "main^"]), before);
    assert_eq!(
        repo.git(&["symbolic-ref", "HEAD"]).trim(),
        "refs/heads/peer"
    );
    assert_eq!(repo.git(&["rev-parse", "HEAD"]), before);
    if let Ok(receipt) = result {
        assert_eq!(receipt.commit_sha, main.trim());
        assert_eq!(receipt.summary, "main edit");
    }
}

#[test]
fn a_refused_commit_keeps_the_staged_and_unstaged_versions() {
    let repo = TestRepo::new();
    let head = repo.git(&["rev-parse", "HEAD"]);
    repo.write("README.md", "selected\n");
    operations::stage(
        &repo.registry,
        &repo.path(),
        &["README.md".into()],
        &repo.ws,
    )
    .unwrap();
    repo.write("README.md", "later\n");
    let index = repo.git(&["ls-files", "--stage", "-z"]);
    install_hook(
        &repo.root.join(".git"),
        "pre-commit",
        "echo refused >> .git/attempts\necho 'fixture refused' >&2\nexit 1",
    );

    let result = operations::commit(&repo.registry, &repo.path(), "refused", false, &repo.ws);
    assert!(
        matches!(result, Err(GitError::CommandFailed { detail, .. }) if detail.contains("fixture refused"))
    );
    assert_eq!(repo.read(".git/attempts"), "refused\n");
    assert_eq!(repo.git(&["rev-parse", "HEAD"]), head);
    assert_eq!(repo.git(&["ls-files", "--stage", "-z"]), index);
    assert_eq!(repo.read("README.md"), "later\n");
}

#[test]
fn a_refused_push_leaves_the_new_commit_one_ahead_without_retrying() {
    let repo = TestRepo::new();
    let (_keep, remote) = with_remote(&repo);
    operations::push(&repo.registry, &repo.path(), true, &repo.ws).unwrap();
    let published = git_in(&remote, &["rev-parse", "refs/heads/main"]);
    repo.write("README.md", "ready\n");
    operations::stage(
        &repo.registry,
        &repo.path(),
        &["README.md".into()],
        &repo.ws,
    )
    .unwrap();
    let commit =
        operations::commit(&repo.registry, &repo.path(), "ready", false, &repo.ws).unwrap();
    install_hook(&remote, "pre-receive", "echo refused >> attempts\nexit 1");

    let result = operations::push(&repo.registry, &repo.path(), false, &repo.ws);
    assert!(matches!(result, Err(GitError::CommandFailed { .. })));
    assert_eq!(
        std::fs::read_to_string(remote.join("attempts")).unwrap(),
        "refused\n"
    );
    assert_eq!(repo.git(&["rev-parse", "HEAD"]).trim(), commit.commit_sha);
    assert_eq!(
        git_in(&remote, &["rev-parse", "refs/heads/main"]),
        published
    );
    assert_eq!(repo.git(&["rev-parse", "@{u}"]), published);
    let info = branch::upstream_info(&repo.registry, &repo.path(), &repo.ws).unwrap();
    assert_eq!(info.upstream.as_deref(), Some("origin/main"));
    assert_eq!((info.ahead, info.behind), (1, 0));
}

#[test]
fn a_push_to_a_fork_cannot_report_the_unchanged_tracking_remote() {
    let repo = TestRepo::new();
    let (_keep, origin) = with_remote(&repo);
    operations::push(&repo.registry, &repo.path(), true, &repo.ws).unwrap();
    let published = git_in(&origin, &["rev-parse", "refs/heads/main"]);
    let (_keep_fork, fork) = super::scratch();
    git_in(&fork, &["init", "-q", "--bare", "-b", "main"]);
    repo.git(&["remote", "add", "fork", &fork.to_string_lossy()]);
    repo.git(&["config", "branch.main.pushRemote", "fork"]);
    repo.git(&["config", "push.default", "current"]);
    repo.write("README.md", "only on fork\n");
    let local = repo.commit_all("for fork");

    let result = operations::push(&repo.registry, &repo.path(), false, &repo.ws).unwrap();
    assert_eq!(
        git_in(&origin, &["rev-parse", "refs/heads/main"]),
        published
    );
    assert_eq!(repo.git(&["rev-parse", "@{u}"]), published);
    assert_eq!(
        git_in(&fork, &["rev-parse", "refs/heads/main"]).trim(),
        local
    );
    assert!(result.pushed);
    assert_eq!(result.remote.as_deref(), Some("fork"));
    assert_eq!(result.branch.as_deref(), Some("main"));
}

#[test]
fn a_sibling_with_the_same_tree_is_not_the_commit_we_made() {
    let repo = TestRepo::new();
    repo.write("README.md", "intended\n");
    repo.git(&["add", "--", "README.md"]);
    let tree = repo.git(&["write-tree"]);
    let sibling = repo.git(&["commit-tree", tree.trim(), "-p", "HEAD", "-m", "other"]);
    install_hook(
        &repo.root.join(".git"),
        "post-commit",
        &format!("git update-ref HEAD {}", sibling.trim()),
    );

    let result = operations::commit(&repo.registry, &repo.path(), "mine", false, &repo.ws);
    assert_eq!(repo.git(&["rev-parse", "HEAD"]), sibling);
    assert_eq!(
        repo.git(&["show", "-s", "--format=%s", "HEAD@{1}"]),
        "mine\n"
    );
    assert!(matches!(
        result,
        Err(GitError::CommandFailed {
            context: "Git committed changes",
            ..
        })
    ));
}

#[test]
fn returning_through_the_old_tip_cannot_confirm_a_later_replacement() {
    let repo = TestRepo::new();
    let old = repo.git(&["rev-parse", "HEAD"]);
    repo.write("README.md", "intended\n");
    repo.git(&["add", "--", "README.md"]);
    let tree = repo.git(&["write-tree"]);
    let sibling = repo.git(&["commit-tree", tree.trim(), "-p", "HEAD", "-m", "other"]);
    install_hook(
        &repo.root.join(".git"),
        "post-commit",
        &format!(
            "git update-ref HEAD {}\ngit update-ref HEAD {}",
            old.trim(),
            sibling.trim()
        ),
    );
    let result = operations::commit(&repo.registry, &repo.path(), "mine", false, &repo.ws);
    assert_eq!(repo.git(&["rev-parse", "HEAD"]), sibling);
    assert_eq!(repo.git(&["rev-parse", "HEAD@{1}"]), old);
    assert_eq!(
        repo.git(&["show", "-s", "--format=%s", "HEAD@{2}"]),
        "mine\n"
    );
    assert!(matches!(
        result,
        Err(GitError::CommandFailed {
            context: "Git committed changes",
            ..
        })
    ));
}

#[test]
fn a_commit_can_be_verified_without_a_reflog() {
    let repo = TestRepo::new();
    repo.git(&["config", "core.logAllRefUpdates", "false"]);
    repo.git(&["checkout", "-qb", "right]side"]);
    repo.write("README.md", "edit\n");
    repo.git(&["add", "--", "README.md"]);
    let message = "change [a] on a branch without a reflog";
    let receipt =
        operations::commit(&repo.registry, &repo.path(), message, false, &repo.ws).unwrap();
    assert_eq!(receipt.summary, message);
    assert_eq!(receipt.commit_sha, repo.git(&["rev-parse", "HEAD"]).trim());
    assert!(repo
        .git(&[
            "log",
            "-g",
            "-1",
            "--format=%H",
            "refs/heads/right]side",
            "--"
        ])
        .is_empty());
}

#[test]
fn a_busy_checkout_leaves_the_staged_selection_alone() {
    let repo = TestRepo::new();
    let root = crate::modules::git::plumbing::open_worktree(&repo.registry, &repo.path(), &repo.ws)
        .unwrap();
    let lock = crate::modules::git::plumbing::lock_for_repo(&root);
    repo.write("README.md", "reviewed\n");
    repo.git(&["add", "--", "README.md"]);
    repo.write("README.md", "new\n");
    let selection = ["README.md".to_string()];
    let _guard = lock.lock().unwrap();
    assert!(operations::stage(&repo.registry, &repo.path(), &selection, &repo.ws).is_err());
    assert!(operations::unstage(&repo.registry, &repo.path(), &selection, &repo.ws).is_err());
    assert_eq!(repo.staged("README.md"), "reviewed\n");
    assert_eq!(repo.read("README.md"), "new\n");
}

#[test]
fn an_amend_that_returns_to_the_old_tip_is_unconfirmed() {
    let repo = TestRepo::new();
    let before = repo.git(&["rev-parse", "HEAD"]);
    repo.write("README.md", "amended\n");
    repo.git(&["add", "--", "README.md"]);
    install_hook(
        &repo.root.join(".git"),
        "post-commit",
        &format!("git update-ref HEAD {}", before.trim()),
    );

    let result = operations::commit(&repo.registry, &repo.path(), "amended", true, &repo.ws);
    assert_eq!(repo.git(&["rev-parse", "HEAD"]), before);
    assert_eq!(repo.git(&["show", "HEAD@{1}:README.md"]), "amended\n");
    assert!(matches!(
        result,
        Err(GitError::CommandFailed {
            context: "Git committed changes",
            ..
        })
    ));
}

#[test]
fn a_hook_that_stages_extra_content_cannot_confirm_the_reviewed_tree() {
    let repo = TestRepo::new();
    repo.write("README.md", "intended\n");
    repo.git(&["add", "--", "README.md"]);
    repo.write("extra", "added by hook\n");
    install_hook(
        &repo.root.join(".git"),
        "pre-commit",
        "echo run >> .git/attempts\ngit add -- extra",
    );

    let result = operations::commit(&repo.registry, &repo.path(), "reviewed", false, &repo.ws);
    assert_eq!(repo.read(".git/attempts"), "run\n");
    assert_eq!(repo.git(&["show", "HEAD:extra"]), "added by hook\n");
    assert_eq!(repo.git(&["rev-list", "--count", "HEAD"]), "2\n");
    assert!(matches!(
        result,
        Err(GitError::CommandFailed {
            context: "Git committed changes",
            ..
        })
    ));
}

#[test]
fn multiple_push_destinations_are_refused_before_any_transfer() {
    let repo = TestRepo::new();
    let (_keep, first) = with_remote(&repo);
    let (_keep_peer, second) = super::scratch();
    git_in(&second, &["init", "-q", "--bare", "-b", "main"]);
    for path in [&first, &second] {
        repo.git(&[
            "config",
            "--add",
            "remote.origin.pushurl",
            &path.to_string_lossy(),
        ]);
    }
    install_hook(
        &repo.root.join(".git"),
        "pre-push",
        "echo run >> .git/attempts",
    );
    let result = operations::push(&repo.registry, &repo.path(), true, &repo.ws);
    assert!(result.is_err());
    assert!(!repo.exists(".git/attempts"));
    for path in [&first, &second] {
        assert!(git_in(path, &["for-each-ref", "refs/heads"]).is_empty());
    }
}

#[test]
fn a_detached_push_is_distinct_from_an_untracked_branch() {
    let repo = TestRepo::new();
    let (_keep, remote) = with_remote(&repo);
    let push = || operations::push(&repo.registry, &repo.path(), false, &repo.ws);
    assert!(matches!(push(), Err(GitError::NoUpstream)));
    repo.git(&["checkout", "-q", "--detach"]);
    let info = branch::upstream_info(&repo.registry, &repo.path(), &repo.ws).unwrap();
    assert!(info.detached);
    let result = push();
    assert!(git_in(&remote, &["for-each-ref", "refs/heads"]).is_empty());
    assert!(result.is_err() && !matches!(result, Err(GitError::NoUpstream)));
}

#[test]
fn a_first_commit_and_an_amend_report_the_actual_revision() {
    let repo = TestRepo::unborn();
    for (body, amend) in [("first\n", false), ("second\n", true)] {
        repo.write("file", body);
        repo.git(&["add", "--", "file"]);
        let message = if amend { "" } else { "a new file" };
        let result =
            operations::commit(&repo.registry, &repo.path(), message, amend, &repo.ws).unwrap();
        assert_eq!(result.commit_sha, repo.git(&["rev-parse", "HEAD"]).trim());
        assert_eq!(result.summary, "a new file");
        assert_eq!(repo.git(&["show", "HEAD:file"]), body);
    }
    assert_eq!(repo.git(&["rev-list", "--count", "HEAD"]).trim(), "1");
}

#[test]
fn an_empty_first_fetch_destination_stops_publication_before_the_remote_changes() {
    let repo = TestRepo::new();
    let (_keep, remote) = with_remote(&repo);
    repo.git(&["config", "remote.origin.fetch", "refs/heads/main:"]);
    repo.git(&[
        "config",
        "--add",
        "remote.origin.fetch",
        "+refs/heads/*:refs/remotes/origin/*",
    ]);
    let head = repo.git(&["rev-parse", "HEAD"]);
    let config = repo.git(&["config", "--local", "--list"]);
    assert!(matches!(
        operations::push(&repo.registry, &repo.path(), true, &repo.ws),
        Err(GitError::Unsupported(
            "Cannot verify this remote's branch mapping. Push from the terminal."
        ))
    ));
    assert_eq!(repo.git(&["rev-parse", "HEAD"]), head);
    assert_eq!(repo.git(&["config", "--local", "--list"]), config);
    assert_eq!(git_in(&remote, &["for-each-ref", "refs/heads/main"]), "");

    // Git can still send the commit, but it does not store origin/main.
    repo.git(&["push", "-q", "origin", "main"]);
    assert_eq!(git_in(&remote, &["rev-parse", "main"]), head);
    assert_eq!(repo.git(&["for-each-ref", "refs/remotes/origin/main"]), "");
}

#[test]
fn a_fetch_only_source_keeps_the_unique_tracking_destination() {
    let repo = TestRepo::new();
    let (_keep, remote) = with_remote(&repo);
    repo.git(&["config", "--add", "remote.origin.fetch", "refs/heads/main"]);
    let result = operations::push(&repo.registry, &repo.path(), true, &repo.ws).unwrap();
    assert!(result.pushed);
    let planned = repo.git(&["rev-parse", "HEAD"]);
    assert_eq!(git_in(&remote, &["rev-parse", "refs/heads/main"]), planned);
    assert_eq!(repo.git(&["rev-parse", "@{u}"]), planned);
}

#[test]
fn a_tracked_push_cannot_choose_the_first_of_two_merge_branches() {
    let repo = TestRepo::new();
    let (_keep, remote) = with_remote(&repo);
    repo.git(&["push", "-q", "--set-upstream", "origin", "main"]);
    let existing = git_in(&remote, &["rev-parse", "refs/heads/main"]);
    repo.git(&["config", "--add", "branch.main.merge", "refs/heads/peer"]);
    repo.write("README.md", "local only\n");
    repo.commit_all("edit");
    for mode in ["upstream", "tracking", "simple"] {
        repo.git(&["config", "push.default", mode]);
        let result = operations::push(&repo.registry, &repo.path(), false, &repo.ws);
        assert!(matches!(result, Err(GitError::Unsupported(_))), "{mode}");
        assert_eq!(git_in(&remote, &["rev-parse", "refs/heads/main"]), existing);
        assert_eq!(git_in(&remote, &["for-each-ref", "refs/heads/peer"]), "");
    }
    repo.git(&["config", "push.default", "current"]);
    assert!(
        operations::push(&repo.registry, &repo.path(), false, &repo.ws)
            .unwrap()
            .pushed
    );
    assert_eq!(
        git_in(&remote, &["rev-parse", "refs/heads/main"]),
        repo.git(&["rev-parse", "HEAD"])
    );
}

#[test]
fn a_changed_remote_during_a_tracked_update_cannot_confirm_the_push() {
    let repo = TestRepo::new();
    let (_keep, remote) = with_remote(&repo);
    repo.git(&["push", "-q", "--set-upstream", "origin", "main"]);
    repo.write("README.md", "update\n");
    let revision = repo.commit_all("edit");
    install_hook(
        &repo.root.join(".git"),
        "pre-push",
        "echo run >> .git/attempts\ngit remote set-url origin ./another-repo",
    );
    let result = operations::push(&repo.registry, &repo.path(), false, &repo.ws);
    assert!(matches!(
        result,
        Err(GitError::CommandFailed {
            context: "Push not confirmed",
            ..
        })
    ));
    assert_eq!(repo.read(".git/attempts").lines().count(), 1);
    assert_eq!(
        git_in(&remote, &["rev-parse", "refs/heads/main"]).trim(),
        revision
    );
}

#[test]
fn a_push_can_follow_a_differently_named_upstream_without_creating_a_second_branch() {
    let repo = TestRepo::new();
    let (_keep, remote) = with_remote(&repo);
    repo.git(&[
        "push",
        "-q",
        "--set-upstream",
        "origin",
        "refs/heads/main:refs/heads/team/topic",
    ]);
    repo.git(&["config", "push.default", "upstream"]);
    repo.write("README.md", "edit\n");
    let sha = repo.commit_all("for topic");
    let push = || operations::push(&repo.registry, &repo.path(), false, &repo.ws);
    let result = push().unwrap();
    assert!(result.pushed);
    assert_eq!(result.branch.as_deref(), Some("team/topic"));
    assert_eq!(
        git_in(&remote, &["rev-parse", "refs/heads/team/topic"]).trim(),
        sha
    );
    assert_eq!(
        git_in(
            &remote,
            &["for-each-ref", "--format=%(refname)", "refs/heads"]
        )
        .trim(),
        "refs/heads/team/topic"
    );
    assert!(!push().unwrap().pushed);
}

#[test]
fn first_publication_rechecks_the_checkout_and_does_not_retry_a_moved_branch() {
    let repo = TestRepo::new();
    let (_keep, remote) = with_remote(&repo);
    let planned = repo.git(&["rev-parse", "HEAD"]);
    let other = repo.git(&["commit-tree", "HEAD^{tree}", "-p", "HEAD", "-m", "later"]);
    install_hook(
        &repo.root.join(".git"),
        "pre-push",
        &format!(
            "echo push >> .git/attempts\ngit update-ref refs/heads/main {} {}",
            other.trim(),
            planned.trim()
        ),
    );
    let result = operations::push(&repo.registry, &repo.path(), true, &repo.ws);
    assert!(matches!(
        result,
        Err(GitError::CommandFailed {
            context: "Push not confirmed",
            ..
        })
    ));
    assert_eq!(repo.read(".git/attempts").lines().count(), 1);
    assert_eq!(repo.git(&["rev-parse", "HEAD"]), other);
    assert_eq!(git_in(&remote, &["rev-parse", "refs/heads/main"]), planned);
}

#[test]
fn a_short_source_must_still_select_a_single_explicit_branch() {
    let repo = TestRepo::new();
    let (_keep, remote) = with_remote(&repo);
    repo.git(&["push", "-q", "--set-upstream", "origin", "main"]);
    let main = repo.git(&["rev-parse", "HEAD"]);
    git_in(&remote, &["tag", "topic", "main"]);
    repo.write("README.md", "local\n");
    let later = repo.commit_all("edit");
    let push = || operations::push(&repo.registry, &repo.path(), false, &repo.ws);
    for value in [
        "main:topic",
        "main:refs/tags/topic",
        "peer:refs/heads/topic",
        "+main:refs/heads/topic",
    ] {
        repo.git(&["config", "remote.origin.push", value]);
        assert!(push().is_err(), "{value}");
        assert_eq!(git_in(&remote, &["for-each-ref", "refs/heads/topic"]), "");
    }
    repo.git(&["config", "remote.origin.push", "main:refs/heads/topic"]);
    let result = push().unwrap();
    assert!(result.pushed);
    assert_eq!(result.branch.as_deref(), Some("topic"));
    assert_eq!(
        git_in(&remote, &["rev-parse", "refs/heads/topic"]).trim(),
        later
    );
    assert_eq!(git_in(&remote, &["rev-parse", "refs/heads/main"]), main);
    assert_eq!(git_in(&remote, &["rev-parse", "refs/tags/topic"]), main);
    assert_eq!(repo.git(&["rev-parse", "@{u}"]), main);
}

#[test]
fn a_short_push_source_cannot_choose_between_a_tag_and_a_branch() {
    let repo = TestRepo::new();
    let (_keep, remote) = with_remote(&repo);
    repo.git(&["push", "-q", "--set-upstream", "origin", "main"]);
    repo.git(&["tag", "main", "HEAD"]);
    repo.git(&["config", "core.warnAmbiguousRefs", "false"]);
    repo.git(&["config", "remote.origin.push", "main:refs/heads/topic"]);
    repo.write("README.md", "local\n");
    let later = repo.commit_all("edit");
    let push = || operations::push(&repo.registry, &repo.path(), false, &repo.ws);
    assert!(matches!(push(), Err(GitError::Unsupported(_))));
    assert_eq!(git_in(&remote, &["for-each-ref", "refs/heads/topic"]), "");
    repo.git(&[
        "config",
        "remote.origin.push",
        "refs/heads/main:refs/heads/topic",
    ]);
    assert_eq!(push().unwrap().branch.as_deref(), Some("topic"));
    assert_eq!(
        git_in(&remote, &["rev-parse", "refs/heads/topic"]).trim(),
        later
    );
}

#[test]
fn a_pattern_publishes_only_the_selected_branch_and_respects_tracking_exclusions() {
    let repo = TestRepo::new();
    let (_keep, remote) = with_remote(&repo);
    repo.git(&["push", "-q", "--set-upstream", "origin", "main"]);
    repo.git(&["branch", "peer"]);
    repo.git(&[
        "config",
        "remote.origin.push",
        "refs/heads/*:refs/heads/team/*",
    ]);
    repo.git(&[
        "config",
        "--add",
        "remote.origin.fetch",
        "^refs/heads/private/*",
    ]);
    let push = || operations::push(&repo.registry, &repo.path(), false, &repo.ws);
    assert_eq!(push().unwrap().branch.as_deref(), Some("team/main"));
    let published = git_in(&remote, &["rev-parse", "refs/heads/team/main"]);
    assert_eq!(published, repo.git(&["rev-parse", "HEAD"]));
    assert_eq!(
        git_in(&remote, &["for-each-ref", "refs/heads/team/peer"]),
        ""
    );
    repo.write("README.md", "later\n");
    repo.commit_all("edit");
    repo.git(&[
        "config",
        "--add",
        "remote.origin.fetch",
        "^refs/heads/team/*",
    ]);
    assert!(matches!(push(), Err(GitError::Unsupported(_))));
    assert_eq!(
        git_in(&remote, &["rev-parse", "refs/heads/team/main"]),
        published
    );
}

#[test]
fn a_push_cannot_silently_publish_another_branch() {
    let repo = TestRepo::new();
    let (_keep, remote) = with_remote(&repo);
    operations::push(&repo.registry, &repo.path(), true, &repo.ws).unwrap();
    let published = git_in(&remote, &["rev-parse", "refs/heads/main"]);
    repo.write("README.md", "new\n");
    repo.commit_all("local");
    repo.git(&["branch", "private"]);
    repo.git(&[
        "config",
        "remote.origin.push",
        "refs/heads/main:refs/heads/main",
    ]);
    repo.git(&[
        "config",
        "--add",
        "remote.origin.push",
        "refs/heads/private:refs/heads/private",
    ]);
    let result = operations::push(&repo.registry, &repo.path(), false, &repo.ws);
    assert!(result.is_err());
    assert_eq!(
        git_in(&remote, &["rev-parse", "refs/heads/main"]),
        published
    );
    assert_eq!(git_in(&remote, &["for-each-ref", "refs/heads/private"]), "");
}

#[test]
fn first_publication_pins_the_reviewed_commit_and_tracks_the_mapped_ref() {
    let repo = TestRepo::new();
    let (_keep, remote) = with_remote(&repo);
    let planned = repo.git(&["rev-parse", "HEAD"]);
    let planned = planned.trim();
    let other = repo.git(&["commit-tree", "HEAD^{tree}", "-p", "HEAD", "-m", "other"]);
    repo.git(&["branch", planned, other.trim()]);
    repo.git(&[
        "config",
        "remote.origin.fetch",
        "+refs/heads/*:refs/remotes/team/*",
    ]);
    install_hook(&repo.root.join(".git"), "pre-push", "cat >> .git/updates");

    let result = operations::push(&repo.registry, &repo.path(), true, &repo.ws).unwrap();
    assert!(result.pushed);
    assert_eq!(
        repo.read(".git/updates"),
        format!(
            "{planned}^{{commit}} {planned} refs/heads/main {}\n",
            "0".repeat(planned.len())
        )
    );
    assert_eq!(git_in(&remote, &["rev-parse", "main"]).trim(), planned);
    assert_eq!(repo.git(&["rev-parse", "@{u}"]).trim(), planned);
    assert_eq!(
        repo.git(&["rev-parse", "--symbolic-full-name", "@{u}"])
            .trim(),
        "refs/remotes/team/main"
    );
}

#[test]
fn first_publication_cannot_replace_tracking_selected_during_push() {
    let repo = TestRepo::new();
    let (_keep, remote) = with_remote(&repo);
    let planned = repo.git(&["rev-parse", "HEAD"]);
    install_hook(
        &repo.root.join(".git"),
        "pre-push",
        "echo run >> .git/attempts\ngit config branch.main.remote origin\ngit config branch.main.merge refs/heads/peer",
    );

    let result = operations::push(&repo.registry, &repo.path(), true, &repo.ws);
    assert!(matches!(
        result,
        Err(GitError::CommandFailed {
            context: "Push not confirmed",
            ..
        })
    ));
    assert_eq!(repo.read(".git/attempts"), "run\n");
    assert_eq!(git_in(&remote, &["rev-parse", "main"]), planned);
    assert_eq!(
        repo.git(&["config", "branch.main.merge"]),
        "refs/heads/peer\n"
    );
}

#[test]
fn publication_refuses_a_tracking_name_shared_by_two_remote_branches() {
    let repo = TestRepo::new();
    let (_keep, remote) = with_remote(&repo);
    repo.git(&[
        "config",
        "remote.origin.fetch",
        "+refs/heads/peer:refs/remotes/team/main",
    ]);
    repo.git(&[
        "config",
        "--add",
        "remote.origin.fetch",
        "+refs/heads/*:refs/remotes/team/*",
    ]);
    install_hook(
        &repo.root.join(".git"),
        "pre-push",
        "echo run >> .git/attempts",
    );

    let result = operations::push(&repo.registry, &repo.path(), true, &repo.ws);
    assert!(matches!(result, Err(GitError::Unsupported(_))));
    assert!(!repo.root.join(".git/attempts").exists());
    assert_eq!(git_in(&remote, &["for-each-ref", "refs/heads"]), "");
}

#[test]
fn incomplete_tracking_settings_are_left_alone_before_publication() {
    let repo = TestRepo::new();
    let (_keep, remote) = with_remote(&repo);
    repo.git(&["config", "branch.main.remote", "origin"]);
    assert!(matches!(
        operations::push(&repo.registry, &repo.path(), true, &repo.ws),
        Err(GitError::Unsupported(_))
    ));
    assert_eq!(repo.git(&["config", "branch.main.remote"]).trim(), "origin");
    assert_eq!(git_in(&remote, &["for-each-ref", "refs/heads"]), "");
}

#[test]
fn a_rejected_first_push_leaves_no_upstream_or_destination() {
    let repo = TestRepo::new();
    let (_keep, remote) = with_remote(&repo);
    install_hook(
        &repo.root.join(".git"),
        "pre-push",
        "echo run >> .git/attempts\nexit 1",
    );
    let result = operations::push(&repo.registry, &repo.path(), true, &repo.ws);
    assert!(result.is_err());
    assert_eq!(repo.read(".git/attempts").lines().count(), 1);
    assert_eq!(git_in(&remote, &["for-each-ref", "refs/heads"]), "");
    assert_eq!(
        repo.git(&["for-each-ref", "--format=%(upstream)", "refs/heads/main"])
            .trim(),
        ""
    );
}

#[test]
fn a_different_push_url_cannot_use_the_fetch_servers_advertisement() {
    let repo = TestRepo::new();
    let (_keep, fetch) = with_remote(&repo);
    let (_keep_peer, push) = super::scratch();
    git_in(&push, &["init", "-q", "--bare", "-b", "main"]);
    repo.git(&[
        "remote",
        "set-url",
        "--push",
        "origin",
        &push.to_string_lossy(),
    ]);
    install_hook(
        &repo.root.join(".git"),
        "pre-push",
        "echo run >> .git/attempts",
    );
    let result = operations::push(&repo.registry, &repo.path(), true, &repo.ws);
    assert!(matches!(result, Err(GitError::Unsupported(_))));
    assert!(!repo.exists(".git/attempts"));
    for path in [&fetch, &push] {
        assert!(git_in(path, &["for-each-ref", "refs/heads"]).is_empty());
    }
}

#[test]
fn publishing_never_updates_a_local_branch_through_a_tracking_alias() {
    for existing in [false, true] {
        let repo = TestRepo::new();
        let (_keep, remote) = with_remote(&repo);
        let peer = "refs/heads/peer";
        if existing {
            repo.git(&["branch", "peer"]);
            repo.write("README.md", "publish\n");
            repo.commit_all("ready");
        }
        let tracking = "refs/remotes/origin/main";
        repo.git(&["symbolic-ref", tracking, peer]);
        let heads = || repo.git(&["for-each-ref", "refs/heads"]);
        let before = heads();
        install_hook(
            &repo.root.join(".git"),
            "pre-push",
            "echo run >> .git/attempts",
        );

        let result = operations::push(&repo.registry, &repo.path(), true, &repo.ws);
        assert_eq!(heads(), before);
        assert!(git_in(&remote, &["for-each-ref", "refs/heads"]).is_empty());
        assert_eq!(repo.git(&["symbolic-ref", tracking]).trim(), peer);
        assert!(!repo.exists(".git/attempts"));
        assert!(matches!(result, Err(GitError::Unsupported(_))));
    }
}

#[test]
fn a_branch_whose_name_contains_the_entire_destination_is_left_alone() {
    for alias in [
        "refs/heads/refs/heads/main",
        "refs/tags/refs/heads/main",
        "refs/refs/heads/main",
        "refs/remotes/refs/heads/main",
        "refs/remotes/refs/heads/main/HEAD",
    ] {
        let repo = TestRepo::new();
        let (_keep, remote) = with_remote(&repo);
        repo.git(&["push", "origin", &format!("HEAD:{alias}")]);
        let refs = || git_in(&remote, &["for-each-ref"]);
        let before = refs();
        repo.write("README.md", "publish\n");
        repo.commit_all("ready");
        install_hook(
            &repo.root.join(".git"),
            "pre-push",
            "echo run >> .git/attempts",
        );

        let result = operations::push(&repo.registry, &repo.path(), true, &repo.ws);
        assert_eq!(refs(), before, "{alias}");
        assert!(!repo.exists(".git/attempts"));
        assert!(matches!(result, Err(GitError::Unsupported(_))));
    }
}

#[test]
fn an_unrelated_suffix_match_cannot_hide_the_exact_branch() {
    let repo = TestRepo::new();
    let (_keep, remote) = with_remote(&repo);
    let other = "refs/heads/team/refs/heads/main";
    repo.git(&["push", "origin", &format!("HEAD:{other}")]);
    let before = git_in(&remote, &["rev-parse", other]);
    repo.write("README.md", "publish\n");
    let tip = repo.commit_all("ready");
    let result = operations::push(&repo.registry, &repo.path(), true, &repo.ws).unwrap();
    assert!(result.pushed);
    assert_eq!(git_in(&remote, &["rev-parse", other]), before);
    assert_eq!(
        git_in(&remote, &["rev-parse", "refs/heads/main"]).trim(),
        tip
    );
}

#[test]
fn a_single_branch_push_cannot_recursively_publish_submodules() {
    let repo = TestRepo::new();
    let (_keep, remote) = with_remote(&repo);
    install_hook(
        &repo.root.join(".git"),
        "pre-push",
        "echo run >> .git/attempts",
    );
    let push = || operations::push(&repo.registry, &repo.path(), true, &repo.ws);
    for (key, value) in [
        ("submodule.recurse", "true"),
        ("push.recurseSubmodules", "on-demand"),
        ("push.recurseSubmodules", "only"),
    ] {
        repo.git(&["config", key, value]);
        assert!(matches!(push(), Err(GitError::Unsupported(_))));
        assert!(!repo.exists(".git/attempts"));
        assert!(git_in(&remote, &["for-each-ref", "refs/heads"]).is_empty());
        repo.git(&["config", "--unset", key]);
    }
    repo.git(&["config", "submodule.recurse", "true"]);
    repo.git(&["config", "push.recurseSubmodules", "check"]);
    assert!(push().unwrap().pushed);
}

#[test]
fn a_current_branch_with_failed_tracking_does_not_claim_a_transfer() {
    let repo = TestRepo::new();
    let (_keep, remote) = with_remote(&repo);
    repo.git(&["push", "origin", "main"]);
    let published = git_in(&remote, &["rev-parse", "refs/heads/main"]);
    install_hook(
        &repo.root.join(".git"),
        "pre-push",
        "echo run >> .git/attempts\necho busy > .git/config.lock",
    );
    let result = operations::push(&repo.registry, &repo.path(), true, &repo.ws);
    assert!(matches!(
        result,
        Err(GitError::CommandFailed {
            context: "Remote branch already up to date",
            ..
        })
    ));
    assert_eq!(repo.read(".git/attempts").lines().count(), 1);
    assert_eq!(
        git_in(&remote, &["rev-parse", "refs/heads/main"]),
        published
    );
}

#[test]
fn a_failed_tracking_write_does_not_repeat_the_transfer() {
    let repo = TestRepo::new();
    let (_keep, remote) = with_remote(&repo);
    let planned = repo.git(&["rev-parse", "HEAD"]);
    install_hook(
        &repo.root.join(".git"),
        "pre-push",
        "echo run >> .git/attempts\necho busy > .git/config.lock",
    );
    let result = operations::push(&repo.registry, &repo.path(), true, &repo.ws);
    assert!(matches!(
        result,
        Err(GitError::CommandFailed {
            context: "Branch published",
            ..
        })
    ));
    assert_eq!(repo.read(".git/attempts").lines().count(), 1);
    assert_eq!(repo.read(".git/config.lock").trim(), "busy");
    assert_eq!(git_in(&remote, &["rev-parse", "main"]), planned);
    assert_eq!(
        repo.git(&["for-each-ref", "--format=%(upstream)", "refs/heads/main"])
            .trim(),
        ""
    );
}
