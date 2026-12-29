pub mod context;

use std::collections::{BTreeMap, HashMap};
use std::time::Duration;

use serde::{Deserialize, Serialize};
use specta::Type;

use crate::Entities;

#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize, Type)]
#[serde(rename_all = "camelCase")]
pub struct GitChangedFile {
    pub path: String,
    pub original_path: Option<String>,
    pub index_status: String,
    pub worktree_status: String,
    pub staged: bool,
    pub unstaged: bool,
    pub untracked: bool,
    pub status_label: String,
}

pub type ScmFile = GitChangedFile;

#[derive(Clone, Debug, Eq, PartialEq, Serialize, Type)]
#[serde(rename_all = "camelCase")]
pub struct ScmSummary {
    pub repo_root: String,
    pub branch: String,
    pub upstream: Option<String>,
    pub ahead: u32,
    pub behind: u32,
    pub is_detached: bool,
    pub is_loading: bool,
    pub truncated: bool,
    pub changed_count: usize,
    /// Lines since the last commit, new files included.
    pub added: u32,
    pub removed: u32,
    pub staged_count: usize,
    pub unstaged_count: usize,
    pub local_error: Option<String>,
    pub last_remote_error: Option<String>,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq, Serialize, Type)]
#[serde(rename_all = "camelCase")]
pub enum RemoteAction {
    Fetch,
    Pull,
    Push,
}

impl ScmSummary {
    pub fn contextual_action(&self) -> Option<RemoteAction> {
        self.upstream.as_ref()?;
        match (self.ahead, self.behind) {
            (0, 0) => Some(RemoteAction::Fetch),
            (0, _) => Some(RemoteAction::Pull),
            (_, 0) => Some(RemoteAction::Push),
            _ => None,
        }
    }
}

#[derive(Default)]
pub struct ScmModel {
    pub summary: Option<ScmSummary>,
    files: BTreeMap<String, ScmFile>,
}

impl ScmModel {
    pub fn opened(summary: ScmSummary) -> Self {
        Self {
            summary: Some(summary),
            ..Self::default()
        }
    }

    pub fn files(&self) -> &BTreeMap<String, ScmFile> {
        &self.files
    }

    pub fn reconcile(
        &mut self,
        mut summary: ScmSummary,
        files: impl IntoIterator<Item = ScmFile>,
    ) -> (bool, Entities) {
        let mut next = BTreeMap::new();
        for file in files {
            next.entry(file.path.clone()).or_insert(file);
        }
        summary.changed_count = next.len();
        summary.staged_count = next.values().filter(|file| file.staged).count();
        summary.unstaged_count = next.values().filter(|file| file.unstaged).count();

        let entities = Entities {
            upsert: next
                .iter()
                .filter(|(path, file)| self.files.get(*path) != Some(*file))
                .map(|(path, file)| {
                    (
                        path.clone(),
                        serde_json::to_value(file).expect("SCM file encodes to JSON"),
                    )
                })
                .collect(),
            remove: self
                .files
                .keys()
                .filter(|path| !next.contains_key(*path))
                .cloned()
                .collect(),
        };
        self.files = next;
        let summary_changed = self.summary.as_ref() != Some(&summary);
        self.summary = Some(summary);
        (summary_changed, entities)
    }
}

#[derive(Clone, Copy, Debug, Default, Deserialize, Eq, Ord, PartialEq, PartialOrd, Type)]
#[serde(rename_all = "camelCase")]
pub enum RefreshMode {
    Focus,
    #[default]
    Local,
    Auto,
    Always,
}

const WATCH_DELAY: Duration = Duration::from_millis(200);
const FOCUS_DELAY: Duration = Duration::from_millis(400);
const FOCUS_MIN_INTERVAL: Duration = Duration::from_millis(1500);
const AUTO_FETCH_INTERVAL: Duration = Duration::from_secs(300);

#[derive(Default)]
pub struct RefreshQueue {
    pending: Option<(Duration, RefreshMode, bool)>,
    focus: HashMap<String, Duration>,
    in_flight: Option<RefreshMode>,
    last_refresh: Option<Duration>,
    last_fetch: Option<Duration>,
}

impl RefreshQueue {
    pub fn request(&mut self, now: Duration, mode: RefreshMode, watched: bool) {
        if !watched && self.in_flight.is_some_and(|current| current >= mode) {
            return;
        }
        let deadline = if watched { now + WATCH_DELAY } else { now };
        self.pending = Some(match self.pending {
            Some((pending_deadline, pending_mode, pending_watched)) => (
                deadline.min(pending_deadline),
                mode.max(pending_mode),
                watched && pending_watched,
            ),
            None => (deadline, mode, watched),
        });
    }

    pub fn request_focus(&mut self, now: Duration, window: &str) {
        let due = self.focus.entry(window.into()).or_default();
        *due = (*due).max(now + FOCUS_DELAY);
    }

    pub fn cancel_focus(&mut self, window: &str) {
        self.focus.remove(window);
    }

    pub fn next_due(&self) -> Option<Duration> {
        self.pending
            .map(|(deadline, _, _)| deadline)
            .into_iter()
            .chain(self.focus.values().copied())
            .min()
    }

    pub fn take_due(&mut self, now: Duration) -> Option<RefreshMode> {
        if self.in_flight.is_some() || now < self.next_due()? {
            return None;
        }
        let focus_due = self.focus.values().any(|deadline| *deadline <= now);
        if focus_due {
            self.focus.retain(|_, deadline| *deadline > now);
        }
        self.in_flight = if self.pending.is_some_and(|(deadline, _, _)| deadline <= now) {
            self.pending.take().map(|(_, mode, _)| mode)
        } else if focus_due
            && self
                .last_refresh
                .is_none_or(|last| now.saturating_sub(last) >= FOCUS_MIN_INTERVAL)
        {
            Some(RefreshMode::Focus)
        } else {
            None
        };
        self.in_flight
    }

    pub fn completed(&mut self, now: Duration) {
        self.last_refresh = Some(now);
        self.in_flight = None;
        if let Some((deadline, _, true)) = &mut self.pending {
            *deadline = (*deadline).max(now + WATCH_DELAY);
        }
    }

    pub fn fetched(&mut self, now: Duration) {
        self.last_fetch = Some(now);
    }

    pub fn cancel_pending(&mut self) {
        self.pending = None;
        self.focus.clear();
        self.in_flight = None;
    }

    pub fn should_fetch(&self, now: Duration, mode: RefreshMode, has_upstream: bool) -> bool {
        has_upstream
            && (mode == RefreshMode::Always
                || mode == RefreshMode::Auto
                    && self
                        .last_fetch
                        .is_none_or(|last| now.saturating_sub(last) >= AUTO_FETCH_INTERVAL))
    }
}

#[derive(Default)]
pub struct RepositoryTargets {
    pins: HashMap<(String, String), String>,
}

impl RepositoryTargets {
    pub fn has_pin(&self, repo_id: &str) -> bool {
        self.pins.values().any(|pinned| pinned == repo_id)
    }

    pub fn get(&self, space_id: &str, workspace_key: &str) -> Option<&str> {
        self.pins
            .get(&(space_id.to_owned(), workspace_key.to_owned()))
            .map(String::as_str)
    }

    pub fn set(&mut self, space_id: String, workspace_key: String, repo_id: Option<String>) {
        let key = (space_id, workspace_key);
        match repo_id {
            Some(repo_id) => self.pins.insert(key, repo_id),
            None => self.pins.remove(&key),
        };
    }
}

#[cfg(test)]
#[path = "tests/model.rs"]
mod tests;
