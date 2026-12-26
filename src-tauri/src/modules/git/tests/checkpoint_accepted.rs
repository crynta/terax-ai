use super::{checkpoint, git_in, scratch, Path, TestRepo};

fn assert_restore_cleanup(repo: &TestRepo, target: &checkpoint::CheckpointInfo) {
    assert_eq!(
        repo.read(".git/terax-last-restore"),
        format!("{}\n{}\n{}\n", target.task_id, target.ref_name, target.tree)
    );
    assert!(!repo.exists(".git/index.lock"));
    for entry in std::fs::read_dir(repo.root.join(".git")).unwrap() {
        let name = entry.unwrap().file_name();
        assert!(
            !name.to_string_lossy().starts_with("terax-snapshot-"),
            "{name:?}"
        );
    }
}

#[test]
fn accepted_restore_round_trips_a_rename_and_keeps_unrelated_staging() {
    let repo = TestRepo::new();
    repo.write("old name", "tracked\n");
    repo.commit_all("before rename");
    repo.git(&["branch", "unrelated", "HEAD~1"]);
    repo.write("README.md", "staged neighbor\n");
    repo.git(&["add", "README.md"]);
    repo.write("README.md", "working neighbor\n");
    let expected_index = repo.git(&["ls-files", "--stage", "-z"]);
    let first = checkpoint::create(&repo.registry, &repo.path(), "notes", 1, &repo.ws).unwrap();
    repo.git(&["mv", "old name", "new name"]);
    repo.write_bytes("loose.bin", &[0, 255, 7]);
    let second = checkpoint::create(&repo.registry, &repo.path(), "notes", 2, &repo.ws).unwrap();
    let refs = repo.git(&["show-ref", "--head"]);

    for (from, to, written, removed) in [
        (&second.info, &first.info, 1, 2),
        (&first.info, &second.info, 2, 1),
    ] {
        let report =
            checkpoint::restore(&repo.registry, &repo.path(), &to.ref_name, false, &repo.ws)
                .unwrap();
        assert!(
            report.restored && report.consistent && report.index_synced,
            "{report:?}"
        );
        assert!(report.refusal.is_none() && report.skipped.is_empty());
        assert!(report.safety.is_none() && !report.head_moved);
        assert_eq!(report.baseline_ref.as_ref(), Some(&from.ref_name));
        assert_eq!(report.latest_ref.as_ref(), Some(&second.info.ref_name));
        assert_eq!((report.written, report.removed), (written, removed));
        assert_eq!(repo.git(&["show-ref", "--head"]), refs);
        assert_eq!(repo.git(&["ls-files", "--stage", "-z"]), expected_index);
        assert_eq!(repo.read("README.md"), "working neighbor\n");
        if to.turn == 1 {
            assert_eq!(repo.read("old name"), "tracked\n");
            assert!(!repo.exists("new name") && !repo.exists("loose.bin"));
        } else {
            assert!(!repo.exists("old name"));
            assert_eq!(repo.read("new name"), "tracked\n");
            assert_eq!(
                std::fs::read(repo.root.join("loose.bin")).unwrap(),
                [0, 255, 7]
            );
        }
        assert_restore_cleanup(&repo, to);
    }
}

#[test]
fn accepted_restore_preserves_a_dirty_submodule_and_another_worktree() {
    use std::fs;

    let repo = TestRepo::new();
    let source = TestRepo::new();
    let (_keep, base) = scratch();
    let linked = base.join("other checkout");
    let other = linked.to_str().unwrap();
    repo.git(&["worktree", "add", "--detach", other, "HEAD"]);
    repo.registry.authorize(&linked).unwrap();
    checkpoint::create(&repo.registry, other, "neighbor", 1, &repo.ws).unwrap();
    repo.git(&[
        "-c",
        "protocol.file.allow=always",
        "submodule",
        "add",
        &source.path(),
        "child",
    ]);
    repo.commit_all("attach child");
    let child = repo.root.join("child");
    let first = checkpoint::create(&repo.registry, &repo.path(), "notes", 1, &repo.ws).unwrap();
    repo.write("README.md", "parent change\n");
    checkpoint::create(&repo.registry, &repo.path(), "notes", 2, &repo.ws).unwrap();

    for root in [&linked, &child] {
        fs::write(root.join("README.md"), "staged\n").unwrap();
        git_in(root, &["add", "README.md"]);
        fs::write(root.join("README.md"), "working\n").unwrap();
        fs::write(root.join("loose"), "untracked\n").unwrap();
    }
    let capture = |root: &Path| {
        let dir = git_in(root, &["rev-parse", "--absolute-git-dir"]);
        let dir = Path::new(dir.trim());
        assert!(!dir.join("terax-last-restore").exists());
        (
            git_in(root, &["show-ref", "--head"]),
            fs::read(dir.join("index")).unwrap(),
            fs::read(root.join("README.md")).unwrap(),
            fs::read(root.join("loose")).unwrap(),
        )
    };
    let before = (capture(&linked), capture(&child));
    let index = repo.git(&["ls-files", "--stage", "-z"]);
    let report = checkpoint::restore(
        &repo.registry,
        &repo.path(),
        &first.info.ref_name,
        false,
        &repo.ws,
    )
    .unwrap();
    assert!(
        report.restored && report.index_synced && report.skipped.is_empty(),
        "{report:?}"
    );
    assert_eq!((report.written, report.removed), (1, 0));
    assert_eq!(repo.read("README.md"), "# demo\n");
    assert_eq!(repo.git(&["ls-files", "--stage", "-z"]), index);
    assert_eq!((capture(&linked), capture(&child)), before);
    assert_restore_cleanup(&repo, &first.info);
}

#[cfg(windows)]
#[test]
#[ignore = "requires an isolated Windows desktop runner"]
fn accepted_restore_commands_round_trip_the_returned_safety_ref() {
    use crate::modules::git::commands_review::{
        git_checkpoint_create, git_checkpoint_list, git_checkpoint_restore,
    };
    use crate::modules::scm::ScmState;
    use crate::modules::workspace::WorkspaceRegistry;
    use tauri::{async_runtime::block_on, test};

    let repo = TestRepo::new();
    let profile = tempfile::tempdir().unwrap();
    let mut context = test::mock_context(test::noop_assets());
    context.config_mut().identifier = "app.crynta.terax.restore-test".into();
    context.config_mut().app.app_directories_override = Some(
        tauri::utils::config::AppDirectoriesOverride::Root(profile.path().into()),
    );
    let registry = WorkspaceRegistry::default();
    registry.authorize(&repo.root).unwrap();
    let app = tauri::Builder::<tauri::Wry>::default()
        .any_thread()
        .manage(registry)
        .manage(ScmState::default())
        .build(context)
        .unwrap();
    let handle = || app.handle().clone();
    let first = block_on(git_checkpoint_create(
        repo.path(),
        "notes".into(),
        1,
        None,
        handle(),
    ))
    .unwrap();
    repo.write("README.md", "after the checkpoint\n");
    repo.write("loose", "working only\n");
    let restore = |reference: &str, force| {
        block_on(git_checkpoint_restore(
            repo.path(),
            reference.into(),
            force,
            None,
            handle(),
        ))
        .unwrap()
    };
    let report = restore(&first.info.ref_name, Some(true));
    assert!(
        report.restored && report.index_synced && report.skipped.is_empty(),
        "{report:?}"
    );
    assert_eq!(repo.read("README.md"), "# demo\n");
    assert!(!repo.exists("loose"));
    let safety = report.safety.unwrap();
    let refs = repo.git(&["show-ref", "--head"]);
    assert_eq!(
        repo.git(&["rev-parse", &safety.ref_name]).trim(),
        safety.commit
    );
    assert_eq!(
        repo.git(&["rev-parse", &format!("{}^{{tree}}", safety.commit)])
            .trim(),
        safety.tree
    );

    let undo = restore(&safety.ref_name, None);
    assert!(
        undo.restored && undo.index_synced && undo.skipped.is_empty(),
        "{undo:?}"
    );
    assert_eq!(undo.baseline_ref, Some(first.info.ref_name.clone()));
    assert!(undo.safety.is_none());
    assert_eq!(repo.read("README.md"), "after the checkpoint\n");
    assert_eq!(repo.read("loose"), "working only\n");
    assert_eq!(repo.staged("README.md"), "# demo\n");
    assert_eq!(repo.git(&["show-ref", "--head"]), refs);
    assert_eq!(
        repo.read(".git/terax-last-restore"),
        format!("notes\n{}\n{}\n", safety.ref_name, safety.tree)
    );
    let turns = block_on(git_checkpoint_list(
        repo.path(),
        "notes".into(),
        None,
        handle(),
    ))
    .unwrap();
    assert_eq!(turns.len(), 1);
    assert_eq!(turns[0].ref_name, first.info.ref_name);
}
