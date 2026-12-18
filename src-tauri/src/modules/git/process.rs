use std::collections::HashMap;
use std::ffi::{OsStr, OsString};
use std::path::Path;
use std::process::{Command, Stdio};
use std::sync::{Mutex, OnceLock};
use std::time::{Duration, Instant};

use crate::modules::git::errors::{GitError, Result};
use crate::modules::git::types::{
    GitOutput, TextSource, DEFAULT_TIMEOUT_SECS, MAX_FILE_BYTES, MAX_OUTPUT_BYTES,
    MAX_TIMEOUT_SECS, MIN_GIT_VERSION,
};
use crate::modules::proc::capture::{self, Limits};
#[cfg(windows)]
use crate::modules::workspace::validate_wsl_distro_name;
use crate::modules::workspace::WorkspaceEnv;

#[derive(Clone)]
enum Availability {
    Ok,
    NotInstalled,
    TooOld(String),
}

const AVAILABILITY_TTL: Duration = Duration::from_secs(60);

struct AvailabilityCache {
    value: Availability,
    checked_at: Instant,
}

static GIT_AVAILABILITY: OnceLock<Mutex<HashMap<String, AvailabilityCache>>> = OnceLock::new();

fn availability_cell() -> &'static Mutex<HashMap<String, AvailabilityCache>> {
    GIT_AVAILABILITY.get_or_init(|| Mutex::new(HashMap::new()))
}

fn prune_expired_availability_entries(cache: &mut HashMap<String, AvailabilityCache>) {
    cache.retain(|_, entry| entry.checked_at.elapsed() < AVAILABILITY_TTL);
}

fn workspace_cache_key(workspace: &WorkspaceEnv) -> String {
    match workspace {
        WorkspaceEnv::Local => "local".into(),
        WorkspaceEnv::Wsl { distro } => format!("wsl:{distro}"),
    }
}

pub fn ensure_git_available(workspace: &WorkspaceEnv) -> Result<()> {
    let cache_key = workspace_cache_key(workspace);
    let cached = {
        let mut guard = availability_cell()
            .lock()
            .expect("git availability poisoned");
        prune_expired_availability_entries(&mut guard);
        guard
            .get(&cache_key)
            .filter(|entry| entry.checked_at.elapsed() < AVAILABILITY_TTL)
            .map(|entry| entry.value.clone())
    };
    let value = match cached {
        Some(v) => v,
        None => {
            let fresh = check_git_availability(workspace);
            let mut guard = availability_cell()
                .lock()
                .expect("git availability poisoned");
            prune_expired_availability_entries(&mut guard);
            guard.insert(
                cache_key,
                AvailabilityCache {
                    value: fresh.clone(),
                    checked_at: Instant::now(),
                },
            );
            fresh
        }
    };
    match value {
        Availability::Ok => Ok(()),
        Availability::NotInstalled => Err(GitError::NotInstalled),
        Availability::TooOld(v) => Err(GitError::TooOld {
            found: v,
            required: MIN_GIT_VERSION,
        }),
    }
}

fn check_git_availability(workspace: &WorkspaceEnv) -> Availability {
    let output = match run_git(workspace, None, ["--version"], 10) {
        Ok(o) => o,
        Err(_) => return Availability::NotInstalled,
    };
    if output.timed_out || output.exit_code != Some(0) {
        return Availability::NotInstalled;
    }
    let stdout = String::from_utf8_lossy(&output.stdout);
    let version = parse_git_version(stdout.trim()).unwrap_or_else(|| "unknown".into());
    if !version_meets_minimum(&version, MIN_GIT_VERSION) {
        return Availability::TooOld(version);
    }
    Availability::Ok
}

fn parse_git_version(line: &str) -> Option<String> {
    line.split_whitespace()
        .find(|tok| tok.chars().next().is_some_and(|c| c.is_ascii_digit()))
        .map(|s| s.split('.').take(3).collect::<Vec<_>>().join("."))
}

fn version_meets_minimum(found: &str, required: &str) -> bool {
    let parse = |s: &str| -> Vec<u32> {
        s.split('.')
            .map(|p| p.parse::<u32>().unwrap_or(0))
            .collect()
    };
    let f = parse(found);
    let r = parse(required);
    for (i, &b) in r.iter().enumerate() {
        let a = f.get(i).copied().unwrap_or(0);
        if a > b {
            return true;
        }
        if a < b {
            return false;
        }
    }
    true
}

pub fn git_show_text(workspace: &WorkspaceEnv, repo_root: &str, spec: &str) -> Result<TextSource> {
    let output = run_git(
        workspace,
        Some(repo_root),
        [
            OsStr::new("show"),
            OsStr::new("--no-textconv"),
            OsStr::new(spec),
        ],
        DEFAULT_TIMEOUT_SECS,
    )?;
    if output.timed_out {
        return Err(GitError::TimedOut("git show"));
    }
    if output.exit_code != Some(0) {
        return Ok(TextSource::Missing);
    }
    Ok(decode_text(output.stdout))
}

pub fn git_stdout_line_opt<I, S>(
    workspace: &WorkspaceEnv,
    cwd: &str,
    args: I,
) -> Result<Option<String>>
where
    I: IntoIterator<Item = S>,
    S: AsRef<OsStr>,
{
    let output = run_git(workspace, Some(cwd), args, DEFAULT_TIMEOUT_SECS)?;
    if output.timed_out {
        return Err(GitError::TimedOut("git command"));
    }
    if output.exit_code != Some(0) {
        return Ok(None);
    }
    let stdout = std::str::from_utf8(&output.stdout).unwrap_or("");
    let line = stdout.lines().next().unwrap_or("").trim();
    if line.is_empty() {
        Ok(None)
    } else {
        Ok(Some(line.to_string()))
    }
}

/// Run git, returning multiple stdout lines (UTF-8). Empty trailing lines stripped.
pub fn git_stdout_lines<I, S>(workspace: &WorkspaceEnv, cwd: &str, args: I) -> Result<Vec<String>>
where
    I: IntoIterator<Item = S>,
    S: AsRef<OsStr>,
{
    let output = run_git(workspace, Some(cwd), args, DEFAULT_TIMEOUT_SECS)?;
    if output.timed_out {
        return Err(GitError::TimedOut("git command"));
    }
    if output.exit_code != Some(0) {
        return Ok(Vec::new());
    }
    let stdout = std::str::from_utf8(&output.stdout).unwrap_or("");
    Ok(stdout
        .lines()
        .map(|line| line.trim_end_matches('\r').to_string())
        .collect())
}

pub fn read_text_file(path: &Path) -> Result<TextSource> {
    let meta = match std::fs::symlink_metadata(path) {
        Ok(m) => m,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(TextSource::Missing),
        Err(e) => return Err(GitError::Io(e)),
    };
    if meta.file_type().is_symlink() {
        return Err(GitError::SymlinkRejected(path.to_path_buf()));
    }
    if !meta.is_file() {
        return Ok(TextSource::Missing);
    }
    let size = meta.len();
    if size > MAX_FILE_BYTES {
        return Err(GitError::FileTooLarge {
            path: path.to_path_buf(),
            size,
            max: MAX_FILE_BYTES,
        });
    }
    let bytes = std::fs::read(path)?;
    Ok(decode_text(bytes))
}

pub fn run_git<I, S>(
    workspace: &WorkspaceEnv,
    cwd: Option<&str>,
    args: I,
    timeout_secs: u64,
) -> Result<GitOutput>
where
    I: IntoIterator<Item = S>,
    S: AsRef<OsStr>,
{
    run_git_with(workspace, cwd, args, timeout_secs, RunOptions::default())
}

/// Like `run_git`, but kills git once it has produced `stdout_cap` bytes. For
/// listings whose tail is not wanted, so a huge result costs a bounded walk.
pub fn run_git_capped<I, S>(
    workspace: &WorkspaceEnv,
    cwd: Option<&str>,
    args: I,
    timeout_secs: u64,
    stdout_cap: usize,
) -> Result<GitOutput>
where
    I: IntoIterator<Item = S>,
    S: AsRef<OsStr>,
{
    run_git_full(
        workspace,
        cwd,
        args,
        timeout_secs,
        stdout_cap,
        RunMode::Capped,
        RunOptions::default(),
    )
}

/// Extras for the few invocations that need environment variables (a private
/// `GIT_INDEX_FILE`) or bytes on stdin (a patch, a path list).
#[derive(Default)]
pub struct RunOptions {
    pub env: Vec<(OsString, OsString)>,
    pub stdin: Option<Vec<u8>>,
    /// Defaults to `MAX_OUTPUT_BYTES` when zero.
    pub stdout_cap: usize,
}

pub fn run_git_with<I, S>(
    workspace: &WorkspaceEnv,
    cwd: Option<&str>,
    args: I,
    timeout_secs: u64,
    options: RunOptions,
) -> Result<GitOutput>
where
    I: IntoIterator<Item = S>,
    S: AsRef<OsStr>,
{
    let cap = if options.stdout_cap == 0 {
        MAX_OUTPUT_BYTES
    } else {
        options.stdout_cap
    };
    run_git_full(
        workspace,
        cwd,
        args,
        timeout_secs,
        cap,
        RunMode::Normal,
        options,
    )
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum RunMode {
    Normal,
    Capped,
    InspectLocal,
}

const LOCAL_ENV: [(&str, &str); 5] = [
    ("GIT_OPTIONAL_LOCKS", "0"),
    ("GIT_TERMINAL_PROMPT", "0"),
    ("GIT_NO_LAZY_FETCH", "1"),
    ("GIT_ALLOW_PROTOCOL", ""),
    ("GIT_NO_REPLACE_OBJECTS", "1"),
];

fn inspection_command(
    workspace: &WorkspaceEnv,
    cwd: Option<&str>,
    args: &[OsString],
) -> Result<Command> {
    // Older Git ignores GIT_NO_LAZY_FETCH but still enforces the empty
    // protocol allowlist. Pass both inside WSL through env, without a shell.
    let mut cmd = workspace_command(workspace, cwd, OsStr::new("git"), &LOCAL_ENV)?;
    cmd.args(["-c", "protocol.allow=never"]);
    #[cfg(windows)]
    if !workspace.is_wsl() {
        cmd.args(["-c", "core.longpaths=true"]);
    }
    cmd.args(args);
    Ok(cmd)
}

/// Worktree inspection must stay local even when a partial clone is missing
/// objects. Stop the process at the cap: a partial answer is never evidence
/// that a checkout is clean or that a branch has merged.
pub(super) fn inspect_local(
    repo: &super::utils::ResolvedGitDirectory,
    args: Vec<OsString>,
    stdin: Option<Vec<u8>>,
    cap: usize,
) -> Result<GitOutput> {
    let result = run_git_full(
        &repo.workspace,
        Some(&repo.git_path),
        args,
        DEFAULT_TIMEOUT_SECS,
        cap,
        RunMode::InspectLocal,
        RunOptions {
            stdin,
            ..Default::default()
        },
    );
    // core.longpaths covers files inside the checkout. Windows can still
    // reject CreateProcess's working directory before Git starts.
    #[cfg(windows)]
    if !repo.workspace.is_wsl()
        && repo.git_path.encode_utf16().count() >= 260
        && matches!(&result, Err(GitError::Io(e)) if matches!(e.raw_os_error(), Some(206 | 267)))
    {
        return Err(GitError::Unsupported(
            "Git cannot open this long worktree root. Move the checkout to a shorter path.",
        ));
    }
    result
}

pub(super) fn local_command(
    repo: &super::utils::ResolvedGitDirectory,
    args: Vec<OsString>,
) -> Result<Command> {
    configured_command(
        &repo.workspace,
        Some(&repo.git_path),
        args,
        RunMode::InspectLocal,
    )
}

fn configured_command(
    workspace: &WorkspaceEnv,
    cwd: Option<&str>,
    mut args: Vec<OsString>,
    mode: RunMode,
) -> Result<Command> {
    harden_inspection(&mut args);
    let mut cmd = if mode == RunMode::InspectLocal {
        inspection_command(workspace, cwd, &args)?
    } else {
        build_git_command(workspace, cwd, &args)?
    };
    cmd.env("GIT_TERMINAL_PROMPT", "0")
        .env("GIT_ASKPASS", "")
        .env("SSH_ASKPASS", "")
        .env("GIT_OPTIONAL_LOCKS", "0")
        .env("GCM_INTERACTIVE", "Never")
        .env("GCM_PROVIDER", "")
        .env("LC_ALL", "C")
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    // A repository or configuration redirect inherited from the launching shell
    // must never steer an invocation; callers that want one pass it in
    // `options.env`.
    for name in inherited_git_env_to_strip(std::env::vars_os().map(|(key, _)| key)) {
        cmd.env_remove(name);
    }
    crate::modules::proc::hide_console(&mut cmd);
    Ok(cmd)
}

fn run_git_full<I, S>(
    workspace: &WorkspaceEnv,
    cwd: Option<&str>,
    args: I,
    timeout_secs: u64,
    stdout_cap: usize,
    mode: RunMode,
    options: RunOptions,
) -> Result<GitOutput>
where
    I: IntoIterator<Item = S>,
    S: AsRef<OsStr>,
{
    let dur = Duration::from_secs(timeout_secs.clamp(1, MAX_TIMEOUT_SECS));
    if workspace.is_wsl() && !options.env.is_empty() {
        // `wsl.exe` does not forward the environment without WSLENV plumbing.
        return Err(GitError::command(
            "git",
            "environment overrides are not supported in WSL workspaces",
        ));
    }
    let args = args
        .into_iter()
        .map(|arg| arg.as_ref().to_os_string())
        .collect();
    let mut cmd = configured_command(workspace, cwd, args, mode)?;
    for (key, value) in &options.env {
        cmd.env(key, value);
    }
    cmd.stdin(if options.stdin.is_some() {
        Stdio::piped()
    } else {
        Stdio::null()
    });
    let captured = capture::run_with_input(
        &mut cmd,
        dur,
        Limits {
            stdout: stdout_cap,
            stderr: MAX_OUTPUT_BYTES,
            stop_on_stdout_cap: mode != RunMode::Normal,
        },
        options.stdin,
    )
    .map_err(|e| match e.kind() {
        std::io::ErrorKind::NotFound | std::io::ErrorKind::PermissionDenied => {
            GitError::Spawn(e.to_string())
        }
        _ => GitError::Io(e),
    })?;

    Ok(GitOutput {
        stdout: captured.stdout,
        stderr: captured.stderr,
        exit_code: captured.exit_code,
        timed_out: captured.timed_out,
        truncated: captured.stdout_truncated,
    })
}

// Fsmonitor is an executable repository setting, even for status. User-requested
// write hooks remain enabled; no passive diff surface needs external converters.
fn harden_inspection(args: &mut Vec<OsString>) {
    let mut command = 0;
    while command < args.len() {
        if args[command] == "-c" || args[command] == "-C" {
            command += 2;
        } else if args[command].to_string_lossy().starts_with('-') {
            command += 1;
        } else {
            break;
        }
    }
    if command < args.len() {
        if matches!(
            args[command].to_str(),
            Some("diff" | "show" | "log" | "diff-tree" | "diff-index" | "diff-files")
        ) {
            args.splice(
                command + 1..command + 1,
                ["--no-ext-diff".into(), "--no-textconv".into()],
            );
        }
        args.splice(
            command..command,
            // Git 2.23 treats "false" as a hook filename; an empty path disables it.
            ["-c".into(), "core.fsmonitor=".into()],
        );
    }
}

/// Variables that redirect git to another repository, object store, namespace
/// or configuration. Fixed names are always listed (removing an unset variable
/// is harmless); the numbered `GIT_CONFIG_KEY_<n>` / `GIT_CONFIG_VALUE_<n>`
/// pairs are matched against what is actually set.
const REDIRECTING_GIT_VARS: &[&str] = &[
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
];

pub(crate) fn inherited_git_env_to_strip(
    inherited: impl Iterator<Item = OsString>,
) -> Vec<OsString> {
    let mut out: Vec<OsString> = REDIRECTING_GIT_VARS.iter().map(OsString::from).collect();
    for key in inherited {
        let Some(name) = key.to_str() else {
            continue;
        };
        if name.starts_with("GIT_CONFIG_KEY_") || name.starts_with("GIT_CONFIG_VALUE_") {
            out.push(key);
        }
    }
    out
}

fn build_git_command(
    workspace: &WorkspaceEnv,
    cwd: Option<&str>,
    args: &[OsString],
) -> Result<Command> {
    let mut cmd = workspace_command(workspace, cwd, OsStr::new("git"), &[])?;
    cmd.args(args);
    Ok(cmd)
}

pub(crate) fn workspace_command(
    _workspace: &WorkspaceEnv,
    cwd: Option<&str>,
    program: &OsStr,
    env: &[(&str, &str)],
) -> Result<Command> {
    #[cfg(windows)]
    if let WorkspaceEnv::Wsl { distro } = _workspace {
        validate_wsl_distro_name(distro)
            .map_err(|_| GitError::command("unsafe WSL distro name", distro.clone()))?;
        let mut cmd = Command::new("wsl.exe");
        cmd.arg("-d").arg(distro);
        if let Some(cwd) = cwd.filter(|s| !s.is_empty()) {
            cmd.arg("--cd").arg(cwd);
        }
        cmd.arg("--exec");
        if !env.is_empty() {
            // wsl.exe does not forward per-command overrides from Windows.
            cmd.arg("/usr/bin/env");
            cmd.args(env.iter().map(|(key, value)| format!("{key}={value}")));
        }
        cmd.arg(program);
        return Ok(cmd);
    }

    let mut cmd = Command::new(program);
    cmd.envs(env.iter().copied());
    if let Some(dir) = cwd.filter(|s| !s.is_empty()) {
        cmd.current_dir(Path::new(dir));
    }
    Ok(cmd)
}

pub fn ensure_success(output: &GitOutput, context: &'static str) -> Result<()> {
    if output.timed_out {
        return Err(GitError::TimedOut(context));
    }
    if output.exit_code == Some(0) {
        return Ok(());
    }
    let stderr = String::from_utf8_lossy(&output.stderr).trim().to_string();
    let stdout = String::from_utf8_lossy(&output.stdout).trim().to_string();
    if let Some(err) = classify_auth_error(&stderr) {
        return Err(err);
    }
    let detail = if !stderr.is_empty() {
        stderr
    } else if !stdout.is_empty() {
        stdout
    } else {
        "unknown git error".into()
    };
    Err(GitError::CommandFailed { context, detail })
}

fn classify_auth_error(stderr: &str) -> Option<GitError> {
    let lower = stderr.to_ascii_lowercase();
    if lower.contains("could not read username")
        || lower.contains("could not read password")
        || lower.contains("authentication failed")
        || lower.contains("permission denied (publickey)")
        || lower.contains("invalid credentials")
    {
        return Some(GitError::AuthRequired(
            stderr.lines().next().unwrap_or(stderr).to_string(),
        ));
    }
    if lower.contains("host key verification failed") {
        return Some(GitError::HostKeyUnverified);
    }
    None
}

pub(crate) fn decode_text(bytes: Vec<u8>) -> TextSource {
    let sniff_len = bytes.len().min(8192);
    if bytes[..sniff_len].contains(&0) {
        return TextSource::Binary;
    }
    match String::from_utf8(bytes) {
        Ok(text) => TextSource::Text(text),
        Err(e) => TextSource::Text(String::from_utf8_lossy(&e.into_bytes()).into_owned()),
    }
}

#[cfg(test)]
#[path = "tests/process.rs"]
mod tests;
