use std::collections::VecDeque;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::Mutex;
use std::time::{Duration, Instant};

use crate::modules::workspace::WorkspaceEnv;

use super::repository::RepositorySet;
use super::types::PullRequestRepository;

const TTL: Duration = Duration::from_secs(15);
const MAX_ENTRIES: usize = 128;

#[derive(Clone, PartialEq)]
pub(super) struct Scope {
    repo: PullRequestRepository,
    login: String,
    workspace: WorkspaceEnv,
    generation: usize,
}

struct Entry<K, V> {
    scope: Scope,
    key: K,
    value: V,
    at: Instant,
}

pub(super) struct Cache<K, V> {
    entries: Mutex<VecDeque<Entry<K, V>>>,
    generation: AtomicUsize,
}

impl<K, V> Default for Cache<K, V> {
    fn default() -> Self {
        Self {
            entries: Mutex::default(),
            generation: AtomicUsize::default(),
        }
    }
}

impl<K: PartialEq, V: Clone> Cache<K, V> {
    pub fn scope(&self, repos: &RepositorySet, workspace: &WorkspaceEnv) -> Scope {
        Scope {
            repo: repos.base.clone(),
            login: repos.login.clone(),
            workspace: workspace.clone(),
            generation: self.generation.load(Ordering::Acquire),
        }
    }

    pub fn get(&self, scope: &Scope, key: &K) -> Option<V> {
        let mut entries = self.entries.lock().unwrap();
        while entries.front().is_some_and(|e| e.at.elapsed() >= TTL) {
            entries.pop_front();
        }
        entries
            .iter()
            .rev()
            .find(|e| e.scope == *scope && e.key == *key)
            .map(|e| e.value.clone())
    }

    pub fn insert(&self, scope: &Scope, key: K, value: V) {
        let mut entries = self.entries.lock().unwrap();
        if scope.generation != self.generation.load(Ordering::Acquire) {
            return;
        }
        if entries.len() >= MAX_ENTRIES {
            entries.pop_front();
        }
        entries.push_back(Entry {
            scope: scope.clone(),
            key,
            value,
            at: Instant::now(),
        });
    }

    pub fn invalidate(&self, scope: &mut Scope, matches: impl Fn(&K, &V) -> bool) {
        let mut entries = self.entries.lock().unwrap();
        let previous = self.generation.fetch_add(1, Ordering::Release);
        let next = previous.wrapping_add(1);
        entries.retain_mut(|entry| {
            if entry.scope.repo == scope.repo
                && entry.scope.login == scope.login
                && entry.scope.workspace == scope.workspace
                && matches(&entry.key, &entry.value)
            {
                return false;
            }
            entry.scope.generation = next;
            true
        });
        if scope.generation == previous {
            scope.generation = next;
        }
    }

    pub fn clear(&self) {
        let mut entries = self.entries.lock().unwrap();
        self.generation.fetch_add(1, Ordering::Release);
        entries.clear();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn refresh_retains_other_accounts_and_rejects_late_writes() {
        let mut scope = Scope {
            repo: PullRequestRepository {
                host: "github.com".into(),
                owner: "org".into(),
                name: "test".into(),
            },
            workspace: WorkspaceEnv::Local,
            login: "alice".into(),
            generation: 0,
        };
        let other = Scope {
            login: "bob".into(),
            ..scope.clone()
        };
        let late = scope.clone();
        let cache = Cache::default();
        cache.insert(&scope, 1, "old");
        cache.insert(&scope, 2, "other");
        cache.insert(&other, 1, "bob");
        cache.invalidate(&mut scope, |key, _| *key == 1);
        cache.insert(&late, 1, "late");
        assert_eq!(cache.get(&scope, &1), None);
        assert_eq!(cache.get(&scope, &2), Some("other"));
        let other = Scope {
            generation: scope.generation,
            ..other
        };
        assert_eq!(cache.get(&other, &1), Some("bob"));
    }

    #[test]
    fn expired_entries_and_late_results_after_creation_are_ignored() {
        let scope = Scope {
            repo: PullRequestRepository {
                host: "github.com".into(),
                owner: "org".into(),
                name: "test".into(),
            },
            workspace: WorkspaceEnv::Local,
            login: "alice".into(),
            generation: 0,
        };
        let cache = Cache::default();
        cache.insert(&scope, 1, "old");
        cache.entries.lock().unwrap()[0].at -= TTL;
        assert_eq!(cache.get(&scope, &1), None);
        for i in 0..=MAX_ENTRIES {
            cache.insert(&scope, i, "current");
        }
        assert_eq!(cache.get(&scope, &0), None);
        assert_eq!(cache.get(&scope, &1), Some("current"));
        cache.clear();
        cache.insert(&scope, 1, "late");
        assert_eq!(cache.get(&scope, &1), None);
    }
}
