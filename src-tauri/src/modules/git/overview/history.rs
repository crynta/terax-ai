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

pub(super) const CHECKOUT_CONFIG: &[&str] = &[
    "config",
    "--includes",
    "--name-only",
    "--null",
    "--get-regexp",
    r"^(includeif\..*\.path|extensions\.worktreeconfig)$",
];

#[derive(Clone, PartialEq, Eq)]
pub(super) struct Upstream {
    reference: String,
    pub name: String,
    pub commit: Option<String>,
}

pub(super) struct Branches {
    pub default: WorktreeDefault,
    upstreams: HashMap<String, Upstream>,
}

impl Branches {
    pub fn upstream(
        &self,
        job: &Job,
        repo: &ResolvedGitDirectory,
        branch: Option<&str>,
        checkout_config: bool,
    ) -> Result<Option<Upstream>> {
        let Some(branch) = branch else {
            return Ok(None);
        };
        let tracking = if checkout_config {
            branches(job, repo, None)?.upstreams.remove(branch)
        } else {
            self.upstreams.get(branch).cloned()
        };
        let Some(mut upstream) = tracking else {
            return Ok(None);
        };
        let reference = &upstream.reference;
        if !reference.starts_with("refs/heads/") && !reference.starts_with("refs/remotes/") {
            let invalid = || GitError::Unsupported("Git returned an invalid upstream.");
            if !reference.starts_with("refs/") || !refs::is_plausible_ref_name(reference) {
                return Err(invalid());
            }
            let output = job.git(
                repo,
                &[
                    "for-each-ref",
                    "--count=1",
                    "--format=%(refname) %(objectname)",
                    "--",
                    reference,
                ],
            )?;
            if !output.is_empty() {
                let (name, id) = std::str::from_utf8(&output)
                    .ok()
                    .and_then(|s| s.strip_suffix('\n'))
                    .and_then(|s| s.split_once(' '))
                    .filter(|(_, id)| oid(id))
                    .ok_or_else(invalid)?;
                if name == reference.as_str() {
                    upstream.commit = Some(id.to_owned());
                }
            }
        }
        Ok(Some(upstream))
    }
}

pub(super) fn branches(
    job: &Job,
    repo: &ResolvedGitDirectory,
    selected: Option<&str>,
) -> Result<Branches> {
    let invalid = || GitError::Unsupported("Git returned incomplete branch references.");
    let bytes = job.git(
        repo,
        &[
            "for-each-ref",
            "--format=%(refname) %(objectname) %(symref) %(upstream) %(upstream:short)",
            "--",
            "refs/heads",
            "refs/remotes",
        ],
    )?;
    let text = std::str::from_utf8(&bytes).map_err(|_| invalid())?;
    if !text.is_empty() && !text.ends_with('\n') {
        return Err(invalid());
    }
    let mut commits = HashMap::new();
    let mut upstreams = HashMap::new();
    let mut candidates = BTreeMap::new();
    for line in text.lines() {
        let mut fields = line.split(' ');
        let (Some(name), Some(commit), Some(target), Some(upstream), Some(short), None) = (
            fields.next(),
            fields.next(),
            fields.next(),
            fields.next(),
            fields.next(),
            fields.next(),
        ) else {
            return Err(invalid());
        };
        if !oid(commit) || commits.insert(name, commit).is_some() {
            return Err(invalid());
        }
        if let Some(branch) = name.strip_prefix("refs/heads/") {
            if !upstream.is_empty() {
                upstreams.insert(
                    branch.to_owned(),
                    Upstream {
                        reference: upstream.to_owned(),
                        name: short.to_owned(),
                        commit: None,
                    },
                );
            }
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
    for upstream in upstreams.values_mut() {
        upstream.commit = commits
            .get(upstream.reference.as_str())
            .map(|id| (*id).to_owned());
    }
    let default = match candidates.len() {
        0 => WorktreeDefault::Unknown {
            reason: "No default branch is known locally. Choose a branch.".into(),
            choices: Vec::new(),
        },
        1 => {
            let (reference, commit) = candidates.pop_first().expect("one candidate");
            WorktreeDefault::Known { reference, commit }
        }
        _ => WorktreeDefault::Unknown {
            reason: "Several remote HEADs exist. Choose a branch.".into(),
            choices: candidates.into_keys().collect(),
        },
    };
    Ok(Branches { default, upstreams })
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
