//! Evidence for the interactive path through worktree::remove. The archive
//! path already has a checkpoint and a separate policy for its shared files.

use std::collections::{BTreeSet, HashSet};
use std::path::Path;

use serde::{Deserialize, Serialize};

use super::{
    change_status, paths, ChangedPath, FileStatus, RemoveBlocker, WorktreeEntry,
    WorktreeRemoveReport, MAX_DIRTY_REPORTED,
};
use crate::modules::git::errors::{GitError, Result};
use crate::modules::git::overview::{
    self,
    history::{self, WorktreeComparison, WorktreeDefault, WorktreeMerged},
    read_git,
    state::{self, WorktreeOperation},
};
use crate::modules::git::utils::ResolvedGitDirectory;
use crate::modules::git::{refs, task_state};

use super::fingerprint::Fingerprint;
use super::{recovery, reflog};

#[derive(Clone, Debug, Default, PartialEq, Eq, Deserialize, Serialize, specta::Type)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct WorktreeRemovalOptions {
    /// Fully qualified branch chosen by the caller when remote HEAD is ambiguous.
    pub default_ref: Option<String>,
    #[serde(default)]
    pub delete_branch: bool,
}

#[derive(Clone, Debug, PartialEq, Eq, Deserialize, Serialize, specta::Type)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct WorktreeRemovalState {
    pub head: Option<String>,
    pub fingerprint: String,
    pub options: WorktreeRemovalOptions,
}

#[derive(Clone, Debug, PartialEq, Eq, Hash, Deserialize, Serialize, specta::Type)]
#[serde(tag = "kind", rename_all = "camelCase", deny_unknown_fields)]
pub enum WorktreeLoss {
    Changed {
        path: String,
        from: Option<String>,
    },
    Untracked {
        path: String,
    },
    Ignored {
        path: String,
    },
    Commit {
        oid: String,
    },
    /// A reminder to account for a branch stash. Removal never drops it.
    Stash {
        oid: String,
    },
    MissingFolder {
        path: String,
    },
}

#[derive(Debug, Deserialize, specta::Type)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct WorktreeRemoveRequest {
    pub expected: WorktreeRemovalState,
    pub accepted: Vec<WorktreeLoss>,
}

pub(in crate::modules::git) enum Removal<'a> {
    InspectArchive(&'a [String]),
    Archive {
        force: bool,
    },
    Preview {
        home: &'a Path,
        options: &'a WorktreeRemovalOptions,
    },
    Confirm {
        home: &'a Path,
        request: &'a WorktreeRemoveRequest,
    },
}

// Only task_worktree's internal archive/recovery calls take this form. It is
// deliberately not deserializable by the worktree command.
impl From<bool> for Removal<'_> {
    fn from(force: bool) -> Self {
        Self::Archive { force }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, specta::Type)]
#[serde(rename_all = "camelCase")]
pub enum RemovalOutcome {
    Preview,
    Blocked,
    Changed,
    Interrupted,
    Removed,
    BranchKept,
}

#[derive(Debug, Serialize, specta::Type)]
#[serde(rename_all = "camelCase")]
pub struct RemovalRemainder {
    pub message: String,
    pub registered: Option<bool>,
    pub folder_exists: Option<bool>,
    pub remaining_paths: Vec<String>,
    pub truncated: bool,
}

#[derive(Debug, Serialize, specta::Type)]
#[serde(rename_all = "camelCase")]
pub struct WorktreeRemovalReview {
    pub outcome: RemovalOutcome,
    pub safe: bool,
    pub state: WorktreeRemovalState,
    pub default_branch: WorktreeDefault,
    pub comparison: WorktreeComparison,
    pub losses: Vec<WorktreeLoss>,
    pub unique_commits: Vec<String>,
    pub operations: Vec<WorktreeOperation>,
    pub submodules: Vec<String>,
    pub nested_repositories: Vec<String>,
    /// None if the checkout was removed but Git could not verify the branch.
    pub branch_deleted: Option<bool>,
    #[serde(skip)]
    #[specta(skip)]
    pub(super) branch_log: Option<reflog::BranchLog>,
    /// Full checkout kept on disk if recovery or moving it to Trash failed.
    pub recovery_path: Option<String>,
    /// Private Git directory retained if restoring the index or cleanup failed.
    pub metadata_path: Option<String>,
    /// Local refs keeping the saved index usable even after garbage collection.
    pub recovery_ref_prefix: Option<String>,
    pub remainder: Option<RemovalRemainder>,
}

impl WorktreeRemovalReview {
    pub(super) fn confirm(
        &mut self,
        request: &WorktreeRemoveRequest,
        blockers: &[RemoveBlocker],
    ) -> bool {
        if self.state != request.expected {
            self.outcome = RemovalOutcome::Changed;
            return false;
        }
        let accepted: HashSet<_> = request.accepted.iter().collect();
        let overridable = blockers.iter().all(|blocker| {
            matches!(
                blocker,
                RemoveBlocker::Dirty
                    | RemoveBlocker::Ignored
                    | RemoveBlocker::Unmerged
                    | RemoveBlocker::Stash
                    | RemoveBlocker::MissingFolder
            )
        });
        if !overridable || self.losses.iter().any(|loss| !accepted.contains(loss)) {
            self.outcome = RemovalOutcome::Blocked;
            return false;
        }
        true
    }
}

pub(super) struct Evidence {
    pub review: WorktreeRemovalReview,
    pub fingerprint: Fingerprint,
}

impl Evidence {
    pub(super) fn start(
        main: &ResolvedGitDirectory,
        entry: &WorktreeEntry,
        entries: &[WorktreeEntry],
        common: &Path,
        home: &Path,
        options: &WorktreeRemovalOptions,
        report: &mut WorktreeRemoveReport,
    ) -> Result<Self> {
        let default = history::default_branch(main, options.default_ref.as_deref());
        let comparison = history::compare(
            main,
            entry.head.as_deref(),
            &default,
            common.join("shallow").try_exists()?,
        );
        let mut review = WorktreeRemovalReview {
            safe: false,
            outcome: RemovalOutcome::Preview,
            default_branch: default,
            comparison,
            state: WorktreeRemovalState {
                head: entry.head.clone(),
                fingerprint: String::new(),
                options: options.clone(),
            },
            losses: Vec::new(),
            operations: Vec::new(),
            submodules: Vec::new(),
            unique_commits: Vec::new(),
            nested_repositories: Vec::new(),
            branch_deleted: Some(false),
            branch_log: None,
            recovery_path: None,
            metadata_path: None,
            recovery_ref_prefix: None,
            remainder: None,
        };
        if comparison.merged == WorktreeMerged::Unknown {
            report.blockers.push(RemoveBlocker::UnknownMerge);
        }
        match task_state::read_tasks(home) {
            Ok(tasks) if overview::managed(&tasks, entry, entries) => {
                report.blockers.push(RemoveBlocker::ManagedByTerax)
            }
            Ok(_) => {}
            Err(_) => report.inconclusive.push("task-store".into()),
        }
        if options.delete_branch {
            match can_delete_branch(entry, entries, &review.default_branch, common) {
                Ok(true) => {}
                Ok(false) => report.blockers.push(RemoveBlocker::BranchInUse),
                Err(error) => report.inconclusive.push(format!("branch use: {error}")),
            }
        }
        if !entry.exists {
            report.blockers.push(RemoveBlocker::MissingFolder);
            review.losses.push(WorktreeLoss::MissingFolder {
                path: entry.path.clone(),
            });
        }
        if let Some(branch) = &entry.branch {
            match branch_stashes(main, branch) {
                Ok(stashes) if !stashes.is_empty() => {
                    report.blockers.push(RemoveBlocker::Stash);
                    review
                        .losses
                        .extend(stashes.into_iter().map(|oid| WorktreeLoss::Stash { oid }));
                }
                Ok(_) => {}
                Err(_) => report.inconclusive.push("stashes".into()),
            }
        }
        let mut fingerprint = Fingerprint::default();
        fingerprint.json(&(entry, options, common, &review.default_branch, &comparison))?;
        Ok(Self {
            review,
            fingerprint,
        })
    }

    pub(super) fn checkout(
        &mut self,
        repo: &ResolvedGitDirectory,
        entry: &WorktreeEntry,
        report: &mut WorktreeRemoveReport,
    ) -> Result<()> {
        let (status, raw) = state::status(repo, entry)?;
        self.fingerprint.bytes(&raw);
        let conflicts: HashSet<_> = status.conflicts.iter().collect();
        self.review.submodules = status.submodules;
        for file in status.files {
            if file.untracked {
                report.untracked_count += 1;
                self.review.losses.push(WorktreeLoss::Untracked {
                    path: file.path.clone(),
                });
            } else {
                let status = if conflicts.contains(&file.path) {
                    FileStatus::Unmerged
                } else {
                    change_status(
                        file.index_status.as_bytes()[0],
                        file.worktree_status.as_bytes()[0],
                    )
                };
                self.changed(report, file.path.clone(), file.original_path, status);
            }
            if file.path.ends_with('/') {
                self.review.nested_repositories.push(file.path);
            } else if !self.review.submodules.contains(&file.path) {
                self.fingerprint.file(&repo.local_path, &file.path)?;
            }
        }
        self.check_index(repo)?;
        Ok(())
    }

    fn changed(
        &mut self,
        report: &mut WorktreeRemoveReport,
        path: String,
        from: Option<String>,
        status: FileStatus,
    ) {
        report.dirty_total += 1;
        if report.dirty_files.len() < MAX_DIRTY_REPORTED {
            report.dirty_files.push(ChangedPath {
                path: path.clone(),
                status,
            });
        }
        self.review
            .losses
            .push(WorktreeLoss::Changed { path, from });
    }

    // When the folder is gone the private index may still be the only record
    // of staged work. Read that index, never the main checkout's index.
    pub(super) fn missing_checkout(
        &mut self,
        main: &ResolvedGitDirectory,
        dir: &Path,
        report: &mut WorktreeRemoveReport,
    ) -> Result<()> {
        let index = dir.join("index");
        match std::fs::symlink_metadata(&index) {
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(()),
            Err(e) => return Err(e.into()),
            Ok(meta) if !meta.is_file() || paths::is_link(&meta) => {
                return Err(GitError::InvalidPath(index.display().to_string()))
            }
            Ok(_) => {}
        }
        let git_dir = format!(
            "--git-dir={}",
            crate::modules::git::utils::display_path(dir)
        );
        let raw = read_git(
            main,
            &[
                &git_dir,
                "diff",
                "--cached",
                "--raw",
                "--no-abbrev",
                "--no-renames",
                "-z",
                "HEAD",
                "--",
            ],
            None,
        )?;
        self.fingerprint.bytes(&raw);
        let files = crate::modules::git::diff::parse_raw_numstat_z(&raw);
        if std::str::from_utf8(&raw).is_err()
            || raw.iter().filter(|b| **b == 0).count() != files.len() * 2
        {
            return Err(GitError::Unsupported("incomplete staged changes"));
        }
        for file in files {
            if file.submodule || file.status == FileStatus::Unmerged {
                report
                    .inconclusive
                    .push(format!("check the private index for {}", file.path));
            }
            self.changed(report, file.path, None, file.status);
        }
        if report.dirty_total > 0 {
            report.blockers.push(RemoveBlocker::Dirty);
        }
        Ok(())
    }

    // A force removal could silently discard a populated submodule or changes
    // hidden by assume-unchanged / skip-worktree, even with a clean status.
    fn check_index(&mut self, repo: &ResolvedGitDirectory) -> Result<()> {
        let files = read_git(repo, &["ls-files", "-v", "--stage", "-z"], None)?;
        self.fingerprint.bytes(&files);
        for record in files.split(|b| *b == 0).filter(|r| !r.is_empty()) {
            let (header, path) = std::str::from_utf8(record)
                .ok()
                .and_then(|r| r.split_once('\t'))
                .ok_or(GitError::Unsupported("could not read the Git index"))?;
            let submodule = header.get(2..8) == Some("160000");
            if !submodule && header.starts_with("H ") {
                continue;
            }
            let file = paths::child(&repo.local_path, path)?;
            if submodule {
                if paths::directory(&file)?
                    && std::fs::read_dir(&file)?.next().is_some()
                    && !self.review.submodules.iter().any(|s| s == path)
                {
                    self.review.submodules.push(path.into());
                }
            } else if !header.starts_with("M ") {
                match std::fs::symlink_metadata(&file) {
                    Err(e)
                        if e.kind() == std::io::ErrorKind::NotFound && header.starts_with("S ") => {
                    }
                    Err(e) if e.kind() != std::io::ErrorKind::NotFound => return Err(e.into()),
                    _ => return Err(GitError::command("hidden index changes", path)),
                }
            }
        }
        Ok(())
    }

    pub(super) fn review_reflogs(
        &mut self,
        repo: &ResolvedGitDirectory,
        dir: &Path,
        common: &Path,
        entry: &WorktreeEntry,
        report: &mut WorktreeRemoveReport,
    ) -> Result<()> {
        let admin = format!(
            "--git-dir={}",
            crate::modules::git::utils::display_path(dir)
        );
        // These namespaces and their reflogs disappear with the registration.
        // HEAD and a branch selected for deletion can also have reset commits.
        let private = [
            "--glob=refs/worktree",
            "--glob=refs/rewritten",
            "--glob=refs/bisect",
        ];
        // File-backed reflogs expose both endpoints, including entries
        // separated by gaps after expiration. Never assume a different ref
        // backend has empty logs just because it has no logs/ directory.
        let format = read_git(repo, &[&admin, "rev-parse", "--show-ref-format"], None)?;
        match format.trim_ascii() {
            b"files" => {}
            b"--show-ref-format" if !common.join("reftable").try_exists()? => {}
            _ => return Err(GitError::Unsupported("unsupported ref storage")),
        }
        let mut tips = BTreeSet::new();
        let private_logs = dir.join("logs");
        if paths::directory(&private_logs)? {
            for (name, data) in recovery::read_files(&private_logs)? {
                if let Some(log) = data {
                    self.fingerprint.bytes(name.as_os_str().as_encoded_bytes());
                    self.fingerprint.bytes(&log);
                    reflog::collect(&log, &mut tips)?;
                }
            }
        }
        if let Some(branch) = entry
            .branch
            .as_deref()
            .filter(|_| self.review.state.options.delete_branch)
        {
            let (log, bytes) = reflog::BranchLog::read(common, branch)?;
            reflog::collect(&bytes, &mut tips)?;
            self.fingerprint.bytes(&bytes);
            self.review.branch_log = Some(log);
        }
        if let Some(head) = &entry.head {
            tips.remove(head);
        }
        // --all includes private refs of this checkout. Count them as sources
        // instead, even without a reflog. The current HEAD is reviewed separately.
        let mut args = vec![
            admin.as_str(),
            "rev-list",
            "--not",
            "--exclude=refs/worktree/*",
            "--exclude=refs/rewritten/*",
            "--exclude=refs/bisect/*",
            "--all",
            "--not",
        ];
        args.extend(private);
        args.extend(["--stdin", "--"]);
        let input = tips.into_iter().collect::<Vec<_>>().join("\n");
        let commits = read_git(repo, &args, Some(input.into_bytes()))?;
        self.commits(&commits, report, true);
        Ok(())
    }

    pub(super) fn commits(
        &mut self,
        bytes: &[u8],
        report: &mut WorktreeRemoveReport,
        reflog: bool,
    ) {
        let first = self.review.unique_commits.len();
        for line in bytes.split(|b| *b == b'\n').filter(|s| !s.is_empty()) {
            let Some(oid) = std::str::from_utf8(line).ok().filter(|h| history::oid(h)) else {
                report.inconclusive.push("unmerged-commits".into());
                return;
            };
            self.review.unique_commits.push(oid.into());
        }
        report.unmerged_commits = self.review.unique_commits.len() as u32;
        // A squash keeps content, not the original commits. They stop being
        // reachable if the branch also goes, or if this is a detached HEAD.
        let at_risk = reflog
            || self.review.comparison.merged != WorktreeMerged::Yes
            || self.review.state.options.delete_branch
            || report.branch.is_none();
        if at_risk && self.review.unique_commits.len() > first {
            if !report.blockers.contains(&RemoveBlocker::Unmerged) {
                report.blockers.push(RemoveBlocker::Unmerged);
            }
            self.review.losses.extend(
                self.review.unique_commits[first..]
                    .iter()
                    .map(|oid| WorktreeLoss::Commit { oid: oid.clone() }),
            );
        }
    }

    pub(super) fn finish(
        mut self,
        report: &mut WorktreeRemoveReport,
    ) -> Result<WorktreeRemovalReview> {
        if !self.review.operations.is_empty() {
            report.blockers.push(RemoveBlocker::Operation);
        }
        if !self.review.submodules.is_empty() {
            report.blockers.push(RemoveBlocker::Submodule);
        }
        if !self.review.nested_repositories.is_empty() {
            report.blockers.push(RemoveBlocker::NestedRepository);
        }
        self.fingerprint
            .json(&(&self.review, &report.blockers, &report.inconclusive))?;
        self.review.state.fingerprint = self.fingerprint.finish();
        self.review.safe = report.blockers.is_empty() && report.inconclusive.is_empty();
        Ok(self.review)
    }
}

fn can_delete_branch(
    entry: &WorktreeEntry,
    entries: &[WorktreeEntry],
    default: &WorktreeDefault,
    common: &Path,
) -> Result<bool> {
    let Some(name) = entry
        .branch
        .as_deref()
        .filter(|s| refs::is_plausible_ref_name(s))
    else {
        return Ok(false);
    };
    let other_checkout = entries
        .iter()
        .any(|e| e.path != entry.path && e.branch.as_deref() == Some(name));
    let selected = matches!(default, WorktreeDefault::Known { reference, .. } if *reference == format!("refs/heads/{name}"));
    Ok(!other_checkout
        && !selected
        && !entry.detached
        && entry.head.is_some()
        && !super::reservations::reserved(common, name)?)
}

pub(super) fn delete_branch(
    main: &ResolvedGitDirectory,
    entry: &WorktreeEntry,
    reviewed: Option<&reflog::BranchLog>,
) -> Result<()> {
    let (Some(branch), Some(head), Some(log)) = (&entry.branch, &entry.head, reviewed) else {
        return Err(GitError::InvalidRef("HEAD".into()));
    };
    if !refs::is_plausible_ref_name(branch) || !history::oid(head) {
        return Err(GitError::InvalidRef(branch.clone()));
    }
    reflog::delete_reviewed_branch(main, branch, head, log)
}

fn branch_stashes(repo: &ResolvedGitDirectory, branch: &str) -> Result<Vec<String>> {
    // A bare repository can have stashes from its linked checkouts. Git
    // refuses "stash list" there, but the reflog is shared by all of them.
    let exists = super::inspect_local(
        repo,
        super::os_args(["show-ref", "--verify", "--quiet", "refs/stash"]),
        None,
        1024,
    )?;
    if exists.exit_code == Some(1)
        && exists.stderr.is_empty()
        && !exists.timed_out
        && !exists.truncated
    {
        return Ok(Vec::new());
    }
    super::ensure_success(&exists, "check the stash ref")?;
    let bytes = read_git(
        repo,
        &[
            "reflog",
            "show",
            "-z",
            "--format=%H%x00%gs",
            "refs/stash",
            "--",
        ],
        None,
    )?;
    let mut fields = bytes
        .strip_suffix(&[0])
        .ok_or(GitError::Unsupported("incomplete stash list"))?
        .split(|b| *b == 0);
    let mut stashes = Vec::new();
    let wip = format!("WIP on {branch}:");
    let named = format!("On {branch}:");
    while let Some(oid) = fields.next() {
        let invalid = || GitError::command("git stash list", "incomplete stash record");
        let subject = fields.next().ok_or_else(invalid)?;
        let oid = std::str::from_utf8(oid)
            .ok()
            .filter(|o| history::oid(o))
            .ok_or_else(invalid)?;
        if subject.starts_with(wip.as_bytes()) || subject.starts_with(named.as_bytes()) {
            stashes.push(oid.to_owned());
        }
    }
    Ok(stashes)
}
