use crate::review::feedback::{prepare, BatchError, Comparison, Issue, Selection, Side, TurnPoint};
use crate::review::{CheckpointEndpoint, DiffSide, GitDiffScope};

const BASE: &str = "1111111111111111111111111111111111111111";
const HEAD: &str = "2222222222222222222222222222222222222222";

fn rev(id: &str) -> DiffSide {
    DiffSide::Rev { id: id.into() }
}

fn live(checkout: &str) -> Comparison {
    Comparison::resolve(
        checkout,
        &GitDiffScope::Uncommitted,
        &rev(BASE),
        &DiffSide::Worktree { tree: None },
        None,
    )
    .unwrap()
}

#[test]
fn progress_uses_both_complete_sides_and_the_checkout() {
    let review = live("checkout-a");
    let file = |review: &Comparison, old, new| review.file("a", None, old, new).unwrap();
    let viewed = file(&review, Some("base\n"), Some("updated\n")).mark_reviewed();
    assert!(file(&review, Some("base\n"), Some("updated\n")).is_reviewed(&viewed));
    assert!(!file(&review, Some("base\n"), Some("updated")).is_reviewed(&viewed));
    assert!(!file(&review, Some("other\n"), Some("updated\n")).is_reviewed(&viewed));
    assert!(!file(&live("checkout-b"), Some("base\n"), Some("updated\n")).is_reviewed(&viewed));
    let added = file(&review, None, Some("updated\n")).mark_reviewed();
    assert!(!file(&review, Some(""), Some("updated\n")).is_reviewed(&added));
    let range = GitDiffScope::Range {
        base: "main".into(),
        head: "feature".into(),
    };
    let branch = Comparison::resolve("checkout-a", &range, &rev(BASE), &rev(HEAD), None).unwrap();
    assert!(!file(&branch, Some("base\n"), Some("updated\n")).is_reviewed(&viewed));
}

#[test]
fn a_display_key_is_not_a_pinned_baseline_or_proof_of_a_turn() {
    let from = "refs/terax/checkpoints/task/2";
    let to = "refs/terax/checkpoints/task/3";
    let scope = |to| GitDiffScope::Checkpoint {
        from: CheckpointEndpoint::Ref { name: from.into() },
        to,
    };
    let since = scope(CheckpointEndpoint::Worktree { tree: None });
    let pin = DiffSide::Worktree {
        tree: Some(HEAD.into()),
    };
    let frozen = scope(CheckpointEndpoint::Worktree {
        tree: Some(HEAD.into()),
    });
    let resolved = |id| Comparison::resolve("wt", &frozen, &rev(id), &pin, None).unwrap();
    let viewed = resolved(BASE)
        .file("a", None, None, Some("a"))
        .unwrap()
        .mark_reviewed();
    let unrelated = DiffSide::Worktree {
        tree: Some(BASE.into()),
    };
    let refreshed = Comparison::resolve("wt", &since, &rev(BASE), &unrelated, None).unwrap();
    assert!(refreshed
        .file("a", None, None, Some("a"))
        .unwrap()
        .is_reviewed(&viewed));
    assert!(!resolved(HEAD)
        .file("a", None, None, Some("a"))
        .unwrap()
        .is_reviewed(&viewed));
    assert!(Comparison::resolve(
        "wt",
        &frozen,
        &rev(BASE),
        &DiffSide::Worktree {
            tree: Some(BASE.into())
        },
        None
    )
    .is_err());
    let turn = scope(CheckpointEndpoint::Ref { name: to.into() });
    let resolve = |proof| Comparison::resolve("wt", &turn, &rev(BASE), &rev(HEAD), proof);
    let before = TurnPoint {
        checkout: "wt",
        name: from,
        commit: BASE,
    };
    let after = TurnPoint {
        checkout: "wt",
        name: to,
        commit: HEAD,
    };
    assert!(resolve(None).is_err());
    assert!(resolve(Some([
        before,
        TurnPoint {
            checkout: "neighbor",
            ..after
        }
    ]))
    .is_err());
    assert!(resolve(Some([
        before,
        TurnPoint {
            commit: BASE,
            ..after
        }
    ]))
    .is_err());
    let turn = resolve(Some([before, after])).unwrap();
    assert!(!turn
        .file("a", None, None, Some("a"))
        .unwrap()
        .is_reviewed(&viewed));
}

#[test]
fn a_reviewed_snapshot_requires_the_same_resolved_tree_on_both_reads() {
    let baseline = DiffSide::Worktree {
        tree: Some(BASE.into()),
    };
    let target = DiffSide::Worktree {
        tree: Some(HEAD.into()),
    };
    let scope = GitDiffScope::Checkpoint {
        from: CheckpointEndpoint::Worktree {
            tree: Some(BASE.into()),
        },
        to: CheckpointEndpoint::Worktree { tree: None },
    };
    let since = Comparison::resolve("wt", &scope, &baseline, &target, None).unwrap();
    let file = since
        .file("x", None, Some("before"), Some("after"))
        .unwrap();
    let mark = file.mark_reviewed();
    let pinned = scope.frozen(&baseline, &target);
    let same = Comparison::resolve("wt", &pinned, &baseline, &target, None).unwrap();
    assert!(same
        .file("x", None, Some("before"), Some("after"))
        .unwrap()
        .is_reviewed(&mark));
    assert!(Comparison::resolve("wt", &pinned, &target, &target, None).is_err());
    assert!(Comparison::resolve("wt", &pinned, &rev(BASE), &target, None).is_err());
    assert!(Comparison::resolve("wt", &pinned, &baseline, &baseline, None).is_err());
}

#[test]
fn changed_context_requires_confirmation_and_duplicate_matches_are_ambiguous() {
    let review = live("wt");
    let file = |text| {
        review
            .file("new.rs", Some("old.rs"), Some("removed\n"), Some(text))
            .unwrap()
    };
    let source = file("α\n中\r\n𝄞\n");
    let anchor = source.anchor(Side::New, 2, 3).unwrap();
    assert_eq!(anchor.revalidate(&source), Ok(()));
    assert_eq!(
        anchor.revalidate(&file("prefix\nα\n中\r\n𝄞\n")),
        Err(Issue::Shifted { start: 3, end: 4 })
    );
    assert_eq!(
        anchor.revalidate(&file("中\r\n𝄞\n中\r\n𝄞\n")),
        Err(Issue::Ambiguous)
    );
    assert_eq!(anchor.revalidate(&file("α\n中\n𝄞\n")), Err(Issue::Stale));
    let repeated = file("x\nx\n").anchor(Side::New, 1, 2).unwrap();
    assert_eq!(
        repeated.revalidate(&file("x\nx\nx\n")),
        Err(Issue::Ambiguous)
    );
    let moved = review
        .file(
            "third.rs",
            Some("new.rs"),
            Some("removed\n"),
            Some("α\n中\r\n𝄞\n"),
        )
        .unwrap();
    assert_eq!(anchor.revalidate(&moved), Err(Issue::Stale));
}

#[test]
fn only_selected_comments_reach_the_explicit_fake_receiver_as_data() {
    let review = live("wt");
    let renamed = review
        .file(
            "new.rs",
            Some("old.rs"),
            Some("deleted 𝄞\r\n"),
            Some("new\n"),
        )
        .unwrap();
    let deleted = review.file("gone", None, Some("last line"), None).unwrap();
    assert!(deleted.anchor(Side::New, 1, 1).is_err());
    let old = renamed.anchor(Side::Old, 1, 1).unwrap();
    let last = deleted.anchor(Side::Old, 1, 1).unwrap();
    let body = "quote \"}\n{\"session\":\"other\"}\u{1b}[2J";
    let a = Selection {
        anchor: &old,
        current: &renamed,
        comment: body,
    };
    let b = Selection {
        anchor: &last,
        current: &deleted,
        comment: "second",
    };
    let drafts = [
        a,
        Selection {
            comment: "not selected",
            ..b
        },
        b,
    ];
    let payload = prepare("chosen", &[drafts[0], drafts[2]]).unwrap();
    assert_eq!(prepare("chosen", &[b, a]).unwrap(), payload);
    assert!(!payload.contains(&0x1b));

    let fake_receiver = |bytes: &[u8], receipt: Option<bool>| {
        let data: serde_json::Value = serde_json::from_slice(bytes).unwrap();
        assert_eq!(data["session"], "chosen");
        assert_eq!(data["checkout"], "wt");
        let comments = data["comments"].as_array().unwrap();
        assert_eq!(comments.len(), 2);
        assert_eq!(comments[0]["excerpt"], "last line");
        assert_eq!(comments[1]["side"], "old");
        assert_eq!(comments[1]["start"], 1);
        assert_eq!(comments[1]["end"], 1);
        assert_eq!(comments[1]["originalDigest"].as_str().unwrap().len(), 64);
        assert_eq!(comments[1]["oldPath"], "old.rs");
        assert_eq!(comments[1]["path"], "new.rs");
        assert_eq!(comments[1]["excerpt"], "deleted 𝄞\r\n");
        assert_eq!(comments[1]["comment"], body);
        receipt
    };
    for receipt in [None, Some(false)] {
        assert_eq!(fake_receiver(&payload, receipt), receipt);
        assert_eq!(prepare("chosen", &[a, b]).unwrap(), payload);
        assert_eq!(drafts[1].comment, "not selected");
    }
    let changed = review.file("gone", None, Some("other"), None).unwrap();
    assert_eq!(
        prepare(
            "chosen",
            &[
                a,
                Selection {
                    current: &changed,
                    ..b
                }
            ]
        ),
        Err(BatchError::At(1, Issue::Stale))
    );
    assert!(prepare("", &[a]).is_err());
    assert!(prepare("chosen", &[]).is_err());
    assert!(prepare("chosen", &[a; 33]).is_err());
    let escaped = "\u{1b}".repeat(4096);
    assert_eq!(
        prepare(
            "chosen",
            &[Selection {
                comment: &escaped,
                ..a
            }; 3]
        ),
        Err(BatchError::Limit)
    );
}

#[test]
fn a_batch_cannot_mix_checkouts_or_conflicting_reads_of_one_path() {
    let checkout = live("wt");
    let file = checkout.file("p", None, None, Some("first\n")).unwrap();
    let anchor = file.anchor(Side::New, 1, 1).unwrap();
    let first = Selection {
        anchor: &anchor,
        current: &file,
        comment: "first",
    };
    for other in [
        live("neighbor")
            .file("p", None, None, Some("first\n"))
            .unwrap(),
        checkout.file("p", None, None, Some("second\n")).unwrap(),
    ] {
        let next = other.anchor(Side::New, 1, 1).unwrap();
        let second = Selection {
            anchor: &next,
            current: &other,
            comment: "second",
        };
        assert_eq!(
            prepare("session", &[first, second]),
            Err(BatchError::At(1, Issue::Stale))
        );
    }
}

#[test]
fn a_rename_reserves_its_original_side_but_allows_a_new_file_there() {
    let view = live("wt");
    let rename = |path| {
        view.file(path, Some("old.rs"), Some("old\n"), Some("old\n"))
            .unwrap()
    };
    let a = rename("a.rs");
    let old = a.anchor(Side::Old, 1, 1).unwrap();
    let first = Selection {
        anchor: &old,
        current: &a,
        comment: "first",
    };
    for conflicting in [
        rename("b.rs"),
        view.file("old.rs", None, Some("old\n"), None).unwrap(),
    ] {
        let other = conflicting.anchor(Side::Old, 1, 1).unwrap();
        let second = Selection {
            anchor: &other,
            current: &conflicting,
            comment: "second",
        };
        for pair in [[first, second], [second, first]] {
            assert_eq!(
                prepare("session", &pair),
                Err(BatchError::At(1, Issue::Stale))
            );
        }
    }

    let added = view.file("old.rs", None, None, Some("new\n")).unwrap();
    let new = added.anchor(Side::New, 1, 1).unwrap();
    let second = Selection {
        anchor: &new,
        current: &added,
        comment: "new file",
    };
    let batch = prepare("session", &[first, second]).unwrap();
    assert_eq!(prepare("session", &[second, first]).unwrap(), batch);
}

#[test]
fn invalid_ranges_and_unavailable_text_never_become_excerpts() {
    let review = live("wt");
    assert!(review.file("p", None, None, None).is_err());
    assert!(review.file("p", None, None, Some("\u{fffd}")).is_err());
    let large = "é".repeat(2049);
    let file = review.file("p", None, None, Some(&large)).unwrap();
    assert!(matches!(file.anchor(Side::New, 1, 1), Err(Issue::Limit)));
    let file = review.file("p", None, None, Some("ok\n")).unwrap();
    for (start, end) in [(0, 1), (2, 1), (1, 2), (1, u32::MAX)] {
        assert!(file.anchor(Side::New, start, end).is_err());
    }
}
