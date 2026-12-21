use crate::modules::git::branch;
use crate::modules::git::errors::{GitError, Result};
use crate::modules::git::plumbing::{os_args, run, run_ok};
use crate::modules::git::process::ensure_success;
use crate::modules::git::refs::is_plausible_ref_name;
use crate::modules::git::types::{GitCommitResult, GitOutput, GitPushResult};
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

    pub fn index_stamp(
        &self,
        repo: &ResolvedGitDirectory,
    ) -> Result<Option<(u64, std::time::SystemTime)>> {
        let admin = crate::modules::workspace::resolve_path(&self.admin, &repo.workspace);
        match std::fs::symlink_metadata(admin.join("index")) {
            Ok(meta) if meta.is_file() => Ok(Some((meta.len(), meta.modified()?))),
            Ok(_) => Err(changed()),
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(None),
            Err(error) => Err(error.into()),
        }
    }

    pub fn committed(&self, repo: &ResolvedGitDirectory, amend: bool) -> Result<GitCommitResult> {
        let unconfirmed = || {
            GitError::command(
                "Git committed changes",
                "the new revision could not be verified. Check history before committing again",
            )
        };
        let after = Self::read(repo).map_err(|_| unconfirmed())?;
        if self.admin != after.admin || self.branch != after.branch {
            return Err(unconfirmed());
        }
        let sha = after.head.ok_or_else(unconfirmed)?;
        let output = run(
            repo,
            os_args([
                "show",
                "-s",
                "--no-show-signature",
                "--format=%P%n%s",
                &sha,
                "--",
            ]),
        )
        .map_err(|_| unconfirmed())?;
        if output.exit_code != Some(0) || output.truncated || output.timed_out {
            return Err(unconfirmed());
        }
        let text = std::str::from_utf8(&output.stdout).map_err(|_| unconfirmed())?;
        let mut lines = text.lines();
        let parents = lines.next().ok_or_else(unconfirmed)?;
        if amend {
            let old = self.head.as_deref().ok_or_else(unconfirmed)?;
            let previous = run_ok(
                repo,
                os_args([
                    "show",
                    "-s",
                    "--no-show-signature",
                    "--format=%P",
                    old,
                    "--",
                ]),
                "cannot verify the amended commit",
            )
            .map_err(|_| unconfirmed())?;
            if previous.truncated || previous.stdout.strip_suffix(b"\n") != Some(parents.as_bytes())
            {
                return Err(unconfirmed());
            }
        } else if parents.split_ascii_whitespace().next() != self.head.as_deref() {
            return Err(unconfirmed());
        }
        Ok(GitCommitResult {
            commit_sha: sha,
            summary: lines.next().unwrap_or_default().into(),
        })
    }
}

#[derive(PartialEq, Eq)]
pub(super) struct Push {
    pub remote: String,
    pub branch: String,
    pub set_upstream: bool,
    pub destination: String,
    tracking: String,
}

impl Push {
    pub fn plan(repo: &ResolvedGitDirectory, checkout: &Checkout, publish: bool) -> Result<Self> {
        let local = checkout.branch.as_deref().ok_or_else(|| {
            GitError::command("git push", "HEAD is detached. Check out a branch first")
        })?;
        let tip = checkout
            .head
            .as_deref()
            .ok_or_else(|| GitError::command("git push", "commit a change before pushing"))?;
        let reference = format!("refs/heads/{local}");
        let format = concat!(
            "--format=%(refname)%00%(objectname)%00%(upstream)%00%(push:remotename)",
            "%00%(upstream:remotename)%00%(upstream:remoteref)%00%(push:remoteref)"
        );
        let output = run_ok(
            repo,
            os_args(["for-each-ref", format, &reference]),
            "cannot determine the push destination",
        )?;
        let mut fields = single_line(&output)?.split('\0');
        if fields.next() != Some(reference.as_str()) || fields.next() != Some(tip) {
            return Err(changed());
        }
        let tracking = fields.next().ok_or_else(changed)?;
        let configured = fields.next().ok_or_else(changed)?;
        let tracking_remote = fields.next().ok_or_else(changed)?;
        let tracking_branch = fields.next().ok_or_else(changed)?;
        let explicit = fields.next().ok_or_else(changed)?;
        let set_upstream = tracking.is_empty();
        if set_upstream && !publish {
            return Err(GitError::NoUpstream);
        }
        let remotes = branch::list_remotes(repo)?;
        let remote = if set_upstream {
            branch::push_remote_for(repo, local, &remotes)?
        } else {
            remotes.iter().find(|r| r.as_str() == configured).cloned()
        }
        .ok_or_else(|| {
            GitError::command(
                "git push",
                if remotes.is_empty() {
                    "no remote is configured"
                } else {
                    "no usable push remote. Check branch.pushRemote and remote.pushDefault"
                },
            )
        })?;
        let destination = if set_upstream {
            local.to_owned()
        } else {
            push_branch(
                repo,
                local,
                &remote,
                tracking_remote,
                tracking_branch,
                explicit,
            )?
        };
        Ok(Self {
            remote,
            branch: local.to_owned(),
            set_upstream,
            destination,
            tracking: tracking.into(),
        })
    }

    pub fn receipt(&self, out: &GitOutput) -> Result<GitPushResult> {
        let unconfirmed = || {
            GitError::command(
                "Push not confirmed",
                "check the remote branch before pushing again",
            )
        };
        if out.timed_out || out.truncated || out.exit_code.is_none() {
            return Err(unconfirmed());
        }
        let mut updates = out
            .stdout
            .split(|byte| *byte == b'\n')
            .filter(|line| line.get(1) == Some(&b'\t'));
        let update = updates.next();
        if updates.next().is_some() {
            return Err(unconfirmed());
        }
        if out.exit_code != Some(0) {
            return match ensure_success(out, "git push failed") {
                Err(GitError::AuthRequired(_)) => Err(GitError::AuthRequired("git push".into())),
                Err(GitError::HostKeyUnverified) => Err(GitError::HostKeyUnverified),
                _ if update.is_some_and(|line| line[0] == b'!') => Err(GitError::command(
                    "git push",
                    "the update was rejected. Check the remote branch and hooks",
                )),
                _ => Err(unconfirmed()),
            };
        }
        let line = update.ok_or_else(unconfirmed)?;
        if !matches!(line[0], b'*' | b' ' | b'=') {
            return Err(unconfirmed());
        }
        let pair = line
            .split(|byte| *byte == b'\t')
            .nth(1)
            .ok_or_else(unconfirmed)?;
        let (source, dest) = std::str::from_utf8(pair)
            .ok()
            .and_then(|s| s.split_once(':'))
            .ok_or_else(unconfirmed)?;
        let dest = dest
            .strip_prefix("refs/heads/")
            .filter(|s| is_plausible_ref_name(s))
            .ok_or_else(unconfirmed)?;
        if source.strip_prefix("refs/heads/") != Some(self.branch.as_str())
            || dest != self.destination
        {
            return Err(unconfirmed());
        }
        Ok(GitPushResult {
            remote: Some(self.remote.clone()),
            branch: Some(dest.into()),
            pushed: line[0] != b'=',
        })
    }
}

fn push_branch(
    repo: &ResolvedGitDirectory,
    local: &str,
    remote: &str,
    tracking_remote: &str,
    tracking_branch: &str,
    explicit: &str,
) -> Result<String> {
    let unsupported = || {
        GitError::Unsupported(
            "Check the push settings or push from the terminal to select a single branch.",
        )
    };
    let config = run(
        repo,
        os_args([
            "config",
            "--null",
            "--get-regexp",
            r"^(push\.default|remote\..*\.push)$",
        ]),
    )?;
    if config.timed_out || config.truncated || !matches!(config.exit_code, Some(0 | 1)) {
        return Err(unsupported());
    }
    let push_key = format!("remote.{remote}.push");
    let mut mode = "simple";
    let mut custom = false;
    let settings = std::str::from_utf8(&config.stdout).map_err(|_| unsupported())?;
    for entry in settings.split_terminator('\0') {
        let (key, value) = entry.split_once('\n').ok_or_else(unsupported)?;
        if key == "push.default" {
            mode = value;
        } else if key == push_key {
            if custom || value.starts_with('+') || explicit.is_empty() {
                return Err(unsupported());
            }
            custom = true;
        }
    }
    let target = if custom {
        explicit
    } else {
        match mode.to_ascii_lowercase().as_str() {
            "current" => return Ok(local.into()),
            "simple" if remote != tracking_remote => return Ok(local.into()),
            "simple" if tracking_branch.strip_prefix("refs/heads/") == Some(local) => {
                tracking_branch
            }
            "upstream" | "tracking" if remote == tracking_remote => tracking_branch,
            _ => return Err(unsupported()),
        }
    };
    target
        .strip_prefix("refs/heads/")
        .filter(|s| is_plausible_ref_name(s))
        .map(str::to_owned)
        .ok_or_else(unsupported)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_a_complete_receipt_for_the_selected_branch_confirms_a_push() {
        let plan = Push {
            branch: "main".into(),
            destination: "topic".into(),
            tracking: "refs/remotes/origin/main".into(),
            remote: "fork".into(),
            set_upstream: false,
        };
        let update = b" \trefs/heads/main:refs/heads/topic\told..new\n";
        let mut output = GitOutput {
            stdout: update.to_vec(),
            stderr: vec![],
            exit_code: Some(0),
            timed_out: false,
            truncated: false,
        };
        assert!(plan.receipt(&output).unwrap().pushed);
        output.timed_out = true;
        assert!(plan.receipt(&output).is_err());
        output.timed_out = false;
        output.truncated = true;
        assert!(plan.receipt(&output).is_err());
        output.truncated = false;
        output.exit_code = None;
        assert!(plan.receipt(&output).is_err());
        output.exit_code = Some(0);
        for stdout in [
            b"".as_slice(),
            b"*\trefs/heads/main:refs/heads/peer\tok\n",
            b"*\trefs/heads/other:refs/heads/topic\tok\n",
        ] {
            output.stdout = stdout.to_vec();
            assert!(plan.receipt(&output).is_err());
        }
        output.stdout = update.repeat(2);
        assert!(plan.receipt(&output).is_err());
        output.exit_code = Some(1);
        for line in [
            "!\trefs/heads/main:refs/heads/topic\t[remote failure] (remote failed to report status)",
            "!\trefs/heads/main:refs/heads/peer\t[rejected] (stale info)",
            "!\trefs/heads/main:refs/heads/topic\t",
        ] {
            output.stdout = line.as_bytes().to_vec();
            assert!(matches!(plan.receipt(&output), Err(GitError::CommandFailed { context: "Push not confirmed", .. })));
        }
        for status in ["[rejected]", "[remote rejected]"] {
            output.stdout =
                format!("!\trefs/heads/main:refs/heads/topic\t{status} (refused)\n").into_bytes();
            assert!(matches!(
                plan.receipt(&output),
                Err(GitError::CommandFailed {
                    context: "git push",
                    ..
                })
            ));
        }
    }
}
