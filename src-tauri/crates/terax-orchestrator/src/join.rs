use super::*;
use serde_json::Value;
use std::sync::Arc;

#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub struct Key {
    pub endpoint: String,
    pub thread: String,
    pub call: String,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Call {
    pub key: Key,
    pub turn: String,
    pub project: String,
    pub server: String,
    pub tool: String,
    pub arguments: Value,
}

#[derive(Default)]
pub struct Join {
    pending: BTreeMap<Key, (u64, Call, Option<AgentId>)>,
    spent: std::collections::BTreeSet<Arc<Key>>,
    order: VecDeque<Arc<Key>>,
}

fn unknown() -> OrchError {
    error(Code::CallerUnknown, "Unmatched tool call")
}

impl Join {
    pub fn started(
        &mut self,
        item: Call,
        verified_agent: AgentId,
        now: u64,
    ) -> Result<Option<Caller>> {
        if verified_agent.is_empty() {
            return Err(unknown());
        }
        self.accept(item, Some(verified_agent), now)
    }
    pub fn claim(&mut self, call: Call, now: u64) -> Result<Option<Caller>> {
        self.accept(call, None, now)
    }
    pub fn expire(&mut self, now: u64) -> Vec<(Key, OrchError)> {
        let mut expired = vec![];
        self.pending.retain(|key, (at, _, _)| {
            if now < *at || now - *at >= 2000 {
                expired.push((key.clone(), unknown()));
                false
            } else {
                true
            }
        });
        for (key, _) in &expired {
            self.spend(key.clone());
        }
        expired
    }
    fn spend(&mut self, key: Key) {
        if self.order.len() >= 65536 {
            self.spent.remove(&self.order.pop_front().unwrap());
        }
        let key = Arc::new(key);
        self.spent.insert(Arc::clone(&key));
        self.order.push_back(key);
    }
    fn accept(&mut self, call: Call, agent: Option<AgentId>, now: u64) -> Result<Option<Caller>> {
        let k = &call.key;
        if [
            &k.endpoint,
            &k.thread,
            &k.call,
            &call.server,
            &call.turn,
            &call.project,
            &call.tool,
        ]
        .iter()
        .any(|s| s.trim().is_empty())
            || !call.arguments.is_object()
            || self.spent.contains(k)
        {
            return Err(unknown());
        }
        if let Some((at, other, owner)) = self.pending.remove(k) {
            self.spend(k.clone());
            if now < at || now - at >= 2000 || other != call || owner.is_some() == agent.is_some() {
                return Err(unknown());
            }
            return Ok(Some(Caller::Agent {
                id: owner.or(agent).unwrap(),
            }));
        }
        if self.pending.len() >= 256 {
            return Err(unknown());
        }
        self.pending.insert(k.clone(), (now, call, agent));
        Ok(None)
    }
}
