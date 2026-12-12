use serde::{Deserialize, Serialize};
use specta::Type;

const DEFAULT_MAX_ROUNDS: u32 = 3;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize, Type)]
#[serde(rename_all = "snake_case")]
pub enum ManagedPhase {
    Spawning,
    Working,
    Reviewing,
    Done,
}

#[derive(Debug, Deserialize, Type)]
#[serde(rename_all = "camelCase")]
pub struct ManagedRegistration {
    pub leaf_id: u32,
    pub tab_id: u32,
    pub session_id: String,
    pub task: String,
    pub cwd: Option<String>,
    pub max_rounds: Option<u32>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Type)]
#[serde(rename_all = "camelCase")]
pub struct ManagedAgent {
    pub leaf_id: u32,
    pub tab_id: u32,
    pub session_id: String,
    pub task: String,
    pub cwd: Option<String>,
    pub rounds: u32,
    pub max_rounds: u32,
    pub phase: ManagedPhase,
    pub reviewed_at_round: Option<u32>,
    pub pending_review: bool,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Type)]
#[serde(rename_all = "camelCase")]
pub struct ManagedReview {
    pub leaf_id: u32,
    pub session_id: String,
    pub directive: String,
}

impl ManagedAgent {
    pub fn new(registration: ManagedRegistration) -> Self {
        Self {
            leaf_id: registration.leaf_id,
            tab_id: registration.tab_id,
            session_id: registration.session_id,
            task: registration.task,
            cwd: registration.cwd,
            rounds: 0,
            max_rounds: registration.max_rounds.unwrap_or(DEFAULT_MAX_ROUNDS),
            phase: ManagedPhase::Spawning,
            reviewed_at_round: None,
            pending_review: false,
        }
    }

    pub fn bump_round(&mut self) {
        self.rounds = self.rounds.saturating_add(1);
        self.pending_review = false;
        self.phase = ManagedPhase::Working;
    }

    pub fn on_finished(&mut self, active_session_id: Option<&str>) -> Option<ManagedReview> {
        if !self.can_review() {
            return None;
        }
        if active_session_id != Some(self.session_id.as_str()) {
            self.pending_review = true;
            return None;
        }
        Some(self.fire_review())
    }

    pub fn take_pending_review(&mut self, session_id: &str) -> Option<ManagedReview> {
        if self.session_id != session_id || !self.pending_review {
            return None;
        }
        self.pending_review = false;
        self.can_review().then(|| self.fire_review())
    }

    fn can_review(&self) -> bool {
        self.phase != ManagedPhase::Done
            && self.rounds < self.max_rounds
            && self
                .reviewed_at_round
                .is_none_or(|round| round < self.rounds)
    }

    fn fire_review(&mut self) -> ManagedReview {
        self.reviewed_at_round = Some(self.rounds);
        self.pending_review = false;
        self.phase = ManagedPhase::Reviewing;
        let last_round = if self.max_rounds - self.rounds <= 1 {
            " This is the last automatic review round, so make any follow-up count."
        } else {
            ""
        };
        let task = &self.task;
        let directive = format!(
            "The Claude Code agent you are supervising has finished its turn on:\n\n> {task}\n\nCall read_agent_output to see what it actually did and reported. Then decide: if the task is complete, confirm it is done (do not call send_to_agent); otherwise call send_to_agent with one precise follow-up.{last_round}"
        );
        ManagedReview {
            leaf_id: self.leaf_id,
            session_id: self.session_id.clone(),
            directive,
        }
    }
}

#[cfg(test)]
#[path = "tests/managed.rs"]
mod tests;
