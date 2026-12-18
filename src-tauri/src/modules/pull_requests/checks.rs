use std::collections::{HashMap, HashSet};

use serde::Deserialize;
use time::{format_description::well_known::Rfc3339, OffsetDateTime};

use super::process::Cli;
use super::pulls::valid_commit;
use super::repository::RepositorySet;
use super::types::{
    CheckCounts, CheckState, PullRequestCheck, PullRequestErrorKind as Error,
    PullRequestRepository, Result,
};
use super::PullRequestService;

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
pub(super) struct Check {
    #[serde(alias = "context")]
    name: String,
    #[serde(alias = "status")]
    state: String,
    conclusion: Option<String>,
    workflow_name: Option<String>,
    check_suite: Option<CheckSuite>,
    #[serde(alias = "createdAt")]
    started_at: Option<String>,
    completed_at: Option<String>,
    #[serde(alias = "detailsUrl", alias = "targetUrl")]
    link: Option<String>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct CheckSuite {
    created_at: Option<String>,
    app: Option<Node>,
    workflow_run: Option<WorkflowRun>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct WorkflowRun {
    event: String,
    workflow: Option<Node>,
    run_number: Option<u64>,
    run_attempt: Option<u64>,
}

#[derive(Deserialize)]
struct Node {
    id: String,
}

fn timestamp(value: Option<&str>) -> Option<OffsetDateTime> {
    let time = OffsetDateTime::parse(value?, &Rfc3339).ok()?;
    (time.year() > 1).then_some(time)
}

fn web_link(link: &str) -> bool {
    tauri::Url::parse(link).is_ok_and(|url| {
        matches!(url.scheme(), "https" | "http")
            && url.has_host()
            && url.username().is_empty()
            && url.password().is_none()
    })
}

impl Check {
    fn state(&self) -> CheckState {
        let state = self
            .conclusion
            .as_deref()
            .filter(|s| !s.is_empty())
            .unwrap_or(&self.state);
        match state {
            "SUCCESS" => CheckState::Passed,
            "NEUTRAL" | "SKIPPED" => CheckState::Skipped,
            "FAILURE" | "ERROR" | "CANCELLED" | "TIMED_OUT" | "ACTION_REQUIRED"
            | "STARTUP_FAILURE" | "STALE" => CheckState::Failed,
            _ => CheckState::Running,
        }
    }

    fn detail(self) -> PullRequestCheck {
        let start = timestamp(self.started_at.as_deref());
        let end = timestamp(self.completed_at.as_deref());
        let duration_ms = start
            .zip(end)
            .and_then(|(start, end)| u64::try_from((end - start).whole_milliseconds()).ok());
        PullRequestCheck {
            state: self.state(),
            name: self.name,
            duration_ms,
            link: self.link.filter(|s| web_link(s)),
        }
    }
}

pub(super) fn counts(checks: &[Check]) -> CheckCounts {
    let mut counts = CheckCounts::default();
    for check in checks {
        match check.state() {
            CheckState::Passed => counts.passed += 1,
            CheckState::Failed => counts.failed += 1,
            CheckState::Running => counts.running += 1,
            CheckState::Skipped => counts.skipped += 1,
        }
    }
    counts
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct Rollup {
    head_ref_oid: String,
    status_check_rollup: Option<Vec<Check>>,
}

const CHECKS_QUERY: &str = r#"query=query($owner: String!, $name: String!, $oid: GitObjectID!, $endCursor: String) {
  repository(owner: $owner, name: $name) {
    object(oid: $oid) {
      ... on Commit {
        oid
        statusCheckRollup {
          contexts(first: 100, after: $endCursor) {
            pageInfo { hasNextPage endCursor }
            nodes {
              ... on StatusContext { context state targetUrl createdAt }
              ... on CheckRun {
                name status conclusion startedAt completedAt detailsUrl
                checkSuite { createdAt app { id } workflowRun { event runNumber runAttempt workflow { id } } }
              }
            }
          }
        }
      }
    }
  }
}"#;

fn latest_runs(mut checks: Vec<Check>) -> Vec<Check> {
    let mut latest = HashMap::new();
    let mut keep = vec![false; checks.len()];
    for (i, check) in checks.iter().enumerate() {
        let suite = check.check_suite.as_ref();
        let run = suite.and_then(|s| s.workflow_run.as_ref());
        let key = (
            &check.name,
            suite.is_some(),
            suite.and_then(|s| s.app.as_ref()).map(|app| &app.id),
            run.map(|r| &r.event),
            run.and_then(|r| r.workflow.as_ref())
                .map(|workflow| &workflow.id),
        );
        // Different jobs in one attempt can share a name. Keep the whole
        // latest attempt, including queued jobs that have no start time.
        // Other providers may expose only dates.
        let attempt = run.and_then(|r| r.run_number.zip(r.run_attempt));
        let fallback = if attempt.is_none() {
            timestamp(check.started_at.as_deref())
                .or_else(|| timestamp(suite?.created_at.as_deref()))
        } else {
            None
        };
        let order = (attempt, fallback);
        let (previous, indices) = latest.entry(key).or_insert_with(|| (order, Vec::new()));
        if order > *previous {
            *previous = order;
            indices.clear();
        }
        if order == *previous {
            indices.push(i);
        }
    }
    for (_, indices) in latest.into_values() {
        for i in indices {
            keep[i] = true;
        }
    }
    let mut keep = keep.into_iter();
    checks.retain(|_| keep.next().unwrap());
    checks
}

// The list projection stops at 100 and omits the workflow event. Resolve only
// ambiguous or truncated rollups, using the immutable commit for every page.
pub(super) fn complete_rollup(
    cli: &Cli<'_>,
    repo: &PullRequestRepository,
    head: &str,
    first_page: &[Check],
) -> Result<Option<Vec<Check>>> {
    let mut seen = HashSet::new();
    if first_page.len() < 100
        && first_page
            .iter()
            .all(|c| seen.insert((&c.name, &c.workflow_name)))
    {
        return Ok(None);
    }
    let pages: Vec<serde_json::Value> = cli.graphql(
        &repo.host,
        &[
            "--paginate",
            "--slurp",
            "-f",
            CHECKS_QUERY,
            "-f",
            &format!("owner={}", repo.owner),
            "-f",
            &format!("name={}", repo.name),
            "-f",
            &format!("oid={head}"),
        ],
        None,
    )?;
    let mut checks = Vec::new();
    let count = pages.len();
    if count == 0 {
        return Err(Error::InvalidJson.into());
    }
    for (i, mut page) in pages.into_iter().enumerate() {
        let commit = page
            .pointer_mut("/data/repository/object")
            .ok_or(Error::InvalidJson)?;
        if commit["oid"] != head {
            return Err(Error::HeadChanged.into());
        }
        let contexts = commit
            .pointer_mut("/statusCheckRollup/contexts")
            .ok_or(Error::InvalidJson)?;
        if contexts["pageInfo"]["hasNextPage"] != (i + 1 < count) {
            return Err(Error::InvalidJson.into());
        }
        let nodes = contexts.get_mut("nodes").ok_or(Error::InvalidJson)?.take();
        let rows: Vec<Check> = serde_json::from_value(nodes).map_err(|_| Error::InvalidJson)?;
        checks.extend(rows);
    }
    Ok(Some(latest_runs(checks)))
}

pub(super) fn for_pull_request(
    cli: &Cli<'_>,
    service: &PullRequestService,
    selected: Option<&PullRequestRepository>,
    number: u32,
    head: Option<String>,
) -> Result<Vec<PullRequestCheck>> {
    if number == 0 || head.as_ref().is_some_and(|s| !valid_commit(s)) {
        return Err(Error::InvalidInput.into());
    }
    let repos = RepositorySet::resolve(cli, selected)?;
    let scope = service.checks.scope(&repos, &cli.repo.workspace);
    if let Some(head) = &head {
        if let Some(checks) = service.checks.get(&scope, &(number, head.clone())) {
            return Ok(checks);
        }
    }
    let (oid, checks) = fetch(cli, &repos.base, number, head.as_deref())?;
    let size = std::mem::size_of_val(checks.as_slice())
        + checks
            .iter()
            .map(|c| c.name.len() + c.link.as_ref().map_or(0, String::len))
            .sum::<usize>();
    if size <= 32 * 1024 {
        service.checks.insert(&scope, (number, oid), checks.clone());
    }
    Ok(checks)
}

pub(super) fn fetch(
    cli: &Cli<'_>,
    repo: &PullRequestRepository,
    number: u32,
    expected_head: Option<&str>,
) -> Result<(String, Vec<PullRequestCheck>)> {
    let view: Rollup = cli.json(
        &["pr", "view", &number.to_string(), "--repo", &repo.slug()],
        "headRefOid,statusCheckRollup",
    )?;
    if !valid_commit(&view.head_ref_oid) {
        return Err(Error::InvalidJson.into());
    }
    if expected_head.is_some_and(|head| head != view.head_ref_oid) {
        return Err(Error::HeadChanged.into());
    }
    let checks = view.status_check_rollup.unwrap_or_default();
    let checks = complete_rollup(cli, repo, &view.head_ref_oid, &checks)?.unwrap_or(checks);
    Ok((
        view.head_ref_oid,
        checks.into_iter().map(Check::detail).collect(),
    ))
}
