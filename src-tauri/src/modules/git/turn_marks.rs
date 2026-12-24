//! Turn marks: what the working tree looked like when an agent's turn began and
//! ended, when the person last reviewed, and before every undo.
//!
//! One ref per worktree, `refs/terax/turns/<worktree id>`, holds them all. It
//! names a tree, not a commit, so no log, branch list or normal push ever shows
//! it. The tree contains one JSON file and the snapshots it speaks of, which
//! keeps them out of reach of `git gc` for exactly as long as they are listed.

use std::collections::BTreeSet;
use std::ffi::OsString;
use std::path::Path;
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use serde::{Deserialize, Serialize};

use super::checkpoint::{
    diff_trees, ensure_supported, is_under, is_valid_worktree_id, run_indexed, snapshot_index,
    Admin, TempIndex, WORKTREE_ID_FILE,
};
use super::errors::{GitError, Result};
use super::plumbing::{common_dir, os_args, run, run_ok, stdout_text, verify_tree};
use super::process::{ensure_success, run_git_with, RunOptions};
use super::types::DEFAULT_TIMEOUT_SECS;
use super::utils::ResolvedGitDirectory;

const PREFIX: &str = "refs/terax/turns/";
const BOOK_FILE: &str = "marks.json";
const WRITE_ATTEMPTS: usize = 5;

const MAX_TURNS: usize = 30;
const MAX_SAFETY: usize = 10;
const MAX_AGE_MS: u64 = 14 * 24 * 60 * 60 * 1000;
const MAX_KEPT_BYTES: u64 = 512 * 1024 * 1024;

pub fn now_ms() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_millis() as u64
}

#[derive(Clone, Copy, Debug)]
pub struct Limits {
    pub file_bytes: u64,
    pub total_bytes: u64,
    pub files: usize,
    pub timeout_secs: u64,
}

pub const LIMITS: Limits = Limits {
    file_bytes: 8 * 1024 * 1024,
    total_bytes: 96 * 1024 * 1024,
    files: 5_000,
    timeout_secs: 20,
};

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize, specta::Type)]
#[serde(rename_all = "camelCase")]
pub enum GaveUp {
    TooManyFiles,
    TooLarge,
    Slow,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize, specta::Type)]
#[serde(rename_all = "camelCase")]
pub enum LeftOutReason {
    Large,
    /// Unreadable, or it kept changing or vanishing while it was read.
    Unreadable,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize, specta::Type)]
pub struct LeftOut {
    pub path: String,
    pub reason: LeftOutReason,
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct Snap {
    pub tree: String,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub left_out: Vec<LeftOut>,
    /// The most this snapshot can have added to the repository.
    pub bytes: u64,
}

impl Snap {
    /// Whether `path` was left out, or lies in a folder that was.
    pub fn lacks(&self, path: &str) -> bool {
        self.left_out
            .iter()
            .any(|l| is_under(std::slice::from_ref(&l.path), path))
    }
}

pub enum Freeze {
    Taken { snap: Snap, took: Duration },
    GaveUp(GaveUp),
}

/// The working tree as a tree object: tracked and new files, never ignored
/// ones. Looks at sizes before anything is stored.
pub fn freeze(repo: &ResolvedGitDirectory, limits: Limits) -> Result<Freeze> {
    ensure_supported(repo)?;
    let started = Instant::now();
    match freeze_within(repo, limits) {
        Ok(Ok(snap)) => Ok(Freeze::Taken {
            snap,
            took: started.elapsed(),
        }),
        Ok(Err(reason)) => Ok(Freeze::GaveUp(reason)),
        Err(GitError::TimedOut(_)) => Ok(Freeze::GaveUp(GaveUp::Slow)),
        Err(error) => Err(error),
    }
}

fn freeze_within(
    repo: &ResolvedGitDirectory,
    limits: Limits,
) -> Result<std::result::Result<Snap, GaveUp>> {
    let mut temp = TempIndex::seeded(repo)?;
    temp.timeout_secs = limits.timeout_secs;
    let listing = run_indexed(
        repo,
        &temp,
        os_args(["ls-files", "-m", "-o", "--exclude-standard", "-z"]),
        None,
    )?;
    if listing.timed_out {
        return Ok(Err(GaveUp::Slow));
    }
    if listing.truncated {
        return Ok(Err(GaveUp::TooManyFiles));
    }
    ensure_success(&listing, "git ls-files failed")?;
    let paths: BTreeSet<&[u8]> = listing
        .stdout
        .split(|b| *b == 0)
        .filter(|p| !p.is_empty())
        .collect();
    if paths.len() > limits.files {
        return Ok(Err(GaveUp::TooManyFiles));
    }
    let mut bytes = 0u64;
    let mut large = Vec::new();
    for path in paths {
        let Ok(path) = std::str::from_utf8(path) else {
            continue;
        };
        let Ok(meta) = std::fs::symlink_metadata(repo.local_path.join(path)) else {
            continue;
        };
        if !meta.is_file() {
            continue;
        }
        if meta.len() > limits.file_bytes {
            large.push(path.to_string());
        } else {
            bytes += meta.len();
        }
    }
    if bytes > limits.total_bytes || large.len() > 100 {
        return Ok(Err(GaveUp::TooLarge));
    }
    let snapshot = snapshot_index(repo, false, &temp, &large)?;
    let left = |reason| move |path| LeftOut { path, reason };
    Ok(Ok(Snap {
        tree: snapshot.tree,
        left_out: large
            .into_iter()
            .map(left(LeftOutReason::Large))
            .chain(
                snapshot
                    .unstable_paths
                    .into_iter()
                    .map(left(LeftOutReason::Unreadable)),
            )
            .collect(),
        bytes,
    }))
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct Turn {
    pub id: u64,
    /// "claude", "codex", and so on.
    pub agent: String,
    /// The name of a worker. Typed sessions have none.
    pub name: Option<String>,
    pub started_at: u64,
    pub ended_at: Option<u64>,
    pub start: Snap,
    /// Missing while it runs, and when the end could not be saved.
    pub end: Option<Snap>,
    pub files: u32,
    pub head: Option<String>,
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct Reviewed {
    pub at: u64,
    pub branch: Option<String>,
    pub snap: Snap,
}

/// The files as they were before an undo, and as the undo left them.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct Safety {
    pub id: u64,
    pub at: u64,
    pub snap: Snap,
    pub after: String,
    pub paths: Vec<String>,
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct Book {
    pub last_id: u64,
    pub turns: Vec<Turn>,
    pub reviewed: Option<Reviewed>,
    pub safety: Vec<Safety>,
}

impl Book {
    pub fn next_id(&mut self) -> u64 {
        self.last_id += 1;
        self.last_id
    }

    pub fn turn(&self, id: u64) -> Option<&Turn> {
        self.turns.iter().find(|t| t.id == id)
    }

    fn trees(&self) -> BTreeSet<&str> {
        self.turns
            .iter()
            .flat_map(|t| [Some(&t.start), t.end.as_ref()])
            .flatten()
            .chain(self.reviewed.as_ref().map(|r| &r.snap))
            .map(|snap| snap.tree.as_str())
            .chain(
                self.safety
                    .iter()
                    .flat_map(|s| [s.snap.tree.as_str(), s.after.as_str()]),
            )
            .filter(|tree| !tree.is_empty())
            .collect()
    }

    /// Bounded in number, age and size, oldest first. What was last reviewed
    /// stays: without it "New" would mean something else overnight.
    pub fn prune(&mut self, now: u64) {
        let fresh = |at: u64| now.saturating_sub(at) <= MAX_AGE_MS;
        self.turns
            .retain(|t| fresh(t.ended_at.unwrap_or(t.started_at)));
        self.safety.retain(|s| fresh(s.at));
        let extra = self.turns.len().saturating_sub(MAX_TURNS);
        self.turns.drain(..extra);
        let extra = self.safety.len().saturating_sub(MAX_SAFETY);
        self.safety.drain(..extra);
        let mut kept = 0u64;
        let mut room = |bytes: u64| {
            kept = kept.saturating_add(bytes);
            kept <= MAX_KEPT_BYTES
        };
        let cut = self
            .safety
            .iter()
            .rposition(|s| !room(s.snap.bytes))
            .map_or(0, |i| i + 1);
        self.safety.drain(..cut);
        let cut = self
            .turns
            .iter()
            .rposition(|t| !room(t.start.bytes + t.end.as_ref().map_or(0, |e| e.bytes)))
            .map_or(0, |i| i + 1);
        self.turns.drain(..cut);
    }
}

fn plumb_with_input(
    repo: &ResolvedGitDirectory,
    admin: &Admin,
    args: Vec<OsString>,
    input: Vec<u8>,
    context: &'static str,
) -> Result<String> {
    let output = run_git_with(
        &repo.workspace,
        Some(&repo.git_path),
        admin.plumb(args)?,
        DEFAULT_TIMEOUT_SECS,
        RunOptions {
            stdin: Some(input),
            ..Default::default()
        },
    )?;
    ensure_success(&output, context)?;
    Ok(stdout_text(&output))
}

/// The marks of this worktree and the object they were read from.
fn read_at(repo: &ResolvedGitDirectory, id: &str) -> Result<(Book, Option<String>)> {
    let name = format!("{PREFIX}{id}");
    let found = run(repo, os_args(["rev-parse", "--verify", "--quiet", &name]))?;
    if found.timed_out {
        return Err(GitError::TimedOut("git rev-parse"));
    }
    if found.exit_code != Some(0) {
        return Ok((Book::default(), None));
    }
    let object = stdout_text(&found);
    let output = run(
        repo,
        os_args(["cat-file", "blob", &format!("{object}:{BOOK_FILE}")]),
    )?;
    if output.timed_out {
        return Err(GitError::TimedOut("git cat-file"));
    }
    let book = serde_json::from_slice(&output.stdout).unwrap_or_default();
    Ok((book, Some(object)))
}

/// Reading never writes: a worktree without marks stays untouched.
pub fn read(repo: &ResolvedGitDirectory) -> Result<Book> {
    match Admin::new(repo)?.existing_worktree_id() {
        Some(id) => Ok(read_at(repo, &id)?.0),
        None => Ok(Book::default()),
    }
}

/// Changes the marks in one step. A second Terax may write too, so the change
/// is applied to what is there now and only stored if nothing came between.
pub fn update<T>(
    repo: &ResolvedGitDirectory,
    mut change: impl FnMut(&mut Book) -> T,
) -> Result<(Book, T)> {
    let admin = Admin::new(repo)?;
    let id = admin.worktree_id()?;
    let name = format!("{PREFIX}{id}");
    for _ in 0..WRITE_ATTEMPTS {
        let (mut book, before) = read_at(repo, &id)?;
        let result = change(&mut book);
        book.prune(now_ms());
        let json = serde_json::to_vec(&book)
            .map_err(|e| GitError::command("turn marks", e.to_string()))?;
        let blob = plumb_with_input(
            repo,
            &admin,
            os_args(["hash-object", "-w", "--stdin"]),
            json,
            "git hash-object failed",
        )?;
        let mut listing = format!("100644 blob {blob}\t{BOOK_FILE}\n");
        for tree in book.trees() {
            listing.push_str(&format!("040000 tree {tree}\t{tree}\n"));
        }
        let object = plumb_with_input(
            repo,
            &admin,
            os_args(["mktree"]),
            listing.into_bytes(),
            "git mktree failed",
        )?;
        let written = run(
            repo,
            admin.plumb(os_args([
                "update-ref",
                &name,
                &object,
                before.as_deref().unwrap_or(""),
            ]))?,
        )?;
        if written.exit_code == Some(0) {
            return Ok((book, result));
        }
        if read_at(repo, &id)?.1 == before {
            ensure_success(&written, "git update-ref failed")?;
        }
    }
    Err(GitError::command(
        "git update-ref failed",
        "the turn marks kept changing",
    ))
}

pub fn mark_reviewed(
    repo: &ResolvedGitDirectory,
    snap: Snap,
    branch: Option<String>,
) -> Result<Book> {
    verify_tree(repo, &snap.tree)?;
    let reviewed = Reviewed {
        at: now_ms(),
        branch,
        snap,
    };
    Ok(update(repo, |book| book.reviewed = Some(reviewed.clone()))?.0)
}

/// How many files differ, ignoring those either side could not record.
pub fn changed_files(repo: &ResolvedGitDirectory, from: &Snap, to: &Snap) -> Result<u32> {
    if from.tree == to.tree {
        return Ok(0);
    }
    Ok(diff_trees(repo, &from.tree, &to.tree)?
        .iter()
        .filter(|f| !from.lacks(&f.path) && !to.lacks(&f.path))
        .count() as u32)
}

fn worktree_ids(common: &Path) -> std::io::Result<BTreeSet<String>> {
    let missing = |e: &std::io::Error| e.kind() == std::io::ErrorKind::NotFound;
    let mut places = vec![common.to_path_buf()];
    match std::fs::read_dir(common.join("worktrees")) {
        Ok(entries) => {
            for entry in entries {
                places.push(entry?.path());
            }
        }
        Err(e) if missing(&e) => {}
        Err(e) => return Err(e),
    }
    let mut ids = BTreeSet::new();
    for place in places {
        match std::fs::read_to_string(place.join(WORKTREE_ID_FILE)) {
            Ok(id) => {
                ids.insert(id.trim().to_string());
            }
            Err(e) if missing(&e) => {}
            Err(e) => return Err(e),
        }
    }
    Ok(ids)
}

/// Drops the marks of worktrees that no longer exist.
pub fn drop_orphans(repo: &ResolvedGitDirectory) -> Result<()> {
    let output = run_ok(
        repo,
        os_args(["for-each-ref", "--format=%(refname)", PREFIX]),
        "git for-each-ref failed",
    )?;
    let listing = stdout_text(&output);
    if listing.is_empty() {
        return Ok(());
    }
    let alive = worktree_ids(&common_dir(repo)?)?;
    let mut script = String::new();
    for name in listing.lines() {
        let id = name.strip_prefix(PREFIX).unwrap_or_default();
        if is_valid_worktree_id(id) && !alive.contains(id) {
            script.push_str(&format!("delete {name}\n"));
        }
    }
    if script.is_empty() {
        return Ok(());
    }
    plumb_with_input(
        repo,
        &Admin::new(repo)?,
        os_args(["update-ref", "--stdin"]),
        script.into_bytes(),
        "git update-ref failed",
    )?;
    Ok(())
}
