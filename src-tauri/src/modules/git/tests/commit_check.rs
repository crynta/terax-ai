use std::io::Write;
use std::path::Path;

use super::{operations, GitError, TestRepo};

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
