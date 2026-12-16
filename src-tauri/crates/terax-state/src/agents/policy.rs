use std::collections::VecDeque;

use serde::{Deserialize, Serialize};
use specta::Type;

const COOLDOWN_MS: u64 = 2_000;
const MAX_RECENT: usize = 64;
const MAX_HISTORY: usize = 50;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Type)]
#[serde(rename_all = "snake_case")]
pub enum NotificationKind {
    Attention,
    Finished,
    Error,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Type)]
#[serde(rename_all = "snake_case")]
pub enum AgentSource {
    Terminal,
    Local,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Type)]
#[serde(rename_all = "snake_case")]
pub enum NotificationDelivery {
    Native,
    Toast,
    Bell,
}

#[derive(Clone, Copy, Debug, Default)]
pub struct NotificationFocus {
    pub focused: bool,
    pub visible: bool,
}

#[derive(Clone, Copy, Debug)]
pub struct NotificationSettings {
    pub enabled: bool,
    pub sound: bool,
}

impl Default for NotificationSettings {
    fn default() -> Self {
        Self {
            enabled: true,
            sound: true,
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Type)]
#[serde(rename_all = "camelCase")]
pub struct NotificationTarget {
    pub source: AgentSource,
    pub agent: String,
    pub kind: NotificationKind,
    pub tab_id: Option<u32>,
    pub leaf_id: u32,
}

#[derive(Debug)]
pub struct NotificationIntent {
    pub target: NotificationTarget,
    pub title: String,
    pub body: Option<String>,
}

impl NotificationIntent {
    pub fn terminal(
        agent: &str,
        kind: NotificationKind,
        tab_id: Option<u32>,
        leaf_id: u32,
        tab_title: Option<&str>,
    ) -> Self {
        let name = display_agent(agent);
        let title = match kind {
            NotificationKind::Attention => format!("{name} needs your input"),
            NotificationKind::Finished => format!("{name} finished"),
            NotificationKind::Error => format!("{name} run failed"),
        };
        Self {
            target: NotificationTarget {
                source: AgentSource::Terminal,
                agent: agent.to_owned(),
                kind,
                tab_id,
                leaf_id,
            },
            title,
            body: tab_title.map(str::to_owned),
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Type)]
#[serde(rename_all = "camelCase")]
pub struct AgentNotification {
    #[serde(flatten)]
    pub target: NotificationTarget,
    pub id: String,
    pub at: u64,
    pub read: bool,
    pub title: String,
    pub body: Option<String>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Type)]
#[serde(rename_all = "camelCase")]
pub struct NotificationEffect {
    pub notification: AgentNotification,
    pub delivery: NotificationDelivery,
    pub sound: bool,
}

impl NotificationEffect {
    pub fn play_sound(&self, native_requested: bool) -> bool {
        self.sound
            && match self.delivery {
                NotificationDelivery::Native => native_requested,
                NotificationDelivery::Toast => true,
                NotificationDelivery::Bell => false,
            }
    }

    pub fn native_body(&self) -> &str {
        self.notification
            .body
            .as_deref()
            .unwrap_or(&self.notification.target.agent)
    }
}

#[derive(Default)]
pub struct NotificationState {
    recent: VecDeque<(NotificationTarget, u64)>,
    history: VecDeque<AgentNotification>,
    sequence: u64,
}

impl NotificationState {
    pub fn route(
        &mut self,
        intent: NotificationIntent,
        focus: NotificationFocus,
        settings: NotificationSettings,
        now: u64,
    ) -> Option<NotificationEffect> {
        if !settings.enabled {
            return None;
        }
        let allow_toast = intent.target.source == AgentSource::Local
            || intent.target.kind != NotificationKind::Finished;
        let delivery = delivery(focus, allow_toast)?;
        if !self.admit(&intent.target, now) {
            return None;
        }
        self.sequence += 1;
        let notification = AgentNotification {
            target: intent.target,
            id: format!("n{}", self.sequence),
            at: now,
            read: false,
            title: intent.title,
            body: intent.body,
        };
        if self.history.len() == MAX_HISTORY {
            self.history.pop_back();
        }
        self.history.push_front(notification.clone());
        Some(NotificationEffect {
            notification,
            delivery,
            sound: settings.sound && delivery != NotificationDelivery::Bell,
        })
    }

    fn admit(&mut self, target: &NotificationTarget, now: u64) -> bool {
        if let Some(index) = self.recent.iter().position(|(key, _)| key == target) {
            let previous = self.recent[index].1;
            if now
                .checked_sub(previous)
                .is_some_and(|delta| delta < COOLDOWN_MS)
            {
                return false;
            }
            self.recent.remove(index);
        }
        if self.recent.len() == MAX_RECENT {
            self.recent.pop_front();
        }
        self.recent.push_back((target.clone(), now));
        true
    }

    pub fn history(&self) -> &VecDeque<AgentNotification> {
        &self.history
    }

    pub fn mark_all_read(&mut self) -> bool {
        let mut changed = false;
        for entry in &mut self.history {
            changed |= !entry.read;
            entry.read = true;
        }
        changed
    }

    pub fn clear(&mut self) -> bool {
        let changed = !self.history.is_empty();
        self.history.clear();
        changed
    }
}

fn delivery(focus: NotificationFocus, allow_toast: bool) -> Option<NotificationDelivery> {
    match (focus.focused, focus.visible, allow_toast) {
        (true, true, _) => None,
        (false, _, _) => Some(NotificationDelivery::Native),
        (true, false, true) => Some(NotificationDelivery::Toast),
        (true, false, false) => Some(NotificationDelivery::Bell),
    }
}

pub fn display_agent(agent: &str) -> String {
    match agent.to_ascii_lowercase().as_str() {
        "" => "Agent".to_owned(),
        "claude" => "Claude Code".to_owned(),
        "codex" => "Codex".to_owned(),
        "gemini" => "Gemini".to_owned(),
        "pi" => "Pi".to_owned(),
        "opencode" => "OpenCode".to_owned(),
        "grok" => "Grok".to_owned(),
        "terax" => "Terax".to_owned(),
        _ => {
            let mut chars = agent.chars();
            let first = chars.next().expect("empty label handled above");
            let mut name: String = first.to_uppercase().collect();
            name.push_str(chars.as_str());
            name
        }
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize, Type)]
#[serde(rename_all = "kebab-case")]
pub enum LocalRunStatus {
    #[default]
    Idle,
    Thinking,
    Streaming,
    AwaitingApproval,
    Error,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Type)]
#[serde(rename_all = "snake_case")]
pub enum LocalAgentStatus {
    Working,
    Waiting,
}

#[derive(Default)]
pub struct LocalRunState {
    status: LocalRunStatus,
}

impl LocalRunState {
    pub fn live_status(&self) -> Option<LocalAgentStatus> {
        match self.status {
            LocalRunStatus::AwaitingApproval => Some(LocalAgentStatus::Waiting),
            LocalRunStatus::Thinking | LocalRunStatus::Streaming => Some(LocalAgentStatus::Working),
            LocalRunStatus::Idle | LocalRunStatus::Error => None,
        }
    }

    pub fn update(
        &mut self,
        status: LocalRunStatus,
        error: Option<String>,
    ) -> Option<NotificationIntent> {
        let was_busy = self.live_status().is_some();
        if std::mem::replace(&mut self.status, status) == status {
            return None;
        }
        let (kind, title, body) = match status {
            LocalRunStatus::AwaitingApproval => (
                NotificationKind::Attention,
                "Terax needs your approval",
                Some("Approve a tool to continue".to_owned()),
            ),
            LocalRunStatus::Error => (NotificationKind::Error, "Terax run failed", error),
            LocalRunStatus::Idle if was_busy => (
                NotificationKind::Finished,
                "Terax finished",
                Some("Your task is ready".to_owned()),
            ),
            _ => return None,
        };
        Some(NotificationIntent {
            target: NotificationTarget {
                source: AgentSource::Local,
                agent: "Terax".to_owned(),
                kind,
                tab_id: Some(0),
                leaf_id: 0,
            },
            title: title.to_owned(),
            body,
        })
    }
}

#[cfg(test)]
#[path = "tests/policy.rs"]
mod tests;
