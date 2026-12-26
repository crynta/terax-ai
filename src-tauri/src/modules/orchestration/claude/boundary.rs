//! Worker confinement. No changes to the person's Claude settings.
use super::*;

pub(super) fn prerequisites(platform: &str, runnable: impl Fn(&str) -> bool) -> Result<()> {
    match platform {
        "macos" => Ok(()),
        "linux" if runnable("bwrap") && runnable("socat") => Ok(()),
        "linux" => Err(error(Code::AgentUnavailable, "Claude worker needs a sandbox; install bubblewrap and socat, then try again.")),
        _ => Err(error(Code::AgentUnavailable, "Claude worker needs a sandbox; use macOS or Linux with bubblewrap and socat (Windows requires WSL2).")),
    }
}

pub(super) fn check() -> Result<()> {
    prerequisites(std::env::consts::OS, |name| {
        let Some(binary) = lsp::env::resolve_binary(name) else {
            return false;
        };
        let mut cmd = std::process::Command::new(binary);
        cmd.arg(if name == "socat" { "-V" } else { "--version" });
        launch::output(&mut cmd).is_ok_and(|out| out.status.success())
    })
}

pub(super) fn failure(text: &str) -> bool {
    text.lines().any(|line| {
        let line = line.trim().to_ascii_lowercase();
        line.contains("failed to initialize sandbox")
            || line.contains("sandbox initialization failed")
            || line.contains("sandbox failed to start")
    })
}

fn git(cwd: &Path, args: &[&str]) -> Result<String> {
    let mut cmd = std::process::Command::new("git");
    cmd.current_dir(cwd).args(args);
    for key in [
        "GIT_DIR",
        "GIT_COMMON_DIR",
        "GIT_WORK_TREE",
        "GIT_INDEX_FILE",
        "GIT_OBJECT_DIRECTORY",
        "GIT_ALTERNATE_OBJECT_DIRECTORIES",
    ] {
        cmd.env_remove(key);
    }
    let out = launch::output(&mut cmd)?;
    if !out.status.success() {
        return Err(unavailable());
    }
    String::from_utf8(out.stdout)
        .map(|s| s.trim().into())
        .map_err(|_| unavailable())
}

pub(super) fn git_writes(cwd: &Path) -> Result<Vec<PathBuf>> {
    // Ordinary folders have no Git exception. A .git entry must resolve cleanly.
    if !cwd.ancestors().any(|dir| dir.join(".git").exists()) {
        return Ok(vec![]);
    }
    let resolve = |flag| -> Result<PathBuf> {
        let raw = git(cwd, &["rev-parse", flag])?;
        std::fs::canonicalize(cwd.join(raw)).map_err(|_| unavailable())
    };
    let own = resolve("--git-dir")?;
    let common = resolve("--git-common-dir")?;
    if own == common {
        return Ok(vec![]);
    }
    // Only linked worktrees: never turn an arbitrary external git-dir into a grant.
    if own.parent() != Some(common.join("worktrees").as_path()) {
        return Err(unavailable());
    }
    let mut paths = vec![own, common.join("objects")];
    let branch = git(cwd, &["rev-parse", "--symbolic-full-name", "HEAD"])?;
    if branch != "HEAD" {
        if !branch.starts_with("refs/heads/")
            || branch.split('/').any(|p| p == ".." || p.is_empty())
        {
            return Err(unavailable());
        }
        for path in [common.join(&branch), common.join("logs").join(&branch)] {
            paths.push(PathBuf::from(format!("{}.lock", path.display())));
            paths.push(path);
        }
    }
    for path in &paths {
        if path
            .to_string_lossy()
            .contains(['*', '?', '[', ']', '{', '}', '(', ')', '\n', '\r'])
        {
            return Err(error(
                Code::AgentUnavailable,
                "Claude worker needs Git metadata paths without permission-pattern characters.",
            ));
        }
        let mut current = path.as_path();
        while current != common {
            if std::fs::symlink_metadata(current).is_ok_and(|m| m.file_type().is_symlink()) {
                return Err(error(
                    Code::AgentUnavailable,
                    "Claude worker cannot grant a symlinked Git metadata path.",
                ));
            }
            current = current.parent().ok_or_else(unavailable)?;
        }
    }
    Ok(paths)
}

/// Keep the worker's temp grant independent of inherited temp overrides.
pub(super) fn temp_dir() -> PathBuf {
    PathBuf::from(format!("/tmp/claude-{}", unsafe { libc::geteuid() }))
}

fn readonly_denies(cwd: &Path) -> Vec<String> {
    // The native sandbox is allow-only. Remove its project and home convenience
    // grants, plus the runtime's legacy shared temp grant; all other folders
    // remain unwritable by default. Leave only the per-uid Claude temp root.
    vec![
        cwd.to_string_lossy().into_owned(),
        "~".into(),
        "/tmp/claude".into(),
        "/private/tmp/claude".into(),
    ]
}

pub(super) fn check_path(path: &Path) -> Result<()> {
    let path = path.to_str().ok_or_else(unavailable)?;
    if path.contains(['*', '?', '[', ']', '{', '}', '(', ')', '\\', '\n', '\r']) {
        return Err(error(
            Code::AgentUnavailable,
            "Claude worker needs paths without permission-pattern characters.",
        ));
    }
    Ok(())
}

pub(super) const SENSITIVE_PATHS: &[&str] = &[
    ".env",
    ".env.*",
    ".ssh/**",
    ".aws/**",
    ".gnupg/**",
    ".git/**",
    ".git",
    ".kube/**",
    ".docker/**",
    ".azure/**",
    ".config/**",
    ".terraform.d/**",
    ".codex/**",
    ".claude/**",
    ".claude.json*",
    ".npmrc*",
    ".pypirc*",
    ".pgpass*",
    ".netrc*",
    "_netrc*",
    "id_rsa*",
    "id_dsa*",
    "id_ecdsa*",
    "id_ed25519*",
    "known_hosts*",
    "authorized_keys*",
    "htpasswd*",
    "credentials*",
    "secret.*",
    "secrets.*",
    "service*account*.json*",
    "*.pem*",
    "*.key*",
    "*.p12*",
    "*.pfx*",
    "*.asc*",
    "*.gpg*",
    "*.jks*",
    "*.keystore*",
];

// Auto can approve protected writes itself. Keep Claude's additional file-tool
// targets behind a human prompt (code.claude.com/docs/en/permission-modes#protected-paths).
const PROTECTED_EDITS: &[&str] = &[
    ".vscode/**",
    ".idea/**",
    ".husky/**",
    ".cargo/**",
    ".devcontainer/**",
    ".yarn/**",
    ".mvn/**",
    ".gitconfig",
    ".gitmodules",
    ".bashrc",
    ".bash_profile",
    ".bash_login",
    ".bash_aliases",
    ".bash_logout",
    ".zshrc",
    ".zprofile",
    ".zshenv",
    ".zlogin",
    ".zlogout",
    ".profile",
    ".envrc",
    ".yarnrc",
    ".yarnrc.yml",
    ".pnp.cjs",
    ".pnp.loader.mjs",
    ".pnpmfile.cjs",
    "bunfig.toml",
    ".bunfig.toml",
    ".bazelrc",
    ".bazelversion",
    ".bazeliskrc",
    ".pre-commit-config.yaml",
    "lefthook.yml",
    "lefthook.yaml",
    ".lefthook.yml",
    ".lefthook.yaml",
    "gradle-wrapper.properties",
    "maven-wrapper.properties",
    ".devcontainer.json",
    ".ripgreprc",
    "pyrightconfig.json",
    ".mcp.json",
    "remote-settings.json",
];

pub(super) fn configure(
    config: &mut Value,
    access: AccessProfile,
    cwd: &Path,
    git: &[PathBuf],
    workers: &Path,
) {
    let readonly = access.fs == FsAccess::ReadOnly;
    let mut writes = vec![];
    if readonly {
        writes.push(temp_dir().to_string_lossy().into_owned());
    }
    if !readonly {
        writes.push(cwd.to_string_lossy().into_owned());
        writes.extend(git.iter().map(|p| p.to_string_lossy().into_owned()));
    }
    config["sandbox"] = json!({
        "enabled":true,"failIfUnavailable":true,"allowUnsandboxedCommands":false,
        "autoAllowBashIfSandboxed":false,"excludedCommands":[],
        "filesystem":{"disabled":false,"denyRead":[workers],"allowWrite":writes,"denyWrite":if readonly {readonly_denies(cwd)} else {vec![]}},
        "network":{"strictAllowlist":!access.network,"allowedDomains":[],"deniedDomains":if access.network {vec![]} else {vec!["*"]},"allowLocalBinding":false,"allowAllUnixSockets":false}
    });
    config["env"]["CLAUDE_CODE_TMPDIR"] = json!(temp_dir());
    let permissions = &mut config["permissions"];
    permissions["blockWritesOutsideWorkingDirectories"] = json!(true);
    for tool in ["Read", "Edit"] {
        permissions["deny"]
            .as_array_mut()
            .unwrap()
            .push(json!(format!("{tool}(/{}/**)", workers.display())));
    }
    if readonly {
        return;
    }
    let own = || json!(format!("Edit(/{}/**)", cwd.display()));
    let ask = permissions["ask"].as_array_mut().unwrap();
    if access.approvals == ApprovalMode::Ask {
        ask.push(own());
        return;
    }
    ask.extend(
        SENSITIVE_PATHS
            .iter()
            .chain(PROTECTED_EDITS)
            .map(|path| json!(format!("Edit(//**/{path})"))),
    );
    // dontAsk denies prompts, including protected edits. Allow only this workspace.
    if access.approvals == ApprovalMode::Never {
        permissions["allow"].as_array_mut().unwrap().push(own());
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn prerequisite_failures_never_start_a_worker() {
        assert!(prerequisites("macos", |_| false).is_ok());
        assert!(prerequisites("linux", |_| true).is_ok());
        assert!(prerequisites("linux", |n| n == "bwrap").is_err());
        assert!(prerequisites("linux", |n| n == "socat").is_err());
        assert!(prerequisites("windows", |_| true).is_err());
        assert!(failure("[DEBUG] Failed to initialize sandbox: EPERM"));
        assert!(!failure("sandbox initialized"));
    }
    #[test]
    fn settings_confine_writes_network_and_retries() {
        for fs in [FsAccess::ReadOnly, FsAccess::WorkspaceWrite] {
            let a = AccessProfile {
                fs,
                network: false,
                approvals: ApprovalMode::Ask,
            };
            let mut cfg = json!({"permissions":{"ask":[], "deny":[]}});
            configure(
                &mut cfg,
                a,
                Path::new("/project"),
                &[PathBuf::from("/repo/.git/worktrees/one")],
                Path::new("/workers"),
            );
            assert_eq!(cfg["sandbox"]["enabled"], true);
            assert_eq!(cfg["sandbox"]["failIfUnavailable"], true);
            assert_eq!(cfg["sandbox"]["allowUnsandboxedCommands"], false);
            assert_eq!(cfg["sandbox"]["network"]["strictAllowlist"], true);
            assert_eq!(
                cfg["permissions"]["blockWritesOutsideWorkingDirectories"],
                true
            );
            if fs == FsAccess::ReadOnly {
                assert_eq!(
                    cfg["sandbox"]["filesystem"]["denyWrite"],
                    json!(["/project", "~", "/tmp/claude", "/private/tmp/claude"])
                );
                assert_eq!(
                    cfg["sandbox"]["filesystem"]["allowWrite"],
                    json!([temp_dir()])
                );
                assert_eq!(cfg["env"]["CLAUDE_CODE_TMPDIR"], json!(temp_dir()));
            } else {
                assert_eq!(
                    cfg["sandbox"]["filesystem"]["allowWrite"],
                    json!(["/project", "/repo/.git/worktrees/one"])
                );
                assert_eq!(cfg["permissions"]["ask"], json!(["Edit(//project/**)"]));
            }
        }
    }
    #[test]
    fn linked_worktree_git_grants_are_exact() {
        let temp = tempfile::tempdir().unwrap();
        let main = temp.path().join("main");
        let work = temp.path().join("work");
        std::fs::create_dir(&main).unwrap();
        git(&main, &["init"]).unwrap();
        git(
            &main,
            &[
                "-c",
                "user.name=Fixture",
                "-c",
                "user.email=fixture@example.invalid",
                "commit",
                "--allow-empty",
                "-m",
                "fixture",
            ],
        )
        .unwrap();
        git(
            &main,
            &[
                "worktree",
                "add",
                "-b",
                "fixture-worker",
                work.to_str().unwrap(),
            ],
        )
        .unwrap();
        let common = std::fs::canonicalize(main.join(".git")).unwrap();
        let paths = git_writes(&work).unwrap();
        assert_eq!(
            paths,
            vec![
                common.join("worktrees/work"),
                common.join("objects"),
                common.join("refs/heads/fixture-worker.lock"),
                common.join("refs/heads/fixture-worker"),
                common.join("logs/refs/heads/fixture-worker.lock"),
                common.join("logs/refs/heads/fixture-worker")
            ]
        );
        let nested = work.join("nested");
        std::fs::create_dir(&nested).unwrap();
        assert_eq!(git_writes(&nested).unwrap(), paths);
        assert!(!paths.contains(&common));
        assert!(!paths.contains(&common.join("config")));
        assert!(git_writes(&main).unwrap().is_empty());
        git(&work, &["checkout", "--detach"]).unwrap();
        assert_eq!(
            git_writes(&work).unwrap(),
            vec![common.join("worktrees/work"), common.join("objects")]
        );
    }

    #[test]
    #[ignore = "settings exporter for the owner-run native containment script"]
    fn export_native_boundary_fixture() {
        let root = PathBuf::from(std::env::var_os("TERAX_BOUNDARY_FIXTURE").expect("fixture path"));
        assert!(root
            .file_name()
            .unwrap()
            .to_string_lossy()
            .starts_with("terax-boundary-"));
        let cwd = std::fs::canonicalize(root.join("work")).unwrap();
        for (name, fs) in [
            ("write", FsAccess::WorkspaceWrite),
            ("read", FsAccess::ReadOnly),
        ] {
            let access = AccessProfile {
                fs,
                network: false,
                approvals: ApprovalMode::Ask,
            };
            let mut cfg =
                launch::settings(Path::new("/unused"), Path::new("/unused"), access, false);
            configure(
                &mut cfg,
                access,
                &cwd,
                &git_writes(&cwd).unwrap(),
                &root.join("workers"),
            );
            // No app/hook/server in this isolated containment test. Pre-approve
            // Bash and edits to exercise the sandbox after a person approves.
            cfg.as_object_mut().unwrap().remove("hooks");
            cfg["permissions"]["ask"] = json!([]);
            cfg["permissions"]["allow"] = json!(["Bash", format!("Edit(/{}/**)", cwd.display())]);
            launch::save(&root.join(format!("{name}.json")), cfg).unwrap();
        }
    }
}
