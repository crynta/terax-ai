use super::{checkpoint, git_in, scratch, Path, RestoreRefusal, TestRepo};
use std::fs;

#[derive(Debug, PartialEq, Eq)]
struct Checkout {
    refs: String,
    index: Vec<u8>,
    contents: Vec<Vec<u8>>,
}

fn capture(root: &Path, paths: &[&str]) -> Checkout {
    let dir = git_in(root, &["rev-parse", "--absolute-git-dir"]);
    let dir = Path::new(dir.trim());
    assert!(!fs::read_dir(dir).unwrap().any(|entry| entry
        .unwrap()
        .file_name()
        .to_string_lossy()
        .starts_with("terax-snapshot-")));
    Checkout {
        refs: git_in(root, &["show-ref", "--head"]),
        index: fs::read(dir.join("index")).unwrap(),
        contents: paths
            .iter()
            .map(|p| fs::read(root.join(p)).unwrap())
            .collect(),
    }
}

fn first_turn(repo: &TestRepo) -> String {
    checkpoint::create(&repo.registry, &repo.path(), "notes", 1, &repo.ws)
        .unwrap()
        .info
        .ref_name
}

fn assert_changed(repo: &TestRepo, target: &str) -> checkpoint::RestoreReport {
    let report =
        checkpoint::restore(&repo.registry, &repo.path(), target, false, &repo.ws).unwrap();
    assert_eq!(report.refusal, Some(RestoreRefusal::ChangedSinceLatest));
    assert!(!report.restored);
    assert_eq!((report.written, report.removed), (0, 0));
    assert!(report.safety.is_none());
    report
}

#[test]
fn refusal_keeps_private_commits_staging_and_unrelated_files() {
    let repo = TestRepo::new();
    let target = first_turn(&repo);
    repo.write("README.md", "committed locally\n");
    let private = repo.commit_all("local commit");
    checkpoint::create(&repo.registry, &repo.path(), "notes", 2, &repo.ws).unwrap();

    let preview = checkpoint::list(&repo.registry, &repo.path(), "notes", &repo.ws).unwrap();
    assert_eq!(preview.len(), 2);
    assert_eq!(preview[0].ref_name, target);
    repo.write("README.md", "saved during review\n");
    repo.write("index only.txt", "staged\n");
    repo.git(&["add", "--", "index only.txt"]);
    fs::remove_file(repo.root.join("index only.txt")).unwrap();
    repo.write_bytes("elsewhere.bin", &[0, 1, 255]);
    repo.write_bytes(".git/index.lock", b"interrupted write");

    let files = ["README.md", "elsewhere.bin", ".git/index.lock"];
    let before = capture(&repo.root, &files);
    let report = assert_changed(&repo, &target);
    assert!(report.head_moved);
    assert!(report.dirty.iter().any(|path| path.path == "README.md"));
    assert_eq!(capture(&repo.root, &files), before);
    assert_eq!(repo.git(&["rev-parse", "HEAD"]).trim(), private);
    assert_eq!(repo.staged("index only.txt"), "staged\n");
    assert!(!repo.exists("index only.txt"));
}

#[test]
fn a_save_while_restore_waits_for_the_worktree_lock_is_enough_to_refuse() {
    use crate::modules::git::plumbing::{lock_for_repo, open_worktree};
    use std::sync::Arc;
    use std::time::{Duration, Instant};

    let repo = TestRepo::new();
    let target = first_turn(&repo);
    repo.write("README.md", "latest checkpoint\n");
    checkpoint::create(&repo.registry, &repo.path(), "notes", 2, &repo.ws).unwrap();
    let root = open_worktree(&repo.registry, &repo.path(), &repo.ws).unwrap();
    let lock = lock_for_repo(&root);
    let owners = Arc::strong_count(&lock);
    std::thread::scope(|scope| {
        let guard = lock.lock().unwrap();
        let restore = scope.spawn(|| assert_changed(&repo, &target));
        let deadline = Instant::now() + Duration::from_secs(30);
        while Arc::strong_count(&lock) == owners {
            assert!(
                !restore.is_finished() && Instant::now() < deadline,
                "restore never reached the lock"
            );
            std::thread::park_timeout(Duration::from_millis(5));
        }
        repo.write("README.md", "saved after review\n");
        let before = capture(&repo.root, &["README.md"]);
        drop(guard);
        let report = restore.join().unwrap();
        assert_eq!(report.dirty_total, 1);
        assert_eq!(report.dirty[0].path, "README.md");
        assert_eq!(capture(&repo.root, &["README.md"]), before);
    });
}

#[test]
fn a_linked_checkout_cannot_restore_another_checkouts_turn() {
    let repo = TestRepo::new();
    let target = first_turn(&repo);
    let (_temp, base) = scratch();
    let linked = base.join("linked tree");
    let worktree = linked.to_str().unwrap();
    repo.git(&["worktree", "add", "--detach", worktree, "HEAD"]);
    repo.registry.authorize(&linked).unwrap();
    checkpoint::create(&repo.registry, worktree, "other", 1, &repo.ws).unwrap();
    fs::write(linked.join("README.md"), b"linked\n").unwrap();
    git_in(&linked, &["add", "README.md"]);
    repo.write("README.md", "primary\n");
    let files = ["README.md"];
    let primary_before = capture(&repo.root, &files);
    let linked_before = capture(&linked, &files);
    let result = checkpoint::restore(&repo.registry, worktree, &target, false, &repo.ws);
    assert!(result.is_err());
    assert_eq!(capture(&repo.root, &files), primary_before);
    assert_eq!(capture(&linked, &files), linked_before);
}

#[test]
fn refusal_preserves_the_submodule_index_and_dirty_files() {
    let repo = TestRepo::new();
    let source = TestRepo::new();
    repo.git(&[
        "-c",
        "protocol.file.allow=always",
        "submodule",
        "add",
        &source.path(),
        "child",
    ]);
    repo.commit_all("attach child");
    let target = first_turn(&repo);
    let child = repo.root.join("child");
    repo.write("child/README.md", "staged in child\n");
    git_in(&child, &["add", "README.md"]);
    repo.write("child/README.md", "later in child\n");
    repo.write("child/untracked", "to keep\n");
    repo.write("README.md", "new parent edit\n");
    let parent_before = capture(&repo.root, &["README.md"]);
    let child_before = capture(&child, &["README.md", "untracked"]);
    assert_changed(&repo, &target);
    assert_eq!(capture(&repo.root, &["README.md"]), parent_before);
    assert_eq!(capture(&child, &["README.md", "untracked"]), child_before);
}

#[test]
fn an_incomplete_index_stops_restore_before_writes() {
    let repo = TestRepo::new();
    let target = first_turn(&repo);
    repo.write("README.md", "later\n");
    repo.write_bytes(".git/index", b"DIRC\x00\x00");
    let before = capture(&repo.root, &["README.md"]);
    assert!(checkpoint::restore(&repo.registry, &repo.path(), &target, false, &repo.ws).is_err());
    assert_eq!(capture(&repo.root, &["README.md"]), before);
}

#[cfg(windows)]
#[test]
fn denied_index_access_stops_restore_before_writes() {
    use std::os::windows::fs::OpenOptionsExt;

    let repo = TestRepo::new();
    let target = first_turn(&repo);
    repo.write("README.md", "staged\n");
    repo.git(&["add", "README.md"]);
    let before = capture(&repo.root, &["README.md"]);
    let index = fs::OpenOptions::new()
        .read(true)
        .share_mode(0)
        .open(repo.root.join(".git/index"))
        .unwrap();
    let result = checkpoint::restore(&repo.registry, &repo.path(), &target, false, &repo.ws);
    drop(index);
    assert!(result.is_err());
    assert_eq!(capture(&repo.root, &["README.md"]), before);
}

#[test]
fn a_forced_restore_stays_out_of_a_nested_repository() {
    let repo = TestRepo::new();
    repo.write("lib/kept.txt", "before\n");
    repo.write("lib/gone.txt", "before\n");
    repo.write("other.txt", "before\n");
    let target = first_turn(&repo);
    fs::remove_file(repo.root.join("lib/gone.txt")).unwrap();
    repo.write("lib/kept.txt", "after\n");
    repo.write("other.txt", "after\n");
    repo.git(&["init", "-q", "lib"]);

    let report =
        checkpoint::restore(&repo.registry, &repo.path(), &target, true, &repo.ws).unwrap();
    assert!(report.restored);
    assert_eq!(repo.read("other.txt"), "before\n");
    assert_eq!(repo.read("lib/kept.txt"), "after\n");
    assert!(!repo.exists("lib/gone.txt"));
    assert_eq!(report.unstable_paths, ["lib"]);
    let mut kept: Vec<_> = report
        .skipped
        .iter()
        .map(|s| (&*s.path, &*s.reason))
        .collect();
    kept.sort_unstable();
    assert_eq!(
        kept,
        [
            ("lib/gone.txt", "nested-repository"),
            ("lib/kept.txt", "nested-repository")
        ]
    );
}

#[test]
fn a_forced_restore_protects_more_nested_repositories_than_it_reports() {
    let repo = TestRepo::new();
    let names: Vec<String> = (0..=50).map(|i| format!("lib{i:02}")).collect();
    for name in &names {
        repo.write(&format!("{name}/gone.txt"), "before\n");
    }
    let target = first_turn(&repo);
    for name in &names {
        fs::remove_file(repo.root.join(name).join("gone.txt")).unwrap();
    }
    for name in &names {
        repo.git(&["init", "-q", name]);
    }

    let report =
        checkpoint::restore(&repo.registry, &repo.path(), &target, true, &repo.ws).unwrap();
    assert!(report.restored);
    assert_eq!(report.unstable_paths.len(), 50);
    assert_eq!((report.written, report.skipped.len()), (0, 51));
    for name in &names {
        assert!(!repo.exists(&format!("{name}/gone.txt")), "{name}");
    }
}

#[test]
fn a_forced_restore_never_deletes_what_the_checkpoint_left_out() {
    let repo = TestRepo::new();
    repo.write("lib/work.txt", "work\n");
    repo.git(&["init", "-q", "lib"]);
    let target = first_turn(&repo);
    fs::remove_dir_all(repo.root.join("lib/.git")).unwrap();
    repo.write("later.txt", "later\n");

    let force = |from: &str| {
        checkpoint::restore(&repo.registry, &repo.path(), from, true, &repo.ws).unwrap()
    };
    let report = force(&target);
    assert_eq!(repo.read("lib/work.txt"), "work\n");
    assert!(!repo.exists("later.txt"));
    assert_eq!(report.skipped.len(), 1);
    assert_eq!(report.skipped[0].path, "lib/work.txt");
    assert_eq!(report.skipped[0].reason, "not-in-checkpoint");

    // The way back leaves things out just as openly.
    repo.git(&["init", "-q", "lib"]);
    let safety = force(&target).safety.unwrap().ref_name;
    fs::remove_dir_all(repo.root.join("lib/.git")).unwrap();
    force(&safety);
    assert_eq!(repo.read("lib/work.txt"), "work\n");
}

#[test]
fn restoring_a_renamed_directory_keeps_an_ignored_file_at_its_old_name() {
    let repo = TestRepo::new();
    repo.write("notes/one.txt", "first\n");
    repo.commit_all("notes");
    repo.write(".gitignore", "/notes\n");
    let first = first_turn(&repo);
    repo.git(&["mv", "notes", "archive"]);
    repo.write("notes", "local output\n");
    assert_eq!(repo.git(&["check-ignore", "notes"]).trim(), "notes");
    let second = checkpoint::create(&repo.registry, &repo.path(), "notes", 2, &repo.ws).unwrap();

    let restore =
        |to: &str| checkpoint::restore(&repo.registry, &repo.path(), to, false, &repo.ws).unwrap();
    let report = restore(&first);
    assert!(report.restored && report.index_synced, "{report:?}");
    assert!(
        repo.root.join("notes").is_file(),
        "restore replaced the ignored file"
    );
    assert_eq!(repo.read("notes"), "local output\n");
    assert_eq!(report.skipped.len(), 1);
    assert_eq!(report.skipped[0].path, "notes/one.txt");
    assert_eq!(report.skipped[0].reason, "ignored-file-in-the-way");
    assert!(restore(&second.info.ref_name).restored);
    assert_eq!(repo.read("archive/one.txt"), "first\n");
    assert_eq!(repo.read("notes"), "local output\n");
}

#[test]
fn a_restore_that_left_paths_alone_does_not_count_them_as_changes() {
    let repo = TestRepo::new();
    repo.write("lib/work.txt", "work\n");
    repo.git(&["init", "-q", "lib"]);
    let first = first_turn(&repo);
    fs::remove_dir_all(repo.root.join("lib/.git")).unwrap();
    let second = checkpoint::create(&repo.registry, &repo.path(), "notes", 2, &repo.ws)
        .unwrap()
        .info
        .ref_name;
    let restore =
        |to: &str| checkpoint::restore(&repo.registry, &repo.path(), to, false, &repo.ws).unwrap();
    assert_eq!(restore(&first).skipped.len(), 1);
    assert!(restore(&second).restored);
    assert!(restore(&first).restored);
    repo.write("lib/work.txt", "edited\n");
    assert_eq!(restore(&second).dirty[0].path, "lib/work.txt");
}

#[test]
fn a_checkpoint_without_the_record_still_restores() {
    let repo = TestRepo::new();
    let target = first_turn(&repo);
    let subject = repo.git(&["log", "-1", "--format=%B", &target]);
    let old = repo.git(&[
        "commit-tree",
        &format!("{target}^{{tree}}"),
        "-m",
        subject.trim(),
    ]);
    repo.git(&["update-ref", &target, old.trim()]);
    repo.write("later.txt", "later\n");
    let report =
        checkpoint::restore(&repo.registry, &repo.path(), &target, true, &repo.ws).unwrap();
    assert!(report.restored && report.skipped.is_empty());
    assert!(!repo.exists("later.txt"));
}
