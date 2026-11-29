//! Builds the patch that stages, unstages or reverts a chosen subset of a
//! file's hunks (or of the changed lines inside a hunk). Pure: the structured
//! hunks from `diff.rs` go in, patch bytes for `git apply` come out.
//!
//! The patch is always written in the direction of the diff it was selected
//! from (old -> new). To undo changes the caller passes `--reverse` to git and
//! asks for `Anchor::New`, because then the file being patched is the *new*
//! side and the positions in the patch must be positions in it.

use std::collections::BTreeSet;
use std::fmt;

use crate::modules::git::diff::{DiffHunk, DiffLine, LineKind};

/// Which side of the original diff the file being patched is on.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Anchor {
    /// Applying the selected changes forward: the file is in the old state.
    Old,
    /// Undoing the selected changes (`git apply --reverse`): the file is in the
    /// new state.
    New,
}

pub struct HunkPick<'a> {
    pub hunk: &'a DiffHunk,
    /// Indices into `hunk.lines` of the changed lines to take. `None` takes
    /// the whole hunk.
    pub lines: Option<&'a BTreeSet<usize>>,
}

#[derive(Debug, PartialEq, Eq)]
pub enum PatchError {
    /// Nothing selected would change anything.
    Empty,
    /// A line index is out of range or points at a context line.
    BadLineSelection { hunk: String, index: usize },
    /// Partial selection inside a hunk that touches the end-of-file newline.
    NoNewlineHunk { hunk: String },
    /// Two picks refer to the same or overlapping hunks, or are out of order.
    Unordered,
}

impl fmt::Display for PatchError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            PatchError::Empty => write!(f, "the selection contains no changes"),
            PatchError::BadLineSelection { hunk, index } => {
                write!(f, "line {index} of hunk {hunk} is not a changed line")
            }
            PatchError::NoNewlineHunk { hunk } => write!(
                f,
                "hunk {hunk} touches the end-of-file newline; select the whole hunk"
            ),
            PatchError::Unordered => write!(f, "hunks must be distinct and in file order"),
        }
    }
}

/// C-style quoting for a path inside a patch header, only where git requires it.
pub fn quote_path(path: &str) -> String {
    let needs = path
        .bytes()
        .any(|b| b == b'"' || b == b'\\' || b < 0x20 || b == 0x7f);
    if !needs {
        return path.to_string();
    }
    let mut out = String::with_capacity(path.len() + 2);
    out.push('"');
    for ch in path.chars() {
        match ch {
            '"' => out.push_str("\\\""),
            '\\' => out.push_str("\\\\"),
            '\n' => out.push_str("\\n"),
            '\t' => out.push_str("\\t"),
            '\r' => out.push_str("\\r"),
            c if (c as u32) < 0x20 || c as u32 == 0x7f => {
                out.push_str(&format!("\\{:03o}", c as u32));
            }
            c => out.push(c),
        }
    }
    out.push('"');
    out
}

fn marker(kind: LineKind) -> u8 {
    match kind {
        LineKind::Context => b' ',
        LineKind::Add => b'+',
        LineKind::Remove => b'-',
    }
}

struct Rendered {
    lines: Vec<(LineKind, DiffLine)>,
    old_len: u32,
    new_len: u32,
}

/// Applies the line-selection rules. With `Anchor::Old` an unselected addition
/// is left out and an unselected removal stays as context; with `Anchor::New`
/// it is the other way round, because the unselected side already exists in
/// the file being patched.
fn render(pick: &HunkPick<'_>, anchor: Anchor) -> Result<Option<Rendered>, PatchError> {
    let hunk = pick.hunk;
    let mut lines: Vec<(LineKind, DiffLine)> = Vec::with_capacity(hunk.lines.len());

    if let Some(selected) = pick.lines {
        for &index in selected {
            match hunk.lines.get(index) {
                Some(line) if line.kind != LineKind::Context => {}
                _ => {
                    return Err(PatchError::BadLineSelection {
                        hunk: hunk.id.clone(),
                        index,
                    })
                }
            }
        }
        let partial = hunk
            .lines
            .iter()
            .enumerate()
            .any(|(i, l)| l.kind != LineKind::Context && !selected.contains(&i));
        if partial && !hunk.allows_line_selection() {
            return Err(PatchError::NoNewlineHunk {
                hunk: hunk.id.clone(),
            });
        }
    }

    for (index, line) in hunk.lines.iter().enumerate() {
        let taken = match (pick.lines, line.kind) {
            (_, LineKind::Context) => true,
            (None, _) => true,
            (Some(selected), _) => selected.contains(&index),
        };
        let kind = match (taken, line.kind, anchor) {
            (true, kind, _) => Some(kind),
            (false, LineKind::Remove, Anchor::Old) => Some(LineKind::Context),
            (false, LineKind::Add, Anchor::New) => Some(LineKind::Context),
            (false, _, _) => None,
        };
        if let Some(kind) = kind {
            lines.push((kind, line.clone()));
        }
    }

    if !lines.iter().any(|(kind, _)| *kind != LineKind::Context) {
        return Ok(None);
    }
    let old_len = lines.iter().filter(|(k, _)| *k != LineKind::Add).count() as u32;
    let new_len = lines.iter().filter(|(k, _)| *k != LineKind::Remove).count() as u32;
    Ok(Some(Rendered {
        lines,
        old_len,
        new_len,
    }))
}

/// Git writes the line *before* the range when the range is empty.
fn start_field(first: u32, len: u32) -> u32 {
    if len == 0 {
        first.saturating_sub(1)
    } else {
        first
    }
}

fn first_line(start: u32, len: u32) -> u32 {
    if len == 0 {
        start + 1
    } else {
        start
    }
}

fn range(start: u32, len: u32) -> String {
    if len == 1 {
        start.to_string()
    } else {
        format!("{start},{len}")
    }
}

/// The patch for `picks` (in file order) against `path`. The header is written
/// from scratch rather than copied from git's: a copied one would carry mode or
/// rename lines that must not apply when only part of a file is selected.
pub fn build_patch(
    path: &str,
    picks: &[HunkPick<'_>],
    anchor: Anchor,
) -> Result<Vec<u8>, PatchError> {
    let mut last_end: Option<u32> = None;
    for pick in picks {
        let start = pick.hunk.old_start;
        if last_end.is_some_and(|end| start < end) {
            return Err(PatchError::Unordered);
        }
        last_end = Some(start + pick.hunk.old_lines);
    }

    let quoted_a = quote_path(&format!("a/{path}"));
    let quoted_b = quote_path(&format!("b/{path}"));
    let mut out: Vec<u8> = Vec::new();
    out.extend_from_slice(format!("diff --git {quoted_a} {quoted_b}\n").as_bytes());
    out.extend_from_slice(format!("--- {quoted_a}\n+++ {quoted_b}\n").as_bytes());

    // Net growth of the file contributed by the hunks already written; the
    // anchored side keeps the original positions, the other side is shifted.
    let mut shift: i64 = 0;
    let mut wrote_any = false;
    for pick in picks {
        let Some(rendered) = render(pick, anchor)? else {
            continue;
        };
        let hunk = pick.hunk;
        let (old_first, new_first) = match anchor {
            Anchor::Old => {
                let old_first = first_line(hunk.old_start, hunk.old_lines);
                (old_first as i64, old_first as i64 + shift)
            }
            Anchor::New => {
                let new_first = first_line(hunk.new_start, hunk.new_lines);
                (new_first as i64 - shift, new_first as i64)
            }
        };
        let old_first = old_first.max(0) as u32;
        let new_first = new_first.max(0) as u32;
        let old_field = start_field(old_first, rendered.old_len);
        let new_field = start_field(new_first, rendered.new_len);
        out.extend_from_slice(
            format!(
                "@@ -{} +{} @@\n",
                range(old_field, rendered.old_len),
                range(new_field, rendered.new_len)
            )
            .as_bytes(),
        );
        for (kind, line) in &rendered.lines {
            out.push(marker(*kind));
            out.extend_from_slice(&line.text);
            out.push(b'\n');
            if line.no_newline {
                out.extend_from_slice(b"\\ No newline at end of file\n");
            }
        }
        shift += i64::from(rendered.new_len) - i64::from(rendered.old_len);
        wrote_any = true;
    }

    if !wrote_any {
        return Err(PatchError::Empty);
    }
    Ok(out)
}

#[cfg(test)]
#[path = "tests/patch.rs"]
mod tests;
