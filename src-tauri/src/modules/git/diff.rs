//! Pure model of a git diff for the review view: unified-patch parsing into
//! hunks, `--raw --numstat -z` parsing into per-file summaries, stable hunk ids
//! and line counting. No I/O; everything is bytes in, structures out, so the
//! callers can be tested against real repositories and this against fixtures.

use serde::Serialize;

pub const BINARY_SNIFF_BYTES: usize = 8000;

pub use terax_state::review::{DiffHunk, DiffLine, LineKind};

/// One file's section of a patch.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct ParsedFileDiff {
    /// Everything before the first hunk (`diff --git`, mode lines, `---`/`+++`).
    pub header: Vec<u8>,
    pub hunks: Vec<DiffHunk>,
    pub binary: bool,
    /// The input ended inside this file's last hunk; that hunk was dropped.
    pub incomplete: bool,
}

impl ParsedFileDiff {
    pub fn added(&self) -> u32 {
        self.hunks.iter().map(|h| h.added).sum()
    }

    pub fn removed(&self) -> u32 {
        self.hunks.iter().map(|h| h.removed).sum()
    }

    pub(super) fn matches_counts(&self, file: &DiffFileSummary) -> bool {
        self.binary == file.binary && self.added() == file.added && self.removed() == file.removed
    }

    pub(super) fn matches_contents(&self, original: &str, modified: &str) -> bool {
        fn comparable((text, newline): (&[u8], bool)) -> (&[u8], bool) {
            if newline {
                (text.strip_suffix(b"\r").unwrap_or(text), true)
            } else {
                (text, false)
            }
        }

        let mut old = lines_of(original.as_bytes()).map(comparable);
        let mut new = lines_of(modified.as_bytes()).map(comparable);
        let (mut i, mut j) = (1, 1);
        for line in self.hunks.iter().flat_map(|h| &h.lines) {
            while line.old_line.is_some_and(|n| n > i) || line.new_line.is_some_and(|n| n > j) {
                let Some(context) = old.next() else {
                    return false;
                };
                if new.next() != Some(context) {
                    return false;
                }
                i += 1;
                j += 1;
            }
            let text = String::from_utf8_lossy(&line.text);
            let expected = Some(comparable((text.as_bytes(), !line.no_newline)));
            if line
                .old_line
                .is_some_and(|n| n != i || old.next() != expected)
                || line
                    .new_line
                    .is_some_and(|n| n != j || new.next() != expected)
            {
                return false;
            }
            i += u32::from(line.old_line.is_some());
            j += u32::from(line.new_line.is_some());
        }
        self.incomplete || old.eq(new)
    }
}

struct HunkHeader {
    old_start: u32,
    old_lines: u32,
    new_start: u32,
    new_lines: u32,
}

fn parse_range(token: &[u8], sigil: u8) -> Option<(u32, u32)> {
    let rest = token.strip_prefix(&[sigil])?;
    let text = std::str::from_utf8(rest).ok()?;
    match text.split_once(',') {
        Some((start, len)) => Some((start.parse().ok()?, len.parse().ok()?)),
        None => Some((text.parse().ok()?, 1)),
    }
}

fn parse_hunk_header(line: &[u8]) -> Option<HunkHeader> {
    let rest = line.strip_prefix(b"@@ ")?;
    let mut tokens = rest.split(|b| *b == b' ');
    let (old_start, old_lines) = parse_range(tokens.next()?, b'-')?;
    let (new_start, new_lines) = parse_range(tokens.next()?, b'+')?;
    (tokens.next()? == b"@@").then_some(HunkHeader {
        old_start,
        old_lines,
        new_start,
        new_lines,
    })
}

fn fnv1a(hash: &mut u64, bytes: &[u8]) {
    for byte in bytes {
        *hash ^= u64::from(*byte);
        *hash = hash.wrapping_mul(0x0000_0100_0000_01b3);
    }
}

const FNV_OFFSET: u64 = 0xcbf2_9ce4_8422_2325;

/// FNV-1a rather than `DefaultHasher`: ids cross the IPC boundary and must not
/// depend on the Rust release that built the binary.
pub fn hunk_id(hunk: &DiffHunk) -> String {
    let mut hash = FNV_OFFSET;
    fnv1a(
        &mut hash,
        format!(
            "{},{},{},{}\n",
            hunk.old_start, hunk.old_lines, hunk.new_start, hunk.new_lines
        )
        .as_bytes(),
    );
    for line in &hunk.lines {
        let marker = match line.kind {
            LineKind::Context => b' ',
            LineKind::Add => b'+',
            LineKind::Remove => b'-',
        };
        fnv1a(&mut hash, &[marker]);
        fnv1a(&mut hash, &line.text);
        fnv1a(&mut hash, if line.no_newline { b"\\\n" } else { b"\n" });
    }
    format!("h{hash:016x}")
}

/// A digest of a whole file diff, for a cheap "has this changed" check.
pub fn fingerprint(hunks: &[DiffHunk]) -> String {
    let mut hash = FNV_OFFSET;
    for hunk in hunks {
        fnv1a(&mut hash, hunk.id.as_bytes());
    }
    format!("f{hash:016x}")
}

fn is_binary_notice(line: &[u8]) -> bool {
    (line.starts_with(b"Binary files ") && line.ends_with(b" differ"))
        || line.starts_with(b"GIT binary patch")
}

fn lines_of(input: &[u8]) -> impl Iterator<Item = (&[u8], bool)> {
    let mut rest = input;
    std::iter::from_fn(move || {
        if rest.is_empty() {
            return None;
        }
        match rest.iter().position(|b| *b == b'\n') {
            Some(at) => {
                let line = &rest[..at];
                rest = &rest[at + 1..];
                Some((line, true))
            }
            None => {
                let line = rest;
                rest = &[];
                Some((line, false))
            }
        }
    })
}

/// Parses unified diff output (one or several files). Hunk bodies are consumed
/// by the line counts in their headers, so content that looks like a header
/// (`--- x`, `@@ ...`) inside a hunk is never misread. A hunk the input ends in
/// the middle of is dropped and reported through `incomplete`.
pub fn parse_unified(input: &[u8]) -> Vec<ParsedFileDiff> {
    let mut files: Vec<ParsedFileDiff> = Vec::new();
    let mut current: Option<ParsedFileDiff> = None;
    let mut iter = lines_of(input).peekable();

    while let Some((line, terminated)) = iter.next() {
        if line.starts_with(b"diff ") {
            if let Some(done) = current.take() {
                files.push(done);
            }
            current = Some(ParsedFileDiff::default());
        }
        let file = current.get_or_insert_with(ParsedFileDiff::default);

        let Some(header) = terminated.then(|| parse_hunk_header(line)).flatten() else {
            if is_binary_notice(line) {
                file.binary = true;
            }
            if file.hunks.is_empty() {
                file.header.extend_from_slice(line);
                if terminated {
                    file.header.push(b'\n');
                }
            }
            continue;
        };

        let mut remaining_old = header.old_lines;
        let mut remaining_new = header.new_lines;
        let mut old_cursor = header.old_start;
        let mut new_cursor = header.new_start;
        let mut lines: Vec<DiffLine> = Vec::new();
        let mut complete = true;

        loop {
            let counted = remaining_old > 0 || remaining_new > 0;
            let marker_follows =
                matches!(iter.peek(), Some((next, true)) if next.first() == Some(&b'\\'));
            if !counted && !marker_follows {
                break;
            }
            let Some((body, body_terminated)) = iter.next() else {
                complete = !counted;
                break;
            };
            if !body_terminated {
                complete = false;
                break;
            }
            match body.first() {
                Some(b'\\') => {
                    if let Some(last) = lines.last_mut() {
                        last.no_newline = true;
                    }
                }
                Some(b'+') if remaining_new > 0 => {
                    lines.push(DiffLine {
                        kind: LineKind::Add,
                        text: body[1..].to_vec(),
                        old_line: None,
                        new_line: Some(new_cursor),
                        no_newline: false,
                    });
                    new_cursor += 1;
                    remaining_new -= 1;
                }
                Some(b'-') if remaining_old > 0 => {
                    lines.push(DiffLine {
                        kind: LineKind::Remove,
                        text: body[1..].to_vec(),
                        old_line: Some(old_cursor),
                        new_line: None,
                        no_newline: false,
                    });
                    old_cursor += 1;
                    remaining_old -= 1;
                }
                Some(b' ') | None if remaining_old > 0 && remaining_new > 0 => {
                    lines.push(DiffLine {
                        kind: LineKind::Context,
                        text: body.get(1..).unwrap_or_default().to_vec(),
                        old_line: Some(old_cursor),
                        new_line: Some(new_cursor),
                        no_newline: false,
                    });
                    old_cursor += 1;
                    new_cursor += 1;
                    remaining_old -= 1;
                    remaining_new -= 1;
                }
                _ => {
                    complete = false;
                    break;
                }
            }
        }

        if !complete || remaining_old > 0 || remaining_new > 0 {
            file.incomplete = true;
            continue;
        }

        let added = lines.iter().filter(|l| l.kind == LineKind::Add).count() as u32;
        let removed = lines.iter().filter(|l| l.kind == LineKind::Remove).count() as u32;
        let mut hunk = DiffHunk {
            id: String::new(),
            header: line.to_vec(),
            old_start: header.old_start,
            old_lines: header.old_lines,
            new_start: header.new_start,
            new_lines: header.new_lines,
            lines,
            added,
            removed,
        };
        hunk.id = hunk_id(&hunk);
        file.hunks.push(hunk);
    }
    if let Some(done) = current.take() {
        files.push(done);
    }
    files
}

/// A one-hunk diff that adds `content` to an empty file: what an untracked file
/// looks like to the review view. The file is cut at `max_lines`, reported as
/// `true` in the second slot, so a huge file cannot flood the IPC channel.
pub fn synthesize_added_file(content: &[u8], max_lines: usize) -> (ParsedFileDiff, bool) {
    if content.is_empty() {
        return (ParsedFileDiff::default(), false);
    }
    let mut lines: Vec<DiffLine> = Vec::new();
    let mut truncated = false;
    for (index, (text, terminated)) in lines_of(content).enumerate() {
        if index >= max_lines {
            truncated = true;
            break;
        }
        lines.push(DiffLine {
            kind: LineKind::Add,
            text: text.to_vec(),
            old_line: None,
            new_line: Some(index as u32 + 1),
            no_newline: !terminated,
        });
    }
    let count = lines.len() as u32;
    let mut hunk = DiffHunk {
        id: String::new(),
        header: format!("@@ -0,0 +1,{count} @@").into_bytes(),
        old_start: 0,
        old_lines: 0,
        new_start: 1,
        new_lines: count,
        lines,
        added: count,
        removed: 0,
    };
    hunk.id = hunk_id(&hunk);
    (
        ParsedFileDiff {
            header: Vec::new(),
            hunks: vec![hunk],
            binary: false,
            incomplete: false,
        },
        truncated,
    )
}

pub fn looks_binary(content: &[u8]) -> bool {
    content[..content.len().min(BINARY_SNIFF_BYTES)].contains(&0)
}

/// Line count the way `git diff --numstat` would report an all-added file.
pub fn count_lines(content: &[u8]) -> u32 {
    let newlines = content.iter().filter(|b| **b == b'\n').count() as u32;
    match content.last() {
        None | Some(b'\n') => newlines,
        Some(_) => newlines + 1,
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, specta::Type)]
#[serde(rename_all = "camelCase")]
pub enum FileStatus {
    Added,
    Modified,
    Deleted,
    Renamed,
    Copied,
    TypeChanged,
    Unmerged,
    Untracked,
}

impl FileStatus {
    pub(super) fn allows_hunks(self, binary: bool, submodule: bool, symlink: bool) -> bool {
        self == Self::Modified && !binary && !submodule && !symlink
    }

    fn from_raw(letter: u8) -> Option<Self> {
        Some(match letter {
            b'A' => Self::Added,
            b'M' => Self::Modified,
            b'D' => Self::Deleted,
            b'R' => Self::Renamed,
            b'C' => Self::Copied,
            b'T' => Self::TypeChanged,
            b'U' => Self::Unmerged,
            _ => return None,
        })
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, specta::Type)]
#[serde(rename_all = "camelCase")]
pub struct DiffFileSummary {
    pub path: String,
    pub old_path: Option<String>,
    pub status: FileStatus,
    pub added: u32,
    pub removed: u32,
    pub binary: bool,
    pub submodule: bool,
    pub symlink: bool,
    /// Line counts were not computed (untracked file over its budget).
    pub approximate: bool,
}

pub(super) const MODE_SUBMODULE: &str = "160000";
const MODE_SYMLINK: &str = "120000";

fn text(bytes: &[u8]) -> String {
    String::from_utf8_lossy(bytes).into_owned()
}

struct RawRecord {
    status: FileStatus,
    path: String,
    old_path: Option<String>,
    submodule: bool,
    symlink: bool,
    stat_candidate: bool,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Listing {
    Raw,
    Review,
    CompleteWorktree,
}

/// The object ids of both sides of every file in a raw listing, by new path.
pub struct DiffSideIds(std::collections::HashMap<String, (String, String)>);

impl DiffSideIds {
    pub fn parse(input: &[u8]) -> Self {
        let mut found = std::collections::HashMap::new();
        let mut tokens = input.split(|b| *b == 0);
        while let Some(header) = tokens.next().and_then(|t| t.strip_prefix(b":")) {
            let header = String::from_utf8_lossy(header);
            let fields: Vec<&str> = header.split(' ').collect();
            let [_, _, before, after, status] = fields[..] else {
                break;
            };
            let mut path = tokens.next().map(text).unwrap_or_default();
            if status.starts_with(['R', 'C']) {
                path = tokens.next().map(text).unwrap_or_default();
            }
            found.insert(path, (before.to_string(), after.to_string()));
        }
        Self(found)
    }

    pub fn take(&mut self, path: &str) -> (String, String) {
        self.0.remove(path).unwrap_or_default()
    }
}

/// Parses `git diff --raw --numstat -z` output: the raw block (one
/// `:mode mode sha sha status` token followed by one path, or two for renames
/// and copies) comes first, then the numstat block (`added\tremoved\tpath`, or
/// `added\tremoved\t` followed by two path tokens for renames). Records are
/// matched by new path, so the order of the two blocks never matters.
pub fn parse_raw_numstat_z(input: &[u8]) -> Vec<DiffFileSummary> {
    parse_numstat(input, Listing::Raw).0
}

pub(super) fn review_listing(
    input: &[u8],
    complete_worktree: bool,
) -> (Vec<DiffFileSummary>, bool) {
    let cut = !input.is_empty() && !input.ends_with(&[0]);
    let complete = input
        .iter()
        .rposition(|b| *b == 0)
        .map_or(&[][..], |end| &input[..end]);
    let listing = if complete_worktree && !cut {
        Listing::CompleteWorktree
    } else {
        Listing::Review
    };
    let (files, malformed) = parse_numstat(complete, listing);
    (files, cut || malformed)
}

fn parse_numstat(input: &[u8], listing: Listing) -> (Vec<DiffFileSummary>, bool) {
    let review = listing != Listing::Raw;
    let mut malformed = false;
    let mut tokens = input.split(|b| *b == 0).peekable();
    let mut records: Vec<RawRecord> = Vec::new();
    let mut conflicts = std::collections::HashSet::new();

    while let Some(token) = tokens.peek().copied() {
        if token.first() != Some(&b':') {
            break;
        }
        tokens.next();
        let header = String::from_utf8_lossy(token);
        let mut fields = header[1..].split(' ');
        let old_mode = fields.next().unwrap_or("");
        let new_mode = fields.next().unwrap_or("");
        let old_id = fields.next().unwrap_or("");
        let new_id = fields.next().unwrap_or("");
        let status_field = header.rsplit(' ').next().unwrap_or("");
        let letter = status_field.bytes().next().unwrap_or(b'?');
        let Some(status) = FileStatus::from_raw(letter) else {
            // An unknown status still consumes one path so the stream stays aligned.
            malformed = true;
            tokens.next();
            continue;
        };
        let two_paths = matches!(status, FileStatus::Renamed | FileStatus::Copied);
        let first = tokens.next().map(text).unwrap_or_default();
        let (old_path, path) = if two_paths {
            (Some(first), tokens.next().map(text).unwrap_or_default())
        } else {
            (None, first)
        };
        if review && (path.is_empty() || old_path.as_deref() == Some("")) {
            malformed = true;
            break;
        }
        let stat_candidate = listing == Listing::CompleteWorktree
            && status_field == "M"
            && old_mode == new_mode
            && matches!(old_mode, "100644" | "100755" | MODE_SYMLINK)
            && old_id.bytes().any(|b| b != b'0')
            && old_id.bytes().all(|b| b.is_ascii_hexdigit())
            && !new_id.is_empty()
            && new_id.bytes().all(|b| b == b'0');
        if review
            && matches!(
                status,
                FileStatus::Modified | FileStatus::Deleted | FileStatus::TypeChanged
            )
            && records
                .last()
                .is_some_and(|r| r.status == FileStatus::Unmerged && r.path == path)
        {
            // A stat-only M has no second numstat. Keep the U count unless
            // the working bytes actually produced their own count.
            if !stat_candidate {
                conflicts.insert(path);
            }
            continue;
        }
        records.push(RawRecord {
            status,
            path,
            old_path,
            submodule: old_mode == MODE_SUBMODULE || new_mode == MODE_SUBMODULE,
            symlink: old_mode == MODE_SYMLINK || new_mode == MODE_SYMLINK,
            stat_candidate,
        });
    }

    malformed |= !input.is_empty() && records.is_empty();
    let mut counts = std::collections::HashMap::new();
    while let Some(token) = tokens.next() {
        if token.is_empty() {
            continue;
        }
        let mut cols = token.splitn(3, |b| *b == b'\t');
        let added = cols.next().unwrap_or_default();
        let removed = cols.next().unwrap_or_default();
        let inline_path = cols.next().unwrap_or_default();
        let parse = |col: &[u8]| -> Option<u32> { std::str::from_utf8(col).ok()?.parse().ok() };
        let path = if inline_path.is_empty() {
            tokens.next();
            tokens.next().map(text).unwrap_or_default()
        } else {
            text(inline_path)
        };
        let pair = (parse(added), parse(removed));
        if review {
            if conflicts.remove(&path) {
                continue;
            }
            if path.is_empty()
                || (pair.0.is_none() || pair.1.is_none()) && (added != b"-" || removed != b"-")
            {
                malformed = true;
                continue;
            }
        }
        counts.insert(path, pair);
    }

    // With index refresh off, Git can emit a raw M before comparing the bytes.
    // Only a complete worktree listing can omit its matching numstat as clean.
    let files = records
        .into_iter()
        .filter_map(|record| {
            let known = if review {
                counts.remove(&record.path)
            } else {
                counts.get(&record.path).copied()
            };
            if record.stat_candidate && known.is_none() && !malformed {
                return None;
            }
            let (added, removed) = known.unwrap_or((Some(0), Some(0)));
            let binary = known.is_some_and(|(a, r)| a.is_none() && r.is_none());
            Some(DiffFileSummary {
                path: record.path,
                old_path: record.old_path,
                status: record.status,
                added: added.unwrap_or(0),
                removed: removed.unwrap_or(0),
                binary,
                submodule: record.submodule,
                symlink: record.symlink,
                approximate: known.is_none(),
            })
        })
        .collect();
    (files, malformed || !counts.is_empty())
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, specta::Type)]
#[serde(rename_all = "camelCase")]
pub struct DiffTotals {
    pub files: u32,
    pub added: u32,
    pub removed: u32,
    pub binary: u32,
}

pub fn totals(files: &[DiffFileSummary]) -> DiffTotals {
    files.iter().fold(DiffTotals::default(), |mut acc, file| {
        acc.files += 1;
        acc.added += file.added;
        acc.removed += file.removed;
        acc.binary += u32::from(file.binary);
        acc
    })
}

/// Decodes a git C-quoted name (`"a\tb\303\251"`); an unquoted name is returned
/// as is.
pub fn unquote_c_style(raw: &[u8]) -> Vec<u8> {
    let Some(inner) = raw
        .strip_prefix(b"\"")
        .and_then(|rest| rest.strip_suffix(b"\""))
    else {
        return raw.to_vec();
    };
    let mut out = Vec::with_capacity(inner.len());
    let mut bytes = inner.iter().copied().peekable();
    while let Some(byte) = bytes.next() {
        if byte != b'\\' {
            out.push(byte);
            continue;
        }
        match bytes.next() {
            Some(b'n') => out.push(b'\n'),
            Some(b't') => out.push(b'\t'),
            Some(b'r') => out.push(b'\r'),
            Some(b'a') => out.push(7),
            Some(b'b') => out.push(8),
            Some(b'f') => out.push(12),
            Some(b'v') => out.push(11),
            Some(digit @ b'0'..=b'3') => {
                let mut value = u32::from(digit - b'0');
                for _ in 0..2 {
                    match bytes.peek() {
                        Some(next @ b'0'..=b'7') => {
                            value = value * 8 + u32::from(next - b'0');
                            bytes.next();
                        }
                        _ => break,
                    }
                }
                out.push(value as u8);
            }
            Some(other) => out.push(other),
            None => out.push(b'\\'),
        }
    }
    out
}

fn strip_side_prefix(name: &[u8], side: u8) -> Option<String> {
    let name = unquote_c_style(name);
    if name == b"/dev/null" {
        return None;
    }
    let rest = name.strip_prefix(&[side, b'/']).unwrap_or(&name);
    Some(String::from_utf8_lossy(rest).into_owned())
}

/// `(old, new)` paths a file section names in its header (`None` on the side
/// that does not exist: `/dev/null`, or no line at all).
pub fn header_paths(header: &[u8]) -> (Option<String>, Option<String>) {
    let mut old: Option<String> = None;
    let mut new: Option<String> = None;
    for line in header.split(|b| *b == b'\n') {
        if let Some(name) = line.strip_prefix(b"rename from ") {
            old = Some(String::from_utf8_lossy(&unquote_c_style(name)).into_owned());
        } else if let Some(name) = line.strip_prefix(b"rename to ") {
            new = Some(String::from_utf8_lossy(&unquote_c_style(name)).into_owned());
        } else if let Some(name) = line.strip_prefix(b"copy from ") {
            old = Some(String::from_utf8_lossy(&unquote_c_style(name)).into_owned());
        } else if let Some(name) = line.strip_prefix(b"copy to ") {
            new = Some(String::from_utf8_lossy(&unquote_c_style(name)).into_owned());
        } else if let Some(name) = line.strip_prefix(b"--- ") {
            let name = name.split(|b| *b == b'\t').next().unwrap_or(name);
            old = strip_side_prefix(name, b'a');
        } else if let Some(name) = line.strip_prefix(b"+++ ") {
            let name = name.split(|b| *b == b'\t').next().unwrap_or(name);
            new = strip_side_prefix(name, b'b');
        }
    }
    (old, new)
}

/// The section of a multi-file patch that belongs to `path` (its new name, or
/// its old name when it was deleted). A section that names neither is never
/// taken for it: the caller gets an empty diff instead of another file's hunks.
pub fn select_section(sections: Vec<ParsedFileDiff>, path: &str) -> ParsedFileDiff {
    let mut fallback: Option<ParsedFileDiff> = None;
    for section in sections {
        let (old, new) = header_paths(&section.header);
        if new.as_deref() == Some(path) {
            return section;
        }
        if new.is_none() && old.as_deref() == Some(path) && fallback.is_none() {
            fallback = Some(section);
        }
    }
    fallback.unwrap_or_default()
}

/// Keeps leading hunks while their lines fit in `max_lines`, so one rewritten
/// file cannot turn into a multi-megabyte IPC response. A first hunk that alone
/// is over the cap is cut to it. Returns whether anything was dropped.
pub fn cap_lines(hunks: &mut Vec<DiffHunk>, max_lines: usize) -> bool {
    let mut total = 0usize;
    let mut keep = 0usize;
    for hunk in hunks.iter() {
        if total + hunk.lines.len() > max_lines {
            break;
        }
        total += hunk.lines.len();
        keep += 1;
    }
    if keep == hunks.len() {
        return false;
    }
    hunks.truncate(keep.max(1));
    if keep == 0 {
        if let Some(first) = hunks.first_mut() {
            first.lines.truncate(max_lines);
        }
    }
    true
}

#[cfg(test)]
#[path = "tests/diff.rs"]
mod tests;
