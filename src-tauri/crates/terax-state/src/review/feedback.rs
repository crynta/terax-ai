//! Caller-owned review state. Inputs come from one authorized, coherent Git read.
//! No staging, persistence, session lookup or delivery happens here.

use super::{CheckpointEndpoint, DiffSide, GitDiffScope};
use serde::Serialize;
use sha2::{Digest, Sha256};

const MAX_TEXT: usize = 1024 * 1024;
const MAX_FIELD: usize = 4096;
const MAX_LINES: u32 = 32;
const MAX_COMMENTS: usize = 32;
const MAX_PAYLOAD: usize = 64 * 1024;

#[derive(Debug, PartialEq, Eq)]
pub enum Issue {
    Invalid,
    Limit,
    Stale,
    Ambiguous,
    /// A unique candidate for confirmation, never an automatic retarget.
    Shifted {
        start: u32,
        end: u32,
    },
}

fn valid(value: &str) -> bool {
    value.len() <= MAX_FIELD
        && !value.trim().is_empty()
        && !value.contains('\u{fffd}')
        && !value.contains(char::is_control)
}

fn oid(value: &str) -> bool {
    matches!(value.len(), 40 | 64)
        && value.bytes().all(|b| b.is_ascii_hexdigit())
        && value.bytes().any(|b| b != b'0')
}

/// Supplied by the caller from the checkout's verified before/after pair.
/// A matching ref name alone does not establish worktree ownership.
#[derive(Clone, Copy)]
pub struct TurnPoint<'a> {
    pub checkout: &'a str,
    pub name: &'a str,
    pub commit: &'a str,
}

#[derive(Clone, PartialEq, Eq)]
pub struct Comparison {
    checkout: String,
    scope: GitDiffScope,
    from: DiffSide,
    to: DiffSide,
}

impl Comparison {
    /// Use the resolved sides of the actual diff, including the merge base of a range.
    pub fn resolve(
        checkout: &str,
        scope: &GitDiffScope,
        from: &DiffSide,
        to: &DiffSide,
        turn: Option<[TurnPoint<'_>; 2]>,
    ) -> Result<Self, Issue> {
        use CheckpointEndpoint::{Ref, Worktree};
        use DiffSide::Rev;
        use GitDiffScope::{Checkpoint, Range, Uncommitted};
        let left = match from {
            Rev { id } => id,
            DiffSide::Worktree { tree: Some(id) } => id,
            _ => return Err(Issue::Invalid),
        };
        if !valid(checkout) || !oid(left) {
            return Err(Issue::Invalid);
        }
        let accepted = match (scope, from, to, turn) {
            (Uncommitted, Rev { .. }, DiffSide::Worktree { tree: None }, None) => true,
            (Range { base, head }, Rev { .. }, Rev { id }, None) => {
                valid(base) && valid(head) && oid(id) && id.len() == left.len()
            }
            (
                Checkpoint {
                    from: baseline,
                    to: Worktree { tree },
                },
                resolved,
                DiffSide::Worktree { tree: Some(pin) },
                None,
            ) => {
                let matches_base = match (baseline, resolved) {
                    (Ref { name }, Rev { .. }) => valid(name) && (!oid(name) || name == left),
                    (Worktree { tree: Some(id) }, DiffSide::Worktree { .. }) => id == left,
                    _ => false,
                };
                matches_base
                    && oid(pin)
                    && pin.len() == left.len()
                    && tree.as_ref().is_none_or(|t| t == pin)
            }
            (
                Checkpoint {
                    from: Ref { name: a },
                    to: Ref { name: b },
                },
                Rev { .. },
                Rev { id },
                Some([before, after]),
            ) => {
                oid(id)
                    && id.len() == left.len()
                    && valid(a)
                    && valid(b)
                    && a != b
                    && a.starts_with("refs/terax/checkpoints/")
                    && b.starts_with("refs/terax/checkpoints/")
                    && before.checkout == checkout
                    && after.checkout == checkout
                    && before.name == a.as_str()
                    && after.name == b.as_str()
                    && before.commit == left.as_str()
                    && after.commit == id.as_str()
            }
            _ => false,
        };
        if !accepted {
            return Err(Issue::Invalid);
        }
        // Keep the current worktree pin in the observation, not in the file's
        // progress key. A change to another path need not invalidate this path.
        let mut scope = scope.clone();
        if let Checkpoint {
            to: Worktree { tree },
            ..
        } = &mut scope
        {
            *tree = None;
        }
        Ok(Self {
            checkout: checkout.into(),
            scope,
            from: from.clone(),
            to: to.clone(),
        })
    }

    fn same_view(&self, other: &Self) -> bool {
        self.checkout == other.checkout
            && self.scope == other.scope
            && self.from == other.from
            && (self.to == other.to || matches!(self.to, DiffSide::Worktree { .. }))
    }

    /// Supply full, lossless text. None means a verified absent side, never
    /// omitted content. For renames, path is the destination and old_path the source.
    pub fn file<'a>(
        &self,
        path: &str,
        old_path: Option<&str>,
        original: Option<&'a str>,
        modified: Option<&'a str>,
    ) -> Result<ReviewFile<'a>, Issue> {
        if !valid(path)
            || original.is_none() && modified.is_none()
            || old_path
                .is_some_and(|p| !valid(p) || p == path || original.is_none() || modified.is_none())
        {
            return Err(Issue::Invalid);
        }
        for text in [original, modified].into_iter().flatten() {
            if text.len() > MAX_TEXT {
                return Err(Issue::Limit);
            }
            // The current Git decoder substitutes this scalar for invalid UTF-8.
            if text.contains(['\0', '\u{fffd}']) {
                return Err(Issue::Invalid);
            }
        }
        let digest = |text: &str| format!("{:x}", Sha256::digest(text.as_bytes()));
        let identity = Identity {
            path: path.into(),
            old_path: old_path.map(str::to_owned),
            original_digest: original.map(digest),
            modified_digest: modified.map(digest),
        };
        Ok(ReviewFile {
            viewed: Reviewed {
                comparison: self.clone(),
                identity,
            },
            original,
            modified,
        })
    }
}

#[derive(Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
struct Identity {
    path: String,
    old_path: Option<String>,
    original_digest: Option<String>,
    modified_digest: Option<String>,
}

impl Identity {
    fn conflicts_with(&self, other: &Self) -> bool {
        // A rename vacates its source on the new side. An addition there
        // has no old side and can coexist with the rename.
        self != other
            && (self.path == other.path
                || (self.original_digest.is_some()
                    && other.original_digest.is_some()
                    && self.old_path.as_ref().unwrap_or(&self.path)
                        == other.old_path.as_ref().unwrap_or(&other.path)))
    }
}

/// Retain this value in memory for the reviewed path. It contains no file text.
#[derive(Clone)]
pub struct Reviewed {
    comparison: Comparison,
    identity: Identity,
}

pub struct ReviewFile<'a> {
    viewed: Reviewed,
    original: Option<&'a str>,
    modified: Option<&'a str>,
}

#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Serialize)]
#[serde(rename_all = "camelCase")]
pub enum Side {
    Old,
    New,
}

pub struct Anchor {
    viewed: Reviewed,
    side: Side,
    start: u32,
    end: u32,
    excerpt: String,
}

impl ReviewFile<'_> {
    pub fn mark_reviewed(&self) -> Reviewed {
        self.viewed.clone()
    }

    pub fn is_reviewed(&self, mark: &Reviewed) -> bool {
        self.viewed.comparison.same_view(&mark.comparison) && self.viewed.identity == mark.identity
    }

    fn text(&self, side: Side) -> Option<&str> {
        match side {
            Side::Old => self.original,
            Side::New => self.modified,
        }
    }

    /// One-based, inclusive Git line numbers on the selected side.
    pub fn anchor(&self, side: Side, start: u32, end: u32) -> Result<Anchor, Issue> {
        if start == 0 || start > end {
            return Err(Issue::Invalid);
        }
        if end - start >= MAX_LINES {
            return Err(Issue::Limit);
        }
        let text = self.text(side).ok_or(Issue::Invalid)?;
        let mut lines = text.split_inclusive('\n').skip((start - 1) as usize);
        let mut excerpt = String::new();
        for _ in start..=end {
            let line = lines.next().ok_or(Issue::Invalid)?;
            if excerpt.len() + line.len() > MAX_FIELD {
                return Err(Issue::Limit);
            }
            excerpt.push_str(line);
        }
        Ok(Anchor {
            viewed: self.mark_reviewed(),
            side,
            start,
            end,
            excerpt,
        })
    }
}

impl Anchor {
    pub fn revalidate(&self, current: &ReviewFile<'_>) -> Result<(), Issue> {
        if current.is_reviewed(&self.viewed) {
            return Ok(());
        }
        let prior = &self.viewed.identity;
        let fresh = &current.viewed.identity;
        if !self.viewed.comparison.same_view(&current.viewed.comparison)
            || prior.path != fresh.path
            || prior.old_path != fresh.old_path
        {
            return Err(Issue::Stale);
        }
        let text = current.text(self.side).ok_or(Issue::Stale)?;
        // Compare whole lines, keeping CRLF and a missing final LF distinct.
        let offset = if self.excerpt.ends_with('\n') {
            let needle = format!("\n{}", self.excerpt);
            let first = if text.starts_with(&self.excerpt) {
                0
            } else {
                text.find(&needle).ok_or(Issue::Stale)? + 1
            };
            // Search from the first line to include overlapping blocks.
            if text[first..].contains(&needle) {
                return Err(Issue::Ambiguous);
            }
            first
        } else {
            let prefix = text.strip_suffix(&self.excerpt).ok_or(Issue::Stale)?;
            if !prefix.is_empty() && !prefix.ends_with('\n') {
                return Err(Issue::Stale);
            }
            prefix.len()
        };
        let start = 1 + text[..offset].bytes().filter(|b| *b == b'\n').count() as u32;
        if start == self.start {
            return Err(Issue::Stale);
        }
        Err(Issue::Shifted {
            start,
            end: start + (self.end - self.start),
        })
    }
}

#[derive(Clone, Copy)]
pub struct Selection<'a> {
    pub anchor: &'a Anchor,
    /// Re-read for this preparation. Do not reuse the original draft's observation.
    pub current: &'a ReviewFile<'a>,
    pub comment: &'a str,
}

#[derive(Debug, PartialEq, Eq)]
pub enum BatchError {
    Invalid,
    Limit,
    At(usize, Issue),
}

#[derive(Serialize)]
struct Comment<'a> {
    #[serde(flatten)]
    file: &'a Identity,
    side: Side,
    start: u32,
    end: u32,
    excerpt: &'a str,
    comment: &'a str,
}

#[derive(Serialize)]
struct Batch<'a> {
    session: &'a str,
    checkout: &'a str,
    scope: String,
    from: &'a DiffSide,
    to: &'a DiffSide,
    comments: Vec<Comment<'a>>,
}

/// Prepare one JSON data document for an explicitly chosen session. The caller
/// retains every draft and must separately authorize any delivery.
pub fn prepare(session: &str, selected: &[Selection<'_>]) -> Result<Vec<u8>, BatchError> {
    if !valid(session) || selected.is_empty() {
        return Err(BatchError::Invalid);
    }
    if selected.len() > MAX_COMMENTS {
        return Err(BatchError::Limit);
    }
    let comparison = &selected[0].current.viewed.comparison;
    let mut comments = Vec::with_capacity(selected.len());
    for (i, item) in selected.iter().enumerate() {
        let anchor = item.anchor;
        if item.comment.len() > MAX_FIELD {
            return Err(BatchError::At(i, Issue::Limit));
        }
        if item.comment.trim().is_empty() {
            return Err(BatchError::At(i, Issue::Invalid));
        }
        anchor
            .revalidate(item.current)
            .map_err(|why| BatchError::At(i, why))?;
        let file = &item.current.viewed.identity;
        if &item.current.viewed.comparison != comparison
            || comments
                .iter()
                .any(|c: &Comment<'_>| c.file.conflicts_with(file))
        {
            return Err(BatchError::At(i, Issue::Stale));
        }
        comments.push(Comment {
            file,
            side: anchor.side,
            start: anchor.start,
            end: anchor.end,
            excerpt: &anchor.excerpt,
            comment: item.comment,
        });
    }
    comments.sort_unstable_by_key(|c| (c.file.path.as_str(), c.side, c.start, c.end, c.comment));
    // Bound the encoded form too: JSON escaping can expand control bytes.
    let mut bytes = vec![0; MAX_PAYLOAD];
    let mut remaining = bytes.as_mut_slice();
    serde_json::to_writer(
        &mut remaining,
        &Batch {
            session,
            checkout: &comparison.checkout,
            scope: comparison.scope.key(),
            from: &comparison.from,
            to: &comparison.to,
            comments,
        },
    )
    .map_err(|_| BatchError::Limit)?;
    let len = MAX_PAYLOAD - remaining.len();
    bytes.truncate(len);
    Ok(bytes)
}
