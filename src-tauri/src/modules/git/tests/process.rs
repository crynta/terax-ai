#[cfg(windows)]
use super::build_git_command;
use super::{
    availability_for_version, classify_auth_error, decode_text, harden_inspection,
    parse_git_version, prune_expired_availability_entries, version_meets_minimum, Availability,
    AvailabilityCache, AVAILABILITY_TTL,
};
use crate::modules::git::errors::GitError;
use crate::modules::git::types::TextSource;
#[cfg(windows)]
use crate::modules::workspace::WorkspaceEnv;
use std::collections::HashMap;
use std::ffi::OsString;
use std::time::{Duration, Instant};

#[test]
fn incomplete_stdout_never_reaches_git_as_an_empty_or_partial_diff() {
    use crate::modules::proc::capture::Captured;

    for stdout in [Vec::new(), b"diff --git a/file b/file\n".to_vec()] {
        let captured = Captured {
            stdout,
            exit_code: Some(0),
            stdout_truncated: true,
            ..Default::default()
        };
        let mut args = vec!["--literal-pathspecs".into(), "diff".into()];
        assert!(matches!(
            super::git_output(captured, harden_inspection(&mut args)),
            Err(GitError::Unsupported(_))
        ));
    }
}

#[test]
fn incomplete_stdout_does_not_turn_a_successful_write_into_a_failure() {
    use crate::modules::proc::capture::Captured;

    for command in ["rm", "restore", "fetch"] {
        let mut args = vec!["--literal-pathspecs".into(), command.into()];
        let output = super::git_output(
            Captured {
                stdout_truncated: true,
                exit_code: Some(0),
                ..Default::default()
            },
            harden_inspection(&mut args),
        )
        .unwrap();
        super::ensure_success(&output, "write").unwrap();
    }
}

#[test]
fn a_timed_out_patch_is_not_a_capped_result() {
    use crate::modules::proc::capture::Captured;

    let mut args = vec!["-c".into(), "core.quotepath=false".into(), "diff".into()];
    let result = super::git_output(
        Captured {
            stdout_truncated: true,
            timed_out: true,
            ..Default::default()
        },
        harden_inspection(&mut args),
    );
    assert!(matches!(result, Err(GitError::TimedOut(_))));
}

#[test]
fn a_capped_binary_addition_keeps_its_file_type() {
    use crate::modules::git::{operations, testutil::TestRepo, types::MAX_OUTPUT_BYTES};

    let repo = TestRepo::new();
    repo.write_bytes("base", b"before\n");
    repo.commit_all("base");
    let path = "data.bin";
    repo.write_bytes(path, &vec![0; MAX_OUTPUT_BYTES + 1]);
    repo.git(&["add", path]);
    let staged =
        operations::diff_content(&repo.registry, &repo.path(), path, true, None, &repo.ws).unwrap();
    assert!(staged.is_binary);
    assert!(staged.truncated);
}

#[test]
fn a_small_patch_does_not_make_two_capped_blobs_complete() {
    use crate::modules::git::{operations, testutil::TestRepo, types::MAX_OUTPUT_BYTES};

    let repo = TestRepo::new();
    let path = "large.txt";
    let mut text = vec![b'x'; MAX_OUTPUT_BYTES];
    for line in text.as_chunks_mut::<64>().0 {
        line[63] = b'\n';
    }
    text.extend_from_slice(b"before\n");
    repo.write_bytes(path, &text);
    repo.commit_all("base");
    text.truncate(MAX_OUTPUT_BYTES);
    text.extend_from_slice(b"after\n");
    repo.write_bytes(path, &text);
    repo.git(&["add", path]);

    let staged =
        operations::diff_content(&repo.registry, &repo.path(), path, true, None, &repo.ws).unwrap();
    let sha = repo.commit_all("edit");
    let committed =
        operations::commit_file_diff(&repo.registry, &repo.path(), &sha, path, None, &repo.ws)
            .unwrap();
    for diff in [staged, committed] {
        assert!(diff.fallback_patch.contains("-before\n+after\n"));
        assert!(diff.truncated);
        assert!(diff.original_content.is_empty() && diff.modified_content.is_empty());
    }

    text.truncate(MAX_OUTPUT_BYTES);
    repo.write_bytes(path, &text);
    let working =
        operations::diff_content(&repo.registry, &repo.path(), path, false, None, &repo.ws)
            .unwrap();
    assert!(working.truncated);
    assert!(working.fallback_patch.contains("-after\n"));
    assert_eq!(working.modified_content.len(), MAX_OUTPUT_BYTES);

    repo.git(&["add", path]);
    text[0] = b'y';
    repo.write_bytes(path, &text);
    let complete =
        operations::diff_content(&repo.registry, &repo.path(), path, false, None, &repo.ws)
            .unwrap();
    assert!(!complete.truncated);
    assert_eq!(complete.original_content.len(), MAX_OUTPUT_BYTES);
    assert_ne!(complete.original_content, complete.modified_content);
}

#[test]
fn inspection_disables_fsmonitor_as_an_empty_hook_path_for_git_2_23() {
    let mut args: Vec<OsString> = ["-c", "core.fsmonitor=false", "status", "--porcelain"]
        .into_iter()
        .map(OsString::from)
        .collect();
    harden_inspection(&mut args);
    assert_eq!(
        args,
        [
            "-c",
            "core.fsmonitor=false",
            "-c",
            "core.fsmonitor=",
            "status",
            "--porcelain"
        ]
        .map(OsString::from)
    );
}

#[test]
fn inherited_redirects_are_all_stripped_but_unrelated_config_is_kept() {
    let inherited = [
        "PATH",
        "HOME",
        "GIT_CONFIG_GLOBAL",
        "GIT_CONFIG_NOSYSTEM",
        "GIT_CEILING_DIRECTORIES",
        "GIT_CONFIG_KEY_0",
        "GIT_CONFIG_VALUE_0",
        "GIT_CONFIG_KEY_12",
        "GIT_AUTHOR_NAME",
    ]
    .map(std::ffi::OsString::from);
    let strip: Vec<String> = super::inherited_git_env_to_strip(inherited.into_iter())
        .into_iter()
        .map(|n| n.to_string_lossy().into_owned())
        .collect();
    for must in [
        "GIT_DIR",
        "GIT_WORK_TREE",
        "GIT_INDEX_FILE",
        "GIT_COMMON_DIR",
        "GIT_OBJECT_DIRECTORY",
        "GIT_ALTERNATE_OBJECT_DIRECTORIES",
        "GIT_NAMESPACE",
        "GIT_PREFIX",
        "GIT_CONFIG_COUNT",
        "GIT_CONFIG_PARAMETERS",
        "GIT_CONFIG_KEY_0",
        "GIT_CONFIG_VALUE_0",
        "GIT_CONFIG_KEY_12",
    ] {
        assert!(strip.iter().any(|n| n == must), "{must} must be stripped");
    }
    for keep in [
        "PATH",
        "HOME",
        "GIT_CONFIG_GLOBAL",
        "GIT_CONFIG_NOSYSTEM",
        "GIT_AUTHOR_NAME",
        // A deliberate user bound on repository discovery, not a redirect.
        "GIT_CEILING_DIRECTORIES",
    ] {
        assert!(!strip.iter().any(|n| n == keep), "{keep} must be kept");
    }
}

#[test]
fn extracts_simple_version() {
    assert_eq!(
        parse_git_version("git version 2.42.0"),
        Some("2.42.0".into())
    );
}

#[test]
fn extracts_apple_version() {
    assert_eq!(
        parse_git_version("git version 2.39.3 (Apple Git-145)"),
        Some("2.39.3".into())
    );
}

#[test]
fn version_compare() {
    assert!(version_meets_minimum("2.23.0", "2.23"));
    assert!(version_meets_minimum("2.40.1", "2.23"));
    assert!(version_meets_minimum("3.0.0", "2.23"));
    assert!(!version_meets_minimum("2.22.0", "2.23"));
    assert!(!version_meets_minimum("1.9.5", "2.23"));
    // patch component must not regress the comparison
    assert!(version_meets_minimum("2.23.5", "2.23.4"));
    assert!(!version_meets_minimum("2.23.3", "2.23.4"));
}

#[test]
fn older_supported_git_keeps_live_diffs_without_tree_attributes() {
    for (version, supported) in [("2.23.0", false), ("2.40.9", false), ("2.41.0", true)] {
        let Availability::Ok(capabilities) = availability_for_version(version.into()) else {
            panic!("expected supported Git {version}");
        };
        assert_eq!(capabilities.tree_attributes, supported);
    }
}

#[test]
fn prunes_expired_workspace_availability_entries() {
    let mut cache = HashMap::from([
        (
            "local".to_string(),
            AvailabilityCache {
                value: availability_for_version("2.41.0".into()),
                checked_at: Instant::now(),
            },
        ),
        (
            "wsl:Ubuntu".to_string(),
            AvailabilityCache {
                value: Availability::NotInstalled,
                checked_at: Instant::now() - AVAILABILITY_TTL - Duration::from_secs(1),
            },
        ),
    ]);

    prune_expired_availability_entries(&mut cache);

    assert!(cache.contains_key("local"));
    assert!(!cache.contains_key("wsl:Ubuntu"));
}

#[cfg(windows)]
#[test]
fn builds_wsl_git_command_with_cd_and_exec() {
    let cmd = build_git_command(
        &WorkspaceEnv::Wsl {
            distro: "Ubuntu".into(),
        },
        Some("/home/vinicios/Nova pasta/repo"),
        &[OsString::from("status"), OsString::from("--short")],
    )
    .expect("valid WSL distro");
    let program = cmd.get_program().to_string_lossy().into_owned();
    let args: Vec<String> = cmd
        .get_args()
        .map(|arg| arg.to_string_lossy().into_owned())
        .collect();
    assert_eq!(program, "wsl.exe");
    assert_eq!(
        args,
        vec![
            "-d",
            "Ubuntu",
            "--cd",
            "/home/vinicios/Nova pasta/repo",
            "--exec",
            "git",
            "status",
            "--short",
        ]
    );
}

#[cfg(windows)]
#[test]
fn rejects_unsafe_wsl_distro_name_for_git_command() {
    let err = build_git_command(
        &WorkspaceEnv::Wsl {
            distro: "../Ubuntu".into(),
        },
        None,
        &[],
    )
    .unwrap_err();
    assert!(err.to_string().contains("unsafe WSL distro name"));
}

#[test]
fn detects_common_auth_failures_case_insensitively() {
    for stderr in [
        "fatal: could not read Username for 'https://github.com': terminal prompts disabled",
        "error: could not read Password for 'https://example.com': No such device",
        "remote: Authentication FAILED for the repository",
        "git@github.com: Permission denied (publickey).",
        "fatal: Invalid credentials for 'https://github.com'",
    ] {
        let err = classify_auth_error(stderr).expect("auth error detected");
        assert!(matches!(err, GitError::AuthRequired(_)));
    }
}

#[test]
fn host_key_verification_is_classified_separately() {
    let err = classify_auth_error(
        "@@@@@@@@@@@@@@@@@@@@@@@\nHost key verification failed.\nfatal: Could not read from remote repository.",
    )
    .expect("host key failure detected");
    assert!(matches!(err, GitError::HostKeyUnverified));
    assert!(!matches!(err, GitError::AuthRequired(_)));
}

#[test]
fn auth_error_carries_first_stderr_line() {
    let err = classify_auth_error("remote: denied\nfatal: could not read username\nmore detail")
        .expect("auth error");
    match err {
        GitError::AuthRequired(line) => assert_eq!(line, "remote: denied"),
        other => panic!("expected AuthRequired, got {other:?}"),
    }
}

#[test]
fn classifies_host_key_verification_failure() {
    assert!(matches!(
        classify_auth_error("fatal: Host key verification failed."),
        Some(GitError::HostKeyUnverified)
    ));
}

#[test]
fn leaves_unrelated_stderr_untouched() {
    assert!(
        classify_auth_error("fatal: not a git repository (or any of the parent directories)")
            .is_none()
    );
    assert!(classify_auth_error("").is_none());
    assert!(
        classify_auth_error("error: RPC failed because the HTTP client could not connect")
            .is_none()
    );
}

#[test]
fn decode_text_flags_nulls_as_binary() {
    let mut bytes = b"hello".to_vec();
    bytes.push(0);
    bytes.extend_from_slice(b"world");
    assert!(matches!(decode_text(bytes), TextSource::Binary));
}

#[test]
fn decode_text_passes_ascii_through() {
    let expected = "main\n5c2f4cd fix(ai): route status-bar AI button\n";
    let bytes = expected.as_bytes().to_vec();
    match decode_text(bytes) {
        TextSource::Text(text) => assert_eq!(text, expected),
        TextSource::Binary => panic!("expected text, got binary"),
        TextSource::Missing => panic!("expected text, got missing"),
    }
}

#[test]
fn decode_text_lossy_for_invalid_utf8() {
    let bytes = vec![b'a', 0xFF, b'b'];
    match decode_text(bytes) {
        TextSource::Text(s) => assert_eq!(s, "a\u{FFFD}b"),
        TextSource::Binary => panic!("expected text, got binary"),
        TextSource::Missing => panic!("expected text, got missing"),
    }
}

#[test]
fn decode_text_binary_sniff_is_bounded() {
    let mut bytes = vec![b'a'; 8192];
    bytes.push(0);
    match decode_text(bytes) {
        TextSource::Text(_) => {}
        TextSource::Binary => panic!("null beyond the sniff window must not be detected"),
        TextSource::Missing => panic!("expected text, got missing"),
    }
}

#[test]
fn decode_text_null_at_sniff_boundary() {
    let mut within = vec![b'a'; 8191];
    within.push(0);
    assert!(matches!(decode_text(within), TextSource::Binary));
}
