use serde::{Deserialize, Serialize, Serializer};

pub mod feedback;
mod selection;
pub use selection::HunkPicks;

#[derive(Debug, Clone, Deserialize, PartialEq, Eq, specta::Type)]
#[serde(tag = "kind", rename_all = "camelCase")]
pub enum CheckpointEndpoint {
    Ref {
        name: String,
    },
    /// The working tree. Without `tree` it is snapshotted now; passing the
    /// `tree` an earlier summary returned pins that snapshot, so every file
    /// diff of one review view agrees with its summary and none of them walks
    /// the whole tree again.
    Worktree {
        #[serde(default)]
        tree: Option<String>,
    },
}

#[derive(Debug, Clone, Deserialize, PartialEq, Eq, specta::Type)]
#[serde(tag = "kind", rename_all = "camelCase")]
pub enum GitDiffScope {
    /// HEAD to the working tree, staged and unstaged together, plus untracked.
    Uncommitted,
    /// HEAD to the index.
    Staged,
    /// The index to the working tree, plus untracked.
    Unstaged,
    /// `merge-base(base, head)` to `head`, like `base...head`.
    Range { base: String, head: String },
    /// A commit against its first parent (or the empty tree for a root commit).
    Commit { sha: String },
    /// Two checkpoints, or a checkpoint and the working tree as it is now.
    Checkpoint {
        from: CheckpointEndpoint,
        to: CheckpointEndpoint,
    },
}

/// One side of a diff, as the content fetcher needs to read it.
#[derive(Debug, Clone, Serialize, PartialEq, Eq, specta::Type)]
#[serde(tag = "kind", rename_all = "camelCase")]
pub enum DiffSide {
    Rev {
        id: String,
    },
    Index,
    /// The working tree. `tree` is set when the side was frozen into a tree
    /// object for this request (checkpoint scopes), `None` when it is live.
    Worktree {
        #[serde(skip_serializing_if = "Option::is_none")]
        tree: Option<String>,
    },
}

#[derive(Debug, Clone, Copy, Deserialize, PartialEq, Eq, specta::Type)]
#[serde(rename_all = "camelCase")]
pub enum ApplyMode {
    Stage,
    Unstage,
    Revert,
}

#[derive(Debug, Clone, Deserialize, PartialEq, Eq, specta::Type)]
pub struct HunkSelection {
    pub id: String,
    /// Indices into the hunk's `lines` of the changed lines to take; omitted
    /// takes the whole hunk.
    pub lines: Option<Vec<u32>>,
}

#[derive(Debug, Clone, Deserialize, PartialEq, Eq, specta::Type)]
#[serde(tag = "kind", rename_all = "camelCase")]
pub enum ApplySelection {
    /// The whole file: also the only way to act on added, deleted, renamed,
    /// binary, mode-only, symlink and submodule changes.
    File,
    Hunks {
        items: Vec<HunkSelection>,
    },
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, specta::Type)]
#[serde(rename_all = "camelCase")]
pub enum LineKind {
    Context,
    Add,
    Remove,
}

fn serialize_lossy<S: Serializer>(bytes: &[u8], serializer: S) -> Result<S::Ok, S::Error> {
    serializer.serialize_str(&String::from_utf8_lossy(bytes))
}

/// One line of a hunk. `text` keeps the bytes git printed (a CRLF file keeps
/// its `\r`), minus the leading marker and the line feed; it is only turned
/// into a string at the serialization boundary, so a patch rebuilt from these
/// lines is byte-exact even for files that are not UTF-8.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, specta::Type)]
#[serde(rename_all = "camelCase")]
pub struct DiffLine {
    pub kind: LineKind,
    #[serde(serialize_with = "serialize_lossy")]
    #[specta(type = String)]
    pub text: Vec<u8>,
    pub old_line: Option<u32>,
    pub new_line: Option<u32>,
    /// A "\ No newline at end of file" marker follows this line.
    pub no_newline: bool,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, specta::Type)]
#[serde(rename_all = "camelCase")]
pub struct DiffHunk {
    /// Content-derived and stable for a given hunk of a given diff; the apply
    /// commands re-diff and select by it, so a selection made against an older
    /// diff can never silently land on different lines.
    pub id: String,
    #[serde(serialize_with = "serialize_lossy")]
    #[specta(type = String)]
    pub header: Vec<u8>,
    pub old_start: u32,
    pub old_lines: u32,
    pub new_start: u32,
    pub new_lines: u32,
    pub lines: Vec<DiffLine>,
    pub added: u32,
    pub removed: u32,
}

impl GitDiffScope {
    pub fn allows(&self, mode: ApplyMode) -> bool {
        matches!(
            (mode, self),
            (ApplyMode::Stage, GitDiffScope::Unstaged)
                | (ApplyMode::Unstage, GitDiffScope::Staged)
                | (ApplyMode::Revert, GitDiffScope::Unstaged)
                | (ApplyMode::Revert, GitDiffScope::Uncommitted)
        )
    }
}

fn short_rev(value: &str) -> &str {
    if (40..=64).contains(&value.len()) && value.bytes().all(|byte| byte.is_ascii_hexdigit()) {
        &value[..7]
    } else {
        value
    }
}

impl CheckpointEndpoint {
    fn key(&self) -> &str {
        match self {
            Self::Ref { name } => name,
            Self::Worktree { .. } => "@worktree",
        }
    }

    fn label(&self) -> String {
        let Self::Ref { name } = self else {
            return "working tree".into();
        };
        if let Some((task, turn)) = name
            .strip_prefix("refs/terax/checkpoints/")
            .and_then(|s| s.split_once('/'))
        {
            if !task.is_empty() && !turn.is_empty() && turn.bytes().all(|b| b.is_ascii_digit()) {
                return format!("turn {turn}");
            }
        }
        short_rev(name).into()
    }

    fn pinned(&self, side: &DiffSide) -> Self {
        match (self, side) {
            (Self::Ref { .. }, DiffSide::Rev { id }) if !id.is_empty() => {
                Self::Ref { name: id.clone() }
            }
            (Self::Worktree { .. }, DiffSide::Worktree { tree: Some(tree) })
                if !tree.is_empty() =>
            {
                Self::Worktree {
                    tree: Some(tree.clone()),
                }
            }
            _ => self.clone(),
        }
    }
}

impl GitDiffScope {
    pub fn key(&self) -> String {
        match self {
            Self::Uncommitted => "uncommitted".into(),
            Self::Staged => "staged".into(),
            Self::Unstaged => "unstaged".into(),
            Self::Range { base, head } => format!("range:{base}...{head}"),
            Self::Commit { sha } => format!("commit:{sha}"),
            Self::Checkpoint {
                from: CheckpointEndpoint::Worktree { tree: from },
                to: CheckpointEndpoint::Worktree { tree: to },
            } => format!(
                "snapshots:{}..{}",
                from.as_deref().unwrap_or("@worktree"),
                to.as_deref().unwrap_or("@worktree")
            ),
            Self::Checkpoint { from, to } => format!("checkpoint:{}..{}", from.key(), to.key()),
        }
    }

    pub fn label(&self) -> String {
        match self {
            Self::Uncommitted => "Uncommitted changes".into(),
            Self::Staged => "Staged changes".into(),
            Self::Unstaged => "Unstaged changes".into(),
            Self::Range { base, head } => format!("{} vs {}", short_rev(head), short_rev(base)),
            Self::Commit { sha } => format!("Commit {}", short_rev(sha)),
            Self::Checkpoint {
                from: from @ CheckpointEndpoint::Ref { .. },
                to: CheckpointEndpoint::Worktree { .. },
            } => format!("Since {}", from.label()),
            Self::Checkpoint { from, to } => format!("{} to {}", from.label(), to.label()),
        }
    }

    pub fn is_live(&self) -> bool {
        match self {
            Self::Uncommitted | Self::Staged | Self::Unstaged => true,
            Self::Checkpoint { from, to } => {
                matches!(from, CheckpointEndpoint::Worktree { tree: None })
                    || matches!(to, CheckpointEndpoint::Worktree { tree: None })
            }
            _ => false,
        }
    }

    pub fn frozen(&self, from_side: &DiffSide, to_side: &DiffSide) -> Self {
        match self {
            Self::Checkpoint { from, to } => Self::Checkpoint {
                from: from.pinned(from_side),
                to: to.pinned(to_side),
            },
            _ => self.clone(),
        }
    }
}

impl DiffHunk {
    pub fn changed_lines(&self) -> impl Iterator<Item = usize> + '_ {
        self.lines
            .iter()
            .enumerate()
            .filter_map(|(i, line)| (line.kind != LineKind::Context).then_some(i))
    }

    pub fn allows_line_selection(&self) -> bool {
        !self.lines.iter().any(|line| line.no_newline)
    }
}

#[cfg(test)]
mod tests;
