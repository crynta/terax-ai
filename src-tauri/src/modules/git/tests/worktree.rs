use super::*;

const PORCELAIN: &str = "worktree /repo\nHEAD aaaaaaaa\nbranch refs/heads/main\n\nworktree /wt/feature\nHEAD bbbbbbbb\nbranch refs/heads/feature/x\nlocked in use by task\n\nworktree /wt/detached\nHEAD cccccccc\ndetached\nlocked\n\nworktree /wt/gone\nHEAD dddddddd\ndetached\nprunable gitdir file points to non-existent location\n\nworktree /bare\nbare\n";

#[test]
fn regenerable_means_a_dependency_or_cache_directory_anywhere_in_the_path() {
    for yes in [
        "node_modules/",
        "target/",
        ".venv/",
        "apps/web/node_modules/",
        "pkg/__pycache__/",
        ".next/",
        "node_modules/pkg/index.js",
    ] {
        assert!(is_regenerable(yes), "{yes}");
    }
    for no in [
        ".env",
        "local.sqlite",
        "data/",
        "secrets/prod.key",
        "dist/",
        "build/",
        "targets.txt",
        "my_node_modules/",
    ] {
        assert!(!is_regenerable(no), "{no}");
    }
}

#[test]
fn the_ignored_summary_counts_both_kinds_and_samples_only_the_data() {
    let mut listing = Vec::new();
    listing.extend_from_slice(b".env\0node_modules/\0local.sqlite\0target/\0\0");
    for i in 0..40 {
        listing.extend_from_slice(format!("data/f{i}\0").as_bytes());
    }
    let summary = summarize_ignored(&listing, |_| false);
    assert_eq!(summary.total, 42);
    assert_eq!(summary.regenerable, 2);
    assert_eq!(summary.sample.len(), MAX_IGNORED_SAMPLE);
    assert_eq!(&summary.sample[..2], [".env", "local.sqlite"]);
    assert_eq!(summarize_ignored(b"", |_| false), IgnoredSummary::default());
}

#[test]
fn existence_is_looked_up_through_the_workspace_env() {
    let dir = tempfile::tempdir().unwrap();
    let here = dir.path().to_string_lossy().into_owned();
    assert!(entry_exists(&WorkspaceEnv::Local, &here));
    assert!(!entry_exists(
        &WorkspaceEnv::Local,
        &format!("{here}/missing")
    ));
}

#[test]
fn parses_every_flag_of_the_porcelain_listing() {
    let entries = parse_worktree_list(PORCELAIN);
    assert_eq!(entries.len(), 5);
    assert!(entries[0].is_main && !entries[1].is_main);
    assert_eq!(entries[0].branch.as_deref(), Some("main"));
    assert_eq!(entries[0].head.as_deref(), Some("aaaaaaaa"));
    assert_eq!(entries[1].branch.as_deref(), Some("feature/x"));
    assert!(entries[1].locked);
    assert_eq!(entries[1].lock_reason.as_deref(), Some("in use by task"));
    assert!(entries[2].detached && entries[2].locked);
    assert_eq!(entries[2].lock_reason, None);
    assert!(entries[3].prunable);
    assert_eq!(
        entries[3].prunable_reason.as_deref(),
        Some("gitdir file points to non-existent location")
    );
    assert!(entries[4].bare);
}

#[test]
fn paths_with_spaces_and_unicode_survive_parsing() {
    let entries =
        parse_worktree_list("worktree /tmp/my repo/caf\u{e9}\nHEAD abc\nbranch refs/heads/main\n");
    assert_eq!(entries[0].path, "/tmp/my repo/caf\u{e9}");
}

#[test]
fn nul_fields_preserve_checkout_paths_and_lock_reasons() {
    let path = "C:/work trees/café";
    let other = "/repo/two\nlines\t ";
    let text = format!("worktree {path}\0HEAD abc\0branch refs/heads/main\0\0worktree {other}\0HEAD def\0detached\0locked two\nlines\0\0");
    let trees = parse_worktree_list(&text);
    assert_eq!(trees.len(), 2);
    assert_eq!(trees[0].path, path);
    assert_eq!(trees[1].path, other);
    assert!(trees[1].detached);
    assert_eq!(trees[1].lock_reason.as_deref(), Some("two\nlines"));
}

#[test]
fn incomplete_or_unrepresentable_worktree_lists_cannot_supply_paths() {
    let listing = |bytes: &[u8], truncated| GitOutput {
        stdout: bytes.to_vec(),
        stderr: Vec::new(),
        exit_code: Some(0),
        timed_out: false,
        truncated,
    };
    let valid = b"worktree /repo\0HEAD abc\0detached\0\0";
    assert!(decode_listing(&listing(valid, true), true).is_err());
    assert!(decode_listing(&listing(&valid[..valid.len() - 1], false), true).is_err());
    let incomplete = b"worktree /repo\0bare\0\0worktree /second\0\0";
    assert!(decode_listing(&listing(incomplete, false), true).is_err());
    let invalid = b"worktree /repo\0bare\0\0worktree /invalid\xff\0HEAD abc\0detached\0\0";
    assert!(decode_listing(&listing(invalid, false), true).is_err());

    let legacy = b"worktree /repo \nHEAD abc\ndetached\n\n";
    assert_eq!(
        decode_listing(&listing(legacy, false), false).unwrap()[0].path,
        "/repo "
    );
    let ambiguous = b"worktree /repo\ncontinued\nHEAD abc\ndetached\n\n";
    assert!(decode_listing(&listing(ambiguous, false), false).is_err());
}

#[test]
fn empty_listing_parses_to_nothing() {
    assert!(parse_worktree_list("").is_empty());
    assert!(parse_worktree_list("\n\n").is_empty());
}

#[test]
fn include_patterns_are_confined_to_the_repository() {
    for ok in [
        ".env",
        ".env.*",
        "config/local.json",
        "apps/*/.env",
        "**/.env.local",
        "dir/",
    ] {
        assert!(validate_include_pattern(ok).is_ok(), "{ok}");
    }
    for bad in [
        "",
        "/etc/passwd",
        "../secret",
        "a/../../b",
        "./x",
        "!x",
        ".git/config",
        "sub/.GIT/hooks",
        "C:/Windows",
        "a\\b",
        "a//b",
        "x\0y",
    ] {
        assert!(validate_include_pattern(bad).is_err(), "{bad:?}");
    }
}

#[test]
fn static_prefix_stops_at_the_first_wildcard_directory() {
    assert_eq!(static_prefix(".env"), "");
    assert_eq!(static_prefix("**/.env"), "");
    assert_eq!(static_prefix("apps/web/.env*"), "apps/web");
    assert_eq!(static_prefix("apps/*/.env"), "apps");
    assert_eq!(static_prefix("a/b/c/*.json"), "a/b/c");
}

#[test]
fn walk_depth_counts_the_components_a_pattern_can_reach() {
    assert_eq!(walk_depth(".env.*", ""), Some(1));
    assert_eq!(walk_depth("*/.env", ""), Some(2));
    assert_eq!(walk_depth("apps/*/.env", "apps"), Some(2));
    assert_eq!(walk_depth("apps/web/.env*", "apps/web"), Some(1));
    assert_eq!(walk_depth("a/b/c/*.json", "a/b/c"), Some(1));
    assert_eq!(walk_depth("**/.env", ""), None);
    assert_eq!(walk_depth("apps/**/.env", "apps"), None);
    assert_eq!(walk_depth("{a,b/c}/.env", ""), None);
}

fn sources(files: &[&str]) -> (tempfile::TempDir, PathBuf, tempfile::TempDir, PathBuf) {
    let src = tempfile::tempdir().unwrap();
    let dst = tempfile::tempdir().unwrap();
    let src_root = std::fs::canonicalize(src.path()).unwrap();
    let dst_root = std::fs::canonicalize(dst.path()).unwrap();
    for file in files {
        let path = src_root.join(file);
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::write(path, "x\n").unwrap();
    }
    (src, src_root, dst, dst_root)
}

#[test]
fn a_single_star_stays_inside_one_directory_and_a_double_star_crosses_them() {
    let files = [
        "apps/a/.env",
        "apps/a/deep/.env",
        "apps/a/deep/er/.env",
        ".env.local",
        "sub/.env.local",
        "top.local",
        "sub/nested.local",
    ];
    let (_s, src, _d, dst) = sources(&files);
    let report = copy_included(
        &src,
        &dst,
        &["apps/*/.env".into(), ".env.*".into(), "*.local".into()],
    );
    assert_eq!(
        report.copied,
        vec![".env.local", "apps/a/.env", "top.local"],
        "{report:?}"
    );

    let (_s, src, _d, dst) = sources(&files);
    let report = copy_included(&src, &dst, &["apps/**/.env".into()]);
    assert_eq!(
        report.copied,
        vec!["apps/a/.env", "apps/a/deep/.env", "apps/a/deep/er/.env"]
    );
}

#[test]
fn a_wildcard_include_never_walks_the_repository_dependency_and_cache_trees() {
    let (_s, src, _d, dst) = sources(&[
        "src/.env.local",
        "target/debug/.env.local",
        "node_modules/pkg/.env.local",
        ".venv/lib/.env.local",
        ".cache/x/.env.local",
        "packages/web/.next/.env.local",
        "packages/web/.env.local",
    ]);
    let report = copy_included(&src, &dst, &["**/.env.local".into()]);
    assert_eq!(
        report.copied,
        vec!["packages/web/.env.local", "src/.env.local"],
        "{report:?}"
    );
    assert!(!dst.join("target").exists() && !dst.join(".venv").exists());
}

#[test]
fn a_probe_is_conclusive_only_when_git_finished_it() {
    use crate::modules::git::types::GitOutput;
    let output = |exit_code, timed_out, truncated| GitOutput {
        stdout: Vec::new(),
        stderr: Vec::new(),
        exit_code,
        timed_out,
        truncated,
    };
    assert!(probe_conclusive(&output(Some(0), false, false)));
    assert!(!probe_conclusive(&output(Some(1), false, false)));
    assert!(!probe_conclusive(&output(None, false, false)));
    assert!(!probe_conclusive(&output(Some(0), true, false)));
    assert!(!probe_conclusive(&output(Some(0), false, true)));
}

#[test]
fn project_slug_is_stable_readable_and_distinguishes_same_named_repos() {
    let a = default_location_slug(Path::new("/work/one/My App"));
    let b = default_location_slug(Path::new("/work/two/My App"));
    assert!(a.starts_with("my-app-"));
    assert_ne!(a, b);
    assert_eq!(a, default_location_slug(Path::new("/work/one/My App")));
}

#[test]
fn claimed_directories_never_collide() {
    let dir = tempfile::tempdir().unwrap();
    let first = claim_directory(dir.path(), "task").unwrap();
    let second = claim_directory(dir.path(), "task").unwrap();
    let third = claim_directory(dir.path(), "task").unwrap();
    assert_eq!(first.file_name().unwrap(), "task");
    assert_eq!(second.file_name().unwrap(), "task-2");
    assert_eq!(third.file_name().unwrap(), "task-3");
}

#[test]
fn status_parsing_separates_changes_from_untracked_and_skips_rename_sources() {
    let bytes = b" M src/a.rs\0A  new.rs\0?? scratch.txt\0R  moved.rs\0old.rs\0 D gone.rs\0!! ignored\0UU both.rs\0";
    let (changed, untracked) = parse_status_v1(bytes);
    assert_eq!(untracked, 1);
    let paths: Vec<_> = changed
        .iter()
        .map(|c| (c.path.as_str(), c.status))
        .collect();
    assert_eq!(
        paths,
        vec![
            ("src/a.rs", FileStatus::Modified),
            ("new.rs", FileStatus::Added),
            ("moved.rs", FileStatus::Renamed),
            ("gone.rs", FileStatus::Deleted),
            ("both.rs", FileStatus::Unmerged),
        ]
    );
}

#[test]
fn copying_respects_confinement_and_never_overwrites() {
    let src = tempfile::tempdir().unwrap();
    let dst = tempfile::tempdir().unwrap();
    let src_root = std::fs::canonicalize(src.path()).unwrap();
    let dst_root = std::fs::canonicalize(dst.path()).unwrap();
    std::fs::write(src_root.join(".env"), "SECRET=1\n").unwrap();
    std::fs::create_dir_all(src_root.join("apps/web")).unwrap();
    std::fs::write(src_root.join("apps/web/.env.local"), "A=1").unwrap();
    std::fs::create_dir_all(src_root.join("node_modules/x")).unwrap();
    std::fs::write(src_root.join("node_modules/x/.env.local"), "skip me").unwrap();
    std::fs::write(dst_root.join("keep.txt"), "mine").unwrap();
    std::fs::write(src_root.join("keep.txt"), "theirs").unwrap();
    #[cfg(unix)]
    {
        let outside = tempfile::tempdir().unwrap();
        std::fs::write(outside.path().join("stolen"), "x").unwrap();
        std::os::unix::fs::symlink(outside.path().join("stolen"), src_root.join("link")).unwrap();
        std::os::unix::fs::symlink(outside.path(), src_root.join("dir-link")).unwrap();
        let report = copy_included(
            &src_root,
            &dst_root,
            &["link".into(), "dir-link/stolen".into()],
        );
        assert!(report.copied.is_empty());
        let reasons: Vec<_> = report.skipped.iter().map(|s| s.reason.as_str()).collect();
        assert_eq!(reasons, vec!["outside-repository", "symlink"]);
        assert!(!dst_root.join("stolen").exists());
    }
    let report = copy_included(
        &src_root,
        &dst_root,
        &[
            ".env".into(),
            "**/.env.local".into(),
            "keep.txt".into(),
            "missing".into(),
        ],
    );
    assert_eq!(report.copied, vec![".env", "apps/web/.env.local"]);
    assert_eq!(report.skipped.len(), 1);
    assert_eq!(report.skipped[0].reason, "already-exists");
    assert_eq!(
        std::fs::read_to_string(dst_root.join("keep.txt")).unwrap(),
        "mine"
    );
    assert_eq!(
        std::fs::read_to_string(dst_root.join(".env")).unwrap(),
        "SECRET=1\n"
    );
    assert!(!dst_root.join("node_modules").exists());
}
