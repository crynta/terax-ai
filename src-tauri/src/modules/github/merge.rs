//! Merging, only ever from a click of the person.

use super::gh::{full_name, strings};
use super::*;

impl Github {
    /// Merges the commit the person looked at. Asks GitHub again first, and
    /// never passes an option that skips a rule, waits for one or deletes a
    /// branch.
    pub fn merge(
        &self,
        repo: &GithubRepo,
        number: u32,
        method: MergeMethod,
        head: &str,
    ) -> Result<()> {
        let pull = self
            .item(repo, number, None)?
            .pull
            .ok_or(GithubProblem::NotFound)?;
        if pull.head_sha != head {
            return Err(GithubProblem::Moved);
        }
        if !pull.allowed || pull.mergeable != Mergeable::Yes || !pull.methods.contains(&method) {
            return Err(GithubProblem::failed(
                "GitHub does not allow this merge now.",
            ));
        }
        let mut args = strings(["pr", "merge"]);
        args.push(number.to_string());
        args.extend(["--repo".into(), full_name(repo)]);
        args.push(
            match method {
                MergeMethod::Squash => "--squash",
                MergeMethod::Merge => "--merge",
                MergeMethod::Rebase => "--rebase",
            }
            .into(),
        );
        args.extend(["--match-head-commit".into(), head.into()]);
        self.run(&repo.host, None, &args, None).map(|_| ())
    }
}
