use super::*;
use crate::modules::git::diff::parse_unified;

fn hunks(patch: &str) -> Vec<DiffHunk> {
    parse_unified(patch.as_bytes()).remove(0).hunks
}

const TWO_HUNKS: &str = "diff --git a/f b/f\n--- a/f\n+++ b/f\n@@ -1,3 +1,3 @@\n a\n-b\n+B\n c\n@@ -10,3 +10,4 @@\n j\n+k\n l\n m\n";

fn pick<'a>(hunk: &'a DiffHunk, lines: Option<&'a BTreeSet<usize>>) -> HunkPick<'a> {
    HunkPick { hunk, lines }
}

fn text(patch: Vec<u8>) -> String {
    String::from_utf8(patch).unwrap()
}

#[test]
fn whole_hunk_round_trips_the_original_body() {
    let h = hunks(TWO_HUNKS);
    let patch = text(build_patch("f", &[pick(&h[0], None)], Anchor::Old).unwrap());
    assert_eq!(
        patch,
        "diff --git a/f b/f\n--- a/f\n+++ b/f\n@@ -1,3 +1,3 @@\n a\n-b\n+B\n c\n"
    );
}

#[test]
fn forward_selection_of_the_second_hunk_shifts_only_the_new_side() {
    let h = hunks(TWO_HUNKS);
    let patch = text(build_patch("f", &[pick(&h[1], None)], Anchor::Old).unwrap());
    assert!(patch.contains("@@ -10,3 +10,4 @@\n"), "{patch}");
}

#[test]
fn skipping_the_first_hunk_moves_new_positions_for_forward_patches() {
    let h = hunks(
        "diff --git a/f b/f\n--- a/f\n+++ b/f\n@@ -1,2 +1,4 @@\n a\n+x\n+y\n b\n@@ -10,2 +12,3 @@\n j\n+k\n l\n",
    );
    let patch = text(build_patch("f", &[pick(&h[1], None)], Anchor::Old).unwrap());
    assert!(patch.contains("@@ -10,2 +10,3 @@\n"), "{patch}");
    let both =
        text(build_patch("f", &[pick(&h[0], None), pick(&h[1], None)], Anchor::Old).unwrap());
    assert!(both.contains("@@ -10,2 +12,3 @@\n"), "{both}");
}

#[test]
fn skipping_the_first_hunk_moves_old_positions_for_reverse_patches() {
    let h = hunks(
        "diff --git a/f b/f\n--- a/f\n+++ b/f\n@@ -1,2 +1,4 @@\n a\n+x\n+y\n b\n@@ -10,2 +12,3 @@\n j\n+k\n l\n",
    );
    let only_second = text(build_patch("f", &[pick(&h[1], None)], Anchor::New).unwrap());
    assert!(only_second.contains("@@ -12,2 +12,3 @@\n"), "{only_second}");
    let both =
        text(build_patch("f", &[pick(&h[0], None), pick(&h[1], None)], Anchor::New).unwrap());
    assert!(both.contains("@@ -10,2 +12,3 @@\n"), "{both}");
}

#[test]
fn partial_lines_forward_keep_unselected_removals_as_context_and_drop_additions() {
    let h =
        hunks("diff --git a/f b/f\n--- a/f\n+++ b/f\n@@ -1,4 +1,4 @@\n a\n-b\n-c\n+B\n+C\n d\n");
    // take: -b and +B only
    let selected: BTreeSet<usize> = [1, 3].into_iter().collect();
    let patch = text(build_patch("f", &[pick(&h[0], Some(&selected))], Anchor::Old).unwrap());
    assert_eq!(
        patch,
        "diff --git a/f b/f\n--- a/f\n+++ b/f\n@@ -1,4 +1,4 @@\n a\n-b\n c\n+B\n d\n"
    );
}

#[test]
fn partial_lines_reverse_keep_unselected_additions_as_context_and_drop_removals() {
    let h =
        hunks("diff --git a/f b/f\n--- a/f\n+++ b/f\n@@ -1,4 +1,4 @@\n a\n-b\n-c\n+B\n+C\n d\n");
    // undo: +B and -b only
    let selected: BTreeSet<usize> = [1, 3].into_iter().collect();
    let patch = text(build_patch("f", &[pick(&h[0], Some(&selected))], Anchor::New).unwrap());
    assert_eq!(
        patch,
        "diff --git a/f b/f\n--- a/f\n+++ b/f\n@@ -1,4 +1,4 @@\n a\n-b\n+B\n C\n d\n"
    );
}

#[test]
fn a_selection_of_only_context_or_nothing_is_rejected() {
    let h = hunks(TWO_HUNKS);
    let ctx: BTreeSet<usize> = [0].into_iter().collect();
    assert_eq!(
        build_patch("f", &[pick(&h[0], Some(&ctx))], Anchor::Old),
        Err(PatchError::BadLineSelection {
            hunk: h[0].id.clone(),
            index: 0
        })
    );
    let none: BTreeSet<usize> = BTreeSet::new();
    assert_eq!(
        build_patch("f", &[pick(&h[0], Some(&none))], Anchor::Old),
        Err(PatchError::Empty)
    );
    assert_eq!(build_patch("f", &[], Anchor::Old), Err(PatchError::Empty));
    let out_of_range: BTreeSet<usize> = [99].into_iter().collect();
    assert!(matches!(
        build_patch("f", &[pick(&h[0], Some(&out_of_range))], Anchor::Old),
        Err(PatchError::BadLineSelection { index: 99, .. })
    ));
}

#[test]
fn partial_selection_in_a_hunk_with_a_missing_newline_is_refused_but_whole_is_fine() {
    let h = hunks(
        "diff --git a/f b/f\n--- a/f\n+++ b/f\n@@ -1,2 +1,2 @@\n-a\n-b\n\\ No newline at end of file\n+A\n+B\n\\ No newline at end of file\n",
    );
    let selected: BTreeSet<usize> = [0, 2].into_iter().collect();
    assert!(matches!(
        build_patch("f", &[pick(&h[0], Some(&selected))], Anchor::Old),
        Err(PatchError::NoNewlineHunk { .. })
    ));
    let whole = text(build_patch("f", &[pick(&h[0], None)], Anchor::Old).unwrap());
    assert!(whole.contains("-b\n\\ No newline at end of file\n+A\n+B\n\\ No newline"));
    let all: BTreeSet<usize> = [0, 1, 2, 3].into_iter().collect();
    assert!(build_patch("f", &[pick(&h[0], Some(&all))], Anchor::Old).is_ok());
}

#[test]
fn overlapping_or_unordered_picks_are_rejected() {
    let h = hunks(TWO_HUNKS);
    assert_eq!(
        build_patch("f", &[pick(&h[1], None), pick(&h[0], None)], Anchor::Old),
        Err(PatchError::Unordered)
    );
    assert_eq!(
        build_patch("f", &[pick(&h[0], None), pick(&h[0], None)], Anchor::Old),
        Err(PatchError::Unordered)
    );
}

#[test]
fn pure_insertion_hunks_use_the_line_before_convention() {
    let h = hunks("diff --git a/f b/f\n--- a/f\n+++ b/f\n@@ -5,0 +6,2 @@\n+a\n+b\n");
    let patch = text(build_patch("f", &[pick(&h[0], None)], Anchor::Old).unwrap());
    assert!(patch.contains("@@ -5,0 +6,2 @@\n"), "{patch}");
    let reverse = text(build_patch("f", &[pick(&h[0], None)], Anchor::New).unwrap());
    assert!(reverse.contains("@@ -5,0 +6,2 @@\n"), "{reverse}");
}

#[test]
fn selecting_part_of_an_insertion_turns_the_rest_into_context_for_reverse_patches() {
    let h = hunks("diff --git a/f b/f\n--- a/f\n+++ b/f\n@@ -5,0 +6,2 @@\n+a\n+b\n");
    let selected: BTreeSet<usize> = [1].into_iter().collect();
    let patch = text(build_patch("f", &[pick(&h[0], Some(&selected))], Anchor::New).unwrap());
    assert!(
        patch.contains("@@ -6,1 +6,2 @@\n a\n+b\n") || patch.contains("@@ -6 +6,2 @@\n a\n+b\n"),
        "{patch}"
    );
}

#[test]
fn paths_are_quoted_only_when_git_requires_it() {
    assert_eq!(quote_path("plain/file.txt"), "plain/file.txt");
    assert_eq!(
        quote_path("with space/caf\u{e9}.rs"),
        "with space/caf\u{e9}.rs"
    );
    assert_eq!(quote_path("a\"b"), "\"a\\\"b\"");
    assert_eq!(quote_path("a\nb"), "\"a\\nb\"");
    assert_eq!(quote_path("a\\b"), "\"a\\\\b\"");
    assert_eq!(quote_path("a\u{1}b"), "\"a\\001b\"");
    let h = hunks(TWO_HUNKS);
    let patch = text(build_patch("we\"ird", &[pick(&h[0], None)], Anchor::Old).unwrap());
    assert!(patch.starts_with(
        "diff --git \"a/we\\\"ird\" \"b/we\\\"ird\"\n--- \"a/we\\\"ird\"\n+++ \"b/we\\\"ird\"\n"
    ));
}

#[test]
fn non_utf8_bytes_survive_into_the_patch() {
    let h = parse_unified(b"diff --git a/f b/f\n--- a/f\n+++ b/f\n@@ -1 +1 @@\n-caf\xe9\n+ok\n")
        .remove(0)
        .hunks;
    let patch = build_patch("f", &[pick(&h[0], None)], Anchor::Old).unwrap();
    assert!(patch.windows(4).any(|w| w == b"caf\xe9"));
}
