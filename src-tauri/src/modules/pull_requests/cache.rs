use std::collections::VecDeque;
use std::sync::Mutex;
use std::time::{Duration, Instant};

use crate::modules::workspace::WorkspaceEnv;

use super::checks::detail_counts;
use super::pulls::{Head, Source};
use super::repository::RepositorySet;
use super::types::{
    PullRequest, PullRequestCheck, PullRequestErrorKind as Error, PullRequestRepository, Result,
};

const TTL: Duration = Duration::from_secs(15);
const MAX_ENTRIES: usize = 128;

#[derive(Clone, PartialEq)]
struct Scope {
    repo: PullRequestRepository,
    login: String,
    workspace: WorkspaceEnv,
}

pub(super) enum Snapshot {
    Branch(Head, Option<PullRequest>),
    Checks {
        number: u32,
        source: Option<Source>,
        rows: Option<(String, Vec<PullRequestCheck>)>,
    },
}

impl Snapshot {
    pub fn invalidate_checks(number: u32) -> Self {
        Self::Checks {
            number,
            source: None,
            rows: None,
        }
    }

    fn affects(&self, head: &Head, number: Option<u32>) -> bool {
        match self {
            Self::Branch(other, _) => other.same_branch(head),
            Self::Checks {
                number: n, source, ..
            } => number == Some(*n) || source.as_ref().is_some_and(|s| head.matches(s)),
        }
    }

    fn overlaps(&self, other: &Self) -> bool {
        match (self, other) {
            (Self::Checks { number: a, .. }, Self::Checks { number: b, .. }) => a == b,
            (Self::Branch(head, pr), data) | (data, Self::Branch(head, pr)) => {
                data.affects(head, pr.as_ref().map(|pr| pr.number))
            }
        }
    }

    fn confirms(&self, summary: &Self) -> bool {
        match (self, summary) {
            (
                Self::Checks {
                    number,
                    rows: Some((oid, rows)),
                    ..
                },
                Self::Branch(_, Some(pr)),
            ) => *number == pr.number && *oid == pr.head_commit && detail_counts(rows) == pr.checks,
            _ => false,
        }
    }
}

struct Entry {
    scope: Scope,
    order: u64,
    at: Instant,
    valid: bool,
    data: Snapshot,
}

#[derive(Default)]
struct State {
    issued: u64,
    discarded: u64,
    entries: VecDeque<Entry>,
}

#[derive(Default)]
pub(super) struct Cache(Mutex<State>);

pub(super) struct Query<'a> {
    cache: &'a Cache,
    scope: Scope,
    order: u64,
}

impl Cache {
    pub fn query(&self, repos: &RepositorySet, workspace: &WorkspaceEnv) -> Query<'_> {
        self.begin(Scope {
            repo: repos.base.clone(),
            login: repos.login.clone(),
            workspace: workspace.clone(),
        })
    }

    fn begin(&self, scope: Scope) -> Query<'_> {
        let mut state = self.0.lock().unwrap();
        state.issued += 1;
        Query {
            cache: self,
            scope,
            order: state.issued,
        }
    }

    pub fn clear(&self) {
        let mut state = self.0.lock().unwrap();
        state.discarded = state.issued;
        state.entries.clear();
    }
}

impl Query<'_> {
    fn find<T>(&self, select: impl Fn(&Snapshot) -> Option<T>) -> Option<T> {
        self.cache
            .0
            .lock()
            .unwrap()
            .entries
            .iter()
            .rev()
            .filter(|entry| entry.valid && entry.scope == self.scope && entry.at.elapsed() < TTL)
            .find_map(|entry| select(&entry.data))
    }

    pub fn branch(&self, head: &Head) -> Option<Option<PullRequest>> {
        self.find(|data| match data {
            Snapshot::Branch(cached, pr) if cached.covers(head) => Some(pr.clone()),
            _ => None,
        })
    }

    pub fn checks(&self, number: u32, oid: &str) -> Option<Vec<PullRequestCheck>> {
        self.find(|data| match data {
            Snapshot::Checks {
                number: n,
                rows: Some((commit, rows)),
                ..
            } if *n == number && commit == oid => Some(rows.clone()),
            _ => None,
        })
    }

    pub fn finish<'a>(
        &self,
        mut heads: impl Iterator<Item = (&'a Head, Option<u32>)>,
    ) -> Result<()> {
        let state = self.cache.0.lock().unwrap();
        if state.discarded >= self.order
            || heads.any(|(head, number)| {
                state.entries.iter().any(|entry| {
                    entry.order > self.order
                        && entry.scope == self.scope
                        && entry.data.affects(head, number)
                })
            })
        {
            return Err(Error::Cancelled.into());
        }
        Ok(())
    }

    pub fn publish(&self, mut data: Snapshot) -> Result<()> {
        let mut state = self.cache.0.lock().unwrap();
        let related = |entry: &Entry| entry.scope == self.scope && data.overlaps(&entry.data);
        if state.discarded >= self.order
            || state
                .entries
                .iter()
                .any(|entry| entry.order > self.order && related(entry))
        {
            return Err(Error::Cancelled.into());
        }
        state.entries.retain_mut(|entry| {
            if !related(entry) {
                return true;
            }
            if std::mem::discriminant(&entry.data) == std::mem::discriminant(&data) {
                return false;
            }
            entry.valid &= data.confirms(&entry.data);
            entry.order = self.order;
            true
        });
        if state.entries.len() >= MAX_ENTRIES {
            if let Some(old) = state.entries.pop_front() {
                state.discarded = state.discarded.max(old.order.saturating_sub(1));
            }
        }
        let mut valid = true;
        if let Snapshot::Branch(_, Some(pr)) = &mut data {
            if pr.title.len() + pr.base.len() >= 4096 {
                pr.title = String::new();
                pr.base = String::new();
                valid = false;
            }
        }
        state.entries.push_back(Entry {
            scope: self.scope.clone(),
            order: self.order,
            valid,
            data,
            at: Instant::now(),
        });
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn scope(login: &str) -> Scope {
        Scope {
            repo: PullRequestRepository {
                host: "github.com".into(),
                owner: "org".into(),
                name: "test".into(),
            },
            workspace: WorkspaceEnv::Local,
            login: login.into(),
        }
    }

    fn checks(number: u32, oid: &str) -> Snapshot {
        Snapshot::Checks {
            number,
            source: None,
            rows: Some((oid.into(), Vec::new())),
        }
    }

    #[test]
    fn refresh_retains_other_accounts_and_rejects_late_writes() {
        let cache = Cache::default();
        let late = cache.begin(scope("alice"));
        cache.begin(scope("bob")).publish(checks(1, "bob")).unwrap();
        let current = cache.begin(scope("alice"));
        current.publish(checks(1, "new")).unwrap();
        late.publish(checks(2, "other")).unwrap();
        assert_eq!(
            late.publish(checks(1, "old")).unwrap_err().kind,
            Error::Cancelled
        );
        assert!(current.checks(1, "old").is_none());
        assert!(current.checks(1, "new").is_some());
        assert!(current.checks(2, "other").is_some());
        assert!(cache.begin(scope("bob")).checks(1, "bob").is_some());
    }

    #[test]
    fn expired_entries_and_late_results_after_creation_are_ignored() {
        let cache = Cache::default();
        let first = cache.begin(scope("alice"));
        first.publish(checks(1, "old")).unwrap();
        cache.0.lock().unwrap().entries[0].at -= TTL;
        assert!(first.checks(1, "old").is_none());
        for i in 0..=MAX_ENTRIES {
            cache
                .begin(scope("alice"))
                .publish(checks(i as u32, "current"))
                .unwrap();
        }
        assert!(first.checks(0, "current").is_none());
        assert!(first.checks(1, "current").is_some());
        let late = cache.begin(scope("alice"));
        cache.clear();
        assert_eq!(
            late.publish(checks(1, "late")).unwrap_err().kind,
            Error::Cancelled
        );
        assert!(cache.begin(scope("alice")).checks(1, "late").is_none());
    }
}
