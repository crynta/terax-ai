use serde::{Deserialize, Serialize};
use specta::Type;

use crate::modules::workspace::WorkspaceEnv;

#[derive(Deserialize, Type)]
#[serde(rename_all = "camelCase")]
pub struct PullRequestContext {
    pub request_id: String,
    pub repo_root: String,
    pub workspace: Option<WorkspaceEnv>,
    pub repository: Option<PullRequestRepository>,
}

#[derive(Clone, Debug, Deserialize, Eq, Hash, PartialEq, Serialize, Type)]
#[serde(rename_all = "camelCase")]
pub struct PullRequestRepository {
    pub host: String,
    pub owner: String,
    pub name: String,
}

#[derive(Debug, PartialEq, Serialize, Type)]
#[serde(tag = "kind", rename_all = "camelCase")]
pub enum PullRequestStatus {
    Missing,
    TooOld,
    SignedOut,
    RefreshRequired,
    NoGithubRemote,
    ChooseRepository { choices: Vec<PullRequestRepository> },
    Ready { repository: PullRequestRepository },
}

#[derive(Debug, Deserialize, Type)]
#[serde(rename_all = "camelCase")]
pub struct CreatePullRequest {
    pub title: String,
    pub body: String,
    pub base: String,
    pub draft: bool,
}

#[derive(Debug, PartialEq, Serialize, Type)]
#[serde(tag = "kind", rename_all = "camelCase")]
pub enum CreatePullRequestResult {
    NoUpstream,
    UnpushedCommits,
    Created { number: u32, url: String },
}

#[derive(Clone, Copy, Debug, Deserialize, PartialEq, Serialize, Type)]
#[serde(rename_all = "UPPERCASE")]
pub enum PullRequestState {
    Open,
    Merged,
    Closed,
}

#[derive(Clone, Copy, Debug, Deserialize, PartialEq, Serialize, Type)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
pub enum ReviewDecision {
    Approved,
    ChangesRequested,
    ReviewRequired,
}

#[derive(Clone, Copy, Debug, Deserialize, PartialEq, Serialize, Type)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
pub enum MergeState {
    Behind,
    Blocked,
    Clean,
    Dirty,
    Draft,
    HasHooks,
    Unstable,
    #[serde(other)]
    Unknown,
}

#[derive(Clone, Copy, Debug, PartialEq, Serialize, Type)]
#[serde(rename_all = "camelCase")]
pub enum CheckState {
    Passed,
    Failed,
    Running,
    Skipped,
}

#[derive(Clone, Debug, PartialEq, Serialize, Type)]
#[serde(rename_all = "camelCase")]
pub struct PullRequestCheck {
    pub name: String,
    pub state: CheckState,
    pub duration_ms: Option<u64>,
    pub link: Option<String>,
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Type)]
#[serde(rename_all = "camelCase")]
pub struct CheckCounts {
    pub passed: u32,
    pub failed: u32,
    pub running: u32,
    pub skipped: u32,
}

#[derive(Clone, Debug, PartialEq, Serialize, Type)]
#[serde(rename_all = "camelCase")]
pub struct PullRequest {
    pub number: u32,
    pub title: String,
    pub state: PullRequestState,
    pub draft: bool,
    pub url: String,
    pub base: String,
    pub head_commit: String,
    pub review_decision: Option<ReviewDecision>,
    pub merge_state: MergeState,
    pub checks: CheckCounts,
}

#[derive(Debug, Serialize, Type)]
#[serde(rename_all = "camelCase")]
pub struct BranchPullRequest {
    pub branch: String,
    pub pull_request: Option<PullRequest>,
}

#[derive(Clone, Copy, Debug, PartialEq, Serialize, Type)]
#[serde(rename_all = "camelCase")]
pub enum PullRequestErrorKind {
    InvalidInput,
    OutsideWorkspace,
    Git,
    Missing,
    TooOld,
    SignedOut,
    RefreshRequired,
    NoGithubRemote,
    ChooseRepository,
    WrongHost,
    DetachedHead,
    UpstreamChanged,
    HeadChanged,
    Busy,
    Cancelled,
    TimedOut,
    TooLarge,
    InvalidJson,
    GhFailed,
    CreateUnconfirmed,
}

#[derive(Debug, Serialize, Type)]
#[serde(rename_all = "camelCase")]
pub struct PullRequestError {
    pub kind: PullRequestErrorKind,
    pub message: &'static str,
    pub choices: Vec<PullRequestRepository>,
}

impl From<PullRequestErrorKind> for PullRequestError {
    fn from(kind: PullRequestErrorKind) -> Self {
        use PullRequestErrorKind::*;
        let message = match kind {
            InvalidInput => "Check the request, branch names and pull request fields.",
            OutsideWorkspace => "Open the repository as a workspace first.",
            Git => "Check that Git is installed and the folder is a working tree.",
            Missing => "Install GitHub CLI in this workspace environment.",
            TooOld => "Update GitHub CLI to a version with JSON authentication status.",
            SignedOut => "Sign in with GitHub CLI for this host and try again.",
            RefreshRequired => {
                "Run gh auth status in a terminal to refresh your sign-in, then retry."
            }
            NoGithubRemote => "Add a GitHub remote to this repository.",
            ChooseRepository => "Select a GitHub repository from the available remotes.",
            WrongHost => "Choose a base repository on the same host as the upstream branch.",
            DetachedHead => "Check out a branch before creating a pull request.",
            UpstreamChanged => {
                "Fetch and reconcile the upstream branch before creating a pull request."
            }
            HeadChanged => "The branch or pull request changed. Refresh the branch list.",
            Busy => "Wait for the current request or cancel it first.",
            Cancelled => "The request was cancelled.",
            TimedOut => "The request timed out. Check your connection and try again.",
            TooLarge => "Too much data returned. Request fewer branches or checks.",
            InvalidJson => "GitHub CLI returned unexpected data. Check for an update.",
            GhFailed => "Check your connection and repository access in GitHub CLI.",
            CreateUnconfirmed => {
                "Check GitHub for the pull request before trying to create it again."
            }
        };
        Self {
            kind,
            message,
            choices: Vec::new(),
        }
    }
}

pub(super) type Result<T> = std::result::Result<T, PullRequestError>;
