use super::*;
use crate::modules::git::testutil::{git_in, scratch, TestRepo};
use crate::modules::git::utils::display_path;

#[test]
fn an_unstaged_edit_after_a_staged_rename_uses_the_new_index_path() {
    let repo = TestRepo::new();
    let name = "renamed file.md";
    repo.git(&["mv", "README.md", name]);
    repo.write(name, "working edit\n");
    let read = |scope| {
        diff_file(
            &repo.registry,
            &repo.path(),
            &scope,
            name,
            Some("README.md"),
            true,
            &repo.ws,
        )
        .unwrap()
    };
    let staged = read(GitDiffScope::Staged);
    assert_eq!(staged.status, FileStatus::Renamed);
    assert_eq!(staged.old_path.as_deref(), Some("README.md"));
    let unstaged = read(GitDiffScope::Unstaged);
    let list = diff_summary(
        &repo.registry,
        &repo.path(),
        &GitDiffScope::Unstaged,
        &repo.ws,
    )
    .unwrap();
    assert_eq!(list.files.len(), 1);
    assert_eq!(unstaged.status, FileStatus::Modified);
    assert_eq!(unstaged.old_path, None);
    assert_eq!(unstaged.added, list.files[0].added);
    assert_eq!(unstaged.removed, list.files[0].removed);
    assert_eq!(unstaged.hunks.len(), 1);
    let contents = unstaged.contents.unwrap();
    assert_eq!(contents.original, repo.staged(name));
    assert_eq!(contents.modified, "working edit\n");
}

#[test]
fn shallow_history_cannot_turn_a_change_into_a_root_commit() {
    let repo = TestRepo::new();
    repo.write("other", "unchanged\n");
    repo.commit_all("parent");
    repo.write("README.md", "new\n");
    let sha = repo.commit_all("one change");
    let (_dir, base) = scratch();
    let clone = base.join("shallow");
    let path = display_path(&clone);
    git_in(
        &base,
        &[
            "clone",
            "-q",
            "--no-local",
            "--depth=1",
            &repo.path(),
            &path,
        ],
    );
    repo.registry.authorize(&clone).unwrap();
    assert_eq!(
        git_in(&clone, &["rev-parse", "--is-shallow-repository"]).trim(),
        "true"
    );
    let scope = GitDiffScope::Commit { sha };
    assert!(diff_summary(&repo.registry, &path, &scope, &repo.ws).is_err());
    assert!(diff_file(
        &repo.registry,
        &path,
        &scope,
        "README.md",
        None,
        true,
        &repo.ws
    )
    .is_err());
}

#[test]
fn an_untracked_writer_cannot_change_the_text_after_its_count_was_read() {
    let repo = TestRepo::new();
    let path = "new file";
    repo.write(path, "first\n");
    let root = open_worktree(&repo.registry, &repo.path(), &repo.ws).unwrap();
    let scope = resolve_scope(&root, &GitDiffScope::Unstaged).unwrap();
    let facts = file_facts(&root, &scope, path, None).unwrap().unwrap();
    assert_eq!(facts.summary.added, 1);
    repo.write(path, "second\nthird\n");
    let (patch, cut) = fetch_parsed(&root, &scope, &facts, None).unwrap();
    assert!(!cut);
    assert_eq!(patch.added(), facts.summary.added);
    assert_eq!(patch.hunks[0].lines[0].text, b"first");
    let next = diff_file(
        &repo.registry,
        &repo.path(),
        &GitDiffScope::Unstaged,
        path,
        None,
        true,
        &repo.ws,
    )
    .unwrap();
    assert_eq!(next.added, 2);
    assert_eq!(next.contents.unwrap().modified, "second\nthird\n");
}

#[test]
fn a_failed_untracked_listing_is_not_an_empty_directory() {
    let repo = TestRepo::new();
    let root = open_worktree(&repo.registry, &repo.path(), &repo.ws).unwrap();
    repo.write(".git/index", "incomplete index");
    assert!(list_untracked(&root).is_err());
}

#[test]
fn a_tracked_writer_cannot_leave_an_old_count_on_new_hunks() {
    let repo = TestRepo::new();
    let path = "README.md";
    repo.write(path, "first\n");
    let root = open_worktree(&repo.registry, &repo.path(), &repo.ws).unwrap();
    let scope = resolve_scope(&root, &GitDiffScope::Unstaged).unwrap();
    let facts = file_facts(&root, &scope, path, None).unwrap().unwrap();
    assert_eq!(facts.summary.added, 1);
    repo.write(path, "second\nthird\n");
    assert!(fetch_parsed(&root, &scope, &facts, None).is_err());
}

#[test]
fn a_missing_index_entry_is_not_an_empty_blob() {
    let repo = TestRepo::new();
    let root = open_worktree(&repo.registry, &repo.path(), &repo.ws).unwrap();
    repo.write("empty", "");
    repo.git(&["add", "empty"]);
    assert!(matches!(read_rev_side(&root, ":empty"), Ok(SideContent::Text(s)) if s.is_empty()));
    repo.git(&["rm", "--cached", "empty"]);
    assert!(read_rev_side(&root, ":empty").is_err());
}

#[test]
fn text_from_a_later_write_is_not_attached_to_the_previous_patch() {
    let repo = TestRepo::new();
    let root = open_worktree(&repo.registry, &repo.path(), &repo.ws).unwrap();
    let path = "README.md";
    let scope = resolve_scope(&root, &GitDiffScope::Unstaged).unwrap();
    repo.write(path, "first\n");
    let facts = file_facts(&root, &scope, path, None).unwrap().unwrap();
    let (patch, cut) = fetch_parsed(&root, &scope, &facts, None).unwrap();
    assert!(!cut);
    repo.write(path, "later\n");
    let next = file_facts(&root, &scope, path, None).unwrap().unwrap();
    assert_eq!(next.summary.added, patch.added());
    assert_eq!(next.summary.removed, patch.removed());
    assert!(load_contents(&root, &scope, &facts.summary, None, &patch).is_err());
}

#[test]
fn a_deleted_base_is_not_a_clean_comparison() {
    let repo = TestRepo::new();
    repo.git(&["branch", "review-base"]);
    let scope = GitDiffScope::Range {
        base: "review-base".into(),
        head: "HEAD".into(),
    };
    let read = || diff_summary(&repo.registry, &repo.path(), &scope, &repo.ws);
    assert!(read().unwrap().files.is_empty());
    repo.git(&["branch", "-d", "review-base"]);
    assert!(read().is_err());
    assert!(diff_file(
        &repo.registry,
        &repo.path(),
        &scope,
        "README.md",
        None,
        true,
        &repo.ws
    )
    .is_err());
}
