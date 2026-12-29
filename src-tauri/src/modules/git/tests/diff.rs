use super::*;

fn parse_review_numstat_z(input: &[u8]) -> Vec<DiffFileSummary> {
    review_listing(input, false).0
}

#[test]
fn only_complete_worktree_output_can_discard_stat_only_rows() {
    let touched = raw(&[":100644 100644 4804f74 0000000 M", "file"]);
    assert_eq!(review_listing(&touched, true), (Vec::new(), false));
    assert!(review_listing(&touched, false).0[0].approximate);
    for suffix in [b"1\t0\tfile".as_slice(), b"?\t?\tfile\0"] {
        let mut partial = touched.clone();
        partial.extend_from_slice(suffix);
        let (files, incomplete) = review_listing(&partial, true);
        assert!(incomplete && files[0].approximate);
    }
    let mode = raw(&[":100644 100755 4804f74 0000000 M", "file", "0\t0\tfile"]);
    let (files, incomplete) = review_listing(&mode, true);
    assert!(!incomplete && !files[0].approximate);
    let mut orphan = touched.clone();
    orphan.extend_from_slice(b"3\t0\tother\0");
    assert!(review_listing(&orphan, true).1);
}

#[test]
fn c_style_names_decode_to_their_bytes() {
    assert_eq!(unquote_c_style(b"plain/name"), b"plain/name");
    assert_eq!(unquote_c_style(b"\"a\\tb\\\"c\\\\d\""), b"a\tb\"c\\d");
    assert_eq!(
        unquote_c_style(b"\"caf\\303\\251\""),
        "caf\u{e9}".as_bytes()
    );
    assert_eq!(unquote_c_style(b"\"nl\\n\""), b"nl\n");
    assert_eq!(unquote_c_style(b"\"\\1\""), b"\x01");
}

#[test]
fn header_paths_read_renames_deletions_and_additions() {
    let rename = b"diff --git a/old name.txt b/new name.txt\nsimilarity index 90%\nrename from old name.txt\nrename to new name.txt\n--- a/old name.txt\n+++ b/new name.txt\n";
    assert_eq!(
        header_paths(rename),
        (Some("old name.txt".into()), Some("new name.txt".into()))
    );
    let deleted = b"diff --git a/gone.txt b/gone.txt\ndeleted file mode 100644\n--- a/gone.txt\n+++ /dev/null\n";
    assert_eq!(header_paths(deleted), (Some("gone.txt".into()), None));
    let added =
        b"diff --git a/new.txt b/new.txt\nnew file mode 100644\n--- /dev/null\n+++ b/new.txt\n";
    assert_eq!(header_paths(added), (None, Some("new.txt".into())));
    let quoted =
        b"diff --git \"a/we\\\"ird\" \"b/we\\\"ird\"\n--- \"a/we\\\"ird\"\n+++ \"b/we\\\"ird\"\n";
    assert_eq!(
        header_paths(quoted),
        (Some("we\"ird".into()), Some("we\"ird".into()))
    );
    let mode_only = b"diff --git a/run.sh b/run.sh\nold mode 100644\nnew mode 100755\n";
    assert_eq!(header_paths(mode_only), (None, None));
}

#[test]
fn the_section_for_a_path_is_chosen_by_name_not_by_position() {
    let patch = "diff --git a/other.txt b/other.txt\n--- a/other.txt\n+++ b/other.txt\n@@ -1 +1 @@\n-x\n+y\ndiff --git a/wanted.txt b/wanted.txt\n--- a/wanted.txt\n+++ b/wanted.txt\n@@ -1 +1 @@\n-1\n+2\ndiff --git a/gone.txt b/gone.txt\ndeleted file mode 100644\n--- a/gone.txt\n+++ /dev/null\n@@ -1 +0,0 @@\n-bye\n";
    let sections = parse_unified(patch.as_bytes());
    assert_eq!(sections.len(), 3);
    let wanted = select_section(sections.clone(), "wanted.txt");
    assert_eq!(wanted.hunks[0].lines[0].text, b"1");
    let gone = select_section(sections.clone(), "gone.txt");
    assert_eq!(gone.hunks[0].lines[0].text, b"bye");
    let missing = select_section(sections, "nope.txt");
    assert!(missing.hunks.is_empty(), "never another file's hunks");
}

#[test]
fn line_cap_keeps_whole_leading_hunks_and_cuts_a_giant_first_one() {
    let hunk = |lines: usize| DiffHunk {
        id: String::new(),
        header: Vec::new(),
        old_start: 1,
        old_lines: 0,
        new_start: 1,
        new_lines: 0,
        lines: (0..lines)
            .map(|i| DiffLine {
                kind: LineKind::Add,
                text: Vec::new(),
                old_line: None,
                new_line: Some(i as u32 + 1),
                no_newline: false,
            })
            .collect(),
        added: lines as u32,
        removed: 0,
    };
    let mut fits = vec![hunk(10), hunk(10)];
    assert!(!cap_lines(&mut fits, 20));
    assert_eq!(fits.len(), 2);

    let mut over = vec![hunk(10), hunk(10), hunk(10)];
    assert!(cap_lines(&mut over, 25));
    assert_eq!(over.len(), 2, "only complete hunks are kept");

    let mut giant = vec![hunk(100), hunk(5)];
    assert!(cap_lines(&mut giant, 30));
    assert_eq!(giant.len(), 1);
    assert_eq!(giant[0].lines.len(), 30);
    assert_eq!(giant[0].added, 100, "totals still describe the real hunk");
}

const SAMPLE: &str = "diff --git a/src/a.txt b/src/a.txt\nindex 1111111..2222222 100644\n--- a/src/a.txt\n+++ b/src/a.txt\n@@ -1,3 +1,4 @@ fn demo\n one\n-two\n+TWO\n+two and a half\n three\n@@ -10 +11 @@\n-ten\n+eleven\n";

#[test]
fn parses_hunks_with_line_numbers_and_ids() {
    let files = parse_unified(SAMPLE.as_bytes());
    assert_eq!(files.len(), 1);
    let file = &files[0];
    assert!(!file.binary && !file.incomplete);
    assert!(file.header.starts_with(b"diff --git a/src/a.txt"));
    assert_eq!(file.hunks.len(), 2);

    let first = &file.hunks[0];
    assert_eq!(
        (
            first.old_start,
            first.old_lines,
            first.new_start,
            first.new_lines
        ),
        (1, 3, 1, 4)
    );
    assert_eq!(first.header, b"@@ -1,3 +1,4 @@ fn demo");
    assert_eq!((first.added, first.removed), (2, 1));
    let kinds: Vec<_> = first.lines.iter().map(|l| l.kind).collect();
    assert_eq!(
        kinds,
        vec![
            LineKind::Context,
            LineKind::Remove,
            LineKind::Add,
            LineKind::Add,
            LineKind::Context
        ]
    );
    assert_eq!(first.lines[1].old_line, Some(2));
    assert_eq!(first.lines[1].new_line, None);
    assert_eq!(first.lines[3].new_line, Some(3));
    assert_eq!(first.lines[4].old_line, Some(3));
    assert_eq!(first.lines[4].new_line, Some(4));

    let second = &file.hunks[1];
    assert_eq!(
        (
            second.old_start,
            second.old_lines,
            second.new_start,
            second.new_lines
        ),
        (10, 1, 11, 1)
    );
    assert_ne!(first.id, second.id);
    assert!(first.id.starts_with('h') && first.id.len() == 17);
    assert_eq!(file.added(), 3);
    assert_eq!(file.removed(), 2);
}

#[test]
fn hunk_ids_are_deterministic_and_content_sensitive() {
    let a = parse_unified(SAMPLE.as_bytes());
    let b = parse_unified(SAMPLE.as_bytes());
    assert_eq!(a[0].hunks[0].id, b[0].hunks[0].id);
    assert_eq!(fingerprint(&a[0].hunks), fingerprint(&b[0].hunks));
    let changed = SAMPLE.replace("+TWO\n", "+Two\n");
    let c = parse_unified(changed.as_bytes());
    assert_ne!(a[0].hunks[0].id, c[0].hunks[0].id);
    assert_eq!(a[0].hunks[1].id, c[0].hunks[1].id);
    assert_ne!(fingerprint(&a[0].hunks), fingerprint(&c[0].hunks));
}

#[test]
fn hunk_id_has_a_pinned_value() {
    // Ids cross the IPC boundary and may be stored; a change here is a
    // breaking change of the apply contract.
    let files = parse_unified(b"@@ -1 +1 @@\n-a\n+b\n");
    assert_eq!(files[0].hunks[0].id, "h70ab2a4b279ccc5a");
}

#[test]
fn content_that_looks_like_headers_stays_inside_the_hunk() {
    let patch =
        "diff --git a/x b/x\n--- a/x\n+++ b/x\n@@ -1 +1 @@\n--- not a header\n+++ also not\n";
    let files = parse_unified(patch.as_bytes());
    assert_eq!(files.len(), 1);
    let hunk = &files[0].hunks[0];
    assert_eq!(hunk.lines[0].text, b"-- not a header");
    assert_eq!(hunk.lines[1].text, b"++ also not");
}

#[test]
fn no_newline_markers_attach_to_the_previous_line() {
    let patch = "diff --git a/x b/x\n--- a/x\n+++ b/x\n@@ -1 +1 @@\n-old\n\\ No newline at end of file\n+new\n";
    let hunk = &parse_unified(patch.as_bytes())[0].hunks[0];
    assert_eq!(hunk.lines.len(), 2);
    assert!(hunk.lines[0].no_newline);
    assert!(!hunk.lines[1].no_newline);
}

#[test]
fn crlf_lines_keep_their_carriage_return() {
    let patch = b"diff --git a/x b/x\n--- a/x\n+++ b/x\n@@ -1 +1 @@\n-a\r\n+b\r\n";
    let hunk = &parse_unified(patch)[0].hunks[0];
    assert_eq!(hunk.lines[0].text, b"a\r");
    assert_eq!(hunk.lines[1].text, b"b\r");
}

#[test]
fn non_utf8_content_round_trips_as_bytes_and_serializes_lossily() {
    let patch = b"diff --git a/x b/x\n--- a/x\n+++ b/x\n@@ -1 +1 @@\n-caf\xe9\n+ok\n";
    let hunk = &parse_unified(patch)[0].hunks[0];
    assert_eq!(hunk.lines[0].text, b"caf\xe9");
    let json = serde_json::to_value(&hunk.lines[0]).unwrap();
    assert_eq!(json["text"], "caf\u{fffd}");
    assert_eq!(json["kind"], "remove");
    assert_eq!(json["oldLine"], 1);
}

#[test]
fn zero_length_ranges_parse() {
    let patch = "diff --git a/x b/x\n--- a/x\n+++ b/x\n@@ -5,0 +6,2 @@\n+a\n+b\n";
    let hunk = &parse_unified(patch.as_bytes())[0].hunks[0];
    assert_eq!((hunk.old_start, hunk.old_lines), (5, 0));
    assert_eq!(hunk.lines[0].new_line, Some(6));
    assert_eq!(hunk.lines[1].new_line, Some(7));
}

#[test]
fn binary_files_have_no_hunks() {
    let patch = "diff --git a/img.png b/img.png\nindex 1..2 100644\nBinary files a/img.png and b/img.png differ\n";
    let files = parse_unified(patch.as_bytes());
    assert!(files[0].binary);
    assert!(files[0].hunks.is_empty());
}

#[test]
fn a_truncated_hunk_is_dropped_and_flagged() {
    let whole = "diff --git a/x b/x\n--- a/x\n+++ b/x\n@@ -1,2 +1,2 @@\n a\n-b\n+c\n@@ -9,3 +9,3 @@\n p\n-q\n+r\n s\n";
    for cut in 1..whole.len() {
        let files = parse_unified(&whole.as_bytes()[..cut]);
        if let Some(file) = files.first() {
            for hunk in &file.hunks {
                let old = hunk
                    .lines
                    .iter()
                    .filter(|l| l.kind != LineKind::Add)
                    .count() as u32;
                let new = hunk
                    .lines
                    .iter()
                    .filter(|l| l.kind != LineKind::Remove)
                    .count() as u32;
                assert_eq!((old, new), (hunk.old_lines, hunk.new_lines), "cut at {cut}");
            }
        }
    }
    let files = parse_unified(&whole.as_bytes()[..whole.len() - 4]);
    assert_eq!(files[0].hunks.len(), 1);
    assert!(files[0].incomplete);
    let complete = parse_unified(whole.as_bytes());
    assert_eq!(complete[0].hunks.len(), 2);
    assert!(!complete[0].incomplete);
}

#[test]
fn several_files_split_into_sections() {
    let patch = "diff --git a/a b/a\n--- a/a\n+++ b/a\n@@ -1 +1 @@\n-1\n+2\ndiff --git a/b b/b\nnew file mode 100644\n--- /dev/null\n+++ b/b\n@@ -0,0 +1 @@\n+hi\n";
    let files = parse_unified(patch.as_bytes());
    assert_eq!(files.len(), 2);
    assert_eq!(files[0].hunks.len(), 1);
    assert!(files[1].header.starts_with(b"diff --git a/b b/b"));
    assert_eq!(files[1].hunks[0].lines[0].text, b"hi");
}

#[test]
fn mode_only_changes_have_a_header_and_no_hunks() {
    let patch = "diff --git a/run.sh b/run.sh\nold mode 100644\nnew mode 100755\n";
    let files = parse_unified(patch.as_bytes());
    assert_eq!(files.len(), 1);
    assert!(files[0].hunks.is_empty());
    assert!(!files[0].binary);
}

#[test]
fn synthesized_added_file_numbers_lines_and_marks_a_missing_final_newline() {
    let (file, truncated) = synthesize_added_file(b"one\ntwo\nthree", 100);
    assert!(!truncated);
    let hunk = &file.hunks[0];
    assert_eq!(hunk.header, b"@@ -0,0 +1,3 @@");
    assert_eq!(hunk.lines.len(), 3);
    assert_eq!(hunk.lines[2].new_line, Some(3));
    assert!(hunk.lines[2].no_newline);
    assert!(!hunk.lines[1].no_newline);
    assert_eq!((hunk.added, hunk.removed), (3, 0));
}

#[test]
fn synthesized_added_file_is_cut_at_the_line_budget() {
    let content: Vec<u8> = (0..10)
        .flat_map(|i| format!("l{i}\n").into_bytes())
        .collect();
    let (file, truncated) = synthesize_added_file(&content, 4);
    assert!(truncated);
    assert_eq!(file.hunks[0].lines.len(), 4);
    assert_eq!(file.hunks[0].new_lines, 4);
}

#[test]
fn empty_added_file_has_no_hunks() {
    let (file, truncated) = synthesize_added_file(b"", 10);
    assert!(file.hunks.is_empty() && !truncated);
}

#[test]
fn line_counting_matches_numstat_conventions() {
    assert_eq!(count_lines(b""), 0);
    assert_eq!(count_lines(b"a"), 1);
    assert_eq!(count_lines(b"a\n"), 1);
    assert_eq!(count_lines(b"a\nb"), 2);
    assert_eq!(count_lines(b"\n\n"), 2);
}

#[test]
fn binary_sniff_looks_only_at_the_leading_window() {
    assert!(looks_binary(b"ab\0cd"));
    let mut late = vec![b'a'; BINARY_SNIFF_BYTES];
    late.push(0);
    assert!(!looks_binary(&late));
    assert!(!looks_binary(b""));
}

fn raw(parts: &[&str]) -> Vec<u8> {
    let mut out = Vec::new();
    for part in parts {
        out.extend_from_slice(part.as_bytes());
        out.push(0);
    }
    out
}

#[test]
fn matching_live_text_keeps_line_numbers_and_final_newlines() {
    let patch =
        parse_unified(b"@@ -2,2 +2,2 @@\n second\n-old\n+new\n\\ No newline at end of file\n")
            .remove(0);
    let original = "first\nsecond\nold\n";
    assert!(patch.matches_contents(original, "first\r\nsecond\r\nnew"));
    assert!(!patch.matches_contents(original, "first\nsecond\nnew\n"));
    assert!(!patch.matches_contents(original, "second\nnew"));
    assert!(!patch.matches_contents("first\nsecond\nother\n", "first\nsecond\nnew"));
}

#[test]
fn complete_patches_also_cover_unchanged_lines_and_pure_renames() {
    let patch = parse_unified(b"@@ -2 +2 @@\n-b\n+B\n@@ -4 +4 @@\n-d\n+D\n").remove(0);
    let original = "a\nb\nc\nd\ne\n";
    assert!(patch.matches_contents(original, "a\r\nB\r\nc\r\nD\r\ne\r\n"));
    for changed in ["x\nB\nc\nD\ne\n", "a\nB\nx\nD\ne\n", "a\nB\nc\nD\ne"] {
        assert!(!patch.matches_contents(original, changed), "{changed:?}");
    }
    let rename = parse_unified(b"diff --git a/x b/y\nrename from x\nrename to y\n").remove(0);
    assert!(rename.matches_contents(original, original));
    assert!(!rename.matches_contents(original, "later\n"));
}

#[test]
fn raw_paths_are_preserved_for_callers_outside_review() {
    let mut bytes = raw(&[":100644 000000 4804f74 0000000 D", "removed"]);
    bytes.pop();
    let rows = parse_raw_numstat_z(&bytes);
    assert_eq!(rows.len(), 1);
    assert_eq!(rows[0].path, "removed");
}

#[test]
fn a_deleted_conflict_needs_both_numstats() {
    let mut input = raw(&[
        ":000000 000000 0000000 0000000 U",
        "file",
        ":100644 000000 4804f74 0000000 D",
        "file",
        "0\t0\tfile",
    ]);
    assert!(parse_review_numstat_z(&input)[0].approximate);
    input.extend_from_slice(b"0\t1\tfile\0");
    let files = parse_review_numstat_z(&input);
    assert_eq!(files.len(), 1);
    assert_eq!(files[0].status, FileStatus::Unmerged);
    assert!(!files[0].approximate);
    assert_eq!(totals(&files).removed, 1);
}

#[test]
fn a_conflict_with_a_type_change_has_one_set_of_counts() {
    let files = parse_review_numstat_z(&raw(&[
        ":000000 100644 0000000 0000000 U",
        "file",
        ":120000 100644 eb5a316 0000000 T",
        "file",
        "0\t0\tfile",
        "2\t1\tfile",
    ]));
    assert_eq!(files.len(), 1);
    assert_eq!(files[0].status, FileStatus::Unmerged);
    assert_eq!((totals(&files).added, totals(&files).removed), (2, 1));
}

#[test]
fn a_conflict_and_its_worktree_edit_count_once() {
    let files = parse_review_numstat_z(&raw(&[
        ":000000 100644 0000000 0000000 U",
        "file",
        ":100644 100644 4804f74 0000000 M",
        "file",
        "0\t0\tfile",
        "4\t0\tfile",
    ]));
    assert_eq!(files.len(), 1);
    assert_eq!(files[0].status, FileStatus::Unmerged);
    assert_eq!((totals(&files).added, totals(&files).removed), (4, 0));
}

#[test]
fn incomplete_counts_do_not_mean_binary_or_zero_changes() {
    let record = ":100644 100644 aaa bbb M";
    for fields in [
        "?\t?\tfile",
        "1\t-\tfile",
        "2\tinvalid\tfile",
        "99999999999\t0\tfile",
    ] {
        let files = parse_review_numstat_z(&raw(&[record, "file", fields]));
        assert_eq!(files.len(), 1);
        assert!(files[0].approximate && !files[0].binary);
    }
    let mut cut = raw(&[record, "file", "2\t1\tfile"]);
    cut.pop();
    assert!(parse_review_numstat_z(&cut)[0].approximate);
    let binary = parse_review_numstat_z(&raw(&[record, "file", "-\t-\tfile"]));
    assert!(binary[0].binary && !binary[0].approximate);
}

#[test]
fn parses_raw_and_numstat_blocks() {
    let input = raw(&[
        ":100644 100644 aaa bbb M",
        "src/a b.txt",
        ":000000 100644 000 ccc A",
        "new.txt",
        ":100644 000000 ddd 000 D",
        "gone.txt",
        ":100644 100644 eee fff R087",
        "old name.txt",
        "caf\u{e9}.txt",
        ":100644 100644 111 222 M",
        "img.png",
        "3\t1\tsrc/a b.txt",
        "5\t0\tnew.txt",
        "0\t4\tgone.txt",
        "2\t2\t",
        "old name.txt",
        "caf\u{e9}.txt",
        "-\t-\timg.png",
    ]);
    let files = parse_raw_numstat_z(&input);
    assert_eq!(files.len(), 5);
    assert_eq!(files[0].path, "src/a b.txt");
    assert_eq!((files[0].added, files[0].removed), (3, 1));
    assert_eq!(files[0].status, FileStatus::Modified);
    assert_eq!(files[1].status, FileStatus::Added);
    assert_eq!(files[2].status, FileStatus::Deleted);
    assert_eq!(files[2].removed, 4);
    assert_eq!(files[3].status, FileStatus::Renamed);
    assert_eq!(files[3].path, "caf\u{e9}.txt");
    assert_eq!(files[3].old_path.as_deref(), Some("old name.txt"));
    assert_eq!((files[3].added, files[3].removed), (2, 2));
    assert!(files[4].binary);
    assert_eq!((files[4].added, files[4].removed), (0, 0));
    assert_eq!(
        totals(&files),
        DiffTotals {
            files: 5,
            added: 10,
            removed: 7,
            binary: 1
        }
    );
}

#[test]
fn a_path_that_starts_with_a_colon_is_not_mistaken_for_a_record() {
    let input = raw(&[":100644 100644 aaa bbb M", ":weird", "1\t1\t:weird"]);
    let files = parse_raw_numstat_z(&input);
    assert_eq!(files.len(), 1);
    assert_eq!(files[0].path, ":weird");
    assert_eq!(files[0].added, 1);
}

#[test]
fn flags_submodules_symlinks_and_unmerged_entries() {
    let input = raw(&[
        ":160000 160000 aaa bbb M",
        "vendor/lib",
        ":120000 120000 ccc ddd M",
        "link",
        ":100644 100644 000 000 U",
        "conflict.txt",
        "1\t1\tvendor/lib",
        "1\t1\tlink",
        "0\t0\tconflict.txt",
    ]);
    let files = parse_raw_numstat_z(&input);
    assert!(files[0].submodule && !files[0].symlink);
    assert!(files[1].symlink && !files[1].submodule);
    assert_eq!(files[2].status, FileStatus::Unmerged);
}

#[test]
fn empty_and_garbage_input_parse_to_nothing() {
    assert!(parse_raw_numstat_z(b"").is_empty());
    assert!(parse_raw_numstat_z(b"\0\0").is_empty());
}

#[test]
fn summary_serializes_camel_case_status() {
    let summary = DiffFileSummary {
        path: "a".into(),
        old_path: None,
        status: FileStatus::TypeChanged,
        added: 1,
        removed: 2,
        binary: false,
        submodule: false,
        symlink: false,
        approximate: true,
    };
    let json = serde_json::to_value(&summary).unwrap();
    assert_eq!(json["status"], "typeChanged");
    assert_eq!(json["oldPath"], serde_json::Value::Null);
    assert_eq!(json["approximate"], true);
}
