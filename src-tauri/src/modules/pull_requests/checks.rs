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
    started_at: Option<String>,
    completed_at: Option<String>,
    #[serde(alias = "detailsUrl", alias = "targetUrl")]
    link: Option<String>,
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

// List and view return at most 100 checks. Only pr checks can read further
// pages, and its result doesn't include the commit it belongs to.
pub(super) fn complete_rollup(
    cli: &Cli<'_>,
    repo: &PullRequestRepository,
    number: u32,
    head: &str,
    first_page: &[Check],
) -> Result<Option<Vec<Check>>> {
    if first_page.len() < 100 {
        return Ok(None);
    }

    let number = number.to_string();
    let slug = repo.slug();
    let checks = cli.json(
        &["pr", "checks", &number, "--repo", &slug],
        "name,state,startedAt,completedAt,link",
    )?;
    let current: Rollup = cli.json(&["pr", "view", &number, "--repo", &slug], "headRefOid")?;
    if current.head_ref_oid != head {
        return Err(Error::HeadChanged.into());
    }
    Ok(Some(checks))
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
    let checks = complete_rollup(cli, repo, number, &view.head_ref_oid, &checks)?.unwrap_or(checks);
    Ok((
        view.head_ref_oid,
        checks.into_iter().map(Check::detail).collect(),
    ))
}
