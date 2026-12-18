use std::collections::{BTreeMap, HashMap};

use serde::Serialize;

use super::{read_git, GitError, ResolvedGitDirectory, Result};
use crate::modules::git::{refs, worktree::WorktreeEntry};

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

pub(in crate::modules::git) fn oid(text: &str) -> bool {
    matches!(text.len(), 40 | 64)
        && text.bytes().all(|b| b.is_ascii_hexdigit())
        && !text.bytes().all(|b| b == b'0')
}

pub(in crate::modules::git) fn default_branch(
    repo: &ResolvedGitDirectory,
    selected: Option<&str>,
) -> WorktreeDefault {
    metadata(repo, selected, &[]).0
}

/// Read the default and checkout dates in one go. Avoid opening every object
/// in a large repository just to display a handful of worktrees.
pub(super) fn metadata(
    repo: &ResolvedGitDirectory,
    selected: Option<&str>,
    entries: &[WorktreeEntry],
) -> (WorktreeDefault, HashMap<String, i64>) {
    let mut dates = HashMap::new();
    let default = collect_refs(repo, selected, entries, &mut dates);
    // Detached heads, moved refs, invalid overrides and unreadable remote
    // names must not prevent a date lookup by the listed commit IDs.
    let mut input = Vec::new();
    for head in entries
        .iter()
        .filter_map(|e| e.head.as_ref())
        .filter(|h| oid(h) && !dates.contains_key(*h))
    {
        input.extend_from_slice(head.as_bytes());
        input.push(b'\n');
    }
    if !input.is_empty() {
        if let Ok(bytes) = read_git(
            repo,
            &[
                "log",
                "--no-walk=unsorted",
                // A missing detached tip must not discard the rest of the batch.
                "--ignore-missing",
                "--no-show-signature",
                "--no-decorate",
                "--format=%H %ct",
                "--stdin",
            ],
            Some(input),
        ) {
            dates.extend(String::from_utf8_lossy(&bytes).lines().filter_map(|line| {
                let (hash, date) = line.split_once(' ')?;
                Some((hash.to_owned(), date.parse::<i64>().ok()?))
            }));
        }
    }
    (default, dates)
}

fn collect_refs(
    repo: &ResolvedGitDirectory,
    selected: Option<&str>,
    entries: &[WorktreeEntry],
    dates: &mut HashMap<String, i64>,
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
    let names = entries
        .iter()
        .filter_map(|e| e.branch.as_deref())
        .filter(|b| refs::is_plausible_ref_name(b))
        .map(|b| format!("refs/heads/{b}"))
        .collect::<Vec<_>>();
    let mut args = vec![
        "for-each-ref",
        "--format=%(refname) %(objectname) %(symref) %(committerdate:unix)",
        "--",
        selected.unwrap_or("refs/remotes/**/HEAD"),
    ];
    // Keep well below CreateProcess's argument limit. The stdin fallback
    // also covers detached heads and a ref moved during the listing.
    if names.iter().map(|name| name.len() + 1).sum::<usize>() < 12 * 1024 {
        args.extend(names.iter().map(String::as_str));
    }
    let Ok(bytes) = read_git(repo, &args, None) else {
        return if repo.workspace.is_wsl() {
            unknown(
                "Local branch metadata is not supported by this WSL Git.",
                vec![],
            )
        } else {
            unknown("Could not read the default branch.", vec![])
        };
    };
    let mut candidates = BTreeMap::new();
    let mut incomplete = false;
    for record in bytes.split(|b| *b == b'\n').filter(|r| !r.is_empty()) {
        let Ok(line) = std::str::from_utf8(record) else {
            incomplete = true;
            continue;
        };
        let mut fields = line.trim_end_matches('\r').split(' ');
        let (Some(name), Some(commit), Some(target), Some(date)) =
            (fields.next(), fields.next(), fields.next(), fields.next())
        else {
            incomplete = true;
            continue;
        };
        if !oid(commit) {
            continue;
        }
        if let Ok(date) = date.parse() {
            dates.insert(commit.to_owned(), date);
        }
        if selected == Some(name) && target.is_empty() {
            candidates.insert(name.to_owned(), commit.to_owned());
        } else if selected.is_none()
            && name.starts_with("refs/remotes/")
            && name.ends_with("/HEAD")
            && target.starts_with("refs/remotes/")
        {
            candidates.insert(target.to_owned(), commit.to_owned());
        }
    }
    match candidates.len() {
        _ if incomplete => unknown(
            "Could not read all branch references.",
            candidates.into_keys().collect(),
        ),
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
pub enum WorktreeMerged {
    Yes,
    No,
    Unknown,
}

#[derive(Debug, Clone, Copy, Serialize, specta::Type, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub enum WorktreeMergeReason {
    SameCommit,
    Ancestor,
    /// All changes since the common ancestor match, including modes and
    /// deletions. Git does not record whether this was a squash or a rebase.
    EquivalentChanges,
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
    pub merged: WorktreeMerged,
    pub reason: WorktreeMergeReason,
}

impl WorktreeComparison {
    fn unknown(reason: WorktreeMergeReason) -> Self {
        Self {
            divergence: None,
            merged: WorktreeMerged::Unknown,
            reason,
        }
    }
}

pub(in crate::modules::git) fn compare(
    repo: &ResolvedGitDirectory,
    head: Option<&str>,
    default: &WorktreeDefault,
    shallow: bool,
) -> WorktreeComparison {
    use WorktreeMergeReason::*;
    use WorktreeMerged::*;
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
            merged: Yes,
            reason: SameCommit,
        };
    }
    if shallow {
        return WorktreeComparison::unknown(ShallowHistory);
    }
    let Some(counts) = divergence(repo, head, commit) else {
        return WorktreeComparison::unknown(IncompleteHistory);
    };
    let (merged, reason) = if counts.ahead == 0 {
        (Yes, Ancestor)
    } else if counts.behind == 0 {
        (No, BranchOnlyChanges)
    } else {
        equivalence(repo, head, commit).unwrap_or((Unknown, IncompleteHistory))
    };
    WorktreeComparison {
        divergence: Some(counts),
        merged,
        reason,
    }
}

fn divergence(
    repo: &ResolvedGitDirectory,
    head: &str,
    default: &str,
) -> Option<WorktreeDivergence> {
    let bytes = read_git(
        repo,
        &[
            "rev-list",
            "--left-right",
            "--count",
            &format!("{head}...{default}"),
            "--",
        ],
        None,
    )
    .ok()?;
    let (a, b) = std::str::from_utf8(&bytes).ok()?.trim().split_once('\t')?;
    Some(WorktreeDivergence {
        ahead: a.parse().ok()?,
        behind: b.parse().ok()?,
    })
}

// Compare raw tree changes from the same base. Patch IDs can discard whitespace
// and cherry-pick detection alone misses a series squashed into one commit.
fn delta(repo: &ResolvedGitDirectory, base: &str, tip: &str) -> Result<HashMap<Vec<u8>, Vec<u8>>> {
    let bytes = read_git(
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
        None,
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

fn equivalence(
    repo: &ResolvedGitDirectory,
    head: &str,
    default: &str,
) -> Option<(WorktreeMerged, WorktreeMergeReason)> {
    use WorktreeMergeReason::*;
    use WorktreeMerged::*;
    let bytes = read_git(repo, &["merge-base", "--all", head, default], None).ok()?;
    let base = std::str::from_utf8(&bytes).ok()?.trim();
    if !oid(base) {
        return None;
    } // Includes multiple possible merge bases.
    let branch = delta(repo, base, head).ok()?;
    if branch.is_empty() {
        return Some((Unknown, EmptyChange));
    }
    let target = delta(repo, base, default).ok()?;
    if branch
        .iter()
        .all(|(path, change)| target.get(path) == Some(change))
    {
        Some((Yes, EquivalentChanges))
    } else if branch.keys().all(|p| !target.contains_key(p)) {
        Some((No, BranchOnlyChanges))
    } else {
        Some((Unknown, OverlappingChanges))
    }
}
