use std::fs;
use std::path::Path;

use super::catalog::WorktreeAccess;
use super::*;
use crate::modules::git::testutil::{authorized, git_in, scratch, TestRepo};
use crate::modules::git::utils::display_path;

#[cfg(windows)]
pub(super) mod commands;
mod preflight;

fn inspect(root: &Path) -> Request {
    Request::start(&display_path(root), "test".into()).unwrap()
}

#[cfg(windows)]
#[test]
fn guest_inspection_passes_read_only_options_to_git_inside_the_distro() {
    let workspace = WorkspaceEnv::Wsl {
        distro: "fixture".into(),
    };
    let cmd = crate::modules::git::process::worktree_inspection_command(
        &workspace,
        "/home/dev/project é",
        vec!["status".into(), "--porcelain=v2".into()],
    )
    .unwrap();
    assert_eq!(cmd.get_program(), "wsl.exe");
    let args: Vec<_> = cmd.get_args().map(|s| s.to_str().unwrap()).collect();
    assert_eq!(
        args,
        [
            "-d",
            "fixture",
            "--cd",
            "/home/dev/project é",
            "--exec",
            "/usr/bin/env",
            "GIT_OPTIONAL_LOCKS=0",
            "GIT_TERMINAL_PROMPT=0",
            "GIT_NO_LAZY_FETCH=1",
            "GIT_ALLOW_PROTOCOL=",
            "GIT_NO_REPLACE_OBJECTS=1",
            "LC_ALL=C",
            "git",
            "-c",
            "protocol.allow=never",
            "-c",
            "maintenance.auto=false",
            "-c",
            "core.fsmonitor=",
            "status",
            "--porcelain=v2",
        ]
    );
}

fn separate_checkout(base: &Path) -> (String, String, String) {
    let main = display_path(&base.join("project é"));
    let linked = display_path(&base.join("nested/project é"));
    let admin = display_path(&base.join("admin.git"));
    git_in(
        base,
        &["init", "-b", "main", "--separate-git-dir", &admin, &main],
    );
    fs::write(Path::new(&main).join("file"), b"abc").unwrap();
    git_in(Path::new(&main), &["add", "--", "file"]);
    git_in(Path::new(&main), &["commit", "-qm", "base"]);
    git_in(
        Path::new(&main),
        &["worktree", "add", "-qb", "topic", &linked],
    );
    (main, linked, admin)
}

#[test]
fn a_copied_git_pointer_does_not_identify_the_main_checkout() {
    let (_dir, base) = scratch();
    let (main, linked, _) = separate_checkout(&base);
    let copy = base.join("another");
    fs::create_dir(&copy).unwrap();
    fs::copy(Path::new(&main).join(".git"), copy.join(".git")).unwrap();
    let registry = WorkspaceRegistry::default();
    registry.authorize(&linked).unwrap();
    registry.authorize(&copy).unwrap();

    let request = inspect(&base);
    let catalog = Catalog::read(&request.job, &registry, &linked, &WorkspaceEnv::Local).unwrap();
    let row = &catalog.rows[0];
    assert!(row.is_main);
    assert_eq!(row.access, WorktreeAccess::UnknownMain);
    assert!(row.path.is_none());
    assert!(catalog.find(&display_path(&copy)).is_err());
    assert!(catalog.checkout(&registry, row).is_err());
}

#[test]
fn separate_git_dir_keeps_the_main_checkout_available_when_opened_directly() {
    let (_dir, base) = scratch();
    let (main, linked, admin) = separate_checkout(&base);
    let registry = WorkspaceRegistry::default();
    let request = inspect(&base);
    let job = &request.job;
    registry.authorize(&linked).unwrap();
    let list = |path| Catalog::read(job, &registry, path, &WorkspaceEnv::Local).unwrap();
    let limited = list(&linked);
    assert_eq!(limited.rows[0].access, WorktreeAccess::UnknownMain);
    assert!(limited.rows[0].path.is_none());
    assert!(limited.find(&admin).is_err());
    assert!(!authorized(&registry, Path::new(&main)));

    registry.authorize(&main).unwrap();
    for root in [&main, &linked] {
        let catalog = list(root);
        assert!(catalog.find(&admin).is_err());
        assert_eq!(catalog.rows.len(), 2);
        let common = catalog.common_dir().unwrap();
        for path in [&main, &linked] {
            if root == &linked && path == &main {
                assert!(catalog.find(path).is_err());
                continue;
            }
            let row = catalog.find(path).unwrap();
            assert_eq!(row.is_main, *path == main);
            assert_eq!(row.access, WorktreeAccess::Available);
            let (repo, _) = catalog.checkout(&registry, row).unwrap();
            assert_eq!(repo.git_path, *path);
            assert_eq!(
                measure_size(job, &registry, &repo.local_path, common, 32).unwrap(),
                WorktreeSize { bytes: 3, files: 1 }
            );
        }
        let batch = Batch::prepare(
            job,
            &registry,
            root,
            &WorkspaceEnv::Local,
            Some("refs/heads/main".into()),
        )
        .unwrap();
        let data = batch
            .detail(job, &registry, root.clone(), &OnceLock::new())
            .unwrap();
        assert!(
            data.detail.unavailable.is_none(),
            "{:?}",
            data.detail.unavailable
        );
        assert_eq!(data.detail.status_snapshot.unwrap().changes.staged, 0);
    }
    registry.authorize(&admin).unwrap();
    assert!(Catalog::read(job, &registry, &admin, &WorkspaceEnv::Local).is_err());
    let duplicate = base.join("another");
    fs::create_dir(&duplicate).unwrap();
    fs::copy(Path::new(&main).join(".git"), duplicate.join(".git")).unwrap();
    registry.authorize(duplicate).unwrap();
    assert_eq!(list(&linked).rows[0].access, WorktreeAccess::UnknownMain);
}

#[test]
fn inspecting_a_linked_checkout_never_grants_access_to_another_folder() {
    let repo = TestRepo::new();
    let (_dir, other) = scratch();
    let path = other.join("worktree with spaces");
    let name = display_path(&path);
    repo.git(&["worktree", "add", "--detach", &name]);
    repo.git(&["worktree", "lock", "--reason", "external disk", &name]);
    let request = inspect(&repo.root);
    let list = || Catalog::read(&request.job, &repo.registry, &repo.path(), &repo.ws).unwrap();
    let first = list();
    let row = first.find(&name).unwrap();
    assert!(row.locked && row.detached && row.branch.is_none() && row.head.is_some());
    assert_eq!(row.access, WorktreeAccess::Restricted);
    assert!(first.checkout(&repo.registry, row).is_err());
    assert!(!authorized(&repo.registry, &path));
    repo.registry.authorize(&path).unwrap();
    let second = list();
    assert!(second
        .checkout(&repo.registry, second.find(&name).unwrap())
        .is_ok());
    let job = &request.job;
    let prepare = || Batch::prepare(job, &repo.registry, &repo.path(), &repo.ws, None).unwrap();
    let read = |batch: &Batch| {
        batch
            .detail(job, &repo.registry, name.clone(), &OnceLock::new())
            .unwrap()
    };
    let batch = prepare();
    let pending = read(&batch);
    assert!(pending.detail.status_snapshot.is_some());
    fs::rename(&path, other.join("unmounted")).unwrap();
    assert!(batch.verify(job, &repo.registry, &[pending]).is_err());
    let missing = read(&prepare());
    assert!(missing.detail.status_snapshot.is_none());
    assert!(missing.detail.unavailable.is_some());
    let third = list();
    let row = third.find(&name).unwrap();
    assert_eq!(row.access, WorktreeAccess::Missing);
    assert!(row.locked);

    fs::create_dir(&path).unwrap();
    assert_eq!(
        list().find(&name).unwrap().access,
        WorktreeAccess::Inaccessible
    );
    let main_git = display_path(&repo.root.join(".git"));
    fs::write(path.join(".git"), format!("gitdir: {main_git}\n")).unwrap();
    assert_eq!(
        list().find(&name).unwrap().access,
        WorktreeAccess::Inaccessible
    );
}

#[test]
fn bare_repository_has_no_local_status_or_size() {
    let repo = TestRepo::new();
    let (_dir, base) = scratch();
    let bare = display_path(&base.join("source.git"));
    let linked = display_path(&base.join("checkout"));
    repo.git(&["clone", "-q", "--bare", ".", &bare]);
    git_in(Path::new(&bare), &["worktree", "add", "--detach", &linked]);
    repo.registry.authorize(&base).unwrap();
    let request = inspect(&base);
    for root in [&bare, &linked] {
        let catalog = Catalog::read(&request.job, &repo.registry, root, &repo.ws).unwrap();
        let row = catalog.find(&bare).unwrap();
        assert!(row.bare && row.is_main);
        assert_eq!(row.access, WorktreeAccess::MetadataOnly);
        assert!(catalog.checkout(&repo.registry, row).is_err());
        assert!(catalog
            .checkout(&repo.registry, catalog.find(&linked).unwrap())
            .is_ok());
    }
}

#[test]
fn stale_details_are_discarded_after_a_branch_or_comparison_change() {
    let repo = TestRepo::new();
    let path = display_path(&repo.root);
    let request = inspect(&repo.root);
    let job = &request.job;
    repo.git(&["branch", "base"]);
    let prepare = || {
        Batch::prepare(
            job,
            &repo.registry,
            &path,
            &repo.ws,
            Some("refs/heads/base".into()),
        )
        .unwrap()
    };
    let batch = prepare();
    let read = |batch: &Batch| {
        batch
            .detail(job, &repo.registry, path.clone(), &OnceLock::new())
            .unwrap()
    };
    let row = read(&batch);
    repo.git(&["checkout", "-qb", "same-tip"]);
    assert!(batch.verify(job, &repo.registry, &[row]).is_err());
    let stale = read(&batch);
    assert!(stale.detail.unavailable.is_some());
    assert!(stale.detail.status_snapshot.is_none());
    assert!(stale.detail.operations.is_none());
    let batch = prepare();
    let row = read(&batch);
    repo.git(&["branch", "-D", "base"]);
    assert!(batch.verify(job, &repo.registry, &[row]).is_err());
}

#[test]
fn nested_edits_after_status_preserve_the_read_window_of_the_old_snapshot() {
    let repo = TestRepo::new();
    repo.write("src/nested/file", "before");
    repo.commit_all("nested file");
    let request = inspect(&repo.root);
    let job = &request.job;
    let batch = Batch::prepare(job, &repo.registry, &repo.path(), &repo.ws, None).unwrap();
    let read = || {
        batch
            .detail(
                job,
                &repo.registry,
                display_path(&repo.root),
                &OnceLock::new(),
            )
            .unwrap()
    };
    let old = read();
    repo.write("src/nested/file", "after the status command");
    batch
        .verify(job, &repo.registry, std::slice::from_ref(&old))
        .unwrap();
    let old = serde_json::to_value(old.detail).unwrap();
    let new = serde_json::to_value(read().detail).unwrap();
    assert_eq!(old["head"], new["head"]);
    assert_eq!(old["statusSnapshot"]["changes"]["unstaged"], 0);
    assert_eq!(new["statusSnapshot"]["changes"]["unstaged"], 1);
    let start = old["statusSnapshot"]["startedAtMs"].as_u64().unwrap();
    let end = old["statusSnapshot"]["finishedAtMs"].as_u64().unwrap();
    assert!(start <= end && end <= new["statusSnapshot"]["startedAtMs"].as_u64().unwrap());
}

#[test]
fn index_or_config_replacement_invalidates_a_pending_status() {
    for (edit_index, edit_config) in [(true, false), (false, true), (true, true)] {
        let repo = TestRepo::new();
        let request = inspect(&repo.root);
        let job = &request.job;
        let batch = Batch::prepare(job, &repo.registry, &repo.path(), &repo.ws, None).unwrap();
        let row = batch
            .detail(
                job,
                &repo.registry,
                display_path(&repo.root),
                &OnceLock::new(),
            )
            .unwrap();
        assert!(row.detail.unavailable.is_none());
        if edit_index {
            repo.git(&["rm", "--cached", "README.md"]);
        }
        if edit_config {
            repo.git(&["config", "status.showUntrackedFiles", "normal"]);
        }
        assert!(batch.verify(job, &repo.registry, &[row]).is_err());
    }
}

#[test]
fn verification_detects_upstream_and_operation_changes_without_a_checkout() {
    let repo = TestRepo::new();
    repo.git(&["remote", "add", "origin", "."]);
    repo.git(&["update-ref", "refs/remotes/origin/demo", "HEAD"]);
    repo.git(&["branch", "--set-upstream-to=origin/demo"]);
    let request = inspect(&repo.root);
    let job = &request.job;
    let read = || {
        let batch = Batch::prepare(job, &repo.registry, &repo.path(), &repo.ws, None).unwrap();
        let row = batch
            .detail(
                job,
                &repo.registry,
                display_path(&repo.root),
                &OnceLock::new(),
            )
            .unwrap();
        assert!(row.detail.status_snapshot.is_some());
        (batch, [row])
    };
    let (begin, rows) = read();
    repo.git(&["update-ref", "refs/remotes/origin/unrelated", "HEAD"]);
    begin.verify(job, &repo.registry, &rows).unwrap();
    repo.git(&["update-ref", "-d", "refs/remotes/origin/demo"]);
    assert!(begin.verify(job, &repo.registry, &rows).is_err());
    let (next, rows) = read();
    repo.write(".git/BISECT_LOG", "synthetic\n");
    assert!(next.verify(job, &repo.registry, &rows).is_err());
}

#[test]
fn replacing_a_dirty_detached_checkout_at_the_same_commit_invalidates_its_details() {
    let repo = TestRepo::new();
    let (_dir, base) = scratch();
    let linked = base.join("linked");
    let path = display_path(&linked);
    repo.git(&["worktree", "add", "--detach", &path]);
    repo.registry.authorize(&base).unwrap();
    fs::write(linked.join("new"), b"untracked").unwrap();
    let request = inspect(&repo.root);
    let job = &request.job;
    let batch = Batch::prepare(job, &repo.registry, &repo.path(), &repo.ws, None).unwrap();
    let row = batch
        .detail(job, &repo.registry, path.clone(), &OnceLock::new())
        .unwrap();
    assert_eq!(
        row.detail
            .status_snapshot
            .as_ref()
            .unwrap()
            .changes
            .untracked,
        1
    );
    repo.git(&[
        "worktree",
        "move",
        &path,
        &display_path(&base.join("moved")),
    ]);
    repo.git(&["worktree", "add", "--detach", &path]);
    assert!(batch.verify(job, &repo.registry, &[row]).is_err());
}

#[test]
fn recreating_a_checkout_can_reuse_the_same_administrative_path() {
    let repo = TestRepo::new();
    let (_dir, base) = scratch();
    let linked = base.join("linked");
    let path = display_path(&linked);
    repo.git(&["worktree", "add", "--detach", &path]);
    repo.registry.authorize(&base).unwrap();
    let request = inspect(&repo.root);
    let job = &request.job;
    let batch = Batch::prepare(job, &repo.registry, &repo.path(), &repo.ws, None).unwrap();
    let row = batch
        .detail(job, &repo.registry, path.clone(), &OnceLock::new())
        .unwrap();
    assert_eq!(
        row.detail
            .status_snapshot
            .as_ref()
            .unwrap()
            .changes
            .untracked,
        0
    );
    repo.git(&["worktree", "remove", &path]);
    repo.git(&["worktree", "add", "--detach", &path]);
    fs::write(linked.join("new"), b"untracked").unwrap();
    assert!(batch.verify(job, &repo.registry, &[row]).is_err());
}

#[test]
fn replacing_the_folder_while_keeping_its_git_pointer_invalidates_the_result() {
    let repo = TestRepo::new();
    let (_dir, base) = scratch();
    let linked = base.join("linked");
    let path = display_path(&linked);
    repo.git(&["worktree", "add", "--detach", &path]);
    repo.registry.authorize(&base).unwrap();
    let request = inspect(&repo.root);
    let job = &request.job;
    let batch = Batch::prepare(job, &repo.registry, &repo.path(), &repo.ws, None).unwrap();
    let row = batch
        .detail(job, &repo.registry, path, &OnceLock::new())
        .unwrap();
    assert_eq!(
        row.detail
            .status_snapshot
            .as_ref()
            .unwrap()
            .changes
            .unstaged,
        0
    );
    let previous = base.join("original");
    fs::rename(&linked, &previous).unwrap();
    fs::create_dir(&linked).unwrap();
    fs::copy(previous.join(".git"), linked.join(".git")).unwrap();
    assert!(batch.verify(job, &repo.registry, &[row]).is_err());
}

#[test]
fn conditional_includes_are_resolved_in_the_selected_checkout() {
    let repo = TestRepo::new();
    let (_dir, base) = scratch();
    let path = display_path(&base.join("linked"));
    let include = base.join("config");
    fs::write(
        &include,
        "[branch \"topic\"]\nremote = .\nmerge = refs/heads/main\n",
    )
    .unwrap();
    repo.git(&["worktree", "add", "-b", "topic", &path]);
    repo.git(&[
        "config",
        "includeIf.onbranch:topic.path",
        &display_path(&include),
    ]);
    repo.registry.authorize(&base).unwrap();
    let request = inspect(&repo.root);
    let job = &request.job;
    let batch = Batch::prepare(job, &repo.registry, &repo.path(), &repo.ws, None).unwrap();
    let row = batch
        .detail(job, &repo.registry, path, &OnceLock::new())
        .unwrap();
    assert_eq!(
        row.detail
            .status_snapshot
            .as_ref()
            .unwrap()
            .changes
            .upstream
            .as_deref(),
        Some("main")
    );
    batch
        .verify(job, &repo.registry, std::slice::from_ref(&row))
        .unwrap();
    fs::write(include, "").unwrap();
    assert!(batch.verify(job, &repo.registry, &[row]).is_err());
}

#[test]
fn linked_worktrees_can_have_their_own_upstream_settings() {
    let repo = TestRepo::new();
    let (_dir, base) = scratch();
    let linked = base.join("linked");
    let path = display_path(&linked);
    repo.git(&["worktree", "add", "-b", "local", &path]);
    repo.registry.authorize(&base).unwrap();
    repo.git(&["config", "extensions.worktreeConfig", "true"]);
    let set = |key, value| {
        git_in(&linked, &["config", "--worktree", key, value]);
    };
    set("branch.local.remote", ".");
    set("branch.local.merge", "refs/heads/main");
    fs::write(linked.join("new"), b"untracked").unwrap();
    let request = inspect(&repo.root);
    let job = &request.job;
    let batch = Batch::prepare(job, &repo.registry, &repo.path(), &repo.ws, None).unwrap();
    let row = batch
        .detail(job, &repo.registry, path, &OnceLock::new())
        .unwrap();
    let changes = &row.detail.status_snapshot.as_ref().unwrap().changes;
    assert_eq!(changes.upstream.as_deref(), Some("main"));
    assert_eq!(changes.untracked, 1);
    batch
        .verify(job, &repo.registry, std::slice::from_ref(&row))
        .unwrap();
    set("branch.local.merge", "refs/heads/another");
    assert!(batch.verify(job, &repo.registry, &[row]).is_err());
}

#[test]
fn tracking_outside_refs_remotes_keeps_divergence_and_rechecks_the_commit() {
    let repo = TestRepo::new();
    repo.git(&["remote", "add", "origin", "."]);
    repo.git(&["config", "remote.origin.fetch", "+refs/heads/*:refs/team/*"]);
    repo.git(&["update-ref", "refs/team/trunk", "HEAD"]);
    repo.git(&["config", "branch.main.remote", "origin"]);
    repo.git(&["config", "branch.main.merge", "refs/heads/trunk"]);
    repo.write("new", "change");
    repo.commit_all("ahead");
    let request = inspect(&repo.root);
    let job = &request.job;
    let batch = Batch::prepare(job, &repo.registry, &repo.path(), &repo.ws, None).unwrap();
    let row = batch
        .detail(
            job,
            &repo.registry,
            display_path(&repo.root),
            &OnceLock::new(),
        )
        .unwrap();
    let changes = &row.detail.status_snapshot.as_ref().unwrap().changes;
    assert_eq!(changes.upstream.as_deref(), Some("team/trunk"));
    assert_eq!(
        changes.upstream_divergence,
        Some(history::WorktreeDivergence {
            ahead: 1,
            behind: 0
        })
    );
    batch
        .verify(job, &repo.registry, std::slice::from_ref(&row))
        .unwrap();
    repo.git(&["update-ref", "refs/team/trunk", "HEAD"]);
    assert!(batch.verify(job, &repo.registry, &[row]).is_err());
}

#[test]
fn a_nested_checkout_does_not_imply_a_clean_submodule() {
    let repo = TestRepo::new();
    let nested = repo.root.join("nested");
    fs::create_dir(&nested).unwrap();
    git_in(&nested, &["init", "-q", "-b", "main"]);
    repo.write("nested/file", "before\n");
    git_in(&nested, &["add", "file"]);
    git_in(&nested, &["commit", "-qm", "base"]);
    repo.git(&["add", "nested"]);
    repo.git(&["commit", "-qm", "gitlink"]);
    repo.write("nested/file", "after\n");
    let request = inspect(&repo.root);
    let job = &request.job;
    let batch = Batch::prepare(job, &repo.registry, &repo.path(), &repo.ws, None).unwrap();
    let result = batch
        .detail(
            job,
            &repo.registry,
            display_path(&repo.root),
            &OnceLock::new(),
        )
        .unwrap();
    let changes = result.detail.status_snapshot.unwrap().changes;
    assert_eq!(changes.unstaged, 0);
    assert!(changes.submodule_contents_skipped);
}

fn measure_size(
    job: &Job,
    registry: &WorkspaceRegistry,
    root: &Path,
    common: &Path,
    limit: usize,
) -> Result<WorktreeSize> {
    let id = paths::checkout_id(root, common)?;
    size::measure(job, registry, root, common, id.root, limit)
}

#[test]
fn size_excludes_nested_git_metadata_but_keeps_adjacent_files() {
    let repo = TestRepo::new();
    repo.write("data/visible", "keep");
    let admin = repo.root.join("data/store");
    repo.git(&["init", "-q", "--separate-git-dir", &display_path(&admin)]);
    let request = inspect(&repo.root);
    let job = &request.job;
    let catalog = Catalog::read(job, &repo.registry, &repo.path(), &repo.ws).unwrap();
    let (root, _) = catalog.checkout(&repo.registry, &catalog.rows[0]).unwrap();
    let common = catalog.common_dir().unwrap();
    assert_eq!(common, fs::canonicalize(admin).unwrap());
    assert_eq!(
        measure_size(job, &repo.registry, &root.local_path, common, 8).unwrap(),
        WorktreeSize {
            bytes: 11,
            files: 2
        }
    );
}

thread_local! {
    pub(super) static BEFORE_DESCENT: std::cell::Cell<fn(&Path)> = const { std::cell::Cell::new(|_| {}) };
}

#[test]
#[cfg(unix)]
fn measuring_a_checkout_only_needs_search_access_to_its_ancestors() {
    use std::os::unix::fs::PermissionsExt;

    let repo = TestRepo::new();
    repo.write("parent/checkout/file", "one");
    let root = fs::canonicalize(repo.root.join("parent/checkout")).unwrap();
    let parent = root.parent().unwrap();
    let request = inspect(&root);
    let permissions = fs::metadata(parent).unwrap().permissions();
    fs::set_permissions(parent, fs::Permissions::from_mode(0o111)).unwrap();
    let result = measure_size(
        &request.job,
        &repo.registry,
        &root,
        &repo.root.join(".git"),
        8,
    );
    fs::set_permissions(parent, permissions).unwrap();
    assert_eq!(result.unwrap(), WorktreeSize { bytes: 3, files: 1 });
}

#[test]
fn size_rejects_a_nested_directory_replaced_before_descent() {
    let repo = TestRepo::new();
    repo.write("data/nested/original", "one");
    let root = fs::canonicalize(&repo.root).unwrap();
    let request = inspect(&root);
    BEFORE_DESCENT.with(|hook| {
        hook.set(|dir| {
            if dir.ends_with("data/nested") {
                fs::rename(dir, dir.with_file_name("previous")).unwrap();
                fs::create_dir(dir).unwrap();
                fs::write(dir.join("replacement"), "different").unwrap();
            }
        })
    });
    let result = measure_size(&request.job, &repo.registry, &root, &root.join(".git"), 32);
    BEFORE_DESCENT.with(|hook| hook.set(|_| {}));
    assert!(root.join("data/previous/original").exists());
    assert!(result.is_err(), "{result:?}");
}

#[test]
#[cfg(unix)]
fn size_rejects_an_ancestor_replaced_while_open() {
    let repo = TestRepo::new();
    repo.write("data/nested/original", "one");
    let (_outside, other) = scratch();
    fs::create_dir(other.join("nested")).unwrap();
    fs::write(other.join("nested/other"), "other").unwrap();
    let root = fs::canonicalize(&repo.root).unwrap();
    std::os::unix::fs::symlink(&other, root.join("redirect")).unwrap();
    let request = inspect(&root);
    BEFORE_DESCENT.with(|hook| {
        hook.set(|dir| {
            if dir.ends_with("data/nested") {
                let parent = dir.parent().unwrap();
                fs::rename(parent, parent.with_file_name("previous")).unwrap();
                fs::rename(parent.with_file_name("redirect"), parent).unwrap();
            }
        })
    });
    let result = measure_size(&request.job, &repo.registry, &root, &root.join(".git"), 32);
    BEFORE_DESCENT.with(|hook| hook.set(|_| {}));
    assert!(root.join("data").is_symlink());
    assert!(result.is_err(), "{result:?}");
}

#[test]
fn size_checks_the_budget_and_never_counts_the_administrative_directory() {
    let repo = TestRepo::new();
    let root = fs::canonicalize(&repo.root).unwrap();
    repo.write_bytes("sub/file", &[0; 301]);
    let (_dir, other) = scratch();
    fs::write(other.join("outside"), [0; 123]).unwrap();
    #[cfg(unix)]
    std::os::unix::fs::symlink(&other, root.join("linked")).unwrap();
    #[cfg(windows)]
    let _ = std::os::windows::fs::symlink_dir(&other, root.join("linked"));
    let request = inspect(&repo.root);
    let common = root.join(".git");
    let measure = |path, n| measure_size(&request.job, &repo.registry, path, &common, n);
    assert_eq!(
        measure(&root, 32).unwrap(),
        WorktreeSize {
            bytes: 308,
            files: 2
        }
    );
    assert!(measure(&root, 1).is_err());
    assert!(measure(&other, 32).is_err());
    request::cancel(&display_path(&root), Some("test"));
    assert!(measure(&root, 32).is_err());
}

#[test]
fn cancelled_requests_do_not_displace_another_windows_cancellation() {
    for i in 0..256 {
        request::cancel("full", Some(&i.to_string()));
    }
    request::cancel("other-page", Some("next"));
    assert!(Request::start("other-page", "next".into()).is_err());
    assert!(Request::start("full", "255".into()).is_err());
    assert!(Request::start("other-page", "valid".into()).is_ok());
    cancel_window("full");
    assert!(Request::start("full", "valid".into()).is_ok());
}

struct Demand;

impl crate::modules::state_stream::TopicDemand for Demand {
    fn set_demand(&self, _: &str, _: &str, _: bool) -> bool {
        false
    }

    fn close_window(&self, label: &str) {
        cancel_window(label);
    }
}

#[test]
fn delayed_calls_from_a_retired_document_do_not_touch_reused_ids() {
    let stream = StateStream::default();
    let label = "reloaded";
    stream.page_started(label, &Demand);
    let retired = stream.open_for_test(label, &Demand);
    let old = Request::admit(&stream, label, &retired, "read".into()).unwrap();
    stream.page_started(label, &Demand);
    let token = stream.open_for_test(label, &Demand);
    assert!(old.finish(&stream, &retired, 42).is_err());
    assert!(Request::admit(&stream, label, &retired, "read".into()).is_err());
    request::cancel_current(&stream, label, &retired, "read");
    let current = Request::admit(&stream, label, &token, "read".into()).unwrap();
    request::cancel_current(&stream, label, &retired, "read");
    current.job.check().unwrap();
    drop(old);
    assert_eq!(current.finish(&stream, &token, 7).unwrap(), 7);
    let reopened = stream.open_for_test(label, &Demand);
    assert!(current.finish(&stream, &token, 8).is_err());
    let active = Request::admit(&stream, label, &reopened, "read".into()).unwrap();
    request::cancel_current(&stream, label, &reopened, "read");
    assert!(active.job.check().is_err());
}

#[test]
fn reload_can_reuse_an_id_while_the_cancelled_worker_finishes() {
    let old = Request::start("reload", "read".into()).unwrap();
    cancel_window("reload");
    let new = Request::start("reload", "read".into()).unwrap();
    assert!(old.job.check().is_err());
    drop(old);
    new.job.check().unwrap();
    request::cancel("reload", Some("read"));
    assert!(new.job.check().is_err());
}

#[test]
fn a_cancel_can_arrive_before_the_first_async_poll() {
    request::cancel("pending", Some("early"));
    let other = Request::start("unrelated", "early".into()).unwrap();
    assert!(other.job.check().is_ok());
    assert!(matches!(
        Request::start("pending", "early".into()),
        Err(GitError::Unsupported("Worktree inspection cancelled."))
    ));
    assert!(Request::start("pending", "early".into()).is_ok());
    request::cancel("pending", Some("old-page"));
    cancel_window("pending");
    assert!(Request::start("pending", "old-page".into()).is_ok());
}

#[test]
fn cancellation_and_request_ids_are_scoped_to_the_owner() {
    let first = Request::start("first", "test".into()).unwrap();
    let second = Request::start("second", "test".into()).unwrap();
    let other = Request::start("first", "another".into()).unwrap();
    assert!(Request::start("first", "test".into()).is_err());
    assert!(Request::start("first", "".into()).is_err());
    request::cancel("first", Some("test"));
    assert!(first.job.check().is_err());
    assert!(second.job.check().is_ok());
    assert!(other.job.check().is_ok());
    cancel_window("first");
    assert!(other.job.check().is_err());
    assert!(second.job.check().is_ok());
    let job = first.job.clone();
    drop(first);
    let next = Request::start("first", "test".into()).unwrap();
    assert!(job.check().is_err());
    assert!(next.job.check().is_ok());
}

#[test]
fn guest_checkout_paths_require_one_separator_between_components() {
    assert!(catalog::valid_guest("/"));
    assert!(catalog::valid_guest("/home/project é"));
    for path in [
        "//home/repo",
        "/home//repo",
        "/home/repo/",
        "/home/./repo",
        "/home/../repo",
    ] {
        assert!(!catalog::valid_guest(path), "{path}");
    }
}

#[test]
fn a_subdirectory_and_a_foreign_guest_path_do_not_name_an_authorized_checkout() {
    let repo = TestRepo::new();
    let sub = repo.root.join("sub");
    fs::create_dir(&sub).unwrap();
    let registry = WorkspaceRegistry::default();
    registry.authorize(&sub).unwrap();
    let request = inspect(&repo.root);
    let run = |path: &str, workspace: &WorkspaceEnv| {
        Catalog::read(&request.job, &registry, path, workspace)
    };
    assert!(run(&display_path(&sub), &repo.ws).is_err());
    assert!(run(&repo.path(), &repo.ws).is_err());
    let guest = WorkspaceEnv::Wsl {
        distro: "fixture".into(),
    };
    assert!(run("//wsl.localhost/other/project", &guest).is_err());
    assert!(run("/../other/project", &guest).is_err());
}
