use std::collections::{BTreeMap, HashMap};

use serde::Serialize;

use super::{GitError, Job, ResolvedGitDirectory, Result};
use crate::modules::git::refs;

#[derive(Debug, Clone, Serialize, specta::Type, PartialEq, Eq)]
#[serde(tag = "kind", rename_all = "camelCase")]
pub enum WorktreeDefault {
    Known {
        reference: String,
        commit: String,
    },
    Unknown {
        reason: String,
        choices: Vec<String>,
    },
}

pub(super) fn oid(text: &str) -> bool {
    matches!(text.len(), 40 | 64)
        && text.bytes().all(|b| b.is_ascii_hexdigit())
        && !text.bytes().all(|b| b == b'0')
}

pub(super) fn default_branch(
    job: &Job,
    repo: &ResolvedGitDirectory,
    selected: Option<&str>,
) -> WorktreeDefault {
    let unknown = |reason: &str, choices| WorktreeDefault::Unknown {
        reason: reason.into(),
        choices,
    };
    if selected.is_some_and(|name| {
        !(name.starts_with("refs/heads/") || name.starts_with("refs/remotes/"))
            || !refs::is_plausible_ref_name(name)
    }) {
        return unknown("Choose a local or remote-tracking branch.", vec![]);
    }
    let Ok(bytes) = job.git(
        repo,
        &[
            "for-each-ref",
            "--format=%(refname) %(objectname) %(symref)",
            "--",
            selected.unwrap_or("refs/remotes/**/HEAD"),
        ],
    ) else {
        return unknown("Could not read the default branch.", vec![]);
    };
    let mut candidates = BTreeMap::new();
    for record in bytes.split(|b| *b == b'\n').filter(|r| !r.is_empty()) {
        let Ok(line) = std::str::from_utf8(record) else {
            return unknown("Could not read a branch reference.", vec![]);
        };
        let mut fields = line.trim_end_matches('\r').split(' ');
        let (Some(name), Some(commit), Some(target)) =
            (fields.next(), fields.next(), fields.next())
        else {
            return unknown("Incomplete branch reference.", vec![]);
        };
        if !oid(commit) {
            return unknown("Incomplete branch reference.", vec![]);
        }
        if selected == Some(name) && target.is_empty() {
            candidates.insert(name.to_owned(), commit.to_owned());
        } else if selected.is_none()
            && name.starts_with("refs/remotes/")
            && name.ends_with("/HEAD")
            && target.starts_with("refs/remotes/")
            && refs::is_plausible_ref_name(target)
        {
            candidates.insert(target.to_owned(), commit.to_owned());
        }
    }
    match candidates.len() {
        0 => unknown(
            "No default branch is known locally. Choose a branch.",
            vec![],
        ),
        1 => {
            let (reference, commit) = candidates.pop_first().expect("one candidate");
            WorktreeDefault::Known { reference, commit }
        }
        _ => unknown(
            "Several remote HEADs exist. Choose a branch.",
            candidates.into_keys().collect(),
        ),
    }
}

#[derive(Debug, Clone, Copy, Serialize, specta::Type, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct WorktreeDivergence {
    pub ahead: u32,
    pub behind: u32,
}

#[derive(Debug, Clone, Copy, Serialize, specta::Type, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub enum WorktreeAncestry {
    Reachable,
    NotReachable,
    Unknown,
}

#[derive(Debug, Clone, Copy, Serialize, specta::Type, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub enum WorktreeEvidence {
    SameCommit,
    Ancestor,
    MatchingChanges,
    PartialMatch,
    BranchOnlyChanges,
    OverlappingChanges,
    EmptyChange,
    NoDefault,
    NoCommit,
    ShallowHistory,
    IncompleteHistory,
}

#[derive(Debug, Clone, Copy, Serialize, specta::Type, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct WorktreeComparison {
    pub divergence: Option<WorktreeDivergence>,
    pub ancestry: WorktreeAncestry,
    pub reason: WorktreeEvidence,
}

impl WorktreeComparison {
    fn unknown(reason: WorktreeEvidence) -> Self {
        Self {
            divergence: None,
            ancestry: WorktreeAncestry::Unknown,
            reason,
        }
    }
}

pub(super) fn compare(
    job: &Job,
    repo: &ResolvedGitDirectory,
    head: Option<&str>,
    default: &WorktreeDefault,
    shallow: bool,
) -> WorktreeComparison {
    use WorktreeAncestry::*;
    use WorktreeEvidence::*;
    let Some(head) = head.filter(|h| oid(h)) else {
        return WorktreeComparison::unknown(NoCommit);
    };
    let WorktreeDefault::Known { commit, .. } = default else {
        return WorktreeComparison::unknown(NoDefault);
    };
    if head == commit {
        return WorktreeComparison {
            divergence: Some(WorktreeDivergence {
                ahead: 0,
                behind: 0,
            }),
            ancestry: Reachable,
            reason: SameCommit,
        };
    }
    if shallow {
        return WorktreeComparison::unknown(ShallowHistory);
    }
    let Some(counts) = divergence(job, repo, head, commit) else {
        return WorktreeComparison::unknown(IncompleteHistory);
    };
    let (ancestry, reason) = if counts.ahead == 0 {
        (Reachable, Ancestor)
    } else if counts.behind == 0 {
        let reason = match delta(job, repo, commit, head) {
            Ok(changes) if changes.is_empty() => EmptyChange,
            Ok(_) => BranchOnlyChanges,
            Err(_) => IncompleteHistory,
        };
        (NotReachable, reason)
    } else {
        (
            NotReachable,
            evidence(job, repo, head, commit).unwrap_or(IncompleteHistory),
        )
    };
    WorktreeComparison {
        divergence: Some(counts),
        ancestry,
        reason,
    }
}

fn divergence(
    job: &Job,
    repo: &ResolvedGitDirectory,
    head: &str,
    default: &str,
) -> Option<WorktreeDivergence> {
    let bytes = job
        .git(
            repo,
            &[
                "rev-list",
                "--left-right",
                "--count",
                &format!("{head}...{default}"),
                "--",
            ],
        )
        .ok()?;
    let (a, b) = std::str::from_utf8(&bytes).ok()?.trim().split_once('\t')?;
    Some(WorktreeDivergence {
        ahead: a.parse().ok()?,
        behind: b.parse().ok()?,
    })
}

fn delta(
    job: &Job,
    repo: &ResolvedGitDirectory,
    base: &str,
    tip: &str,
) -> Result<HashMap<Vec<u8>, Vec<u8>>> {
    let bytes = job.git(
        repo,
        &[
            "diff",
            "--raw",
            "--no-abbrev",
            "--no-renames",
            "--no-relative",
            "--ignore-submodules=none",
            "-z",
            base,
            tip,
            "--",
        ],
    )?;
    let invalid = || GitError::command("git diff", "incomplete tree change");
    let mut changes = HashMap::new();
    let mut fields = bytes.split(|b| *b == 0);
    while let Some(raw) = fields.next().filter(|v| !v.is_empty()) {
        let path = fields
            .next()
            .filter(|p| !p.is_empty())
            .ok_or_else(invalid)?;
        if !raw.starts_with(b":") || changes.insert(path.to_vec(), raw.to_vec()).is_some() {
            return Err(invalid());
        }
    }
    Ok(changes)
}

fn evidence(
    job: &Job,
    repo: &ResolvedGitDirectory,
    head: &str,
    default: &str,
) -> Option<WorktreeEvidence> {
    use WorktreeEvidence::*;
    let bytes = job
        .git(repo, &["merge-base", "--all", head, default])
        .ok()?;
    let base = std::str::from_utf8(&bytes).ok()?.trim();
    if !oid(base) {
        return None;
    }
    let branch = delta(job, repo, base, head).ok()?;
    if branch.is_empty() {
        return Some(EmptyChange);
    }
    let target = delta(job, repo, base, default).ok()?;
    let matched = branch
        .iter()
        .filter(|(path, change)| target.get(*path) == Some(*change))
        .count();
    Some(if matched == branch.len() {
        MatchingChanges
    } else if matched != 0 {
        PartialMatch
    } else if branch.keys().all(|p| !target.contains_key(p)) {
        BranchOnlyChanges
    } else {
        OverlappingChanges
    })
}
