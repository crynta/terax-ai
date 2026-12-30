//! Per-agent-turn checkpoints. A checkpoint is a commit object reachable only
//! from `refs/terax/checkpoints/<task>/<turn>`, built from a private copy of
//! the index, so the user's index, HEAD, branches and working files are never
//! touched by creating one. Restoring does write the working tree (and syncs the
//! index entries of the files it changed), but only the paths that differ.

use std::ffi::OsString;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::Mutex;
use std::time::{Instant, SystemTime, UNIX_EPOCH};

use serde::Serialize;

use crate::modules::git::diff::{parse_raw_numstat_z, DiffFileSummary, FileStatus};
use crate::modules::git::errors::{GitError, Result};
use crate::modules::git::plumbing::{
    git_dir, head_commit_opt, lock_for_repo, open_worktree, os_args, run, run_ok, stdout_text,
    verify_tree,
};
use crate::modules::git::process::{ensure_success, run_git_with, RunOptions};
use crate::modules::git::refs;
use crate::modules::git::types::{GitOutput, MAX_OUTPUT_BYTES, NETWORK_TIMEOUT_SECS};
use crate::modules::git::utils::ResolvedGitDirectory;
use crate::modules::workspace::{WorkspaceEnv, WorkspaceRegistry};

/// Snapshot passes before giving up on a quiet moment. Each extra pass costs a
/// stat walk, not a rehash, because the private index already knows every file.
const MAX_PASSES: u32 = 3;
/// Extra attempts per pass on top of one per excluded file.
const ADD_ATTEMPTS: u32 = 3;
const MAX_VANISHED_FILES: usize = 50;
const MAX_UNSTABLE_REPORTED: usize = 50;
const INDEX_SYNC_CHUNK: usize = 100;
const MAX_DIRTY_REPORTED: usize = 200;
const SNAPSHOT_TIMEOUT_SECS: u64 = NETWORK_TIMEOUT_SECS;

static TEMP_COUNTER: AtomicU64 = AtomicU64::new(0);

pub(super) const WORKTREE_ID_FILE: &str = "terax-worktree-id";
const LAST_RESTORE_FILE: &str = "terax-last-restore";
const NO_HOOKS_DIR: &str = "terax-no-hooks";

static ID_LOCK: Mutex<()> = Mutex::new(());

/// A worktree's private git directory (`.git`, or `.git/worktrees/<name>`) and
/// what checkpoints keep in it: an empty hooks directory, the worktree's random
/// id and the marker of the last restore. It moves with the worktree, so
/// renaming or moving the directory does not orphan anything.
pub(super) struct Admin {
    pub(super) dir: PathBuf,
    hooks: PathBuf,
}

pub(super) fn is_valid_worktree_id(text: &str) -> bool {
    text.len() == 32 && text.bytes().all(|b| b.is_ascii_hexdigit())
}

impl Admin {
    pub(super) fn new(repo: &ResolvedGitDirectory) -> Result<Self> {
        let dir = git_dir(repo)?;
        let hooks = dir.join(NO_HOOKS_DIR);
        Ok(Self { dir, hooks })
    }

    /// `args` behind the plumbing config (see `plumbing_config`); makes sure the
    /// empty hooks directory exists.
    pub(super) fn plumb(&self, args: Vec<OsString>) -> Result<Vec<OsString>> {
        std::fs::create_dir_all(&self.hooks)?;
        Ok(with_plumbing_config(&self.hooks, args))
    }

    /// The id, if this worktree ever made a checkpoint. Reading never writes.
    pub(super) fn existing_worktree_id(&self) -> Option<String> {
        std::fs::read_to_string(self.dir.join(WORKTREE_ID_FILE))
            .ok()
            .map(|t| t.trim().to_string())
            .filter(|t| is_valid_worktree_id(t))
    }

    /// The id every checkpoint of this worktree is stamped with, created once
    /// from the system's random source and kept in the git directory.
    pub(super) fn worktree_id(&self) -> Result<String> {
        let read = || self.existing_worktree_id();
        if let Some(id) = read() {
            return Ok(id);
        }
        let _guard = ID_LOCK.lock().unwrap_or_else(|e| e.into_inner());
        if let Some(id) = read() {
            return Ok(id);
        }
        let mut bytes = [0u8; 16];
        getrandom::fill(&mut bytes)
            .map_err(|e| GitError::command("git checkpoint", format!("no random source: {e}")))?;
        let id: String = bytes.iter().map(|b| format!("{b:02x}")).collect();
        publish_worktree_id(&self.dir, &id, &|from, to| std::fs::hard_link(from, to))?;
        read()
            .ok_or_else(|| GitError::command("git checkpoint", "could not record the worktree id"))
    }
}

/// Writes `id` to the worktree-id file without ever replacing an existing one.
/// The preferred way is to write the id whole under a temporary name and hard
/// link it into place, so a reader never sees half an id. File systems without
/// hard links (FAT32, exFAT, some network mounts) fall back to creating the
/// final file exclusively; a reader that catches it half written rejects it,
/// because a valid id is exactly 32 hex digits, and a lost race is not an error
/// either way.
fn publish_worktree_id(
    dir: &Path,
    id: &str,
    link: &dyn Fn(&Path, &Path) -> std::io::Result<()>,
) -> std::io::Result<()> {
    use std::io::Write;
    let path = dir.join(WORKTREE_ID_FILE);
    let staging = dir.join(format!("{WORKTREE_ID_FILE}.{id}"));
    std::fs::write(&staging, id)?;
    let linked = link(&staging, &path);
    let _ = std::fs::remove_file(&staging);
    match linked {
        Ok(()) => Ok(()),
        Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => Ok(()),
        Err(_) => match std::fs::OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(&path)
        {
            Ok(mut file) => file.write_all(id.as_bytes()),
            Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => Ok(()),
            Err(e) => Err(e),
        },
    }
}

/// Gives the private copy of the index the real one's modification time.
///
/// Git trusts an entry's cached stat data only if the entry is older than the
/// index file itself ("racy git"): a file rewritten within the timestamp
/// granularity of the moment it was indexed, with the same size, looks unchanged
/// otherwise. A plain copy carries a fresh mtime and would hide exactly those
/// edits. The copy of a read-only index is read-only too, so it is made
/// owner-writable first (only that bit: never group or world).
fn keep_modification_time(real: &Path, copy: &Path) -> std::io::Result<()> {
    let modified = std::fs::metadata(real)?.modified()?;
    make_owner_writable(copy)?;
    std::fs::OpenOptions::new()
        .write(true)
        .open(copy)?
        .set_modified(modified)
}

#[cfg(unix)]
fn make_owner_writable(path: &Path) -> std::io::Result<()> {
    use std::os::unix::fs::PermissionsExt;
    let mut permissions = std::fs::metadata(path)?.permissions();
    permissions.set_mode(permissions.mode() | 0o200);
    std::fs::set_permissions(path, permissions)
}

#[cfg(windows)]
#[allow(
    clippy::permissions_set_readonly_false,
    reason = "on Windows this only clears FILE_ATTRIBUTE_READONLY of our own private copy"
)]
fn make_owner_writable(path: &Path) -> std::io::Result<()> {
    let mut permissions = std::fs::metadata(path)?.permissions();
    permissions.set_readonly(false);
    std::fs::set_permissions(path, permissions)
}

#[cfg(not(any(unix, windows)))]
fn make_owner_writable(_path: &Path) -> std::io::Result<()> {
    Ok(())
}

/// A throwaway index file inside the git directory, removed on drop.
pub(super) struct TempIndex {
    path: PathBuf,
    hooks: PathBuf,
    pub(super) timeout_secs: u64,
}

impl TempIndex {
    /// Seeds the copy from the real index when there is one, so unchanged files
    /// are recognized by their cached stat data and never rehashed.
    pub(super) fn seeded(repo: &ResolvedGitDirectory) -> Result<Self> {
        let admin = Admin::new(repo)?;
        std::fs::create_dir_all(&admin.hooks)?;
        let dir = admin.dir;
        let unique = format!(
            "terax-snapshot-{}-{}-{}.index",
            std::process::id(),
            TEMP_COUNTER.fetch_add(1, Ordering::Relaxed),
            SystemTime::now()
                .duration_since(UNIX_EPOCH)
                .map(|d| d.as_nanos())
                .unwrap_or(0)
        );
        // Built before anything can fail, so `Drop` removes the copy on every path.
        let temp = Self {
            path: dir.join(unique),
            hooks: admin.hooks,
            timeout_secs: SNAPSHOT_TIMEOUT_SECS,
        };
        let real = dir.join("index");
        if real.is_file() {
            std::fs::copy(&real, &temp.path)?;
            if keep_modification_time(&real, &temp.path).is_err() {
                // A copy that cannot be dated like the original would hide edits
                // (see `keep_modification_time`). An index that knows nothing is
                // slower, since every file is read again, but exact.
                let _ = std::fs::remove_file(&temp.path);
            }
        }
        Ok(temp)
    }

    pub(super) fn empty(repo: &ResolvedGitDirectory) -> Result<Self> {
        let temp = Self::seeded(repo)?;
        let _ = std::fs::remove_file(&temp.path);
        Ok(temp)
    }

    fn options(&self, stdin: Option<Vec<u8>>) -> RunOptions {
        RunOptions {
            env: vec![(
                OsString::from("GIT_INDEX_FILE"),
                crate::modules::git::utils::git_arg(&self.path),
            )],
            stdin,
            ..Default::default()
        }
    }
}

impl Drop for TempIndex {
    fn drop(&mut self) {
        let _ = std::fs::remove_file(&self.path);
        let mut lock = self.path.clone().into_os_string();
        lock.push(".lock");
        let _ = std::fs::remove_file(PathBuf::from(lock));
    }
}

/// Config for every plumbing call a checkpoint makes: no filesystem-monitor
/// daemon is started or consulted, no hook of the user's can run (`hooks` is a
/// real, empty directory, which every platform resolves the same way), and a
/// file with mixed line endings is snapshotted instead of failing
/// `core.safecrlf`.
pub fn plumbing_config(hooks: &Path) -> Vec<OsString> {
    let mut hooks_arg = OsString::from("core.hooksPath=");
    hooks_arg.push(crate::modules::git::utils::git_arg(hooks));
    let mut args = os_args(["-c", "core.fsmonitor=false", "-c"]);
    args.push(hooks_arg);
    args.extend(os_args(["-c", "core.safecrlf=false"]));
    args
}

fn with_plumbing_config(hooks: &Path, args: Vec<OsString>) -> Vec<OsString> {
    let mut full = plumbing_config(hooks);
    full.extend(args);
    full
}

/// The modification time of a freshly seeded private index (test hook).
#[cfg(test)]
pub(crate) fn seeded_index_mtime_for_tests(
    repo: &ResolvedGitDirectory,
) -> Result<std::time::SystemTime> {
    let temp = TempIndex::seeded(repo)?;
    Ok(std::fs::metadata(&temp.path)?.modified()?)
}

pub(super) fn run_indexed(
    repo: &ResolvedGitDirectory,
    temp: &TempIndex,
    args: Vec<OsString>,
    stdin: Option<Vec<u8>>,
) -> Result<GitOutput> {
    run_git_with(
        &repo.workspace,
        Some(&repo.git_path),
        with_plumbing_config(&temp.hooks, args),
        temp.timeout_secs,
        temp.options(stdin),
    )
}

#[derive(Debug)]
pub struct Snapshot {
    pub tree: String,
    pub consistent: bool,
    pub passes: u32,
    pub warnings: Vec<String>,
    /// Everything the tree does not hold: files that kept disappearing or could
    /// not be read (for a tracked file the index's version is recorded instead)
    /// and nested repositories without a commit. Never shortened, because a
    /// restore relies on it; `reported` shortens it for people.
    pub unstable_paths: Vec<String>,
}

/// Whether `path` is one of `roots` or lies inside one.
pub(super) fn is_under(roots: &[String], path: &str) -> bool {
    roots.iter().any(|root| {
        path.strip_prefix(root.as_str())
            .is_some_and(|rest| rest.is_empty() || rest.starts_with('/'))
    })
}

fn reported(paths: &[String]) -> Vec<String> {
    paths.iter().take(MAX_UNSTABLE_REPORTED).cloned().collect()
}

pub(super) fn ensure_supported(repo: &ResolvedGitDirectory) -> Result<()> {
    if repo.workspace.is_wsl() {
        return Err(GitError::Unsupported(
            "checkpoints are not supported in WSL workspaces yet",
        ));
    }
    Ok(())
}

fn warn(warnings: &mut Vec<String>, code: &str) {
    if !warnings.iter().any(|w| w == code) {
        warnings.push(code.to_string());
    }
}

/// The file git reports it could not `stat`: it was listed by the directory
/// walk and gone (or being replaced) by the time git looked, i.e. an agent
/// writing while we snapshot.
pub fn vanished_path(stderr: &str) -> Option<String> {
    let line = stderr.lines().find(|l| l.contains("unable to stat '"))?;
    let rest = line.split_once("unable to stat '")?.1;
    let end = rest.rfind("': ")?;
    Some(rest[..end].to_string())
}

/// Every `error:` of git, without that word. A name may contain a line break,
/// so an error goes on until the next one.
fn errors(stderr: &str) -> impl Iterator<Item = &str> {
    let mut rest = Some(stderr);
    std::iter::from_fn(move || {
        let (error, next) = match rest?.split_once("\nerror: ") {
            Some((error, next)) => (error, Some(next)),
            None => (rest?, None),
        };
        rest = next;
        Some(error)
    })
    .map(|error| error.strip_prefix("error: ").unwrap_or(error))
}

/// Files `git add --ignore-errors` reported as unreadable or changing mid-read.
pub fn unindexed_paths(stderr: &str) -> Vec<String> {
    errors(stderr)
        .filter_map(|error| {
            let rest = error.strip_prefix("unable to index file '")?;
            let path = match rest.split_once("'\n") {
                Some((path, _)) => path,
                None => rest.strip_suffix('\'')?,
            };
            // Newer Git names a nested repository here too, with a slash.
            Some(path.trim_end_matches('/').to_string())
        })
        .collect()
}

/// Repositories nested in the worktree that have no commit yet. Git cannot
/// record them, but it adds everything else.
pub fn empty_repositories(stderr: &str) -> Vec<String> {
    errors(stderr)
        .filter_map(|error| {
            let rest = error.strip_prefix('\'')?;
            let (path, _) = rest.split_once("' does not have a commit checked out")?;
            Some(path.trim_end_matches('/').to_string())
        })
        .collect()
}

/// One `git add -A` pass over the private index. A file that vanishes aborts
/// git's whole pass (the index is left unwritten, so a retry starts clean);
/// the pass is retried with that file excluded and the file is reported in
/// `unstable` rather than failing the snapshot.
fn add_everything(
    repo: &ResolvedGitDirectory,
    temp: &TempIndex,
    warnings: &mut Vec<String>,
    unstable: &mut Vec<String>,
    excluded: &[String],
) -> Result<()> {
    let mut vanished: Vec<String> = Vec::new();
    for attempt in 1..=(ADD_ATTEMPTS + MAX_VANISHED_FILES as u32) {
        let mut args = os_args(["add", "-A", "--ignore-errors", "--", "."]);
        args.extend(
            vanished
                .iter()
                .chain(excluded)
                .map(|path| OsString::from(format!(":(exclude,literal){path}"))),
        );
        let output = run_indexed(repo, temp, args, None)?;
        if output.timed_out {
            return Err(GitError::TimedOut("git add"));
        }
        if output.exit_code == Some(0) {
            return Ok(());
        }
        let stderr = String::from_utf8_lossy(&output.stderr).into_owned();
        let repositories = empty_repositories(&stderr);
        if !stderr.contains("fatal:")
            && (stderr.contains("unable to index file") || !repositories.is_empty())
        {
            // `--ignore-errors`: files that could not be read are skipped, the
            // rest was added and the index written; git only exits non-zero.
            if output.stderr.len() >= MAX_OUTPUT_BYTES {
                return Err(GitError::command(
                    "git add failed",
                    "too many files could not be read",
                ));
            }
            warn(warnings, "unreadable-files");
            for path in unindexed_paths(&stderr).into_iter().chain(repositories) {
                if !unstable.contains(&path) {
                    unstable.push(path);
                }
            }
            return Ok(());
        }
        if let Some(path) = vanished_path(&stderr) {
            if vanished.len() < MAX_VANISHED_FILES && !vanished.contains(&path) {
                warn(warnings, "unstable-files-skipped");
                if !unstable.contains(&path) {
                    unstable.push(path.clone());
                }
                vanished.push(path);
                std::thread::sleep(std::time::Duration::from_millis(
                    u64::from(attempt.min(5)) * 5,
                ));
                continue;
            }
        }
        return ensure_success(&output, "git add failed");
    }
    Err(GitError::command(
        "git add failed",
        "the working tree kept changing during the snapshot",
    ))
}

fn write_tree(repo: &ResolvedGitDirectory, temp: &TempIndex) -> Result<String> {
    let output = run_indexed(repo, temp, os_args(["write-tree"]), None)?;
    ensure_success(&output, "git write-tree failed")?;
    Ok(stdout_text(&output))
}

/// Freezes the working tree (tracked files plus untracked, non-ignored ones)
/// into a tree object without touching the real index. With `verify`, the
/// snapshot is repeated until two consecutive passes agree or `MAX_PASSES` is
/// reached; `consistent` reports whether they did.
pub fn snapshot_tree(repo: &ResolvedGitDirectory, verify: bool) -> Result<Snapshot> {
    ensure_supported(repo)?;
    let temp = TempIndex::seeded(repo)?;
    snapshot_index(repo, verify, &temp, &[])
}

pub(super) fn review_snapshot(repo: &ResolvedGitDirectory) -> Result<Snapshot> {
    ensure_supported(repo)?;
    let temp = TempIndex::seeded(repo)?;
    if !temp.path.try_exists()? && temp.path.with_file_name("index").try_exists()? {
        return Err(GitError::Unsupported(
            "Could not copy the index for review.",
        ));
    }
    // Check the same private index that add -A would otherwise flatten.
    let unmerged = run_indexed(repo, &temp, os_args(["ls-files", "--unmerged", "-z"]), None)?;
    ensure_success(&unmerged, "git ls-files failed")?;
    if unmerged.truncated || !unmerged.stdout.is_empty() {
        return Err(GitError::Unsupported(
            "The index has unresolved conflicts. Review them before taking a snapshot.",
        ));
    }
    snapshot_index(repo, false, &temp, &[])
}

pub(super) fn snapshot_index(
    repo: &ResolvedGitDirectory,
    verify: bool,
    temp: &TempIndex,
    excluded: &[String],
) -> Result<Snapshot> {
    let mut warnings = Vec::new();
    let mut unstable = Vec::new();
    add_everything(repo, temp, &mut warnings, &mut unstable, excluded)?;
    let mut tree = write_tree(repo, temp)?;
    let mut passes = 1;
    let mut consistent = false;
    while verify && passes < MAX_PASSES {
        add_everything(repo, temp, &mut warnings, &mut unstable, excluded)?;
        let again = write_tree(repo, temp)?;
        passes += 1;
        if again == tree {
            consistent = true;
            break;
        }
        tree = again;
    }
    if verify && !consistent {
        warn(&mut warnings, "concurrent-writes");
    }
    Ok(Snapshot {
        tree,
        consistent,
        passes,
        warnings,
        unstable_paths: unstable,
    })
}

#[derive(Debug, Clone, Serialize, PartialEq, Eq, specta::Type)]
#[serde(rename_all = "camelCase")]
pub struct CheckpointInfo {
    #[serde(rename = "ref")]
    pub ref_name: String,
    pub task_id: String,
    pub turn: u32,
    pub commit: String,
    pub tree: String,
    /// HEAD when the checkpoint was taken; `None` for an unborn branch.
    pub parent: Option<String>,
    pub created_at_secs: i64,
    /// The worktree that made it (not sent to the frontend).
    #[serde(skip)]
    pub worktree_id: Option<String>,
}

/// What a checkpoint does and does not capture, stated in the result so the UI
/// never has to assume.
#[derive(Debug, Serialize, specta::Type)]
#[serde(rename_all = "camelCase")]
pub struct CheckpointLimits {
    /// The snapshot is not atomic: files written while it runs may be mixed.
    pub atomic: bool,
    pub captures_ignored_files: bool,
    /// Submodules are recorded as their commit pointer only.
    pub captures_submodule_contents: bool,
    /// Restoring puts files back; what was staged is not recorded.
    pub captures_index_state: bool,
}

const LIMITS: CheckpointLimits = CheckpointLimits {
    atomic: false,
    captures_ignored_files: false,
    captures_submodule_contents: false,
    captures_index_state: false,
};

#[derive(Debug, Serialize, specta::Type)]
#[serde(rename_all = "camelCase")]
pub struct CheckpointCreated {
    #[serde(flatten)]
    pub info: CheckpointInfo,
    /// Two consecutive snapshot passes produced the same tree.
    pub consistent: bool,
    pub passes: u32,
    pub warnings: Vec<String>,
    pub unstable_paths: Vec<String>,
    pub limits: CheckpointLimits,
    pub duration_ms: u64,
}

fn now_secs() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs() as i64)
        .unwrap_or(0)
}

/// A commit object for `tree` (no ref, no HEAD movement, never signed, a fixed
/// identity so a missing `user.name` cannot fail it).
fn write_commit(
    repo: &ResolvedGitDirectory,
    admin: &Admin,
    tree: &str,
    parent: Option<&str>,
    message: &str,
) -> Result<String> {
    let mut args = os_args(["-c", "commit.gpgsign=false", "commit-tree", tree]);
    if let Some(parent) = parent {
        args.extend(os_args(["-p", parent]));
    }
    args.extend(os_args(["-F", "-"]));
    let output = run_git_with(
        &repo.workspace,
        Some(&repo.git_path),
        admin.plumb(args)?,
        crate::modules::git::types::DEFAULT_TIMEOUT_SECS,
        RunOptions {
            env: ["AUTHOR", "COMMITTER"]
                .iter()
                .flat_map(|who| {
                    [
                        (
                            OsString::from(format!("GIT_{who}_NAME")),
                            OsString::from("Terax"),
                        ),
                        (
                            OsString::from(format!("GIT_{who}_EMAIL")),
                            OsString::from("terax@localhost"),
                        ),
                    ]
                })
                .collect(),
            stdin: Some(format!("{message}\n").into_bytes()),
            ..Default::default()
        },
    )?;
    ensure_success(&output, "git commit-tree failed")?;
    Ok(stdout_text(&output))
}

fn prepare_archive_index(repo: &ResolvedGitDirectory, temp: &TempIndex) -> Result<()> {
    let listing = run_indexed(
        repo,
        temp,
        os_args(["ls-files", "--stage", "-v", "-z"]),
        None,
    )?;
    ensure_success(&listing, "task archive index scan failed")?;
    if listing.truncated {
        return Err(GitError::command(
            "task archive",
            "index scan was truncated",
        ));
    }
    let mut assumed = Vec::new();
    for record in listing.stdout.split(|b| *b == 0).filter(|p| !p.is_empty()) {
        let path = record
            .splitn(2, |b| *b == b'\t')
            .nth(1)
            .ok_or_else(|| GitError::command("task archive", "invalid index record"))?;
        if matches!(record.first(), Some(b'S' | b's')) {
            return Err(GitError::command(
                "task archive",
                "skip-worktree entries must be materialized before archiving",
            ));
        }
        if record.get(2..8) == Some(b"160000") {
            let relative = std::str::from_utf8(path)
                .map_err(|_| GitError::command("task archive", "non-UTF-8 submodule path"))?;
            let directory = super::utils::resolve_within_repo(&repo.local_path, relative)?;
            if directory.is_dir() && std::fs::read_dir(&directory)?.next().is_some() {
                return Err(GitError::command("task archive", format!("submodule {relative} contains data that the task snapshot cannot preserve; deinitialize it after saving its work")));
            }
        }
        if record.first().is_some_and(u8::is_ascii_lowercase) {
            assumed.extend_from_slice(path);
            assumed.push(0);
        }
    }
    if !assumed.is_empty() {
        let output = run_indexed(
            repo,
            temp,
            os_args(["update-index", "--no-assume-unchanged", "-z", "--stdin"]),
            Some(assumed),
        )?;
        ensure_success(&output, "task archive index flags failed")?;
    }
    Ok(())
}

pub(crate) fn task_snapshot(
    repo: &ResolvedGitDirectory,
    id: &str,
    excluded: &[String],
) -> Result<super::task_state::TaskSnapshot> {
    let temp = TempIndex::seeded(repo)?;
    prepare_archive_index(repo, &temp)?;
    let mut excluded = excluded.to_vec();
    if !excluded.is_empty() {
        let input = excluded
            .iter()
            .flat_map(|p| p.bytes().chain(std::iter::once(0)))
            .collect();
        let ignored = run_indexed(
            repo,
            &temp,
            os_args(["check-ignore", "--stdin", "-z"]),
            Some(input),
        )?;
        if ignored.timed_out || ignored.truncated || !matches!(ignored.exit_code, Some(0 | 1)) {
            return Err(GitError::command(
                "task archive",
                "shared-link ignore check failed",
            ));
        }
        // An exclusion below an ignored directory makes git add treat that directory as explicit.
        excluded.retain(|p| !ignored.stdout.split(|b| *b == 0).any(|b| b == p.as_bytes()));
    }
    let snapshot = snapshot_index(repo, true, &temp, &excluded)?;
    prepare_archive_index(repo, &temp)?;
    if !snapshot.consistent || !snapshot.unstable_paths.is_empty() || !snapshot.warnings.is_empty()
    {
        return Err(GitError::command(
            "task archive",
            "could not capture a complete, stable snapshot; stop writers and retry",
        ));
    }
    let parent = super::plumbing::resolve_commit(repo, "HEAD")?;
    let admin = Admin::new(repo)?;
    let commit = write_commit(
        repo,
        &admin,
        &snapshot.tree,
        Some(&parent),
        "task archive snapshot",
    )?;
    let mut random = [0u8; 16];
    getrandom::fill(&mut random).map_err(|e| GitError::command("task snapshot", e.to_string()))?;
    let suffix: String = random.iter().map(|b| format!("{b:02x}")).collect();
    let reference = format!("refs/terax/tasks/{id}/archive/{suffix}");
    run_ok(
        repo,
        admin.plumb(os_args(["update-ref", &reference, &commit, ""]))?,
        "git update-ref failed",
    )?;
    Ok(super::task_state::TaskSnapshot {
        reference,
        commit,
        parent,
        captures_ignored_files: false,
    })
}

pub fn create(
    registry: &WorkspaceRegistry,
    worktree: &str,
    task_id: &str,
    turn: u32,
    workspace: &WorkspaceEnv,
) -> Result<CheckpointCreated> {
    if !refs::is_valid_task_id(task_id) {
        return Err(GitError::InvalidRef(task_id.to_string()));
    }
    let started = Instant::now();
    let repo = open_worktree(registry, worktree, workspace)?;
    ensure_supported(&repo)?;
    let admin = Admin::new(&repo)?;
    let lock = lock_for_repo(&repo);
    let _guard = lock.lock().unwrap_or_else(|e| e.into_inner());

    let name = refs::checkpoint_ref(task_id, turn);
    let mine = admin.worktree_id()?;
    // A task id reused by another worktree must not overwrite its checkpoints.
    let taken = list_records(&repo, task_id)?
        .into_iter()
        .any(|r| r.name == name && r.worktree_id.as_deref() != Some(mine.as_str()));
    if taken {
        return Err(GitError::command(
            "git checkpoint create",
            "that checkpoint belongs to another worktree",
        ));
    }

    let snapshot = snapshot_tree(&repo, true)?;
    let parent = head_commit_opt(&repo)?;
    let message = format!(
        "terax checkpoint {task_id}/{turn}{WORKTREE_MARK}{mine}{}",
        left_out_lines(&snapshot.unstable_paths)
    );
    let commit = write_commit(&repo, &admin, &snapshot.tree, parent.as_deref(), &message)?;
    run_ok(
        &repo,
        admin.plumb(os_args(["update-ref", name.as_str(), commit.as_str()]))?,
        "git update-ref failed",
    )?;
    // The newest checkpoint is now what the worktree is measured against.
    clear_last_restore(&admin);

    Ok(CheckpointCreated {
        info: CheckpointInfo {
            ref_name: name,
            task_id: task_id.to_string(),
            turn,
            commit,
            tree: snapshot.tree,
            parent,
            created_at_secs: now_secs(),
            worktree_id: None,
        },
        consistent: snapshot.consistent,
        passes: snapshot.passes,
        warnings: snapshot.warnings,
        unstable_paths: reported(&snapshot.unstable_paths),
        limits: LIMITS,
        duration_ms: started.elapsed().as_millis() as u64,
    })
}

const LIST_FORMAT: &str = "--format=%(refname)%00%(objectname)%00%(tree)%00%(parent)%00%(committerdate:unix)%00%(contents:subject)";

/// Every checkpoint ref's commit message ends with the id of the worktree that
/// made it, because refs live in the repository shared by all its worktrees:
/// only the owner may list, restore or prune them.
const WORKTREE_MARK: &str = " wt:";

/// One line in the body of a checkpoint's message for every path its tree does
/// not hold. Lists read the subject only, so older versions skip these.
const LEFT_OUT_MARK: &str = "left-out: ";

fn left_out_lines(paths: &[String]) -> String {
    if paths.is_empty() {
        return String::new();
    }
    let mut lines = String::from("\n");
    for path in paths {
        lines.push('\n');
        lines.push_str(LEFT_OUT_MARK);
        // As JSON, because a name may contain a line break.
        lines.push_str(&serde_json::Value::from(path.as_str()).to_string());
    }
    lines
}

/// What the tree of a checkpoint or safety snapshot does not hold. Empty for
/// any other commit and for checkpoints made before this was recorded.
pub(super) fn left_out_of(repo: &ResolvedGitDirectory, commit: &str) -> Result<Vec<String>> {
    let output = run_ok(
        repo,
        os_args(["cat-file", "commit", commit]),
        "git cat-file failed",
    )?;
    let text = String::from_utf8_lossy(&output.stdout);
    let Some((_, message)) = text.split_once("\n\n") else {
        return Ok(Vec::new());
    };
    let subject = message.split('\n').next().unwrap_or_default();
    if !subject.starts_with("terax ") || subject_worktree_id(subject).is_none() {
        return Ok(Vec::new());
    }
    if output.truncated {
        return Err(GitError::command("git cat-file", "the message is too long"));
    }
    Ok(message
        .split('\n')
        .filter_map(|line| line.strip_prefix(LEFT_OUT_MARK))
        .map(|path| serde_json::from_str(path).unwrap_or_else(|_| path.to_string()))
        .collect())
}

/// What the worktree is expected to look like right after a restore: the
/// restored checkpoint's tree. Kept in the worktree's git directory until the
/// next checkpoint is made (which replaces it as the baseline).
struct LastRestore {
    task_id: String,
    ref_name: String,
    tree: String,
}

fn read_last_restore(admin: &Admin) -> Option<LastRestore> {
    let text = std::fs::read_to_string(admin.dir.join(LAST_RESTORE_FILE)).ok()?;
    let mut lines = text.lines();
    let task_id = lines.next()?.to_string();
    let ref_name = lines.next()?.to_string();
    let tree = lines.next()?.to_string();
    (refs::is_valid_task_id(&task_id) && refs::parse_restore_source(&ref_name).is_some()).then_some(
        LastRestore {
            task_id,
            ref_name,
            tree,
        },
    )
}

fn write_last_restore(admin: &Admin, task_id: &str, ref_name: &str, tree: &str) {
    let _ = std::fs::write(
        admin.dir.join(LAST_RESTORE_FILE),
        format!("{task_id}\n{ref_name}\n{tree}\n"),
    );
}

fn clear_last_restore(admin: &Admin) {
    let _ = std::fs::remove_file(admin.dir.join(LAST_RESTORE_FILE));
}

/// The worktree id a checkpoint commit subject ends with.
pub fn subject_worktree_id(subject: &str) -> Option<&str> {
    let id = subject.rsplit_once(WORKTREE_MARK)?.1.trim();
    (!id.is_empty()).then_some(id)
}

/// One line of `for-each-ref` output in `LIST_FORMAT`.
struct RefRecord {
    name: String,
    commit: String,
    tree: String,
    parent: Option<String>,
    created_at_secs: i64,
    worktree_id: Option<String>,
}

fn parse_ref_records(output: &[u8]) -> Vec<RefRecord> {
    String::from_utf8_lossy(output)
        .lines()
        .filter_map(|line| {
            let mut fields = line.split('\0');
            let name = fields.next()?.to_string();
            let commit = fields.next()?.to_string();
            let tree = fields.next()?.to_string();
            let parent = fields.next()?.split_whitespace().next().map(str::to_string);
            let created_at_secs = fields.next()?.parse().unwrap_or(0);
            let subject = fields.next().unwrap_or("");
            Some(RefRecord {
                name,
                commit,
                tree,
                parent,
                created_at_secs,
                worktree_id: subject_worktree_id(subject).map(str::to_string),
            })
        })
        .collect()
}

fn info_of(record: RefRecord) -> Option<CheckpointInfo> {
    let (task, turn) = refs::parse_checkpoint_ref(&record.name)?;
    Some(CheckpointInfo {
        task_id: task.to_string(),
        turn,
        ref_name: record.name,
        commit: record.commit,
        tree: record.tree,
        parent: record.parent,
        created_at_secs: record.created_at_secs,
        worktree_id: record.worktree_id,
    })
}

/// Parses `for-each-ref` output in `LIST_FORMAT`: the turn checkpoints, ordered
/// by turn (safety snapshots are not turns and are left out).
pub fn parse_checkpoint_list(output: &[u8]) -> Vec<CheckpointInfo> {
    let mut infos: Vec<CheckpointInfo> = parse_ref_records(output)
        .into_iter()
        .filter_map(info_of)
        .collect();
    infos.sort_by_key(|info| info.turn);
    infos
}

fn list_records(repo: &ResolvedGitDirectory, task_id: &str) -> Result<Vec<RefRecord>> {
    let prefix = refs::checkpoint_task_prefix(task_id);
    let output = run_ok(
        repo,
        os_args(["for-each-ref", LIST_FORMAT, prefix.as_str()]),
        "git for-each-ref failed",
    )?;
    Ok(parse_ref_records(&output.stdout))
}

/// This worktree's turn checkpoints of `task_id`, ordered by turn.
fn list_for(
    repo: &ResolvedGitDirectory,
    admin: &Admin,
    task_id: &str,
) -> Result<Vec<CheckpointInfo>> {
    // A worktree that never made a checkpoint has no id and owns nothing.
    let Some(mine) = admin.existing_worktree_id() else {
        return Ok(Vec::new());
    };
    let mut infos: Vec<CheckpointInfo> = list_records(repo, task_id)?
        .into_iter()
        .filter(|r| r.worktree_id.as_deref() == Some(mine.as_str()))
        .filter_map(info_of)
        .collect();
    infos.sort_by_key(|info| info.turn);
    Ok(infos)
}

pub fn list(
    registry: &WorkspaceRegistry,
    worktree: &str,
    task_id: &str,
    workspace: &WorkspaceEnv,
) -> Result<Vec<CheckpointInfo>> {
    if !refs::is_valid_task_id(task_id) {
        return Err(GitError::InvalidRef(task_id.to_string()));
    }
    let repo = open_worktree(registry, worktree, workspace)?;
    list_for(&repo, &Admin::new(&repo)?, task_id)
}

pub fn prune(
    registry: &WorkspaceRegistry,
    worktree: &str,
    task_id: &str,
    workspace: &WorkspaceEnv,
) -> Result<u32> {
    if !refs::is_valid_task_id(task_id) {
        return Err(GitError::InvalidRef(task_id.to_string()));
    }
    let repo = open_worktree(registry, worktree, workspace)?;
    let admin = Admin::new(&repo)?;
    let lock = lock_for_repo(&repo);
    let _guard = lock.lock().unwrap_or_else(|e| e.into_inner());
    // Turn checkpoints and the safety snapshots of restores, this worktree's
    // only: another worktree may use the same task id.
    let Some(mine) = admin.existing_worktree_id() else {
        return Ok(0);
    };
    let names: Vec<String> = list_records(&repo, task_id)?
        .into_iter()
        .filter(|r| r.worktree_id.as_deref() == Some(mine.as_str()))
        .map(|r| r.name)
        .collect();
    if names.is_empty() {
        return Ok(0);
    }
    let mut script = String::new();
    for name in &names {
        script.push_str("delete ");
        script.push_str(name);
        script.push('\n');
    }
    let output = run_git_with(
        &repo.workspace,
        Some(&repo.git_path),
        admin.plumb(os_args(["update-ref", "--stdin"]))?,
        crate::modules::git::types::DEFAULT_TIMEOUT_SECS,
        RunOptions {
            stdin: Some(script.into_bytes()),
            ..Default::default()
        },
    )?;
    ensure_success(&output, "git update-ref failed")?;
    clear_last_restore(&admin);
    Ok(names.len() as u32)
}

#[derive(Debug, Clone, Serialize, PartialEq, Eq, specta::Type)]
#[serde(rename_all = "camelCase")]
pub struct ChangedPath {
    pub path: String,
    pub status: FileStatus,
}

#[derive(Debug, Clone, Serialize, PartialEq, Eq, specta::Type)]
#[serde(rename_all = "camelCase")]
pub struct Skipped {
    pub path: String,
    pub reason: String,
}

#[derive(Debug, Clone, Copy, Serialize, PartialEq, Eq, specta::Type)]
#[serde(rename_all = "camelCase")]
pub enum RestoreRefusal {
    /// Files changed since the latest checkpoint, or since the last restore
    /// when that is newer; restoring would lose them.
    ChangedSinceLatest,
}

#[derive(Debug, Serialize, specta::Type)]
#[serde(rename_all = "camelCase")]
pub struct RestoreReport {
    pub restored: bool,
    pub refusal: Option<RestoreRefusal>,
    pub latest_ref: Option<String>,
    /// What the working tree was compared against: the last restore's target
    /// when a restore happened after the latest checkpoint, else `latest_ref`.
    pub baseline_ref: Option<String>,
    /// Files that differ between the working tree and the baseline (capped at
    /// `MAX_DIRTY_REPORTED`).
    pub dirty: Vec<ChangedPath>,
    pub dirty_total: u32,
    pub written: u32,
    pub removed: u32,
    pub skipped: Vec<Skipped>,
    /// HEAD is not where it was when the checkpoint was taken (the agent
    /// committed, or switched branches). Commits are left alone.
    pub head_moved: bool,
    /// Index entries of the touched paths were reset to HEAD.
    pub index_synced: bool,
    pub consistent: bool,
    /// Files that kept changing under the pre-restore snapshot and were left
    /// out of it.
    pub unstable_paths: Vec<String>,
    /// The working tree as it was before this restore, kept under a ref so the
    /// restore can be undone by restoring this ref. Present whenever the
    /// restore could drop work that no checkpoint holds.
    pub safety: Option<SafetySnapshot>,
    pub atomic: bool,
}

#[derive(Debug, Clone, Serialize, PartialEq, Eq, specta::Type)]
#[serde(rename_all = "camelCase")]
pub struct SafetySnapshot {
    #[serde(rename = "ref")]
    pub ref_name: String,
    pub commit: String,
    pub tree: String,
}

fn now_millis() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_millis() as u64)
        .unwrap_or(0)
}

/// Records `snapshot` (the working tree about to be overwritten) under a fresh
/// `refs/terax/checkpoints/<task>/prerestore-<millis>` ref. An existing ref is
/// never replaced.
fn write_safety_snapshot(
    repo: &ResolvedGitDirectory,
    admin: &Admin,
    task_id: &str,
    snapshot: &Snapshot,
    parent: Option<&str>,
    worktree: &str,
) -> Result<SafetySnapshot> {
    let tree = snapshot.tree.as_str();
    let message = format!(
        "terax prerestore {task_id}{WORKTREE_MARK}{worktree}{}",
        left_out_lines(&snapshot.unstable_paths)
    );
    let commit = write_commit(repo, admin, tree, parent, &message)?;
    for millis in (now_millis()..).take(50) {
        let name = refs::prerestore_ref(task_id, millis);
        // An empty old value makes update-ref fail if the ref already exists.
        let output = run(
            repo,
            admin.plumb(os_args(["update-ref", name.as_str(), commit.as_str(), ""]))?,
        )?;
        if output.exit_code == Some(0) {
            return Ok(SafetySnapshot {
                ref_name: name,
                commit,
                tree: tree.to_string(),
            });
        }
    }
    Err(GitError::command(
        "git update-ref failed",
        "could not create the pre-restore safety ref",
    ))
}

fn tree_of(repo: &ResolvedGitDirectory, commit: &str) -> Result<String> {
    let output = run_ok(
        repo,
        os_args(["rev-parse", "--verify", &format!("{commit}^{{tree}}")]),
        "git rev-parse failed",
    )?;
    Ok(stdout_text(&output))
}

pub(super) fn diff_trees(
    repo: &ResolvedGitDirectory,
    a: &str,
    b: &str,
) -> Result<Vec<DiffFileSummary>> {
    let output = run_ok(
        repo,
        os_args(["diff-tree", "-r", "-z", "--no-renames", a, b]),
        "git diff-tree failed",
    )?;
    if output.truncated {
        return Err(GitError::command("git diff-tree", "too many changed files"));
    }
    Ok(parse_raw_numstat_z(&output.stdout))
}

/// A path that may be written or removed during a restore: relative, no `..`,
/// nothing inside `.git`, no NUL or control characters.
pub fn is_safe_restore_path(path: &str) -> bool {
    !path.is_empty()
        && !path.starts_with('/')
        && !path.contains('\\')
        && !path.chars().any(|c| c.is_control())
        && !path.split('/').any(|part| {
            part.is_empty() || part == "." || part == ".." || part.eq_ignore_ascii_case(".git")
        })
}

#[derive(Debug, Default, PartialEq, Eq)]
pub struct RestorePlan {
    pub writes: Vec<String>,
    pub deletes: Vec<String>,
    pub skipped: Vec<Skipped>,
}

/// `changes` is the diff from the current tree to the checkpoint tree: what is
/// `Added` exists only in the checkpoint (write it), `Deleted` only now (remove
/// it).
pub fn plan_restore(changes: &[DiffFileSummary]) -> RestorePlan {
    let mut plan = RestorePlan::default();
    for change in changes {
        let skip = |reason: &str| Skipped {
            path: change.path.clone(),
            reason: reason.to_string(),
        };
        if !is_safe_restore_path(&change.path) {
            plan.skipped.push(skip("unsafe-path"));
            continue;
        }
        if change.submodule {
            plan.skipped.push(skip("submodule"));
            continue;
        }
        match change.status {
            FileStatus::Added | FileStatus::Modified => plan.writes.push(change.path.clone()),
            FileStatus::Deleted => plan.deletes.push(change.path.clone()),
            FileStatus::TypeChanged => {
                plan.deletes.push(change.path.clone());
                plan.writes.push(change.path.clone());
            }
            _ => plan.skipped.push(skip("unsupported-change")),
        }
    }
    plan
}

/// Removes a file or symlink without following symlinks in its parent chain,
/// then prunes directories that became empty. `Ok(false)` when already gone.
pub(super) fn remove_tracked_path(root: &Path, rel: &str) -> std::result::Result<bool, String> {
    let full = root.join(rel);
    let Some(parent) = full.parent() else {
        return Err("no parent".into());
    };
    let canonical_parent = match std::fs::canonicalize(parent) {
        Ok(path) => path,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(false),
        Err(e) => return Err(e.to_string()),
    };
    if !canonical_parent.starts_with(root) {
        return Err("outside-worktree".into());
    }
    match std::fs::symlink_metadata(&full) {
        Ok(meta) if meta.is_dir() => return Err("is-directory".into()),
        Ok(_) => std::fs::remove_file(&full).map_err(|e| e.to_string())?,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(false),
        Err(e) => return Err(e.to_string()),
    }
    let mut dir = full.parent().map(Path::to_path_buf);
    while let Some(current) = dir {
        if current == root || !current.starts_with(root) || std::fs::remove_dir(&current).is_err() {
            break;
        }
        dir = current.parent().map(Path::to_path_buf);
    }
    Ok(true)
}

/// Whether `rel` can be written without removing anything else. Git clears a
/// folder or a file that stands in the way, along with the ignored files in it.
pub(super) fn way_is_clear(root: &Path, rel: &str) -> bool {
    let full = root.join(rel);
    let folder = std::fs::symlink_metadata(&full).is_ok_and(|m| m.is_dir());
    if folder && std::fs::remove_dir(&full).is_err() {
        return false;
    }
    full.ancestors()
        .skip(1)
        .take_while(|dir| *dir != root)
        .all(|dir| std::fs::symlink_metadata(dir).map_or(true, |m| m.is_dir()))
}

pub(super) fn sync_index_to_head(
    repo: &ResolvedGitDirectory,
    admin: &Admin,
    paths: &[String],
) -> bool {
    let has_head = matches!(head_commit_opt(repo), Ok(Some(_)));
    for chunk in paths.chunks(INDEX_SYNC_CHUNK) {
        let mut args = if has_head {
            os_args(["--literal-pathspecs", "reset", "-q", "HEAD", "--"])
        } else {
            os_args([
                "--literal-pathspecs",
                "rm",
                "--cached",
                "-q",
                "-r",
                "--ignore-unmatch",
                "--",
            ])
        };
        args.extend(os_args(chunk));
        let Ok(args) = admin.plumb(args) else {
            return false;
        };
        match run(repo, args) {
            Ok(output) if output.exit_code == Some(0) => {}
            _ => return false,
        }
    }
    true
}

/// `target` as it is on disk after a restore that left some paths alone: those
/// are still what they were in `before`. The next restore compares with this.
fn tree_with(
    repo: &ResolvedGitDirectory,
    target: &str,
    before: &str,
    skipped: &[Skipped],
) -> Result<String> {
    let temp = TempIndex::empty(repo)?;
    let read = run_indexed(repo, &temp, os_args(["read-tree", target]), None)?;
    ensure_success(&read, "git read-tree failed")?;
    let mut records: Vec<u8> = Vec::new();
    for Skipped { path, .. } in skipped {
        records.extend_from_slice(format!("0 {}\t{path}\0", "0".repeat(before.len())).as_bytes());
    }
    for paths in skipped.chunks(200) {
        let mut args = os_args(["ls-tree", "-r", "-z", "--full-tree", before, "--"]);
        args.extend(paths.iter().map(|skipped| OsString::from(&skipped.path)));
        let listing = run_indexed(repo, &temp, args, None)?;
        ensure_success(&listing, "git ls-tree failed")?;
        if listing.truncated {
            return Err(GitError::command("git ls-tree failed", "too many paths"));
        }
        records.extend_from_slice(&listing.stdout);
    }
    let update = run_indexed(
        repo,
        &temp,
        os_args(["update-index", "-z", "--index-info"]),
        Some(records),
    )?;
    ensure_success(&update, "git update-index failed")?;
    write_tree(repo, &temp)
}

pub fn restore(
    registry: &WorkspaceRegistry,
    worktree: &str,
    reference: &str,
    force: bool,
    workspace: &WorkspaceEnv,
) -> Result<RestoreReport> {
    let Some(task_id) = refs::parse_restore_source(reference) else {
        return Err(GitError::InvalidRef(reference.to_string()));
    };
    let repo = open_worktree(registry, worktree, workspace)?;
    ensure_supported(&repo)?;
    let admin = Admin::new(&repo)?;
    let lock = lock_for_repo(&repo);
    let _guard = lock.lock().unwrap_or_else(|e| e.into_inner());

    // The refs are shared by every worktree of the repository; only a
    // checkpoint this worktree made may be restored into it.
    let mine = admin.existing_worktree_id().ok_or_else(|| {
        GitError::command(
            "git checkpoint restore",
            "no such checkpoint for this worktree",
        )
    })?;
    let target = list_records(&repo, task_id)?
        .into_iter()
        .find(|r| r.name == reference && r.worktree_id.as_deref() == Some(mine.as_str()))
        .ok_or_else(|| {
            GitError::command(
                "git checkpoint restore",
                "no such checkpoint for this worktree",
            )
        })?;
    let target_tree = tree_of(&repo, &target.commit)?;
    let target_left_out = left_out_of(&repo, &target.commit)?;
    let latest = list_for(&repo, &admin, task_id)?.pop();
    let target_parent = target.parent.clone();

    // What the worktree should look like if nobody touched it since: the tree
    // the last restore wrote when that happened after the latest checkpoint
    // (making a checkpoint clears the marker), otherwise the latest checkpoint.
    // Without this, restoring forward (turn 1, then turn 2) would always count
    // the first restore itself as a change.
    let after_restore = read_last_restore(&admin)
        .filter(|r| r.task_id == task_id && verify_tree(&repo, &r.tree).is_ok());
    let (baseline_tree, baseline_ref) = match (&after_restore, &latest) {
        (Some(restore), _) => (Some(restore.tree.clone()), Some(restore.ref_name.clone())),
        (None, Some(latest)) => (Some(latest.tree.clone()), Some(latest.ref_name.clone())),
        (None, None) => (None, None),
    };

    let snapshot = snapshot_tree(&repo, true)?;
    let mut report = RestoreReport {
        restored: false,
        refusal: None,
        latest_ref: latest.as_ref().map(|l| l.ref_name.clone()),
        baseline_ref,
        dirty: Vec::new(),
        dirty_total: 0,
        written: 0,
        removed: 0,
        skipped: Vec::new(),
        head_moved: head_commit_opt(&repo)? != target_parent,
        index_synced: true,
        consistent: snapshot.consistent,
        unstable_paths: reported(&snapshot.unstable_paths),
        safety: None,
        atomic: false,
    };

    if !force {
        if let Some(baseline) = &baseline_tree {
            let dirty = diff_trees(&repo, baseline, &snapshot.tree)?;
            if !dirty.is_empty() {
                report.dirty_total = dirty.len() as u32;
                report.dirty = dirty
                    .into_iter()
                    .take(MAX_DIRTY_REPORTED)
                    .map(|d| ChangedPath {
                        path: d.path,
                        status: d.status,
                    })
                    .collect();
                report.refusal = Some(RestoreRefusal::ChangedSinceLatest);
                return Ok(report);
            }
        }
    }

    let changes = diff_trees(&repo, &snapshot.tree, &target_tree)?;
    let mut plan = plan_restore(&changes);
    report.skipped.append(&mut plan.skipped);
    // Forced or not, two kinds of paths stay as they are: what lies in a
    // repository the snapshot could not look into, so nothing could bring it
    // back, and what the checkpoint left out, so it cannot say what was there.
    let keep = |path: &str| {
        let unseen = snapshot
            .unstable_paths
            .iter()
            .any(|root| root.as_str() != path && is_under(std::slice::from_ref(root), path));
        if unseen {
            Some("nested-repository")
        } else {
            is_under(&target_left_out, path).then_some("not-in-checkpoint")
        }
    };
    let mut kept: Vec<Skipped> = Vec::new();
    for paths in [&mut plan.writes, &mut plan.deletes] {
        paths.retain(|path| {
            let Some(reason) = keep(path) else {
                return true;
            };
            if !kept.iter().any(|skipped| skipped.path == *path) {
                kept.push(Skipped {
                    path: path.clone(),
                    reason: reason.into(),
                });
            }
            false
        });
    }
    report.skipped.append(&mut kept);

    // A path that is on disk but was not in the snapshot is an ignored file;
    // it is never overwritten.
    let in_snapshot: std::collections::HashSet<&str> = changes
        .iter()
        .filter(|c| c.status != FileStatus::Added)
        .map(|c| c.path.as_str())
        .collect();
    let mut writes: Vec<&String> = Vec::new();
    for path in &plan.writes {
        let exists = std::fs::symlink_metadata(repo.local_path.join(path)).is_ok();
        if exists && !in_snapshot.contains(path.as_str()) {
            report.skipped.push(Skipped {
                path: path.clone(),
                reason: "ignored-file-in-the-way".into(),
            });
        } else {
            writes.push(path);
        }
    }

    // Everything that can fail before the working tree is touched happens now:
    // the safety snapshot (so a forced or lossy restore can be undone) and the
    // private index the files are written from.
    let needs_safety = force || baseline_tree.as_ref().is_none_or(|t| *t != snapshot.tree);
    if needs_safety {
        let head = head_commit_opt(&repo)?;
        report.safety = Some(write_safety_snapshot(
            &repo,
            &admin,
            task_id,
            &snapshot,
            head.as_deref(),
            &mine,
        )?);
    }
    let staged = if writes.is_empty() {
        None
    } else {
        let temp = TempIndex::empty(&repo)?;
        let read = run_indexed(
            &repo,
            &temp,
            os_args(["read-tree", target_tree.as_str()]),
            None,
        )?;
        ensure_success(&read, "git read-tree failed")?;
        Some(temp)
    };

    let mut touched: Vec<String> = Vec::new();
    for path in &plan.deletes {
        match remove_tracked_path(&repo.local_path, path) {
            Ok(true) => {
                report.removed += 1;
                touched.push(path.clone());
            }
            Ok(false) => {}
            Err(reason) => report.skipped.push(Skipped {
                path: path.clone(),
                reason,
            }),
        }
    }

    writes.retain(|path| {
        let clear = way_is_clear(&repo.local_path, path);
        if !clear {
            report.skipped.push(Skipped {
                path: (*path).clone(),
                reason: "ignored-file-in-the-way".into(),
            });
        }
        clear
    });
    if let Some(temp) = staged.filter(|_| !writes.is_empty()) {
        let mut list: Vec<u8> = Vec::new();
        for path in &writes {
            list.extend_from_slice(path.as_bytes());
            list.push(0);
        }
        let checkout = run_indexed(
            &repo,
            &temp,
            os_args(["checkout-index", "-f", "-z", "--stdin"]),
            Some(list),
        )?;
        ensure_success(&checkout, "git checkout-index failed")?;
        report.written = writes.len() as u32;
        touched.extend(writes.iter().map(|p| (*p).clone()));
    }

    touched.sort();
    touched.dedup();
    if !touched.is_empty() {
        report.index_synced = sync_index_to_head(&repo, &admin, &touched);
    }
    let left = if report.skipped.is_empty() {
        target_tree
    } else {
        tree_with(&repo, &target_tree, &snapshot.tree, &report.skipped).unwrap_or(target_tree)
    };
    write_last_restore(&admin, task_id, reference, &left);
    report.restored = true;
    Ok(report)
}

#[cfg(test)]
#[path = "tests/checkpoint.rs"]
mod tests;
