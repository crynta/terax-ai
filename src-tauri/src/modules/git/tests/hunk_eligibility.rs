use super::*;

#[test]
fn only_complete_plain_text_modifications_offer_hunk_selection() {
    let mut file = GitFileDiff {
        path: "a.txt".into(),
        old_path: None,
        status: FileStatus::Modified,
        unchanged: false,
        binary: false,
        submodule: false,
        symlink: false,
        added: 1,
        removed: 0,
        hunks: diff::synthesize_added_file(b"hello\n", 10).0.hunks,
        fingerprint: "f".into(),
        truncated: false,
        contents: None,
        contents_omitted: None,
        from: DiffSide::Index,
        to: DiffSide::Worktree { tree: None },
    };
    assert!(file.allows_hunk_selection());
    for status in [
        FileStatus::Added,
        FileStatus::Deleted,
        FileStatus::Renamed,
        FileStatus::Untracked,
    ] {
        file.status = status;
        assert!(!file.allows_hunk_selection());
    }
    file.status = FileStatus::Modified;
    for flags in [
        (true, false, false, false),
        (false, true, false, false),
        (false, false, true, false),
        (false, false, false, true),
    ] {
        (file.binary, file.submodule, file.symlink, file.truncated) = flags;
        assert!(!file.allows_hunk_selection());
    }
    file.truncated = false;
    file.hunks.clear();
    assert!(!file.allows_hunk_selection());
}
