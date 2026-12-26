use std::collections::HashMap;

use serde::Deserialize;
use serde_json::{json, Value};

use crate::modules::git::refs::is_plausible_ref_name;

use super::cache::Snapshot;
use super::checks::{self, Check};
use super::process::Cli;
use super::repository::{branches, remote_urls, Branch, RepositorySet};
use super::types::*;
use super::PullRequestService;

const FIELDS: &str = "number,url,headRefName,headRefOid,headRepository,headRepositoryOwner,baseRefName,title,state,isDraft,reviewDecision,mergeStateStatus,statusCheckRollup";
const CREATED_FIELDS: &str =
    "number,url,headRefName,headRefOid,headRepository,headRepositoryOwner,baseRefName";

#[derive(Debug, Deserialize)]
struct Owner {
    login: String,
}

#[derive(Debug, Deserialize)]
struct RepositoryName {
    name: String,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct Reference {
    number: u32,
    url: String,
    base_ref_name: String,
    head_ref_oid: String,
    #[serde(flatten)]
    source: Source,
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub(super) struct Source {
    head_ref_name: String,
    head_repository_owner: Option<Owner>,
    head_repository: Option<RepositoryName>,
}

impl Source {
    pub fn known(&self) -> bool {
        !self.head_ref_name.is_empty()
            && self.head_ref_name.len() <= 1024
            && self
                .head_repository_owner
                .as_ref()
                .is_some_and(|o| (1..=256).contains(&o.login.len()))
            && self
                .head_repository
                .as_ref()
                .is_some_and(|r| (1..=256).contains(&r.name.len()))
    }

    pub fn matches(&self, repo: &PullRequestRepository, branch: &str) -> bool {
        self.head_ref_name == branch
            && self
                .head_repository_owner
                .as_ref()
                .is_some_and(|o| o.login.eq_ignore_ascii_case(&repo.owner))
            && self
                .head_repository
                .as_ref()
                .is_some_and(|r| r.name.eq_ignore_ascii_case(&repo.name))
    }
}

impl Reference {
    fn valid(&self, base: &PullRequestRepository) -> bool {
        self.number != 0
            && valid_commit(&self.head_ref_oid)
            && self.url.eq_ignore_ascii_case(&format!(
                "https://{}/pull/{}",
                base.slug(),
                self.number
            ))
    }
}

pub(super) fn valid_commit(oid: &str) -> bool {
    matches!(oid.len(), 40 | 64) && oid.bytes().all(|c| c.is_ascii_hexdigit())
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct Row {
    #[serde(flatten)]
    reference: Reference,
    title: String,
    state: PullRequestState,
    is_draft: bool,
    review_decision: Option<String>,
    merge_state_status: MergeState,
    status_check_rollup: Option<Vec<Check>>,
}

impl Row {
    fn summary(&self, cli: &Cli<'_>, base: &PullRequestRepository) -> Result<PullRequest> {
        let r = &self.reference;
        if !r.valid(base) {
            return Err(PullRequestErrorKind::InvalidJson.into());
        }
        let review_decision = match self.review_decision.as_deref() {
            None | Some("") => None,
            Some("APPROVED") => Some(ReviewDecision::Approved),
            Some("CHANGES_REQUESTED") => Some(ReviewDecision::ChangesRequested),
            Some("REVIEW_REQUIRED") => Some(ReviewDecision::ReviewRequired),
            _ => return Err(PullRequestErrorKind::InvalidJson.into()),
        };
        let checks = self.status_check_rollup.as_deref().unwrap_or_default();
        let complete = checks::complete_rollup(cli, base, r.number, &r.head_ref_oid, checks)?;
        Ok(PullRequest {
            number: r.number,
            url: r.url.clone(),
            base: r.base_ref_name.clone(),
            head_commit: r.head_ref_oid.clone(),
            title: self.title.clone(),
            state: self.state,
            draft: self.is_draft,
            review_decision,
            merge_state: self.merge_state_status,
            checks: checks::counts(complete.as_deref().unwrap_or(checks)),
        })
    }
}

#[derive(Clone, PartialEq)]
pub(super) struct Head {
    repo: PullRequestRepository,
    branch: String,
    commits: Vec<String>,
}

impl Head {
    pub fn matches(&self, source: &Source) -> bool {
        source.matches(&self.repo, &self.branch)
    }

    pub fn same_branch(&self, other: &Self) -> bool {
        self.repo == other.repo && self.branch == other.branch
    }

    pub fn covers(&self, other: &Self) -> bool {
        self.same_branch(other)
            && other
                .commits
                .iter()
                .all(|oid| !oid.is_empty() && self.commits.contains(oid))
    }
}

fn list(cli: &Cli<'_>, base: &PullRequestRepository, heads: &[&Head]) -> Result<Vec<Row>> {
    let slug = base.slug();
    let mut args = vec![
        "pr", "list", "--repo", &slug, "--state", "all", "--limit", "1000",
    ];
    let query;
    if let [head] = heads {
        args.extend(["--head", &head.branch]);
    } else {
        let terms: Vec<_> = heads
            .iter()
            .map(|h| format!("head:\"{}\"", h.branch.replace('"', "\\\"")))
            .collect();
        query = format!("({})", terms.join(" OR "));
        args.extend(["--search", &query]);
    }
    let rows: Vec<Row> = cli.json(&args, FIELDS)?;
    if rows.len() >= 1000 {
        return Err(PullRequestErrorKind::TooLarge.into());
    }
    Ok(rows)
}

pub(super) fn for_branches(
    cli: &Cli<'_>,
    service: &PullRequestService,
    selected: Option<&PullRequestRepository>,
    names: Vec<String>,
) -> Result<Vec<BranchPullRequest>> {
    if names.len() > 100 || names.iter().any(|name| !is_plausible_ref_name(name)) {
        return Err(PullRequestErrorKind::InvalidInput.into());
    }
    if names.is_empty() {
        return Ok(Vec::new());
    }
    let remotes = remote_urls(cli)?;
    let repos = RepositorySet::from_remotes(cli, selected, &remotes)?;
    let query = service.cache.query(&repos, &cli.repo.workspace);
    let mapping = || -> Result<HashMap<String, Branch>> {
        Ok(branches(cli, &names)?
            .into_iter()
            .filter(|b| names.contains(&b.name))
            .map(|b| (b.name.clone(), b))
            .collect())
    };
    let local = mapping()?;
    let mut found = HashMap::new();
    let mut groups: Vec<(Head, Vec<&String>)> = Vec::new();
    for name in &names {
        if found.contains_key(name) {
            continue;
        }
        found.insert(name.clone(), None);
        let branch = local.get(name);
        let (repo, remote_name) = match branch.filter(|b| b.tracked()) {
            Some(b) => match repos.head(&b.remote) {
                Ok(repo) => (repo, &b.remote_branch),
                Err(_) => continue,
            },
            None => (&repos.base, name),
        };
        let commit = branch.map(|b| b.commit.clone()).unwrap_or_default();
        if let Some((head, aliases)) = groups
            .iter_mut()
            .find(|(head, _)| &head.repo == repo && head.branch == *remote_name)
        {
            head.commits.push(commit);
            aliases.push(name);
        } else {
            groups.push((
                Head {
                    repo: repo.clone(),
                    branch: remote_name.clone(),
                    commits: vec![commit],
                },
                vec![name],
            ));
        }
    }

    let mut missing = Vec::new();
    for (head, aliases) in &groups {
        if let Some(value) = query.branch(head) {
            for &name in aliases {
                found.insert(name.clone(), value.clone());
            }
        } else {
            missing.push((head, aliases));
        }
    }
    let mut pending = Vec::with_capacity(missing.len());
    for batch in missing.chunks(6) {
        let heads: Vec<_> = batch.iter().map(|(head, _)| *head).collect();
        let rows = list(cli, &repos.base, &heads)?;
        for &(head, aliases) in batch {
            let matching = rows
                .iter()
                .filter(|row| head.matches(&row.reference.source))
                .max_by_key(|row| (row.state == PullRequestState::Open, row.reference.number));
            let value = match matching {
                Some(row) => match row.summary(cli, &repos.base) {
                    Ok(pr) => Some(pr),
                    Err(error) => {
                        query.publish(Snapshot::invalidate_checks(row.reference.number))?;
                        return Err(error);
                    }
                },
                None => None,
            };
            for &name in aliases {
                found.insert(name.clone(), value.clone());
            }
            pending.push((head, value));
        }
    }
    if mapping()? != local || remote_urls(cli)? != remotes {
        return Err(PullRequestErrorKind::HeadChanged.into());
    }
    for (head, value) in pending {
        query.publish(Snapshot::Branch(head.clone(), value))?;
    }
    query.finish(
        groups
            .iter()
            .map(|(head, aliases)| (head, found[aliases[0]].as_ref().map(|pr| pr.number))),
    )?;
    Ok(names
        .into_iter()
        .map(|branch| BranchPullRequest {
            pull_request: found[&branch].clone(),
            branch,
        })
        .collect())
}

fn organization_fork(
    cli: &Cli<'_>,
    repos: &RepositorySet,
    source: &PullRequestRepository,
) -> Result<Option<(String, String)>> {
    if source == &repos.base || source.owner.eq_ignore_ascii_case(&repos.login) {
        return Ok(None);
    }

    let response: Value = cli.graphql(
        &source.host,
        &[],
        Some(json!({
            "query": "query($baseOwner:String!, $base:String!, $forkOwner:String!, $fork:String!) {
            base:repository(owner:$baseOwner,name:$base) { id }
            fork:repository(owner:$forkOwner,name:$fork) { id owner { __typename } }
        }",
            "variables": {
                "baseOwner": repos.base.owner, "base": repos.base.name,
                "forkOwner": source.owner, "fork": source.name,
            }
        })),
    )?;
    let data = &response["data"];
    match data["fork"]["owner"]["__typename"].as_str() {
        Some("User") => Ok(None),
        Some("Organization") => {
            let id = |key: &str| {
                data[key]["id"]
                    .as_str()
                    .filter(|s| !s.is_empty())
                    .map(str::to_owned)
                    .ok_or(PullRequestErrorKind::InvalidJson)
            };
            Ok(Some((id("base")?, id("fork")?)))
        }
        _ => Err(PullRequestErrorKind::InvalidJson.into()),
    }
}

pub(super) fn create(
    cli: &Cli<'_>,
    service: &PullRequestService,
    selected: Option<&PullRequestRepository>,
    request: CreatePullRequest,
) -> Result<CreatePullRequestResult> {
    use PullRequestErrorKind as Error;
    if request.title.trim().is_empty()
        || request.title.contains('\0')
        || request.title.len() > 1024
        || request.body.len() > 256 * 1024
        || !is_plausible_ref_name(&request.base)
    {
        return Err(Error::InvalidInput.into());
    }
    let Some(branch) = Branch::current(cli)? else {
        return Ok(CreatePullRequestResult::NoUpstream);
    };
    if !branch.tracked() {
        return Ok(CreatePullRequestResult::NoUpstream);
    }
    if !branch.upstream_matches(cli)? {
        return Ok(CreatePullRequestResult::UnpushedCommits);
    }
    let remotes = remote_urls(cli)?;
    let repos = RepositorySet::from_remotes(cli, selected, &remotes)?;
    let source = repos.head(&branch.remote)?;
    let fork = organization_fork(cli, &repos, source)?;
    if Branch::current(cli)?.as_ref() != Some(&branch) {
        return Err(Error::HeadChanged.into());
    }
    if !branch.upstream_matches(cli)? || remote_urls(cli)? != remotes {
        return Err(Error::UpstreamChanged.into());
    }
    let slug = repos.base.slug();
    let head = if source == &repos.base {
        branch.remote_branch.clone()
    } else {
        format!("{}:{}", source.owner, branch.remote_branch)
    };
    let matches_request = |r: &Reference| {
        r.valid(&repos.base)
            && r.source.matches(source, &branch.remote_branch)
            && r.head_ref_oid == branch.commit
            && r.base_ref_name == request.base
    };
    if let Some((base_id, head_id)) = fork {
        let response = cli.graphql::<Value>(
            &source.host,
            &[],
            Some(json!({
                "query": "mutation($input:CreatePullRequestInput!) {
                createPullRequest(input:$input) { pullRequest {
                    number url headRefOid headRefName baseRefName
                    headRepositoryOwner { login } headRepository { name }
                } }
            }",
                "variables": { "input": {
                    "repositoryId": base_id, "headRepositoryId": head_id,
                    "baseRefName": request.base, "headRefName": branch.remote_branch,
                    "title": request.title, "body": request.body, "draft": request.draft,
                }}
            })),
        );
        service.cache.clear();
        let mut response = response.map_err(creation_error)?;
        let pr = response
            .pointer_mut("/data/createPullRequest/pullRequest")
            .ok_or(Error::CreateUnconfirmed)?
            .take();
        let row: Reference = serde_json::from_value(pr).map_err(|_| Error::CreateUnconfirmed)?;
        if !matches_request(&row) {
            return Err(Error::CreateUnconfirmed.into());
        }
        return Ok(CreatePullRequestResult::Created {
            number: row.number,
            url: row.url,
        });
    }
    let mut args = vec![
        "--repo",
        &slug,
        "--head",
        &head,
        "--base",
        &request.base,
        "--title",
        &request.title,
    ];
    if request.draft {
        args.push("--draft");
    }
    let result = cli.create(&args, request.body);
    service.cache.clear();
    result.map_err(creation_error)?;

    let rows: Vec<Reference> = cli
        .json(
            &[
                "pr",
                "list",
                "--repo",
                &slug,
                "--head",
                &branch.remote_branch,
                "--base",
                &request.base,
                "--state",
                "open",
                "--limit",
                "100",
            ],
            CREATED_FIELDS,
        )
        .map_err(creation_error)?;
    let mut matches = rows.into_iter().filter(matches_request);
    let row = matches.next().ok_or(Error::CreateUnconfirmed)?;
    if matches.next().is_some() {
        return Err(Error::CreateUnconfirmed.into());
    }
    Ok(CreatePullRequestResult::Created {
        number: row.number,
        url: row.url,
    })
}

fn creation_error(mut err: PullRequestError) -> PullRequestError {
    use PullRequestErrorKind::*;
    match err.kind {
        Missing | SignedOut => err,
        Cancelled | TimedOut | TooLarge => {
            err.message = "Creation was interrupted. Check GitHub before retrying.";
            err
        }
        _ => CreateUnconfirmed.into(),
    }
}
