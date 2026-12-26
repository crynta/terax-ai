//! The files of a pull request, read from GitHub and never checked out.

use serde::Deserialize;

use super::gh::{parse, strings};
use super::*;
use crate::modules::fs::supersede::Ticket;
use crate::modules::git::diff::{
    cap_lines, header_paths, parse_unified, unquote_c_style, DiffFileSummary, FileStatus,
    ParsedFileDiff,
};
use crate::modules::git::review::MAX_DIFF_LINES;
use crate::modules::git::review_page::{FilePatch, PageFile};

const PAGE: usize = 100;
const PAGES: usize = 3;
/// Lines sent to the page for one pull request. The files are still listed.
const ALL_LINES: usize = 60_000;
const NONE: &str = "0000000";

fn is_object(id: &str) -> bool {
    matches!(id.len(), 40 | 64) && id.bytes().all(|b| b.is_ascii_hexdigit())
}

/// `diff --git a/x b/x`. Only a rename has two names here, and it also says
/// them on lines of their own.
fn first_line_path(header: &[u8]) -> Option<String> {
    let line = header.split(|b| *b == b'\n').next()?;
    let names = line.strip_prefix(b"diff --git ")?;
    let half = names.len().checked_sub(1)? / 2;
    let (name, rest) = (&names[..half], &names[half..]);
    if rest.first() != Some(&b' ') {
        return None;
    }
    let name = unquote_c_style(name);
    Some(String::from_utf8_lossy(name.strip_prefix(b"a/")?).into_owned())
}

fn section(parsed: ParsedFileDiff) -> Option<(PageFile, FilePatch)> {
    let (old, new) = header_paths(&parsed.header);
    let path = new
        .clone()
        .or_else(|| old.clone())
        .or_else(|| first_line_path(&parsed.header))?;
    let mut status = FileStatus::Modified;
    let (mut before, mut after) = (NONE.to_owned(), NONE.to_owned());
    let mut modes: Vec<String> = Vec::new();
    for line in String::from_utf8_lossy(&parsed.header).lines() {
        if let Some(ids) = line.strip_prefix("index ") {
            let mut parts = ids.split(' ');
            if let Some((a, b)) = parts.next().and_then(|ids| ids.split_once("..")) {
                (before, after) = (a.to_owned(), b.to_owned());
            }
            modes.extend(parts.next().map(str::to_owned));
        } else if let Some(mode) = line.strip_prefix("new file mode ") {
            status = FileStatus::Added;
            modes.push(mode.to_owned());
        } else if let Some(mode) = line.strip_prefix("deleted file mode ") {
            status = FileStatus::Deleted;
            modes.push(mode.to_owned());
        } else if line.starts_with("rename from ") {
            status = FileStatus::Renamed;
        } else if line.starts_with("copy from ") {
            status = FileStatus::Copied;
        } else if let Some(mode) = line
            .strip_prefix("old mode ")
            .or_else(|| line.strip_prefix("new mode "))
        {
            modes.push(mode.to_owned());
        }
    }
    let moved = matches!(status, FileStatus::Renamed | FileStatus::Copied);
    let summary = DiffFileSummary {
        old_path: old.filter(|old| moved && *old != path),
        path,
        status,
        added: parsed.added(),
        removed: parsed.removed(),
        binary: parsed.binary,
        submodule: modes.iter().any(|mode| mode == "160000"),
        symlink: modes.iter().any(|mode| mode == "120000"),
        approximate: false,
    };
    Some(entry(summary, before, after, parsed))
}

fn entry(
    summary: DiffFileSummary,
    before: String,
    after: String,
    parsed: ParsedFileDiff,
) -> (PageFile, FilePatch) {
    let mut hunks = parsed.hunks;
    let capped = cap_lines(&mut hunks, MAX_DIFF_LINES);
    let patch = FilePatch {
        path: summary.path.clone(),
        hunks,
        truncated: parsed.incomplete || capped,
    };
    let file = PageFile {
        summary,
        before,
        after,
        conflict: false,
    };
    (file, patch)
}

pub(super) fn read_diff(bytes: &[u8]) -> GithubFiles {
    collect(parse_unified(bytes).into_iter().filter_map(section), false)
}

fn collect(entries: impl Iterator<Item = (PageFile, FilePatch)>, truncated: bool) -> GithubFiles {
    let mut left = ALL_LINES;
    let (files, patches) = entries
        .map(|(file, mut patch)| {
            let lines: usize = patch.hunks.iter().map(|hunk| hunk.lines.len()).sum();
            if lines > left {
                patch.hunks.clear();
                patch.truncated = true;
            } else {
                left -= lines;
            }
            (file, patch)
        })
        .unzip();
    GithubFiles {
        files,
        patches,
        truncated,
    }
}

/// A file as the list of a pull request names it.
#[derive(Deserialize)]
struct Listed {
    filename: String,
    previous_filename: Option<String>,
    status: String,
    additions: u32,
    deletions: u32,
    sha: Option<String>,
    patch: Option<String>,
}

fn listed(file: Listed) -> (PageFile, FilePatch) {
    let status = match file.status.as_str() {
        "added" => FileStatus::Added,
        "removed" => FileStatus::Deleted,
        "renamed" => FileStatus::Renamed,
        "copied" => FileStatus::Copied,
        _ => FileStatus::Modified,
    };
    let parsed = file
        .patch
        .as_deref()
        .and_then(|patch| {
            parse_unified(format!("diff --git a/x b/x\n{patch}\n").as_bytes())
                .into_iter()
                .next()
        })
        .unwrap_or_default();
    let changed = file.additions + file.deletions > 0;
    let missing = file.patch.is_none() && changed;
    let sha = file.sha.unwrap_or_else(|| NONE.into());
    let (before, after) = match status {
        FileStatus::Added => (NONE.into(), sha),
        FileStatus::Deleted => (sha, NONE.into()),
        _ if changed => (NONE.into(), sha),
        _ => (sha.clone(), sha),
    };
    let moved = matches!(status, FileStatus::Renamed | FileStatus::Copied);
    let summary = DiffFileSummary {
        path: file.filename,
        old_path: file.previous_filename.filter(|_| moved),
        status,
        added: file.additions,
        removed: file.deletions,
        // GitHub counts no lines in a file that is not text.
        binary: file.patch.is_none() && !changed && !moved,
        submodule: false,
        symlink: false,
        approximate: false,
    };
    let (file, mut patch) = entry(summary, before, after, parsed);
    patch.truncated |= missing;
    (file, patch)
}

impl Github {
    /// Both sides are commits, so the answer is the one that was asked for
    /// even when somebody pushes at the same time.
    pub fn files(
        &self,
        repo: &GithubRepo,
        number: u32,
        base: &str,
        head: &str,
        ticket: Option<&Ticket>,
    ) -> Result<GithubFiles> {
        self.admit(repo)?;
        if !is_object(base) || !is_object(head) {
            return Err(GithubProblem::NotFound);
        }
        let place = format!("repos/{}/{}", repo.owner, repo.name);
        let mut args = strings(["api", "--hostname", &repo.host, "-H"]);
        args.push("Accept: application/vnd.github.diff".into());
        args.push(format!("{place}/compare/{base}...{head}"));
        match self.run(&repo.host, None, &args, ticket) {
            Ok(answer) if !answer.cut => return Ok(read_diff(&answer.bytes)),
            // Too large for one answer, or the two share no history.
            Ok(_) | Err(GithubProblem::NotFound | GithubProblem::Failed { .. }) => {}
            Err(problem) => return Err(problem),
        }

        let mut all: Vec<Listed> = Vec::new();
        let mut truncated = true;
        for page in 1..=PAGES {
            let mut args = strings(["api", "--hostname", &repo.host]);
            args.push(format!(
                "{place}/pulls/{number}/files?per_page={PAGE}&page={page}"
            ));
            let answer = self.run(&repo.host, None, &args, ticket)?;
            let files: Vec<Listed> = serde_json::from_value(parse(&answer)?)
                .map_err(|_| GithubProblem::failed("GitHub sent an answer Terax cannot read."))?;
            let full = files.len() == PAGE;
            all.extend(files);
            if !full {
                truncated = false;
                break;
            }
        }
        // This list follows the branch. Another head means another diff.
        let now = self.item(repo, number, ticket)?;
        if now.pull.is_none_or(|pull| pull.head_sha != head) {
            return Err(GithubProblem::Moved);
        }
        Ok(collect(all.into_iter().map(listed), truncated))
    }
}
