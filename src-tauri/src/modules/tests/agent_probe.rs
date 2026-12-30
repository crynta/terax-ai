use std::path::{Path, PathBuf};
use std::time::Duration;

use terax_control_protocol::hook::AgentName;

use super::probe::{probe, Issue, Observation};
use super::{plan_at, Action};
use crate::modules::{lsp::resolve_binary_in, proc::capture::Captured, workspace::WorkspaceEnv};

#[derive(Clone, Copy, PartialEq, Eq)]
struct ImageId(u64);

fn complete(capture: Captured) -> Observation<ImageId> {
    Observation {
        image: ImageId(1),
        stdout_eof: true,
        stderr_eof: true,
        capture,
    }
}

fn fixture_path(agent: &str) -> PathBuf {
    std::env::temp_dir().join(format!("{agent}{}", std::env::consts::EXE_SUFFIX))
}

fn success(stdout: &[u8]) -> Captured {
    Captured {
        stdout: stdout.to_vec(),
        exit_code: Some(0),
        ..Captured::default()
    }
}

#[test]
fn short_gui_path_and_explicit_refresh_use_the_selected_binary_as_one_path() {
    let temp = tempfile::tempdir().unwrap();
    let gui = temp.path().join("gui");
    let tools = temp.path().join("user tools");
    std::fs::create_dir(&gui).unwrap();
    std::fs::create_dir(&tools).unwrap();
    let binary = tools.join(format!("codex{}", std::env::consts::EXE_SUFFIX));
    let refresh = |dirs: &[&Path], version: &[u8]| {
        let path = std::env::join_paths(dirs).unwrap().into_string().unwrap();
        probe(
            AgentName::Codex,
            &WorkspaceEnv::Local,
            |name| {
                resolve_binary_in(name, Some(path), temp.path().to_owned())
                    .map(|path| (path, ImageId(1)))
                    .ok_or(Issue::Absent)
            },
            |file, flag, timeout, limits| {
                assert_eq!(file, binary);
                assert_eq!(timeout, Duration::from_secs(2));
                assert!(limits.stop_on_stdout_cap);
                assert_eq!(limits.stderr, 1024);
                Ok(complete(match flag {
                    "--version" => success(version),
                    "--help" => success(b"Options:\n  -m, --model <MODEL>  Model to use\n"),
                    _ => panic!(),
                }))
            },
        )
    };

    let path = [gui.as_path(), tools.as_path()];
    assert_eq!(refresh(&path, b""), Err(Issue::Absent));
    std::fs::write(&binary, b"inert fixture").unwrap();
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        std::fs::set_permissions(&binary, std::fs::Permissions::from_mode(0o700)).unwrap();
    }
    assert_eq!(refresh(&[&gui], b""), Err(Issue::Absent));
    let found = refresh(&path, b"codex-cli 1.2.3\r\n").unwrap();
    assert_eq!(found.version, [1, 2, 3]);
    assert_eq!(found.model_option, Ok(()));
    assert_eq!(
        refresh(&path, b"codex-cli 1.2.4\n").unwrap().version,
        [1, 2, 4]
    );
    std::fs::remove_file(&binary).unwrap();
    assert_eq!(refresh(&path, b""), Err(Issue::Absent));
}

#[test]
fn no_local_fallback_for_wsl_shims_or_unrecognized_providers() {
    let wsl = WorkspaceEnv::Wsl {
        distro: "fixture".into(),
    };
    for (provider, env) in [
        (AgentName::Claude, wsl),
        (AgentName::Pi, WorkspaceEnv::Local),
        (AgentName::Gemini, WorkspaceEnv::Local),
    ] {
        assert_eq!(
            probe::<ImageId>(provider, &env, |_| panic!(), |_, _, _, _| panic!()),
            Err(Issue::Unsupported)
        );
    }
    #[cfg(windows)]
    assert_eq!(
        probe(
            AgentName::Codex,
            &WorkspaceEnv::Local,
            |_| Ok((
                PathBuf::from(r"\\wsl.localhost\fixture\bin\codex.exe"),
                ImageId(1)
            )),
            |_, _, _, _| panic!()
        ),
        Err(Issue::Unsupported)
    );
    for file in [
        "codex.ps1",
        "codex.cmd",
        "codex.bat",
        "other.exe",
        "codex --login",
    ] {
        let path = std::env::temp_dir().join(file);
        assert_eq!(
            probe(
                AgentName::Codex,
                &WorkspaceEnv::Local,
                |_| Ok((path, ImageId(1))),
                |_, _, _, _| panic!()
            ),
            Err(Issue::Unsupported)
        );
    }
}

#[test]
fn current_hooks_and_an_unavailable_provider_can_coexist() {
    let path = Path::new("fixture.json");
    let plan = plan_at("claude", Action::Install, path, None, false).unwrap();
    let current = plan_at("claude", Action::Install, path, plan.after, false).unwrap();
    assert!(!current.changed);
    assert_eq!(
        probe::<ImageId>(
            AgentName::Claude,
            &WorkspaceEnv::Local,
            |_| Err(Issue::Unavailable),
            |_, _, _, _| panic!()
        ),
        Err(Issue::Unavailable)
    );
}

#[test]
fn a_valid_version_survives_unknown_or_unavailable_capabilities() {
    let refresh = |help: Captured| {
        let mut reply = Some(help);
        probe(
            AgentName::Claude,
            &WorkspaceEnv::Local,
            |_| Ok((fixture_path("claude"), ImageId(1))),
            |_, flag, _, _| match flag {
                "--version" => Ok(complete(success(b"1.2.3 (Claude Code)\n"))),
                "--help" => Ok(complete(reply.take().unwrap())),
                _ => panic!(),
            },
        )
        .unwrap()
    };
    assert_eq!(
        refresh(success(b"Options:\n  --model <model>  Model\n")).model_option,
        Ok(())
    );
    for text in [
        "",
        "Options:\n  --other  Usage example\n           --model <model>  Model",
        "Options:\n  See --model <model>",
        "Options:\n  --model <model>-extra",
        "Options:\nExamples:\n  --model <model>",
    ] {
        let found = refresh(success(text.as_bytes()));
        assert_eq!(found.version, [1, 2, 3]);
        assert_eq!(found.model_option, Err(Issue::Unknown));
    }
    assert_eq!(
        refresh(success(b"Options:\n  --model <model>  \xff")).model_option,
        Err(Issue::Unknown)
    );
    assert_eq!(
        refresh(Captured {
            exit_code: Some(1),
            ..success(b"Options:\n  --model <model>  Model")
        })
        .model_option,
        Err(Issue::Unavailable)
    );
}

#[test]
fn both_observations_require_complete_pipes_for_the_resolved_image() {
    for failed_flag in ["--version", "--help"] {
        for failure in [
            "rejected",
            "cancelled",
            "replaced",
            "stdout open",
            "stderr open",
            "stdout capped",
            "stderr capped",
        ] {
            let mut calls = 0;
            let result = probe(
                AgentName::Codex,
                &WorkspaceEnv::Local,
                |_| Ok((fixture_path("codex"), ImageId(1))),
                |_, flag, _, _| {
                    let mut observation = complete(match flag {
                        "--version" => success(b"codex-cli 1.2.3\n"),
                        "--help" => success(b"Options:\n  -m, --model <MODEL>  Model\n"),
                        _ => panic!(),
                    });
                    calls += 1;
                    if flag == failed_flag {
                        match failure {
                            "rejected" => return Err(Issue::Unavailable),
                            "cancelled" => return Err(Issue::Cancelled),
                            "replaced" => observation.image = ImageId(2),
                            "stdout open" => observation.stdout_eof = false,
                            "stderr open" => observation.stderr_eof = false,
                            "stdout capped" => observation.capture.stdout_truncated = true,
                            "stderr capped" => observation.capture.stderr_truncated = true,
                            _ => unreachable!(),
                        }
                    }
                    Ok(observation)
                },
            );
            let reason = if failure == "cancelled" {
                Issue::Cancelled
            } else {
                Issue::Unavailable
            };
            assert_eq!(result, Err(reason), "{failed_flag} {failure}");
            assert_eq!(calls, if failed_flag == "--version" { 1 } else { 2 });
        }
    }
}

#[test]
fn untrusted_version_output_never_authorizes_a_second_request() {
    let good = || success(b"codex-cli 1.2.3\n");
    for (reply, reason) in [
        (
            Captured {
                timed_out: true,
                ..good()
            },
            Issue::TimedOut,
        ),
        (
            Captured {
                exit_code: Some(1),
                ..good()
            },
            Issue::Unavailable,
        ),
        (
            Captured {
                stdout_truncated: true,
                ..good()
            },
            Issue::Unavailable,
        ),
        (
            Captured {
                stderr_truncated: true,
                ..good()
            },
            Issue::Unavailable,
        ),
        (success(&[b'x'; 257]), Issue::Unavailable),
        (success(b"\xff"), Issue::Unknown),
        (success(b"1.2.3 (Claude Code)"), Issue::Unknown),
        (success(b"codex-cli +1.2.3"), Issue::Unknown),
        (success(b"codex-cli 01.2.3"), Issue::Unknown),
        (success(b"codex-cli 1.2.3\nextra"), Issue::Unknown),
        (success(b"codex-cli 1.2.3.4"), Issue::Unknown),
    ] {
        let mut response = Some(reply);
        assert_eq!(
            probe(
                AgentName::Codex,
                &WorkspaceEnv::Local,
                |_| Ok((fixture_path("codex"), ImageId(1))),
                |_, flag, _, _| {
                    assert_eq!(flag, "--version");
                    Ok(complete(response.take().unwrap()))
                }
            ),
            Err(reason)
        );
    }
}

#[test]
fn the_bounded_runner_gets_one_flag_per_invocation_and_no_stdin() {
    use std::process::{Command, Stdio};

    use crate::modules::proc::capture::run_with_cancellation;

    const VERSION: &[u8] = b"codex-cli 1.2.3\n";
    const HELP: &[u8] = b"Options:\n  -m, --model <MODEL>\n";
    let temp = tempfile::tempdir().unwrap();
    let tools = temp.path().join("tools with spaces");
    std::fs::create_dir(&tools).unwrap();
    let binary = tools.join(format!("codex{}", std::env::consts::EXE_SUFFIX));
    let source = concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/src/modules/tests/agent_probe_cli.rs"
    );
    assert!(Command::new("rustc")
        .args(["--edition=2021", "-C", "strip=debuginfo", source, "-o"])
        .arg(&binary)
        .status()
        .unwrap()
        .success());
    let identity = |path: &Path| std::fs::read(path).unwrap();
    for cancel_at_help in [false, true] {
        let mut flags = Vec::new();
        let result = probe(
            AgentName::Codex,
            &WorkspaceEnv::Local,
            |name| {
                let found = resolve_binary_in(
                    name,
                    Some(tools.to_str().unwrap().to_owned()),
                    temp.path().to_owned(),
                )
                .ok_or(Issue::Absent)?;
                assert_eq!(found, binary);
                Ok((found, identity(&binary)))
            },
            |file, flag, timeout, limits| {
                flags.push(flag.to_owned());
                let expected = match flag {
                    "--version" => VERSION,
                    "--help" => HELP,
                    _ => panic!(),
                };
                let image = identity(file);
                let mut command = Command::new(file);
                command
                    .arg(flag)
                    .env_clear()
                    .current_dir(temp.path())
                    .stdin(Stdio::null())
                    .stdout(Stdio::piped())
                    .stderr(Stdio::piped());
                let capture = run_with_cancellation(
                    &mut command,
                    timeout,
                    limits,
                    None,
                    Some(&|| cancel_at_help && flag == "--help"),
                )
                .map_err(|error| {
                    assert_eq!(error.kind(), std::io::ErrorKind::Interrupted);
                    Issue::Cancelled
                })?;
                assert_eq!(image, identity(file));
                Ok(Observation {
                    image,
                    stdout_eof: capture.stdout == expected,
                    stderr_eof: capture.stderr.is_empty(),
                    capture,
                })
            },
        );
        assert_eq!(flags, ["--version", "--help"]);
        if cancel_at_help {
            assert_eq!(result, Err(Issue::Cancelled));
        } else {
            let found = result.unwrap();
            assert_eq!(found.version, [1, 2, 3]);
            assert_eq!(found.model_option, Ok(()));
        }
    }
}
