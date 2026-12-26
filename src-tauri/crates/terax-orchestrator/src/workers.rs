use super::*;
use std::sync::Arc;

const RETENTION: u64 = 60 * 86_400_000;
const LIMIT: usize = 8192;

/// Provider-qualified identities only. Share the index across reducer transitions
/// and discovery snapshots so neither needs to copy the history on each event.
#[derive(Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct WorkerSessions {
    ids: Arc<BTreeMap<String, u64>>,
    #[serde(skip)]
    next_expiry: Option<u64>,
}

impl WorkerSessions {
    pub(super) fn valid(&self) -> bool {
        self.ids.len() <= LIMIT
    }

    pub fn contains(&self, key: &str, now: u64) -> bool {
        self.ids
            .get(key)
            .is_some_and(|at| now.saturating_sub(*at) <= RETENTION)
    }

    fn remember(&mut self, key: String, now: u64) {
        if self.ids.get(&key) == Some(&now) {
            return;
        }
        let ids = Arc::make_mut(&mut self.ids);
        ids.insert(key, now);
        if ids.len() > LIMIT {
            let oldest = ids.iter().min_by_key(|(_, at)| **at).unwrap().0.clone();
            ids.remove(&oldest);
        }
        let expiry = now.saturating_add(RETENTION);
        self.next_expiry = Some(self.next_expiry.unwrap_or(expiry).min(expiry));
    }

    pub(super) fn prune(&mut self, now: u64) {
        if self.ids.is_empty() || self.next_expiry.is_some_and(|at| now <= at) {
            return;
        }
        Arc::make_mut(&mut self.ids).retain(|_, at| now.saturating_sub(*at) <= RETENTION);
        self.next_expiry = self.ids.values().min().map(|t| t.saturating_add(RETENTION));
    }

    pub(super) fn record(&mut self, r: &Record, now: u64) {
        if r.typed {
            return;
        }
        match &r.agent.native {
            Some(NativeRef::Claude { session_id, .. }) => {
                self.remember(format!("claude:{session_id}"), now)
            }
            Some(NativeRef::Codex { thread_id }) => {
                self.remember(format!("codex:{thread_id}"), now)
            }
            Some(NativeRef::Antigravity { session_id }) => {
                self.remember(format!("agy:{session_id}"), now)
            }
            None => (),
        }
        // A Claude clear or compact can rotate the hook id without changing
        // the launch id. Keep both, including prior rotations.
        if let Some((id, _)) = &r.hook_session {
            self.remember(format!("claude:{id}"), now);
        }
    }
}

impl State {
    pub fn worker_sessions(&self) -> &WorkerSessions {
        &self.data.workers
    }

    pub(super) fn remove_record(&mut self, id: &str, now: u64) {
        if let Some(r) = self.data.records.remove(id) {
            self.data.workers.record(&r, now);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn history_evicts_oldest_and_expires_without_another_launch() {
        let mut history = WorkerSessions::default();
        for n in 0..=LIMIT {
            history.remember(format!("codex:{n}"), n as u64);
        }
        assert_eq!(history.ids.len(), LIMIT);
        assert!(!history.contains("codex:0", LIMIT as u64));
        assert!(history.contains("codex:1", RETENTION + 1));
        history.prune(RETENTION + 2);
        assert!(!history.ids.contains_key("codex:1"));
        assert!(history.ids.contains_key("codex:2"));
        history.prune(RETENTION + LIMIT as u64 + 1);
        assert!(history.ids.is_empty());
    }
}
