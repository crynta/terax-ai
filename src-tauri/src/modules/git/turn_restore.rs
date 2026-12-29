//! Undo: one hunk, one file, or everything since a turn began. The files as
//! they are now are saved first, and nothing is written when something could be
//! lost that the save does not hold.

use std::collections::{HashMap, HashSet};
use std::ffi::OsString;

use serde::{Deserialize, Serialize};

use super::checkpoint::{
    diff_trees, plan_restore, remove_tracked_path, run_indexed, sync_index_to_head, way_is_clear,
    Admin, ChangedPath, Skipped, TempIndex,
};
use super::diff::{parse_unified, DiffFileSummary, FileStatus};
use super::errors::{GitError, Result};
use super::patch::{build_patch, Anchor, HunkPick};
use super::plumbing::{
    head_commit_opt, lock_for_repo, open_worktree, os_args, relative_spec, run, run_ok,
};
use super::process::{ensure_success, run_git_with, RunOptions};
use super::review_page::{self, ObjectId};
use super::turn_marks::{self, freeze, Freeze, GaveUp, Safety, Snap, LIMITS};
use super::types::DEFAULT_TIMEOUT_SECS;
use super::utils::ResolvedGitDirectory;
use crate::modules::workspace::{WorkspaceEnv, WorkspaceRegistry};

const MAX_LISTED: usize = 500;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Deserialize, specta::Type)]
#[serde(tag = "kind", rename_all = "camelCase")]
pub enum RestoreTo {
    /// The files as they were when this turn began.
    BeforeTurn { id: u64 },
    /// The files as they were before an undo.
    Undo { id: u64 },
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, specta::Type)]
#[serde(
    tag = "kind",
    rename_all = "camelCase",
    rename_all_fields = "camelCase"
)]
pub enum UndoRefusal {
    /// The files are no longer what the person was shown.
    Changed {
        paths: Vec<String>,
    },
    /// Staged content that exists nowhere else would be lost.
    Staged {
        paths: Vec<String>,
    },
    Conflict {
        paths: Vec<String>,
    },
    AgentsWorking {
        names: Vec<String>,
    },
    /// The mark is no longer kept.
    Gone,
    WholeFileOnly,
    Unsupported,
    GaveUp {
        reason: GaveUp,
    },
}

#[derive(Debug, Serialize, specta::Type)]
#[serde(rename_all = "camelCase")]
pub struct RestorePreview {
    /// The files as they are now. Hand it back to restore exactly what was shown.
    pub tree: String,
    /// `added` comes back, `deleted` goes away.
    pub changes: Vec<ChangedPath>,
    pub total: u32,
    pub skipped: Vec<Skipped>,
    /// The agent committed or changed branches since. Commits stay.
    pub head_moved: bool,
    pub refusal: Option<UndoRefusal>,
}

#[derive(Debug, Default, Serialize, specta::Type)]
#[serde(rename_all = "camelCase")]
pub struct UndoOutcome {
    pub done: bool,
    pub refusal: Option<UndoRefusal>,
    pub paths: Vec<String>,
    pub skipped: Vec<Skipped>,
    /// Undoes this undo.
    pub undo: Option<u64>,
    /// A staged version of the file was left alone.
    pub staged_kept: bool,
}

impl UndoOutcome {
    fn refused(refusal: UndoRefusal) -> Self {
        Self {
            refusal: Some(refusal),
            ..Self::default()
        }
    }
}

struct Index {
    entries: HashMap<String, ObjectId>,
    unmerged: HashSet<String>,
}

fn nul_list(paths: &[String]) -> Vec<u8> {
    paths
        .iter()
        .flat_map(|p| p.bytes().chain(std::iter::once(0)))
        .collect()
}

fn entries(listing: &[u8]) -> impl Iterator<Item = (Vec<String>, String)> + '_ {
    listing.split(|b| *b == 0).filter_map(|record| {
        let text = std::str::from_utf8(record).ok()?;
        let (meta, path) = text.split_once('\t')?;
        Some((
            meta.split(' ').map(str::to_string).collect(),
            path.to_string(),
        ))
    })
}

fn read_index(repo: &ResolvedGitDirectory) -> Result<Index> {
    let output = run_git_with(
        &repo.workspace,
        Some(&repo.git_path),
        os_args(["ls-files", "--stage", "-z"]),
        DEFAULT_TIMEOUT_SECS,
        RunOptions {
            stdout_cap: 256 * 1024 * 1024,
            ..Default::default()
        },
    )?;
    ensure_success(&output, "git ls-files failed")?;
    if output.truncated {
        return Err(GitError::command("git ls-files", "the index is too large"));
    }
    let mut index = Index {
        entries: HashMap::new(),
        unmerged: HashSet::new(),
    };
    for (meta, path) in entries(&output.stdout) {
        if meta.get(2).is_some_and(|stage| stage != "0") {
            index.unmerged.insert(path);
        } else if let Some(id) = meta.get(1) {
            index.entries.insert(path, id.clone());
        }
    }
    Ok(index)
}

/// The blob of every one of `paths` in `tree`.
fn tree_entries(
    repo: &ResolvedGitDirectory,
    tree: &str,
    paths: &HashSet<&str>,
) -> Result<HashMap<String, ObjectId>> {
    let mut args = os_args(["ls-tree", "-r", "-z", tree]);
    // A long list would not fit on a command line; the whole tree always does.
    if paths.len() <= 100 {
        args = os_args(["--literal-pathspecs", "ls-tree", "-r", "-z", tree, "--"]);
        args.extend(os_args(paths));
    }
    let output = run_git_with(
        &repo.workspace,
        Some(&repo.git_path),
        args,
        DEFAULT_TIMEOUT_SECS,
        RunOptions {
            stdout_cap: 256 * 1024 * 1024,
            ..Default::default()
        },
    )?;
    ensure_success(&output, "git ls-tree failed")?;
    Ok(entries(&output.stdout)
        .filter(|(_, path)| paths.contains(path.as_str()))
        .filter_map(|(meta, path)| Some((path, meta.get(2)?.clone())))
        .collect())
}

/// What an undo of `paths` may do to the index.
enum Staged {
    /// Reset these to the last commit: they were staged exactly as the files are.
    Sync(Vec<String>),
    Refuse(UndoRefusal),
}

/// An index entry that is neither the last commit, nor the file, nor what comes
/// back exists nowhere else.
fn check_index(
    repo: &ResolvedGitDirectory,
    current: &str,
    source: &str,
    paths: &[String],
) -> Result<Staged> {
    let index = read_index(repo)?;
    let conflict: Vec<String> = paths
        .iter()
        .filter(|p| index.unmerged.contains(*p))
        .cloned()
        .collect();
    if !conflict.is_empty() {
        return Ok(Staged::Refuse(UndoRefusal::Conflict { paths: conflict }));
    }
    let wanted: HashSet<&str> = paths.iter().map(String::as_str).collect();
    let head = match head_commit_opt(repo)? {
        Some(head) => tree_entries(repo, &head, &wanted)?,
        None => HashMap::new(),
    };
    let now = tree_entries(repo, current, &wanted)?;
    let back = tree_entries(repo, source, &wanted)?;
    let empty = run_ok(
        repo,
        os_args(["hash-object", "-t", "blob", "--stdin"]),
        "git hash-object failed",
    )
    .map(|o| super::plumbing::stdout_text(&o))?;
    let mut sync = Vec::new();
    let mut lost = Vec::new();
    for path in paths {
        let staged = index.entries.get(path);
        if staged == head.get(path) || (staged.is_some() && staged == back.get(path)) {
            continue;
        }
        if staged == now.get(path) || staged == Some(&empty) {
            sync.push(path.clone());
        } else if staged.is_some() {
            lost.push(path.clone());
        }
    }
    Ok(if lost.is_empty() {
        Staged::Sync(sync)
    } else {
        Staged::Refuse(UndoRefusal::Staged { paths: lost })
    })
}

struct Plan {
    writes: Vec<String>,
    deletes: Vec<String>,
    skipped: Vec<Skipped>,
    changes: Vec<ChangedPath>,
}

impl Plan {
    fn paths(&self) -> Vec<String> {
        let mut paths: Vec<String> = self.writes.iter().chain(&self.deletes).cloned().collect();
        paths.sort();
        paths.dedup();
        paths
    }
}

/// Whether two spellings of a name lead to one file, as on most Windows and
/// macOS disks. The file that goes away is then not in the way.
fn same_file(repo: &ResolvedGitDirectory, a: &str, b: &str) -> bool {
    let real = |path| std::fs::canonicalize(repo.local_path.join(path)).ok();
    real(a).is_some_and(|a| Some(a) == real(b))
}

/// What has to happen to the files for `current` to become `source`.
fn plan(
    repo: &ResolvedGitDirectory,
    current: &Snap,
    source: &Snap,
    only: Option<&[String]>,
) -> Result<Plan> {
    let mut skipped = Vec::new();
    let changes: Vec<DiffFileSummary> = diff_trees(repo, &current.tree, &source.tree)?
        .into_iter()
        .filter(|c| only.is_none_or(|only| only.contains(&c.path)))
        .filter(|c| {
            let known = !current.lacks(&c.path) && !source.lacks(&c.path);
            if !known {
                skipped.push(Skipped {
                    path: c.path.clone(),
                    reason: "not-saved".into(),
                });
            }
            known
        })
        .collect();
    let mut wanted = plan_restore(&changes);
    skipped.append(&mut wanted.skipped);
    let here: HashSet<&str> = changes
        .iter()
        .filter(|c| c.status != FileStatus::Added)
        .map(|c| c.path.as_str())
        .collect();
    let leaving: HashMap<String, &str> = wanted
        .deletes
        .iter()
        .map(|path| (path.to_lowercase(), path.as_str()))
        .collect();
    // On disk but in no snapshot: an ignored file. It is never overwritten.
    wanted.writes.retain(|path| {
        let blocked = !here.contains(path.as_str())
            && std::fs::symlink_metadata(repo.local_path.join(path)).is_ok_and(|m| !m.is_dir())
            && !leaving
                .get(&path.to_lowercase())
                .is_some_and(|other| same_file(repo, path, other));
        if blocked {
            skipped.push(Skipped {
                path: path.clone(),
                reason: "ignored-file-in-the-way".into(),
            });
        }
        !blocked
    });
    let skip: HashSet<&str> = skipped.iter().map(|s| s.path.as_str()).collect();
    Ok(Plan {
        changes: changes
            .iter()
            .filter(|c| !skip.contains(c.path.as_str()))
            .map(|c| ChangedPath {
                path: c.path.clone(),
                status: c.status,
            })
            .collect(),
        writes: wanted.writes,
        deletes: wanted.deletes,
        skipped,
    })
}

fn save(repo: &ResolvedGitDirectory, snap: &Snap, paths: &[String]) -> Result<u64> {
    turn_marks::update(repo, |book| {
        let id = book.next_id();
        book.safety.push(Safety {
            id,
            at: turn_marks::now_ms(),
            snap: snap.clone(),
            after: String::new(),
            paths: paths.to_vec(),
        });
        id
    })
    .map(|(_, id)| id)
}

/// Notes what the undo left behind, so undoing it can tell later edits apart.
fn settle(repo: &ResolvedGitDirectory, id: u64) -> Result<bool> {
    let Freeze::Taken { snap, .. } = freeze(repo, LIMITS)? else {
        return Ok(false);
    };
    turn_marks::update(repo, |book| {
        if let Some(safety) = book.safety.iter_mut().find(|s| s.id == id) {
            safety.after = snap.tree.clone();
        }
    })?;
    Ok(true)
}

fn write_files(repo: &ResolvedGitDirectory, source: &str, plan: &mut Plan) -> Result<Vec<String>> {
    // The files are read into a private index before anything is removed.
    let staged = if plan.writes.is_empty() {
        None
    } else {
        let temp = TempIndex::empty(repo)?;
        let read = run_indexed(repo, &temp, os_args(["read-tree", source]), None)?;
        ensure_success(&read, "git read-tree failed")?;
        Some(temp)
    };
    let mut touched = Vec::new();
    for path in &plan.deletes {
        match remove_tracked_path(&repo.local_path, path) {
            Ok(true) => touched.push(path.clone()),
            Ok(false) => {}
            Err(reason) => plan.skipped.push(Skipped {
                path: path.clone(),
                reason,
            }),
        }
    }
    plan.writes.retain(|path| {
        let clear = way_is_clear(&repo.local_path, path);
        if !clear {
            plan.skipped.push(Skipped {
                path: path.clone(),
                reason: "ignored-file-in-the-way".into(),
            });
        }
        clear
    });
    if let Some(temp) = staged.filter(|_| !plan.writes.is_empty()) {
        let checkout = run_indexed(
            repo,
            &temp,
            os_args(["checkout-index", "-f", "-z", "--stdin"]),
            Some(nul_list(&plan.writes)),
        )?;
        ensure_success(&checkout, "git checkout-index failed")?;
        touched.extend(plan.writes.iter().cloned());
    }
    touched.sort();
    touched.dedup();
    Ok(touched)
}

/// Half an undo is worse than none: what a failed one already changed becomes
/// what it was. The saved copy is named when even that does not work.
fn put_back(repo: &ResolvedGitDirectory, saved: &Snap, paths: &[String]) -> Result<()> {
    let back = || -> Result<bool> {
        let Freeze::Taken { snap: now, .. } = freeze(repo, LIMITS)? else {
            return Ok(false);
        };
        let mut plan = plan(repo, &now, saved, Some(paths))?;
        write_files(repo, &saved.tree, &mut plan)?;
        Ok(plan.skipped.is_empty())
    };
    if matches!(back(), Ok(true)) {
        return Ok(());
    }
    Err(GitError::command(
        "undo",
        format!(
            "it stopped halfway. Your files from before are saved in Git as {}",
            saved.tree
        ),
    ))
}

fn put(
    repo: &ResolvedGitDirectory,
    current: &Snap,
    source: &Snap,
    only: Option<&[String]>,
) -> Result<UndoOutcome> {
    let mut plan = plan(repo, current, source, only)?;
    let paths = plan.paths();
    let sync = match check_index(repo, &current.tree, &source.tree, &paths)? {
        Staged::Sync(sync) => sync,
        Staged::Refuse(refusal) => return Ok(UndoOutcome::refused(refusal)),
    };
    if paths.is_empty() {
        return Ok(UndoOutcome {
            done: true,
            skipped: plan.skipped,
            ..Default::default()
        });
    }
    let id = save(repo, current, &paths)?;
    let touched = match write_files(repo, &source.tree, &mut plan) {
        Ok(touched) => touched,
        Err(error) => {
            put_back(repo, current, &paths)?;
            return Err(error);
        }
    };
    let sync: Vec<String> = sync.into_iter().filter(|p| touched.contains(p)).collect();
    let synced = sync.is_empty() || sync_index_to_head(repo, &Admin::new(repo)?, &sync);
    let settled = settle(repo, id).unwrap_or(false);
    Ok(UndoOutcome {
        done: true,
        paths: touched,
        skipped: plan.skipped,
        undo: settled.then_some(id),
        staged_kept: !synced,
        refusal: None,
    })
}

fn differing(
    repo: &ResolvedGitDirectory,
    a: &str,
    b: &str,
    only: &[String],
) -> Result<Vec<String>> {
    if a == b {
        return Ok(Vec::new());
    }
    Ok(diff_trees(repo, a, b)?
        .into_iter()
        .map(|c| c.path)
        .filter(|path| only.contains(path))
        .collect())
}

/// The files to go back to, the safety copy they come from, and its commit.
type Destination = (Snap, Option<Safety>, Option<String>);

fn source_of(repo: &ResolvedGitDirectory, to: RestoreTo) -> Result<Option<Destination>> {
    let book = turn_marks::read(repo)?;
    Ok(match to {
        RestoreTo::BeforeTurn { id } => book
            .turn(id)
            .map(|t| (t.start.clone(), None, t.head.clone())),
        RestoreTo::Undo { id } => book
            .safety
            .into_iter()
            .find(|s| s.id == id)
            .map(|s| (s.snap.clone(), Some(s), None)),
    })
}

/// What going back would do, and whether it may. Changes nothing.
pub fn preview(
    registry: &WorkspaceRegistry,
    root: &str,
    to: RestoreTo,
    working: Vec<String>,
) -> Result<RestorePreview> {
    let repo = open_worktree(registry, root, &WorkspaceEnv::Local)?;
    let mut preview = RestorePreview {
        tree: String::new(),
        changes: Vec::new(),
        total: 0,
        skipped: Vec::new(),
        head_moved: false,
        refusal: None,
    };
    let Some((source, safety, head)) = source_of(&repo, to)? else {
        preview.refusal = Some(UndoRefusal::Gone);
        return Ok(preview);
    };
    let current = match freeze(&repo, LIMITS)? {
        Freeze::Taken { snap, .. } => snap,
        Freeze::GaveUp(reason) => {
            preview.refusal = Some(UndoRefusal::GaveUp { reason });
            return Ok(preview);
        }
    };
    let only = safety.as_ref().map(|s| s.paths.as_slice());
    let plan = plan(&repo, &current, &source, only)?;
    preview.total = plan.changes.len() as u32;
    preview.head_moved =
        matches!(to, RestoreTo::BeforeTurn { .. }) && head_commit_opt(&repo)? != head;
    preview.refusal = if working.is_empty() {
        match check_index(&repo, &current.tree, &source.tree, &plan.paths())? {
            Staged::Sync(_) => None,
            Staged::Refuse(refusal) => Some(refusal),
        }
    } else {
        Some(UndoRefusal::AgentsWorking { names: working })
    };
    preview.tree = current.tree;
    preview.changes = plan.changes.into_iter().take(MAX_LISTED).collect();
    preview.skipped = plan.skipped;
    Ok(preview)
}

/// Goes back. `expected` is the tree a preview showed; an undo of an undo
/// carries its own expectation instead.
pub fn restore(
    registry: &WorkspaceRegistry,
    root: &str,
    to: RestoreTo,
    expected: Option<&str>,
    working: Vec<String>,
) -> Result<UndoOutcome> {
    let repo = open_worktree(registry, root, &WorkspaceEnv::Local)?;
    let lock = lock_for_repo(&repo);
    let _guard = lock.lock().unwrap_or_else(|e| e.into_inner());
    if matches!(to, RestoreTo::BeforeTurn { .. }) && !working.is_empty() {
        return Ok(UndoOutcome::refused(UndoRefusal::AgentsWorking {
            names: working,
        }));
    }
    let Some((source, safety, _)) = source_of(&repo, to)? else {
        return Ok(UndoOutcome::refused(UndoRefusal::Gone));
    };
    let current = match freeze(&repo, LIMITS)? {
        Freeze::Taken { snap, .. } => snap,
        Freeze::GaveUp(reason) => {
            return Ok(UndoOutcome::refused(UndoRefusal::GaveUp { reason }));
        }
    };
    let changed = match (&safety, expected) {
        (Some(safety), _) => differing(&repo, &safety.after, &current.tree, &safety.paths)?,
        (None, Some(expected)) if expected == current.tree => Vec::new(),
        (None, Some(expected)) => {
            super::plumbing::verify_tree(&repo, expected)?;
            diff_trees(&repo, expected, &current.tree)?
                .into_iter()
                .map(|c| c.path)
                .take(MAX_LISTED)
                .collect()
        }
        (None, None) => return Ok(UndoOutcome::refused(UndoRefusal::Unsupported)),
    };
    if !changed.is_empty() {
        return Ok(UndoOutcome::refused(UndoRefusal::Changed {
            paths: changed,
        }));
    }
    let only = safety.as_ref().map(|s| s.paths.as_slice());
    put(&repo, &current, &source, only)
}

#[derive(Clone, Debug, Deserialize, specta::Type)]
#[serde(rename_all = "camelCase")]
pub struct UndoRequest {
    /// The two sides the page showed, as it returned them.
    pub from: String,
    pub to: String,
    pub path: String,
    pub old_path: Option<String>,
    /// One hunk by its id. Without it, the whole file.
    pub hunk: Option<String>,
}

pub fn undo(
    registry: &WorkspaceRegistry,
    root: &str,
    request: &UndoRequest,
) -> Result<UndoOutcome> {
    let repo = open_worktree(registry, root, &WorkspaceEnv::Local)?;
    let from = review_page::object(&repo, &request.from)?;
    let to = review_page::object(&repo, &request.to)?;
    let path = relative_spec(&repo, &request.path)?;
    let old = request
        .old_path
        .as_deref()
        .map(|old| relative_spec(&repo, old))
        .transpose()?;
    let mut paths = vec![path.clone()];
    paths.extend(old.clone());

    let lock = lock_for_repo(&repo);
    let _guard = lock.lock().unwrap_or_else(|e| e.into_inner());
    let current = match freeze(&repo, LIMITS)? {
        Freeze::Taken { snap, .. } => snap,
        Freeze::GaveUp(reason) => {
            return Ok(UndoOutcome::refused(UndoRefusal::GaveUp { reason }));
        }
    };
    if paths.iter().any(|p| current.lacks(p)) {
        return Ok(UndoOutcome::refused(UndoRefusal::Unsupported));
    }
    let changed = differing(&repo, &to, &current.tree, &paths)?;
    if !changed.is_empty() {
        return Ok(UndoOutcome::refused(UndoRefusal::Changed {
            paths: changed,
        }));
    }
    let Some(hunk) = &request.hunk else {
        let source = Snap {
            tree: from,
            ..Snap::default()
        };
        return put(&repo, &current, &source, Some(&paths));
    };
    undo_hunk(&repo, &current, &from, &to, &path, hunk)
}

fn undo_hunk(
    repo: &ResolvedGitDirectory,
    current: &Snap,
    from: &str,
    to: &str,
    path: &str,
    hunk: &str,
) -> Result<UndoOutcome> {
    let paths = [path.to_string()];
    let output = run_ok(
        repo,
        review_page::patch_command(from, to, &paths, true),
        "git diff failed",
    )?;
    let sections = parse_unified(&output.stdout);
    let [section] = sections.as_slice() else {
        return Ok(UndoOutcome::refused(UndoRefusal::WholeFileOnly));
    };
    let header = String::from_utf8_lossy(&section.header);
    if header.lines().any(|line| {
        ["new ", "deleted ", "old mode", "similarity ", "Binary "]
            .iter()
            .any(|kind| line.starts_with(kind))
            || line.ends_with(" 120000")
    }) {
        return Ok(UndoOutcome::refused(UndoRefusal::WholeFileOnly));
    }
    let Some(found) = section.hunks.iter().find(|h| h.id == hunk) else {
        return Ok(UndoOutcome::refused(UndoRefusal::Changed {
            paths: paths.to_vec(),
        }));
    };
    let pick = HunkPick {
        hunk: found,
        lines: None,
    };
    let Ok(patch) = build_patch(path, &[pick], Anchor::New) else {
        return Ok(UndoOutcome::refused(UndoRefusal::WholeFileOnly));
    };
    let index = read_index(repo)?;
    if index.unmerged.contains(path) {
        return Ok(UndoOutcome::refused(UndoRefusal::Conflict {
            paths: paths.to_vec(),
        }));
    }
    let wanted = HashSet::from([path]);
    let now = tree_entries(repo, &current.tree, &wanted)?;
    let staged = index.entries.get(path);
    // Staged as it is: undo it there too, or the next commit would bring it back.
    let both = staged.is_some() && staged == now.get(path);
    let staged_kept = !both
        && match head_commit_opt(repo)? {
            Some(head) => staged != tree_entries(repo, &head, &wanted)?.get(path),
            None => staged.is_some(),
        };
    let apply = |check: bool| {
        let mut args: Vec<OsString> =
            os_args(["apply", "--reverse", "--recount", "--whitespace=nowarn"]);
        args.extend(both.then(|| "--index".into()));
        args.extend(check.then(|| "--check".into()));
        args.push("-".into());
        run_git_with(
            &repo.workspace,
            Some(&repo.git_path),
            args,
            DEFAULT_TIMEOUT_SECS,
            RunOptions {
                stdin: Some(patch.clone()),
                ..Default::default()
            },
        )
    };
    if both {
        // `--index` compares cached file times. A touched but equal file is fine.
        run(repo, os_args(["update-index", "-q", "--refresh"]))?;
    }
    if apply(true)?.exit_code != Some(0) {
        return Ok(UndoOutcome::refused(UndoRefusal::WholeFileOnly));
    }
    let id = save(repo, current, &paths)?;
    let applied = apply(false)?;
    ensure_success(&applied, "git apply failed")?;
    let settled = settle(repo, id).unwrap_or(false);
    Ok(UndoOutcome {
        done: true,
        paths: paths.to_vec(),
        undo: settled.then_some(id),
        staged_kept,
        ..Default::default()
    })
}
