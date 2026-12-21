use super::*;

#[test]
fn stage_keeps_changes_to_glob_matching_siblings_unstaged() {
    let repo = crate::modules::git::testutil::TestRepo::new();
    repo.write("report[1].txt", "base");
    repo.write("report1.txt", "base");
    repo.commit_all("reports");
    repo.write("report[1].txt", "selected");
    repo.write("report1.txt", "other");

    stage(
        &repo.registry,
        &repo.path(),
        &["report[1].txt".into()],
        &repo.ws,
    )
    .unwrap();

    assert_eq!(repo.staged("report[1].txt"), "selected");
    assert_eq!(repo.staged("report1.txt"), "base");
    assert_eq!(repo.read("report1.txt"), "other");
}

#[cfg(unix)]
#[test]
fn unstage_validates_the_parent_but_leaves_the_recreated_link_alone() {
    use crate::modules::git::testutil::{scratch, TestRepo};
    use std::os::unix::fs::symlink;

    let repo = TestRepo::new();
    let (_keep, outside) = scratch();
    let target = outside.join("target");
    std::fs::write(&target, "untouched").unwrap();
    repo.git(&["mv", "README.md", "renamed"]);
    symlink(&target, repo.root.join("README.md")).unwrap();
    symlink(&outside, repo.root.join("external")).unwrap();

    let reset = |paths: &[String]| unstage(&repo.registry, &repo.path(), paths, &repo.ws);
    let before = repo.git(&["ls-files", "-s", "-z"]);
    assert!(reset(&["renamed".into(), "external/target".into()]).is_err());
    assert_eq!(repo.git(&["ls-files", "-s", "-z"]), before);

    reset(&["renamed".into(), "README.md".into()]).unwrap();
    assert!(repo.git(&["diff", "--cached", "--name-only"]).is_empty());
    assert_eq!(
        std::fs::read_link(repo.root.join("README.md")).unwrap(),
        target
    );
    assert_eq!(std::fs::read_to_string(target).unwrap(), "untouched");
    assert_eq!(repo.read("renamed"), "# demo\n");
}

#[cfg(unix)]
#[test]
fn stage_records_the_link_instead_of_its_modified_target() {
    let repo = crate::modules::git::testutil::TestRepo::new();
    repo.write("README.md", "modified");
    std::os::unix::fs::symlink("README.md", repo.root.join("link")).unwrap();
    stage(&repo.registry, &repo.path(), &["link".into()], &repo.ws).unwrap();
    assert_eq!(repo.staged("link"), "README.md");
    assert_eq!(repo.staged("README.md"), "# demo\n");
}

#[test]
fn staging_a_tracked_deletion_leaves_the_replacement_directory_untracked() {
    let repo = crate::modules::git::testutil::TestRepo::new();
    repo.write("entry", "tracked");
    repo.commit_all("file");
    std::fs::remove_file(repo.root.join("entry")).unwrap();
    repo.write("entry/child", "working");
    repo.write("other", "selected");
    stage(
        &repo.registry,
        &repo.path(),
        &["entry".into(), "other".into()],
        &repo.ws,
    )
    .unwrap();
    assert_eq!(
        repo.git(&["diff", "--cached", "--name-status"]),
        "D\tentry\nA\tother\n"
    );
    assert_eq!(repo.read("entry/child"), "working");
    assert_eq!(repo.git(&["ls-files", "--others"]), "entry/child\n");
}

#[test]
fn staged_deletions_do_not_block_adding_the_replacement_path() {
    for (old, new) in [("entry", "entry/child"), ("entry/child", "entry")] {
        let repo = crate::modules::git::testutil::TestRepo::new();
        repo.write(old, "old");
        repo.commit_all("before");
        repo.git(&["rm", "--", old]);
        repo.write(new, "replacement");
        stage(&repo.registry, &repo.path(), &[new.into()], &repo.ws).unwrap();
        assert_eq!(repo.git(&["ls-files", "--", "entry"]), format!("{new}\n"));
        assert_eq!(repo.staged(new), "replacement");
    }
}

#[test]
fn a_replacement_does_not_consume_unselected_index_entries_with_flags() {
    for flag in ["--assume-unchanged", "--skip-worktree", "--intent-to-add"] {
        let repo = crate::modules::git::testutil::TestRepo::new();
        repo.write("entry/child", "working");
        if flag == "--intent-to-add" {
            repo.git(&["add", "-N", "entry/child"]);
        } else {
            repo.commit_all("child");
            repo.git(&["update-index", flag, "entry/child"]);
        }
        let before = repo.git(&["ls-files", "-v", "-s", "-z"]);
        std::fs::remove_file(repo.root.join("entry/child")).unwrap();
        std::fs::remove_dir(repo.root.join("entry")).unwrap();
        repo.write("entry", "replacement");
        assert!(stage(&repo.registry, &repo.path(), &["entry".into()], &repo.ws).is_err());
        assert_eq!(repo.git(&["ls-files", "-v", "-s", "-z"]), before);
        assert_eq!(repo.read("entry"), "replacement");
    }
}

#[test]
fn stage_cannot_lose_a_staged_child_when_its_parent_changes_case() {
    let repo = crate::modules::git::testutil::TestRepo::new();
    repo.git(&["config", "core.ignorecase", "true"]);
    repo.write("folder/child/grand", "base");
    repo.commit_all("child");
    repo.write("folder/child/grand", "staged only");
    repo.git(&["add", "folder/child/grand"]);
    let index = || std::fs::read(repo.root.join(".git/index")).unwrap();
    let before = index();
    std::fs::remove_file(repo.root.join("folder/child/grand")).unwrap();
    std::fs::remove_dir(repo.root.join("folder/child")).unwrap();
    std::fs::remove_dir(repo.root.join("folder")).unwrap();
    repo.write("Folder/child", "replacement");

    assert!(stage(
        &repo.registry,
        &repo.path(),
        &["Folder/child".into()],
        &repo.ws
    )
    .is_err());
    assert_eq!(index(), before);
    assert_eq!(repo.staged("folder/child/grand"), "staged only");
    assert_eq!(repo.read("Folder/child"), "replacement");
}

#[cfg(target_os = "linux")]
#[test]
fn stage_keeps_distinct_case_sensitive_directories_separate() {
    let repo = crate::modules::git::testutil::TestRepo::new();
    repo.git(&["config", "core.ignorecase", "false"]);
    repo.write("folder/child/grand", "sibling");
    repo.git(&["add", "folder/child/grand"]);
    repo.write("Folder/child", "selected");
    stage(
        &repo.registry,
        &repo.path(),
        &["Folder/child".into()],
        &repo.ws,
    )
    .unwrap();
    assert_eq!(repo.staged("folder/child/grand"), "sibling");
    assert_eq!(repo.staged("Folder/child"), "selected");
}

#[test]
fn a_tracked_deletion_must_not_silently_exclude_an_explicit_child() {
    let repo = crate::modules::git::testutil::TestRepo::new();
    repo.write("entry", "tracked");
    repo.commit_all("file");
    std::fs::remove_file(repo.root.join("entry")).unwrap();
    repo.write("entry/child", "selected");
    repo.write("entry/other", "unselected");
    stage(
        &repo.registry,
        &repo.path(),
        &["entry".into(), "entry/child".into()],
        &repo.ws,
    )
    .unwrap();
    assert_eq!(repo.staged("entry/child"), "selected");
    assert_eq!(repo.git(&["ls-files", "--others"]), "entry/other\n");
}

#[test]
fn large_staged_siblings_do_not_block_a_single_index_action() {
    use crate::modules::git::testutil::{git_command, TestRepo};
    use crate::modules::git::types::MAX_OUTPUT_BYTES;
    use std::io::Write;
    use std::process::Stdio;

    let repo = TestRepo::new();
    let blob = repo.git(&["rev-parse", "HEAD:README.md"]);
    let prefix = "x".repeat(180);
    let mut update = git_command(&repo.root, &["update-index", "-z", "--index-info"])
        .stdin(Stdio::piped())
        .spawn()
        .unwrap();
    {
        let mut input = std::io::BufWriter::new(update.stdin.take().unwrap());
        for i in 0..=MAX_OUTPUT_BYTES / prefix.len() {
            write!(
                input,
                "100644 {}\tbulk[1]/siblings/{prefix}{i}\0",
                blob.trim()
            )
            .unwrap();
        }
        input.flush().unwrap();
    }
    assert!(update.wait().unwrap().success());
    let target = "bulk[1]/selected";
    repo.write(target, "only this file");
    let before = repo.git(&["ls-files", "-s", "-z"]);
    assert!(before.len() > MAX_OUTPUT_BYTES);
    stage(&repo.registry, &repo.path(), &[target.into()], &repo.ws).unwrap();
    assert_eq!(repo.staged(target), "only this file");
    unstage(&repo.registry, &repo.path(), &[target.into()], &repo.ws).unwrap();
    assert_eq!(repo.git(&["ls-files", "-s", "-z"]), before);
    assert_eq!(repo.read(target), "only this file");

    repo.git(&["config", "core.ignorecase", "false"]);
    let siblings = || {
        repo.git(&[
            "--literal-pathspecs",
            "ls-files",
            "-s",
            "-z",
            "--",
            "bulk[1]",
        ])
    };
    let prior = siblings();
    let distinct = "Bulk[1]/siblings";
    repo.write(distinct, "different directory");
    stage(&repo.registry, &repo.path(), &[distinct.into()], &repo.ws).unwrap();
    assert_eq!(repo.staged(distinct), "different directory");
    assert_eq!(siblings(), prior);
}

#[test]
fn staging_a_renamed_file_cannot_add_a_replacement_directory() {
    let repo = crate::modules::git::testutil::TestRepo::new();
    repo.git(&["mv", "README.md", "renamed"]);
    std::fs::remove_file(repo.root.join("renamed")).unwrap();
    repo.write("renamed/other", "unselected");
    let before = repo.git(&["ls-files", "-s", "-z"]);
    assert!(stage(&repo.registry, &repo.path(), &["renamed".into()], &repo.ws).is_err());
    assert_eq!(repo.git(&["ls-files", "-s", "-z"]), before);
    assert_eq!(repo.read("renamed/other"), "unselected");
}

#[test]
fn staging_cannot_replace_a_separately_staged_ancestor_or_descendant() {
    let repo = crate::modules::git::testutil::TestRepo::new();
    let add = |path: &str| stage(&repo.registry, &repo.path(), &[path.into()], &repo.ws);
    repo.write("entry", "staged parent");
    repo.git(&["add", "entry"]);
    std::fs::remove_file(repo.root.join("entry")).unwrap();
    repo.write("entry/file", "staged child");
    assert!(add("entry/file").is_err());
    assert_eq!(repo.staged("entry"), "staged parent");
    repo.git(&["add", "entry/file"]);
    std::fs::remove_file(repo.root.join("entry/file")).unwrap();
    std::fs::remove_dir(repo.root.join("entry")).unwrap();
    repo.write("entry", "working");
    assert!(add("entry").is_err());
    assert_eq!(repo.staged("entry/file"), "staged child");
    assert_eq!(repo.read("entry"), "working");
}

#[test]
fn staging_explicit_directories_and_tracked_submodules_still_works() {
    use crate::modules::git::testutil::{git_in, TestRepo};
    let repo = TestRepo::new();
    repo.write("folder/child", "content");
    stage(&repo.registry, &repo.path(), &["folder/".into()], &repo.ws).unwrap();
    assert_eq!(repo.staged("folder/child"), "content");

    let sub = TestRepo::new();
    repo.git(&[
        "-c",
        "protocol.file.allow=always",
        "submodule",
        "add",
        "-q",
        &sub.path(),
        "vendor",
    ]);
    repo.commit_all("track vendor");
    let root = repo.root.join("vendor");
    git_in(
        &root,
        &[
            "-c",
            "user.name=Test",
            "-c",
            "user.email=t@example.invalid",
            "commit",
            "-q",
            "--allow-empty",
            "-m",
            "update",
        ],
    );
    stage(&repo.registry, &repo.path(), &["vendor".into()], &repo.ws).unwrap();
    assert_eq!(
        repo.git(&["rev-parse", ":vendor"]),
        git_in(&root, &["rev-parse", "HEAD"])
    );
}

#[test]
fn unstage_requires_all_staged_paths_at_a_file_directory_conflict() {
    let repo = crate::modules::git::testutil::TestRepo::new();
    repo.git(&["mv", "README.md", "renamed"]);
    repo.write("README.md/other", "separate");
    repo.git(&["add", "--", "README.md/other"]);
    let reset = |paths: &[String]| unstage(&repo.registry, &repo.path(), paths, &repo.ws);
    let before = repo.git(&["ls-files", "-s", "-z"]);
    assert!(reset(&["renamed".into(), "README.md".into()]).is_err());
    assert_eq!(repo.git(&["ls-files", "-s", "-z"]), before);

    reset(&[
        "renamed".into(),
        "README.md".into(),
        "README.md/other".into(),
    ])
    .unwrap();
    assert!(repo.git(&["diff", "--cached", "--name-only"]).is_empty());
    assert_eq!(repo.read("README.md/other"), "separate");
}

#[test]
fn unstage_of_a_stale_name_cannot_remove_a_staged_child() {
    use crate::modules::git::testutil::TestRepo;
    for repo in [TestRepo::new(), TestRepo::unborn()] {
        repo.write("old/other", "separate");
        repo.git(&["add", "--", "old/other"]);
        let before = repo.git(&["ls-files", "-s", "-z"]);
        assert!(unstage(&repo.registry, &repo.path(), &["old".into()], &repo.ws).is_err());
        assert_eq!(repo.git(&["ls-files", "-s", "-z"]), before);
    }
}

#[test]
fn unstage_of_a_deleted_child_cannot_remove_a_staged_parent() {
    let repo = crate::modules::git::testutil::TestRepo::new();
    repo.write("old/other", "child");
    repo.commit_all("directory");
    repo.git(&["rm", "old/other"]);
    repo.write("old", "file");
    repo.git(&["add", "old"]);
    let before = repo.git(&["ls-files", "-s", "-z"]);
    assert!(unstage(
        &repo.registry,
        &repo.path(),
        &["old/other".into()],
        &repo.ws
    )
    .is_err());
    assert_eq!(repo.git(&["ls-files", "-s", "-z"]), before);
}

#[test]
fn unstage_rename_keeps_other_index_entries() {
    let repo = crate::modules::git::testutil::TestRepo::new();
    repo.git(&["mv", "README.md", "new[1].md"]);
    repo.write("new1.md", "other");
    repo.git(&["add", "new1.md"]);
    #[cfg(unix)]
    std::os::unix::fs::symlink("new1.md", repo.root.join("README.md")).unwrap();
    unstage(
        &repo.registry,
        &repo.path(),
        &["new[1].md".into(), "README.md".into()],
        &repo.ws,
    )
    .unwrap();
    assert_eq!(
        repo.git(&["diff", "--cached", "--name-only"]).trim(),
        "new1.md"
    );
}

#[test]
fn unstage_handles_inherited_literal_pathspecs() {
    let repo = crate::modules::git::testutil::TestRepo::new();
    repo.write("new[1].md", "target");
    repo.write("new1.md", "other");
    for command in [&["reset", "HEAD"][..], &["rm", "--cached", "-r"]] {
        repo.git(&["add", "--", "."]);
        let output = crate::modules::git::testutil::git_command(&repo.root, &[])
            .env("GIT_LITERAL_PATHSPECS", "1")
            .args(index_args(command, &["new[1].md".into()]))
            .output()
            .unwrap();
        assert!(
            output.status.success(),
            "{}",
            String::from_utf8_lossy(&output.stderr)
        );
        assert_eq!(
            repo.git(&["diff", "--cached", "--name-only"]).trim(),
            "new1.md"
        );
    }
}
