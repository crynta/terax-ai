mod cache;
mod checks;
mod process;
mod pulls;
mod repository;
#[cfg(test)]
mod tests;
mod types;

pub use types::*;

use std::collections::HashMap;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use tauri::{Manager, WebviewWindow};
use tokio::sync::watch;

use crate::modules::workspace::WorkspaceRegistry;

use cache::Cache;
use process::{Cli, Gh};
use repository::RepositorySet;
use types::{PullRequestErrorKind as Error, Result};

type RequestKey = (String, String);
type Active = Arc<Mutex<HashMap<RequestKey, watch::Sender<bool>>>>;

#[derive(Default)]
pub struct PullRequestService {
    active: Active,
    branches: Cache<pulls::Head, Option<PullRequest>>,
    checks: Cache<(u32, String), Vec<PullRequestCheck>>,
}

struct Request {
    active: Active,
    key: RequestKey,
    cancelled: watch::Receiver<bool>,
}

impl Drop for Request {
    fn drop(&mut self) {
        self.active.lock().unwrap().remove(&self.key);
    }
}

impl PullRequestService {
    fn start(&self, window: &str, id: &str) -> Result<Request> {
        if id.is_empty() || id.len() > 64 {
            return Err(Error::InvalidInput.into());
        }
        let key = (window.to_owned(), id.to_owned());
        let mut active = self.active.lock().unwrap();
        if active.len() >= 16 || active.contains_key(&key) {
            return Err(Error::Busy.into());
        }
        let (sender, cancelled) = watch::channel(false);
        active.insert(key.clone(), sender);
        Ok(Request {
            active: self.active.clone(),
            key,
            cancelled,
        })
    }

    fn cancel(&self, window: &str, id: Option<&str>) {
        for ((owner, request), flag) in self.active.lock().unwrap().iter() {
            if owner == window && id.is_none_or(|id| id == request) {
                flag.send_replace(true);
            }
        }
    }

    pub(crate) fn cancel_window(&self, window: &str) {
        self.cancel(window, None);
    }
}

#[cfg(any(unix, test))]
async fn login_path(
    request: &Request,
    deadline: Instant,
    resolve: impl FnOnce() -> Gh + Send + 'static,
) -> Result<Gh> {
    let mut cancelled = request.cancelled.clone();
    // Dropping a JoinHandle does not stop a blocking task. Keep its permit
    // until the shared login-shell lookup really finishes, even on cancel.
    static RESOLVER: tokio::sync::Semaphore = tokio::sync::Semaphore::const_new(1);
    tokio::select! {
        biased;
        _ = cancelled.wait_for(|stop| *stop) => Err(Error::Cancelled.into()),
        _ = tokio::time::sleep_until(deadline.into()) => Err(Error::TimedOut.into()),
        result = async move {
            let permit = RESOLVER.acquire().await.expect("static semaphore");
            tokio::task::spawn_blocking(move || {
                let _permit = permit;
                resolve()
            }).await
        } => result.map_err(|_| Error::GhFailed.into()),
    }
}

async fn run<T: Send + 'static>(
    window: WebviewWindow,
    context: PullRequestContext,
    operation: impl FnOnce(&Cli<'_>, &PullRequestService, Option<&PullRequestRepository>) -> Result<T>
        + Send
        + 'static,
) -> Result<T> {
    let request = window
        .state::<PullRequestService>()
        .start(window.label(), &context.request_id)?;
    let deadline = Instant::now() + Duration::from_secs(30);
    #[cfg(unix)]
    let gh = login_path(&request, deadline, Gh::resolve).await?;
    #[cfg(windows)]
    let gh = Gh::new("gh", None);
    tauri::async_runtime::spawn_blocking(move || {
        let service = window.state::<PullRequestService>();
        let registry = window.state::<WorkspaceRegistry>();
        let cli = Cli::open(&registry, &context, &request.cancelled, gh, deadline)?;
        operation(&cli, &service, context.repository.as_ref())
    })
    .await
    .map_err(|_| Error::GhFailed)?
}

#[tauri::command]
#[specta::specta]
pub async fn pull_request_status(
    window: WebviewWindow,
    context: PullRequestContext,
) -> Result<PullRequestStatus> {
    run(window, context, |cli, _, selected| {
        RepositorySet::status(RepositorySet::resolve(cli, selected))
    })
    .await
}

#[tauri::command]
#[specta::specta]
pub async fn pull_requests_for_branches(
    window: WebviewWindow,
    context: PullRequestContext,
    branches: Vec<String>,
) -> Result<Vec<BranchPullRequest>> {
    if branches.is_empty() {
        return Ok(Vec::new());
    }
    run(window, context, move |cli, service, selected| {
        pulls::for_branches(cli, service, selected, branches)
    })
    .await
}

#[tauri::command]
#[specta::specta]
pub async fn pull_request_checks(
    window: WebviewWindow,
    context: PullRequestContext,
    number: u32,
    head_commit: Option<String>,
) -> Result<Vec<PullRequestCheck>> {
    run(window, context, move |cli, service, selected| {
        checks::for_pull_request(cli, service, selected, number, head_commit)
    })
    .await
}

#[tauri::command]
#[specta::specta]
pub async fn pull_request_create(
    window: WebviewWindow,
    context: PullRequestContext,
    request: CreatePullRequest,
) -> Result<CreatePullRequestResult> {
    run(window, context, move |cli, service, selected| {
        pulls::create(cli, service, selected, request)
    })
    .await
}

#[tauri::command]
#[specta::specta]
pub async fn pull_request_cancel(window: WebviewWindow, request_id: String) {
    window
        .state::<PullRequestService>()
        .cancel(window.label(), Some(&request_id));
}
