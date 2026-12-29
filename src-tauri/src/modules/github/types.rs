use serde::{Deserialize, Serialize};

use crate::modules::git::review_page::{FilePatch, PageFile};

#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize, specta::Type)]
pub struct GithubRepo {
    pub host: String,
    pub owner: String,
    pub name: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, specta::Type)]
#[serde(
    tag = "kind",
    rename_all = "camelCase",
    rename_all_fields = "camelCase"
)]
pub enum GithubProblem {
    NoGh,
    SignedOut {
        host: String,
    },
    /// The folder is not in a repository, or its remotes are elsewhere.
    NotGithub,
    /// `gh` of a WSL distribution is not reached yet.
    Wsl,
    NotFound,
    Offline,
    /// A newer question took the place of this one.
    Dropped,
    /// The pull request got new commits since it was read.
    Moved,
    Failed {
        message: String,
    },
}

pub type Result<T> = std::result::Result<T, GithubProblem>;

impl GithubProblem {
    pub fn failed(message: impl Into<String>) -> Self {
        Self::Failed {
            message: message.into(),
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, specta::Type)]
#[serde(rename_all = "camelCase")]
pub enum GithubState {
    Open,
    Draft,
    Merged,
    Closed,
    /// An issue closed as not planned or as a duplicate.
    NotPlanned,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, specta::Type)]
#[serde(rename_all = "camelCase")]
pub enum GithubCheckState {
    Failed,
    Running,
    Passed,
    Skipped,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, specta::Type)]
pub struct GithubCheck {
    pub name: String,
    pub workflow: Option<String>,
    pub state: GithubCheckState,
    pub url: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, specta::Type)]
pub struct GithubChecks {
    /// What GitHub itself makes of all of them.
    pub state: GithubCheckState,
    pub list: Vec<GithubCheck>,
    /// There are more than were read.
    pub cut: bool,
}

#[derive(Deserialize, specta::Type)]
#[serde(rename_all = "camelCase")]
pub struct GithubCreate {
    pub branch: String,
    pub head_sha: String,
    pub base: String,
    pub title: String,
    pub body: String,
    pub draft: bool,
}

#[derive(Debug, Serialize, specta::Type)]
pub struct GithubCreated {
    pub number: u32,
    pub url: String,
    /// An earlier attempt may already have opened this pull request.
    pub existing: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, specta::Type)]
#[serde(rename_all = "camelCase")]
pub enum MergeMethod {
    Squash,
    Merge,
    Rebase,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, specta::Type)]
#[serde(rename_all = "camelCase")]
pub enum Mergeable {
    Yes,
    /// GitHub is still working it out.
    Checking,
    Conflicts,
    /// The base branch has commits this one needs first.
    Behind,
    /// A rule of the repository is not met: a review or a required check.
    Blocked,
    /// It waits in the merge queue.
    Queued,
    /// A draft, or already closed.
    No,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, specta::Type)]
#[serde(rename_all = "camelCase")]
pub struct GithubPull {
    pub base: String,
    pub head: String,
    /// The owner of the head branch when it lies in a fork.
    pub from: Option<String>,
    pub base_sha: String,
    pub head_sha: String,
    pub added: u32,
    pub removed: u32,
    pub files: u32,
    pub checks: Option<GithubChecks>,
    pub mergeable: Mergeable,
    /// Whether this person may merge here.
    pub allowed: bool,
    /// The ways the repository allows, the usual one first.
    pub methods: Vec<MergeMethod>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, specta::Type)]
#[serde(rename_all = "camelCase")]
pub struct GithubComment {
    pub author: String,
    pub body: String,
    pub at: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, specta::Type)]
#[serde(rename_all = "camelCase")]
pub struct GithubItem {
    pub repo: GithubRepo,
    pub number: u32,
    pub title: String,
    pub url: String,
    pub state: GithubState,
    pub author: String,
    pub body: String,
    pub created_at: String,
    /// Only a pull request has it.
    pub pull: Option<GithubPull>,
    /// The newest comments of an issue, oldest first.
    pub comments: Vec<GithubComment>,
    pub earlier: u32,
}

#[derive(Debug, Clone, Serialize, specta::Type)]
pub struct GithubFiles {
    pub files: Vec<PageFile>,
    pub patches: Vec<FilePatch>,
    pub truncated: bool,
}

/// One line in a list.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, specta::Type)]
pub struct GithubFound {
    pub number: u32,
    pub title: String,
    pub state: GithubState,
    /// Only a pull request has a branch.
    pub branch: Option<String>,
    pub checks: Option<GithubCheckState>,
}
