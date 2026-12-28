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

#[derive(Debug, PartialEq, Eq)]
enum Receipt {
    Created,
    Updated,
    Current,
}

#[derive(PartialEq, Eq)]
pub(super) struct Push {
    pub remote: String,
    branch: String,
    set_upstream: bool,
    pub destination: String,
    tracking: String,
    published: String,
    pub tip: String,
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
            "%00%(upstream:remotename)%00%(upstream:remoteref)%00%(push:remoteref)",
            "%00%(refname:short)"
        );
        let output = run_ok(
            repo,
            os_args([
                "-c",
                "core.warnAmbiguousRefs=true",
                "for-each-ref",
                format,
                &reference,
            ]),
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
        let short = fields.next().ok_or_else(changed)?;
        let set_upstream = tracking.is_empty();
        if set_upstream && !publish {
            return Err(GitError::NoUpstream);
        }
        let settings = push_config(repo)?;
        if recursive_push(&settings) {
            return Err(GitError::Unsupported(
                "Push from the terminal to include submodules.",
            ));
        }
        let remote = if set_upstream {
            if ["remote", "merge"]
                .iter()
                .any(|key| config_value(&settings, &format!("branch.{local}.{key}")).is_some())
            {
                return Err(GitError::Unsupported(
                    "Check the branch's existing tracking settings before publishing.",
                ));
            }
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
                short,
            )?
        };
        Ok(Self {
            published: published_ref(&settings, &remote, &destination).ok_or(
                GitError::Unsupported(
                    "Cannot verify this remote's branch mapping. Push from the terminal.",
                ),
            )?,
            remote,
            branch: local.to_owned(),
            set_upstream,
            destination,
            tracking: tracking.into(),
            tip: tip.into(),
            push_url: url.stdout,
        })
    }

    pub fn confirm(
        &self,
        repo: &ResolvedGitDirectory,
        before: &Checkout,
        out: &GitOutput,
    ) -> Result<GitPushResult> {
        let receipt = self.receipt(out)?;
        if self.set_upstream || receipt != Receipt::Updated {
            self.verify_destination(repo)?;
        } else {
            self.check_urls(repo).map_err(|_| unconfirmed())?;
        }
        self.verify_refs(repo, before, false)?;
        if self.set_upstream {
            if Self::plan(repo, before, true).map_err(|_| unconfirmed())? != *self {
                return Err(unconfirmed());
            }
            before.confirm(repo).map_err(|_| unconfirmed())?;
            let tracking = format!("--set-upstream-to={}", self.published);
            let context = match receipt {
                Receipt::Current => "Remote branch already up to date",
                _ => "Branch published",
            };
            let failed =
                || GitError::command(context, "Check upstream settings before pushing again.");
            run_ok(
                repo,
                os_args(["branch", &tracking, "--", &self.branch]),
                "cannot set upstream",
            )
            .map_err(|_| failed())?;
            self.verify_refs(repo, before, true).map_err(|_| failed())?;
        }
        Ok(GitPushResult {
            remote: Some(self.remote.clone()),
            branch: Some(self.destination.clone()),
            pushed: receipt != Receipt::Current,
        })
    }

    fn verify_refs(
        &self,
        repo: &ResolvedGitDirectory,
        before: &Checkout,
        installed: bool,
    ) -> Result<()> {
        let tracking = self.published.as_str();
        let local = format!("refs/heads/{}", self.branch);
        let format = if installed {
            "--format=%(refname)%00%(objectname)%00%(upstream)%00%(symref)%00%(upstream:remotename)%00%(upstream:remoteref)"
        } else {
            "--format=%(refname)%00%(objectname)%00%(upstream)%00%(symref)"
        };
        let refs = run_ok(
            repo,
            os_args(["for-each-ref", "--sort=refname", format, &local, tracking]),
            "cannot verify the published branch",
        )
        .map_err(|_| unconfirmed())?;
        let (local_row, remote_row) = if installed {
            (
                format!(
                    "{local}\0{}\0{tracking}\0\0{}\0refs/heads/{}",
                    self.tip, self.remote, self.destination
                ),
                format!("{tracking}\0{}\0\0\0\0", self.tip),
            )
        } else {
            (
                format!("{local}\0{}\0{}\0", self.tip, self.tracking),
                format!("{tracking}\0{}\0\0", self.tip),
            )
        };
        let rows = std::str::from_utf8(&refs.stdout).map_err(|_| unconfirmed())?;
        if refs.truncated
            || refs.timed_out
            || !rows.lines().eq([local_row.as_str(), remote_row.as_str()])
            || before.confirm(repo).is_err()
        {
            return Err(unconfirmed());
        }
        Ok(())
    }

    pub fn check_tracking(&self, repo: &ResolvedGitDirectory) -> Result<()> {
        let out = run(
            repo,
            os_args(["symbolic-ref", "--quiet", "--no-recurse", &self.published]),
        )?;
        if out.exit_code != Some(1)
            || out.truncated
            || out.timed_out
            || !out.stdout.is_empty()
            || !out.stderr.is_empty()
        {
            return Err(GitError::Unsupported(
                "Check the remote-tracking ref before pushing. It must not be a symbolic ref.",
            ));
        }
        Ok(())
    }

    fn verify_destination(&self, repo: &ResolvedGitDirectory) -> Result<()> {
        match self.check_destination(repo) {
            Ok(Some(oid)) if oid == self.tip => Ok(()),
            _ => Err(unconfirmed()),
        }
    }

    fn check_urls(&self, repo: &ResolvedGitDirectory) -> Result<()> {
        let remote = self.remote.as_str();
        for args in [
            &["remote", "get-url", "--push", "--all", "--", remote][..],
            &["remote", "get-url", "--all", "--", remote][..],
        ] {
            let url = run(repo, os_args(args))?;
            if url.exit_code != Some(0)
                || url.timed_out
                || url.truncated
                || url.stdout != self.push_url
            {
                return Err(GitError::Unsupported(
                    "Use the terminal to push when the fetch and push URLs differ.",
                ));
            }
        }
        Ok(())
    }

    pub fn check_destination(&self, repo: &ResolvedGitDirectory) -> Result<Option<String>> {
        self.check_urls(repo)?;
        let remote = self.remote.as_str();
        let name = format!("refs/heads/{}", self.destination);
        let remote_head = format!("refs/remotes/{name}/HEAD");
        let out = super::run_git(
            &repo.workspace,
            Some(&repo.git_path),
            [
                "ls-remote",
                "--refs",
                "--exit-code",
                "--",
                remote,
                &name,
                &remote_head,
            ],
            super::NETWORK_TIMEOUT_SECS,
        )?;
        let unreadable = || GitError::command("git push", "cannot verify the remote destination");
        if out.timed_out {
            return Err(GitError::TimedOut("checking the push destination"));
        }
        if out.truncated {
            return Err(unreadable());
        }
        if out.exit_code == Some(2) && out.stdout.is_empty() && out.stderr.is_empty() {
            return Ok(None);
        }
        if let Err(error) = ensure_success(&out, "git ls-remote") {
            return Err(match error {
                GitError::AuthRequired(_) => GitError::AuthRequired("git push".into()),
                GitError::HostKeyUnverified => GitError::HostKeyUnverified,
                _ => unreadable(),
            });
        }
        let aliases = [
            format!("refs/{name}"),
            format!("refs/heads/{name}"),
            format!("refs/tags/{name}"),
            format!("refs/remotes/{name}"),
            remote_head,
        ];
        let rows = std::str::from_utf8(&out.stdout).map_err(|_| unreadable())?;
        if !rows.ends_with('\n') {
            return Err(unreadable());
        }
        let mut tip = None;
        for row in rows.lines() {
            let (oid, reference) = row.split_once('\t').ok_or_else(unreadable)?;
            if oid.len() != self.tip.len()
                || !super::sha_is_safe(oid)
                || !is_plausible_ref_name(reference)
            {
                return Err(unreadable());
            }
            if aliases.iter().any(|alias| alias == reference) {
                return Err(GitError::Unsupported(
                    "Multiple remote names can match this branch. Check the destination in the terminal.",
                ));
            }
            if reference == name && tip.replace(oid.to_owned()).is_some() {
                return Err(unreadable());
            }
        }
        Ok(tip)
    }

    fn receipt(&self, out: &GitOutput) -> Result<Receipt> {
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
            || source.strip_suffix("^{commit}") != Some(self.tip.as_str())
            || dest.strip_prefix("refs/heads/") != Some(self.destination.as_str())
        {
            return Err(unconfirmed());
        }
        match (out.exit_code, flag) {
            (Some(0), "*") if summary == "[new branch]" => Ok(Receipt::Created),
            (Some(0), "=") if summary == "[up to date]" => Ok(Receipt::Current),
            (Some(0), " ")
                if summary.split_once("..").is_some_and(|(old, new)| {
                    super::sha_is_safe(old) && !new.is_empty() && self.tip.starts_with(new)
                }) =>
            {
                Ok(Receipt::Updated)
            }
            (Some(code), "!") if code != 0 && rejected(summary) => Err(GitError::command(
                "git push",
                "the update was rejected. Check the remote branch and hooks",
            )),
            _ => Err(unconfirmed()),
        }
    }
}

fn unconfirmed() -> GitError {
    GitError::command(
        "Push not confirmed",
        "check the remote branch and local tracking settings before pushing again",
    )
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
            r"^(push\.(default|recursesubmodules)|submodule\.recurse|remote\.pushdefault|branch\..*\.(pushremote|remote|merge)|remote\..*\.(push|fetch))$",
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

fn recursive_push(settings: &str) -> bool {
    let mode = config_value(settings, "push.recursesubmodules")
        .or_else(|| config_value(settings, "submodule.recurse"));
    mode.is_some_and(|value| {
        !matches!(
            value.to_ascii_lowercase().as_str(),
            "no" | "false" | "off" | "0" | "check"
        )
    })
}

fn wildcard<'a>(pattern: &str, name: &'a str) -> Option<&'a str> {
    let (prefix, suffix) = pattern.split_once('*')?;
    name.strip_prefix(prefix)?.strip_suffix(suffix)
}

fn published_ref(settings: &str, remote: &str, branch: &str) -> Option<String> {
    let key = format!("remote.{remote}.fetch");
    let source = format!("refs/heads/{branch}");
    let mut matched = None;
    for row in settings.split_terminator('\0') {
        let (name, value) = row.split_once('\n')?;
        if name != key {
            continue;
        }
        if let Some(excluded) = value.strip_prefix('^') {
            if excluded == source || wildcard(excluded, &source).is_some() {
                return None;
            }
            continue;
        }
        let spec = value.strip_prefix('+').unwrap_or(value);
        let Some((from, to)) = spec.split_once(':') else {
            continue;
        };
        // Git stops at the first matching destination. A leading "main:"
        // prevents a later wildcard from recording the remote-tracking ref.
        if to.is_empty() && matched.is_some() {
            continue;
        }
        let reference = if let Some(name) = wildcard(from, &source) {
            let (left, right) = to.split_once('*')?;
            format!("{left}{name}{right}")
        } else if from == source {
            to.to_owned()
        } else {
            continue;
        };
        if matched.is_some()
            || !reference.starts_with("refs/remotes/")
            || !is_plausible_ref_name(&reference)
        {
            return None;
        }
        matched = Some(reference);
    }
    let matched = matched?;
    let owners = settings
        .split_terminator('\0')
        .filter_map(|row| row.split_once('\n'))
        .filter(|(key, _)| key.starts_with("remote.") && key.ends_with(".fetch"))
        .filter_map(|(_, value)| value.split_once(':'))
        .filter(|(_, target)| *target == matched.as_str() || wildcard(target, &matched).is_some())
        .take(2)
        .count();
    (owners == 1).then_some(matched)
}

fn push_branch(
    settings: &str,
    local: &str,
    remote: &str,
    tracking_remote: &str,
    tracking_branch: &str,
    explicit: &str,
    short: &str,
) -> Result<String> {
    let unsupported = || {
        GitError::Unsupported(
            "Check the push settings or push from the terminal to select a single branch.",
        )
    };
    let push_key = format!("remote.{remote}.push");
    let merge_key = format!("branch.{local}.merge");
    let mut merges = 0;
    let mut mode = "simple";
    let mut custom = None;
    for entry in settings.split_terminator('\0') {
        let (key, value) = entry.split_once('\n').ok_or_else(unsupported)?;
        if key == "push.default" {
            mode = value;
        } else if key == merge_key {
            merges += 1;
        } else if key == push_key {
            if custom.is_some() || value.starts_with('+') {
                return Err(unsupported());
            }
            custom = Some(value);
        }
    }
    let target = if let Some(spec) = custom {
        let (source, destination) = spec.split_once(':').ok_or_else(unsupported)?;
        let qualified = source.strip_prefix("refs/heads/");
        if qualified.is_some_and(|pattern| wildcard(pattern, local).is_some())
            && destination.starts_with("refs/heads/")
            && destination.contains('*')
        {
            explicit
        } else if (qualified == Some(local) || source == local && short == local)
            && (explicit.is_empty() || explicit == destination)
        {
            destination
        } else {
            return Err(unsupported());
        }
    } else {
        match mode.to_ascii_lowercase().as_str() {
            "current" => return Ok(local.into()),
            "simple" if remote != tracking_remote => return Ok(local.into()),
            "simple" | "upstream" | "tracking" if merges != 1 => return Err(unsupported()),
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
    fn restoring_the_local_tip_does_not_confirm_a_different_publication() {
        check_different_publication(Receipt::Created);
    }

    #[test]
    fn an_up_to_date_first_push_does_not_confirm_a_different_publication() {
        check_different_publication(Receipt::Current);
    }

    fn check_different_publication(expected: Receipt) {
        use crate::modules::git::testutil::{git_in, scratch, TestRepo};

        let repo = TestRepo::new();
        let (_keep, remote) = scratch();
        git_in(&remote, &["init", "-q", "--bare", "-b", "main"]);
        repo.git(&["remote", "add", "origin", &remote.to_string_lossy()]);
        repo.git(&[
            "config",
            "remote.origin.fetch",
            "+refs/heads/*:refs/remotes/team/*",
        ]);
        let root =
            super::super::authorized_repo_root(&repo.registry, &repo.path(), &repo.ws).unwrap();
        let before = Checkout::read(&root).unwrap();
        let plan = Push::plan(&root, &before, true).unwrap();
        assert_eq!(plan.published, "refs/remotes/team/main");

        let other = repo.git(&["commit-tree", "HEAD^{tree}", "-p", "HEAD", "-m", "other"]);
        let swap = |to: &str, from: &str| {
            repo.git(&["update-ref", "refs/heads/main", to.trim(), from.trim()]);
        };
        swap(&other, &plan.tip);
        if expected == Receipt::Current {
            repo.git(&["push", "origin", "refs/heads/main:refs/heads/main"]);
        }
        let output = run_ok(
            &root,
            os_args([
                "push",
                "--porcelain",
                "--no-follow-tags",
                "--set-upstream",
                "--",
                "origin",
                "refs/heads/main:refs/heads/main",
            ]),
            "fixture push",
        )
        .unwrap();
        swap(&plan.tip, &other);

        before.confirm(&root).unwrap();
        let flag = if expected == Receipt::Current {
            b'='
        } else {
            b'*'
        };
        assert!(output
            .stdout
            .split(|byte| *byte == b'\n')
            .any(|line| line.starts_with(&[flag, b'\t'])));
        assert!(plan.receipt(&output).is_err());
        assert_eq!(git_in(&remote, &["rev-parse", "refs/heads/main"]), other);
        assert!(matches!(
            plan.confirm(&root, &before, &output),
            Err(GitError::CommandFailed {
                context: "Push not confirmed",
                ..
            })
        ));
        repo.git(&["update-ref", &plan.published, &plan.tip, other.trim()]);
        assert_eq!(repo.git(&["rev-parse", "@{upstream}"]).trim(), plan.tip);
        assert_ne!(
            git_in(&remote, &["rev-parse", "refs/heads/main"]).trim(),
            plan.tip
        );
        assert!(matches!(
            plan.confirm(&root, &before, &output),
            Err(GitError::CommandFailed {
                context: "Push not confirmed",
                ..
            })
        ));

        // A second writer restores the destination before confirmation reads it.
        git_in(
            &remote,
            &["update-ref", "refs/heads/main", &plan.tip, other.trim()],
        );
        plan.verify_destination(&root).unwrap();
        before.confirm(&root).unwrap();
        assert!(matches!(
            plan.confirm(&root, &before, &output),
            Err(GitError::CommandFailed {
                context: "Push not confirmed",
                ..
            })
        ));
    }

    #[test]
    fn new_branch_verification_requires_the_exact_advertised_tip_and_destination() {
        use crate::modules::git::testutil::{git_in, scratch, TestRepo};

        let repo = TestRepo::new();
        let (_keep, remote) = scratch();
        git_in(&remote, &["init", "-q", "--bare", "-b", "main"]);
        repo.git(&["remote", "add", "origin", &remote.to_string_lossy()]);
        let root =
            super::super::authorized_repo_root(&repo.registry, &repo.path(), &repo.ws).unwrap();
        let before = Checkout::read(&root).unwrap();
        let plan = Push::plan(&root, &before, true).unwrap();
        assert!(plan.verify_destination(&root).is_err());
        let output = run_ok(
            &root,
            os_args(super::super::push_args("origin", &plan.tip, "main")),
            "fixture push",
        )
        .unwrap();
        assert!(plan.confirm(&root, &before, &output).unwrap().pushed);

        let plan = Push::plan(&root, &before, false).unwrap();
        let current = run_ok(
            &root,
            os_args(super::super::push_args("origin", &plan.tip, "main")),
            "fixture push",
        )
        .unwrap();
        assert!(!plan.confirm(&root, &before, &current).unwrap().pushed);

        git_in(
            &remote,
            &["config", "uploadpack.hideRefs", "refs/heads/main"],
        );
        assert!(plan.confirm(&root, &before, &output).is_err());
        assert!(plan.confirm(&root, &before, &current).is_err());
        git_in(&remote, &["config", "--unset", "uploadpack.hideRefs"]);
        let (_other, other) = scratch();
        repo.git(&[
            "remote",
            "set-url",
            "--push",
            "origin",
            &other.to_string_lossy(),
        ]);
        assert!(plan.confirm(&root, &before, &output).is_err());
        repo.git(&[
            "remote",
            "set-url",
            "--push",
            "origin",
            &remote.to_string_lossy(),
        ]);
        repo.git(&["remote", "set-url", "origin", &other.to_string_lossy()]);
        assert!(plan.confirm(&root, &before, &output).is_err());
    }

    #[test]
    fn fetch_only_entries_cannot_hide_or_replace_a_stored_mapping() {
        let map = |fetch: &str| published_ref(fetch, "origin", "main");
        let stored = "remote.origin.fetch\n+refs/heads/*:refs/remotes/team/*\0";
        let implicit = "remote.origin.fetch\nrefs/heads/main\0";
        let empty = "remote.origin.fetch\nrefs/heads/main:\0";
        let excluded = "remote.origin.fetch\n^refs/heads/main\0";
        let expected = Some("refs/remotes/team/main");
        assert_eq!(map(&format!("{implicit}{stored}")).as_deref(), expected);
        assert_eq!(map(&format!("{stored}{implicit}")).as_deref(), expected);
        assert_eq!(map(&format!("{stored}{empty}")).as_deref(), expected);
        assert_eq!(map(&format!("{empty}{stored}")), None);
        assert_eq!(map(implicit), None);
        assert_eq!(map(&format!("{stored}{implicit}{excluded}")), None);
        assert_eq!(map(&format!("{stored}{implicit}{stored}")), None);
    }

    #[test]
    fn publication_requires_a_single_remote_tracking_ref() {
        let map = |fetch: &str| published_ref(fetch, "origin", "team/topic");
        let custom = "remote.origin.fetch\n+refs/heads/team/*:refs/remotes/topics/*\0";
        let normal = "remote.origin.fetch\n+refs/heads/*:refs/remotes/origin/*\0";
        assert_eq!(map(custom).as_deref(), Some("refs/remotes/topics/topic"));
        assert_eq!(map(&format!("{normal}{custom}")), None);
        let overlap = "remote.peer.fetch\n+refs/heads/*:refs/remotes/topics/*\0";
        assert_eq!(map(&format!("{custom}{overlap}")), None);
        let other = "remote.peer.fetch\n+refs/heads/*:refs/remotes/peer/*\0";
        assert_eq!(
            map(&format!("{custom}{other}")).as_deref(),
            Some("refs/remotes/topics/topic")
        );
        assert_eq!(
            map("remote.other.fetch\n+refs/heads/*:refs/remotes/other/*\0"),
            None
        );
        assert_eq!(
            map("remote.origin.fetch\nrefs/heads/*:refs/heads/*\0"),
            None
        );
    }

    #[test]
    fn only_a_complete_receipt_for_the_selected_branch_confirms_a_push() {
        let plan = Push {
            branch: "main".into(),
            destination: "topic".into(),
            tracking: "refs/remotes/origin/main".into(),
            published: "refs/remotes/fork/topic".into(),
            remote: "fork".into(),
            tip: "fedcba9".into(),
            push_url: b"fixture".to_vec(),
            set_upstream: false,
        };
        let update = b" \tfedcba9^{commit}:refs/heads/topic\t0123abc..fedcba9\n";
        let mut output = GitOutput {
            stdout: update.to_vec(),
            stderr: vec![],
            exit_code: Some(0),
            timed_out: false,
            truncated: false,
        };
        assert_eq!(plan.receipt(&output).unwrap(), Receipt::Updated);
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
            b"*\trefs/heads/main:refs/heads/topic\t[new branch]\n",
            b"*\tdeadbeef^{commit}:refs/heads/topic\t[new branch]\n",
            b"*\tfedcba9^{commit}:refs/heads/peer\tok\n",
            b"*\trefs/heads/other:refs/heads/topic\tok\n",
            b" \tfedcba9^{commit}:refs/heads/topic\t0123abc..1234567\n",
            b"=\tfedcba9^{commit}:refs/heads/topic\t\n",
            b"*\tfedcba9^{commit}:refs/heads/topic\t[new branch]\tunexpected\n",
        ] {
            output.stdout = stdout.to_vec();
            assert!(plan.receipt(&output).is_err());
        }
        output.stdout = update.repeat(2);
        assert!(plan.receipt(&output).is_err());
        output.exit_code = Some(1);
        for line in [
            "!\tfedcba9^{commit}:refs/heads/topic\t[remote failure] (remote failed to report status)",
            "!\tfedcba9^{commit}:refs/heads/topic\t[remote rejected] (",
            "!\tfedcba9^{commit}:refs/heads/topic\t[rejected] (partial\n",
            "!\tfedcba9^{commit}:refs/heads/peer\t[rejected] (stale info)",
            "!\tfedcba9^{commit}:refs/heads/topic\t",
        ] {
            output.stdout = line.as_bytes().to_vec();
            assert!(matches!(plan.receipt(&output), Err(GitError::CommandFailed { context: "Push not confirmed", .. })));
        }
        for status in ["[rejected]", "[remote rejected]"] {
            output.stdout = format!("!\tfedcba9^{{commit}}:refs/heads/topic\t{status} (refused)\n")
                .into_bytes();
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
