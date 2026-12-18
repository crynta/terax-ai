use std::collections::HashSet;
use std::fs;
use std::path::Path;
use std::time::UNIX_EPOCH;

use serde::Serialize;

use super::history::WorktreeDivergence;
use super::{read_git, GitError, ResolvedGitDirectory, Result};
use crate::modules::git::parser::{parse_porcelain_v2, PorcelainV2};
use crate::modules::git::worktree::{paths, WorktreeEntry};
use crate::modules::git::{diff, review};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, specta::Type)]
#[serde(rename_all = "camelCase")]
pub enum WorktreeOperation {
    Merge,
    Rebase,
    CherryPick,
    Bisect,
    Revert,
    Sequencer,
    ApplyMailbox,
}

pub(in crate::modules::git) fn operations(dir: &Path) -> Result<Vec<WorktreeOperation>> {
    use WorktreeOperation::*;
    let mut active = Vec::new();
    for (marker, operation) in [
        ("MERGE_HEAD", Merge),
        ("rebase-merge", Rebase),
        ("rebase-apply", Rebase),
        ("CHERRY_PICK_HEAD", CherryPick),
        ("BISECT_LOG", Bisect),
        ("BISECT_START", Bisect),
        ("REVERT_HEAD", Revert),
        ("sequencer", Sequencer),
    ] {
        let marker_path = dir.join(marker);
        if !marker_path.try_exists()? {
            continue;
        }
        if marker == "rebase-apply" && marker_path.join("applying").try_exists()? {
            active.push(ApplyMailbox);
        } else if operation == Sequencer
            && (active.contains(&CherryPick) || active.contains(&Revert))
        {
            continue;
        } else if !active.contains(&operation) {
            active.push(operation);
        }
    }
    Ok(active)
}

#[derive(Debug, Serialize, specta::Type)]
#[serde(rename_all = "camelCase")]
pub struct WorktreeChanges {
    pub staged: u32,
    pub unstaged: u32,
    pub untracked: u32,
    pub conflicted: u32,
    /// Net text changes against HEAD, including untracked files. None when
    /// conflicted or the bounded diff / untracked scan could not finish.
    pub lines: Option<diff::DiffTotals>,
    /// Unix seconds. Git does not record an edit time for deleted files.
    pub last_local_change: Option<i64>,
    pub upstream: Option<String>,
    pub upstream_divergence: Option<WorktreeDivergence>,
    pub changed_submodules: Vec<String>,
}

pub(in crate::modules::git) fn status(
    repo: &ResolvedGitDirectory,
    entry: &WorktreeEntry,
) -> Result<(PorcelainV2, Vec<u8>)> {
    let bytes = read_git(
        repo,
        &[
            "status",
            "--porcelain=v2",
            "--branch",
            "--ahead-behind",
            "--untracked-files=all",
            "--ignore-submodules=none",
            "-z",
        ],
        None,
    )?;
    let parsed = parse_porcelain_v2(
        std::str::from_utf8(&bytes)
            .map_err(|_| GitError::Unsupported("changed paths must be valid UTF-8"))?,
    );
    let initial = parsed.head.as_deref() == Some("(initial)")
        && entry
            .head
            .as_ref()
            .is_none_or(|h| h.bytes().all(|c| c == b'0'));
    if parsed.incomplete
        || parsed.head.is_none()
        || (!initial && parsed.head != entry.head)
        || parsed.is_detached != entry.detached
        || entry.branch.as_ref().is_some_and(|b| b != &parsed.branch)
    {
        return Err(GitError::command(
            "git status",
            "worktree changed or status was incomplete. Refresh the list.",
        ));
    }
    // Git for Windows can enumerate files behind a directory junction as
    // ordinary untracked files. Do not count them or pass them on to diff.
    #[cfg(windows)]
    for file in &parsed.files {
        let path = paths::child(&repo.local_path, &file.path)?;
        match fs::symlink_metadata(&path) {
            Ok(meta) if paths::is_link(&meta) && !meta.file_type().is_symlink() => {
                return Err(GitError::SymlinkRejected(path));
            }
            Err(e) if e.kind() != std::io::ErrorKind::NotFound => return Err(e.into()),
            _ => {}
        }
    }
    Ok((parsed, bytes))
}

fn last_change(root: &Path, status: &PorcelainV2) -> Option<i64> {
    let mut latest = None;
    for file in &status.files {
        let path = paths::child(root, &file.path).ok()?;
        let meta = fs::symlink_metadata(path).ok()?;
        if meta.is_dir() {
            return None;
        }
        let seconds = meta
            .modified()
            .ok()?
            .duration_since(UNIX_EPOCH)
            .ok()?
            .as_secs();
        latest = Some(latest.unwrap_or(0).max(seconds));
    }
    latest.map(|x| x as i64)
}

pub(super) fn line_totals(
    repo: &ResolvedGitDirectory,
    status: &PorcelainV2,
    untracked: Vec<String>,
) -> Option<diff::DiffTotals> {
    if !status.conflicts.is_empty()
        || !status.submodules.is_empty()
        || untracked.len() > review::UNTRACKED_COUNT_FILES
    {
        return None;
    }
    if status.files.iter().any(|f| {
        std::iter::once(&f.path)
            .chain(f.original_path.iter())
            .any(|name| !crate::modules::fs::can_read_contents(&repo.local_path.join(name)))
    }) {
        return None;
    }
    let mut files = if status.files.len() > untracked.len() {
        let empty;
        let head = match status.head.as_deref()? {
            "(initial)" => {
                empty = crate::modules::git::plumbing::empty_tree(repo).ok()?;
                empty.as_str()
            }
            oid if super::history::oid(oid) => oid,
            _ => return None,
        };
        let bytes = read_git(
            repo,
            &[
                "diff",
                "--raw",
                "--numstat",
                "-z",
                "-M",
                "--no-relative",
                "--ignore-submodules=none",
                head,
                "--",
            ],
            None,
        )
        .ok()?;
        diff::parse_raw_numstat_z(&bytes)
    } else {
        Vec::new()
    };
    // A file can be staged between status and diff. Count the newer diff
    // once. With rm --cached we can't infer the net edit from a deletion
    // and an untracked line count at the same path.
    // Resetting an addition can remove its diff row before status lists it
    // as untracked. Intent-to-add reports A in the working tree column.
    let mut additions: HashSet<_> = status
        .files
        .iter()
        .filter(|f| {
            f.worktree_status == "A"
                || (matches!(f.index_status.as_str(), "A" | "C" | "R") && f.worktree_status != "D")
        })
        .map(|f| f.path.as_str())
        .collect();
    let mut additional: HashSet<_> = untracked.into_iter().collect();
    for file in &files {
        additions.remove(file.path.as_str());
        let was_untracked = additional.remove(&file.path);
        if file.status == diff::FileStatus::Deleted {
            // rm --cached can run after status. Only a missing path proves
            // the deletion in the diff also happened in the checkout.
            let path = paths::child(&repo.local_path, &file.path).ok()?;
            if was_untracked
                || !matches!(fs::symlink_metadata(path), Err(e) if e.kind() == std::io::ErrorKind::NotFound)
            {
                return None;
            }
        }
        if file
            .old_path
            .as_ref()
            .is_some_and(|p| additional.contains(p))
        {
            return None;
        }
    }
    if !additions.is_empty() {
        return None;
    }
    let untracked: Vec<_> = additional.into_iter().collect();
    for rel in &untracked {
        let file = paths::child(&repo.local_path, rel).ok()?;
        let meta = fs::symlink_metadata(file).ok()?;
        if paths::is_link(&meta) && !meta.file_type().is_symlink() {
            return None;
        }
    }
    files.extend(review::summarize_untracked(repo, &untracked));
    if files.iter().any(|file| file.approximate) {
        return None;
    }
    Some(diff::totals(&files))
}

pub(super) fn changes(
    repo: &ResolvedGitDirectory,
    entry: &WorktreeEntry,
    shallow: bool,
) -> Result<WorktreeChanges> {
    let (status, _) = status(repo, entry)?;
    let conflicts: HashSet<_> = status.conflicts.iter().collect();
    let mut untracked = Vec::new();
    let (mut staged, mut unstaged) = (0, 0);
    for file in &status.files {
        if file.untracked {
            untracked.push(file.path.clone());
        } else if !conflicts.contains(&file.path) {
            staged += u32::from(file.staged);
            unstaged += u32::from(file.unstaged);
        }
    }
    Ok(WorktreeChanges {
        staged,
        unstaged,
        untracked: untracked.len() as u32,
        conflicted: conflicts.len() as u32,
        lines: line_totals(repo, &status, untracked),
        last_local_change: last_change(&repo.local_path, &status),
        upstream: status.upstream,
        upstream_divergence: (status.divergence_known && !shallow).then_some(WorktreeDivergence {
            ahead: status.ahead,
            behind: status.behind,
        }),
        changed_submodules: status.submodules,
    })
}
