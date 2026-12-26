use std::path::PathBuf;

use super::diff::FileStatus;
use super::operations;
use super::plumbing::open_worktree;
use super::review::{apply_hunks, ApplyHunksRequest};
use super::review_page::{self, FileRequest, Page, PageProblem, PageScope};
use super::testutil::{canonical_plain, git_in, TestRepo};
use super::turn_marks::{self, freeze, Book, Freeze, GaveUp, Limits, Snap, Turn, LIMITS};
use super::turn_restore::{
    preview, restore, undo, RestoreTo, UndoOutcome, UndoRefusal, UndoRequest,
};
use super::utils::ResolvedGitDirectory;
use crate::modules::workspace::WorkspaceEnv;
use terax_state::review::{ApplyMode, ApplySelection, GitDiffScope};

fn opened(repo: &TestRepo) -> ResolvedGitDirectory {
    open_worktree(&repo.registry, &repo.path(), &repo.ws).unwrap()
}

fn snap(repo: &TestRepo) -> Snap {
    match freeze(&opened(repo), LIMITS).unwrap() {
        Freeze::Taken { snap, .. } => snap,
        Freeze::GaveUp(reason) => panic!("gave up: {reason:?}"),
    }
}

/// A turn that starts now and is still open.
fn begin(repo: &TestRepo) -> u64 {
    let start = snap(repo);
    let head = super::plumbing::head_commit_opt(&opened(repo)).unwrap();
    turn_marks::update(&opened(repo), |book| {
        let id = book.next_id();
        book.turns.push(Turn {
            id,
            agent: "claude".into(),
            started_at: turn_marks::now_ms(),
            start: start.clone(),
            head: head.clone(),
            ..Turn::default()
        });
        id
    })
    .unwrap()
    .1
}

fn end(repo: &TestRepo, id: u64) {
    let snap = snap(repo);
    turn_marks::update(&opened(repo), |book| {
        let turn = book.turns.iter_mut().find(|t| t.id == id).unwrap();
        turn.ended_at = Some(turn_marks::now_ms());
        turn.end = Some(snap.clone());
    })
    .unwrap();
}

fn page(repo: &TestRepo, scope: PageScope) -> Page {
    review_page::page(&repo.registry, &repo.path(), &scope, &repo.ws)
        .map(|(page, _)| page)
        .unwrap()
}

fn names(page: &Page) -> Vec<&str> {
    page.files.iter().map(|f| f.summary.path.as_str()).collect()
}

fn go_back(repo: &TestRepo, id: u64) -> UndoOutcome {
    let to = RestoreTo::BeforeTurn { id };
    let shown = preview(&repo.registry, &repo.path(), to, vec![]).unwrap();
    restore(&repo.registry, &repo.path(), to, Some(&shown.tree), vec![]).unwrap()
}

fn put_back(repo: &TestRepo, outcome: &UndoOutcome) -> UndoOutcome {
    let id = outcome.undo.expect("an undo of the undo");
    let to = RestoreTo::Undo { id };
    restore(&repo.registry, &repo.path(), to, None, vec![]).unwrap()
}

fn undo_in(repo: &TestRepo, page: &Page, path: &str, hunk: Option<String>) -> UndoOutcome {
    let file = page.files.iter().find(|f| f.summary.path == path).unwrap();
    undo(
        &repo.registry,
        &repo.path(),
        &UndoRequest {
            from: page.from.clone(),
            to: page.to.clone(),
            path: path.into(),
            old_path: file.summary.old_path.clone(),
            hunk,
        },
    )
    .unwrap()
}

fn hunks(repo: &TestRepo, page: &Page, path: &str) -> Vec<String> {
    review_page::files(
        &repo.registry,
        &repo.path(),
        &page.from,
        &page.to,
        &[FileRequest {
            path: path.into(),
            old_path: None,
        }],
        true,
    )
    .unwrap()
    .remove(0)
    .hunks
    .into_iter()
    .map(|h| h.id)
    .collect()
}

fn numbered(lines: std::ops::Range<u32>) -> String {
    lines.map(|n| format!("line {n}\n")).collect()
}

#[test]
fn marks_never_show_in_status_logs_or_the_index() {
    let repo = TestRepo::new();
    repo.write("a.txt", "one\n");
    repo.git(&["add", "a.txt"]);
    repo.write("a.txt", "two\n");
    let status = repo.git(&["status", "--porcelain"]);
    let log = repo.git(&["log", "--all", "--format=%H"]);
    let branches = repo.git(&["branch", "-a"]);
    let staged = repo.staged("a.txt");

    let id = begin(&repo);
    repo.write("b.txt", "agent\n");
    end(&repo, id);
    std::fs::remove_file(repo.root.join("b.txt")).unwrap();

    assert_eq!(repo.git(&["status", "--porcelain"]), status);
    assert_eq!(repo.git(&["log", "--all", "--format=%H"]), log);
    assert_eq!(repo.git(&["branch", "-a"]), branches);
    assert_eq!(repo.staged("a.txt"), staged);
    assert_eq!(repo.git(&["stash", "list"]), "");
    assert!(repo.git(&["fsck", "--no-dangling"]).is_empty());
}

#[test]
fn marks_outlive_garbage_collection() {
    let repo = TestRepo::new();
    repo.write("new.txt", "kept only by the mark\n");
    let id = begin(&repo);
    std::fs::remove_file(repo.root.join("new.txt")).unwrap();
    end(&repo, id);
    repo.git(&["reflog", "expire", "--expire=now", "--all"]);
    repo.git(&["gc", "-q", "--prune=now"]);
    let outcome = go_back(&repo, id);
    assert!(outcome.done, "{outcome:?}");
    assert_eq!(repo.read("new.txt"), "kept only by the mark\n");
}

#[test]
fn a_turn_shows_only_what_changed_during_it() {
    let repo = TestRepo::new();
    repo.write("mine.txt", "before the turn\n");
    let id = begin(&repo);
    repo.write("agent.txt", "in the turn\n");
    end(&repo, id);
    repo.write("later.txt", "after the turn\n");

    let turn = page(&repo, PageScope::Turn { id });
    assert_eq!(names(&turn), ["agent.txt"]);
    assert!(!turn.live);
    assert_eq!(
        names(&page(&repo, PageScope::Uncommitted)),
        ["agent.txt", "later.txt", "mine.txt"]
    );
}

#[test]
fn new_starts_over_when_marked_reviewed_and_survives_a_commit() {
    let repo = TestRepo::new();
    repo.write("a.txt", "1\n");
    let first = page(&repo, PageScope::New);
    assert_eq!(names(&first), ["a.txt"]);
    assert_eq!(first.reviewed_at, None);
    review_page::mark_reviewed(&repo.registry, &repo.path(), &first.to, vec![]).unwrap();
    assert!(page(&repo, PageScope::New).files.is_empty());

    repo.commit_all("reviewed");
    assert!(page(&repo, PageScope::New).files.is_empty());
    repo.write("b.txt", "2\n");
    let next = page(&repo, PageScope::New);
    assert_eq!(names(&next), ["b.txt"]);
    assert!(next.reviewed_at.is_some());
}

#[test]
fn a_commit_does_not_change_the_identity_of_a_file() {
    let repo = TestRepo::new();
    repo.git(&["checkout", "-q", "-b", "work"]);
    repo.write("a.txt", "1\n");
    let before = page(&repo, PageScope::Branch);
    repo.commit_all("a");
    let after = page(&repo, PageScope::Branch);
    assert_eq!(before.base.as_deref(), Some("main"));
    assert_eq!(names(&after), ["a.txt"]);
    assert_eq!(before.files[0].after, after.files[0].after);
    assert_eq!(before.files[0].before, after.files[0].before);
}

#[test]
fn going_back_restores_every_kind_of_change_and_can_be_undone() {
    let repo = TestRepo::new();
    repo.write("edit.txt", "old\n");
    repo.write("gone.txt", "old\n");
    repo.commit_all("files");
    repo.write("mine.txt", "uncommitted work\n");
    let id = begin(&repo);
    repo.write("edit.txt", "new\n");
    repo.write("mine.txt", "agent broke it\n");
    repo.write("dir/added.txt", "new\n");
    std::fs::remove_file(repo.root.join("gone.txt")).unwrap();
    end(&repo, id);

    let outcome = go_back(&repo, id);
    assert!(outcome.done, "{outcome:?}");
    assert_eq!(repo.read("edit.txt"), "old\n");
    assert_eq!(repo.read("mine.txt"), "uncommitted work\n");
    assert_eq!(repo.read("gone.txt"), "old\n");
    assert!(!repo.exists("dir"));

    let again = put_back(&repo, &outcome);
    assert!(again.done, "{again:?}");
    assert_eq!(repo.read("edit.txt"), "new\n");
    assert_eq!(repo.read("mine.txt"), "agent broke it\n");
    assert_eq!(repo.read("dir/added.txt"), "new\n");
    assert!(!repo.exists("gone.txt"));
}

#[cfg(unix)]
#[test]
fn going_back_changes_nothing_when_it_cannot_finish() {
    use std::os::unix::fs::PermissionsExt;
    let repo = TestRepo::new();
    repo.write("a.txt", "one\n");
    repo.write("locked/b.txt", "one\n");
    repo.write("z.txt", "one\n");
    repo.commit_all("base");
    let turn = begin(&repo);
    repo.write("a.txt", "two\n");
    repo.write("locked/b.txt", "two\n");
    repo.write("new.txt", "new\n");
    std::fs::remove_file(repo.root.join("z.txt")).unwrap();
    end(&repo, turn);
    let before = snap(&repo).tree;

    let locked = repo.root.join("locked");
    let mode =
        |mode| std::fs::set_permissions(&locked, std::fs::Permissions::from_mode(mode)).unwrap();
    let to = RestoreTo::BeforeTurn { id: turn };
    let shown = preview(&repo.registry, &repo.path(), to, vec![]).unwrap();
    mode(0o555);
    let result = restore(&repo.registry, &repo.path(), to, Some(&shown.tree), vec![]);
    mode(0o755);

    assert!(result.is_err());
    assert_eq!(snap(&repo).tree, before);
    assert!(go_back(&repo, turn).done);
    assert_eq!(repo.read("a.txt"), "one\n");
}

#[test]
fn going_back_refuses_when_the_files_moved_on_since_the_list() {
    let repo = TestRepo::new();
    let id = begin(&repo);
    repo.write("a.txt", "agent\n");
    end(&repo, id);
    let to = RestoreTo::BeforeTurn { id };
    let shown = preview(&repo.registry, &repo.path(), to, vec![]).unwrap();
    assert_eq!(shown.total, 1);
    repo.write("a.txt", "and then a person\n");
    let outcome = restore(&repo.registry, &repo.path(), to, Some(&shown.tree), vec![]).unwrap();
    assert_eq!(
        outcome.refusal,
        Some(UndoRefusal::Changed {
            paths: vec!["a.txt".into()]
        })
    );
    assert_eq!(repo.read("a.txt"), "and then a person\n");
}

#[test]
fn going_back_refuses_while_an_agent_works_here() {
    let repo = TestRepo::new();
    let id = begin(&repo);
    repo.write("a.txt", "agent\n");
    let to = RestoreTo::BeforeTurn { id };
    let busy = || vec!["Claude".to_string()];
    let shown = preview(&repo.registry, &repo.path(), to, busy()).unwrap();
    assert!(matches!(
        shown.refusal,
        Some(UndoRefusal::AgentsWorking { .. })
    ));
    let outcome = restore(&repo.registry, &repo.path(), to, Some(&shown.tree), busy()).unwrap();
    assert!(!outcome.done);
    assert!(repo.exists("a.txt"));
}

#[test]
fn going_back_refuses_when_staged_content_exists_nowhere_else() {
    let repo = TestRepo::new();
    repo.write("a.txt", "1\n");
    repo.commit_all("a");
    let id = begin(&repo);
    repo.write("a.txt", "staged only\n");
    repo.git(&["add", "a.txt"]);
    repo.write("a.txt", "3\n");
    end(&repo, id);
    let outcome = go_back(&repo, id);
    assert_eq!(
        outcome.refusal,
        Some(UndoRefusal::Staged {
            paths: vec!["a.txt".into()]
        })
    );
    assert_eq!(repo.read("a.txt"), "3\n");
    assert_eq!(repo.staged("a.txt"), "staged only\n");
}

#[test]
fn going_back_leaves_commits_branches_and_ignored_files_alone() {
    let repo = TestRepo::new();
    repo.write(".gitignore", "*.log\n");
    repo.commit_all("ignore");
    repo.write("out", "a file\n");
    let id = begin(&repo);
    std::fs::remove_file(repo.root.join("out")).unwrap();
    repo.write("out/build.log", "ignored and precious\n");
    repo.write("src.txt", "agent\n");
    let head = repo.commit_all("by the agent");
    end(&repo, id);
    let to = RestoreTo::BeforeTurn { id };
    assert!(
        preview(&repo.registry, &repo.path(), to, vec![])
            .unwrap()
            .head_moved
    );
    let outcome = go_back(&repo, id);
    assert!(outcome.done, "{outcome:?}");
    assert_eq!(repo.git(&["rev-parse", "HEAD"]).trim(), head);
    assert_eq!(repo.read("out/build.log"), "ignored and precious\n");
    assert!(outcome.skipped.iter().any(|s| s.path == "out"));
    assert!(!repo.exists("src.txt"));
}

#[test]
fn undoing_a_hunk_keeps_the_others_and_comes_back() {
    let repo = TestRepo::new();
    repo.write("a.txt", &numbered(0..60));
    repo.commit_all("a");
    let changed = numbered(0..60)
        .replace("line 3\n", "three\n")
        .replace("line 50\n", "fifty\n");
    repo.write("a.txt", &changed);
    let shown = page(&repo, PageScope::Uncommitted);
    let ids = hunks(&repo, &shown, "a.txt");
    assert_eq!(ids.len(), 2);
    let outcome = undo_in(&repo, &shown, "a.txt", Some(ids[0].clone()));
    assert!(outcome.done, "{outcome:?}");
    assert_eq!(repo.read("a.txt"), changed.replace("three\n", "line 3\n"));
    assert_eq!(repo.git(&["diff", "--cached", "--name-only"]), "");
    let back = put_back(&repo, &outcome);
    assert!(back.done, "{back:?}");
    assert_eq!(repo.read("a.txt"), changed);
}

#[test]
fn undoing_a_staged_hunk_unstages_it_too() {
    let repo = TestRepo::new();
    repo.write("a.txt", &numbered(0..60));
    repo.commit_all("a");
    repo.write(
        "a.txt",
        &numbered(0..60)
            .replace("line 3\n", "three\n")
            .replace("line 50\n", "fifty\n"),
    );
    repo.git(&["add", "a.txt"]);
    let shown = page(&repo, PageScope::Uncommitted);
    let ids = hunks(&repo, &shown, "a.txt");
    assert!(undo_in(&repo, &shown, "a.txt", Some(ids[1].clone())).done);
    assert!(!repo.staged("a.txt").contains("fifty"));
    assert!(repo.staged("a.txt").contains("three"));
}

#[test]
fn undo_refuses_a_file_that_changed_since_it_was_shown() {
    let repo = TestRepo::new();
    repo.write("a.txt", "1\n");
    repo.commit_all("a");
    repo.write("a.txt", "2\n");
    let shown = page(&repo, PageScope::Uncommitted);
    repo.write("a.txt", "3\n");
    let outcome = undo_in(&repo, &shown, "a.txt", None);
    assert!(matches!(outcome.refusal, Some(UndoRefusal::Changed { .. })));
    assert_eq!(repo.read("a.txt"), "3\n");
    // Another file moving on does not matter.
    let shown = page(&repo, PageScope::Uncommitted);
    repo.write("other.txt", "x\n");
    assert!(undo_in(&repo, &shown, "a.txt", None).done);
    assert_eq!(repo.read("a.txt"), "1\n");
}

#[test]
fn undoing_a_rename_brings_the_old_name_back() {
    let repo = TestRepo::new();
    repo.write("old.txt", &numbered(0..30));
    repo.commit_all("a");
    std::fs::rename(repo.root.join("old.txt"), repo.root.join("new.txt")).unwrap();
    let shown = page(&repo, PageScope::Uncommitted);
    assert_eq!(shown.files[0].summary.status, FileStatus::Renamed);
    assert!(undo_in(&repo, &shown, "new.txt", None).done);
    assert!(repo.exists("old.txt") && !repo.exists("new.txt"));
}

#[test]
fn an_undo_does_not_take_back_later_edits() {
    let repo = TestRepo::new();
    repo.write("a.txt", "agent\n");
    let shown = page(&repo, PageScope::Uncommitted);
    let outcome = undo_in(&repo, &shown, "a.txt", None);
    assert!(!repo.exists("a.txt"));
    repo.write("a.txt", "typed after the undo\n");
    let refused = put_back(&repo, &outcome);
    assert!(matches!(refused.refusal, Some(UndoRefusal::Changed { .. })));
    assert_eq!(repo.read("a.txt"), "typed after the undo\n");
}

#[test]
fn a_file_removed_from_git_but_still_on_disk_is_never_overwritten() {
    let repo = TestRepo::new();
    repo.write("a.txt", "committed\n");
    repo.commit_all("a");
    repo.git(&["rm", "-q", "--cached", "a.txt"]);
    repo.write("a.txt", "work that exists nowhere else\n");
    let result = apply_hunks(
        &repo.registry,
        &repo.path(),
        &ApplyHunksRequest {
            scope: GitDiffScope::Uncommitted,
            path: "a.txt".into(),
            old_path: None,
            mode: ApplyMode::Revert,
            selection: ApplySelection::File,
        },
        &repo.ws,
    );
    assert!(result.is_err());
    assert_eq!(repo.read("a.txt"), "work that exists nowhere else\n");
    assert_eq!(names(&page(&repo, PageScope::Uncommitted)), ["a.txt"]);
}

#[test]
fn one_odd_file_does_not_hide_the_rest() {
    let repo = TestRepo::new();
    repo.write("good.txt", "fine\n");
    repo.write("nested/inside.txt", "x\n");
    git_in(&repo.root.join("nested"), &["init", "-q"]);
    let shown = page(&repo, PageScope::Uncommitted);
    assert_eq!(names(&shown), ["good.txt"]);
    assert_eq!(shown.left_out[0].path, "nested");
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        repo.write("secret.txt", "x\n");
        let secret = repo.root.join("secret.txt");
        std::fs::set_permissions(&secret, std::fs::Permissions::from_mode(0o000)).unwrap();
        let shown = page(&repo, PageScope::Uncommitted);
        assert_eq!(names(&shown), ["good.txt"]);
        assert!(shown
            .left_out
            .iter()
            .any(|l| l.path == "secret.txt" && l.reason == turn_marks::LeftOutReason::Unreadable));
    }
}

#[test]
fn going_back_keeps_a_folder_that_was_its_own_repository_then() {
    let repo = TestRepo::new();
    repo.write("nested/before.txt", "x\n");
    let whole = begin(&repo);
    git_in(&repo.root.join("nested"), &["init", "-q"]);
    // Still on disk, so it must not look deleted.
    assert!(names(&page(&repo, PageScope::Turn { id: whole })).is_empty());

    let id = begin(&repo);
    std::fs::remove_dir_all(repo.root.join("nested/.git")).unwrap();
    repo.write("a.txt", "agent\n");
    let shown = page(&repo, PageScope::Turn { id });
    assert_eq!(names(&shown), ["a.txt"]);
    assert_eq!(shown.left_out[0].path, "nested");
    let outcome = go_back(&repo, id);
    assert!(outcome.done, "{outcome:?}");
    assert!(repo.exists("nested/before.txt"));
    assert!(!repo.exists("a.txt"));
}

#[test]
fn large_files_are_left_out_and_never_removed_by_going_back() {
    let repo = TestRepo::new();
    let limits = Limits {
        file_bytes: 10,
        ..LIMITS
    };
    repo.write("big.bin", "far more than ten bytes\n");
    let Freeze::Taken { snap: start, .. } = freeze(&opened(&repo), limits).unwrap() else {
        panic!("gave up");
    };
    assert_eq!(start.left_out[0].path, "big.bin");
    let id = turn_marks::update(&opened(&repo), |book| {
        let id = book.next_id();
        book.turns.push(Turn {
            id,
            start: start.clone(),
            started_at: turn_marks::now_ms(),
            ..Turn::default()
        });
        id
    })
    .unwrap()
    .1;
    repo.write("a.txt", "agent\n");
    let outcome = go_back(&repo, id);
    assert!(outcome.done, "{outcome:?}");
    assert!(repo.exists("big.bin"));
    assert!(!repo.exists("a.txt"));
}

#[test]
fn gives_up_on_too_many_files_before_storing_any() {
    let repo = TestRepo::new();
    for n in 0..12 {
        repo.write(&format!("f{n}"), "x\n");
    }
    let before = repo.git(&["count-objects"]);
    let few = Limits {
        files: 10,
        ..LIMITS
    };
    assert!(matches!(
        freeze(&opened(&repo), few).unwrap(),
        Freeze::GaveUp(GaveUp::TooManyFiles)
    ));
    let small = Limits {
        total_bytes: 5,
        ..LIMITS
    };
    assert!(matches!(
        freeze(&opened(&repo), small).unwrap(),
        Freeze::GaveUp(GaveUp::TooLarge)
    ));
    assert_eq!(repo.git(&["count-objects"]), before);
}

#[test]
fn a_book_is_bounded_in_number_age_and_size() {
    const DAY: u64 = 24 * 60 * 60 * 1000;
    let now = 100 * DAY;
    let turn = |id: u64, at: u64, bytes: u64| Turn {
        id,
        started_at: at,
        ended_at: Some(at),
        start: Snap {
            bytes,
            ..Snap::default()
        },
        ..Turn::default()
    };
    let ids = |book: &Book| book.turns.iter().map(|t| t.id).collect::<Vec<_>>();
    let mut book = Book {
        turns: (0..40).map(|n| turn(n, now, 1)).collect(),
        ..Book::default()
    };
    book.prune(now);
    assert_eq!(ids(&book), (10..40).collect::<Vec<_>>());
    book.turns = vec![turn(1, now - 20 * DAY, 1), turn(2, now - DAY, 1)];
    book.prune(now);
    assert_eq!(ids(&book), [2]);
    let half = 300 * 1024 * 1024;
    book.turns = vec![turn(1, now, half), turn(2, now, half), turn(3, now, 1)];
    book.prune(now);
    assert_eq!(ids(&book), [2, 3]);
}

#[test]
fn worktrees_keep_their_own_marks_and_lose_them_when_removed() {
    let repo = TestRepo::new();
    let other = repo.root.join("wt");
    repo.git(&["worktree", "add", "-q", "-b", "side", "wt"]);
    repo.write(".git/info/exclude", "wt\n");
    let other: PathBuf = canonical_plain(&other);
    let id = begin(&repo);
    let side = open_worktree(&repo.registry, &other.to_string_lossy(), &repo.ws).unwrap();
    assert!(turn_marks::read(&side).unwrap().turns.is_empty());
    turn_marks::update(&side, |book| book.next_id()).unwrap();
    let refs = || {
        repo.git(&["for-each-ref", "--format=%(refname)", "refs/terax/turns/"])
            .lines()
            .count()
    };
    turn_marks::drop_orphans(&opened(&repo)).unwrap();
    assert_eq!(refs(), 2);
    repo.git(&["worktree", "remove", "--force", "wt"]);
    turn_marks::drop_orphans(&opened(&repo)).unwrap();
    assert_eq!(refs(), 1);
    assert!(turn_marks::read(&opened(&repo)).unwrap().turn(id).is_some());
}

#[test]
fn a_folder_outside_git_says_so() {
    let (_dir, path) = super::testutil::scratch();
    let registry = crate::modules::workspace::WorkspaceRegistry::default();
    registry.authorize(&path).unwrap();
    let ws = crate::modules::workspace::WorkspaceEnv::Local;
    let read = |scope| review_page::page(&registry, &path.to_string_lossy(), &scope, &ws);
    assert!(matches!(read(PageScope::New), Err(PageProblem::NotGit)));
}

#[test]
fn an_unborn_branch_lists_its_first_files() {
    let repo = TestRepo::unborn();
    repo.write("a.txt", "1\n");
    for scope in [PageScope::New, PageScope::Uncommitted, PageScope::Branch] {
        assert_eq!(names(&page(&repo, scope)), ["a.txt"]);
    }
    let id = begin(&repo);
    repo.write("b.txt", "2\n");
    end(&repo, id);
    assert!(go_back(&repo, id).done);
    assert!(repo.exists("a.txt") && !repo.exists("b.txt"));
}

#[test]
fn a_conflict_is_marked_and_not_undone() {
    let repo = TestRepo::new();
    repo.write("a.txt", "base\n");
    repo.commit_all("a");
    repo.git(&["checkout", "-q", "-b", "side"]);
    repo.write("a.txt", "side\n");
    repo.commit_all("side");
    repo.git(&["checkout", "-q", "main"]);
    repo.write("a.txt", "main\n");
    repo.commit_all("main");
    let _ = super::testutil::git_command(&repo.root, &["merge", "side"]).output();
    let shown = page(&repo, PageScope::Uncommitted);
    assert!(shown.files[0].conflict);
    let outcome = undo_in(&repo, &shown, "a.txt", None);
    assert!(matches!(
        outcome.refusal,
        Some(UndoRefusal::Conflict { .. })
    ));
}

#[test]
fn patches_of_many_files_come_back_in_order() {
    let repo = TestRepo::new();
    repo.write("a b.txt", "1\n");
    repo.write("caf\u{e9}.txt", "1\n");
    // Windows allows no colon in a name.
    let odd = if cfg!(windows) {
        "odd#name.txt"
    } else {
        "odd:name.txt"
    };
    repo.write(odd, "1\n");
    let shown = page(&repo, PageScope::Uncommitted);
    let wanted: Vec<FileRequest> = shown
        .files
        .iter()
        .map(|f| FileRequest {
            path: f.summary.path.clone(),
            old_path: None,
        })
        .collect();
    let found = review_page::files(
        &repo.registry,
        &repo.path(),
        &shown.from,
        &shown.to,
        &wanted,
        true,
    )
    .unwrap();
    assert_eq!(found.len(), 3);
    assert!(found.iter().all(|f| f.hunks.len() == 1 && !f.truncated));
}

#[test]
fn the_latest_scope_is_the_last_turn_or_what_is_new() {
    let repo = TestRepo::new();
    repo.write("a.txt", "one\n");
    assert_eq!(page(&repo, PageScope::Latest).scope, PageScope::New);
    let first = begin(&repo);
    repo.write("a.txt", "two\n");
    end(&repo, first);
    let second = begin(&repo);
    repo.write("b.txt", "three\n");
    let latest = page(&repo, PageScope::Latest);
    assert_eq!(latest.scope, PageScope::Turn { id: second });
    assert_eq!(latest.files.len(), 1);
    assert!(latest.live);
}

#[test]
fn new_begins_with_the_first_turn_when_the_agent_commits_as_it_works() {
    let repo = TestRepo::new();
    repo.git(&["checkout", "-q", "-b", "work"]);
    repo.write("before.txt", "1\n");
    repo.commit_all("before");
    let quiet = page(&repo, PageScope::New);
    assert!(quiet.files.is_empty());
    // Nothing is new, but the branch has something to look at.
    assert_eq!(quiet.base.as_deref(), Some("main"));
    assert_eq!(quiet.since, None);

    let first = begin(&repo);
    repo.write("a.txt", "1\n");
    repo.commit_all("a");
    end(&repo, first);
    let second = begin(&repo);
    repo.write("b.txt", "1\n");
    repo.commit_all("b");
    end(&repo, second);
    let new = page(&repo, PageScope::New);
    assert_eq!(names(&new), ["a.txt", "b.txt"]);
    assert!(new.since.is_some());
    assert_eq!(new.base, None);

    review_page::mark_reviewed(&repo.registry, &repo.path(), &new.to, vec![]).unwrap();
    let after = page(&repo, PageScope::New);
    assert!(after.files.is_empty());
    assert_eq!(after.since, None);
}

#[test]
fn spacing_can_be_left_out_of_a_patch() {
    let repo = TestRepo::new();
    repo.write("a.rs", "fn a() {\nb();\n}\n1\n2\n3\n4\n5\n6\n7\nlast\n");
    repo.git(&["add", "."]);
    repo.git(&["commit", "-m", "a"]);
    repo.write("a.rs", "fn a() {\n    b();\n}\n1\n2\n3\n4\n5\n6\n7\nnew\n");
    let shown = page(&repo, PageScope::Uncommitted);
    let read = |spacing| {
        review_page::files(
            &repo.registry,
            &repo.path(),
            &shown.from,
            &shown.to,
            &[FileRequest {
                path: "a.rs".into(),
                old_path: None,
            }],
            spacing,
        )
        .unwrap()
        .remove(0)
        .hunks
        .len()
    };
    assert_eq!(read(true), 2);
    assert_eq!(read(false), 1);
}

#[test]
fn unchanged_lines_are_read_from_one_side() {
    let repo = TestRepo::new();
    repo.write("a.txt", "1\n2\n3\n4");
    let shown = page(&repo, PageScope::Uncommitted);
    let id = shown.files[0].after.clone();
    let read =
        |id: &str, first, count| review_page::lines(&repo.registry, &repo.path(), id, first, count);
    assert_eq!(read(&id, 2, 2).unwrap(), ["2", "3"]);
    assert_eq!(read(&id, 4, 9).unwrap(), ["4"]);
    assert!(read(&id, 5, 9).unwrap().is_empty());
    assert!(read("--help", 1, 1).is_err());
}

#[test]
fn changed_lines_count_new_files_too() {
    let repo = TestRepo::new();
    repo.write("a.txt", "1\n2\n");
    repo.git(&["add", "."]);
    repo.git(&["commit", "-m", "a"]);
    let count = || {
        let env = WorkspaceEnv::Local;
        let status = operations::status(&repo.registry, &repo.path(), &env).unwrap();
        operations::changed_lines(&repo.registry, &repo.path(), &env, &status)
    };
    assert_eq!(count(), (0, 0));
    repo.write("a.txt", "1\nthree\n");
    repo.write("new/b.txt", "1\n2\n3");
    repo.write("c.bin", "a\0b\n");
    assert_eq!(count(), (4, 1));
}

/// Windows and macOS usually keep one file for `Notes.md` and `notes.md`.
#[test]
fn a_new_spelling_of_a_name_is_undone_without_losing_the_file() {
    let repo = TestRepo::new();
    repo.write("docs/Notes.md", "mine\n");
    repo.commit_all("notes");
    if std::fs::metadata(repo.root.join("docs/NOTES.md")).is_err() {
        return;
    }
    let id = begin(&repo);
    repo.git(&["mv", "docs/Notes.md", "docs/notes.md"]);
    repo.write("docs/notes.md", "agent\n");
    repo.commit_all("a new spelling");
    end(&repo, id);
    let outcome = go_back(&repo, id);
    assert!(outcome.done, "{outcome:?}");
    assert!(outcome.skipped.is_empty(), "{outcome:?}");
    let names = || -> Vec<_> {
        std::fs::read_dir(repo.root.join("docs"))
            .unwrap()
            .map(|e| e.unwrap().file_name().into_string().unwrap())
            .collect()
    };
    assert_eq!(names(), ["Notes.md"]);
    assert_eq!(repo.read("docs/Notes.md"), "mine\n");
    let again = put_back(&repo, &outcome);
    assert!(again.done && again.skipped.is_empty(), "{again:?}");
    assert_eq!(names(), ["notes.md"]);
    assert_eq!(repo.read("docs/notes.md"), "agent\n");
}

#[test]
fn windows_line_endings_survive_an_undo() {
    for auto in ["true", "false"] {
        let repo = TestRepo::new();
        repo.git(&["config", "core.autocrlf", auto]);
        let crlf = |text: String| text.replace('\n', "\r\n");
        let before = crlf(numbered(1..40));
        repo.write("a.txt", &before);
        repo.commit_all("lines");
        let id = begin(&repo);
        assert_eq!(repo.git(&["status", "--porcelain"]), "");
        let first = before.replace("line 3\r", "line three\r");
        let both = first.replace("line 30\r", "line thirty\r");
        repo.write("a.txt", &both);
        end(&repo, id);

        let shown = page(&repo, PageScope::Turn { id });
        let hunks = hunks(&repo, &shown, "a.txt");
        assert_eq!(hunks.len(), 2, "autocrlf {auto}");
        let one = undo_in(&repo, &shown, "a.txt", Some(hunks[1].clone()));
        assert!(one.done, "autocrlf {auto}: {one:?}");
        assert_eq!(repo.read("a.txt"), first, "autocrlf {auto}");
        let all = go_back(&repo, id);
        assert!(all.done, "autocrlf {auto}: {all:?}");
        assert_eq!(repo.read("a.txt"), before, "autocrlf {auto}");
    }
}
