//! What the review card shows: every changed file between two fixed points,
//! and the patches of many files at once. Both ends are object ids, so a page
//! and its patches always agree, however fast an agent writes.

use std::collections::{HashMap, HashSet};
use std::ffi::OsString;

use base64::{engine::general_purpose::STANDARD, Engine};
use serde::{Deserialize, Serialize};

use super::diff::{
    cap_lines, header_paths, parse_unified, review_listing, DiffFileSummary, DiffHunk, DiffSideIds,
    ParsedFileDiff,
};
use super::errors::{GitError, Result};
use super::plumbing::{
    empty_tree, open_worktree, os_args, resolve_commit_opt, run, run_ok, stdout_text,
};
use super::process::{ensure_success, run_git_capped};
use super::review::{
    diff_command, head_or_empty, merge_base_of, DiffSide, ResolvedScope, MAX_DIFF_LINES,
};
use super::turn_marks::{self, freeze, Book, Freeze, GaveUp, LeftOut, Limits, Snap, LIMITS};
use super::types::DEFAULT_TIMEOUT_SECS;
use super::utils::ResolvedGitDirectory;
use crate::modules::workspace::{WorkspaceEnv, WorkspaceRegistry};

pub type ObjectId = String;

const SUMMARY_CAP_BYTES: usize = 8 * 1024 * 1024;
const PATCH_CAP_BYTES: usize = 8 * 1024 * 1024;
const MAX_FILES_PER_READ: usize = 200;
const MAX_PICTURE_BYTES: u64 = 4 * 1024 * 1024;

/// Reading may take a little more than a mark that nobody waits for.
const PAGE_LIMITS: Limits = Limits {
    timeout_secs: 60,
    ..LIMITS
};

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize, specta::Type)]
#[serde(tag = "kind", rename_all = "camelCase")]
pub enum PageScope {
    /// The last turn, or what is new where there are no turns.
    Latest,
    /// Since the person last marked everything reviewed.
    New,
    Turn {
        id: u64,
    },
    Uncommitted,
    Branch,
}

#[derive(Debug, Clone, Serialize, specta::Type)]
#[serde(rename_all = "camelCase")]
pub struct PageFile {
    #[serde(flatten)]
    pub summary: DiffFileSummary,
    /// The contents of both sides by object id. All zeros when there is none.
    pub before: ObjectId,
    pub after: ObjectId,
    pub conflict: bool,
}

#[derive(Debug, Serialize, specta::Type)]
#[serde(rename_all = "camelCase")]
pub struct Page {
    pub root: String,
    /// What this shows. Never `Latest`.
    pub scope: PageScope,
    pub branch: Option<String>,
    pub from: ObjectId,
    pub to: ObjectId,
    /// The right side is the working tree as it is now.
    pub live: bool,
    /// What the branch is compared with, such as "origin/main". An empty
    /// page names it too when the branch itself has something to show.
    pub base: Option<String>,
    /// Never marked reviewed: when the oldest kept turn began.
    pub since: Option<u64>,
    pub reviewed_at: Option<u64>,
    /// The branch at that time, when it was another one.
    pub reviewed_on: Option<String>,
    pub files: Vec<PageFile>,
    pub truncated: bool,
    pub left_out: Vec<LeftOut>,
}

#[derive(Debug, Clone, Serialize, PartialEq, Eq, specta::Type)]
#[serde(
    tag = "kind",
    rename_all = "camelCase",
    rename_all_fields = "camelCase"
)]
pub enum PageProblem {
    NotGit,
    /// WSL folders have no snapshots yet.
    Wsl,
    NoGit {
        message: String,
    },
    GaveUp {
        reason: GaveUp,
    },
    /// The turn is no longer kept.
    Gone,
    NoBase,
    Failed {
        message: String,
    },
}

impl From<GitError> for PageProblem {
    fn from(error: GitError) -> Self {
        match error {
            GitError::CommandFailed {
                context,
                ref detail,
            } if context == "not a git repository" && !detail.contains("dubious ownership") => {
                Self::NotGit
            }
            GitError::NotInstalled | GitError::TooOld { .. } => Self::NoGit {
                message: error.to_string(),
            },
            GitError::TimedOut(_) => Self::GaveUp {
                reason: GaveUp::Slow,
            },
            error => Self::Failed {
                message: error.to_string(),
            },
        }
    }
}

fn is_object_id(id: &str) -> bool {
    matches!(id.len(), 40 | 64) && id.bytes().all(|b| b.is_ascii_hexdigit())
}

/// `id` must be the full id of a commit or tree an earlier page returned.
pub fn object(repo: &ResolvedGitDirectory, id: &str) -> Result<ObjectId> {
    let known = is_object_id(id) && {
        let output = run(repo, os_args(["cat-file", "-t", id]))?;
        output.exit_code == Some(0) && matches!(stdout_text(&output).as_str(), "commit" | "tree")
    };
    if known {
        Ok(id.to_string())
    } else {
        Err(GitError::InvalidRef(id.to_string()))
    }
}

fn between(from: &str, to: &str) -> ResolvedScope {
    let side = |id: &str| DiffSide::Rev { id: id.to_string() };
    ResolvedScope {
        diff_args: os_args([from, to]),
        tree_attributes: false,
        checkpoint_info: None,
        from: side(from),
        to: side(to),
        untracked: false,
        merge_base: None,
        left_out: Vec::new(),
    }
}

pub fn patch_command(from: &str, to: &str, paths: &[String], spacing: bool) -> Vec<OsString> {
    let flags: &[&str] = if spacing {
        &["-U3", "--patch"]
    } else {
        &["-U3", "--patch", "-w", "--ignore-blank-lines"]
    };
    diff_command(flags, &between(from, to), paths).args
}

pub fn branch_name(repo: &ResolvedGitDirectory) -> Result<Option<String>> {
    let output = run(
        repo,
        os_args(["symbolic-ref", "--quiet", "--short", "HEAD"]),
    )?;
    Ok((output.exit_code == Some(0)).then(|| stdout_text(&output)))
}

/// The branch this one most likely started from, and where they parted.
fn branch_base(repo: &ResolvedGitDirectory) -> Result<Option<(String, String)>> {
    let Some(head) = resolve_commit_opt(repo, "HEAD")? else {
        return Ok(None);
    };
    let listing = run_ok(
        repo,
        os_args([
            "for-each-ref",
            "--format=%(refname)%00%(symref)",
            "refs/remotes/origin/HEAD",
            "refs/remotes/origin/main",
            "refs/remotes/origin/master",
            "refs/heads/main",
            "refs/heads/master",
        ]),
        "git for-each-ref failed",
    )?;
    let text = stdout_text(&listing);
    let refs: HashMap<&str, &str> = text.lines().filter_map(|l| l.split_once('\0')).collect();
    let mut names: Vec<&str> = refs
        .get("refs/remotes/origin/HEAD")
        .copied()
        .into_iter()
        .collect();
    names.extend(
        [
            "refs/remotes/origin/main",
            "refs/remotes/origin/master",
            "refs/heads/main",
            "refs/heads/master",
        ]
        .into_iter()
        .filter(|name| refs.contains_key(name)),
    );
    let current = branch_name(repo)?.map(|b| format!("refs/heads/{b}"));
    for name in names {
        if Some(name) == current.as_deref() {
            continue;
        }
        let Some(tip) = resolve_commit_opt(repo, name)? else {
            continue;
        };
        if let Some(fork) = merge_base_of(repo, &tip, &head)? {
            let label = name
                .strip_prefix("refs/remotes/")
                .or_else(|| name.strip_prefix("refs/heads/"))
                .unwrap_or(name);
            return Ok(Some((label.to_string(), fork)));
        }
    }
    Ok(None)
}

fn unmerged(repo: &ResolvedGitDirectory) -> Result<HashSet<String>> {
    let output = run_ok(
        repo,
        os_args(["ls-files", "--unmerged", "-z"]),
        "git ls-files failed",
    )?;
    Ok(output
        .stdout
        .split(|b| *b == 0)
        .filter_map(|record| {
            let at = record.iter().position(|b| *b == b'\t')?;
            Some(String::from_utf8_lossy(&record[at + 1..]).into_owned())
        })
        .collect())
}

fn list(repo: &ResolvedGitDirectory, from: &str, to: &str) -> Result<(Vec<PageFile>, bool)> {
    if from == to {
        return Ok((Vec::new(), false));
    }
    let output = run_git_capped(
        &repo.workspace,
        Some(&repo.git_path),
        diff_command(
            &["--raw", "--numstat", "--no-abbrev", "-z"],
            &between(from, to),
            &[],
        )
        .args,
        DEFAULT_TIMEOUT_SECS,
        SUMMARY_CAP_BYTES,
    )?;
    if output.timed_out {
        return Err(GitError::TimedOut("git diff"));
    }
    if !output.truncated {
        ensure_success(&output, "git diff failed")?;
    }
    let mut ids = DiffSideIds::parse(&output.stdout);
    let (files, incomplete) = review_listing(&output.stdout, false);
    let conflicts = unmerged(repo)?;
    let files = files
        .into_iter()
        .map(|summary| {
            let (before, after) = ids.take(&summary.path);
            PageFile {
                conflict: conflicts.contains(&summary.path),
                summary,
                before,
                after,
            }
        })
        .collect();
    Ok((files, output.truncated || incomplete))
}

/// Opens the folder and freezes it. Everything after this reads objects only.
struct Now {
    repo: ResolvedGitDirectory,
    book: Book,
    snap: Snap,
}

fn now(registry: &WorkspaceRegistry, root: &str) -> std::result::Result<Now, PageProblem> {
    let repo = open_worktree(registry, root, &WorkspaceEnv::Local)?;
    let book = turn_marks::read(&repo)?;
    match freeze(&repo, PAGE_LIMITS)? {
        Freeze::Taken { snap, .. } => Ok(Now { repo, book, snap }),
        Freeze::GaveUp(reason) => Err(PageProblem::GaveUp { reason }),
    }
}

pub fn page(
    registry: &WorkspaceRegistry,
    root: &str,
    scope: &PageScope,
    workspace: &WorkspaceEnv,
) -> std::result::Result<(Page, Book), PageProblem> {
    if workspace.is_wsl() {
        return Err(PageProblem::Wsl);
    }
    let Now { repo, book, snap } = now(registry, root)?;
    let branch = branch_name(&repo)?;
    let mut left_out = snap.left_out.clone();
    let mut live = true;
    let scope = match scope {
        PageScope::Latest => book
            .turns
            .last()
            .map_or(PageScope::New, |turn| PageScope::Turn { id: turn.id }),
        scope => scope.clone(),
    };
    let mut base = None;
    let mut since = None;
    let mut to = snap.tree;
    let from = match &scope {
        PageScope::Uncommitted => head_or_empty(&repo)?,
        PageScope::New | PageScope::Latest => match &book.reviewed {
            Some(reviewed) => {
                left_out.extend(reviewed.snap.left_out.iter().cloned());
                reviewed.snap.tree.clone()
            }
            // Agents commit while they work, so the last commit is no start.
            None => match book.turns.first() {
                Some(first) => {
                    since = Some(first.started_at);
                    left_out.extend(first.start.left_out.iter().cloned());
                    first.start.tree.clone()
                }
                None => head_or_empty(&repo)?,
            },
        },
        PageScope::Turn { id } => {
            let turn = book.turn(*id).ok_or(PageProblem::Gone)?;
            if let Some(end) = &turn.end {
                live = false;
                to = end.tree.clone();
                left_out = end.left_out.clone();
            }
            left_out.extend(turn.start.left_out.iter().cloned());
            turn.start.tree.clone()
        }
        PageScope::Branch => match branch_base(&repo)? {
            Some((name, fork)) => {
                base = Some(name);
                fork
            }
            None if resolve_commit_opt(&repo, "HEAD")?.is_none() => empty_tree(&repo)?,
            None => return Err(PageProblem::NoBase),
        },
    };
    let mut seen = HashSet::new();
    left_out.retain(|l| seen.insert(l.path.clone()));
    let (mut files, truncated) = list(&repo, &from, &to)?;
    let left: Vec<String> = seen.into_iter().collect();
    files.retain(|f| !super::checkpoint::is_under(&left, &f.summary.path));
    if files.is_empty() && live && scope != PageScope::Branch {
        // Only a hint for the empty page, so it never fails the page.
        base = branch_base(&repo)
            .ok()
            .flatten()
            .filter(|(_, fork)| list(&repo, fork, &to).is_ok_and(|(files, _)| !files.is_empty()))
            .map(|(name, _)| name);
    }
    let reviewed = book.reviewed.clone();
    let page = Page {
        scope,
        root: super::utils::display_path(&repo.local_path),
        from,
        to,
        live,
        base,
        since,
        reviewed_at: reviewed.as_ref().map(|r| r.at),
        reviewed_on: reviewed
            .and_then(|r| r.branch)
            .filter(|b| Some(b) != branch.as_ref()),
        branch,
        files,
        truncated,
        left_out,
    };
    Ok((page, book))
}

#[derive(Debug, Clone, Deserialize, specta::Type)]
#[serde(rename_all = "camelCase")]
pub struct FileRequest {
    pub path: String,
    pub old_path: Option<String>,
}

#[derive(Debug, Clone, Serialize, specta::Type)]
#[serde(rename_all = "camelCase")]
pub struct FilePatch {
    pub path: String,
    pub hunks: Vec<DiffHunk>,
    pub truncated: bool,
}

fn section_name(section: &ParsedFileDiff) -> Option<String> {
    let (old, new) = header_paths(&section.header);
    new.or(old)
}

fn patches(
    repo: &ResolvedGitDirectory,
    from: &str,
    to: &str,
    files: &[(String, Option<String>)],
    spacing: bool,
) -> Result<Vec<FilePatch>> {
    let mut specs: Vec<String> = Vec::new();
    for (path, old) in files {
        specs.push(path.clone());
        specs.extend(old.clone());
    }
    let output = run_git_capped(
        &repo.workspace,
        Some(&repo.git_path),
        patch_command(from, to, &specs, spacing),
        DEFAULT_TIMEOUT_SECS,
        PATCH_CAP_BYTES,
    )?;
    if output.timed_out {
        return Err(GitError::TimedOut("git diff"));
    }
    if output.truncated && files.len() > 1 {
        let (left, right) = files.split_at(files.len() / 2);
        let mut found = patches(repo, from, to, left, spacing)?;
        found.extend(patches(repo, from, to, right, spacing)?);
        return Ok(found);
    }
    if !output.truncated {
        ensure_success(&output, "git diff failed")?;
    }
    let mut found: HashMap<String, (Vec<DiffHunk>, bool)> = HashMap::new();
    for section in parse_unified(&output.stdout) {
        if let Some(name) = section_name(&section) {
            let (hunks, cut) = found.entry(name).or_default();
            hunks.extend(section.hunks);
            *cut |= section.incomplete;
        }
    }
    Ok(files
        .iter()
        .map(|(path, _)| {
            let (mut hunks, cut) = found.remove(path).unwrap_or_default();
            let capped = cap_lines(&mut hunks, MAX_DIFF_LINES);
            FilePatch {
                path: path.clone(),
                hunks,
                truncated: cut || capped || output.truncated,
            }
        })
        .collect())
}

pub fn files(
    registry: &WorkspaceRegistry,
    root: &str,
    from: &str,
    to: &str,
    wanted: &[FileRequest],
    spacing: bool,
) -> Result<Vec<FilePatch>> {
    let repo = open_worktree(registry, root, &WorkspaceEnv::Local)?;
    let from = object(&repo, from)?;
    let to = object(&repo, to)?;
    let wanted: Vec<(String, Option<String>)> = wanted
        .iter()
        .take(MAX_FILES_PER_READ)
        .map(|file| (file.path.clone(), file.old_path.clone()))
        .filter(|(path, old)| {
            // Only names inside the two objects, and never read from the disk.
            let sound = |p: &str| !p.is_empty() && !p.contains('\0');
            sound(path) && old.as_deref().is_none_or(sound)
        })
        .collect();
    if wanted.is_empty() {
        return Ok(Vec::new());
    }
    patches(&repo, &from, &to, &wanted, spacing)
}

const MAX_TEXT_BYTES: usize = 8 * 1024 * 1024;
const MAX_LINES_PER_READ: u32 = 400;

/// Unchanged lines of a file as it is on one side, from `first`, counted from
/// one. Fewer than asked for means the file ends there.
pub fn lines(
    registry: &WorkspaceRegistry,
    root: &str,
    id: &str,
    first: u32,
    count: u32,
) -> Result<Vec<String>> {
    let repo = open_worktree(registry, root, &WorkspaceEnv::Local)?;
    if !is_object_id(id) {
        return Err(GitError::InvalidRef(id.to_string()));
    }
    let blob = run_git_capped(
        &repo.workspace,
        Some(&repo.git_path),
        os_args(["cat-file", "blob", id]),
        DEFAULT_TIMEOUT_SECS,
        MAX_TEXT_BYTES,
    )?;
    if !blob.truncated {
        ensure_success(&blob, "git cat-file failed")?;
    }
    let mut all: Vec<&[u8]> = blob.stdout.split(|byte| *byte == b'\n').collect();
    // What follows the last line break is no line, and a cut one is not whole.
    if blob.truncated || all.last().is_some_and(|line| line.is_empty()) {
        all.pop();
    }
    Ok(all
        .into_iter()
        .skip(first.max(1) as usize - 1)
        .take(count.min(MAX_LINES_PER_READ) as usize)
        .map(|line| String::from_utf8_lossy(line).into_owned())
        .collect())
}

fn picture_type(path: &str) -> Option<&'static str> {
    let ending = path.rsplit_once('.')?.1.to_ascii_lowercase();
    Some(match ending.as_str() {
        "png" => "image/png",
        "jpg" | "jpeg" => "image/jpeg",
        "gif" => "image/gif",
        "webp" => "image/webp",
        "bmp" => "image/bmp",
        "ico" => "image/x-icon",
        "avif" => "image/avif",
        _ => return None,
    })
}

/// One side of a changed picture, or nothing when it is not one or too big.
pub fn picture(
    registry: &WorkspaceRegistry,
    root: &str,
    id: &str,
    path: &str,
) -> Result<Option<String>> {
    let repo = open_worktree(registry, root, &WorkspaceEnv::Local)?;
    let Some(kind) = picture_type(path) else {
        return Ok(None);
    };
    if !is_object_id(id) {
        return Err(GitError::InvalidRef(id.to_string()));
    }
    let size = run(&repo, os_args(["cat-file", "-s", id]))?;
    let fits = size.exit_code == Some(0)
        && stdout_text(&size)
            .parse::<u64>()
            .is_ok_and(|bytes| bytes <= MAX_PICTURE_BYTES);
    if !fits {
        return Ok(None);
    }
    let blob = run_git_capped(
        &repo.workspace,
        Some(&repo.git_path),
        os_args(["cat-file", "blob", id]),
        DEFAULT_TIMEOUT_SECS,
        MAX_PICTURE_BYTES as usize + 1,
    )?;
    if blob.exit_code != Some(0) || blob.truncated {
        return Ok(None);
    }
    Ok(Some(format!(
        "data:{kind};base64,{}",
        STANDARD.encode(blob.stdout)
    )))
}

pub fn mark_reviewed(
    registry: &WorkspaceRegistry,
    root: &str,
    tree: &str,
    left_out: Vec<LeftOut>,
) -> Result<()> {
    let repo = open_worktree(registry, root, &WorkspaceEnv::Local)?;
    let branch = branch_name(&repo)?;
    let snap = Snap {
        tree: tree.to_string(),
        left_out,
        bytes: 0,
    };
    turn_marks::mark_reviewed(&repo, snap, branch)?;
    Ok(())
}
