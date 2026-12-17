//! Linked worktrees for tasks: listing, creating (with a collision-safe
//! default location under the app's data directory and optional copying of
//! ignored files such as `.env`), removing with an explicit dirty / unmerged
//! report, and pruning. Every worktree root that git hands back is authorized
//! only as a root derived from its parent repository.

use std::collections::HashSet;
use std::io;
use std::path::{Component, Path, PathBuf};

use globset::{GlobBuilder, GlobSetBuilder};
use serde::{Deserialize, Serialize};

use crate::modules::git::checkpoint::{ChangedPath, Skipped};
use crate::modules::git::diff::FileStatus;
use crate::modules::git::errors::{GitError, Result};
use crate::modules::git::plumbing::{
    branch_exists, check_branch_name, common_dir, head_commit_opt, open_worktree, os_args,
    resolve_commit, run, run_ok, stdout_text,
};
use crate::modules::git::process::{ensure_success, inspect_local, run_git};
use crate::modules::git::refs;
use crate::modules::git::types::{DEFAULT_TIMEOUT_SECS, NETWORK_TIMEOUT_SECS};
use crate::modules::git::utils::{canonical_dir, ResolvedGitDirectory};
use crate::modules::workspace::{resolve_path, WorkspaceEnv, WorkspaceRegistry};

mod fingerprint;
pub(super) mod paths;
mod recovery;
mod reflog;
pub(super) mod removal;
use removal::{Removal, WorktreeRemovalReview};
pub use removal::{WorktreeRemovalOptions, WorktreeRemoveRequest};

const MAX_INCLUDE_PATTERNS: usize = 64;
const MAX_INCLUDE_FILES: usize = 200;
const MAX_INCLUDE_FILE_BYTES: u64 = 8 * 1024 * 1024;
const MAX_INCLUDE_TOTAL_BYTES: u64 = 64 * 1024 * 1024;
const MAX_INCLUDE_WALK_ENTRIES: usize = 100_000;
const MAX_DIRTY_REPORTED: usize = 50;

#[derive(Debug, Clone, Serialize, PartialEq, Eq, specta::Type)]
#[serde(rename_all = "camelCase")]
pub struct WorktreeEntry {
    pub path: String,
    pub branch: Option<String>,
    pub head: Option<String>,
    pub detached: bool,
    pub bare: bool,
    pub locked: bool,
    pub lock_reason: Option<String>,
    pub prunable: bool,
    pub prunable_reason: Option<String>,
    pub is_main: bool,
    pub exists: bool,
    /// If set, the checkout could not be inspected. It is not known to be missing.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub access_error: Option<String>,
    // A quoted display name must never identify a filesystem operation.
    #[serde(skip)]
    native_path: Option<PathBuf>,
}

impl WorktreeEntry {
    fn location(&self) -> &Path {
        if let Some(path) = self.native_path.as_deref() {
            return path;
        }
        Path::new(&self.path)
    }
}

/// With -z each field (including a multi-line lock reason) is NUL terminated.
/// Older Git versions only support the line-oriented format.
pub fn parse_worktree_list(text: impl AsRef<[u8]>) -> Vec<WorktreeEntry> {
    let mut entries: Vec<WorktreeEntry> = Vec::new();
    let mut current: Option<WorktreeEntry> = None;
    let flush = |entries: &mut Vec<WorktreeEntry>, current: &mut Option<WorktreeEntry>| {
        if let Some(entry) = current.take() {
            entries.push(entry);
        }
    };
    let bytes = text.as_ref();
    let nul = bytes.contains(&0);
    for field in bytes.split(|b| *b == if nul { 0 } else { b'\n' }) {
        let raw = if nul {
            field
        } else {
            field.strip_suffix(b"\r").unwrap_or(field)
        };
        let decoded = String::from_utf8_lossy(raw);
        let line = decoded.as_ref();
        if line.is_empty() {
            flush(&mut entries, &mut current);
            continue;
        }
        let (key, value) = match line.split_once(' ') {
            Some((key, value)) => (key, Some(value)),
            None => (line, None),
        };
        if key == "worktree" {
            flush(&mut entries, &mut current);
            let invalid = matches!(decoded, std::borrow::Cow::Owned(_));
            let path = raw.strip_prefix(b"worktree ").unwrap_or_default();
            current = Some(WorktreeEntry {
                path: if invalid {
                    format!("\"{}\"", path.escape_ascii())
                } else {
                    value.unwrap_or_default().to_owned()
                },
                #[cfg(unix)]
                native_path: invalid.then(|| {
                    use std::os::unix::ffi::OsStrExt;
                    PathBuf::from(std::ffi::OsStr::from_bytes(path))
                }),
                #[cfg(not(unix))]
                native_path: None,
                branch: None,
                head: None,
                detached: false,
                bare: false,
                locked: false,
                lock_reason: None,
                prunable: false,
                prunable_reason: None,
                is_main: entries.is_empty(),
                exists: !invalid,
                access_error: invalid.then(|| "Worktree path is not valid UTF-8.".into()),
            });
            continue;
        }
        let Some(entry) = current.as_mut() else {
            continue;
        };
        if matches!(decoded, std::borrow::Cow::Owned(_)) && matches!(key, "branch" | "HEAD") {
            entry.access_error = Some("Worktree reference is not valid UTF-8.".into());
            entry.exists = false;
            continue;
        }
        match key {
            "HEAD" => entry.head = value.map(str::to_string),
            "branch" => {
                entry.branch =
                    value.map(|v| v.strip_prefix("refs/heads/").unwrap_or(v).to_string());
            }
            "detached" => entry.detached = true,
            "bare" => entry.bare = true,
            "locked" => {
                entry.locked = true;
                entry.lock_reason = value.filter(|v| !v.is_empty()).map(str::to_string);
            }
            "prunable" => {
                entry.prunable = true;
                entry.prunable_reason = value.filter(|v| !v.is_empty()).map(str::to_string);
            }
            _ => {}
        }
    }
    flush(&mut entries, &mut current);
    entries
}

pub(super) fn list_entries(repo: &ResolvedGitDirectory) -> Result<Vec<WorktreeEntry>> {
    let listing = |args| inspect_local(repo, args, None, super::types::MAX_OUTPUT_BYTES);
    let mut output = listing(os_args(["worktree", "list", "--porcelain", "-z"]))?;
    if output.exit_code == Some(129) {
        output = listing(os_args(["worktree", "list", "--porcelain"]))?;
    }
    ensure_success(&output, "git worktree list failed")?;
    if output.truncated {
        return Err(GitError::command("git worktree list", "incomplete listing"));
    }
    let mut entries = parse_worktree_list(&output.stdout);
    for entry in &mut entries {
        if entry.access_error.is_some() {
            continue;
        }
        match entry_exists(&repo.workspace, &entry.path) {
            Ok(exists) => entry.exists = exists,
            Err(error) => {
                entry.exists = false;
                entry.access_error = Some(error.to_string());
            }
        }
    }
    Ok(entries)
}

// A Linux filename can contain characters that change its meaning when
// passed to Windows or converted to a UNC path.
fn check_wsl_path(path: &str) -> Result<()> {
    if !path.starts_with('/')
        || path.starts_with("//")
        || path.contains(['\\', ':', '*', '?', '"', '<', '>', '|'])
        || path.chars().any(char::is_control)
        || path.split('/').any(|p| p.ends_with(['.', ' ']))
    {
        return Err(GitError::Unsupported(
            "this worktree path is not supported in WSL",
        ));
    }
    Ok(())
}

pub(super) fn same_checkout(workspace: &WorkspaceEnv, a: &str, b: &str) -> bool {
    if workspace.is_wsl() {
        a.trim_end_matches('/') == b.trim_end_matches('/')
    } else {
        paths::same(Path::new(a), Path::new(b))
    }
}

/// Whether a path git printed exists. Git prints paths in its own environment
/// (Linux paths inside WSL), so they are mapped to the host before being
/// looked up.
fn entry_exists(workspace: &WorkspaceEnv, path: &str) -> Result<bool> {
    if workspace.is_wsl() {
        check_wsl_path(path)?;
    }
    let path = resolve_path(path, workspace);
    match std::fs::symlink_metadata(&path) {
        Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(false),
        Err(e) => Err(e.into()),
        Ok(meta) if paths::is_link(&meta) => Err(GitError::SymlinkRejected(path)),
        Ok(meta) if !meta.is_dir() => Err(GitError::NotADirectory(path.display().to_string())),
        Ok(_) => Ok(true),
    }
}

const WSL_WORKTREES_UNSUPPORTED: &str =
    "creating and removing worktrees is not supported in WSL workspaces yet";

fn authorize_linked(
    registry: &WorkspaceRegistry,
    repo: &ResolvedGitDirectory,
    common: &Path,
    entry: &WorktreeEntry,
) {
    if entry.is_main || entry.bare || !entry.exists {
        return;
    }
    let path = Path::new(&entry.path);
    if paths::linked_dir(path, common).is_ok() {
        let _ = registry.authorize_derived(path, &repo.local_path);
    }
}

// A bare repository can own linked checkouts even though it has no top level.
pub(super) fn repository(
    registry: &WorkspaceRegistry,
    repo_root: &str,
    workspace: &WorkspaceEnv,
) -> Result<ResolvedGitDirectory> {
    match open_worktree(registry, repo_root, workspace) {
        Err(error @ GitError::CommandFailed { .. }) if !workspace.is_wsl() => {
            let root = super::utils::authorized_repo_root(registry, repo_root, workspace)?;
            let result = run(&root, os_args(["rev-parse", "--is-bare-repository"]))?;
            if probe_conclusive(&result)
                && stdout_text(&result) == "true"
                && common_dir(&root)? == root.local_path
            {
                Ok(root)
            } else {
                Err(error)
            }
        }
        other => other,
    }
}

/// For the common case of an authorized checkout root the worktree listing
/// already identifies the top level, including the main entry of a bare repo.
/// A grant for a subdirectory must never turn into a grant for its parent.
pub(super) fn listed_repository(
    registry: &WorkspaceRegistry,
    repo_root: &str,
    workspace: &WorkspaceEnv,
) -> Result<(ResolvedGitDirectory, Vec<WorktreeEntry>)> {
    if workspace.is_wsl() {
        if !cfg!(windows) {
            return Err(GitError::Unsupported(
                "WSL worktrees are not supported on this platform",
            ));
        }
        check_wsl_path(repo_root)?;
    }
    let mut repo = super::utils::authorized_repo_root(registry, repo_root, workspace)?;
    super::process::ensure_git_available(workspace)?;
    let mut entries = list_entries(&repo)?;
    if entries.is_empty()
        || !entries
            .iter()
            .any(|e| same_checkout(workspace, &e.path, &repo.git_path))
    {
        repo = repository(registry, repo_root, workspace)?;
        // With --separate-git-dir the first row can name the admin
        // directory. Only replace it with an authorized, verified top level.
        if !workspace.is_wsl()
            && !entries
                .iter()
                .any(|e| same_checkout(workspace, &e.path, &repo.git_path))
        {
            if let Some(main) = entries.first_mut().filter(|e| !e.bare) {
                paths::main_checkout(&repo.local_path, &common_dir(&repo)?)?;
                main.path.clone_from(&repo.git_path);
                main.exists = true;
                main.access_error = None;
            }
        }
    }
    if !workspace.is_wsl() {
        if let Some(main) = entries.first_mut().filter(|e| !e.bare && e.exists) {
            resolve_separate_main(registry, &repo, main);
        }
    }
    Ok((repo, entries))
}

fn resolve_separate_main(
    registry: &WorkspaceRegistry,
    repo: &ResolvedGitDirectory,
    main: &mut WorktreeEntry,
) {
    // From a linked checkout, Git can list the common directory in place
    // of the main checkout. Recognize it by the linked checkout's own
    // pointers before consulting any other grants.
    if paths::same(main.location(), &repo.local_path)
        || paths::linked_dir(&repo.local_path, main.location()).is_err()
    {
        return;
    }
    let verified = std::fs::canonicalize(main.location())
        .ok()
        .and_then(|common| {
            let mut candidates = registry.explicit_roots().into_iter().filter(|path| {
                path.to_str().is_some() && paths::main_checkout(path, &common).is_ok()
            });
            let first = candidates.next()?;
            candidates.next().is_none().then_some(first)
        });
    if let Some(root) = verified {
        main.path = super::utils::display_path(&root);
    } else {
        main.exists = false;
        main.access_error =
            Some("Cannot identify the main checkout. Open its folder in Terax.".into());
    }
}

pub fn list(
    registry: &WorkspaceRegistry,
    repo_root: &str,
    workspace: &WorkspaceEnv,
) -> Result<Vec<WorktreeEntry>> {
    let (repo, entries) = listed_repository(registry, repo_root, workspace)?;
    if !workspace.is_wsl() {
        let common = common_dir(&repo)?;
        for entry in &entries {
            authorize_linked(registry, &repo, &common, entry);
        }
    }
    Ok(entries)
}

#[derive(Debug, Clone, Deserialize, specta::Type)]
#[serde(tag = "mode", rename_all = "camelCase")]
pub enum WorktreeBranch {
    NewBranch { name: String },
    ExistingBranch { name: String },
    Detach,
}

#[derive(Debug, Clone, Deserialize, specta::Type)]
#[serde(rename_all = "camelCase")]
pub struct WorktreeAddRequest {
    /// Absolute location. Omitted: `<worktrees dir>/<project>/<task>`.
    pub path: Option<String>,
    /// Names the default location; ignored when `path` is given.
    pub task_slug: Option<String>,
    pub branch: WorktreeBranch,
    /// Start point for a new branch or a detached HEAD (default `HEAD`).
    pub base: Option<String>,
    /// Glob patterns (relative to the repository root) of files to copy into
    /// the new worktree even though git ignores them, e.g. `.env`.
    #[serde(default)]
    pub include: Vec<String>,
}

#[derive(Debug, Serialize, specta::Type)]
#[serde(rename_all = "camelCase")]
pub struct WorktreeAdded {
    pub path: String,
    pub branch: Option<String>,
    pub head: String,
    pub detached: bool,
    pub copied: Vec<String>,
    pub skipped: Vec<Skipped>,
    /// A copy budget (files, bytes or directory entries) ran out.
    pub include_truncated: bool,
}

fn has_glob_meta(pattern: &str) -> bool {
    pattern.contains(['*', '?', '[', '{'])
}

/// A pattern may only name something inside the repository: relative, no `..`,
/// not a negation, not git's own directory.
pub fn validate_include_pattern(pattern: &str) -> std::result::Result<(), String> {
    if pattern.is_empty() || pattern.len() > 256 {
        return Err("empty or oversized pattern".into());
    }
    if pattern.contains('\0') || pattern.chars().any(|c| c.is_control()) {
        return Err("control characters".into());
    }
    if pattern.starts_with('!') || pattern.starts_with('/') || pattern.starts_with('\\') {
        return Err("must be relative".into());
    }
    let bytes = pattern.as_bytes();
    if bytes.len() >= 2 && bytes[1] == b':' && bytes[0].is_ascii_alphabetic() {
        return Err("drive paths are not allowed".into());
    }
    if pattern.contains('\\') {
        return Err("use forward slashes".into());
    }
    let mut parts = pattern.split('/').peekable();
    while let Some(part) = parts.next() {
        if part == ".." || part == "." {
            return Err("path traversal".into());
        }
        if part.eq_ignore_ascii_case(".git") {
            return Err("git internals".into());
        }
        if part.is_empty() && parts.peek().is_some() {
            return Err("empty path component".into());
        }
    }
    Ok(())
}

/// The leading directory components of `pattern` that contain no wildcard: the
/// only subtree that needs walking.
pub fn static_prefix(pattern: &str) -> String {
    let parts: Vec<&str> = pattern.split('/').collect();
    let mut prefix: Vec<&str> = Vec::new();
    for part in &parts[..parts.len().saturating_sub(1)] {
        if has_glob_meta(part) {
            break;
        }
        prefix.push(part);
    }
    prefix.join("/")
}

fn default_location_slug(repo_path: &Path) -> String {
    let name = repo_path
        .file_name()
        .map(|n| n.to_string_lossy().into_owned())
        .unwrap_or_default();
    let mut hash: u64 = 0xcbf2_9ce4_8422_2325;
    for byte in repo_path.to_string_lossy().bytes() {
        hash ^= u64::from(byte);
        hash = hash.wrapping_mul(0x0000_0100_0000_01b3);
    }
    format!("{}-{:06x}", refs::slugify(&name, 40), hash & 0x00ff_ffff)
}

/// Atomically claims `<parent>/<name>` (or `<name>-2`, `-3`, ...) by creating
/// it; two tasks racing for one name get different directories.
pub fn claim_directory(parent: &Path, name: &str) -> io::Result<PathBuf> {
    std::fs::create_dir_all(parent)?;
    for attempt in 1..=1000u32 {
        let candidate = if attempt == 1 {
            parent.join(name)
        } else {
            parent.join(format!("{name}-{attempt}"))
        };
        match std::fs::create_dir(&candidate) {
            Ok(()) => return Ok(candidate),
            Err(e) if e.kind() == io::ErrorKind::AlreadyExists => continue,
            Err(e) => return Err(e),
        }
    }
    Err(io::Error::new(
        io::ErrorKind::AlreadyExists,
        "no free worktree directory name",
    ))
}

/// The deepest existing ancestor of `path`, canonicalized.
fn existing_ancestor(path: &Path) -> io::Result<PathBuf> {
    let mut cursor = path;
    loop {
        match std::fs::canonicalize(cursor) {
            Ok(found) => return Ok(found),
            Err(e) if e.kind() == io::ErrorKind::NotFound => {
                cursor = cursor.parent().ok_or(e)?;
            }
            Err(e) => return Err(e),
        }
    }
}

struct Target {
    path: PathBuf,
    /// We created the directory and must remove it again if git fails.
    claimed: bool,
}

fn choose_target(
    registry: &WorkspaceRegistry,
    repo: &ResolvedGitDirectory,
    main_path: &Path,
    worktrees_dir: &Path,
    request: &WorktreeAddRequest,
) -> Result<Target> {
    match request.path.as_deref().filter(|p| !p.is_empty()) {
        Some(raw) => {
            let path = PathBuf::from(raw);
            if !path.is_absolute() || path.components().any(|c| c == Component::ParentDir) {
                return Err(GitError::InvalidPath(raw.to_string()));
            }
            let ancestor = existing_ancestor(&path)?;
            if !registry.is_authorized(&ancestor) {
                return Err(GitError::PathOutsideWorkspace(ancestor));
            }
            let resolved = ancestor.join(
                path.strip_prefix(existing_prefix(&path))
                    .unwrap_or(Path::new("")),
            );
            if resolved.starts_with(&repo.local_path) || repo.local_path.starts_with(&resolved) {
                return Err(GitError::InvalidPath(format!(
                    "{raw} overlaps the repository"
                )));
            }
            if path.exists() && std::fs::read_dir(&path)?.next().is_some() {
                return Err(GitError::InvalidPath(format!("{raw} is not empty")));
            }
            Ok(Target {
                path,
                claimed: false,
            })
        }
        None => {
            let task = refs::slugify(request.task_slug.as_deref().unwrap_or("task"), 48);
            let parent = worktrees_dir.join(default_location_slug(main_path));
            let claimed = claim_directory(&parent, &task)?;
            Ok(Target {
                path: claimed,
                claimed: true,
            })
        }
    }
}

/// The longest prefix of `path` that exists on disk.
fn existing_prefix(path: &Path) -> PathBuf {
    let mut cursor = path;
    while !cursor.exists() {
        match cursor.parent() {
            Some(parent) => cursor = parent,
            None => break,
        }
    }
    cursor.to_path_buf()
}

pub fn add(
    registry: &WorkspaceRegistry,
    repo_root: &str,
    request: &WorktreeAddRequest,
    worktrees_dir: &Path,
    workspace: &WorkspaceEnv,
) -> Result<WorktreeAdded> {
    add_inner(registry, repo_root, request, worktrees_dir, workspace, None)
}

pub(crate) fn add_claimed(
    registry: &WorkspaceRegistry,
    repo_root: &str,
    request: &WorktreeAddRequest,
    path: PathBuf,
    workspace: &WorkspaceEnv,
) -> Result<WorktreeAdded> {
    add_inner(
        registry,
        repo_root,
        request,
        Path::new(""),
        workspace,
        Some(Target {
            path,
            claimed: true,
        }),
    )
}

fn add_inner(
    registry: &WorkspaceRegistry,
    repo_root: &str,
    request: &WorktreeAddRequest,
    worktrees_dir: &Path,
    workspace: &WorkspaceEnv,
    claimed: Option<Target>,
) -> Result<WorktreeAdded> {
    if workspace.is_wsl() {
        return Err(GitError::Unsupported(WSL_WORKTREES_UNSUPPORTED));
    }
    let repo = open_worktree(registry, repo_root, workspace)?;
    if request.include.len() > MAX_INCLUDE_PATTERNS {
        return Err(GitError::InvalidPath("too many include patterns".into()));
    }
    for pattern in &request.include {
        validate_include_pattern(pattern)
            .map_err(|why| GitError::InvalidPath(format!("{pattern}: {why}")))?;
    }

    let base_id = match head_commit_opt(&repo)? {
        None => {
            return Err(GitError::command(
                "git worktree add",
                "the repository has no commits yet",
            ))
        }
        Some(head) => match request.base.as_deref().filter(|b| !b.is_empty()) {
            Some(base) => resolve_commit(&repo, base)?,
            None => head,
        },
    };

    let mut git_args = if claimed.is_some() {
        let hooks = super::plumbing::git_dir(&repo)?.join("terax-task-hooks");
        std::fs::create_dir_all(&hooks)?;
        super::checkpoint::plumbing_config(&hooks)
    } else {
        Vec::new()
    };
    git_args.extend(os_args(["worktree", "add"]));
    let branch_name = match &request.branch {
        WorktreeBranch::NewBranch { name } => {
            check_branch_name(&repo, name)?;
            if branch_exists(&repo, name)? {
                return Err(GitError::command(
                    "git worktree add",
                    format!("branch {name} already exists"),
                ));
            }
            git_args.extend(os_args(["-b", name.as_str()]));
            Some(name.clone())
        }
        WorktreeBranch::ExistingBranch { name } => {
            check_branch_name(&repo, name)?;
            if !branch_exists(&repo, name)? {
                return Err(GitError::command(
                    "git worktree add",
                    format!("branch {name} does not exist"),
                ));
            }
            Some(name.clone())
        }
        WorktreeBranch::Detach => {
            git_args.push("--detach".into());
            None
        }
    };

    let entries = list_entries(&repo)?;
    let main_path = entries
        .first()
        .map(|e| e.location().to_owned())
        .unwrap_or_else(|| repo.local_path.clone());
    let target = match claimed {
        Some(target) => target,
        None => choose_target(registry, &repo, &main_path, worktrees_dir, request)?,
    };
    let target_arg = crate::modules::git::utils::git_arg(&target.path);

    git_args.push("--".into());
    git_args.push(target_arg);
    match &request.branch {
        WorktreeBranch::NewBranch { .. } | WorktreeBranch::Detach => {
            git_args.push(base_id.clone().into())
        }
        WorktreeBranch::ExistingBranch { name } => git_args.push(name.clone().into()),
    }
    let output = run_git(
        &repo.workspace,
        Some(&repo.git_path),
        git_args,
        NETWORK_TIMEOUT_SECS,
    )?;
    if let Err(err) = ensure_success(&output, "git worktree add failed") {
        if target.claimed {
            let _ = std::fs::remove_dir(&target.path);
        }
        return Err(err);
    }

    let local = std::fs::canonicalize(&target.path)?;
    registry.authorize_derived(&local, &repo.local_path)?;

    let (copied, skipped, include_truncated) = if request.include.is_empty() {
        (Vec::new(), Vec::new(), false)
    } else {
        let report = copy_included(&repo.local_path, &local, &request.include);
        (report.copied, report.skipped, report.truncated)
    };

    let new_head = run_ok(
        &open_new(registry, &local, workspace)?,
        os_args(["rev-parse", "HEAD"]),
        "git rev-parse failed",
    )
    .map(|o| stdout_text(&o))
    .unwrap_or(base_id);
    Ok(WorktreeAdded {
        path: crate::modules::fs::to_canon(&local),
        detached: branch_name.is_none(),
        branch: branch_name,
        head: new_head,
        copied,
        skipped,
        include_truncated,
    })
}

fn open_new(
    registry: &WorkspaceRegistry,
    path: &Path,
    workspace: &WorkspaceEnv,
) -> Result<ResolvedGitDirectory> {
    canonical_dir(registry, &path.to_string_lossy(), workspace)
}

#[derive(Debug, Default)]
pub struct CopyReport {
    pub copied: Vec<String>,
    pub skipped: Vec<Skipped>,
    pub truncated: bool,
}

fn skip(path: &str, reason: &str) -> Skipped {
    Skipped {
        path: path.to_string(),
        reason: reason.to_string(),
    }
}

fn copy_one(
    src_root: &Path,
    dst_root: &Path,
    rel: &str,
    total: &mut u64,
) -> std::result::Result<(), &'static str> {
    let src = src_root.join(rel);
    let meta = std::fs::symlink_metadata(&src).map_err(|_| "missing")?;
    if meta.file_type().is_symlink() {
        return Err("symlink");
    }
    if !meta.is_file() {
        return Err("not-a-file");
    }
    let canonical_src = std::fs::canonicalize(&src).map_err(|_| "missing")?;
    if !canonical_src.starts_with(src_root) {
        return Err("outside-repository");
    }
    if meta.len() > MAX_INCLUDE_FILE_BYTES {
        return Err("too-large");
    }
    if total.saturating_add(meta.len()) > MAX_INCLUDE_TOTAL_BYTES {
        return Err("budget-exceeded");
    }
    let dst = dst_root.join(rel);
    if std::fs::symlink_metadata(&dst).is_ok() {
        return Err("already-exists");
    }
    let parent = create_dirs_confined(dst_root, rel)?;
    let canonical_parent = std::fs::canonicalize(&parent).map_err(|_| "create-dir-failed")?;
    if !canonical_parent.starts_with(dst_root) {
        return Err("outside-worktree");
    }
    let mut input = std::fs::File::open(&src).map_err(|_| "unreadable")?;
    let mut options = std::fs::OpenOptions::new();
    options.write(true).create_new(true);
    #[cfg(unix)]
    {
        // Created with its final mode, so a `0600` secret is never readable
        // under a looser default for the moment it takes to copy it.
        use std::os::unix::fs::{OpenOptionsExt, PermissionsExt};
        options.mode(meta.permissions().mode() & 0o7777);
    }
    let mut output = options.open(&dst).map_err(|_| "already-exists")?;
    if io::copy(&mut input, &mut output).is_err() {
        drop(output);
        let _ = std::fs::remove_file(&dst);
        return Err("copy-failed");
    }
    let _ = std::fs::set_permissions(&dst, meta.permissions());
    *total += meta.len();
    Ok(())
}

/// Creates the directories above `rel` under `root` one level at a time and
/// gives up the moment a component is not a plain directory (a symlink could
/// lead out of the worktree), so nothing is ever created outside it. Returns
/// the directory the file goes into.
pub(crate) fn create_dirs_confined(
    root: &Path,
    rel: &str,
) -> std::result::Result<PathBuf, &'static str> {
    let Some((dir, _name)) = rel.rsplit_once('/') else {
        return Ok(root.to_path_buf());
    };
    let mut current = root.to_path_buf();
    for component in dir.split('/') {
        if component.is_empty() || component == "." || component == ".." {
            return Err("invalid-path");
        }
        current.push(component);
        match std::fs::symlink_metadata(&current) {
            Ok(meta) if meta.is_dir() => {}
            Ok(_) => return Err("outside-worktree"),
            Err(e) if e.kind() == io::ErrorKind::NotFound => {
                std::fs::create_dir(&current).map_err(|_| "create-dir-failed")?;
            }
            Err(_) => return Err("create-dir-failed"),
        }
    }
    Ok(current)
}

/// How deep below the static prefix a match can sit: a pattern without `**`
/// (or braces, which may hide a slash) names a fixed number of components.
pub fn walk_depth(pattern: &str, prefix: &str) -> Option<usize> {
    if pattern.contains("**") || pattern.contains('{') {
        return None;
    }
    let components = pattern.split('/').count();
    let skipped = if prefix.is_empty() {
        0
    } else {
        prefix.split('/').count()
    };
    Some(components.saturating_sub(skipped).max(1))
}

/// Copies the files matching `patterns` from `src_root` into `dst_root`, never
/// overwriting, never following symlinks, never leaving either root, within
/// file-count and byte budgets. Literal patterns are `stat`ed directly; only a
/// wildcard pattern walks, and only below its static directory prefix.
pub fn copy_included(src_root: &Path, dst_root: &Path, patterns: &[String]) -> CopyReport {
    copy_included_inner(src_root, dst_root, patterns, None)
        .expect("unfiltered copying has no git operations")
}

pub(crate) fn copy_ignored_included(
    repo: &ResolvedGitDirectory,
    dst: &Path,
    patterns: &[String],
) -> Result<CopyReport> {
    copy_included_inner(&repo.local_path, dst, patterns, Some(repo))
}

fn copy_included_inner(
    src_root: &Path,
    dst_root: &Path,
    patterns: &[String],
    repo: Option<&ResolvedGitDirectory>,
) -> Result<CopyReport> {
    let mut report = CopyReport::default();
    let mut candidates: Vec<String> = Vec::new();
    let mut seen: HashSet<String> = HashSet::new();
    let mut push = |rel: String, candidates: &mut Vec<String>| {
        if seen.insert(rel.clone()) {
            candidates.push(rel);
        }
    };

    for pattern in patterns {
        if !has_glob_meta(pattern) {
            push(pattern.trim_end_matches('/').to_string(), &mut candidates);
            continue;
        }
        // `*` stays inside one path component and only `**` crosses `/`, so
        // `apps/*/.env` is not `apps/a/b/c/.env`.
        let Ok(glob) = GlobBuilder::new(pattern).literal_separator(true).build() else {
            report.skipped.push(skip(pattern, "invalid-glob"));
            continue;
        };
        let mut builder = GlobSetBuilder::new();
        builder.add(glob);
        let Ok(set) = builder.build() else {
            report.skipped.push(skip(pattern, "invalid-glob"));
            continue;
        };
        let prefix = static_prefix(pattern);
        let start = if prefix.is_empty() {
            src_root.to_path_buf()
        } else {
            src_root.join(&prefix)
        };
        if !start.is_dir() {
            continue;
        }
        let max_depth = walk_depth(pattern, &prefix);
        let walker = ignore::WalkBuilder::new(&start)
            .standard_filters(false)
            .follow_links(false)
            .max_depth(max_depth)
            .filter_entry(|entry| {
                // The repository's own directory and dependency / cache trees
                // are never walked below the start directory: a `.env.*` found
                // only after 100k entries of `target/` would be a missed file.
                entry.depth() == 0
                    || !entry
                        .file_name()
                        .to_str()
                        .is_some_and(|name| name == ".git" || REGENERABLE.contains(&name))
            })
            .build();
        let mut visited = 0usize;
        for entry in walker.flatten() {
            visited += 1;
            if visited > MAX_INCLUDE_WALK_ENTRIES {
                report.truncated = true;
                break;
            }
            if !entry.file_type().is_some_and(|t| t.is_file()) {
                continue;
            }
            let Ok(rel) = entry.path().strip_prefix(src_root) else {
                continue;
            };
            let rel = crate::modules::git::plumbing::forward_slashes(&rel.to_string_lossy());
            if set.is_match(&rel) {
                push(rel, &mut candidates);
            }
        }
    }

    candidates.sort();
    if repo.is_some() {
        candidates.retain(|relative| {
            let mut path = src_root.to_path_buf();
            for component in Path::new(relative).components() {
                path.push(component);
                if std::fs::symlink_metadata(&path).is_ok_and(|m| m.file_type().is_symlink()) {
                    report.skipped.push(skip(relative, "symlink"));
                    return false;
                }
            }
            true
        });
    }
    if let Some(repo) = repo.filter(|_| !candidates.is_empty()) {
        let input = candidates
            .iter()
            .flat_map(|p| p.bytes().chain(std::iter::once(0)))
            .collect();
        let output = super::process::run_git_with(
            &repo.workspace,
            Some(&repo.git_path),
            os_args(["check-ignore", "--stdin", "-z"]),
            DEFAULT_TIMEOUT_SECS,
            super::process::RunOptions {
                stdin: Some(input),
                stdout_cap: 4 * 1024 * 1024,
                ..Default::default()
            },
        )?;
        if output.timed_out || output.truncated || !matches!(output.exit_code, Some(0 | 1)) {
            return Err(GitError::command(
                "task include",
                "could not determine ignored files",
            ));
        }
        let ignored: HashSet<_> = output
            .stdout
            .split(|b| *b == 0)
            .filter_map(|p| std::str::from_utf8(p).ok())
            .collect();
        candidates.retain(|p| ignored.contains(p.as_str()));
    }
    let mut total = 0u64;
    for rel in candidates {
        if report.copied.len() >= MAX_INCLUDE_FILES {
            report.truncated = true;
            report.skipped.push(skip(&rel, "file-limit"));
            continue;
        }
        match copy_one(src_root, dst_root, &rel, &mut total) {
            Ok(()) => report.copied.push(rel),
            Err("missing") => {}
            Err(reason) => {
                if reason == "budget-exceeded" {
                    report.truncated = true;
                }
                report.skipped.push(skip(&rel, reason));
            }
        }
    }
    Ok(report)
}

#[derive(Debug, Clone, Copy, Serialize, PartialEq, Eq, specta::Type)]
#[serde(rename_all = "camelCase")]
pub enum RemoveBlocker {
    Locked,
    Dirty,
    Unmerged,
    UnknownMerge,
    Stash,
    Operation,
    Submodule,
    ManagedByTerax,
    MissingFolder,
    BranchInUse,
    NestedRepository,
    /// Ignored files that are not regenerable (`.env`, local databases...):
    /// git itself would delete them without a word.
    Ignored,
    /// A safety check could not finish (failed, timed out or was cut short), so
    /// nothing is known about what removal would lose. `inconclusive` names
    /// the checks.
    Inconclusive,
}

const MAX_IGNORED_SAMPLE: usize = 20;
const IGNORED_LISTING_CAP_BYTES: usize = 256 * 1024;

/// Size limits of the checks `remove` runs; the defaults are the real ones and
/// the tests shrink them to force an inconclusive check.
#[derive(Debug, Clone, Copy)]
pub struct RemoveLimits {
    pub ignored_listing_bytes: usize,
    pub ignored_entries: usize,
}

impl Default for RemoveLimits {
    fn default() -> Self {
        Self {
            ignored_listing_bytes: IGNORED_LISTING_CAP_BYTES,
            ignored_entries: 50_000,
        }
    }
}

/// A check's answer can be trusted only if git finished it: exit 0, in time, and
/// not cut at the output cap.
pub(crate) fn probe_conclusive(output: &crate::modules::git::types::GitOutput) -> bool {
    output.exit_code == Some(0) && !output.timed_out && !output.truncated
}

/// Ignored entries a rebuild brings back (dependency and tool caches); losing
/// them costs time, not data.
const REGENERABLE: &[&str] = &[
    "node_modules",
    "target",
    ".venv",
    "venv",
    "__pycache__",
    ".gradle",
    ".pnpm-store",
    ".turbo",
    ".next",
    ".nuxt",
    ".cache",
    ".parcel-cache",
    ".pytest_cache",
    ".mypy_cache",
    ".ruff_cache",
    ".tox",
    ".nox",
    ".dart_tool",
];

/// Whether an ignored entry (a file, or a directory with a trailing `/`) is
/// regenerable: its last component, or any directory above it, is a cache or
/// dependency directory.
pub fn is_regenerable(entry: &str) -> bool {
    entry
        .trim_end_matches('/')
        .split('/')
        .any(|part| REGENERABLE.contains(&part))
}

#[derive(Debug, Default, PartialEq, Eq)]
pub struct IgnoredSummary {
    /// A sample of the entries that are not regenerable.
    pub sample: Vec<String>,
    /// How many entries are not regenerable and differ from the main checkout.
    pub total: u32,
    pub regenerable: u32,
    /// Entries byte-identical to the main checkout's copy (typically files
    /// that `include` copied in and nobody touched): nothing is lost with them.
    pub identical: u32,
}

const COMPARE_MAX_FILES: usize = 200;
const COMPARE_MAX_BYTES: u64 = 16 * 1024 * 1024;

fn same_bytes(a: &Path, b: &Path, budget: &mut u64) -> bool {
    use std::io::Read;
    let (Ok(ma), Ok(mb)) = (std::fs::symlink_metadata(a), std::fs::symlink_metadata(b)) else {
        return false;
    };
    if paths::is_link(&ma) || paths::is_link(&mb) {
        return ma.file_type().is_symlink()
            && mb.file_type().is_symlink()
            && matches!((std::fs::read_link(a), std::fs::read_link(b)), (Ok(a), Ok(b)) if a == b);
    }
    if !ma.is_file() || !mb.is_file() || ma.len() != mb.len() || ma.len() > *budget {
        return false;
    }
    *budget -= ma.len();
    let (Ok(mut fa), Ok(mut fb)) = (std::fs::File::open(a), std::fs::File::open(b)) else {
        return false;
    };
    let (mut ba, mut bb) = (vec![0u8; 16 * 1024], vec![0u8; 16 * 1024]);
    loop {
        let na = match fa.read(&mut ba) {
            Ok(n) => n,
            Err(_) => return false,
        };
        if na == 0 {
            return fb.read(&mut bb).is_ok_and(|n| n == 0);
        }
        if fb.read_exact(&mut bb[..na]).is_err() || ba[..na] != bb[..na] {
            return false;
        }
    }
}

fn same_tree(main: &Path, wt: &Path, files: &mut usize, budget: &mut u64) -> bool {
    let Ok(read) = std::fs::read_dir(wt) else {
        return false;
    };
    for entry in read {
        let Ok(entry) = entry else {
            return false;
        };
        let name = entry.file_name();
        let (theirs, ours) = (main.join(&name), wt.join(&name));
        let Ok(kind) = entry.metadata() else {
            return false;
        };
        if kind.is_dir() {
            if paths::is_link(&kind)
                || !paths::directory(&theirs).unwrap_or(false)
                || !same_tree(&theirs, &ours, files, budget)
            {
                return false;
            }
        } else {
            *files += 1;
            if *files > COMPARE_MAX_FILES || !same_bytes(&theirs, &ours, budget) {
                return false;
            }
        }
    }
    true
}

/// Whether an ignored entry of the worktree (a file, or a directory with a
/// trailing `/`) exists in the main checkout with exactly the same bytes. A
/// comparison that outgrows its budget answers `false`: when in doubt the entry
/// counts as data.
pub fn identical_to_main(main_root: &Path, worktree_root: &Path, entry: &str) -> bool {
    let rel = entry.trim_end_matches('/');
    if rel.is_empty() || validate_include_pattern(rel).is_err() {
        return false;
    }
    let (Ok(main), Ok(worktree)) = (
        paths::child(main_root, rel),
        paths::child(worktree_root, rel),
    ) else {
        return false;
    };
    let mut budget = COMPARE_MAX_BYTES;
    if entry.ends_with('/') {
        let mut files = 0;
        paths::directory(&main).unwrap_or(false)
            && paths::directory(&worktree).unwrap_or(false)
            && same_tree(&main, &worktree, &mut files, &mut budget)
    } else {
        same_bytes(&main, &worktree, &mut budget)
    }
}

/// Summarizes `git ls-files --others --ignored --exclude-standard --directory
/// -z` output; `identical` tells which entries match the main checkout.
pub fn summarize_ignored(listing: &[u8], identical: impl Fn(&str) -> bool) -> IgnoredSummary {
    let mut summary = IgnoredSummary::default();
    for raw in listing.split(|b| *b == 0).filter(|p| !p.is_empty()) {
        let entry = String::from_utf8_lossy(raw);
        if is_regenerable(&entry) {
            summary.regenerable += 1;
        } else if identical(&entry) {
            summary.identical += 1;
        } else {
            summary.total += 1;
            if summary.sample.len() < MAX_IGNORED_SAMPLE {
                summary.sample.push(entry.into_owned());
            }
        }
    }
    summary
}

#[derive(Debug, Default, Serialize, specta::Type)]
#[serde(rename_all = "camelCase")]
pub struct WorktreeRemoveReport {
    pub removed: bool,
    #[serde(skip)]
    #[specta(skip)]
    saved_checkout: Option<recovery::SavedCheckout>,
    /// Only interactive removal needs a confirmation. Task archives have
    /// their own snapshot, shared paths and recovery protocol.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub review: Option<WorktreeRemovalReview>,
    pub path: String,
    pub branch: Option<String>,
    pub blockers: Vec<RemoveBlocker>,
    /// Changed tracked files (capped); untracked files are only counted.
    pub dirty_files: Vec<ChangedPath>,
    pub dirty_total: u32,
    pub untracked_count: u32,
    /// Commits unique to this checkout, including its private HEAD reflog.
    pub unmerged_commits: u32,
    /// Ignored files that are not regenerable (a sample, and the count).
    pub ignored_files: Vec<String>,
    pub ignored_total: u32,
    /// Ignored dependency / cache entries (not blockers).
    pub ignored_regenerable: u32,
    /// Ignored entries byte-identical to the main checkout's copy (not
    /// blockers): what `include` copied in and nobody changed.
    pub ignored_identical: u32,
    /// Checks that could not finish (`ignored-files`, `unmerged-commits`);
    /// each also raises the `inconclusive` blocker.
    pub inconclusive: Vec<String>,
    pub lock_reason: Option<String>,
}

/// Parses `git status --porcelain=v1 -z` into changed tracked files and a count
/// of untracked ones.
pub fn parse_status_v1(bytes: &[u8]) -> (Vec<ChangedPath>, u32) {
    let mut changed = Vec::new();
    let mut untracked = 0u32;
    let mut tokens = bytes.split(|b| *b == 0).filter(|t| !t.is_empty());
    while let Some(token) = tokens.next() {
        if token.len() < 4 {
            continue;
        }
        let (code, path) = (
            &token[..2],
            String::from_utf8_lossy(&token[3..]).into_owned(),
        );
        if code == b"??" {
            untracked += 1;
            continue;
        }
        if code == b"!!" {
            continue;
        }
        let status = change_status(code[0], code[1]);
        if matches!(status, FileStatus::Renamed | FileStatus::Copied) {
            tokens.next();
        }
        changed.push(ChangedPath { path, status });
    }
    (changed, untracked)
}

fn change_status(index: u8, worktree: u8) -> FileStatus {
    match (index, worktree) {
        (b'R', _) | (_, b'R') => FileStatus::Renamed,
        (b'C', _) | (_, b'C') => FileStatus::Copied,
        (b'A', _) | (_, b'A') => FileStatus::Added,
        (b'D', _) | (_, b'D') => FileStatus::Deleted,
        (b'U', _) | (_, b'U') => FileStatus::Unmerged,
        (b'T', _) | (_, b'T') => FileStatus::TypeChanged,
        _ => FileStatus::Modified,
    }
}

pub fn preview_removal(
    registry: &WorkspaceRegistry,
    repo_root: &str,
    path: &str,
    options: &WorktreeRemovalOptions,
    workspace: &WorkspaceEnv,
    home: &Path,
) -> Result<WorktreeRemoveReport> {
    remove(
        registry,
        repo_root,
        path,
        Removal::Preview { home, options },
        workspace,
    )
}

pub fn remove_reviewed(
    registry: &WorkspaceRegistry,
    repo_root: &str,
    path: &str,
    request: &WorktreeRemoveRequest,
    workspace: &WorkspaceEnv,
    home: &Path,
) -> Result<WorktreeRemoveReport> {
    remove(
        registry,
        repo_root,
        path,
        Removal::Confirm { home, request },
        workspace,
    )
}

pub(super) fn remove<'a>(
    registry: &WorkspaceRegistry,
    repo_root: &str,
    path: &str,
    intent: impl Into<Removal<'a>>,
    workspace: &WorkspaceEnv,
) -> Result<WorktreeRemoveReport> {
    remove_inner(
        registry,
        repo_root,
        path,
        intent.into(),
        workspace,
        RemoveLimits::default(),
    )
}

#[cfg(test)]
pub fn remove_with_limits(
    registry: &WorkspaceRegistry,
    repo_root: &str,
    path: &str,
    force: bool,
    workspace: &WorkspaceEnv,
    limits: RemoveLimits,
) -> Result<WorktreeRemoveReport> {
    remove_inner(registry, repo_root, path, force.into(), workspace, limits)
}

pub(crate) fn inspect_removal(
    registry: &WorkspaceRegistry,
    repo_root: &str,
    path: &str,
    workspace: &WorkspaceEnv,
    excluded: &[String],
) -> Result<WorktreeRemoveReport> {
    remove(
        registry,
        repo_root,
        path,
        Removal::InspectArchive(excluded),
        workspace,
    )
}

fn exclude_pathspecs(
    mut args: Vec<std::ffi::OsString>,
    excluded: Option<&[String]>,
) -> Vec<std::ffi::OsString> {
    if let Some(paths) = excluded.filter(|p| !p.is_empty()) {
        args.extend(os_args(["--", "."]));
        args.extend(
            paths
                .iter()
                .map(|p| format!(":(exclude,literal){p}").into()),
        );
    }
    args
}

fn inspect_commits(
    main: &ResolvedGitDirectory,
    entry: &WorktreeEntry,
    evidence: Option<&mut removal::Evidence>,
    report: &mut WorktreeRemoveReport,
) -> Result<()> {
    let Some(head) = entry
        .head
        .as_deref()
        .filter(|h| super::overview::history::oid(h))
    else {
        if evidence.is_some() {
            report.inconclusive.push("unmerged-commits".into());
        }
        return Ok(());
    };
    let mut args = os_args(["rev-list"]);
    if evidence.is_none() {
        args.push("--count".into());
    }
    args.extend(os_args([head, "--not"]));
    if let Some(branch) = entry.branch.as_deref() {
        args.push(format!("--exclude={branch}").into());
    }
    args.extend(os_args(["--branches", "--remotes", "--tags", "--"]));
    let counted = inspect_local(main, args, None, super::types::MAX_OUTPUT_BYTES)?;
    if !probe_conclusive(&counted) || !counted.stderr.is_empty() {
        report.inconclusive.push("unmerged-commits".into());
    } else if let Some(proof) = evidence {
        proof.commits(&counted.stdout, report, false);
    } else {
        match stdout_text(&counted).parse::<u32>() {
            Ok(count) => report.unmerged_commits = count,
            Err(_) => report.inconclusive.push("unmerged-commits".into()),
        }
        if report.unmerged_commits > 0 {
            report.blockers.push(RemoveBlocker::Unmerged);
        }
    }
    Ok(())
}

fn inspect_changes(
    worktree: &ResolvedGitDirectory,
    entry: &WorktreeEntry,
    evidence: Option<&mut removal::Evidence>,
    excluded: Option<&[String]>,
    report: &mut WorktreeRemoveReport,
) -> Result<()> {
    if let Some(proof) = evidence {
        if let Err(e) = proof.checkout(worktree, entry, report) {
            report.inconclusive.push(format!("changes: {e}"));
        }
    } else {
        let status = run_ok(
            worktree,
            exclude_pathspecs(
                os_args(["status", "--porcelain=v1", "-z", "--untracked-files=normal"]),
                excluded,
            ),
            "git status failed",
        )?;
        if status.truncated {
            report.inconclusive.push("status".into());
        }
        let (changed, untracked) = parse_status_v1(&status.stdout);
        report.dirty_total = changed.len() as u32;
        report.dirty_files = changed.into_iter().take(MAX_DIRTY_REPORTED).collect();
        report.untracked_count = untracked;
    }
    if report.dirty_total > 0 || report.untracked_count > 0 {
        report.blockers.push(RemoveBlocker::Dirty);
    }
    Ok(())
}

// Ignored files disappear even when Git considers the checkout clean.
fn inspect_ignored(
    main: Option<&Path>,
    worktree: &ResolvedGitDirectory,
    evidence: Option<&mut removal::Evidence>,
    excluded: Option<&[String]>,
    limits: RemoveLimits,
    report: &mut WorktreeRemoveReport,
) -> Result<()> {
    let args = exclude_pathspecs(
        os_args([
            "ls-files",
            "--others",
            "--ignored",
            "--exclude-standard",
            "--directory",
            "-z",
        ]),
        excluded,
    );
    let output = inspect_local(worktree, args, None, limits.ignored_listing_bytes)?;
    if !probe_conclusive(&output) || !output.stderr.is_empty() {
        report.inconclusive.push("ignored-files".into());
        return Ok(());
    }
    let summary = if let Some(proof) = evidence {
        proof.ignored(
            main,
            &worktree.local_path,
            &output.stdout,
            limits.ignored_entries,
        )?
    } else {
        summarize_ignored(&output.stdout, |entry| {
            main.is_some_and(|root| identical_to_main(root, &worktree.local_path, entry))
        })
    };
    report.ignored_files = summary.sample;
    report.ignored_total = summary.total;
    report.ignored_regenerable = summary.regenerable;
    report.ignored_identical = summary.identical;
    if report.ignored_total > 0 {
        report.blockers.push(RemoveBlocker::Ignored);
    }
    Ok(())
}

fn remove_inner(
    registry: &WorkspaceRegistry,
    repo_root: &str,
    path: &str,
    intent: Removal<'_>,
    workspace: &WorkspaceEnv,
    limits: RemoveLimits,
) -> Result<WorktreeRemoveReport> {
    if workspace.is_wsl() {
        return Err(GitError::Unsupported(WSL_WORKTREES_UNSUPPORTED));
    }
    let (repo, entries) = listed_repository(registry, repo_root, workspace)?;
    let confirming = matches!(intent, Removal::Confirm { .. });
    let common = common_dir(&repo)?;
    let entry = paths::removal_target(&entries, Path::new(path), &common)?;
    let root = Path::new(&entry.path);
    // Repository operations need a cwd that survives removing the caller's
    // own linked checkout. This grants no access to the main checkout's files.
    let main = if paths::same(&repo.local_path, root) {
        ResolvedGitDirectory {
            workspace: WorkspaceEnv::Local,
            git_path: super::utils::display_path(&common),
            local_path: common.clone(),
        }
    } else {
        repo.clone()
    };
    // Match the order of the task archive locks. The archive owns both when
    // it calls back into this function. A preview never creates a lock file.
    let _operation = confirming
        .then(|| super::task_state::lock_operation(&repo))
        .transpose()?;
    let mut report = WorktreeRemoveReport {
        path: entry.path.clone(),
        branch: entry.branch.clone(),
        lock_reason: entry.lock_reason.clone(),
        ..Default::default()
    };
    let (review, excluded) = match &intent {
        Removal::Preview { home, options } => (Some((*home, *options)), None),
        Removal::Confirm { home, request } => (Some((*home, &request.expected.options)), None),
        Removal::InspectArchive(excluded) => (None, Some(*excluded)),
        Removal::Archive { .. } => (None, None),
    };
    if entry.locked {
        report.blockers.push(RemoveBlocker::Locked);
        if review.is_none() {
            return Ok(report);
        }
    }

    let (dir, target) = if entry.exists {
        let dir = paths::linked_dir(root, &common)?;
        registry.authorize_derived(root, &repo.local_path)?;
        let target = super::utils::authorized_repo_root(registry, &entry.path, workspace)?;
        (dir, Some(target))
    } else {
        (paths::missing_dir(root, &common)?, None)
    };
    let lock = target
        .as_ref()
        .filter(|_| confirming)
        .map(super::plumbing::lock_for_repo);
    let _guard = lock
        .as_ref()
        .map(|l| l.lock().unwrap_or_else(|e| e.into_inner()));

    let recovery = (confirming && !entry.locked).then(|| recovery::Backup::prepare(root, &dir));
    let mut evidence = if let Some((home, options)) = review {
        let mut evidence =
            removal::Evidence::start(&main, entry, &entries, &common, home, options, &mut report)?;
        match super::overview::state::operations(&dir) {
            Ok(operations) => evidence.review.operations = operations,
            Err(_) => report.inconclusive.push("operations".into()),
        }
        evidence.fingerprint.directory(&dir)?;
        if entry.exists {
            evidence.fingerprint.directory(root)?;
        }
        if dir.join("modules").try_exists()? {
            report.inconclusive.push("private submodule data".into());
        }
        if dir.join("index.lock").try_exists()? || dir.join("HEAD.lock").try_exists()? {
            report
                .inconclusive
                .push("Git is updating the worktree".into());
        }
        Some(evidence)
    } else {
        None
    };

    inspect_commits(&main, entry, evidence.as_mut(), &mut report)?;
    if let Some(proof) = &mut evidence {
        if proof
            .review_reflogs(&main, &dir, &common, entry, &mut report)
            .is_err()
        {
            report.inconclusive.push("worktree reflog".into());
        }
    }
    if let Some(worktree) = &target {
        inspect_changes(worktree, entry, evidence.as_mut(), excluded, &mut report)?;
        let main_path = entries
            .first()
            .filter(|e| e.is_main && !e.bare && e.exists)
            .and_then(|e| super::utils::authorized_repo_root(registry, &e.path, workspace).ok())
            .filter(|root| paths::main_checkout(&root.local_path, &common).is_ok());
        if let Err(error) = inspect_ignored(
            main_path.as_ref().map(|root| root.local_path.as_path()),
            worktree,
            evidence.as_mut(),
            excluded,
            limits,
            &mut report,
        ) {
            if evidence.is_none() {
                return Err(error);
            }
            report.inconclusive.push(format!("ignored-files: {error}"));
        }
    } else if let Some(proof) = &mut evidence {
        if let Err(error) = proof.missing_checkout(&main, &dir, &mut report) {
            report.inconclusive.push(format!("staged changes: {error}"));
        }
    }
    if !report.inconclusive.is_empty() {
        report.blockers.push(RemoveBlocker::Inconclusive);
    }
    if let Some(proof) = evidence {
        report.review = Some(proof.finish(&mut report)?);
    }

    let force = match intent {
        Removal::Preview { .. } | Removal::InspectArchive(_) => return Ok(report),
        Removal::Archive { force } => {
            if !force && !report.blockers.is_empty() {
                return Ok(report);
            }
            force
        }
        Removal::Confirm { request, .. } => {
            let review = report.review.as_mut().expect("confirmation has a review");
            if !review.confirm(request, &report.blockers) {
                return Ok(report);
            }
            // Only the archive path uses Git's force mode. A reviewed
            // checkout will be moved intact before dropping its registration.
            false
        }
    };
    let backup = match recovery.transpose() {
        Ok(backup) => backup,
        Err(e) => {
            recovery::interrupted(&main, entry, &mut report, e.to_string());
            return Ok(report);
        }
    };
    let mut held = None;
    if let Removal::Confirm { home, request } = intent {
        let changed = || {
            let mut fresh = preview_removal(
                registry,
                repo_root,
                path,
                &request.expected.options,
                workspace,
                home,
            )?;
            if let Some(review) = &mut fresh.review {
                review.outcome = removal::RemovalOutcome::Changed;
            }
            Ok(fresh)
        };
        let current = list_entries(&main)?;
        let fresh = paths::removal_target(&current, root, &common)?;
        if fresh != entry
            || dir.join("index.lock").try_exists()?
            || dir.join("HEAD.lock").try_exists()?
            || !super::overview::state::operations(&dir)?.is_empty()
            || backup
                .as_ref()
                .is_some_and(|b| b.verify(root, &common).is_err())
        {
            return changed();
        }
        if let Some(mut backup) = backup {
            if entry.exists {
                let saved = match backup.hold(root) {
                    Ok(saved) => saved,
                    Err(e) => {
                        recovery::interrupted(&main, entry, &mut report, e.to_string());
                        return Ok(report);
                    }
                };
                if !matches!(backup.unchanged(&saved), Ok(true)) {
                    if let Err(e) = backup.finish(false, root, &common, &mut report) {
                        recovery::interrupted(&main, entry, &mut report, e.to_string());
                        return Ok(report);
                    }
                    return changed();
                }
            }
            held = Some(backup);
        }
    }
    execute_removal(registry, &main, entry, &common, report, held, force)
}

fn execute_removal(
    registry: &WorkspaceRegistry,
    main: &ResolvedGitDirectory,
    entry: &WorktreeEntry,
    common: &Path,
    mut report: WorktreeRemoveReport,
    mut held: Option<recovery::Backup>,
    force: bool,
) -> Result<WorktreeRemoveReport> {
    // Remove only this registration, never prune other offline worktrees.
    let root = Path::new(&entry.path);
    let confirming = report.review.is_some();
    let mut args = os_args(["worktree", "remove"]);
    #[cfg(windows)]
    args.splice(0..0, ["-c".into(), "core.longpaths=true".into()]);
    if force {
        args.push("--force".into());
    }
    args.extend(os_args(["--", entry.path.as_str()]));
    let ready = if confirming {
        recovery::require_absent(root)
    } else {
        Ok(())
    };
    let result = ready
        .and_then(|()| {
            if let Some(backup) = &mut held {
                backup.persist(common)?;
                recovery::require_absent(root)?;
            }
            run_git(
                &main.workspace,
                Some(&main.git_path),
                args,
                NETWORK_TIMEOUT_SECS,
            )
        })
        .and_then(|output| ensure_success(&output, "git worktree remove failed"))
        .and_then(|()| {
            if confirming && paths::directory(root)? {
                return Err(GitError::command(
                    "git worktree remove",
                    "the folder still exists",
                ));
            }
            Ok(())
        });
    if let Err(error) = result {
        if !confirming {
            return Err(error);
        }
        let mut message = error.to_string();
        if let Some(backup) = held {
            if let Err(e) = backup.finish(false, root, common, &mut report) {
                message.push_str(&format!(". {e}"));
            }
        }
        recovery::interrupted(main, entry, &mut report, message);
        if report.removed {
            registry.revoke_derived(root);
        }
        return Ok(report);
    }
    registry.revoke_derived(root);
    report.removed = true;
    if let Some(backup) = held {
        backup.finish(true, root, common, &mut report)?;
    }
    if let Some(review) = &mut report.review {
        review.outcome = removal::RemovalOutcome::Removed;
        if review.state.options.delete_branch {
            match removal::delete_branch(main, entry, review.branch_log.as_ref()) {
                Ok(()) => review.branch_deleted = true,
                Err(error) => {
                    review.outcome = removal::RemovalOutcome::BranchKept;
                    review.remainder = Some(recovery::remainder(main, entry, error.to_string()));
                }
            }
        }
    }
    Ok(report)
}

#[derive(Debug, Serialize, specta::Type)]
#[serde(rename_all = "camelCase")]
pub struct PruneReport {
    pub pruned: Vec<String>,
}

pub fn prune(
    registry: &WorkspaceRegistry,
    repo_root: &str,
    workspace: &WorkspaceEnv,
) -> Result<PruneReport> {
    let repo = open_worktree(registry, repo_root, workspace)?;
    let before: Vec<String> = list_entries(&repo)?
        .into_iter()
        .filter(|e| e.prunable)
        .map(|e| e.path)
        .collect();
    let output = run(&repo, os_args(["worktree", "prune"]))?;
    if output.timed_out {
        return Err(GitError::TimedOut("git worktree prune"));
    }
    ensure_success(&output, "git worktree prune failed")?;
    let after: HashSet<String> = list_entries(&repo)?.into_iter().map(|e| e.path).collect();
    let pruned: Vec<String> = before.into_iter().filter(|p| !after.contains(p)).collect();
    for path in &pruned {
        registry.revoke_derived(Path::new(path));
    }
    Ok(PruneReport { pruned })
}

#[cfg(test)]
#[path = "tests/worktree.rs"]
mod tests;

#[cfg(test)]
#[path = "tests/removal.rs"]
mod removal_tests;
