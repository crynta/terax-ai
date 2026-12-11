use super::*;

#[test]
fn repo_info_serializes_camel_case() {
    let info = GitRepoInfo {
        repo_root: "/repo".into(),
        branch: "main".into(),
        upstream: Some("origin/main".into()),
        is_detached: false,
    };
    let json = serde_json::to_value(&info).unwrap();
    assert_eq!(
        json,
        serde_json::json!({
            "repoRoot": "/repo",
            "branch": "main",
            "upstream": "origin/main",
            "isDetached": false,
        })
    );
}

#[test]
fn changed_file_serializes_all_fields_camel_case() {
    let file = GitChangedFile {
        path: "src/a.ts".into(),
        original_path: Some("src/old.ts".into()),
        index_status: "R".into(),
        worktree_status: " ".into(),
        staged: true,
        unstaged: false,
        untracked: false,
        status_label: "renamed".into(),
    };
    let json = serde_json::to_value(&file).unwrap();
    assert_eq!(
        json,
        serde_json::json!({
            "path": "src/a.ts",
            "originalPath": "src/old.ts",
            "indexStatus": "R",
            "worktreeStatus": " ",
            "staged": true,
            "unstaged": false,
            "untracked": false,
            "statusLabel": "renamed",
        })
    );
}

#[test]
fn status_snapshot_nests_changed_files() {
    let snapshot = GitStatusSnapshot {
        repo_root: "/repo".into(),
        branch: "main".into(),
        upstream: None,
        ahead: 2,
        behind: 1,
        is_detached: true,
        truncated: false,
        changed_files: vec![],
    };
    let json = serde_json::to_value(&snapshot).unwrap();
    assert_eq!(
        json,
        serde_json::json!({
            "repoRoot": "/repo",
            "branch": "main",
            "upstream": null,
            "ahead": 2,
            "behind": 1,
            "isDetached": true,
            "truncated": false,
            "changedFiles": [],
        })
    );
}

#[test]
fn panel_snapshot_allows_null_repo_and_status() {
    let panel = GitPanelSnapshot {
        repo: None,
        status: None,
    };
    let json = serde_json::to_value(&panel).unwrap();
    assert_eq!(json, serde_json::json!({ "repo": null, "status": null }));
}

#[test]
fn diff_content_result_keys_stay_camel_case() {
    let diff = GitDiffContentResult {
        original_content: "a".into(),
        modified_content: "b".into(),
        is_binary: false,
        fallback_patch: "".into(),
        truncated: true,
    };
    let json = serde_json::to_value(&diff).unwrap();
    for key in [
        "originalContent",
        "modifiedContent",
        "isBinary",
        "fallbackPatch",
        "truncated",
    ] {
        assert!(json.get(key).is_some(), "missing key {key}");
    }
}

#[test]
fn commit_result_and_file_change_keep_their_contract() {
    let commit = GitCommitResult {
        commit_sha: "abc123".into(),
        summary: "msg".into(),
    };
    assert_eq!(
        serde_json::to_value(&commit).unwrap(),
        serde_json::json!({ "commitSha": "abc123", "summary": "msg" })
    );

    let change = GitCommitFileChange {
        path: "f.rs".into(),
        original_path: None,
        status: "M".into(),
        status_label: "modified".into(),
        added: 3,
        removed: 4,
        is_binary: false,
    };
    let json = serde_json::to_value(&change).unwrap();
    assert_eq!(json["originalPath"], serde_json::Value::Null);
    for key in [
        "path",
        "status",
        "statusLabel",
        "added",
        "removed",
        "isBinary",
    ] {
        assert!(json.get(key).is_some(), "missing key {key}");
    }
}

#[test]
fn log_entry_stats_use_camel_case_names() {
    let entry = GitLogEntry {
        sha: "deadbeef".into(),
        short_sha: "deadbee".into(),
        author: "A".into(),
        author_email: "a@example.com".into(),
        timestamp_secs: 1_700_000_000,
        parents: vec!["p0".into()],
        subject: "s".into(),
        files_changed: 2,
        insertions: 10,
        deletions: 5,
    };
    let json = serde_json::to_value(&entry).unwrap();
    for key in [
        "shortSha",
        "authorEmail",
        "timestampSecs",
        "filesChanged",
        "insertions",
        "deletions",
    ] {
        assert!(json.get(key).is_some(), "missing key {key}");
    }
    assert_eq!(json["parents"], serde_json::json!(["p0"]));
}

#[test]
fn push_and_branch_results_serialize_as_named() {
    let push = GitPushResult {
        remote: Some("origin".into()),
        branch: None,
        pushed: true,
    };
    assert_eq!(
        serde_json::to_value(&push).unwrap(),
        serde_json::json!({ "remote": "origin", "branch": null, "pushed": true })
    );

    let branch = GitBranchEntry {
        name: "feature".into(),
        kind: "local".into(),
        worktree_path: None,
        is_head: false,
        is_detached: false,
    };
    let list = GitBranchListResult {
        branches: vec![branch],
    };
    assert_eq!(
        serde_json::to_value(&list).unwrap(),
        serde_json::json!({
            "branches": [{
                "name": "feature",
                "kind": "local",
                "worktreePath": null,
                "isHead": false,
                "isDetached": false,
            }],
        })
    );
}

#[test]
fn discard_entry_deserializes_from_camel_case_json() {
    let entry: DiscardEntry =
        serde_json::from_str(r#"{ "path": "x.txt", "untracked": true }"#).unwrap();
    assert_eq!(entry.path, "x.txt");
    assert!(entry.untracked);
}
