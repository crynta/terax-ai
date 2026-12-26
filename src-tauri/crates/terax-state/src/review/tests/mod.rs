mod feedback;

use super::*;
use std::collections::HashSet;

fn named(name: &str) -> CheckpointEndpoint {
    CheckpointEndpoint::Ref { name: name.into() }
}
fn worktree() -> CheckpointEndpoint {
    CheckpointEndpoint::Worktree { tree: None }
}

#[test]
fn scope_labels_identity_liveness_and_actions_match_the_view() {
    use GitDiffScope::*;
    let sha = "0123456789abcdef0123456789abcdef01234567";
    let range = |base: &str, head: &str| Range {
        base: base.into(),
        head: head.into(),
    };
    let turn3 = named("refs/terax/checkpoints/task-1/3");
    let turn4 = named("refs/terax/checkpoints/task-1/4");
    let check = |from, to| Checkpoint { from, to };
    let rows = [
        (
            Uncommitted,
            "Uncommitted changes",
            true,
            [false, false, true],
        ),
        (Staged, "Staged changes", true, [false, true, false]),
        (Unstaged, "Unstaged changes", true, [true, false, true]),
        (
            Commit { sha: sha.into() },
            "Commit 0123456",
            false,
            [false; 3],
        ),
        (
            range("main", "feature/x"),
            "feature/x vs main",
            false,
            [false; 3],
        ),
        (range(sha, "HEAD"), "HEAD vs 0123456", false, [false; 3]),
        (
            check(turn3, turn4.clone()),
            "turn 3 to turn 4",
            false,
            [false; 3],
        ),
        (
            check(turn4.clone(), worktree()),
            "Since turn 4",
            true,
            [false; 3],
        ),
        (
            check(worktree(), turn4),
            "working tree to turn 4",
            true,
            [false; 3],
        ),
        (
            check(named("some-other-ref"), worktree()),
            "Since some-other-ref",
            true,
            [false; 3],
        ),
    ];
    let mut keys = HashSet::new();
    for (scope, label, live, actions) in rows {
        assert_eq!(scope.label(), label);
        assert_eq!(scope.is_live(), live);
        assert_eq!(
            [ApplyMode::Stage, ApplyMode::Unstage, ApplyMode::Revert].map(|m| scope.allows(m)),
            actions
        );
        assert!(keys.insert(scope.key()));
        assert_eq!(scope.key(), scope.clone().key());
    }
    assert_ne!(
        check(named("a"), worktree()).key(),
        check(named("a"), named("worktree")).key()
    );
}

#[test]
fn two_snapshot_comparisons_keep_their_own_direction_and_baseline() {
    let pair = |from: &str, to: &str| GitDiffScope::Checkpoint {
        from: CheckpointEndpoint::Worktree {
            tree: Some(from.into()),
        },
        to: CheckpointEndpoint::Worktree {
            tree: Some(to.into()),
        },
    };
    let review = pair("a", "b");
    assert_ne!(review.key(), pair("b", "a").key());
    assert_ne!(review.key(), pair("c", "b").key());
    assert_ne!(review.key(), pair("a", "c").key());
    assert!(!review.is_live());
}

#[test]
fn freezing_an_already_resolved_ref_keeps_its_identity() {
    let rev = DiffSide::Rev {
        id: "c0ffee".into(),
    };
    let pin = DiffSide::Worktree {
        tree: Some("abc123".into()),
    };
    let pinned = CheckpointEndpoint::Worktree {
        tree: Some("abc123".into()),
    };
    let cp = |from, to| GitDiffScope::Checkpoint { from, to };
    let name = named("c0ffee");
    let symbolic = named("HEAD");
    assert_eq!(
        cp(symbolic.clone(), worktree()).frozen(&rev, &pin),
        cp(name.clone(), pinned.clone())
    );
    assert_eq!(
        cp(worktree(), symbolic).frozen(&pin, &rev),
        cp(pinned.clone(), name.clone())
    );
    let live = cp(name.clone(), worktree());
    let frozen = live.frozen(&rev, &pin);
    assert_eq!(frozen, cp(name.clone(), pinned.clone()));
    assert_eq!(frozen.key(), live.key());
    assert_eq!(live.frozen(&rev, &DiffSide::Worktree { tree: None }), live);
    assert_eq!(
        cp(worktree(), name.clone()).frozen(&pin, &rev),
        cp(pinned, name)
    );
    assert_eq!(
        GitDiffScope::Unstaged.frozen(&rev, &pin),
        GitDiffScope::Unstaged
    );
}

fn hunk(id: &str, kinds: &[LineKind]) -> DiffHunk {
    let lines = kinds
        .iter()
        .map(|kind| DiffLine {
            kind: *kind,
            text: vec![],
            old_line: None,
            new_line: None,
            no_newline: false,
        })
        .collect();
    DiffHunk {
        id: id.into(),
        header: vec![],
        old_start: 1,
        old_lines: 1,
        new_start: 1,
        new_lines: 1,
        lines,
        added: 0,
        removed: 0,
    }
}
fn payload(id: &str, lines: Option<Vec<u32>>) -> HunkSelection {
    HunkSelection {
        id: id.into(),
        lines,
    }
}
#[test]
fn toggles_changed_lines_and_whole_hunks_in_file_order() {
    use LineKind::*;
    let hunks = [
        hunk("h1", &[Context, Remove, Remove, Add, Context]),
        hunk("h2", &[Context, Add]),
    ];
    let [first, second] = &hunks;
    let all = HunkPicks::all(&hunks);
    let mut picks = HunkPicks::default();
    assert_eq!(first.changed_lines().collect::<Vec<_>>(), [1, 2, 3]);
    assert_eq!(second.changed_lines().collect::<Vec<_>>(), [1]);
    for i in [0, 99] {
        picks.toggle_line(first, i);
    }
    assert_eq!(picks.apply_selection(&hunks), None);
    assert_eq!(picks.counts(&hunks), (0, 0, 0));
    picks.toggle_hunk(second);
    picks.toggle_hunk(first);
    assert_eq!(picks, all);
    assert_eq!(picks.counts(&hunks), (2, 2, 2));
    let items = |items| Some(ApplySelection::Hunks { items });
    assert_eq!(
        all.apply_selection(&hunks),
        items(vec![payload("h1", None), payload("h2", None)])
    );
    picks.toggle_hunk(second);
    picks.toggle_line(first, 2);
    assert_eq!(
        picks.apply_selection(&hunks),
        items(vec![payload("h1", Some(vec![1, 3]))])
    );
    assert_eq!(picks.counts(&hunks), (1, 1, 1));
    picks.toggle_line(first, 2);
    assert_eq!(
        picks.apply_selection(&hunks),
        items(vec![payload("h1", None)])
    );
    picks.toggle_hunk(first);
    assert_eq!(picks.apply_selection(&hunks), None);
    picks.toggle_line(first, 2);
    assert_eq!(picks.counts(&hunks), (1, 0, 1));
    picks.toggle_line(first, 2);
    assert_eq!(picks, HunkPicks::default());
    for i in [3, 1] {
        picks.toggle_line(first, i);
    }
    assert_eq!(
        picks.apply_selection(&hunks),
        items(vec![payload("h1", Some(vec![1, 3]))])
    );
    picks.toggle_line(first, 2);
    assert_eq!(
        picks.apply_selection(&hunks),
        items(vec![payload("h1", None)])
    );
    let mut selected = all.clone();
    selected.prune(&hunks);
    assert_eq!(selected, all);
    selected.prune(&hunks[1..]);
    assert_eq!(
        selected.apply_selection(&hunks),
        items(vec![payload("h2", None)])
    );
    assert_eq!(selected.apply_selection(&hunks[..1]), None);
    assert!(first.allows_line_selection());
    let mut eof = hunk("eof", &[Remove, Add]);
    eof.lines[0].no_newline = true;
    assert!(!eof.allows_line_selection());
}
