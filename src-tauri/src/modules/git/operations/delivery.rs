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

#[derive(PartialEq, Eq)]
pub(super) struct Push {
    pub remote: String,
    pub branch: String,
    pub set_upstream: bool,
    pub destination: String,
    tracking: String,
    tip: String,
    push_url: Vec<u8>,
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
        let settings = push_config(repo)?;
        let remote = if set_upstream {
            let remotes = branch::list_remotes(repo)?;
            branch::choose_push_remote(
                config_value(&settings, &format!("branch.{local}.pushremote")),
                config_value(&settings, "remote.pushdefault"),
                &remotes,
            )
        } else {
            is_plausible_ref_name(configured).then(|| configured.to_owned())
        }
        .ok_or_else(|| {
            GitError::command(
                "git push",
                "no usable push remote. Check the branch and remote settings",
            )
        })?;
        let url = run(
            repo,
            os_args(["remote", "get-url", "--push", "--all", "--", &remote]),
        )?;
        let url_line = url.stdout.strip_suffix(b"\n").unwrap_or(&url.stdout);
        let url_line = url_line.strip_suffix(b"\r").unwrap_or(url_line);
        if url.timed_out
            || url.truncated
            || url.exit_code != Some(0)
            || url_line.is_empty()
            || url_line.contains(&b'\n')
            || url_line.contains(&b'\r')
        {
            return Err(GitError::Unsupported(
                "Select a remote with one push URL or push from the terminal.",
            ));
        }
        let destination = if set_upstream {
            local.to_owned()
        } else {
            push_branch(
                &settings,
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
            tip: tip.into(),
            push_url: url.stdout,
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
        let Some(line) = updates.next() else {
            return match ensure_success(out, "git push failed") {
                Err(GitError::AuthRequired(_)) => Err(GitError::AuthRequired("git push".into())),
                Err(GitError::HostKeyUnverified) => Err(GitError::HostKeyUnverified),
                _ => Err(unconfirmed()),
            };
        };
        if updates.next().is_some() || !out.stdout.ends_with(b"\n") {
            return Err(unconfirmed());
        }
        let line = std::str::from_utf8(line)
            .map_err(|_| unconfirmed())?
            .trim_end_matches('\r');
        let mut fields = line.split('\t');
        let flag = fields.next().ok_or_else(unconfirmed)?;
        let (source, dest) = fields
            .next()
            .and_then(|pair| pair.split_once(':'))
            .ok_or_else(unconfirmed)?;
        let summary = fields
            .next()
            .filter(|s| !s.is_empty())
            .ok_or_else(unconfirmed)?;
        if fields.next().is_some()
            || source.strip_prefix("refs/heads/") != Some(self.branch.as_str())
            || dest.strip_prefix("refs/heads/") != Some(self.destination.as_str())
        {
            return Err(unconfirmed());
        }
        let pushed = match (out.exit_code, flag) {
            (Some(0), "*") if summary == "[new branch]" => true,
            (Some(0), "=") if summary == "[up to date]" => false,
            (Some(0), " ")
                if summary.split_once("..").is_some_and(|(old, new)| {
                    super::sha_is_safe(old) && !new.is_empty() && self.tip.starts_with(new)
                }) =>
            {
                true
            }
            (Some(code), "!") if code != 0 && rejected(summary) => {
                return Err(GitError::command(
                    "git push",
                    "the update was rejected. Check the remote branch and hooks",
                ));
            }
            _ => return Err(unconfirmed()),
        };
        Ok(GitPushResult {
            remote: Some(self.remote.clone()),
            branch: Some(self.destination.clone()),
            pushed,
        })
    }
}

fn rejected(summary: &str) -> bool {
    let (kind, detail) = summary.split_once(" (").unwrap_or((summary, ""));
    matches!(kind, "[rejected]" | "[remote rejected]")
        && (summary == kind || detail.ends_with(')') && detail.len() > 1)
}

fn push_config(repo: &ResolvedGitDirectory) -> Result<String> {
    let output = run(
        repo,
        os_args([
            "config",
            "--null",
            "--get-regexp",
            r"^(push\.default|remote\.pushdefault|branch\..*\.pushremote|remote\..*\.push)$",
        ]),
    )?;
    if output.timed_out || output.truncated || !matches!(output.exit_code, Some(0 | 1)) {
        return Err(changed());
    }
    String::from_utf8(output.stdout).map_err(|_| changed())
}

fn config_value<'a>(config: &'a str, key: &str) -> Option<&'a str> {
    config.split_terminator('\0').rev().find_map(|entry| {
        let (name, value) = entry.split_once('\n')?;
        (key == name).then_some(value)
    })
}

fn push_branch(
    settings: &str,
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
    let push_key = format!("remote.{remote}.push");
    let mut mode = "simple";
    let mut custom = false;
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
            tip: "fedcba9".into(),
            push_url: b"fixture".to_vec(),
            set_upstream: false,
        };
        let update = b" \trefs/heads/main:refs/heads/topic\t0123abc..fedcba9\n";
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
            b" \trefs/heads/main:refs/heads/topic\t0123abc..1234567\n",
            b"=\trefs/heads/main:refs/heads/topic\t\n",
            b"*\trefs/heads/main:refs/heads/topic\t[new branch]\tunexpected\n",
        ] {
            output.stdout = stdout.to_vec();
            assert!(plan.receipt(&output).is_err());
        }
        output.stdout = update.repeat(2);
        assert!(plan.receipt(&output).is_err());
        output.exit_code = Some(1);
        for line in [
            "!\trefs/heads/main:refs/heads/topic\t[remote failure] (remote failed to report status)",
            "!\trefs/heads/main:refs/heads/topic\t[remote rejected] (",
            "!\trefs/heads/main:refs/heads/topic\t[rejected] (partial\n",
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
