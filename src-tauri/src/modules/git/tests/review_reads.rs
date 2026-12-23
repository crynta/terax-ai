use super::*;
use crate::modules::git::testutil::{git_in, scratch, TestRepo};
use crate::modules::git::utils::display_path;

fn change_timestamp(repo: &TestRepo, path: &str) {
    std::fs::File::options()
        .write(true)
        .open(repo.root.join(path))
        .unwrap()
        .set_modified(SystemTime::UNIX_EPOCH + std::time::Duration::from_secs(946_684_800))
        .unwrap();
}

#[test]
fn a_timestamp_change_neither_invalidates_review_nor_rewrites_the_index() {
    let repo = TestRepo::new();
    repo.write("other", "before\n");
    repo.commit_all("two tracked files");
    let path = "README.md";
    let index = repo.root.join(".git/index");
    let bytes = std::fs::read(&index).unwrap();
    let stamp = file_stamp(&index).unwrap();
    change_timestamp(&repo, path);
    for scope in [GitDiffScope::Unstaged, GitDiffScope::Uncommitted] {
        repo.write("other", "changed\n");
        let summary = diff_summary(&repo.registry, &repo.path(), &scope, &repo.ws).unwrap();
        assert!(!summary.truncated);
        assert_eq!(summary.files.len(), 1);
        assert_eq!(summary.files[0].path, "other");
        assert_eq!(summary.files[0].added, 1);
        let clean = diff_file(
            &repo.registry,
            &repo.path(),
            &scope,
            path,
            None,
            true,
            &repo.ws,
        )
        .unwrap();
        assert!(clean.unchanged && !clean.truncated);
        repo.write("other", "before\n");
        let clean = diff_summary(&repo.registry, &repo.path(), &scope, &repo.ws).unwrap();
        assert!(!clean.truncated && clean.files.is_empty());
        assert!(file_stamp(&index).unwrap() == stamp);
        assert_eq!(std::fs::read(&index).unwrap(), bytes);
    }
}

#[test]
fn touched_binaries_are_clean_while_same_size_binary_edits_survive() {
    let repo = TestRepo::new();
    repo.write(".gitattributes", "*.raw -diff\n");
    let unchanged = "same name.raw";
    let changed = "folder/with spaces \u{e9}.bin";
    repo.write(unchanged, "plain bytes");
    repo.write_bytes(changed, b"one\0");
    repo.commit_all("binary fixtures");
    let index = repo.root.join(".git/index");
    let bytes = std::fs::read(&index).unwrap();
    let stamp = file_stamp(&index).unwrap();
    change_timestamp(&repo, unchanged);
    repo.write_bytes(changed, b"two\0");
    change_timestamp(&repo, changed);
    for scope in [GitDiffScope::Unstaged, GitDiffScope::Uncommitted] {
        let summary = diff_summary(&repo.registry, &repo.path(), &scope, &repo.ws).unwrap();
        assert!(!summary.truncated);
        assert_eq!(summary.files.len(), 1);
        assert!(summary.files[0].binary);
        assert_eq!(summary.files[0].path, changed);
        let file = |path| crate::modules::git::review_tests::file_diff(&repo, &scope, path);
        assert!(file(unchanged).unchanged);
        assert!(file(changed).binary);
    }
    assert!(file_stamp(&index).unwrap() == stamp);
    assert_eq!(std::fs::read(&index).unwrap(), bytes);
    repo.git(&["config", "core.filemode", "true"]);
    repo.git(&["update-index", "--chmod=+x", unchanged]);
    let mode =
        crate::modules::git::review_tests::file_diff(&repo, &GitDiffScope::Unstaged, unchanged);
    assert!(!mode.unchanged);
}

#[test]
fn binary_verification_handles_more_paths_than_a_windows_command_line() {
    let repo = TestRepo::new();
    let paths: Vec<_> = (0..320)
        .map(|n| format!("assets/{} {n:03}.png", "p".repeat(96)))
        .collect();
    for path in &paths {
        repo.write_bytes(path, b"one\0");
    }
    repo.commit_all("binary assets");
    let index = repo.root.join(".git/index");
    let before = std::fs::read(&index).unwrap();
    let changed = paths.last().unwrap();
    repo.write_bytes(changed, b"two\0");
    for path in &paths {
        change_timestamp(&repo, path);
    }
    let summary = diff_summary(
        &repo.registry,
        &repo.path(),
        &GitDiffScope::Unstaged,
        &repo.ws,
    )
    .unwrap();
    assert!(!summary.truncated);
    assert_eq!(summary.files.len(), 1);
    assert_eq!(&summary.files[0].path, changed);
    assert!(summary.files[0].binary);
    assert_eq!(std::fs::read(&index).unwrap(), before);
}

#[test]
fn a_conflict_with_our_exact_bytes_has_a_known_zero_count() {
    let repo = TestRepo::new();
    let path = "README.md";
    repo.write(path, "left\n");
    repo.commit_all("left");
    repo.write(path, "right\n");
    repo.commit_all("right");
    repo.git(&["read-tree", "-m", "HEAD~2", "HEAD", "HEAD~1"]);
    repo.write(path, "right\n");
    let file = crate::modules::git::review_tests::file_diff(&repo, &GitDiffScope::Unstaged, path);
    assert_eq!(file.status, FileStatus::Unmerged);
    assert!(!file.unchanged);
    assert_eq!((file.added, file.removed), (0, 0));
}

#[test]
fn a_refused_hunk_does_not_refresh_the_index() {
    use crate::modules::git::review_tests::{apply, file_diff, hunks};
    let repo = TestRepo::new();
    let path = "README.md";
    repo.write(path, "edited\n");
    let scope = GitDiffScope::Unstaged;
    let selection = hunks(std::slice::from_ref(
        &file_diff(&repo, &scope, path).hunks[0].id,
    ));
    let index = repo.root.join(".git/index");
    let bytes = std::fs::read(&index).unwrap();
    let stamp = file_stamp(&index).unwrap();
    repo.write(path, "# demo\n");
    change_timestamp(&repo, path);
    let outcome = apply(&repo, scope, path, ApplyMode::Stage, selection);
    assert!(!outcome.applied);
    assert_eq!(outcome.refusal.unwrap().code, RefusalCode::Unchanged);
    assert!(file_stamp(&index).unwrap() == stamp);
    assert_eq!(std::fs::read(&index).unwrap(), bytes);
}

#[test]
fn a_moving_head_invalidates_a_live_comparison_even_if_the_index_stays_put() {
    let repo = TestRepo::new();
    let previous = repo.git(&["rev-parse", "HEAD"]);
    repo.git(&["commit", "--allow-empty", "-qm", "new head"]);
    let root = open_worktree(&repo.registry, &repo.path(), &repo.ws).unwrap();
    let scope = resolve_scope(&root, &GitDiffScope::Uncommitted).unwrap();
    let read = ReviewRead::start(&root, &scope, None).unwrap();
    let unstaged = resolve_scope(&root, &GitDiffScope::Unstaged).unwrap();
    let working = ReviewRead::start(&root, &unstaged, None).unwrap();
    let staged = resolve_scope(&root, &GitDiffScope::Staged).unwrap();
    let file = ReviewRead::start(&root, &staged, Some("README.md")).unwrap();
    repo.git(&["update-ref", "HEAD", previous.trim()]);
    assert!(read.finish(()).is_err());
    assert!(working.finish(()).is_err());
    assert!(file.finish(()).is_err());
}

#[test]
fn recreating_the_source_of_a_rename_invalidates_a_live_file_read() {
    let repo = TestRepo::new();
    repo.git(&["mv", "README.md", "after"]);
    let root = open_worktree(&repo.registry, &repo.path(), &repo.ws).unwrap();
    let scope = resolve_scope(&root, &GitDiffScope::Uncommitted).unwrap();
    let read = ReviewRead::start(&root, &scope, ["after", "README.md"]).unwrap();
    repo.write("README.md", "replacement");
    assert!(read.finish(()).is_err());
}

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
fn staging_after_a_rename_leaves_a_reused_source_untracked() {
    use crate::modules::git::review_tests::hunks;
    for whole in [false, true] {
        let repo = TestRepo::new();
        let old = "README.md";
        let new = "renamed file.md";
        repo.git(&["mv", old, new]);
        repo.write(new, "working edit\n");
        let scope = GitDiffScope::Unstaged;
        let diff = diff_file(
            &repo.registry,
            &repo.path(),
            &scope,
            new,
            Some(old),
            true,
            &repo.ws,
        )
        .unwrap();
        assert_eq!(diff.old_path, None);
        assert_eq!(diff.hunks.len(), 1);
        repo.write(old, "unrelated replacement\n");
        let request = ApplyHunksRequest {
            scope,
            path: new.into(),
            old_path: Some(old.into()),
            mode: ApplyMode::Stage,
            selection: if whole {
                ApplySelection::File
            } else {
                hunks(std::slice::from_ref(&diff.hunks[0].id))
            },
        };
        let result = apply_hunks(&repo.registry, &repo.path(), &request, &repo.ws).unwrap();
        assert!(result.applied);
        assert_eq!(repo.staged(new), "working edit\n");
        assert_eq!(repo.read(old), "unrelated replacement\n");
        assert!(repo.git(&["ls-files", "--stage", "--", old]).is_empty());
    }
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
fn writing_an_untracked_file_after_counting_it_invalidates_the_summary() {
    let repo = TestRepo::new();
    repo.write("src/nested/file", "first\n");
    let root = open_worktree(&repo.registry, &repo.path(), &repo.ws).unwrap();
    let scope = resolve_scope(&root, &GitDiffScope::Unstaged).unwrap();
    let mut read = ReviewRead::start(&root, &scope, None).unwrap();
    let (paths, cut) = list_untracked(&root).unwrap();
    assert!(!cut);
    let files = summarize_untracked(&mut read, &paths);
    assert_eq!(files[0].added, 1);
    repo.write("src/nested/file", "first\nsecond\n");
    assert!(read.finish(files).is_err());
}

#[test]
fn an_untracked_writer_cannot_change_the_text_after_its_count_was_read() {
    let repo = TestRepo::new();
    let path = "new file";
    repo.write(path, "first\n");
    let root = open_worktree(&repo.registry, &repo.path(), &repo.ws).unwrap();
    let scope = resolve_scope(&root, &GitDiffScope::Unstaged).unwrap();
    let facts = review_facts(&root, &scope, path, None).unwrap().unwrap();
    assert_eq!(facts.summary.added, 1);
    repo.write(path, "second\nthird\n");
    let (patch, cut) = review_patch(&root, &scope, &facts).unwrap();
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
    let facts = review_facts(&root, &scope, path, None).unwrap().unwrap();
    assert_eq!(facts.summary.added, 1);
    repo.write(path, "second\nthird\n");
    assert!(review_patch(&root, &scope, &facts).is_err());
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

    repo.write("missing", "never stored in the object database\n");
    let id = repo.git(&["hash-object", "missing"]);
    repo.git(&[
        "update-index",
        "--add",
        "--cacheinfo",
        "100644",
        id.trim(),
        "missing",
    ]);
    assert!(read_rev_side(&root, ":missing").is_err());
}

#[test]
fn text_from_a_later_write_is_not_attached_to_the_previous_patch() {
    let repo = TestRepo::new();
    let root = open_worktree(&repo.registry, &repo.path(), &repo.ws).unwrap();
    let path = "README.md";
    let scope = resolve_scope(&root, &GitDiffScope::Unstaged).unwrap();
    repo.write(path, "first\n");
    let read = ReviewRead::start(&root, &scope, Some(path)).unwrap();
    let facts = review_facts(&root, &scope, path, None).unwrap().unwrap();
    let (patch, cut) = review_patch(&root, &scope, &facts).unwrap();
    assert!(!cut);
    repo.write(path, "later\n");
    let next = review_facts(&root, &scope, path, None).unwrap().unwrap();
    assert_eq!(next.summary.added, patch.added());
    assert_eq!(next.summary.removed, patch.removed());
    let contents = load_contents(&root, &scope, &facts.summary, None, &patch).unwrap();
    assert!(contents.0.is_none());
    assert!(read.finish(contents).is_err());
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

#[test]
fn a_review_snapshot_cannot_flatten_unresolved_index_stages() {
    let repo = TestRepo::new();
    repo.write("README.md", "ours\n");
    repo.commit_all("ours");
    repo.write("README.md", "theirs\n");
    repo.commit_all("theirs");
    let tree = repo.git(&["rev-parse", "HEAD^{tree}"]).trim().to_owned();
    repo.git(&["read-tree", "-m", "HEAD~2", "HEAD", "HEAD~1"]);
    assert_eq!(repo.git(&["ls-files", "-u"]).lines().count(), 3);
    let index = repo.root.join(".git/index");
    let before = std::fs::read(&index).unwrap();
    let stamp = file_stamp(&index).unwrap();
    let read = |tree| {
        let scope = GitDiffScope::Checkpoint {
            from: CheckpointEndpoint::Ref {
                name: "HEAD".into(),
            },
            to: CheckpointEndpoint::Worktree { tree },
        };
        diff_summary(&repo.registry, &repo.path(), &scope, &repo.ws)
    };
    assert!(read(Some(tree)).unwrap().files.is_empty());
    let error = read(None).unwrap_err();
    assert!(error.to_string().contains("unresolved"));
    assert_eq!(before, std::fs::read(&index).unwrap());
    assert!(file_stamp(&index).unwrap() == stamp);
    assert!(!repo.exists(".git/index.lock"));
    assert!(!std::fs::read_dir(repo.root.join(".git"))
        .unwrap()
        .any(|entry| {
            entry
                .unwrap()
                .file_name()
                .to_string_lossy()
                .starts_with("terax-snapshot-")
        }));
}

#[test]
fn a_comparison_goes_on_and_names_what_a_snapshot_left_out() {
    let repo = TestRepo::new();
    let turn = |turn| {
        checkpoint::create(&repo.registry, &repo.path(), "notes", turn, &repo.ws)
            .unwrap()
            .info
            .ref_name
    };
    let at = |name: &str| CheckpointEndpoint::Ref { name: name.into() };
    let read = |from, to| {
        let scope = GitDiffScope::Checkpoint { from, to };
        let list = diff_summary(&repo.registry, &repo.path(), &scope, &repo.ws).unwrap();
        let paths: Vec<_> = list.files.into_iter().map(|file| file.path).collect();
        (paths, list.left_out)
    };
    let live = || CheckpointEndpoint::Worktree { tree: None };
    let lib = || vec!["lib".to_string()];

    repo.write("lib/a.txt", "one\n");
    let whole = turn(1);
    repo.git(&["init", "-q", "lib"]);
    repo.write("README.md", "edited\n");
    // The files are still there, so they must not show up as deleted.
    assert_eq!(read(at(&whole), live()), (vec!["README.md".into()], lib()));

    let first = turn(2);
    repo.write("lib/a.txt", "two\n");
    let second = turn(3);
    assert_eq!(read(at(&first), at(&second)), (Vec::new(), lib()));

    let nothing = Vec::<String>::new();
    assert_eq!(read(at("HEAD"), at(&whole)).1, nothing);

    // The same comparison, pinned to the tree of the first answer.
    let scope = |to| GitDiffScope::Checkpoint {
        from: at(&whole),
        to,
    };
    let list = diff_summary(&repo.registry, &repo.path(), &scope(live()), &repo.ws).unwrap();
    let DiffSide::Worktree { tree } = list.to else {
        panic!("{:?}", list.to)
    };
    let pinned = || CheckpointEndpoint::Worktree { tree: tree.clone() };
    assert_eq!(
        read(at(&whole), pinned()),
        (vec!["README.md".into()], lib())
    );
    let file = diff_file(
        &repo.registry,
        &repo.path(),
        &scope(pinned()),
        "lib/a.txt",
        None,
        true,
        &repo.ws,
    );
    assert!(file.is_err());
}

#[cfg(unix)]
#[test]
fn a_left_out_folder_with_a_line_break_in_its_name_is_not_deleted() {
    let repo = TestRepo::new();
    let odd = "odd\nname";
    repo.write(&format!("{odd}/a.txt"), "one\n");
    repo.write("plain/a.txt", "one\n");
    let turn = |turn| {
        let made =
            checkpoint::create(&repo.registry, &repo.path(), "notes", turn, &repo.ws).unwrap();
        CheckpointEndpoint::Ref {
            name: made.info.ref_name,
        }
    };
    let whole = turn(1);
    for name in [odd, "plain"] {
        repo.git(&["init", "-q", name]);
    }
    let scope = GitDiffScope::Checkpoint {
        from: whole,
        to: turn(2),
    };
    let list = diff_summary(&repo.registry, &repo.path(), &scope, &repo.ws).unwrap();
    assert!(list.files.is_empty());
    assert_eq!(list.left_out, [odd, "plain"]);
}

#[test]
fn an_ignored_file_left_on_disk_does_not_hide_its_deletion() {
    let repo = TestRepo::new();
    let path = "README.md";
    repo.write(".git/info/exclude", "README.md\n");
    repo.git(&["rm", "--cached", path]);
    let scope = GitDiffScope::Uncommitted;
    let list = diff_summary(&repo.registry, &repo.path(), &scope, &repo.ws).unwrap();
    assert_eq!(list.files.len(), 1);
    let file = crate::modules::git::review_tests::file_diff(&repo, &scope, path);
    assert_eq!(file.status, FileStatus::Deleted);
    assert_eq!(file.contents.unwrap().modified, "");
}

#[test]
fn a_reused_rename_source_opens_the_untracked_file() {
    let repo = TestRepo::new();
    let path = "README.md";
    repo.git(&["mv", path, "new.md"]);
    repo.write(path, "replacement\n");
    let scope = GitDiffScope::Uncommitted;
    let list = diff_summary(&repo.registry, &repo.path(), &scope, &repo.ws).unwrap();
    assert!(list
        .files
        .iter()
        .any(|f| f.status == FileStatus::Renamed && f.old_path.as_deref() == Some(path)));
    let file = crate::modules::git::review_tests::file_diff(&repo, &scope, path);
    assert_eq!(file.status, FileStatus::Untracked);
    assert_eq!(file.contents.unwrap().modified, "replacement\n");
}

#[cfg(unix)]
#[test]
fn a_multiline_symlink_target_has_the_same_count_in_the_summary_and_patch() {
    let repo = TestRepo::new();
    std::os::unix::fs::symlink("first\nsecond", repo.root.join("link")).unwrap();
    let scope = GitDiffScope::Unstaged;
    let list = diff_summary(&repo.registry, &repo.path(), &scope, &repo.ws).unwrap();
    let file = crate::modules::git::review_tests::file_diff(&repo, &scope, "link");
    assert_eq!(list.files.len(), 1);
    assert!(list.files[0].symlink && file.symlink);
    assert_eq!(file.hunks[0].added, 2);
    assert_eq!(file.added, file.hunks[0].added);
    assert_eq!(list.files[0].added, file.added);
}

#[cfg(unix)]
#[test]
fn reviewing_a_symlink_does_not_offer_its_target_as_an_apply_hunk() {
    let repo = TestRepo::new();
    std::os::unix::fs::symlink("README.md", repo.root.join("link")).unwrap();
    let root = open_worktree(&repo.registry, &repo.path(), &repo.ws).unwrap();
    let scope = resolve_scope(&root, &GitDiffScope::Unstaged).unwrap();
    let facts = review_facts(&root, &scope, "link", None).unwrap().unwrap();
    let (review, _) = review_patch(&root, &scope, &facts).unwrap();
    assert_eq!(review.hunks[0].lines[0].text, b"README.md");
    let facts = file_facts(&root, &scope, "link", None).unwrap().unwrap();
    assert!(facts.untracked_text.is_none());
    assert!(fetch_parsed(&root, &scope, &facts)
        .unwrap()
        .0
        .hunks
        .is_empty());
}

#[cfg(unix)]
#[test]
fn replacing_a_directory_with_a_file_keeps_its_child_deletion_readable() {
    let repo = TestRepo::new();
    let path = "folder/child";
    repo.write(path, "before\n");
    repo.commit_all("add child");
    std::fs::remove_file(repo.root.join(path)).unwrap();
    std::fs::remove_dir(repo.root.join("folder")).unwrap();
    repo.write("folder", "after\n");
    let file = crate::modules::git::review_tests::file_diff(&repo, &GitDiffScope::Unstaged, path);
    assert_eq!(file.status, FileStatus::Deleted);
    assert_eq!(file.contents.unwrap().original, "before\n");
}

#[test]
fn a_staged_deletion_and_its_replacement_need_separate_scopes() {
    let repo = TestRepo::new();
    let path = "README.md";
    repo.git(&["rm", "--cached", path]);
    repo.write(path, "replacement\n");
    let read = |scope| {
        diff_file(
            &repo.registry,
            &repo.path(),
            &scope,
            path,
            None,
            true,
            &repo.ws,
        )
    };
    let all = GitDiffScope::Uncommitted;
    assert!(diff_summary(&repo.registry, &repo.path(), &all, &repo.ws).is_err());
    assert!(read(all).is_err());
    let deletion = read(GitDiffScope::Staged).unwrap();
    assert_eq!(deletion.status, FileStatus::Deleted);
    assert_eq!(deletion.contents.unwrap().original, "# demo\n");
    let replacement = read(GitDiffScope::Unstaged).unwrap();
    assert_eq!(replacement.status, FileStatus::Untracked);
    assert_eq!(replacement.contents.unwrap().modified, "replacement\n");
    assert_eq!(repo.read(path), "replacement\n");
    assert!(repo.git(&["ls-files", "--", path]).is_empty());
}

#[test]
fn stable_ident_and_crlf_conversions_keep_the_git_patch_available() {
    let repo = TestRepo::new();
    let path = "README.md";
    repo.write(".gitattributes", "README.md ident text eol=crlf\n");
    repo.write(path, "$Id$\r\nold\r\n");
    repo.commit_all("attributes");
    let id = repo.git(&["rev-parse", ":README.md"]);
    let raw = format!("$Id: {} $\r\nnew\r\n", id.trim());
    repo.write(path, &raw);
    let file = diff_file(
        &repo.registry,
        &repo.path(),
        &GitDiffScope::Unstaged,
        path,
        None,
        true,
        &repo.ws,
    )
    .unwrap();
    assert!(!file.unchanged && !file.truncated);
    assert_eq!((file.added, file.removed), (1, 1));
    assert_eq!(file.hunks[0].lines[0].text, b"$Id$");
    if let Some(contents) = file.contents {
        assert_eq!(contents.modified, raw);
    } else {
        assert!(file.contents_omitted.is_some());
    }
}

#[test]
fn binary_reads_and_large_file_probes_use_both_untracked_budgets() {
    let repo = TestRepo::new();
    let root = open_worktree(&repo.registry, &repo.path(), &repo.ws).unwrap();
    let scope = resolve_scope(&root, &GitDiffScope::Unstaged).unwrap();
    let mut read = ReviewRead::start(&root, &scope, None).unwrap();
    let limit = UNTRACKED_COUNT_FILE_MAX as usize;
    repo.write_bytes("full", &vec![0; limit]);
    repo.write_bytes("part", &vec![0; limit - diff::BINARY_SNIFF_BYTES]);
    repo.write_bytes("large", &vec![0; limit + 1]);
    repo.write("later", "later\n");
    let mut paths = vec!["full".to_string(); (UNTRACKED_COUNT_TOTAL_BYTES as usize / limit) - 1];
    paths.extend(["part", "large", "later"].map(str::to_string));
    let files = summarize_untracked(&mut read, &paths);
    assert!(files[..files.len() - 1].iter().all(|f| f.binary));
    assert!(files.last().unwrap().approximate);

    let paths = vec!["large".to_string(); UNTRACKED_COUNT_FILES + 1];
    let files = summarize_untracked(&mut read, &paths);
    assert!(files[..UNTRACKED_COUNT_FILES].iter().all(|f| f.binary));
    assert!(files[UNTRACKED_COUNT_FILES].approximate);
}

#[test]
fn staging_between_listings_invalidates_only_the_checkout_being_read() {
    let repo = TestRepo::new();
    let (_dir, base) = scratch();
    let linked = base.join("linked");
    let path = display_path(&linked);
    repo.git(&["worktree", "add", "-q", "--detach", &path, "HEAD"]);
    repo.registry.authorize(&linked).unwrap();
    std::fs::write(linked.join("new"), "first\n").unwrap();
    let main = open_worktree(&repo.registry, &repo.path(), &repo.ws).unwrap();
    let root = open_worktree(&repo.registry, &path, &repo.ws).unwrap();
    let scope = resolve_scope(&root, &GitDiffScope::Uncommitted).unwrap();
    let other = ReviewRead::start(&main, &scope, None).unwrap();
    let summary = ReviewRead::start(&root, &scope, None).unwrap();
    let file = ReviewRead::start(&root, &scope, Some("new")).unwrap();
    let (tracked, cut) = tracked_summary(&root, &scope, &[]).unwrap();
    assert!(!cut && tracked.is_empty());
    git_in(&linked, &["add", "new"]);
    let (untracked, cut) = list_untracked(&root).unwrap();
    assert!(!cut && untracked.is_empty());
    assert!(summary.finish(()).is_err());
    assert!(file.finish(()).is_err());
    other.finish(()).unwrap();
    let next = diff_summary(&repo.registry, &path, &GitDiffScope::Uncommitted, &repo.ws).unwrap();
    assert_eq!(next.files[0].status, FileStatus::Added);
}

#[test]
fn a_second_edit_invalidates_add_delete_and_rename_counts() {
    let repo = TestRepo::new();
    repo.write("gone", "gone\n");
    repo.commit_all("base");
    repo.git(&["mv", "README.md", "renamed"]);
    repo.write("added", "a\n");
    repo.git(&["add", "added"]);
    std::fs::remove_file(repo.root.join("gone")).unwrap();
    let root = open_worktree(&repo.registry, &repo.path(), &repo.ws).unwrap();
    let scope = resolve_scope(&root, &GitDiffScope::Uncommitted).unwrap();
    for (path, old, status, later) in [
        ("added", None, FileStatus::Added, "a\nextra\n"),
        ("gone", None, FileStatus::Deleted, "gone\n"),
        (
            "renamed",
            Some("README.md"),
            FileStatus::Renamed,
            "# demo\nx\n",
        ),
    ] {
        let facts = review_facts(&root, &scope, path, old).unwrap().unwrap();
        assert_eq!(facts.summary.status, status);
        let (_, cut) = review_patch(&root, &scope, &facts).unwrap();
        assert!(!cut);
        repo.write(path, later);
        assert!(review_patch(&root, &scope, &facts).is_err(), "{path}");
    }
}

#[test]
fn a_combined_conflict_patch_cannot_look_complete_without_its_lines() {
    let repo = TestRepo::new();
    let path = "README.md";
    repo.write(path, "left\n");
    repo.commit_all("left");
    repo.write(path, "right\n");
    repo.commit_all("right");
    repo.git(&["read-tree", "-m", "HEAD~2", "HEAD", "HEAD~1"]);
    repo.write(path, "changed\nagain\n");
    let scope = GitDiffScope::Unstaged;
    for include_contents in [false, true] {
        let file = diff_file(
            &repo.registry,
            &repo.path(),
            &scope,
            path,
            None,
            include_contents,
            &repo.ws,
        )
        .unwrap();
        assert_eq!(file.status, FileStatus::Unmerged);
        assert_eq!((file.added, file.removed), (2, 1));
        assert!(file.truncated && !file.unchanged);
        assert!(file.contents.is_none());
        assert_eq!(file.contents_omitted, Some(ContentsOmitted::Disabled));
    }
}

#[test]
fn a_staged_type_change_with_one_of_two_sections_is_partial() {
    let repo = TestRepo::new();
    let path = "README.md";
    repo.write("target", "destination");
    let id = repo.git(&["hash-object", "-w", "target"]);
    repo.git(&["update-index", "--cacheinfo", "120000", id.trim(), path]);
    let file = crate::modules::git::review_tests::file_diff(&repo, &GitDiffScope::Staged, path);
    assert_eq!(file.status, FileStatus::TypeChanged);
    assert!(file.truncated && !file.unchanged);
    assert_eq!((file.added, file.removed), (1, 1));
    assert_eq!(file.hunks[0].lines[0].text, b"destination");
    let text = file.contents.unwrap();
    assert_eq!(text.original, "# demo\n");
    assert_eq!(text.modified, "destination");
}
