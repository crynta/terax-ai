use super::*;
use crate::modules::git::testutil::TestRepo;

type Event = (String, Vec<&'static str>);
type WatchAction = Box<dyn FnOnce() + Send>;

#[derive(Clone, Default)]
pub(super) struct FakeHost {
    watched: Arc<Mutex<BTreeSet<PathBuf>>>,
    events: Arc<Mutex<Vec<Event>>>,
    before_watch: Arc<Mutex<Option<WatchAction>>>,
    refuse: Arc<std::sync::atomic::AtomicBool>,
    coverage_checks: Arc<std::sync::atomic::AtomicUsize>,
    release_batches: Arc<std::sync::atomic::AtomicUsize>,
}

impl Host for FakeHost {
    fn covers(&self, dir: &Path) -> bool {
        self.coverage_checks
            .fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        self.watched.lock().unwrap().contains(dir)
    }

    fn watch(&self, dirs: Vec<PathBuf>) -> std::result::Result<bool, String> {
        if self.refuse.load(std::sync::atomic::Ordering::Relaxed) {
            return Err("unavailable".into());
        }
        if let Some(action) = self.before_watch.lock().unwrap().take() {
            action();
        }
        self.watched.lock().unwrap().extend(dirs);
        Ok(true)
    }

    fn unwatch(&self, dirs: &[PathBuf]) {
        if !dirs.is_empty() {
            self.release_batches
                .fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        }
        let mut watched = self.watched.lock().unwrap();
        for dir in dirs {
            watched.remove(dir);
        }
    }

    fn emit(&self, payload: ChangedPayload) {
        self.events
            .lock()
            .unwrap()
            .push((payload.repo, payload.kinds));
    }
}

pub(super) fn engine_for(repo: &TestRepo) -> (Engine<FakeHost>, FakeHost, String, Layout) {
    let host = FakeHost::default();
    let engine = Engine {
        host: host.clone(),
        repos: HashMap::new(),
        rescans: 0,
        resyncs: 0,
    };
    let resolved = open_worktree(&repo.registry, &repo.path(), &repo.ws).unwrap();
    let layout = layout_for(&resolved).unwrap();
    (engine, host, resolved.git_path, layout)
}

pub(super) fn touched(dirs: &[&str]) -> Updates {
    Updates {
        paths: dirs.iter().map(|d| d.to_string()).collect(),
        ..Updates::default()
    }
}

fn replaced(dirs: &[&str], uncovered: &Path) -> Updates {
    let mut updates = touched(dirs);
    for &dir in dirs {
        let status = if Path::new(dir) == uncovered {
            Replacement::Uncovered
        } else {
            Replacement::Watching
        };
        updates.replacements.insert(dir.to_string(), status);
    }
    updates
}

pub(super) fn events(host: &FakeHost) -> Vec<Vec<&'static str>> {
    std::mem::take(&mut *host.events.lock().unwrap())
        .into_iter()
        .map(|(_, kinds)| kinds)
        .collect()
}

#[test]
fn subscribing_watches_the_tree_git_dirs_and_refs_and_unsubscribing_releases_everything() {
    let repo = TestRepo::new();
    repo.write(".gitignore", "node_modules/\n");
    repo.write("src/lib/mod.rs", "x\n");
    repo.write("node_modules/pkg/index.js", "x\n");
    repo.commit_all("tree");
    repo.git(&["branch", "feature/deep"]);

    let (mut engine, host, key, layout) = engine_for(&repo);
    let info = engine.subscribe(key.clone(), layout.clone());
    assert!(info.watching && !info.truncated);
    let watched = host.watched.lock().unwrap().clone();
    let has = |path: PathBuf| watched.contains(&path);
    assert!(has(repo.root.clone()));
    assert!(has(repo.root.join("src/lib")));
    assert!(has(repo.root.join(".git")));
    assert!(has(repo.root.join(".git/refs/heads")));
    assert!(has(repo.root.join(".git/refs/heads/feature")));
    assert!(
        !has(repo.root.join("node_modules")),
        "ignored directories cost nothing"
    );
    assert!(!has(repo.root.join(".git/objects")));
    assert_eq!(info.watched_dirs as usize, watched.len());

    engine.subscribe(key.clone(), layout);
    assert_eq!(engine.unsubscribe(&key), 1, "still subscribed once");
    assert!(!host.watched.lock().unwrap().is_empty());
    assert_eq!(engine.unsubscribe(&key), 0);
    assert!(
        host.watched.lock().unwrap().is_empty(),
        "no subscribers, no OS watches"
    );
}

#[test]
fn disjoint_directory_removals_release_the_backend_once() {
    let repo = TestRepo::new();
    let mut updates = Updates::default();
    for i in 0..=MAX_RESCANS_PER_FLUSH {
        let path = repo.root.join(format!("dir{i}"));
        std::fs::create_dir(&path).unwrap();
        updates.paths.insert(to_canon(&path));
        updates
            .replacements
            .insert(to_canon(&path), Replacement::Removed);
    }
    let (mut engine, host, key, layout) = engine_for(&repo);
    let before = engine.subscribe(key.clone(), layout.clone());
    for path in &updates.paths {
        std::fs::remove_dir(path).unwrap();
    }
    engine.flush(updates);
    assert_eq!(events(&host), [vec!["worktree"]]);
    let after = engine.subscribe(key, layout);
    assert_eq!(
        before.watched_dirs - after.watched_dirs,
        MAX_RESCANS_PER_FLUSH as u32 + 1
    );
    assert_eq!(
        host.release_batches
            .load(std::sync::atomic::Ordering::Relaxed),
        1
    );
    assert_eq!(engine.resyncs, 0);
}

#[test]
fn replacing_a_large_subtree_confines_discovery_and_preserves_partial_coverage() {
    let repo = TestRepo::new();
    let root = repo.root.join("src");
    let mut keys = vec![to_canon(&root)];
    for i in 0..MAX_RESCANS_PER_FLUSH {
        let child = root.join(format!("dir{i}"));
        std::fs::create_dir_all(&child).unwrap();
        keys.push(to_canon(child));
    }
    let (mut engine, host, key, layout) = engine_for(&repo);
    assert!(!engine.subscribe(key.clone(), layout.clone()).truncated);
    let uncovered = root.join("dir1");
    assert!(host.watched.lock().unwrap().remove(&uncovered));
    let new = root.join("dir2/new/deep");
    std::fs::create_dir_all(&new).unwrap();
    let outside = repo.root.join("unrelated");
    std::fs::create_dir(&outside).unwrap();
    let dirs: Vec<_> = keys.iter().map(String::as_str).collect();
    engine.flush(replaced(&dirs, &uncovered));
    assert_eq!(events(&host), [vec!["worktree"]]);
    assert_eq!(engine.resyncs, 0);
    let watched = host.watched.lock().unwrap();
    assert!(watched.contains(&new));
    assert!(!watched.contains(&outside));
    drop(watched);
    assert!(engine.subscribe(key, layout).truncated);
    assert!(engine.editor_saved(&uncovered));
}

#[test]
fn explorer_replacements_only_reactivate_visible_worktree_directories() {
    let repo = TestRepo::new();
    repo.write(".gitignore", "ignored/\n");
    repo.write("ignored/file", "ignored\n");
    repo.write("src/file", "tracked\n");
    let (mut engine, host, key, layout) = engine_for(&repo);
    assert!(!engine.subscribe(key.clone(), layout.clone()).truncated);
    let ignored = to_canon(repo.root.join("ignored"));
    let visible = to_canon(repo.root.join("src"));
    let replace = |dir: &str, state| Updates {
        paths: HashSet::from([dir.to_owned()]),
        replacements: HashMap::from([(dir.to_owned(), state)]),
    };
    engine.flush(replace(&ignored, Replacement::Uncovered));
    assert!(events(&host).is_empty());
    assert!(!engine.subscribe(key, layout).truncated);
    for restoration in [Replacement::Watching, Replacement::Recheck] {
        std::fs::remove_dir_all(&visible).unwrap();
        engine.flush(replace(&visible, Replacement::Removed));
        assert_eq!(events(&host), [vec!["worktree"]]);
        assert!(!host.watched.lock().unwrap().contains(Path::new(&visible)));
        repo.write("src/new/file", "restored\n");
        engine.flush(replace(&visible, restoration));
        assert_eq!(events(&host), [vec!["worktree"]]);
        assert!(host
            .watched
            .lock()
            .unwrap()
            .contains(&repo.root.join("src/new")));
    }
}

#[test]
fn nested_restorations_only_spend_the_remaining_watch_budget_once() {
    let repo = TestRepo::new();
    let (mut engine, host, key, layout) = engine_for(&repo);
    assert!(!engine.subscribe(key.clone(), layout.clone()).truncated);
    let dirs = &mut engine.repos.get_mut(&key).unwrap().worktree_dirs;
    for i in dirs.len()..(MAX_WORKTREE_DIRS - 3) {
        dirs.insert(repo.root.join(format!("unchanged-{i}")));
    }
    repo.write("a/b/c/file", "restored\n");
    let mut updates = Updates::default();
    for rel in ["a", "a/b"] {
        let dir = to_canon(repo.root.join(rel));
        updates.paths.insert(dir.clone());
        updates.replacements.insert(dir, Replacement::Watching);
    }
    engine.flush(updates);
    assert!(host
        .watched
        .lock()
        .unwrap()
        .contains(&repo.root.join("a/b/c")));
    assert_eq!(events(&host), [vec!["worktree"]]);
    assert!(!engine.subscribe(key, layout).truncated);
}

#[test]
fn rediscovering_one_child_does_not_consume_a_siblings_pending_removal() {
    let repo = TestRepo::new();
    repo.write(".gitignore", "ignored/\n");
    repo.write("ignored/file", "ignored\n");
    repo.write("tracked/file", "before\n");
    repo.commit_all("tracked sibling");
    let (mut engine, host, key, layout) = engine_for(&repo);
    assert!(engine.subscribe(key, layout).watching);
    let sibling = repo.root.join("tracked");
    std::fs::remove_dir_all(&sibling).unwrap();
    let send = |dir: &Path, state| Updates {
        paths: HashSet::from([to_canon(dir)]),
        replacements: HashMap::from([(to_canon(dir), state)]),
    };
    engine.flush(send(&repo.root.join("ignored"), Replacement::Watching));
    assert!(events(&host).is_empty());
    assert!(host.watched.lock().unwrap().contains(&sibling));
    engine.flush(send(&sibling, Replacement::Removed));
    assert_eq!(events(&host), [vec!["worktree"]]);
    assert!(!host.watched.lock().unwrap().contains(&sibling));
}

#[test]
fn ordinary_edits_do_not_rebuild_watch_coverage() {
    let repo = TestRepo::new();
    repo.write("src/file", "before\n");
    let (mut engine, host, key, layout) = engine_for(&repo);
    assert!(engine.subscribe(key, layout).watching);
    let dir = to_canon(repo.root.join("src"));
    engine.flush(touched(&[&dir]));
    assert_eq!(events(&host), [vec!["worktree"]]);
    assert_eq!(
        host.coverage_checks
            .load(std::sync::atomic::Ordering::Relaxed),
        0
    );
}

#[test]
fn losing_coverage_after_replacement_keeps_editor_saves_live() {
    let repo = TestRepo::new();
    repo.write("src/file", "before\n");
    let (mut engine, host, key, layout) = engine_for(&repo);
    assert!(!engine.subscribe(key.clone(), layout.clone()).truncated);
    let dir = repo.root.join("src");
    assert!(host.watched.lock().unwrap().remove(&dir));
    engine.flush(replaced(&[&to_canon(&dir)], &dir));
    assert!(engine.subscribe(key, layout).truncated);
    assert!(engine.editor_saved(&dir));
}

#[cfg(unix)]
#[test]
fn a_replaced_directory_link_is_removed_from_the_worktree_watch() {
    let repo = TestRepo::new();
    repo.write("src/deep/file", "before\n");
    let (mut engine, host, key, layout) = engine_for(&repo);
    assert!(engine.subscribe(key, layout.clone()).watching);
    let (other, outside) = crate::modules::git::testutil::scratch();
    let dir = repo.root.join("src");
    std::fs::rename(&dir, outside.join("moved")).unwrap();
    std::os::unix::fs::symlink(other.path(), &dir).unwrap();
    engine.flush(touched(&[&layout.root]));
    assert!(!host
        .watched
        .lock()
        .unwrap()
        .iter()
        .any(|path| path.starts_with(&dir)));
    engine.flush(touched(&[&to_canon(&dir)]));
    assert_eq!(events(&host), [vec!["worktree"]]);
}

#[test]
fn watch_setup_includes_folders_created_before_the_backend_is_ready() {
    let repo = TestRepo::new();
    repo.write("src/a.txt", "a\n");
    let (mut engine, host, key, layout) = engine_for(&repo);
    let path = repo.root.join("src/new");
    let added = path.clone();
    *host.before_watch.lock().unwrap() =
        Some(Box::new(move || std::fs::create_dir(added).unwrap()));
    assert!(engine.subscribe(key.clone(), layout).watching);
    assert!(host.watched.lock().unwrap().contains(&path));
    assert!(events(&host).is_empty());
    repo.write("src/new/b.txt", "b\n");
    engine.flush(touched(&[&to_canon(path)]));
    assert_eq!(events(&host), vec![vec!["worktree"]]);
    engine.unsubscribe(&key);
    assert!(host.watched.lock().unwrap().is_empty());
}

#[test]
fn watch_setup_includes_branch_namespaces_created_during_registration() {
    let repo = Arc::new(TestRepo::new());
    repo.git(&["commit", "-q", "--allow-empty", "-m", "second"]);
    let (mut engine, host, key, layout) = engine_for(&repo);
    let namespace = repo.root.join(".git/refs/heads/feature");
    let during = repo.clone();
    *host.before_watch.lock().unwrap() = Some(Box::new(move || {
        during.git(&["switch", "-c", "feature/topic"]);
    }));
    let info = engine.subscribe(key.clone(), layout);
    assert!(info.watching && !info.truncated);
    assert!(host.watched.lock().unwrap().contains(&namespace));
    assert!(events(&host).is_empty());
    repo.git(&["update-ref", "HEAD", "HEAD^"]);
    engine.flush(touched(&[&to_canon(namespace)]));
    assert_eq!(events(&host), vec![vec!["head", "refs"]]);
    engine.unsubscribe(&key);
    assert!(host.watched.lock().unwrap().is_empty());
}

#[test]
fn watch_setup_uses_the_tip_visible_at_registration_completion() {
    let repo = Arc::new(TestRepo::new());
    repo.git(&["commit", "-q", "--allow-empty", "-m", "second"]);
    let tip = repo.git(&["rev-parse", "HEAD"]);
    let (mut engine, host, key, layout) = engine_for(&repo);
    let during = repo.clone();
    *host.before_watch.lock().unwrap() = Some(Box::new(move || {
        during.git(&["update-ref", "HEAD", "HEAD^"]);
    }));
    assert!(engine.subscribe(key, layout.clone()).watching);
    repo.git(&["update-ref", "HEAD", tip.trim()]);
    engine.flush(touched(&[&format!("{}/refs/heads", layout.common_dir)]));
    assert_eq!(events(&host), vec![vec!["head", "refs"]]);
}

#[test]
fn watch_setup_reports_coverage_lost_after_a_new_folder_appears() {
    let repo = TestRepo::new();
    let (mut engine, host, key, layout) = engine_for(&repo);
    assert!(!engine.subscribe(key.clone(), layout.clone()).truncated);
    repo.write("new/a", "a\n");
    host.refuse
        .store(true, std::sync::atomic::Ordering::Relaxed);
    engine.flush(touched(&[&layout.root]));
    assert!(engine.subscribe(key, layout).truncated);
}

#[test]
fn watch_setup_refreshes_a_staged_rename_after_commit_and_after_undo() {
    let repo = TestRepo::new();
    repo.write("before.txt", "original\n");
    repo.commit_all("before");
    let read = |previous| {
        crate::modules::git::operations::diff_content(
            &repo.registry,
            &repo.path(),
            "after.txt",
            true,
            previous,
            &repo.ws,
        )
        .unwrap()
    };
    let hint = Some("before.txt");
    repo.git(&["mv", "before.txt", "after.txt"]);
    let staged = read(hint);
    assert_eq!(staged.original_content, "original\n");
    assert_eq!(staged.modified_content, staged.original_content);
    assert!(staged.fallback_patch.contains("rename from before.txt"));
    assert!(staged.fallback_patch.contains("rename to after.txt"));
    repo.git(&["restore", "--staged", "--", "before.txt"]);
    let added = read(hint);
    assert!(added.original_content.is_empty());
    assert_eq!(added.modified_content, "original\n");
    assert!(added.fallback_patch.contains("new file mode"));
    assert!(read(None).original_content.is_empty());
    repo.git(&["add", "-u", "--", "before.txt"]);
    let renamed = read(None);
    assert_eq!(renamed.original_content, "original\n");
    assert!(renamed.fallback_patch.contains("rename from before.txt"));
    assert_eq!(read(hint).original_content, "original\n");
    repo.write("after.txt", "unrelated replacement\n");
    repo.git(&["add", "after.txt"]);
    assert!(read(hint).original_content.is_empty());
    repo.commit_all("rename");
    let clean = read(hint);
    assert_eq!(clean.original_content, clean.modified_content);
    repo.git(&["mv", "after.txt", "before.txt"]);
    repo.commit_all("back");
    let undone = read(hint);
    assert_eq!(undone.original_content, undone.modified_content);
}

#[test]
fn an_unreadable_status_entry_does_not_hide_a_staged_addition_or_rename() {
    use crate::modules::git::testutil::git_command;
    use std::io::Write;
    use std::process::Stdio;

    let repo = TestRepo::new();
    repo.write("before", "original\n");
    repo.commit_all("before rename");
    repo.git(&["mv", "before", "renamed"]);
    repo.write("added", "new file\n");
    repo.git(&["add", "added"]);

    // Git can store names that the host file system rejects.
    let blob = repo.git(&["rev-parse", "HEAD:README.md"]);
    let mut index = git_command(&repo.root, &["update-index", "-z", "--index-info"])
        .stdin(Stdio::piped())
        .spawn()
        .unwrap();
    let mut input = index.stdin.take().unwrap();
    write!(input, "100644 {}\t", blob.trim()).unwrap();
    input.write_all(b"other-\xff\0").unwrap();
    drop(input);
    assert!(index.wait().unwrap().success());
    let status = git_command(&repo.root, &["status", "--porcelain=v2", "-z"])
        .output()
        .unwrap();
    assert!(status.status.success());
    assert!(status.stdout.contains(&0xff));

    let preview = |name, hint| {
        crate::modules::git::operations::diff_content(
            &repo.registry,
            &repo.path(),
            name,
            true,
            hint,
            &repo.ws,
        )
        .unwrap()
    };
    let added = preview("added", None);
    assert!(added.original_content.is_empty());
    assert_eq!(added.modified_content, "new file\n");
    assert!(added.fallback_patch.contains("new file mode"));

    let renamed = preview("renamed", Some("README.md"));
    assert_eq!(renamed.original_content, "original\n");
    assert_eq!(renamed.modified_content, renamed.original_content);
    assert!(renamed.fallback_patch.contains("rename from before"));
}

#[test]
fn staged_previews_follow_the_copy_and_rename_policy_of_status() {
    let repo = TestRepo::new();
    let preview = |name, hint| {
        crate::modules::git::operations::diff_content(
            &repo.registry,
            &repo.path(),
            name,
            true,
            hint,
            &repo.ws,
        )
        .unwrap()
    };
    repo.git(&["config", "status.renames", "copies"]);
    repo.write("before", "original\n");
    repo.commit_all("before copy");
    repo.write("after", "original\n");
    repo.write("before", "different\n");
    repo.git(&["add", "--", "before", "after"]);
    let copied = preview("after", Some("before"));
    assert_eq!(copied.original_content, "original\n");
    assert!(copied.fallback_patch.contains("copy from before"));
    assert!(!copied.fallback_patch.contains("different"));
    for i in 0..3 {
        repo.write(&format!("old{i}"), &format!("{i}\n").repeat(100));
    }
    repo.commit_all("before renames");
    repo.git(&["config", "diff.renameLimit", "1"]);
    repo.git(&["config", "status.renameLimit", "100"]);
    for i in 0..3 {
        repo.git(&["mv", &format!("old{i}"), &format!("new{i}")]);
        repo.write(&format!("new{i}"), &(format!("{i}\n").repeat(100) + "x\n"));
    }
    repo.git(&["add", "-u"]);
    let renamed = preview("new0", None);
    assert_eq!(renamed.original_content, "0\n".repeat(100));
    assert!(renamed.fallback_patch.contains("rename from old0"));
}

#[test]
fn editor_saves_cover_ignored_tracked_files_without_watching_build_output() {
    let repo = TestRepo::new();
    repo.write("build/tracked.ts", "old\n");
    repo.write("src/app.ts", "old\n");
    repo.commit_all("tracked");
    repo.write(".gitignore", "build/\n");
    repo.commit_all("ignore generated output");
    let other = TestRepo::new();
    let (mut engine, host, key, layout) = engine_for(&repo);
    let (_, _, other_key, other_layout) = engine_for(&other);
    assert!(!engine.subscribe(key.clone(), layout).truncated);
    engine.subscribe(other_key, other_layout);

    let build = repo.root.join("build");
    assert!(!host.watched.lock().unwrap().contains(&build));
    engine.flush(touched(&[&to_canon(&build)]));
    assert!(events(&host).is_empty());
    repo.write("build/tracked.ts", "new\n");
    assert!(engine.editor_saved(&build));
    assert!(engine.editor_saved(&build));
    engine.flush(Updates::default());
    assert_eq!(
        *host.events.lock().unwrap(),
        vec![(key.clone(), vec!["worktree"])]
    );
    events(&host);
    assert_eq!(engine.rescans, 0);
    assert!(!engine.editor_saved(&repo.root.join("src")));
    assert!(!engine.editor_saved(&repo.root.join(".git")));
    engine.flush(Updates::default());
    assert!(events(&host).is_empty());
    engine.repos.get_mut(&key).unwrap().truncated = true;
    assert!(!engine.editor_saved(&repo.root.join("src")));
    engine.flush(Updates::default());
    assert!(events(&host).is_empty());
    engine.flush(touched(&[&to_canon(repo.root.join("src"))]));
    assert_eq!(events(&host), vec![vec!["worktree"]]);
    host.watched.lock().unwrap().remove(&repo.root.join("src"));
    assert!(engine.editor_saved(&repo.root.join("src")));
    engine.flush(Updates::default());
    assert_eq!(events(&host), vec![vec!["worktree"]]);
    engine.unsubscribe(&key);
    assert!(!engine.editor_saved(&build));
}

#[test]
fn committing_reports_head_index_and_refs_once() {
    let repo = TestRepo::new();
    let (mut engine, host, key, layout) = engine_for(&repo);
    engine.subscribe(key, layout.clone());

    repo.write("a.txt", "a\n");
    repo.commit_all("second");
    let heads = format!("{}/refs/heads", layout.common_dir);
    engine.flush(touched(&[&layout.git_dir, &heads]));
    assert_eq!(events(&host), vec![vec!["head", "index", "refs"]]);

    engine.flush(touched(&[&layout.git_dir]));
    assert!(
        events(&host).is_empty(),
        "nothing moved since the last report"
    );
}

#[test]
fn a_refs_only_change_can_move_the_checked_out_branch_tip() {
    let repo = TestRepo::new();
    repo.write("a.txt", "a\n");
    repo.commit_all("second");
    let (mut engine, host, key, layout) = engine_for(&repo);
    engine.subscribe(key, layout.clone());
    let heads = format!("{}/refs/heads", layout.common_dir);
    repo.git(&["update-ref", "HEAD", "HEAD^"]);
    engine.flush(touched(&[&heads]));
    assert_eq!(events(&host), vec![vec!["head", "refs"]]);
    engine.flush(touched(&[&layout.git_dir]));
    assert!(events(&host).is_empty());
}

#[test]
fn staging_alone_reports_only_the_index_and_noise_in_git_reports_nothing() {
    let repo = TestRepo::new();
    let (mut engine, host, key, layout) = engine_for(&repo);
    engine.subscribe(key, layout.clone());

    repo.write("a.txt", "a\n");
    repo.git(&["add", "a.txt"]);
    engine.flush(touched(&[&layout.git_dir]));
    assert_eq!(events(&host), vec![vec!["index"]]);

    std::fs::write(repo.root.join(".git/FETCH_HEAD"), "").unwrap();
    engine.flush(touched(&[&layout.git_dir]));
    assert!(events(&host).is_empty());
    engine.flush(touched(&[&format!("{}/objects/ab", layout.common_dir)]));
    assert!(events(&host).is_empty(), "object writes are not reported");
}

#[test]
fn worktree_edits_report_worktree_and_new_directories_are_picked_up() {
    let repo = TestRepo::new();
    repo.write(".gitignore", "node_modules/\n");
    repo.write("src/a.rs", "a\n");
    repo.commit_all("base");
    let (mut engine, host, key, layout) = engine_for(&repo);
    engine.subscribe(key, layout.clone());

    let src = repo.root.join("src");
    std::fs::create_dir_all(src.join("new/inner")).unwrap();
    std::fs::create_dir_all(src.join("node_modules/pkg")).unwrap();
    repo.write("src/new/inner/file.rs", "x\n");
    engine.flush(touched(&[&to_canon(&src)]));
    assert_eq!(events(&host), vec![vec!["worktree"]]);
    let watched = host.watched.lock().unwrap().clone();
    assert!(watched.contains(&src.join("new")));
    assert!(watched.contains(&src.join("new/inner")));
    assert!(!watched.contains(&src.join("node_modules")));

    std::fs::remove_dir_all(src.join("new")).unwrap();
    engine.flush(touched(&[&to_canon(&src)]));
    let watched = host.watched.lock().unwrap().clone();
    assert!(!watched.contains(&src.join("new")));
    assert!(!watched.contains(&src.join("new/inner")));
    assert!(watched.contains(&src));
}

#[test]
fn a_linked_worktree_watches_the_shared_refs_and_its_own_head() {
    let repo = TestRepo::new();
    let (_scratch_keep, scratch_root) = crate::modules::git::testutil::scratch();
    let linked = scratch_root.join("wt");
    repo.git(&[
        "worktree",
        "add",
        "-q",
        "-b",
        "task",
        &linked.to_string_lossy(),
    ]);
    repo.registry.authorize(&linked).unwrap();

    let host = FakeHost::default();
    let mut engine = Engine {
        host: host.clone(),
        repos: HashMap::new(),
        rescans: 0,
        resyncs: 0,
    };
    let resolved = open_worktree(&repo.registry, &linked.to_string_lossy(), &repo.ws).unwrap();
    let layout = layout_for(&resolved).unwrap();
    assert_ne!(layout.git_dir, layout.common_dir);
    engine.subscribe(resolved.git_path.clone(), layout.clone());
    let watched = host.watched.lock().unwrap().clone();
    assert!(watched.contains(&PathBuf::from(&layout.git_dir)));
    assert!(watched.contains(&PathBuf::from(&layout.common_dir)));
    assert!(watched.contains(&PathBuf::from(&layout.common_dir).join("refs/heads")));
    assert!(watched.contains(&linked));

    crate::modules::git::testutil::git_in(
        &linked,
        &["commit", "-q", "--allow-empty", "-m", "in task"],
    );
    let heads = format!("{}/refs/heads", layout.common_dir);
    engine.flush(touched(&[&layout.git_dir, &heads]));
    let reported = events(&host);
    assert_eq!(reported.len(), 1);
    assert!(reported[0].contains(&"head") && reported[0].contains(&"refs"));
}

#[derive(Default)]
struct LinkLog {
    messages: Mutex<Vec<String>>,
    retired: std::sync::atomic::AtomicBool,
    sent_after_retire: std::sync::atomic::AtomicU32,
    dead: std::sync::atomic::AtomicBool,
}

#[derive(Clone)]
struct FakeLink(Arc<LinkLog>);

impl Link for FakeLink {
    fn send(&self, msg: Msg) -> bool {
        use std::sync::atomic::Ordering::SeqCst;
        if self.0.dead.load(SeqCst) {
            return false;
        }
        if self.0.retired.load(SeqCst) {
            self.0.sent_after_retire.fetch_add(1, SeqCst);
        }
        let text = match msg {
            Msg::Subscribe { repo, .. } => format!("subscribe {repo}"),
            Msg::Unsubscribe { repo } => format!("unsubscribe {repo}"),
            Msg::Touched(..) => "touched".to_string(),
            Msg::EditorSaved(_) => "editor save".to_string(),
            Msg::Shutdown => "shutdown".to_string(),
        };
        self.0.messages.lock().unwrap().push(text);
        true
    }

    fn retire(self) {
        self.0
            .retired
            .store(true, std::sync::atomic::Ordering::SeqCst);
    }
}

fn lay() -> Layout {
    Layout {
        root: "/r".into(),
        git_dir: "/r/.git".into(),
        common_dir: "/r/.git".into(),
    }
}

fn attach(inner: &mut Inner<FakeLink>, key: &str, started: &mut Vec<FakeLink>) {
    inner
        .attach(key.to_string(), lay(), || {
            let link = FakeLink(Arc::new(LinkLog::default()));
            started.push(link.clone());
            Ok(link)
        })
        .unwrap();
}

#[test]
fn the_worker_lives_exactly_as_long_as_somebody_is_subscribed() {
    let mut inner = Inner::<FakeLink>::default();
    let mut started = Vec::new();
    attach(&mut inner, "/a", &mut started);
    attach(&mut inner, "/a", &mut started);
    attach(&mut inner, "/b", &mut started);
    assert_eq!(started.len(), 1, "one worker serves every repository");

    inner.release("/a");
    inner.release("/b");
    assert!(!started[0]
        .0
        .retired
        .load(std::sync::atomic::Ordering::SeqCst));
    inner.release("/a");
    assert!(started[0]
        .0
        .retired
        .load(std::sync::atomic::Ordering::SeqCst));
    assert!(inner.link.is_none() && inner.counts.is_empty());
}

#[test]
fn releasing_an_unknown_key_never_shuts_anything_down() {
    let mut inner = Inner::<FakeLink>::default();
    let mut started = Vec::new();
    attach(&mut inner, "/a", &mut started);
    inner.release("/never-subscribed");
    inner.release("/never-subscribed");
    assert!(!started[0]
        .0
        .retired
        .load(std::sync::atomic::Ordering::SeqCst));
    assert_eq!(inner.counts.get("/a"), Some(&1));
    assert_eq!(*started[0].0.messages.lock().unwrap(), vec!["subscribe /a"]);
}

#[test]
fn a_refused_subscriber_is_forgotten_without_telling_the_worker() {
    use std::sync::atomic::Ordering::SeqCst;
    let mut inner = Inner::<FakeLink>::default();
    let mut started = Vec::new();
    attach(&mut inner, "/a", &mut started);
    attach(&mut inner, "/a", &mut started);

    // The second subscription was refused by the worker: an `Unsubscribe`
    // would cancel the first one, which the worker did accept.
    inner.forget("/a");
    let log = &started[0].0;
    assert_eq!(
        *log.messages.lock().unwrap(),
        vec!["subscribe /a", "subscribe /a"],
        "nothing is sent for a subscriber the worker never held"
    );
    assert_eq!(inner.counts.get("/a"), Some(&1));
    assert!(!log.retired.load(SeqCst));

    inner.forget("/never-subscribed");
    assert_eq!(inner.counts.get("/a"), Some(&1));
    assert!(!log.retired.load(SeqCst));

    inner.forget("/a");
    assert!(log.retired.load(SeqCst), "nobody left: the worker goes");
    assert!(inner.link.is_none() && inner.counts.is_empty());
    assert_eq!(log.messages.lock().unwrap().len(), 2);
}

#[test]
fn a_touch_in_a_directory_the_repository_does_not_watch_reports_nothing() {
    let repo = TestRepo::new();
    repo.write(".gitignore", "build/\n");
    repo.write("src/a.rs", "a\n");
    repo.commit_all("base");
    std::fs::create_dir_all(repo.root.join("build/out")).unwrap();
    let (mut engine, host, key, layout) = engine_for(&repo);
    engine.subscribe(key, layout);
    assert!(!host
        .watched
        .lock()
        .unwrap()
        .contains(&repo.root.join("build")));

    // The shared watcher reports every directory anyone watches, such as
    // the explorer's view of an ignored build tree.
    engine.flush(touched(&[
        &to_canon(repo.root.join("build")),
        &to_canon(repo.root.join("build/out")),
    ]));
    assert!(events(&host).is_empty());
    assert_eq!((engine.rescans, engine.resyncs), (0, 0));

    engine.flush(touched(&[&to_canon(repo.root.join("src"))]));
    assert_eq!(events(&host), vec![vec!["worktree"]]);
    assert_eq!(engine.rescans, 1);
}

#[test]
fn a_subscriber_after_the_last_release_gets_a_live_worker_not_the_retired_one() {
    let mut inner = Inner::<FakeLink>::default();
    let mut started = Vec::new();
    attach(&mut inner, "/a", &mut started);
    inner.release("/a");
    attach(&mut inner, "/b", &mut started);
    assert_eq!(started.len(), 2);
    let first = &started[0].0;
    let second = &started[1].0;
    assert!(first.retired.load(std::sync::atomic::Ordering::SeqCst));
    assert_eq!(
        first
            .sent_after_retire
            .load(std::sync::atomic::Ordering::SeqCst),
        0
    );
    assert!(!second.retired.load(std::sync::atomic::Ordering::SeqCst));
    assert_eq!(*second.messages.lock().unwrap(), vec!["subscribe /b"]);
}

#[test]
fn concurrent_subscribers_and_releasers_never_reach_a_retired_worker() {
    let inner = Arc::new(Mutex::new(Inner::<FakeLink>::default()));
    let started: Arc<Mutex<Vec<FakeLink>>> = Arc::new(Mutex::new(Vec::new()));
    let threads: Vec<_> = (0..6)
        .map(|n| {
            let inner = inner.clone();
            let started = started.clone();
            std::thread::spawn(move || {
                let key = format!("/repo-{}", n % 3);
                for _ in 0..300 {
                    inner
                        .lock()
                        .unwrap()
                        .attach(key.clone(), lay(), || {
                            let link = FakeLink(Arc::new(LinkLog::default()));
                            started.lock().unwrap().push(link.clone());
                            Ok(link)
                        })
                        .unwrap();
                    inner.lock().unwrap().release(&key);
                }
            })
        })
        .collect();
    for t in threads {
        t.join().unwrap();
    }
    let inner = inner.lock().unwrap();
    assert!(inner.link.is_none() && inner.counts.is_empty());
    let started = started.lock().unwrap();
    assert!(!started.is_empty());
    for link in started.iter() {
        assert!(link.0.retired.load(std::sync::atomic::Ordering::SeqCst));
        assert_eq!(
            link.0
                .sent_after_retire
                .load(std::sync::atomic::Ordering::SeqCst),
            0
        );
    }
}

#[test]
fn a_dead_worker_is_replaced_and_its_counts_forgotten() {
    let mut inner = Inner::<FakeLink>::default();
    let mut started = Vec::new();
    attach(&mut inner, "/a", &mut started);
    started[0]
        .0
        .dead
        .store(true, std::sync::atomic::Ordering::SeqCst);
    let refused = inner.attach("/b".into(), lay(), || {
        Ok(FakeLink(Arc::new(LinkLog::default())))
    });
    assert!(refused.is_err());
    assert!(inner.link.is_none() && inner.counts.is_empty());
    attach(&mut inner, "/b", &mut started);
    assert_eq!(
        started.len(),
        2,
        "the next subscriber starts a fresh worker"
    );
}

#[test]
fn a_watch_is_released_by_its_key_after_the_worktree_is_gone() {
    let repo = TestRepo::new();
    let (_scratch_keep, scratch_root) = crate::modules::git::testutil::scratch();
    let linked = scratch_root.join("wt");
    repo.git(&[
        "worktree",
        "add",
        "-q",
        "-b",
        "gone",
        &linked.to_string_lossy(),
    ]);
    repo.registry.authorize(&linked).unwrap();

    let host = FakeHost::default();
    let mut engine = Engine {
        host: host.clone(),
        repos: HashMap::new(),
        rescans: 0,
        resyncs: 0,
    };
    let resolved = open_worktree(&repo.registry, &linked.to_string_lossy(), &repo.ws).unwrap();
    let layout = layout_for(&resolved).unwrap();
    let key = resolved.git_path.clone();
    engine.subscribe(key.clone(), layout);
    assert!(!host.watched.lock().unwrap().is_empty());

    // Normal flow: the worktree is removed, then the view unmounts.
    std::fs::remove_dir_all(&linked).unwrap();
    repo.git(&["worktree", "prune"]);
    assert!(open_worktree(&repo.registry, &linked.to_string_lossy(), &repo.ws).is_err());

    assert_eq!(engine.unsubscribe(&key), 0);
    assert!(
        host.watched.lock().unwrap().is_empty(),
        "every registered directory is released without touching git"
    );
}

#[test]
fn a_touch_only_looks_at_its_directory_and_that_directorys_children() {
    let repo = TestRepo::new();
    for dir in ["a/b/c", "a/d", "x/y/z"] {
        std::fs::create_dir_all(repo.root.join(dir)).unwrap();
        repo.write(&format!("{dir}/f.txt"), "x\n");
    }
    repo.commit_all("tree");
    let (mut engine, host, key, layout) = engine_for(&repo);
    engine.subscribe(key, layout);
    let watched =
        |h: &FakeHost, rel: &str| h.watched.lock().unwrap().contains(&repo.root.join(rel));
    assert!(watched(&host, "a/b/c"));

    // Two levels down vanish without their parent being reported.
    std::fs::remove_dir_all(repo.root.join("a/b/c")).unwrap();
    engine.flush(touched(&[&to_canon(&repo.root)]));
    assert!(
        watched(&host, "a/b/c"),
        "a root touch does not stat every descendant"
    );
    assert_eq!(engine.rescans, 1);

    // The parent's own report cleans it up.
    engine.flush(touched(&[&to_canon(repo.root.join("a/b"))]));
    assert!(!watched(&host, "a/b/c"));
    assert!(watched(&host, "a/b"));

    // A removed child takes its whole registered subtree with it.
    std::fs::remove_dir_all(repo.root.join("x")).unwrap();
    engine.flush(touched(&[&to_canon(&repo.root)]));
    assert!(!watched(&host, "x") && !watched(&host, "x/y") && !watched(&host, "x/y/z"));
}

#[test]
fn a_burst_wider_than_the_rescan_budget_is_answered_with_one_resync() {
    let repo = TestRepo::new();
    for i in 0..(MAX_RESCANS_PER_FLUSH + 10) {
        std::fs::create_dir_all(repo.root.join(format!("d{i:03}"))).unwrap();
    }
    let (mut engine, host, key, layout) = engine_for(&repo);
    engine.subscribe(key, layout);
    std::fs::create_dir_all(repo.root.join("brand-new/inner")).unwrap();
    std::fs::remove_dir_all(repo.root.join("d000")).unwrap();

    let dirs: Vec<String> = (1..(MAX_RESCANS_PER_FLUSH + 10))
        .map(|i| to_canon(repo.root.join(format!("d{i:03}"))))
        .collect();
    let refs: Vec<&str> = dirs.iter().map(String::as_str).collect();
    engine.flush(touched(&refs));
    assert_eq!((engine.rescans, engine.resyncs), (0, 1));
    let watched = host.watched.lock().unwrap().clone();
    assert!(watched.contains(&repo.root.join("brand-new/inner")));
    assert!(!watched.contains(&repo.root.join("d000")));
}

fn layout() -> Layout {
    Layout {
        root: "/w/repo".into(),
        git_dir: "/m/.git/worktrees/repo".into(),
        common_dir: "/m/.git".into(),
    }
}

#[test]
fn classifies_git_and_worktree_directories() {
    let l = layout();
    assert_eq!(
        classify(&l, "/m/.git/worktrees/repo"),
        Some(DirKind::GitDir)
    );
    assert_eq!(classify(&l, "/m/.git"), Some(DirKind::CommonDir));
    assert_eq!(classify(&l, "/m/.git/refs"), Some(DirKind::Refs));
    assert_eq!(
        classify(&l, "/m/.git/refs/heads/feature"),
        Some(DirKind::Refs)
    );
    assert_eq!(classify(&l, "/m/.git/objects/ab"), None);
    assert_eq!(classify(&l, "/m/.git/worktrees/repo/logs"), None);
    assert_eq!(classify(&l, "/w/repo"), Some(DirKind::Worktree));
    assert_eq!(classify(&l, "/w/repo/src/deep"), Some(DirKind::Worktree));
    assert_eq!(classify(&l, "/w/repository"), None);
    assert_eq!(classify(&l, "/elsewhere"), None);
}

#[test]
fn main_worktree_layout_has_one_git_directory() {
    let l = Layout {
        root: "/w/repo".into(),
        git_dir: "/w/repo/.git".into(),
        common_dir: "/w/repo/.git".into(),
    };
    assert_eq!(classify(&l, "/w/repo/.git"), Some(DirKind::GitDir));
    assert_eq!(classify(&l, "/w/repo/.git/refs/heads"), Some(DirKind::Refs));
    assert_eq!(classify(&l, "/w/repo/.git/hooks"), None);
    assert_eq!(classify(&l, "/w/repo/src"), Some(DirKind::Worktree));
}

#[test]
fn kinds_list_in_a_stable_order() {
    let kinds = Kinds {
        head: true,
        index: false,
        refs: true,
        worktree: true,
    };
    assert_eq!(kinds.names(), vec!["head", "refs", "worktree"]);
    assert!(Kinds::default().is_empty());
    assert!(!kinds.is_empty());
}

#[test]
fn stamps_report_only_the_files_that_moved() {
    let dir = tempfile::tempdir().unwrap();
    let root = std::fs::canonicalize(dir.path()).unwrap();
    std::fs::write(root.join("HEAD"), "ref: refs/heads/main\n").unwrap();
    std::fs::write(root.join("index"), "i").unwrap();
    let l = Layout {
        root: to_canon(&root),
        git_dir: to_canon(&root),
        common_dir: to_canon(&root),
    };
    let before = Stamps::read(&l);
    assert_eq!(Stamps::read(&l).diff(&before), Kinds::default());

    std::fs::write(root.join("index"), "a different index").unwrap();
    let moved = Stamps::read(&l).diff(&before);
    assert!(moved.index && !moved.head && !moved.refs);

    std::fs::write(root.join("packed-refs"), "# pack-refs\n").unwrap();
    assert!(Stamps::read(&l).diff(&before).refs);
}

#[test]
fn worktree_dirs_skip_ignored_and_git_directories_and_report_the_budget() {
    let dir = tempfile::tempdir().unwrap();
    let root = std::fs::canonicalize(dir.path()).unwrap();
    std::fs::create_dir_all(root.join(".git/objects")).unwrap();
    std::fs::create_dir_all(root.join("src/deep/er")).unwrap();
    std::fs::create_dir_all(root.join("node_modules/pkg")).unwrap();
    std::fs::create_dir_all(root.join("nested/ignored_here")).unwrap();
    std::fs::write(root.join(".gitignore"), "node_modules/\n").unwrap();
    std::fs::write(root.join("nested/.gitignore"), "ignored_here/\n").unwrap();

    let (dirs, truncated) = collect_worktree_dirs(&root, 100);
    assert!(!truncated);
    let rel: BTreeSet<String> = dirs
        .iter()
        .map(|d| {
            d.strip_prefix(&root)
                .unwrap()
                .to_string_lossy()
                .replace('\\', "/")
        })
        .collect();
    for expected in ["", "src", "src/deep", "src/deep/er", "nested"] {
        assert!(rel.contains(expected), "{expected} missing from {rel:?}");
    }
    for unexpected in [
        ".git",
        ".git/objects",
        "node_modules",
        "node_modules/pkg",
        "nested/ignored_here",
    ] {
        assert!(!rel.contains(unexpected), "{unexpected} should be skipped");
    }

    let (limited, cut) = collect_worktree_dirs(&root, 2);
    assert_eq!(limited.len(), 2);
    assert!(cut);
    assert_eq!(limited[0], root, "the root always comes first");
}

#[test]
fn ref_dirs_include_namespaces() {
    let dir = tempfile::tempdir().unwrap();
    let common = dir.path();
    std::fs::create_dir_all(common.join("refs/heads/feature")).unwrap();
    std::fs::create_dir_all(common.join("refs/remotes/origin")).unwrap();
    let (dirs, truncated) = collect_ref_dirs(common, 100);
    assert!(!truncated);
    let rel: BTreeSet<_> = dirs
        .iter()
        .map(|d| {
            d.strip_prefix(common)
                .unwrap()
                .to_string_lossy()
                .replace('\\', "/")
        })
        .collect();
    for expected in [
        "refs",
        "refs/heads",
        "refs/heads/feature",
        "refs/remotes",
        "refs/remotes/origin",
    ] {
        assert!(rel.contains(expected), "{expected}");
    }
    let (limited, truncated) = collect_ref_dirs(common, 2);
    assert_eq!(limited.len(), 2);
    assert!(truncated);
    assert!(!collect_ref_dirs(common, dirs.len()).1);
}
