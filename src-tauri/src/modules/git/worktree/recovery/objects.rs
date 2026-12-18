//! A saved index stores object IDs, not the contents of staged files. Protect
//! its base and the objects outside that tree until the index is restored or
//! deliberately discarded. A retained index keeps the refs for recovery.

use std::collections::BTreeSet;
use std::fmt::Write;
use std::path::Path;

use crate::modules::git::overview::{history, read_git};
use crate::modules::git::utils::{display_path, ResolvedGitDirectory};
use crate::modules::git::{
    checkpoint, errors::GitError, errors::Result, plumbing::os_args, process,
};
use crate::modules::workspace::WorkspaceEnv;

pub(super) struct RecoveryRefs {
    repo: ResolvedGitDirectory,
    pub prefix: String,
    objects: BTreeSet<String>,
}

impl RecoveryRefs {
    pub fn protect(common: &Path, dir: &Path, name: &str) -> Result<Self> {
        let repo = ResolvedGitDirectory {
            workspace: WorkspaceEnv::Local,
            git_path: display_path(common),
            local_path: common.to_owned(),
        };
        let admin = format!("--git-dir={}", display_path(dir));
        // Avoid walking the commit history or creating a ref for every clean
        // file in a large checkout. The index may contain unmerged stages.
        let raw = read_git(
            &repo,
            &[
                &admin,
                "rev-list",
                "--objects",
                "--no-object-names",
                "--single-worktree",
                "--indexed-objects",
                "--no-walk",
                "HEAD",
                "--not",
                "HEAD^{tree}",
                "--",
            ],
            None,
        )?;
        let mut objects = BTreeSet::new();
        for line in raw.split(|b| *b == b'\n').filter(|line| !line.is_empty()) {
            let oid = std::str::from_utf8(line)
                .ok()
                .filter(|s| history::oid(s))
                .ok_or(GitError::Unsupported(
                    "could not identify the staged objects",
                ))?;
            objects.insert(oid.to_owned());
        }
        if objects.is_empty() || objects.len() > 4096 {
            return Err(GitError::Unsupported(
                "could not protect the index. Save staged work before removing the worktree.",
            ));
        }
        let refs = Self {
            repo,
            prefix: format!("refs/terax/recovery/{name}/"),
            objects,
        };
        refs.update("create")?;
        Ok(refs)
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
