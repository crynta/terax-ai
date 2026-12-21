use std::path::Path;

use serde::Serialize;

use super::{
    catalog::{WorktreeIdentity, CHANGED},
    history::WorktreeDivergence,
    GitError, Job, ResolvedGitDirectory, Result,
};
use crate::modules::git::parser::parse_porcelain_v2;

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

pub(super) fn operations(dir: &Path) -> Result<Vec<WorktreeOperation>> {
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
    pub submodule_contents_skipped: bool,
    pub upstream: Option<String>,
    pub upstream_divergence: Option<WorktreeDivergence>,
}

pub(super) const INDEX: &[&str] = &["ls-files", "-z", "--format=%(objectmode)%x09%(path)"];

fn check_filters(job: &Job, repo: &ResolvedGitDirectory) -> Result<bool> {
    let index = job.git(repo, INDEX)?;
    if index.is_empty() {
        return Ok(false);
    }
    let invalid = || GitError::Unsupported("Git returned an incomplete index.");
    let mut skipped = false;
    let mut paths = Vec::new();
    for record in index
        .strip_suffix(&[0])
        .ok_or_else(invalid)?
        .split(|b| *b == 0)
    {
        let tab = record
            .iter()
            .position(|b| *b == b'\t')
            .ok_or_else(invalid)?;
        let path = &record[tab + 1..];
        if path.is_empty() {
            return Err(invalid());
        }
        skipped |= record.starts_with(b"160000\t") || record.starts_with(b"160000 ");
        paths.extend_from_slice(path);
        paths.push(0);
    }
    let attrs = job.with_input(repo, &["check-attr", "--stdin", "-z", "--all"], Some(paths))?;
    let invalid = || GitError::Unsupported("Git could not check the file attributes.");
    if !attrs.is_empty() && !attrs.ends_with(&[0]) {
        return Err(invalid());
    }
    let mut fields = attrs.split(|byte| *byte == 0);
    while let Some(path) = fields.next() {
        if path.is_empty() {
            if fields.next().is_some() {
                return Err(invalid());
            }
            break;
        }
        let name = fields
            .next()
            .filter(|name| !name.is_empty())
            .ok_or_else(invalid)?;
        fields.next().ok_or_else(invalid)?;
        if name == b"filter" {
            return Err(GitError::Unsupported(
                "Status is unavailable for checkouts that use file filters.",
            ));
        }
    }
    Ok(skipped)
}

pub(super) fn changes(
    job: &Job,
    repo: &ResolvedGitDirectory,
    row: &WorktreeIdentity,
    shallow: bool,
) -> Result<WorktreeChanges> {
    let submodule_contents_skipped = check_filters(job, repo)?;
    #[cfg(test)]
    super::state_tests::BEFORE_STATUS.with(|hook| hook.get()(&repo.local_path));
    let bytes = job.git(
        repo,
        &[
            "status",
            "--porcelain=v2",
            "--branch",
            "--ahead-behind",
            "--untracked-files=all",
            "--ignore-submodules=dirty",
            "-z",
        ],
    )?;
    let text = std::str::from_utf8(&bytes)
        .map_err(|_| GitError::Unsupported("A changed path is not valid UTF-8."))?;
    let status = parse_porcelain_v2(text);
    if !text.ends_with('\0')
        || status.incomplete
        || status.head.as_deref() != Some(row.head.as_deref().unwrap_or("(initial)"))
        || status.is_detached != row.detached
        || row
            .branch
            .as_ref()
            .is_some_and(|name| *name != status.branch)
    {
        return Err(GitError::Unsupported(CHANGED));
    }
    let (mut staged, mut unstaged, mut untracked) = (0, 0, 0);
    let mut conflicts = status.conflicts.iter().copied().peekable();
    for (i, file) in status.files.iter().enumerate() {
        if conflicts.next_if_eq(&i).is_some() {
            continue;
        }
        if file.untracked {
            untracked += 1;
        } else {
            staged += u32::from(file.staged);
            unstaged += u32::from(file.unstaged);
        }
    }
    Ok(WorktreeChanges {
        staged,
        unstaged,
        untracked,
        conflicted: status.conflicts.len() as u32,
        submodule_contents_skipped,
        upstream: status.upstream,
        upstream_divergence: (status.divergence_known && !shallow).then_some(WorktreeDivergence {
            ahead: status.ahead,
            behind: status.behind,
        }),
    })
}
