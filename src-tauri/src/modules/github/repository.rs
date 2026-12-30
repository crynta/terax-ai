//! Which repository on GitHub a folder belongs to, as `gh` sees it.

use serde::Deserialize;

use super::gh::{parse, strings};
use super::{Github, GithubProblem, GithubRepo, Result};
use crate::modules::git::{open_worktree, remote_config, utils::ResolvedGitDirectory};
use crate::modules::workspace::{WorkspaceEnv, WorkspaceRegistry};

const PUBLIC: &str = "github.com";

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct Viewed {
    url: String,
}

impl Github {
    pub fn repository(
        &self,
        registry: &WorkspaceRegistry,
        folder: &str,
        workspace: &WorkspaceEnv,
    ) -> Result<GithubRepo> {
        if workspace.is_wsl() {
            return Err(GithubProblem::Wsl);
        }
        let root =
            open_worktree(registry, folder, workspace).map_err(|_| GithubProblem::NotGithub)?;
        self.worktree_repository(root)
    }

    pub(super) fn worktree_repository(&self, root: ResolvedGitDirectory) -> Result<GithubRepo> {
        let remotes =
            remote_config(&root).map_err(|error| GithubProblem::failed(String::from(error)))?;
        if remotes.is_empty() {
            return Err(GithubProblem::NotGithub);
        }
        let known = self
            .folders
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .get(&root.local_path)
            .filter(|(then, _)| *then == remotes)
            .map(|(_, repo)| repo.clone());
        if let Some(repo) = known {
            return repo.ok_or(GithubProblem::NotGithub);
        }
        // `gh` knows which remote counts: the parent of a fork, or the one the
        // person chose with `gh repo set-default`.
        let args = strings(["repo", "view", "--json", "url"]);
        let found = match self.run(PUBLIC, Some(&root.local_path), &args, None) {
            Ok(answer) => {
                let viewed: Viewed = serde_json::from_value(parse(&answer)?).map_err(|_| {
                    GithubProblem::failed("GitHub sent an answer Terax cannot read.")
                })?;
                Some(from_url(&viewed.url).ok_or(GithubProblem::NotGithub)?)
            }
            Err(GithubProblem::Failed { message }) if elsewhere(&message) => None,
            // Someone who works with another host must not be told to sign in.
            Err(GithubProblem::NoGh | GithubProblem::SignedOut { .. })
                if !remotes.contains("github.") =>
            {
                return Err(GithubProblem::NotGithub)
            }
            Err(problem) => return Err(problem),
        };
        if let Some(repo) = &found {
            self.hosts
                .lock()
                .unwrap_or_else(|e| e.into_inner())
                .insert(repo.host.clone());
        }
        self.folders
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .insert(root.local_path, (remotes, found.clone()));
        found.ok_or(GithubProblem::NotGithub)
    }

    /// A repository named by the page or by a link, before `gh` is asked.
    pub(super) fn admit(&self, repo: &GithubRepo) -> Result<()> {
        let known = repo.host == PUBLIC
            || self
                .hosts
                .lock()
                .unwrap_or_else(|e| e.into_inner())
                .contains(&repo.host);
        if known && is_name(&repo.owner) && is_name(&repo.name) {
            Ok(())
        } else {
            Err(GithubProblem::NotFound)
        }
    }
}

fn elsewhere(message: &str) -> bool {
    message.contains("none of the git remotes") || message.contains("no git remotes")
}

fn is_name(name: &str) -> bool {
    (1..=100).contains(&name.len())
        && !name.starts_with('-')
        && !name.chars().all(|c| c == '.')
        && name
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, '-' | '_' | '.'))
}

pub(super) fn from_remote(raw: &str) -> Option<GithubRepo> {
    let url = if raw.contains("://") {
        tauri::Url::parse(raw).ok()?
    } else {
        let (host, path) = raw.split_once(':')?;
        tauri::Url::parse(&format!("ssh://{host}/{path}")).ok()?
    };
    if !matches!(url.scheme(), "https" | "http" | "git" | "ssh")
        || !(url.username().is_empty() || (url.scheme() == "ssh" && url.username() == "git"))
        || url.password().is_some()
        || url.query().is_some()
        || url.fragment().is_some()
    {
        return None;
    }
    let mut host = url.host_str()?.to_ascii_lowercase();
    if url.scheme() == "ssh" && host == "ssh.github.com" {
        host = PUBLIC.into();
    }
    if let Some(port) = url
        .port()
        .filter(|_| matches!(url.scheme(), "https" | "http"))
    {
        host.push_str(&format!(":{port}"));
    }
    let path = url.path().strip_prefix('/')?.trim_end_matches('/');
    let (owner, name) = path.strip_suffix(".git").unwrap_or(path).split_once('/')?;
    (is_name(owner) && is_name(name)).then(|| GithubRepo {
        host,
        owner: owner.to_owned(),
        name: name.to_owned(),
    })
}

pub(super) fn from_url(url: &str) -> Option<GithubRepo> {
    let url = tauri::Url::parse(url).ok()?;
    let host = match url.port() {
        Some(port) => format!("{}:{port}", url.host_str()?),
        None => url.host_str()?.to_owned(),
    };
    let mut parts = url.path_segments()?;
    let (owner, name) = (parts.next()?, parts.next()?);
    (is_name(owner) && is_name(name)).then(|| GithubRepo {
        host: host.to_ascii_lowercase(),
        owner: owner.into(),
        name: name.into(),
    })
}
