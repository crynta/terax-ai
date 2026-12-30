//! One pull request or issue.

use std::collections::HashMap;

use serde_json::Value;

use super::gh::Variable;
use super::*;
use crate::modules::fs::supersede::Ticket;

const MAX_BODY: usize = 64 * 1024;
/// GitHub sends a hundred checks at a time.
const CHECK_PAGES: usize = 5;

const CHECKS: &str = "commits(last:1){nodes{commit{oid statusCheckRollup{state \
contexts(first:100,after:$after){pageInfo{hasNextPage endCursor} nodes{__typename \
...on CheckRun{name status conclusion startedAt completedAt detailsUrl \
checkSuite{id workflowRun{event workflow{name}}}} \
...on StatusContext{context state targetUrl}}}}}}}";

fn item_query(host: &str) -> String {
    // Older Enterprise servers do not know the queue.
    let queue = if host == "github.com" {
        "isInMergeQueue"
    } else {
        ""
    };
    format!(
        "query($owner:String!,$name:String!,$number:Int!,$after:String){{\
repository(owner:$owner,name:$name){{viewerPermission mergeCommitAllowed squashMergeAllowed \
rebaseMergeAllowed viewerDefaultMergeMethod issueOrPullRequest(number:$number){{__typename \
...on Issue{{number title url state stateReason body createdAt author{{login}} \
comments(last:30){{totalCount nodes{{author{{login}} body createdAt}}}}}} \
...on PullRequest{{number title url state isDraft body createdAt author{{login}} \
baseRefName headRefName baseRefOid headRefOid isCrossRepository headRepositoryOwner{{login}} \
additions deletions changedFiles mergeable mergeStateStatus {queue} {CHECKS}}}}}}}}}"
    )
}

fn more_checks() -> String {
    format!(
        "query($owner:String!,$name:String!,$number:Int!,$after:String){{\
repository(owner:$owner,name:$name){{pullRequest(number:$number){{headRefOid {CHECKS}}}}}}}"
    )
}

pub(super) fn text(value: &Value) -> String {
    value.as_str().unwrap_or_default().to_owned()
}

fn count(value: &Value) -> u32 {
    value
        .as_u64()
        .unwrap_or_default()
        .try_into()
        .unwrap_or(u32::MAX)
}

fn body(value: &Value) -> String {
    let all = value.as_str().unwrap_or_default();
    let end = (0..=all.len().min(MAX_BODY))
        .rev()
        .find(|&at| all.is_char_boundary(at))
        .unwrap_or(0);
    all[..end].to_owned()
}

/// A deleted account has no name left.
fn author(value: &Value) -> String {
    value["author"]["login"].as_str().unwrap_or("ghost").into()
}

pub(super) fn state_of(value: &Value) -> GithubState {
    match value["state"].as_str() {
        Some("MERGED") => GithubState::Merged,
        Some("CLOSED") => match value["stateReason"].as_str() {
            Some("NOT_PLANNED" | "DUPLICATE") => GithubState::NotPlanned,
            _ => GithubState::Closed,
        },
        _ if value["isDraft"] == true => GithubState::Draft,
        _ => GithubState::Open,
    }
}

pub(super) fn rollup_state(value: &Value) -> Option<GithubCheckState> {
    Some(match value.as_str()? {
        "SUCCESS" => GithubCheckState::Passed,
        "FAILURE" | "ERROR" => GithubCheckState::Failed,
        _ => GithubCheckState::Running,
    })
}

/// Only an address a browser may open.
fn web_address(value: &Value) -> Option<String> {
    let parsed = tauri::Url::parse(value.as_str()?).ok()?;
    (matches!(parsed.scheme(), "https" | "http")
        && parsed.username().is_empty()
        && parsed.password().is_none())
    .then(|| parsed.into())
}

struct Run {
    check: GithubCheck,
    /// The workflow, its event and the job: what a rerun has in common.
    same: (String, String, String),
    suite: String,
    started: String,
    ended: String,
}

fn read_check(node: &Value) -> Run {
    if node["__typename"] == "StatusContext" {
        let name = text(&node["context"]);
        return Run {
            same: (String::new(), String::new(), name.clone()),
            suite: String::new(),
            started: String::new(),
            ended: String::new(),
            check: GithubCheck {
                name,
                workflow: None,
                state: rollup_state(&node["state"]).unwrap_or(GithubCheckState::Running),
                url: web_address(&node["targetUrl"]),
            },
        };
    }
    let workflow = &node["checkSuite"]["workflowRun"];
    let state = if node["status"] != "COMPLETED" {
        GithubCheckState::Running
    } else {
        match node["conclusion"].as_str() {
            Some("SUCCESS") => GithubCheckState::Passed,
            Some("NEUTRAL" | "SKIPPED") => GithubCheckState::Skipped,
            _ => GithubCheckState::Failed,
        }
    };
    let name = text(&node["name"]);
    Run {
        same: (
            text(&workflow["workflow"]["name"]),
            text(&workflow["event"]),
            name.clone(),
        ),
        suite: text(&node["checkSuite"]["id"]),
        started: text(&node["startedAt"]),
        ended: text(&node["completedAt"]),
        check: GithubCheck {
            name,
            workflow: workflow["workflow"]["name"].as_str().map(str::to_owned),
            state,
            url: web_address(&node["detailsUrl"]),
        },
    }
}

/// `newer` ran the same job again. Two jobs of one run may share a name, and
/// then neither may hide the other.
fn replaces(newer: &Run, older: &Run) -> bool {
    !newer.started.is_empty()
        && newer.started > older.started
        && (newer.suite != older.suite || (!older.ended.is_empty() && older.ended <= newer.started))
}

fn read_checks(overall: GithubCheckState, nodes: &[Value], cut: bool) -> GithubChecks {
    let runs: Vec<Run> = nodes.iter().map(read_check).collect();
    let mut jobs: HashMap<&(String, String, String), Vec<&Run>> = HashMap::new();
    for run in &runs {
        jobs.entry(&run.same).or_default().push(run);
    }
    let latest = |run: &Run| !jobs[&run.same].iter().any(|other| replaces(other, run));
    let failed = |run: &Run| run.check.state == GithubCheckState::Failed;
    // GitHub sees a failure that the newer runs do not show: hide nothing.
    let hidden =
        overall == GithubCheckState::Failed && !runs.iter().any(|r| failed(r) && latest(r));
    let mut list: Vec<GithubCheck> = runs
        .iter()
        .filter(|run| hidden || latest(run))
        .map(|run| run.check.clone())
        .collect();
    list.sort_by(|a, b| {
        (a.state as u8, &a.workflow, &a.name).cmp(&(b.state as u8, &b.workflow, &b.name))
    });
    GithubChecks {
        state: overall,
        list,
        cut,
    }
}

fn mergeable(value: &Value, state: GithubState) -> Mergeable {
    if state != GithubState::Open {
        return Mergeable::No;
    }
    if value["isInMergeQueue"] == true {
        return Mergeable::Queued;
    }
    if value["mergeable"] == "CONFLICTING" {
        return Mergeable::Conflicts;
    }
    match value["mergeStateStatus"].as_str() {
        Some("CLEAN" | "HAS_HOOKS" | "UNSTABLE") if value["mergeable"] == "MERGEABLE" => {
            Mergeable::Yes
        }
        Some("DIRTY") => Mergeable::Conflicts,
        Some("BEHIND") => Mergeable::Behind,
        Some("BLOCKED") => Mergeable::Blocked,
        _ => Mergeable::Checking,
    }
}

fn methods(repository: &Value) -> Vec<MergeMethod> {
    let usual = match repository["viewerDefaultMergeMethod"].as_str() {
        Some("MERGE") => MergeMethod::Merge,
        Some("REBASE") => MergeMethod::Rebase,
        _ => MergeMethod::Squash,
    };
    let mut allowed: Vec<_> = [
        (MergeMethod::Squash, "squashMergeAllowed"),
        (MergeMethod::Merge, "mergeCommitAllowed"),
        (MergeMethod::Rebase, "rebaseMergeAllowed"),
    ]
    .into_iter()
    .filter(|(_, name)| repository[name] == true)
    .map(|(method, _)| method)
    .collect();
    allowed.sort_by_key(|method| *method != usual);
    allowed
}

fn commit(pull: &Value) -> &Value {
    &pull["commits"]["nodes"][0]["commit"]
}

impl Github {
    pub fn item(
        &self,
        repo: &GithubRepo,
        number: u32,
        ticket: Option<&Ticket>,
    ) -> Result<GithubItem> {
        self.admit(repo)?;
        let variables = [
            ("owner", Variable::Text(&repo.owner)),
            ("name", Variable::Text(&repo.name)),
            ("number", Variable::Number(number)),
        ];
        let answer = self.query(&repo.host, &item_query(&repo.host), &variables, ticket)?;
        let repository = &answer["repository"];
        let found = &repository["issueOrPullRequest"];
        let state = state_of(found);
        let mut item = GithubItem {
            repo: repo.clone(),
            number,
            title: text(&found["title"]),
            url: web_address(&found["url"]).ok_or(GithubProblem::NotFound)?,
            state,
            author: author(found),
            body: body(&found["body"]),
            created_at: text(&found["createdAt"]),
            pull: None,
            comments: Vec::new(),
            earlier: 0,
        };
        if found["__typename"] == "PullRequest" {
            item.pull = Some(GithubPull {
                base: text(&found["baseRefName"]),
                head: text(&found["headRefName"]),
                from: (found["isCrossRepository"] == true)
                    .then(|| found["headRepositoryOwner"]["login"].as_str())
                    .flatten()
                    .map(str::to_owned),
                base_sha: text(&found["baseRefOid"]),
                head_sha: text(&found["headRefOid"]),
                added: count(&found["additions"]),
                removed: count(&found["deletions"]),
                files: count(&found["changedFiles"]),
                checks: self.checks(repo, number, found, None, ticket)?,
                mergeable: mergeable(found, state),
                allowed: matches!(
                    repository["viewerPermission"].as_str(),
                    Some("WRITE" | "MAINTAIN" | "ADMIN")
                ),
                methods: methods(repository),
            });
        } else {
            let comments = &found["comments"];
            item.comments = comments["nodes"]
                .as_array()
                .into_iter()
                .flatten()
                .map(|node| GithubComment {
                    author: author(node),
                    body: body(&node["body"]),
                    at: text(&node["createdAt"]),
                })
                .collect();
            item.earlier = count(&comments["totalCount"])
                .saturating_sub(item.comments.len().try_into().unwrap_or(u32::MAX));
        }
        Ok(item)
    }

    pub fn pull_checks(
        &self,
        repo: &GithubRepo,
        number: u32,
        head: &str,
        ticket: Option<&Ticket>,
    ) -> Result<Option<GithubChecks>> {
        self.admit(repo)?;
        if number == 0 || !is_object(head) {
            return Err(GithubProblem::NotFound);
        }
        let variables = [
            ("owner", Variable::Text(&repo.owner)),
            ("name", Variable::Text(&repo.name)),
            ("number", Variable::Number(number)),
        ];
        let answer = self.query(&repo.host, &more_checks(), &variables, ticket)?;
        let pull = &answer["repository"]["pullRequest"];
        if pull.is_null() {
            return Err(GithubProblem::NotFound);
        }
        if pull["headRefOid"] != head || commit(pull)["oid"] != head {
            return Err(GithubProblem::Moved);
        }
        self.checks(repo, number, pull, Some(head), ticket)
    }

    fn checks(
        &self,
        repo: &GithubRepo,
        number: u32,
        pull: &Value,
        expected: Option<&str>,
        ticket: Option<&Ticket>,
    ) -> Result<Option<GithubChecks>> {
        let head = &commit(pull)["oid"];
        let rollup = &commit(pull)["statusCheckRollup"];
        let Some(overall) = rollup_state(&rollup["state"]) else {
            return Ok(None);
        };
        let nodes = |page: &Value| page["nodes"].as_array().cloned().unwrap_or_default();
        let next = |page: &Value| {
            (page["pageInfo"]["hasNextPage"] == true)
                .then(|| page["pageInfo"]["endCursor"].as_str().map(str::to_owned))
                .flatten()
        };
        let mut all = nodes(&rollup["contexts"]);
        let mut after = next(&rollup["contexts"]);
        for _ in 1..CHECK_PAGES {
            let Some(cursor) = after.clone() else { break };
            let variables = [
                ("owner", Variable::Text(&repo.owner)),
                ("name", Variable::Text(&repo.name)),
                ("number", Variable::Number(number)),
                ("after", Variable::Text(&cursor)),
            ];
            let answer = self.query(&repo.host, &more_checks(), &variables, ticket)?;
            let pull = &answer["repository"]["pullRequest"];
            let commit = commit(pull);
            if expected.is_some_and(|sha| pull["headRefOid"] != sha || commit["oid"] != sha) {
                return Err(GithubProblem::Moved);
            }
            // A new commit has checks of its own. The next look shows them.
            if commit["oid"] != *head {
                break;
            }
            let page = &commit["statusCheckRollup"]["contexts"];
            all.extend(nodes(page));
            after = next(page);
        }
        Ok(Some(read_checks(overall, &all, after.is_some())))
    }
}
