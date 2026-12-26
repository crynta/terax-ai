//! When a turn begins and ends, from what every agent was last seen doing.

use std::collections::BTreeMap;

use terax_control_protocol::orchestration::{AgentPhase, Observed, OrchAgent, Surface};
use terax_state::agents::reducer::{Agent, AgentState};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Doing {
    Working,
    /// Waits for an answer in the middle of its turn, if it has one.
    Asking,
    Resting,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Seen {
    pub agent: String,
    pub name: Option<String>,
    pub cwd: Option<String>,
    pub leaf: Option<u32>,
    pub doing: Doing,
    /// Goes up with every message the person sends.
    pub turn: u64,
}

impl Seen {
    pub fn pane(agent: &Agent) -> Self {
        Self {
            agent: agent.agent.clone(),
            name: None,
            cwd: agent.cwd.clone(),
            leaf: agent.pane_id,
            doing: match agent.state {
                AgentState::Working => Doing::Working,
                AgentState::NeedsApproval | AgentState::NeedsInput => Doing::Asking,
                _ => Doing::Resting,
            },
            turn: agent.turn,
        }
    }

    fn worker(agent: &OrchAgent) -> Self {
        Self {
            agent: serde_json::to_value(agent.kind)
                .ok()
                .and_then(|kind| kind.as_str().map(str::to_owned))
                .unwrap_or_default(),
            name: Some(agent.name.clone()),
            cwd: Some(agent.cwd.clone()),
            leaf: None,
            doing: match agent.phase {
                AgentPhase::Working => Doing::Working,
                AgentPhase::NeedsApproval | AgentPhase::NeedsInput | AgentPhase::Stopping => {
                    Doing::Asking
                }
                _ => Doing::Resting,
            },
            turn: 0,
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Edge {
    Began { key: String, who: Seen, at: u64 },
    Ended { key: String, at: u64 },
}

#[derive(Default)]
pub struct Tracker {
    /// The turn number of every agent inside a turn.
    running: BTreeMap<String, u64>,
    /// Terminals that show a worker. The worker itself is followed instead.
    worker_ptys: BTreeMap<String, u32>,
}

fn pane_key(pty: u32) -> String {
    format!("pane:{pty}")
}

impl Tracker {
    fn see(&mut self, key: String, seen: Seen, at: u64) -> Vec<Edge> {
        let running = self.running.get(&key).copied();
        let mut edges = Vec::new();
        let next = seen.doing == Doing::Working && running.is_some_and(|turn| turn != seen.turn);
        if running.is_some() && (next || seen.doing == Doing::Resting) {
            self.running.remove(&key);
            edges.push(Edge::Ended {
                key: key.clone(),
                at,
            });
        }
        if seen.doing == Doing::Working && (running.is_none() || next) {
            self.running.insert(key.clone(), seen.turn);
            edges.push(Edge::Began { key, who: seen, at });
        }
        edges
    }

    fn gone(&mut self, key: String, at: u64) -> Vec<Edge> {
        self.running
            .remove(&key)
            .map(|_| Edge::Ended { key, at })
            .into_iter()
            .collect()
    }

    pub fn pane(&mut self, pty: u32, seen: Option<Seen>, at: u64) -> Vec<Edge> {
        let key = pane_key(pty);
        match seen {
            Some(seen) if !self.worker_ptys.values().any(|id| *id == pty) => {
                self.see(key, seen, at)
            }
            _ => self.gone(key, at),
        }
    }

    pub fn workers<'a>(
        &mut self,
        agents: impl Iterator<Item = &'a OrchAgent>,
        at: u64,
    ) -> Vec<Edge> {
        let mut edges = Vec::new();
        let mut present = BTreeMap::new();
        let mut ptys = BTreeMap::new();
        for agent in agents.filter(|a| a.parent.is_some()) {
            let key = format!("worker:{}", agent.id);
            if let Surface::Pane { pty_id, .. } = agent.surface {
                ptys.insert(key.clone(), pty_id);
            }
            present.insert(key, agent);
        }
        for pty in ptys.values() {
            edges.extend(self.gone(pane_key(*pty), at));
        }
        self.worker_ptys = ptys;
        let lost: Vec<String> = self
            .running
            .keys()
            .filter(|key| key.starts_with("worker:") && !present.contains_key(*key))
            .cloned()
            .collect();
        for key in lost {
            edges.extend(self.gone(key, at));
        }
        for (key, agent) in present {
            // Out of contact is not finished. What it does now is unknown.
            if agent.phase == AgentPhase::Working && agent.observed != Observed::Live {
                continue;
            }
            edges.extend(self.see(key, Seen::worker(agent), at));
        }
        edges
    }
}

#[cfg(test)]
#[path = "tests/tracker.rs"]
mod tests;
