use crate::modules::git::errors::{GitError, Result};
use crate::modules::git::plumbing::{os_args, run, run_ok};
use crate::modules::git::refs::is_plausible_ref_name;
use crate::modules::git::types::{GitCommitResult, GitOutput};
use crate::modules::git::utils::ResolvedGitDirectory;

fn changed() -> GitError {
    GitError::command("Git target changed", "refresh the checkout and try again")
}

fn single_line(out: &GitOutput) -> Result<&str> {
    let line = std::str::from_utf8(&out.stdout)
        .map_err(|_| changed())?
        .trim_end_matches(['\r', '\n']);
    if out.truncated || out.timed_out || line.is_empty() || line.contains(['\r', '\n']) {
        return Err(changed());
    }
    Ok(line)
}

#[derive(PartialEq, Eq)]
pub(super) struct Checkout {
    admin: String,
    branch: Option<String>,
    head: Option<String>,
}

impl Checkout {
    pub fn read(repo: &ResolvedGitDirectory) -> Result<Self> {
        let out = run(
            repo,
            os_args([
                "rev-parse",
                "--show-prefix",
                "--absolute-git-dir",
                "--verify",
                "--quiet",
                "HEAD^{commit}",
            ]),
        )?;
        let mut lines = std::str::from_utf8(&out.stdout)
            .map_err(|_| changed())?
            .lines();
        if out.truncated || out.timed_out || lines.next() != Some("") {
            return Err(changed());
        }
        let admin = lines
            .next()
            .filter(|s| !s.is_empty())
            .ok_or_else(changed)?
            .to_owned();
        let head = match (out.exit_code, lines.next()) {
            (Some(0), Some(s)) if matches!(s.len(), 40 | 64) && super::sha_is_safe(s) => {
                Some(s.to_owned())
            }
            (Some(1), None) => None,
            _ => return Err(changed()),
        };
        if lines.next().is_some() {
            return Err(changed());
        }
        let symbolic = run(repo, os_args(["symbolic-ref", "--quiet", "HEAD"]))?;
        let branch = match symbolic.exit_code {
            Some(0) => Some(
                single_line(&symbolic)?
                    .strip_prefix("refs/heads/")
                    .filter(|s| is_plausible_ref_name(s))
                    .ok_or_else(changed)?
                    .to_owned(),
            ),
            Some(1) if head.is_some() && !symbolic.timed_out => None,
            _ => return Err(changed()),
        };
        Ok(Self {
            admin,
            branch,
            head,
        })
    }

    pub fn confirm(&self, repo: &ResolvedGitDirectory) -> Result<()> {
        if Self::read(repo)? != *self {
            return Err(changed());
        }
        Ok(())
    }

    pub fn staged_tree(repo: &ResolvedGitDirectory) -> Result<String> {
        let out = run_ok(
            repo,
            os_args(["write-tree"]),
            "cannot identify the staged tree",
        )?;
        let tree = single_line(&out)?;
        if !matches!(tree.len(), 40 | 64) || !super::sha_is_safe(tree) {
            return Err(changed());
        }
        Ok(tree.to_owned())
    }

    pub fn committed(
        &self,
        repo: &ResolvedGitDirectory,
        tree: &str,
        amend: bool,
        receipt: &GitOutput,
    ) -> Result<GitCommitResult> {
        let unconfirmed = || {
            GitError::command(
                "Git committed changes",
                "the new revision could not be verified. Check history before committing again",
            )
        };
        let after = Self::read(repo).map_err(|_| unconfirmed())?;
        let sha = after.head.ok_or_else(unconfirmed)?;
        if self.admin != after.admin
            || self.branch != after.branch
            || !reports_commit(receipt, &sha)
        {
            return Err(unconfirmed());
        }
        let mut args = os_args([
            "show",
            "-s",
            "--no-walk=unsorted",
            "--no-show-signature",
            "--no-notes",
            "--no-color",
            "--format=%H%x00%T%x00%P%x00%s",
            &sha,
        ]);
        if amend {
            args.push(self.head.as_deref().ok_or_else(unconfirmed)?.into());
        }
        args.push("--".into());
        let output = run(repo, args).map_err(|_| unconfirmed())?;
        if output.exit_code != Some(0) || output.truncated || output.timed_out {
            return Err(unconfirmed());
        }
        let text = std::str::from_utf8(&output.stdout).map_err(|_| unconfirmed())?;
        let mut lines = text.lines();
        let mut current = lines.next().ok_or_else(unconfirmed)?.splitn(4, '\0');
        if current.next() != Some(sha.as_str()) || current.next() != Some(tree) {
            return Err(unconfirmed());
        }
        let parents = current.next().ok_or_else(unconfirmed)?;
        let summary = current.next().ok_or_else(unconfirmed)?;
        if amend {
            if self.head.as_ref() != Some(&sha) {
                let mut old = lines.next().ok_or_else(unconfirmed)?.splitn(4, '\0');
                if old.next() != self.head.as_deref() || old.nth(1) != Some(parents) {
                    return Err(unconfirmed());
                }
            }
        } else if parents.split_ascii_whitespace().next() != self.head.as_deref() {
            return Err(unconfirmed());
        }
        Ok(GitCommitResult {
            commit_sha: sha,
            summary: summary.into(),
        })
    }
}

fn reports_commit(receipt: &GitOutput, sha: &str) -> bool {
    if receipt.truncated || !receipt.stdout.starts_with(b"[") {
        return false;
    }
    receipt
        .stdout
        .split(|b| *b == b'\n')
        .next()
        .and_then(|line| {
            line.split(|b| *b == b' ')
                .skip(1)
                .find_map(|field| field.strip_suffix(b"]"))
        })
        == Some(sha.as_bytes())
}

pub(super) fn edit_index(lock: &std::sync::Mutex<()>) -> Result<std::sync::MutexGuard<'_, ()>> {
    match lock.try_lock() {
        Ok(guard) => Ok(guard),
        Err(std::sync::TryLockError::Poisoned(e)) => Ok(e.into_inner()),
        Err(std::sync::TryLockError::WouldBlock) => Err(GitError::command(
            "Git checkout is busy",
            "refresh the staged files when the current operation finishes",
        )),
    }
}
