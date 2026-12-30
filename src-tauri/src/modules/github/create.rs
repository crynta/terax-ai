//! Open a pull request from an already published branch. Never push or fork.

use serde_json::{json, Value};

use super::gh::{full_name, parse, strings, Variable};
use super::*;
use crate::modules::git::{branch::published_branch, open_worktree, refs::is_plausible_ref_name};
use crate::modules::workspace::{WorkspaceEnv, WorkspaceRegistry};

const PREPARE: &str = "query($owner:String!,$name:String!,$base:String!,$head:String!,\
$source:String!,$fork:String!,$ref:String!){\
repository(owner:$owner,name:$name){id nameWithOwner \
pullRequests(first:100,states:[OPEN],baseRefName:$base,headRefName:$head){\
pageInfo{hasNextPage} nodes{number url headRefOid headRefName baseRefName headRepository{id}}}} \
source:repository(owner:$source,name:$fork){id nameWithOwner ref(qualifiedName:$ref){target{oid}}}}";

const CREATE: &str = "mutation($input:CreatePullRequestInput!){\
createPullRequest(input:$input){pullRequest{number url isDraft headRefOid headRefName \
baseRefName headRepository{id}}}}";

fn repo_id<'a>(value: &'a Value, repo: &GithubRepo) -> Result<&'a str> {
    let name = format!("{}/{}", repo.owner, repo.name);
    if !value["nameWithOwner"]
        .as_str()
        .is_some_and(|s| s.eq_ignore_ascii_case(&name))
    {
        return Err(GithubProblem::NotFound);
    }
    value["id"]
        .as_str()
        .filter(|id| !id.is_empty())
        .ok_or(GithubProblem::NotFound)
}

fn unconfirmed() -> GithubProblem {
    GithubProblem::failed("The pull request may already be open. Check GitHub before trying again.")
}

impl Github {
    pub fn create(
        &self,
        registry: &WorkspaceRegistry,
        folder: &str,
        workspace: &WorkspaceEnv,
        repo: &GithubRepo,
        request: &GithubCreate,
    ) -> Result<GithubCreated> {
        if workspace.is_wsl() {
            return Err(GithubProblem::Wsl);
        }
        if !is_plausible_ref_name(&request.base)
            || !is_object(&request.head_sha)
            || request.title.trim().is_empty()
            || request.title.len() > 1024
            || request.title.chars().any(char::is_control)
            || request.body.len() > 256 * 1024
            || request.body.contains('\0')
        {
            return Err(GithubProblem::failed("Check the pull request fields."));
        }
        let published = || {
            let root =
                open_worktree(registry, folder, workspace).map_err(|_| GithubProblem::NotGithub)?;
            let (url, branch) = published_branch(&root, &request.branch, &request.head_sha)
                .map_err(|_| {
                    GithubProblem::failed("Check the current branch, its remote and the last push.")
                })?;
            let source = repository::from_remote(&url).ok_or(GithubProblem::NotGithub)?;
            if source.host != repo.host || self.worktree_repository(root)? != *repo {
                return Err(GithubProblem::NotGithub);
            }
            self.admit(repo)?;
            Ok((source, branch))
        };
        let (source, branch) = published()?;
        let answer = self.query(
            &repo.host,
            PREPARE,
            &[
                ("owner", Variable::Text(&repo.owner)),
                ("name", Variable::Text(&repo.name)),
                ("base", Variable::Text(&request.base)),
                ("head", Variable::Text(&branch)),
                ("source", Variable::Text(&source.owner)),
                ("fork", Variable::Text(&source.name)),
                ("ref", Variable::Text(&format!("refs/heads/{branch}"))),
            ],
            None,
        )?;
        let base = repo_id(&answer["repository"], repo)?;
        let fork = repo_id(&answer["source"], &source)?;
        if answer["source"]["ref"]["target"]["oid"] != request.head_sha {
            return Err(GithubProblem::Moved);
        }
        if base == fork && branch == request.base {
            return Err(GithubProblem::failed(
                "Choose a base branch different from the published branch.",
            ));
        }
        let confirm = |pull: &Value, existing: bool| {
            let number = pull["number"]
                .as_u64()
                .and_then(|n| u32::try_from(n).ok())
                .filter(|n| *n > 0)
                .ok_or_else(unconfirmed)?;
            let url = format!("https://{}/pull/{number}", full_name(repo));
            if !pull["url"]
                .as_str()
                .is_some_and(|s| s.eq_ignore_ascii_case(&url))
                || pull["headRepository"]["id"] != fork
                || pull["headRefName"] != branch
                || pull["baseRefName"] != request.base
                || (!existing && pull["isDraft"] != request.draft)
            {
                return Err(unconfirmed());
            }
            let head = pull["headRefOid"]
                .as_str()
                .filter(|oid| is_object(oid))
                .ok_or_else(unconfirmed)?;
            if head != request.head_sha {
                return Err(GithubProblem::failed(format!(
                    "Pull request #{number} points to a different commit. Review it on GitHub before trying again."
                )));
            }
            Ok(GithubCreated {
                number,
                url,
                existing,
            })
        };
        // A previous attempt can have succeeded even when its reply was lost.
        let open = &answer["repository"]["pullRequests"];
        let rows = open["nodes"].as_array().ok_or_else(unconfirmed)?;
        for pull in rows {
            let id = pull["headRepository"]["id"]
                .as_str()
                .ok_or_else(unconfirmed)?;
            if id == fork {
                return confirm(pull, true);
            }
        }
        if open["pageInfo"]["hasNextPage"] != false {
            return Err(unconfirmed());
        }
        let head = if base == fork {
            branch.clone()
        } else {
            format!("{}:{branch}", source.owner)
        };
        let input = json!({
            "query": CREATE,
            "variables": { "input": {
                "repositoryId": base, "headRepositoryId": fork,
                "baseRefName": request.base, "headRefName": head,
                "title": request.title, "body": request.body,
                "draft": request.draft, "maintainerCanModify": false,
            }}
        });
        if published()? != (source, branch.clone()) {
            return Err(GithubProblem::Moved);
        }
        let args = strings(["api", "graphql", "--hostname", &repo.host, "--input", "-"]);
        let answer = self
            .run_with_input(
                &repo.host,
                None,
                &args,
                None,
                Some(input.to_string().into_bytes()),
            )
            .and_then(|answer| parse(&answer))
            .map_err(|_| unconfirmed())?;
        confirm(&answer["data"]["createPullRequest"]["pullRequest"], false)
    }
}
