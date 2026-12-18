//! A saved index stores object IDs, not the contents of staged files. Protect
//! its base and the objects outside that tree until the index is restored or
//! deliberately discarded. A retained index keeps the refs for recovery.

use std::collections::BTreeSet;
use std::fmt::Write;
use std::path::Path;

use crate::modules::git::overview::{history, read_git};
use crate::modules::git::utils::{display_path, ResolvedGitDirectory};
use crate::modules::git::worktree::removal::WorktreeRemovalReview;
use crate::modules::git::{
    checkpoint, errors::GitError, errors::Result, plumbing::os_args, process,
};
use crate::modules::workspace::WorkspaceEnv;

const MAX_RECOVERY_OBJECTS: usize = 4096;

pub(in crate::modules::git::worktree) fn check_capacity(
    repo: &ResolvedGitDirectory,
    dir: &Path,
    review: &WorktreeRemovalReview,
) -> Result<()> {
    if RecoveryRefs::reviewed_objects(repo, dir, review)?.is_none() {
        return Err(GitError::command(
            "worktree",
            "HEAD changed. Refresh the list.",
        ));
    }
    Ok(())
}

fn check_count(count: usize) -> Result<()> {
    if count > MAX_RECOVERY_OBJECTS {
        return Err(GitError::command(
            "worktree",
            format!("{count} recovery objects exceed the limit of {MAX_RECOVERY_OBJECTS}. Save staged work and private commits first."),
        ));
    }
    Ok(())
}

pub(super) struct RecoveryRefs {
    repo: ResolvedGitDirectory,
    pub prefix: String,
    objects: BTreeSet<String>,
}

impl RecoveryRefs {
    pub fn protect(
        common: &Path,
        dir: &Path,
        name: &str,
        review: &WorktreeRemovalReview,
    ) -> Result<Option<Self>> {
        let repo = ResolvedGitDirectory {
            workspace: WorkspaceEnv::Local,
            git_path: display_path(common),
            local_path: common.to_owned(),
        };
        let Some(objects) = Self::reviewed_objects(&repo, dir, review)? else {
            return Ok(None);
        };
        let refs = Self {
            repo,
            prefix: format!("refs/terax/recovery/{name}/"),
            objects,
        };
        refs.update("create")?;
        Ok(Some(refs))
    }

    fn reviewed_objects(
        repo: &ResolvedGitDirectory,
        dir: &Path,
        review: &WorktreeRemovalReview,
    ) -> Result<Option<BTreeSet<String>>> {
        let mut objects = Self::index_objects(repo, dir)?;
        // A symbolic HEAD can stay byte-for-byte identical while its branch
        // advances. rev-list included the current commit with the staged objects.
        if !review
            .state
            .head
            .as_ref()
            .is_some_and(|head| objects.contains(head))
        {
            return Ok(None);
        }
        // A private ref or either side of a reflog record can be the last
        // reference to a commit. Keep these recoverable along with the index.
        objects.extend(review.unique_commits.iter().cloned());
        check_count(objects.len())?;
        Ok(Some(objects))
    }

    fn index_objects(repo: &ResolvedGitDirectory, dir: &Path) -> Result<BTreeSet<String>> {
        let admin = format!("--git-dir={}", display_path(dir));
        // Limit traversal to HEAD and the indexed objects outside its tree.
        // Putting --no-walk before a negative revision still walks ancestors.
        let raw = read_git(
            repo,
            &[
                &admin,
                "rev-list",
                "--objects",
                "--no-object-names",
                "--single-worktree",
                "--indexed-objects",
                "--max-count=1",
                "HEAD",
                "--not",
                "HEAD^{tree}",
                "--",
            ],
            None,
        )?;
        Self::parse_ids(&raw)
    }

    fn parse_ids(raw: &[u8]) -> Result<BTreeSet<String>> {
        let mut objects = BTreeSet::new();
        for line in raw.split(|b| *b == b'\n').filter(|line| !line.is_empty()) {
            let oid = std::str::from_utf8(line)
                .ok()
                .filter(|s| history::oid(s))
                .ok_or(GitError::Unsupported(
                    "could not identify the recovery objects",
                ))?;
            objects.insert(oid.to_owned());
        }
        Ok(objects)
    }

    pub fn keep_late_objects(&self, dir: &Path, tips: BTreeSet<String>) -> Result<()> {
        let mut objects = Self::index_objects(&self.repo, dir)?;
        let admin = format!("--git-dir={}", display_path(dir));
        let private = read_git(
            &self.repo,
            &[
                &admin,
                "for-each-ref",
                "--format=%(objectname)",
                "refs/worktree/",
                "refs/rewritten/",
                "refs/bisect/",
            ],
            None,
        )?;
        objects.extend(Self::parse_ids(&private)?);
        objects.extend(tips);
        objects.retain(|oid| !self.objects.contains(oid));
        if objects.is_empty() {
            return Ok(());
        }
        check_count(objects.len())?;
        Self {
            repo: self.repo.clone(),
            prefix: format!("{}latest/", self.prefix),
            objects,
        }
        .update("create")
    }

    pub fn release(&self) -> Result<()> {
        self.update("delete")
    }

    fn update(&self, action: &str) -> Result<()> {
        let mut input = String::new();
        for (i, oid) in self.objects.iter().enumerate() {
            writeln!(input, "{action} {}{i} {oid}", self.prefix).expect("write ref command");
        }
        // Like checkpoints, these internal refs should not run project hooks.
        // Compare every oid on deletion so a changed ref is never overwritten.
        let hooks = tempfile::tempdir()?;
        let mut args = checkpoint::plumbing_config(hooks.path());
        args.extend(os_args(["update-ref", "--stdin", "--no-deref"]));
        let result = process::inspect_local(&self.repo, args, Some(input.into_bytes()), 4096)?;
        process::ensure_success(&result, "protect worktree objects")
    }
}
