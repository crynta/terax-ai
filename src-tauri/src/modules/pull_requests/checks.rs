use std::collections::{HashMap, HashSet};

use serde::Deserialize;
use time::{format_description::well_known::Rfc3339, OffsetDateTime};

use super::cache::Snapshot;
use super::process::Cli;
use super::pulls::{valid_commit, Source};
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
    app: Option<Node>,
    workflow_run: Option<WorkflowRun>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct WorkflowRun {
    id: Option<String>,
    event: Option<String>,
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
        let state = match self.state.as_str() {
            "COMPLETED" => self.conclusion.as_deref().unwrap_or_default(),
            state => state,
        };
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
    count_states(checks.iter().map(Check::state))
}

pub(super) fn detail_counts(checks: &[PullRequestCheck]) -> CheckCounts {
    count_states(checks.iter().map(|check| check.state))
}

fn count_states(states: impl Iterator<Item = CheckState>) -> CheckCounts {
    let mut counts = CheckCounts::default();
    for state in states {
        match state {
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
    #[serde(flatten)]
    source: Option<Source>,
}

#[derive(Debug)]
pub(super) struct View {
    pub oid: String,
    pub checks: Vec<PullRequestCheck>,
    pub source: Option<Source>,
}

const CHECKS_QUERY: &str = r#"query=query($owner: String!, $name: String!, $oid: GitObjectID!, $number: Int!, $endCursor: String) {
  repository(owner: $owner, name: $name) {
    pullRequest(number: $number) { headRefOid }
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
                checkSuite { app { id } workflowRun { id event runNumber runAttempt workflow { id } } }
              }
            }
          }
        }
      }
    }
  }
}"#;

#[derive(Eq, Hash, PartialEq)]
struct Job<'a> {
    app: &'a str,
    workflow: &'a str,
    event: &'a str,
    run: Option<&'a str>,
    number: u64,
    name: &'a str,
}

fn attempt(check: &Check) -> Option<(Job<'_>, u64)> {
    let suite = check.check_suite.as_ref()?;
    let run = suite.workflow_run.as_ref()?;
    let job = Job {
        app: &suite.app.as_ref()?.id,
        workflow: &run.workflow.as_ref()?.id,
        event: run.event.as_deref()?,
        run: run.id.as_deref(),
        number: run.run_number.filter(|n| *n != 0)?,
        name: &check.name,
    };
    if [job.app, job.workflow, job.event, job.name].contains(&"") || job.run == Some("") {
        return None;
    }
    Some((job, run.run_attempt.filter(|a| *a != 0)?))
}

fn latest_runs(mut checks: Vec<Check>) -> Vec<Check> {
    let mut widths = HashMap::new();
    for key in checks.iter().filter_map(attempt) {
        *widths.entry(key).or_insert(0usize) += 1;
    }
    let mut latest_full = HashMap::<Job<'_>, (usize, u64)>::new();
    for ((job, number), width) in widths {
        let best = latest_full.entry(job).or_default();
        *best = (*best).max((width, number));
    }
    let keep: Vec<_> = checks
        .iter()
        .map(|check| attempt(check).is_none_or(|(job, n)| n >= latest_full[&job].1))
        .collect();
    let mut keep = keep.into_iter();
    checks.retain(|_| keep.next().unwrap());
    checks
}

pub(super) fn complete_rollup(
    cli: &Cli<'_>,
    repo: &PullRequestRepository,
    number: u32,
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
            "-F",
            &format!("number={number}"),
        ],
        None,
    )?;
    let mut checks = Vec::new();
    let count = pages.len();
    if count == 0 {
        return Err(Error::InvalidJson.into());
    }
    if count > 100 {
        return Err(Error::TooLarge.into());
    }
    let mut cursors = HashSet::new();
    for (i, mut page) in pages.into_iter().enumerate() {
        if page.get("errors").is_some() {
            return Err(Error::InvalidJson.into());
        }
        let repo = page
            .pointer_mut("/data/repository")
            .ok_or(Error::InvalidJson)?;
        let current = repo["pullRequest"]["headRefOid"]
            .as_str()
            .ok_or(Error::InvalidJson)?;
        if current != head {
            return Err(Error::HeadChanged.into());
        }
        let commit = repo.get_mut("object").ok_or(Error::InvalidJson)?;
        if commit["oid"].as_str().ok_or(Error::InvalidJson)? != head {
            return Err(Error::HeadChanged.into());
        }
        let contexts = commit
            .pointer_mut("/statusCheckRollup/contexts")
            .ok_or(Error::InvalidJson)?;
        let info = &contexts["pageInfo"];
        let more = i + 1 < count;
        if info["hasNextPage"] != more {
            return Err(Error::InvalidJson.into());
        }
        match &info["endCursor"] {
            serde_json::Value::String(cursor)
                if !cursor.trim().is_empty() && cursors.insert(cursor.clone()) => {}
            serde_json::Value::Null if !more => {}
            _ => return Err(Error::InvalidJson.into()),
        }
        let nodes = contexts.get_mut("nodes").ok_or(Error::InvalidJson)?.take();
        let rows: Vec<Check> = serde_json::from_value(nodes).map_err(|_| Error::InvalidJson)?;
        if rows.is_empty() || rows.len() > 100 {
            return Err(Error::InvalidJson.into());
        }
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
    let query = service.cache.query(&repos, &cli.repo.workspace);
    if let Some(checks) = head.as_ref().and_then(|oid| query.checks(number, oid)) {
        return Ok(checks);
    }
    let View {
        oid,
        checks,
        source,
    } = match fetch(cli, &repos.base, number, head.as_deref()) {
        Ok(result) => result,
        Err(error) => {
            query.publish(Snapshot::Checks(number, None))?;
            return Err(error);
        }
    };
    let size = std::mem::size_of_val(checks.as_slice())
        + checks
            .iter()
            .map(|c| c.name.len() + c.link.as_ref().map_or(0, String::len))
            .sum::<usize>();
    let cached = (size <= 32 * 1024).then(|| View {
        oid,
        checks: checks.clone(),
        source,
    });
    query.publish(Snapshot::Checks(number, cached))?;
    Ok(checks)
}

pub(super) fn fetch(
    cli: &Cli<'_>,
    repo: &PullRequestRepository,
    number: u32,
    expected_head: Option<&str>,
) -> Result<View> {
    let view: Rollup = cli.json(
        &["pr", "view", &number.to_string(), "--repo", &repo.slug()],
        "headRefOid,headRefName,headRepositoryOwner,headRepository,statusCheckRollup",
    )?;
    if !valid_commit(&view.head_ref_oid) {
        return Err(Error::InvalidJson.into());
    }
    if expected_head.is_some_and(|head| head != view.head_ref_oid) {
        return Err(Error::HeadChanged.into());
    }
    let checks = view.status_check_rollup.unwrap_or_default();
    let checks = complete_rollup(cli, repo, number, &view.head_ref_oid, &checks)?.unwrap_or(checks);
    Ok(View {
        oid: view.head_ref_oid,
        checks: checks.into_iter().map(Check::detail).collect(),
        source: view.source.filter(Source::known),
    })
}
