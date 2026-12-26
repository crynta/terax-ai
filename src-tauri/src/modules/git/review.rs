//! Review-view backend: diff scopes, per-file summaries and structured hunks,
//! and per-hunk stage / unstage / revert. The parsing and patch building live
//! in `diff.rs` and `patch.rs`; this file only decides which git commands to run
//! and enforces the caps and the refusals.

use std::collections::{BTreeSet, VecDeque};
use std::ffi::OsString;
use std::path::{Path, PathBuf};
use std::sync::Mutex;
use std::time::{Duration, Instant, SystemTime};

use serde::{Deserialize, Serialize};

use crate::modules::git::checkpoint;
use crate::modules::git::diff::{
    self, count_lines, looks_binary, parse_unified, DiffFileSummary, DiffHunk, DiffTotals,
    FileStatus, ParsedFileDiff,
};
use crate::modules::git::errors::{GitError, Result};
use crate::modules::git::patch::{build_patch, Anchor, HunkPick, PatchError};
use crate::modules::git::plumbing::{
    empty_tree, git_dir, head_commit_opt, lock_for_repo, open_worktree, os_args, relative_spec,
    resolve_commit, resolve_commit_opt, run, run_ok, stdout_text, verify_tree,
};
use crate::modules::git::process::{decode_text, ensure_success, run_git_with, RunOptions};
use crate::modules::git::types::{GitOutput, TextSource, DEFAULT_TIMEOUT_SECS, MAX_OUTPUT_BYTES};
use crate::modules::git::utils::ResolvedGitDirectory;
use crate::modules::workspace::{resolve_path, WorkspaceEnv, WorkspaceRegistry};

const SUMMARY_CAP_BYTES: usize = 4 * 1024 * 1024;
const PATCH_CAP_BYTES: usize = MAX_OUTPUT_BYTES;
const CONTENT_CAP_BYTES: u64 = 1024 * 1024;
const UNTRACKED_LIST_CAP_BYTES: usize = 1024 * 1024;
const MAX_UNTRACKED_FILES: usize = 2000;
pub(super) const UNTRACKED_COUNT_FILES: usize = 300;
const UNTRACKED_COUNT_FILE_MAX: u64 = 1024 * 1024;
const UNTRACKED_COUNT_TOTAL_BYTES: u64 = 16 * 1024 * 1024;
/// Lines of one file's diff sent over IPC (each costs about 100 bytes of JSON),
/// for synthesized and git-produced diffs alike.
pub(crate) const MAX_DIFF_LINES: usize = 20_000;
const MAX_SYNTH_LINES: usize = MAX_DIFF_LINES;

pub use terax_state::review::{
    ApplyMode, ApplySelection, CheckpointEndpoint, DiffSide, GitDiffScope, HunkSelection,
};
#[derive(Debug, Clone)]
pub struct ResolvedScope {
    pub diff_args: Vec<OsString>,
    pub(super) tree_attributes: bool,
    pub(super) checkpoint_info: Option<std::path::PathBuf>,
    pub from: DiffSide,
    pub to: DiffSide,
    pub untracked: bool,
    pub merge_base: Option<String>,
    /// What one of two compared snapshots does not hold.
    pub(super) left_out: Vec<String>,
}

pub fn resolve_scope(repo: &ResolvedGitDirectory, scope: &GitDiffScope) -> Result<ResolvedScope> {
    let rev = |id: String| DiffSide::Rev { id };
    match scope {
        GitDiffScope::Uncommitted => {
            let base = head_or_empty(repo)?;
            Ok(ResolvedScope {
                diff_args: os_args([base.as_str()]),
                tree_attributes: false,
                checkpoint_info: None,
                from: rev(base),
                to: DiffSide::Worktree { tree: None },
                untracked: true,
                merge_base: None,
                left_out: Vec::new(),
            })
        }
        GitDiffScope::Staged => {
            let base = head_or_empty(repo)?;
            Ok(ResolvedScope {
                diff_args: os_args(["--cached", base.as_str()]),
                tree_attributes: false,
                checkpoint_info: None,
                from: rev(base),
                to: DiffSide::Index,
                untracked: false,
                merge_base: None,
                left_out: Vec::new(),
            })
        }
        GitDiffScope::Unstaged => Ok(ResolvedScope {
            diff_args: Vec::new(),
            tree_attributes: false,
            checkpoint_info: None,
            from: DiffSide::Index,
            to: DiffSide::Worktree { tree: None },
            untracked: true,
            merge_base: None,
            left_out: Vec::new(),
        }),
        GitDiffScope::Range { base, head } => {
            let base_id = resolve_commit(repo, base)?;
            let head_id = resolve_commit(repo, head)?;
            let mb = merge_base_of(repo, &base_id, &head_id)?.ok_or_else(|| {
                GitError::command(
                    "git merge-base",
                    format!("{base} and {head} share no history"),
                )
            })?;
            Ok(ResolvedScope {
                diff_args: os_args([mb.as_str(), head_id.as_str()]),
                tree_attributes: super::process::git_capabilities(&repo.workspace)?.tree_attributes,
                checkpoint_info: None,
                from: rev(mb.clone()),
                to: rev(head_id),
                untracked: false,
                merge_base: Some(mb),
                left_out: Vec::new(),
            })
        }
        GitDiffScope::Commit { sha } => {
            let id = resolve_commit(repo, sha)?;
            let parent = resolve_commit_opt(repo, &format!("{id}^1"))?;
            let base = match parent {
                Some(parent) => parent,
                None => {
                    let object = run(repo, os_args(["cat-file", "commit", &id]))?;
                    let mut lines = object.stdout.split(|b| *b == b'\n');
                    if object.exit_code != Some(0)
                        || object.timed_out
                        || !lines.next().is_some_and(|line| line.starts_with(b"tree "))
                        || !lines
                            .next()
                            .is_some_and(|line| line.starts_with(b"author "))
                    {
                        return Err(GitError::Unsupported(
                            "The parent commit is unavailable. Check the repository history.",
                        ));
                    }
                    empty_tree(repo)?
                }
            };
            Ok(ResolvedScope {
                diff_args: os_args([base.as_str(), id.as_str()]),
                tree_attributes: super::process::git_capabilities(&repo.workspace)?.tree_attributes,
                checkpoint_info: None,
                from: rev(base),
                to: rev(id),
                untracked: false,
                merge_base: None,
                left_out: Vec::new(),
            })
        }
        GitDiffScope::Checkpoint { from, to } => {
            if matches!(from, CheckpointEndpoint::Worktree { tree: None })
                && matches!(to, CheckpointEndpoint::Worktree { tree: None })
            {
                return Err(GitError::command(
                    "git diff",
                    "both ends of the checkpoint range are the working tree",
                ));
            }
            let tree_attributes =
                super::process::git_capabilities(&repo.workspace)?.tree_attributes;
            if !tree_attributes {
                return Err(GitError::Unsupported(
                    "Stable checkpoint comparisons require Git 2.41 or newer.",
                ));
            }
            if repo.workspace.is_wsl() {
                return Err(GitError::Unsupported(
                    "Checkpoint attributes cannot be isolated in WSL.",
                ));
            }
            let info = super::plumbing::common_dir(repo)?.join("info");
            let (from_arg, from_side, mut left_out) = resolve_endpoint(repo, from)?;
            let (to_arg, to_side, more) = resolve_endpoint(repo, to)?;
            left_out.extend(more);
            left_out.sort_unstable();
            left_out.dedup();
            Ok(ResolvedScope {
                diff_args: os_args([from_arg.as_str(), to_arg.as_str()]),
                tree_attributes,
                checkpoint_info: Some(info),
                from: from_side,
                to: to_side,
                untracked: false,
                merge_base: None,
                left_out,
            })
        }
    }
}

const TREES_REMEMBERED: usize = 32;

/// What the newest snapshots of a worktree left out, by tree. A tree cannot say
/// it, and a comparison that is pinned to one must not call those files deleted.
static LEFT_OUT: Mutex<VecDeque<(String, Vec<String>)>> = Mutex::new(VecDeque::new());

fn remember_left_out(snapshot: &checkpoint::Snapshot) {
    let mut trees = LEFT_OUT.lock().unwrap_or_else(|e| e.into_inner());
    trees.retain(|(tree, _)| *tree != snapshot.tree);
    if !snapshot.unstable_paths.is_empty() {
        trees.truncate(TREES_REMEMBERED - 1);
        trees.push_front((snapshot.tree.clone(), snapshot.unstable_paths.clone()));
    }
}

fn left_out_of_tree(tree: &str) -> Vec<String> {
    let trees = LEFT_OUT.lock().unwrap_or_else(|e| e.into_inner());
    trees
        .iter()
        .find(|(known, _)| known == tree)
        .map(|(_, paths)| paths.clone())
        .unwrap_or_default()
}

/// What to compare, how to name it, and the paths it does not hold.
fn resolve_endpoint(
    repo: &ResolvedGitDirectory,
    endpoint: &CheckpointEndpoint,
) -> Result<(String, DiffSide, Vec<String>)> {
    match endpoint {
        CheckpointEndpoint::Ref { name } => {
            let id = resolve_commit(repo, name)?;
            let left_out = checkpoint::left_out_of(repo, &id)?;
            Ok((id.clone(), DiffSide::Rev { id }, left_out))
        }
        CheckpointEndpoint::Worktree { tree } => {
            let (tree, left_out) = match tree {
                Some(pinned) => {
                    verify_tree(repo, pinned)?;
                    (pinned.clone(), left_out_of_tree(pinned))
                }
                None => {
                    let snapshot = checkpoint::review_snapshot(repo)?;
                    if !snapshot.warnings.is_empty() && snapshot.unstable_paths.is_empty() {
                        return Err(GitError::command(
                            "Git could not capture a complete working tree snapshot",
                            snapshot.warnings.join(", "),
                        ));
                    }
                    remember_left_out(&snapshot);
                    (snapshot.tree, snapshot.unstable_paths)
                }
            };
            let side = DiffSide::Worktree {
                tree: Some(tree.clone()),
            };
            Ok((tree, side, left_out))
        }
    }
}

pub(super) fn head_or_empty(repo: &ResolvedGitDirectory) -> Result<String> {
    match head_commit_opt(repo)? {
        Some(head) => Ok(head),
        None => empty_tree(repo),
    }
}

pub(super) fn merge_base_of(
    repo: &ResolvedGitDirectory,
    a: &str,
    b: &str,
) -> Result<Option<String>> {
    let output = run(repo, os_args(["merge-base", a, b]))?;
    if output.timed_out {
        return Err(GitError::TimedOut("git merge-base"));
    }
    match output.exit_code {
        Some(0) => {
            let id = stdout_text(&output);
            Ok((!id.is_empty()).then_some(id))
        }
        Some(1) => Ok(None),
        _ => {
            ensure_success(&output, "git merge-base failed")?;
            Ok(None)
        }
    }
}

pub fn merge_base(
    registry: &WorkspaceRegistry,
    repo_root: &str,
    a: &str,
    b: &str,
    workspace: &WorkspaceEnv,
) -> Result<Option<String>> {
    let repo = open_worktree(registry, repo_root, workspace)?;
    let a = resolve_commit(&repo, a)?;
    let b = resolve_commit(&repo, b)?;
    merge_base_of(&repo, &a, &b)
}

const UNSTABLE_ATTRIBUTES: &str = "Repository attributes prevent a stable checkpoint comparison.";

// Git reads info/attributes even with --attr-source. Never open a link or
// special file. Check both timestamps to catch transient edits and renames.
fn attribute_stamp(info: &Path) -> Result<[Option<std::time::SystemTime>; 2]> {
    let mut stamps = [None; 2];
    for (i, path) in [info.to_owned(), info.join("attributes")]
        .iter()
        .enumerate()
    {
        let meta = match std::fs::symlink_metadata(path) {
            Ok(meta) => meta,
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => break,
            Err(_) => return Err(GitError::Unsupported(UNSTABLE_ATTRIBUTES)),
        };
        if (i == 0 && !meta.is_dir()) || (i == 1 && (!meta.is_file() || meta.len() != 0)) {
            return Err(GitError::Unsupported(UNSTABLE_ATTRIBUTES));
        }
        stamps[i] = Some(meta.modified()?);
    }
    Ok(stamps)
}

pub(super) struct ReviewCommand<'a> {
    pub(super) args: Vec<OsString>,
    checkpoint_info: Option<&'a Path>,
}

impl From<Vec<OsString>> for ReviewCommand<'_> {
    fn from(args: Vec<OsString>) -> Self {
        Self {
            args,
            checkpoint_info: None,
        }
    }
}

fn run_git_capped<'a>(
    workspace: &WorkspaceEnv,
    cwd: Option<&str>,
    command: impl Into<ReviewCommand<'a>>,
    timeout_secs: u64,
    stdout_cap: usize,
) -> Result<GitOutput> {
    let ReviewCommand {
        mut args,
        checkpoint_info,
    } = command.into();
    let Some(info) = checkpoint_info else {
        return super::process::run_git_capped(workspace, cwd, args, timeout_secs, stdout_cap);
    };
    let before = attribute_stamp(info)?;
    args.splice(0..0, os_args(["-c", "core.attributesFile="]));
    let output = super::process::run_git_full(
        workspace,
        cwd,
        args,
        timeout_secs,
        stdout_cap,
        super::process::RunMode::Capped,
        RunOptions {
            env: vec![("GIT_ATTR_NOSYSTEM".into(), "1".into())],
            ..Default::default()
        },
    )?;
    if attribute_stamp(info)? != before {
        return Err(GitError::Unsupported(UNSTABLE_ATTRIBUTES));
    }
    Ok(output)
}

pub(super) fn diff_command<'a>(
    flags: &[&str],
    scope: &'a ResolvedScope,
    pathspecs: &[String],
) -> ReviewCommand<'a> {
    let mut args = os_args([
        "--literal-pathspecs",
        "-c",
        "core.quotepath=false",
        // The header parser reads `a/` and `b/`; a user's `diff.mnemonicPrefix`
        // (`i/`, `w/`, `c/`) or `diff.noprefix` must not change what git prints.
        "-c",
        "diff.mnemonicPrefix=false",
        "-c",
        "diff.noprefix=false",
        "-c",
        "diff.autoRefreshIndex=false",
        "diff",
        "--src-prefix=a/",
        "--dst-prefix=b/",
        "--no-color",
        "--no-ext-diff",
        "--no-textconv",
        "--ignore-submodules=dirty",
        "--submodule=short",
        "-M",
    ]);
    if scope.tree_attributes {
        if let DiffSide::Rev { id } | DiffSide::Worktree { tree: Some(id) } = &scope.to {
            args.insert(0, format!("--attr-source={id}").into());
        }
    }
    args.extend(os_args(flags));
    args.extend(scope.diff_args.iter().cloned());
    args.push("--".into());
    args.extend(os_args(pathspecs));
    ReviewCommand {
        args,
        checkpoint_info: scope.checkpoint_info.as_deref(),
    }
}

#[derive(Debug, Serialize, specta::Type)]
#[serde(rename_all = "camelCase")]
pub struct GitDiffSummary {
    pub files: Vec<DiffFileSummary>,
    pub totals: DiffTotals,
    /// The tracked listing hit its output cap; files past it are missing.
    pub truncated: bool,
    /// More untracked files exist than are listed.
    pub untracked_truncated: bool,
    pub from: DiffSide,
    pub to: DiffSide,
    pub merge_base: Option<String>,
    /// Paths a compared snapshot could not record, such as a nested repository
    /// without a commit. Nothing in them is listed, changed or not.
    pub left_out: Vec<String>,
}

#[derive(PartialEq, Eq)]
struct FileStamp {
    len: u64,
    modified: SystemTime,
    #[cfg(unix)]
    inode: u64,
}

fn file_stamp(path: &Path) -> Result<Option<FileStamp>> {
    let meta = match std::fs::symlink_metadata(path) {
        Ok(meta) => meta,
        Err(e)
            if matches!(
                e.kind(),
                std::io::ErrorKind::NotFound | std::io::ErrorKind::NotADirectory
            ) =>
        {
            return Ok(None)
        }
        Err(e) => return Err(e.into()),
    };
    Ok(Some(stamp(&meta)?))
}

fn stamp(meta: &std::fs::Metadata) -> std::io::Result<FileStamp> {
    Ok(FileStamp {
        len: meta.len(),
        modified: meta.modified()?,
        #[cfg(unix)]
        inode: std::os::unix::fs::MetadataExt::ino(meta),
    })
}

fn index_path(repo: &ResolvedGitDirectory) -> Result<PathBuf> {
    let dot_git = repo.local_path.join(".git");
    let dir = if dot_git.is_dir() {
        dot_git
    } else if repo.workspace.is_wsl() {
        // A linked worktree's git directory is printed in the distro's namespace.
        let output = run_ok(
            repo,
            os_args(["rev-parse", "--absolute-git-dir"]),
            "git rev-parse failed",
        )?;
        resolve_path(&stdout_text(&output), &repo.workspace)
    } else {
        git_dir(repo)?
    };
    Ok(dir.join("index"))
}

// Staging between diff and ls-files can otherwise hide a path from both.
struct ReviewRead<'a> {
    repo: &'a ResolvedGitDirectory,
    head: Option<String>,
    files: Vec<(PathBuf, Option<FileStamp>)>,
}

impl<'a> ReviewRead<'a> {
    fn start<'p>(
        repo: &'a ResolvedGitDirectory,
        scope: &ResolvedScope,
        paths: impl IntoIterator<Item = &'p str>,
    ) -> Result<Self> {
        let mut files = Vec::new();
        let mut watch = |file: PathBuf| -> Result<()> {
            let before = file_stamp(&file)?;
            files.push((file, before));
            Ok(())
        };
        let mut head = None;
        if scope.untracked || scope.to == DiffSide::Index {
            let index = index_path(repo)?;
            let dot_git = repo.local_path.join(".git");
            if index.parent() != Some(dot_git.as_path()) {
                watch(dot_git)?;
            }
            watch(index.with_file_name("HEAD"))?;
            watch(index)?;
            head = Some(match &scope.from {
                DiffSide::Rev { id } => id.clone(),
                _ => head_or_empty(repo)?,
            });
        }
        if scope.untracked {
            for path in paths {
                watch(repo.local_path.join(path))?;
            }
        }
        Ok(Self { repo, head, files })
    }

    fn finish<T>(self, result: T) -> Result<T> {
        if let Some(head) = self.head {
            if head_or_empty(self.repo)? != head {
                return Err(incomplete_diff());
            }
        }
        for (path, before) in self.files {
            if file_stamp(&path)? != before {
                return Err(incomplete_diff());
            }
        }
        Ok(result)
    }
}

fn separate_scopes() -> GitError {
    GitError::Unsupported("A staged deletion has an untracked replacement. Review staged and unstaged changes separately.")
}

pub fn diff_summary(
    registry: &WorkspaceRegistry,
    repo_root: &str,
    scope: &GitDiffScope,
    workspace: &WorkspaceEnv,
) -> Result<GitDiffSummary> {
    let repo = open_worktree(registry, repo_root, workspace)?;
    let resolved = resolve_scope(&repo, scope)?;
    let mut read = ReviewRead::start(&repo, &resolved, None)?;
    let (mut files, truncated) = tracked_summary(&repo, &resolved, &[])?;

    let mut untracked_truncated = false;
    if resolved.untracked {
        let (paths, cut) = list_untracked(&repo)?;
        untracked_truncated = cut;
        files.extend(summarize_untracked(&mut read, &paths));
    }
    files.retain(|file| !checkpoint::is_under(&resolved.left_out, &file.path));
    files.sort_by(|a, b| a.path.cmp(&b.path));
    if matches!(scope, GitDiffScope::Uncommitted)
        && files.windows(2).any(|pair| {
            pair[0].status == FileStatus::Deleted
                && pair[1].status == FileStatus::Untracked
                && pair[0].path == pair[1].path
        })
    {
        return Err(separate_scopes());
    }
    let totals = diff::totals(&files);
    read.finish(GitDiffSummary {
        files,
        totals,
        truncated,
        untracked_truncated,
        from: resolved.from,
        to: resolved.to,
        merge_base: resolved.merge_base,
        left_out: resolved.left_out,
    })
}

fn tracked_output(
    repo: &ResolvedGitDirectory,
    scope: &ResolvedScope,
    pathspecs: &[String],
    flags: &[&str],
    timeout_secs: u64,
    output_limit: usize,
) -> Result<GitOutput> {
    let output = run_git_capped(
        &repo.workspace,
        Some(&repo.git_path),
        diff_command(flags, scope, pathspecs),
        timeout_secs,
        output_limit,
    )?;
    if !output.truncated {
        ensure_success(&output, "git diff failed")?;
    } else if output.timed_out {
        return Err(GitError::TimedOut("git diff"));
    }
    Ok(output)
}

fn tracked_summary(
    repo: &ResolvedGitDirectory,
    scope: &ResolvedScope,
    pathspecs: &[String],
) -> Result<(Vec<DiffFileSummary>, bool)> {
    let output = tracked_output(
        repo,
        scope,
        pathspecs,
        &["--raw", "--numstat", "-z"],
        DEFAULT_TIMEOUT_SECS,
        SUMMARY_CAP_BYTES,
    )?;
    let (mut files, incomplete) =
        diff::review_listing(&output.stdout, scope.untracked && !output.truncated);
    if scope.untracked && !output.truncated && !incomplete {
        verify_binary_changes(repo, scope, &mut files)?;
    }
    Ok((files, output.truncated || incomplete))
}

// Binary numstats use two dashes for both touched and changed files. Only
// changed files get a patch header.
fn verify_binary_changes(
    repo: &ResolvedGitDirectory,
    scope: &ResolvedScope,
    files: &mut Vec<DiffFileSummary>,
) -> Result<()> {
    let paths: Vec<_> = files
        .iter()
        .filter(|f| f.binary && f.status == FileStatus::Modified && !f.submodule)
        .map(|f| f.path.clone())
        .collect();
    if paths.is_empty() {
        return Ok(());
    }
    let deadline = Instant::now() + Duration::from_secs(DEFAULT_TIMEOUT_SECS);
    let mut remaining = SUMMARY_CAP_BYTES;
    let mut rest = paths.as_slice();
    let mut touched = BTreeSet::new();
    while !rest.is_empty() {
        // Leave room for the executable, options and WSL on Windows.
        let mut bytes = 0;
        let count = rest
            .iter()
            .take_while(|path| {
                bytes += path.len() + 3 + path.matches(['"', '\\']).count();
                bytes <= 24 * 1024
            })
            .count();
        if count == 0 || remaining == 0 {
            return Err(incomplete_diff());
        }
        let (batch, next) = rest.split_at(count);
        let seconds = deadline.saturating_duration_since(Instant::now()).as_secs();
        if seconds == 0 {
            return Err(GitError::TimedOut("git diff"));
        }
        let output = tracked_output(
            repo,
            scope,
            batch,
            &["--patch", "--no-prefix", "--no-renames"],
            seconds,
            remaining,
        )?;
        if output.truncated {
            return Err(incomplete_diff());
        }
        remaining -= output.stdout.len();
        touched.extend(touched_binaries(batch, &output.stdout)?);
        rest = next;
    }
    files.retain(|file| !file.binary || !touched.contains(file.path.as_str()));
    Ok(())
}

fn touched_binaries<'a>(paths: &'a [String], output: &[u8]) -> Result<BTreeSet<&'a str>> {
    let mut touched: BTreeSet<_> = paths.iter().map(String::as_str).collect();
    for patch in parse_unified(output) {
        let mut lines = patch.header.split(|b| *b == b'\n');
        let pair = lines
            .next()
            .and_then(|line| line.strip_prefix(b"diff --git "))
            .ok_or_else(incomplete_diff)?;
        let mode_change = lines
            .next()
            .is_some_and(|line| line.starts_with(b"old mode "))
            && lines
                .next()
                .is_some_and(|line| line.starts_with(b"new mode "));
        if patch.incomplete || !patch.hunks.is_empty() || !(patch.binary || mode_change) {
            return Err(incomplete_diff());
        }
        let (name, rest) = pair.split_at(pair.len() / 2);
        if rest.strip_prefix(b" ") != Some(name) {
            return Err(incomplete_diff());
        }
        let path = String::from_utf8(diff::unquote_c_style(name)).map_err(|_| incomplete_diff())?;
        if !touched.remove(path.as_str()) {
            return Err(incomplete_diff());
        }
    }
    Ok(touched)
}

/// Untracked, non-ignored files from the top-level, and whether the list was cut.
fn list_untracked(repo: &ResolvedGitDirectory) -> Result<(Vec<String>, bool)> {
    let output = run_git_capped(
        &repo.workspace,
        Some(&repo.git_path),
        os_args(["ls-files", "--others", "--exclude-standard", "-z"]),
        DEFAULT_TIMEOUT_SECS,
        UNTRACKED_LIST_CAP_BYTES,
    )?;
    if output.timed_out || !output.truncated {
        ensure_success(&output, "git ls-files failed")?;
    }
    let mut paths: Vec<String> = output
        .stdout
        .split_inclusive(|b| *b == 0)
        .filter_map(|path| path.strip_suffix(&[0]))
        .filter(|p| !p.is_empty())
        .map(|p| String::from_utf8_lossy(p).into_owned())
        .collect();
    let mut truncated =
        output.truncated || (!output.stdout.is_empty() && !output.stdout.ends_with(&[0]));
    if paths.len() > MAX_UNTRACKED_FILES {
        paths.truncate(MAX_UNTRACKED_FILES);
        truncated = true;
    }
    Ok((paths, truncated))
}

enum UntrackedRead {
    Missing,
    Directory,
    Symlink(String),
    Large,
    Binary,
    Text(Vec<u8>),
}

fn read_review_file(local_root: &Path, rel: &str, max: u64) -> UntrackedRead {
    let mut remaining = max + 1;
    let path = local_root.join(rel.trim_end_matches('/'));
    match std::fs::symlink_metadata(&path) {
        Ok(meta) => read_with_budget(&path, &meta, max, &mut remaining),
        Err(_) => UntrackedRead::Missing,
    }
}

fn read_with_budget(
    path: &Path,
    meta: &std::fs::Metadata,
    max: u64,
    remaining: &mut u64,
) -> UntrackedRead {
    use std::io::Read;

    if meta.file_type().is_symlink() {
        if meta.len() > *remaining {
            return UntrackedRead::Large;
        }
        return match std::fs::read_link(path) {
            Ok(target) => {
                *remaining = remaining.saturating_sub(target.as_os_str().len() as u64);
                UntrackedRead::Symlink(target.to_string_lossy().into_owned())
            }
            Err(_) => UntrackedRead::Missing,
        };
    }
    if meta.is_dir() {
        return UntrackedRead::Directory;
    }
    if !meta.is_file() {
        return UntrackedRead::Missing;
    }
    let max = max.min(*remaining);
    if meta.len() > max {
        let mut head = vec![0; diff::BINARY_SNIFF_BYTES.min(max as usize)];
        *remaining -= head.len() as u64;
        return match std::fs::File::open(path).and_then(|mut file| file.read(&mut head)) {
            Ok(n) if looks_binary(&head[..n]) => UntrackedRead::Binary,
            _ => UntrackedRead::Large,
        };
    }
    let limit = (max + 1).min(*remaining);
    let mut bytes = Vec::new();
    let result =
        std::fs::File::open(path).and_then(|file| file.take(limit).read_to_end(&mut bytes));
    *remaining -= bytes.len() as u64;
    // At the budget boundary a growing file can fill the buffer without EOF.
    if *remaining == 0
        && limit == meta.len()
        && !std::fs::symlink_metadata(path).is_ok_and(|after| after.len() == meta.len())
    {
        return UntrackedRead::Missing;
    }
    match result {
        Ok(len) if len as u64 > max => UntrackedRead::Large,
        Ok(len) if len as u64 != meta.len() => UntrackedRead::Missing,
        Ok(_) if looks_binary(&bytes) => UntrackedRead::Binary,
        Ok(_) => UntrackedRead::Text(bytes),
        Err(_) => UntrackedRead::Missing,
    }
}

fn untracked_entry(path: &str) -> DiffFileSummary {
    DiffFileSummary {
        path: path.to_string(),
        old_path: None,
        status: FileStatus::Untracked,
        added: 0,
        removed: 0,
        binary: false,
        submodule: false,
        symlink: false,
        approximate: false,
    }
}

pub(super) fn overview_untracked(
    repo: &ResolvedGitDirectory,
    paths: &[String],
) -> Result<Vec<DiffFileSummary>> {
    let mut read = ReviewRead {
        repo,
        head: None,
        files: Vec::new(),
    };
    let entries = summarize_untracked(&mut read, paths);
    read.finish(entries)
}

fn summarize_untracked(read: &mut ReviewRead<'_>, paths: &[String]) -> Vec<DiffFileSummary> {
    let mut budget = UNTRACKED_COUNT_TOTAL_BYTES;
    paths
        .iter()
        .enumerate()
        .map(|(index, path)| {
            let mut entry = untracked_entry(path);
            if index >= UNTRACKED_COUNT_FILES || budget == 0 {
                entry.approximate = true;
                return entry;
            }
            let file = read.repo.local_path.join(path.trim_end_matches('/'));
            if !crate::modules::fs::can_read_contents(&file) {
                entry.approximate = true;
                return entry;
            }
            let Ok(meta) = std::fs::symlink_metadata(&file) else {
                entry.approximate = true;
                return entry;
            };
            let Ok(before) = stamp(&meta) else {
                entry.approximate = true;
                return entry;
            };
            let content = read_with_budget(&file, &meta, UNTRACKED_COUNT_FILE_MAX, &mut budget);
            read.files.push((file, Some(before)));
            match content {
                UntrackedRead::Text(bytes) => entry.added = count_lines(&bytes),
                UntrackedRead::Binary => entry.binary = true,
                UntrackedRead::Symlink(target) => {
                    entry.symlink = true;
                    entry.added = count_lines(target.as_bytes());
                }
                UntrackedRead::Directory | UntrackedRead::Large | UntrackedRead::Missing => {
                    entry.approximate = true
                }
            }
            entry
        })
        .collect()
}

#[derive(Debug, Clone, Copy, Serialize, PartialEq, Eq, specta::Type)]
#[serde(rename_all = "camelCase")]
pub enum ContentsOmitted {
    TooLarge,
    Binary,
    Submodule,
    Disabled,
}

#[derive(Debug, Serialize, specta::Type)]
#[serde(rename_all = "camelCase")]
pub struct FileContents {
    pub original: String,
    pub modified: String,
}

#[derive(Debug, Serialize, specta::Type)]
#[serde(rename_all = "camelCase")]
pub struct GitFileDiff {
    pub path: String,
    pub old_path: Option<String>,
    pub status: FileStatus,
    /// The file has no changes in this scope (a stale view asked for it).
    pub unchanged: bool,
    pub binary: bool,
    pub submodule: bool,
    pub symlink: bool,
    pub added: u32,
    pub removed: u32,
    pub hunks: Vec<DiffHunk>,
    pub fingerprint: String,
    /// The patch exceeded its cap: `hunks` holds only the complete leading
    /// hunks, `added` / `removed` still carry git's exact totals.
    pub truncated: bool,
    pub contents: Option<FileContents>,
    pub contents_omitted: Option<ContentsOmitted>,
    pub from: DiffSide,
    pub to: DiffSide,
}

impl GitFileDiff {
    pub fn allows_hunk_selection(&self) -> bool {
        self.status
            .allows_hunks(self.binary, self.submodule, self.symlink)
            && !self.truncated
            && !self.hunks.is_empty()
    }
}

enum SideContent {
    Binary,
    TooLarge,
    Text(String),
}

fn incomplete_diff() -> GitError {
    GitError::Unsupported("Git could not read the complete change. Refresh the diff.")
}

fn read_rev_side(repo: &ResolvedGitDirectory, spec: &str) -> Result<SideContent> {
    let size = run(repo, os_args(["cat-file", "-s", spec]))?;
    if size.timed_out {
        return Err(GitError::TimedOut("git cat-file"));
    }
    if size.exit_code != Some(0) || size.truncated {
        return Err(incomplete_diff());
    }
    let bytes: u64 = stdout_text(&size).parse().map_err(|_| incomplete_diff())?;
    if bytes > CONTENT_CAP_BYTES {
        return Ok(SideContent::TooLarge);
    }
    let blob = run_git_capped(
        &repo.workspace,
        Some(&repo.git_path),
        os_args(["cat-file", "blob", spec]),
        DEFAULT_TIMEOUT_SECS,
        CONTENT_CAP_BYTES as usize,
    )?;
    if blob.timed_out {
        return Err(GitError::TimedOut("git cat-file"));
    }
    if blob.exit_code != Some(0) || blob.truncated || blob.stdout.len() as u64 != bytes {
        return Err(incomplete_diff());
    }
    Ok(match decode_text(blob.stdout) {
        TextSource::Text(text) => SideContent::Text(text),
        TextSource::Binary => SideContent::Binary,
        TextSource::Missing => return Err(incomplete_diff()),
    })
}

fn read_side(repo: &ResolvedGitDirectory, side: &DiffSide, path: &str) -> Result<SideContent> {
    match side {
        DiffSide::Rev { id } => read_rev_side(repo, &format!("{id}:{path}")),
        DiffSide::Index => read_rev_side(repo, &format!(":{path}")),
        DiffSide::Worktree { tree: Some(id) } => read_rev_side(repo, &format!("{id}:{path}")),
        DiffSide::Worktree { tree: None } => Ok(
            match read_review_file(&repo.local_path, path, CONTENT_CAP_BYTES) {
                UntrackedRead::Text(bytes) => match decode_text(bytes) {
                    TextSource::Text(text) => SideContent::Text(text),
                    TextSource::Binary => SideContent::Binary,
                    TextSource::Missing => return Err(incomplete_diff()),
                },
                UntrackedRead::Symlink(target) => SideContent::Text(target),
                UntrackedRead::Large => SideContent::TooLarge,
                UntrackedRead::Binary => SideContent::Binary,
                UntrackedRead::Missing | UntrackedRead::Directory => return Err(incomplete_diff()),
            },
        ),
    }
}

fn load_contents(
    repo: &ResolvedGitDirectory,
    scope: &ResolvedScope,
    file: &DiffFileSummary,
    untracked_text: Option<Vec<u8>>,
    patch: &ParsedFileDiff,
) -> Result<(Option<FileContents>, Option<ContentsOmitted>)> {
    let original = match file.status {
        FileStatus::Added | FileStatus::Untracked => SideContent::Text(String::new()),
        _ => read_side(
            repo,
            &scope.from,
            file.old_path.as_deref().unwrap_or(&file.path),
        )?,
    };
    let modified = match file.status {
        FileStatus::Deleted => SideContent::Text(String::new()),
        FileStatus::Untracked => match untracked_text {
            Some(bytes) => SideContent::Text(String::from_utf8_lossy(&bytes).into_owned()),
            None => SideContent::TooLarge,
        },
        _ => read_side(repo, &scope.to, &file.path)?,
    };
    let omitted = |reason| Ok((None, Some(reason)));
    let text = |side: SideContent| match side {
        SideContent::Text(text) => Ok(text),
        SideContent::Binary => Err(ContentsOmitted::Binary),
        SideContent::TooLarge => Err(ContentsOmitted::TooLarge),
    };
    match (text(original), text(modified)) {
        (Ok(original), Ok(modified)) => {
            if file.status != FileStatus::Untracked
                && matches!(
                    scope.to,
                    DiffSide::Index | DiffSide::Worktree { tree: None }
                )
                && !patch.matches_contents(&original, &modified)
            {
                // Git attributes can change the bytes in the patch. Never pair
                // them with different text or run a converter to make them fit.
                if matches!(scope.to, DiffSide::Worktree { tree: None }) {
                    return omitted(ContentsOmitted::Disabled);
                }
                return Err(incomplete_diff());
            }
            Ok((Some(FileContents { original, modified }), None))
        }
        (Err(reason), _) | (_, Err(reason)) => omitted(reason),
    }
}

struct FileFacts {
    summary: DiffFileSummary,
    untracked: bool,
    untracked_text: Option<Vec<u8>>,
}

impl FileFacts {
    fn tracked(summary: DiffFileSummary) -> Self {
        Self {
            summary,
            untracked: false,
            untracked_text: None,
        }
    }
}

fn file_facts(
    repo: &ResolvedGitDirectory,
    scope: &ResolvedScope,
    path: &str,
    old_path: Option<&str>,
) -> Result<Option<FileFacts>> {
    let mut specs = vec![path.to_string()];
    specs.extend(old_path.map(str::to_string));
    let (files, truncated) = tracked_summary(repo, scope, &specs)?;
    if truncated {
        return Err(incomplete_diff());
    }
    if let Some(summary) = files.into_iter().find(|f| f.path == path) {
        return Ok(Some(FileFacts::tracked(summary)));
    }
    if !scope.untracked {
        return Ok(None);
    }
    untracked_facts(repo, path, false)
}

fn review_facts(
    repo: &ResolvedGitDirectory,
    scope: &ResolvedScope,
    path: &str,
    old_path: Option<&str>,
) -> Result<Option<FileFacts>> {
    let mut specs = vec![path.to_string()];
    specs.extend(old_path.map(str::to_string));
    let (files, truncated) = tracked_summary(repo, scope, &specs)?;
    if truncated {
        return Err(incomplete_diff());
    }
    if let Some(summary) = files.into_iter().find(|f| f.path == path) {
        if summary.approximate {
            return Err(incomplete_diff());
        }
        if scope.untracked
            && matches!(scope.from, DiffSide::Rev { .. })
            && summary.status == FileStatus::Deleted
            && std::fs::symlink_metadata(repo.local_path.join(path)).is_ok_and(|m| !m.is_dir())
        {
            let Some(replacement) = untracked_facts(repo, path, true)? else {
                return Ok(Some(FileFacts::tracked(summary)));
            };
            let (all, cut) = tracked_summary(repo, scope, &[])?;
            if cut {
                return Err(incomplete_diff());
            }
            if all
                .iter()
                .any(|f| f.status == FileStatus::Renamed && f.old_path.as_deref() == Some(path))
            {
                return Ok(Some(replacement));
            }
            return Err(separate_scopes());
        }
        return Ok(Some(FileFacts::tracked(summary)));
    }
    if !scope.untracked {
        return Ok(None);
    }
    untracked_facts(repo, path, true)
}

fn untracked_facts(
    repo: &ResolvedGitDirectory,
    path: &str,
    review: bool,
) -> Result<Option<FileFacts>> {
    let listed = run_ok(
        repo,
        os_args([
            "--literal-pathspecs",
            "ls-files",
            "--others",
            "--exclude-standard",
            "-z",
            "--",
            path,
        ]),
        "git ls-files failed",
    )?;
    if review && (listed.truncated || (!listed.stdout.is_empty() && !listed.stdout.ends_with(&[0])))
    {
        return Err(incomplete_diff());
    }
    // `ls-files` lists every untracked file under a directory pathspec, so a
    // directory would otherwise pass for an untracked file. Only an entry that
    // is exactly this path counts.
    if !listed
        .stdout
        .split(|b| *b == 0)
        .any(|entry| entry == path.as_bytes())
    {
        return Ok(None);
    }
    let mut summary = untracked_entry(path);
    let mut untracked_text = None;
    let content = if review {
        read_review_file(&repo.local_path, path, CONTENT_CAP_BYTES)
    } else {
        read_review_file(&repo.local_path, path, UNTRACKED_COUNT_FILE_MAX)
    };
    match content {
        UntrackedRead::Text(bytes) => {
            summary.added = count_lines(&bytes);
            if review {
                untracked_text = Some(bytes);
            }
        }
        UntrackedRead::Binary => summary.binary = true,
        UntrackedRead::Symlink(target) => {
            summary.symlink = true;
            if review {
                summary.added = count_lines(target.as_bytes());
                untracked_text = Some(target.into_bytes());
            } else {
                summary.added = 1;
            }
        }
        UntrackedRead::Missing | UntrackedRead::Directory if review => {
            return Err(incomplete_diff())
        }
        _ => summary.approximate = true,
    }
    Ok(Some(FileFacts {
        summary,
        untracked: true,
        untracked_text,
    }))
}

fn parse_file_patch(output: &GitOutput, path: &str) -> ParsedFileDiff {
    diff::select_section(parse_unified(&output.stdout), path)
}

/// The hunks of `path` in `scope` (synthesized for an untracked file), whether
/// the patch was cut, and the parsed header.
fn fetch_parsed(
    repo: &ResolvedGitDirectory,
    scope: &ResolvedScope,
    facts: &FileFacts,
) -> Result<(ParsedFileDiff, bool)> {
    if facts.untracked {
        return Ok(
            match read_review_file(&repo.local_path, &facts.summary.path, CONTENT_CAP_BYTES) {
                UntrackedRead::Text(bytes) => {
                    let (parsed, cut) = diff::synthesize_added_file(&bytes, MAX_SYNTH_LINES);
                    (parsed, cut)
                }
                UntrackedRead::Large => (ParsedFileDiff::default(), true),
                _ => (ParsedFileDiff::default(), false),
            },
        );
    }
    let mut specs = vec![facts.summary.path.clone()];
    specs.extend(facts.summary.old_path.iter().cloned());
    let output = run_git_capped(
        &repo.workspace,
        Some(&repo.git_path),
        diff_command(&["-U3", "--patch"], scope, &specs),
        DEFAULT_TIMEOUT_SECS,
        PATCH_CAP_BYTES,
    )?;
    if !output.truncated {
        ensure_success(&output, "git diff failed")?;
    }
    let mut parsed = parse_file_patch(&output, &facts.summary.path);
    let capped = diff::cap_lines(&mut parsed.hunks, MAX_DIFF_LINES);
    let cut = output.truncated || parsed.incomplete || capped;
    if cut {
        parsed.incomplete = true;
    }
    Ok((parsed, cut))
}

fn review_patch(
    repo: &ResolvedGitDirectory,
    scope: &ResolvedScope,
    facts: &FileFacts,
) -> Result<(ParsedFileDiff, bool)> {
    let file = &facts.summary;
    if file.binary || file.submodule {
        return Ok((ParsedFileDiff::default(), false));
    }
    if facts.untracked {
        return Ok(match &facts.untracked_text {
            Some(bytes) => diff::synthesize_added_file(bytes, MAX_SYNTH_LINES),
            None => (ParsedFileDiff::default(), file.approximate),
        });
    }
    let (mut patch, cut) = fetch_parsed(repo, scope, facts)?;
    if !cut
        && matches!(file.status, FileStatus::TypeChanged | FileStatus::Unmerged)
        && !patch.matches_counts(file)
    {
        patch.incomplete = true;
        return Ok((patch, true));
    }
    if !cut
        && matches!(
            file.status,
            FileStatus::Modified
                | FileStatus::Added
                | FileStatus::Deleted
                | FileStatus::Renamed
                | FileStatus::Copied
        )
        && !patch.matches_counts(file)
    {
        return Err(incomplete_diff());
    }
    Ok((patch, cut))
}

pub fn diff_file(
    registry: &WorkspaceRegistry,
    repo_root: &str,
    scope: &GitDiffScope,
    path: &str,
    old_path: Option<&str>,
    include_contents: bool,
    workspace: &WorkspaceEnv,
) -> Result<GitFileDiff> {
    let repo = open_worktree(registry, repo_root, workspace)?;
    let pathspec = |path: &str| match scope {
        GitDiffScope::Checkpoint { .. }
        | GitDiffScope::Range { .. }
        | GitDiffScope::Commit { .. } => super::plumbing::tree_spec(path),
        _ => relative_spec(&repo, path),
    };
    let rel = pathspec(path)?;
    let old_rel = old_path
        .filter(|p| !p.is_empty())
        .map(pathspec)
        .transpose()?;
    let resolved = resolve_scope(&repo, scope)?;
    if checkpoint::is_under(&resolved.left_out, &rel) {
        return Err(incomplete_diff());
    }
    let paths = std::iter::once(rel.as_str()).chain(old_rel.as_deref());
    let read = ReviewRead::start(&repo, &resolved, paths)?;
    let Some(facts) = review_facts(&repo, &resolved, &rel, old_rel.as_deref())? else {
        return read.finish(GitFileDiff {
            path: rel,
            old_path: old_rel,
            status: FileStatus::Modified,
            unchanged: true,
            binary: false,
            submodule: false,
            symlink: false,
            added: 0,
            removed: 0,
            hunks: Vec::new(),
            fingerprint: diff::fingerprint(&[]),
            truncated: false,
            contents: None,
            contents_omitted: None,
            from: resolved.from,
            to: resolved.to,
        });
    };

    let summary = &facts.summary;
    let (parsed, cut) = review_patch(&repo, &resolved, &facts)?;
    let binary = summary.binary || parsed.binary;
    let (contents, contents_omitted) = if !include_contents {
        (None, Some(ContentsOmitted::Disabled))
    } else if binary {
        (None, Some(ContentsOmitted::Binary))
    } else if summary.submodule {
        (None, Some(ContentsOmitted::Submodule))
    } else if summary.status == FileStatus::Unmerged {
        // An unmerged index has no stage-zero blob for a two-sided comparison.
        (None, Some(ContentsOmitted::Disabled))
    } else {
        load_contents(&repo, &resolved, summary, facts.untracked_text, &parsed)?
    };
    let (added, removed) = (summary.added, summary.removed);
    let fingerprint = diff::fingerprint(&parsed.hunks);
    read.finish(GitFileDiff {
        path: summary.path.clone(),
        old_path: summary.old_path.clone(),
        status: summary.status,
        unchanged: false,
        binary,
        submodule: summary.submodule,
        symlink: summary.symlink,
        added,
        removed,
        hunks: parsed.hunks,
        fingerprint,
        truncated: cut,
        contents,
        contents_omitted,
        from: resolved.from,
        to: resolved.to,
    })
}

// ---------------------------------------------------------------- apply

#[derive(Debug, Clone, Deserialize, specta::Type)]
#[serde(rename_all = "camelCase")]
pub struct ApplyHunksRequest {
    pub scope: GitDiffScope,
    pub path: String,
    pub old_path: Option<String>,
    pub mode: ApplyMode,
    pub selection: ApplySelection,
}

#[derive(Debug, Clone, Copy, Serialize, PartialEq, Eq, specta::Type)]
#[serde(rename_all = "camelCase")]
pub enum RefusalCode {
    Unchanged,
    StaleHunks,
    WholeFileOnly,
    UnsupportedScope,
    InvalidSelection,
    PatchRejected,
    NeedsSeparateScopes,
}

#[derive(Debug, Clone, Serialize, specta::Type)]
#[serde(rename_all = "camelCase")]
pub struct Refusal {
    pub code: RefusalCode,
    pub message: String,
    pub hunk_ids: Vec<String>,
}

/// Nothing is changed when `applied` is false.
#[derive(Debug, Serialize, specta::Type)]
#[serde(rename_all = "camelCase")]
pub struct ApplyOutcome {
    pub applied: bool,
    pub refusal: Option<Refusal>,
}

fn applied() -> ApplyOutcome {
    ApplyOutcome {
        applied: true,
        refusal: None,
    }
}

fn refused(code: RefusalCode, message: impl Into<String>, hunk_ids: Vec<String>) -> ApplyOutcome {
    ApplyOutcome {
        applied: false,
        refusal: Some(Refusal {
            code,
            message: message.into(),
            hunk_ids,
        }),
    }
}

fn covers_every_change(hunk: &DiffHunk, lines: Option<&BTreeSet<usize>>) -> bool {
    match lines {
        None => true,
        Some(selected) => hunk.changed_lines().all(|i| selected.contains(&i)),
    }
}

pub fn apply_hunks(
    registry: &WorkspaceRegistry,
    repo_root: &str,
    request: &ApplyHunksRequest,
    workspace: &WorkspaceEnv,
) -> Result<ApplyOutcome> {
    let repo = open_worktree(registry, repo_root, workspace)?;
    if !request.scope.allows(request.mode) {
        return Ok(refused(
            RefusalCode::UnsupportedScope,
            "that action does not apply to this diff scope",
            Vec::new(),
        ));
    }
    let rel = relative_spec(&repo, &request.path)?;
    let old_rel = request
        .old_path
        .as_deref()
        .filter(|p| !p.is_empty())
        .map(|p| relative_spec(&repo, p))
        .transpose()?;

    let lock = lock_for_repo(&repo);
    let _guard = lock.lock().unwrap_or_else(|e| e.into_inner());

    let scope = resolve_scope(&repo, &request.scope)?;
    let Some(facts) = file_facts(&repo, &scope, &rel, old_rel.as_deref())? else {
        return Ok(refused(
            RefusalCode::Unchanged,
            "the file has no changes in this scope",
            Vec::new(),
        ));
    };
    let status = facts.summary.status;
    let whole_only = facts.untracked
        || !status.allows_hunks(
            facts.summary.binary,
            facts.summary.submodule,
            facts.summary.symlink,
        );
    let items = match &request.selection {
        ApplySelection::File => {
            whole_file(&repo, request.mode, &request.scope, &facts)?;
            return Ok(applied());
        }
        ApplySelection::Hunks { items } => items,
    };
    if items.is_empty() {
        return Ok(refused(
            RefusalCode::InvalidSelection,
            "no hunks selected",
            Vec::new(),
        ));
    }

    let (parsed, cut) = if whole_only && (facts.summary.binary || facts.summary.submodule) {
        (ParsedFileDiff::default(), false)
    } else {
        fetch_parsed(&repo, &scope, &facts)?
    };
    if cut {
        return Ok(refused(
            RefusalCode::WholeFileOnly,
            "the diff is too large for hunk selection; act on the whole file",
            Vec::new(),
        ));
    }
    let stale: Vec<String> = items
        .iter()
        .filter(|item| !parsed.hunks.iter().any(|h| h.id == item.id))
        .map(|item| item.id.clone())
        .collect();
    if !stale.is_empty() {
        return Ok(refused(
            RefusalCode::StaleHunks,
            "the file changed since the diff was loaded",
            stale,
        ));
    }

    let mut selections: Vec<(usize, Option<BTreeSet<usize>>)> = Vec::new();
    for item in items {
        let index = parsed
            .hunks
            .iter()
            .position(|h| h.id == item.id)
            .unwrap_or(0);
        if selections.iter().any(|(i, _)| *i == index) {
            return Ok(refused(
                RefusalCode::InvalidSelection,
                "a hunk was selected twice",
                vec![item.id.clone()],
            ));
        }
        selections.push((
            index,
            item.lines
                .as_ref()
                .map(|l| l.iter().map(|i| *i as usize).collect()),
        ));
    }
    selections.sort_by_key(|(i, _)| *i);

    let everything = selections.len() == parsed.hunks.len()
        && selections
            .iter()
            .all(|(i, lines)| covers_every_change(&parsed.hunks[*i], lines.as_ref()));
    if everything {
        whole_file(&repo, request.mode, &request.scope, &facts)?;
        return Ok(applied());
    }
    if whole_only {
        return Ok(refused(
            RefusalCode::WholeFileOnly,
            "this kind of change can only be applied to the whole file",
            Vec::new(),
        ));
    }

    let picks: Vec<HunkPick<'_>> = selections
        .iter()
        .map(|(i, lines)| HunkPick {
            hunk: &parsed.hunks[*i],
            lines: lines.as_ref(),
        })
        .collect();
    let anchor = match request.mode {
        ApplyMode::Stage => Anchor::Old,
        ApplyMode::Unstage | ApplyMode::Revert => Anchor::New,
    };
    let patch = match build_patch(&rel, &picks, anchor) {
        Ok(patch) => patch,
        Err(
            err @ (PatchError::BadLineSelection { .. } | PatchError::Empty | PatchError::Unordered),
        ) => {
            return Ok(refused(
                RefusalCode::InvalidSelection,
                err.to_string(),
                Vec::new(),
            ));
        }
        Err(err @ PatchError::NoNewlineHunk { .. }) => {
            return Ok(refused(
                RefusalCode::WholeFileOnly,
                err.to_string(),
                Vec::new(),
            ));
        }
    };

    let mut flags = vec!["apply", "--recount", "--whitespace=nowarn"];
    match (request.mode, &request.scope) {
        (ApplyMode::Stage, _) => flags.push("--cached"),
        (ApplyMode::Unstage, _) => flags.extend(["--cached", "--reverse"]),
        (ApplyMode::Revert, GitDiffScope::Uncommitted) => {
            if !index_matches_worktree(&repo, &rel)? {
                return Ok(refused(
                    RefusalCode::NeedsSeparateScopes,
                    "the file has staged and unstaged changes; unstage or revert the unstaged part first",
                    Vec::new(),
                ));
            }
            flags.extend(["--index", "--reverse"]);
        }
        (ApplyMode::Revert, _) => flags.push("--reverse"),
    }
    flags.push("-");
    let output = run_git_with(
        &repo.workspace,
        Some(&repo.git_path),
        os_args(flags),
        DEFAULT_TIMEOUT_SECS,
        RunOptions {
            stdin: Some(patch),
            ..Default::default()
        },
    )?;
    if output.timed_out {
        return Err(GitError::TimedOut("git apply"));
    }
    if output.exit_code != Some(0) {
        let stderr = String::from_utf8_lossy(&output.stderr);
        let message = stderr.lines().take(3).collect::<Vec<_>>().join("; ");
        return Ok(refused(RefusalCode::PatchRejected, message, Vec::new()));
    }
    Ok(applied())
}

fn index_matches_worktree(repo: &ResolvedGitDirectory, rel: &str) -> Result<bool> {
    let output = run(
        repo,
        os_args([
            "--literal-pathspecs",
            "diff",
            "--quiet",
            "--no-ext-diff",
            "--",
            rel,
        ]),
    )?;
    Ok(output.exit_code == Some(0))
}

fn paths_args(rel: &str, old: Option<&str>) -> Vec<OsString> {
    let mut args = os_args(["--", rel]);
    args.extend(old.map(OsString::from));
    args
}

fn with_prefix(prefix: &[&str], tail: Vec<OsString>) -> Vec<OsString> {
    let mut args = os_args(prefix.iter().copied());
    args.extend(tail);
    args
}

/// Reverting a staged rename puts `old` back from HEAD, which must therefore
/// be in HEAD and must not already be occupied by something else (restoring
/// over an unrelated file would destroy it).
fn ensure_rename_revertible(repo: &ResolvedGitDirectory, old: &str) -> Result<()> {
    let in_head = run(repo, os_args(["cat-file", "-e", &format!("HEAD:{old}")]))?;
    if in_head.exit_code != Some(0) {
        return Err(GitError::command(
            "git restore",
            format!("{old} is not in HEAD; nothing was changed"),
        ));
    }
    let occupied = std::fs::symlink_metadata(repo.local_path.join(old)).is_ok();
    let indexed = run(
        repo,
        os_args([
            "--literal-pathspecs",
            "ls-files",
            "--error-unmatch",
            "--",
            old,
        ]),
    )?;
    if occupied || indexed.exit_code == Some(0) {
        return Err(GitError::command(
            "git restore",
            format!("{old} exists again; nothing was changed"),
        ));
    }
    Ok(())
}

/// Whole-file stage / unstage / revert, which also covers the changes a hunk
/// patch cannot express: new, deleted, renamed, binary and mode-only files.
fn whole_file(
    repo: &ResolvedGitDirectory,
    mode: ApplyMode,
    scope: &GitDiffScope,
    facts: &FileFacts,
) -> Result<()> {
    let status = facts.summary.status;
    let rel = facts.summary.path.as_str();
    let old = facts
        .summary
        .old_path
        .as_deref()
        .filter(|_| status == FileStatus::Renamed);
    let paths = paths_args(rel, old);
    match mode {
        ApplyMode::Stage => {
            run_ok(
                repo,
                with_prefix(&["--literal-pathspecs", "add", "-A"], paths),
                "git add failed",
            )?;
        }
        ApplyMode::Unstage => {
            if head_commit_opt(repo)?.is_some() {
                run_ok(
                    repo,
                    with_prefix(&["--literal-pathspecs", "reset", "-q", "HEAD"], paths),
                    "git reset failed",
                )?;
            } else {
                run_ok(
                    repo,
                    with_prefix(
                        &[
                            "--literal-pathspecs",
                            "rm",
                            "--cached",
                            "-q",
                            "-r",
                            "--ignore-unmatch",
                        ],
                        paths,
                    ),
                    "git rm --cached failed",
                )?;
            }
        }
        ApplyMode::Revert => {
            if facts.untracked {
                if std::fs::symlink_metadata(repo.local_path.join(rel)).is_ok_and(|m| m.is_dir()) {
                    return Err(GitError::InvalidPath(format!("{rel} is a directory")));
                }
                run_ok(
                    repo,
                    with_prefix(
                        &["--literal-pathspecs", "clean", "-f", "-q"],
                        paths_args(rel, None),
                    ),
                    "git clean failed",
                )?;
            } else if matches!(scope, GitDiffScope::Uncommitted) {
                match status {
                    FileStatus::Added => {
                        run_ok(
                            repo,
                            with_prefix(
                                &["--literal-pathspecs", "rm", "-f", "-q"],
                                paths_args(rel, None),
                            ),
                            "git rm failed",
                        )?;
                    }
                    FileStatus::Renamed | FileStatus::Copied => {
                        // Two steps, ordered so that a failure can never lose
                        // anything: every precondition is checked first, the
                        // old side is put back (it only creates a file) and
                        // only then is the new side removed.
                        let mut restored_old: Option<&str> = None;
                        if status == FileStatus::Renamed {
                            let old = old.ok_or_else(|| {
                                GitError::InvalidPath("a rename needs its old path".into())
                            })?;
                            ensure_rename_revertible(repo, old)?;
                            run_ok(
                                repo,
                                with_prefix(
                                    &[
                                        "--literal-pathspecs",
                                        "restore",
                                        "--source=HEAD",
                                        "--staged",
                                        "--worktree",
                                    ],
                                    paths_args(old, None),
                                ),
                                "git restore failed",
                            )?;
                            restored_old = Some(old);
                        }
                        let removed = run_ok(
                            repo,
                            with_prefix(
                                &["--literal-pathspecs", "rm", "-f", "-q"],
                                paths_args(rel, None),
                            ),
                            "git rm failed",
                        );
                        if let Err(error) = removed {
                            // Undo the first half: `old` was absent before (checked
                            // above), so taking it out again restores the start state.
                            if let Some(old) = restored_old {
                                let _ = run(
                                    repo,
                                    with_prefix(
                                        &["--literal-pathspecs", "rm", "-f", "-q"],
                                        paths_args(old, None),
                                    ),
                                );
                            }
                            return Err(error);
                        }
                    }
                    _ => {
                        // Out of the index is not gone: `git rm --cached` leaves the
                        // file, and a restore would write over what it holds now.
                        if status == FileStatus::Deleted
                            && std::fs::symlink_metadata(repo.local_path.join(rel)).is_ok()
                        {
                            return Err(GitError::command(
                                "git restore",
                                format!("{rel} is still on disk; nothing was changed"),
                            ));
                        }
                        run_ok(
                            repo,
                            with_prefix(
                                &[
                                    "--literal-pathspecs",
                                    "restore",
                                    "--source=HEAD",
                                    "--staged",
                                    "--worktree",
                                ],
                                paths_args(rel, None),
                            ),
                            "git restore failed",
                        )?;
                    }
                }
            } else {
                run_ok(
                    repo,
                    with_prefix(
                        &["--literal-pathspecs", "restore", "--worktree"],
                        paths_args(rel, None),
                    ),
                    "git restore failed",
                )?;
            }
        }
    }
    Ok(())
}

#[test]
fn binary_probes_share_the_text_read_budget() {
    let (_temp, root) = super::testutil::scratch();
    let probe = diff::BINARY_SNIFF_BYTES;
    std::fs::write(root.join("binary"), vec![0; probe * 2]).unwrap();
    std::fs::write(root.join("prefix"), b"abc\0").unwrap();
    let mut budget = probe as u64 + 3;
    let first = read_with_budget(
        &root.join("binary"),
        &std::fs::symlink_metadata(root.join("binary")).unwrap(),
        UNTRACKED_COUNT_FILE_MAX,
        &mut budget,
    );
    assert!(matches!(first, UntrackedRead::Binary));
    assert_eq!(budget, 3);
    let second = read_with_budget(
        &root.join("prefix"),
        &std::fs::symlink_metadata(root.join("prefix")).unwrap(),
        UNTRACKED_COUNT_FILE_MAX,
        &mut budget,
    );
    assert!(matches!(second, UntrackedRead::Large));
    assert_eq!(budget, 0);
}

#[cfg(test)]
#[path = "tests/hunk_eligibility.rs"]
mod hunk_eligibility;

#[cfg(test)]
#[path = "tests/review_reads.rs"]
mod review_reads;
