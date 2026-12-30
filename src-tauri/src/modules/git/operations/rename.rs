use std::ffi::OsString;
use std::fs::{self, File};
use std::path::PathBuf;

use crate::modules::git::errors::{GitError, Result};
use crate::modules::git::process::{ensure_success, run_git, run_git_with, RunOptions};
use crate::modules::git::types::DEFAULT_TIMEOUT_SECS;
use crate::modules::git::utils::{git_arg, ResolvedGitDirectory};
use crate::modules::workspace::{resolve_path, WorkspaceRegistry};

/// A rename adds its old path to the reset. Another Git client must not
/// stage a replacement there between checking the pair and resetting it.
pub(super) struct RenameIndex {
    index: PathBuf,
    lock: tempfile::TempPath,
    git_path: OsString,
}

impl RenameIndex {
    pub(super) fn acquire(
        registry: &WorkspaceRegistry,
        repo: &ResolvedGitDirectory,
    ) -> Result<Self> {
        let out = run_git(
            &repo.workspace,
            Some(&repo.git_path),
            ["rev-parse", "--absolute-git-dir"],
            DEFAULT_TIMEOUT_SECS,
        )?;
        ensure_success(&out, "git rev-parse failed")?;
        let path = std::str::from_utf8(&out.stdout)
            .ok()
            .and_then(|s| s.strip_suffix('\n'))
            .filter(|s| !out.truncated && !s.contains(['\n', '\r']) && !s.is_empty())
            .ok_or_else(|| GitError::command("git reset", "Invalid Git directory."))?;
        if repo.workspace.is_wsl() && (!path.starts_with('/') || path.contains(['\\', ':'])) {
            return Err(GitError::InvalidPath(path.into()));
        }
        let dir = resolve_path(path, &repo.workspace);
        if !dir.is_absolute() {
            return Err(GitError::InvalidPath(path.into()));
        }
        let dir = fs::canonicalize(dir)?;
        if !registry.is_authorized(&dir) {
            return Err(GitError::PathOutsideWorkspace(dir));
        }
        let index = dir.join("index");
        // Use Git's own lock name and exclusive creation. Dropping the
        // temporary path releases the lock on every error.
        let mut copy = tempfile::Builder::new()
            .prefix("index.lock")
            .rand_bytes(0)
            .tempfile_in(&dir)?;
        if !fs::symlink_metadata(&index)?.is_file() {
            return Err(GitError::SymlinkRejected(index));
        }
        let mut original = File::open(&index)?;
        let modified = original.metadata()?.modified()?;
        std::io::copy(&mut original, &mut copy)?;
        // A newer timestamp can hide same-size changes from Git's stat cache.
        copy.as_file().set_modified(modified)?;
        let lock = copy.into_temp_path();
        let git_path = if repo.workspace.is_wsl() {
            format!("{path}/index.lock").into()
        } else {
            git_arg(&lock)
        };
        Ok(Self {
            index,
            lock,
            git_path,
        })
    }

    pub(super) fn reset(&self, repo: &ResolvedGitDirectory, paths: &[String]) -> Result<()> {
        // A private reset must not expire the shared base still in use by
        // the original index. Publishing the new index can still fail.
        let args = super::index_args(
            &["-c", "splitIndex.sharedIndexExpire=never", "reset", "HEAD"],
            paths,
        );
        let output = run_git_with(
            &repo.workspace,
            Some(&repo.git_path),
            args,
            DEFAULT_TIMEOUT_SECS,
            RunOptions {
                locked_index: Some(self.git_path.clone()),
                ..Default::default()
            },
        )?;
        ensure_success(&output, "git reset failed")
    }

    pub(super) fn commit(self) -> Result<()> {
        self.lock
            .persist(self.index)
            .map_err(|e| GitError::Io(e.error))
    }
}
