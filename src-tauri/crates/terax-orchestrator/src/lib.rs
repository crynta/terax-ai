mod delivery;
mod engine;
#[cfg(debug_assertions)]
pub mod fake;
pub mod join;
pub mod journal;
pub mod mcp;
mod observe;
mod policy;
mod reduce;
mod workers;
pub use workers::WorkerSessions;

use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, VecDeque};

pub use engine::*;
pub use policy::{cap_access, Limits};
pub use reduce::valid_thread_id;
pub use terax_control_protocol::orchestration::*;
use OrchErrorCode as Code;

pub type Result<T> = std::result::Result<T, OrchError>;

pub fn error(code: Code, message: impl Into<String>) -> OrchError {
    OrchError {
        code,
        message: message.into(),
        detail: None,
    }
}

#[derive(Clone, Debug)]
pub struct Location {
    pub project: String,
    pub cwd: String,
    pub task_id: Option<String>,
}

#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub struct PromptKey {
    pub endpoint: String,
    pub native: String,
    pub request: String,
}

#[derive(Clone, Debug)]
pub struct Session {
    pub endpoint: String,
    pub native: NativeRef,
    pub phase: AgentPhase,
    pub access: Option<AccessProfile>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum LeadMode {
    Standard,
    ClaudePlan,
    ClaudeAutoEdits,
    ClaudeAuto,
    CodexReader,
}

impl LeadMode {
    pub fn from_claude(value: Option<&str>) -> Self {
        match value {
            Some("plan" | "readOnly" | "read-only") => Self::ClaudePlan,
            Some("acceptEdits") => Self::ClaudeAutoEdits,
            Some("auto" | "bypassPermissions") => Self::ClaudeAuto,
            _ => Self::Standard,
        }
    }

    fn approvals(self) -> ApprovalMode {
        match self {
            Self::ClaudeAuto => ApprovalMode::Auto,
            Self::ClaudeAutoEdits => ApprovalMode::AutoEdits,
            _ => ApprovalMode::Ask,
        }
    }

    pub fn claude(plan: bool) -> Self {
        if plan {
            Self::ClaudePlan
        } else {
            Self::Standard
        }
    }
}

#[derive(Clone, Debug)]
pub enum Input {
    FlushResults,
    CheckDeadlines,
    WakeDelivery {
        agent: AgentId,
        message: MessageId,
    },
    Adopt {
        session: Session,
        surface: Surface,
        location: Location,
        mode: LeadMode,
    },
    ClaudeMode {
        agent: String,
        mode: LeadMode,
    },
    Request {
        caller: Caller,
        request: OrchRequest,
        location: Option<Location>,
    },
    Connected {
        agent: AgentId,
        session: Session,
    },
    HookSession {
        agent: AgentId,
        session: String,
        pid: u32,
    },
    WorkerStale(AgentId),
    WorkerBlocked {
        agent: AgentId,
        error: OrchError,
    },
    Disconnected {
        endpoint: String,
        reason: String,
    },
    Reconcile {
        endpoint: String,
        sessions: Vec<Session>,
    },
    Prompt {
        key: PromptKey,
        prompt: PromptKind,
        choices: Vec<PromptChoice>,
    },
    Resolved(PromptKey),
    AnswerFailed {
        key: PromptKey,
        error: OrchError,
    },
    StopFailed {
        agent: AgentId,
        error: OrchError,
    },
    Acknowledged {
        agent: AgentId,
        message: MessageId,
    },
    SendFailed {
        agent: AgentId,
        message: MessageId,
        error: OrchError,
    },
    WorkerFinal {
        agent: AgentId,
        event: String,
        observation: Box<Input>,
    },
    WorkerKey {
        agent: AgentId,
        hash: String,
    },
    StopDelivery {
        agent: AgentId,
        message: MessageId,
    },
    TerminalOnly(PromptKey),
    Usage {
        agent: AgentId,
        usage: Usage,
    },
    Surface {
        agent: AgentId,
        surface: Surface,
    },
    Requeue {
        agent: AgentId,
        message: MessageId,
    },
    CompletedTurn {
        agent: AgentId,
        native_turn: String,
        status: TurnStatus,
        text: String,
    },
    Working(AgentId),
    ClaudeContinued(AgentId),
    Interrupted(AgentId),
    Finished {
        agent: AgentId,
        status: TurnStatus,
        text: String,
        continued: bool,
    },
    Ended {
        agent: AgentId,
        error: Option<OrchError>,
    },
}

#[derive(Clone, Debug)]
pub enum Effect {
    Start {
        agent: Box<OrchAgent>,
        prompt: String,
    },
    Send {
        agent: AgentId,
        message: MessageId,
        text: String,
        interrupt: bool,
    },
    Stop(AgentId),
    Answer(PromptKey, PromptAnswer),
}

#[derive(Clone, Copy, PartialEq, Eq, Default)]
enum ReaderStatus {
    #[default]
    Regular,
    Restricted,
    Unverified,
}

#[derive(Clone, PartialEq, Serialize, Deserialize)]
struct Record {
    agent: OrchAgent,
    endpoint: Option<String>,
    ceiling: AccessProfile,
    #[serde(default)]
    typed: bool,
    #[serde(skip)]
    reader: ReaderStatus,
    #[serde(default)]
    plan: Option<bool>,
    turn: u32,
    #[serde(default)]
    last_native_turn: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    worker_hash: Option<String>,
    #[serde(default)]
    hook_session: Option<(String, u32)>,
    #[serde(default, skip_serializing_if = "VecDeque::is_empty")]
    final_ids: VecDeque<String>,
    #[serde(skip)]
    before_stop: Option<AgentPhase>,
    #[serde(skip)]
    text: Option<String>,
    // Only set while saving, for an answer that is longer than its preview.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    whole: Option<String>,
    #[serde(skip)]
    ending: Option<String>,
    #[serde(default)]
    received_turn: Option<u32>,
}

impl Record {
    /// Its last turn is complete and the answer has arrived where it belongs.
    fn done(&self) -> bool {
        self.agent.last_result.as_ref().is_some_and(|result| {
            result.status == TurnStatus::Completed
                && result.turn == self.turn
                && self.received_turn == Some(result.turn)
        })
    }
}

fn ended(phase: AgentPhase) -> bool {
    matches!(
        phase,
        AgentPhase::Stopped | AgentPhase::Failed | AgentPhase::Lost
    )
}

fn native_id(native: &NativeRef) -> &str {
    match native {
        NativeRef::Claude { session_id, .. } => session_id,
        NativeRef::Codex { thread_id } => thread_id,
        NativeRef::Antigravity { session_id } => session_id,
    }
}

#[derive(Clone, PartialEq, Serialize, Deserialize)]
struct Pending {
    target: AgentId,
    text: String,
    interrupt: bool,
    delivery: Delivery,
    wake: bool,
    #[serde(default)]
    results: Vec<delivery::WorkerResult>,
    #[serde(skip)]
    dispatched_text: Option<String>,
    #[serde(skip)]
    via_waiter: bool,
    #[serde(skip)]
    notice: Option<String>,
    // Keep the existing journal key. Previous versions set this when a
    // result might already have been delivered. Never dispatch it again.
    #[serde(rename = "replayed")]
    manual_only: bool,
}

#[derive(Clone, Default, PartialEq, Serialize, Deserialize)]
struct Data {
    #[serde(default)]
    workers: WorkerSessions,
    records: BTreeMap<AgentId, Record>,
    messages: BTreeMap<MessageId, Pending>,
    starts: BTreeMap<AgentId, Vec<u64>>,
    #[serde(default)]
    sends: BTreeMap<AgentId, Vec<u64>>,
    serial: u64,
    seq: u64,
}

#[derive(Clone, Default)]
pub struct State {
    data: Data,
    prompts: BTreeMap<PromptKey, OrchPrompt>,
    resolved: VecDeque<PromptKey>,
    answering: std::collections::BTreeSet<PromptKey>,
    continuations: BTreeMap<AgentId, MessageId>,
    events: VecDeque<OrchEvent>,
    /// Hosts opting in schedule a single FlushResults after collecting a batch.
    pub batch_wakes: bool,
    pending_wakes: std::collections::BTreeSet<AgentId>,
    rewake: std::collections::BTreeSet<AgentId>,
    interrupted: std::collections::BTreeSet<AgentId>,
    sent_until: BTreeMap<MessageId, u64>,
    notified: std::collections::BTreeSet<String>,
    flush_scheduled: bool,
    // Pending MCP reads temporarily own delivery for their worker. Never journal these.
    reading: BTreeMap<AgentId, usize>,
    pub limits: Limits,
    pub connectors: Vec<ConnectorStatus>,
    pub set_aside: Option<journal::SetAside>,
}

impl State {
    pub fn interrupted(&self, id: &str) -> bool {
        self.interrupted.contains(id)
    }

    pub fn prefer_waiter(&mut self, id: &str, enabled: bool) {
        if enabled {
            self.rewake.insert(id.into());
        } else {
            self.rewake.remove(id);
        }
    }

    pub fn retry_pane(&mut self, id: &str) {
        if self.typed(id)
            && self.agent(id).is_ok_and(|a| {
                a.kind == AgentKind::Claude
                    && a.phase == AgentPhase::Idle
                    && a.observed == Observed::Live
                    && a.queued_messages > 0
            })
        {
            self.pending_wakes.insert(id.into());
        }
    }

    pub fn schedule_flush(&mut self) -> bool {
        if self.flush_scheduled || self.pending_wakes.is_empty() {
            return false;
        }
        self.flush_scheduled = true;
        true
    }
    pub fn received_final(&self, id: &str, event: &str) -> bool {
        self.data
            .records
            .get(id)
            .is_some_and(|r| r.final_ids.iter().any(|e| e == event))
    }
    pub fn hook_session(&self, id: &str) -> Option<&(String, u32)> {
        self.data.records.get(id)?.hook_session.as_ref()
    }
    pub fn typed(&self, id: &str) -> bool {
        self.data.records.get(id).is_some_and(|r| r.typed)
    }
    /// Apply restrictions to uncertain launches too. Only Restricted proves
    /// that a worker was actually started without a shell or MCP.
    pub fn reader_only(&self, id: &str) -> bool {
        self.data
            .records
            .get(id)
            .is_some_and(|r| r.reader != ReaderStatus::Regular)
    }
    pub fn launch_access(&self, id: &str) -> Option<AccessProfile> {
        Some(self.data.records.get(id)?.ceiling)
    }
    pub fn worker_hash(&self, id: &str) -> Option<&str> {
        self.data.records.get(id)?.worker_hash.as_deref()
    }
    pub fn turn(&self, id: &str) -> Option<u32> {
        self.data.records.get(id).map(|r| r.turn)
    }
    pub fn ending(&self, id: &str) -> Option<&str> {
        self.data.records.get(id)?.ending.as_deref()
    }
    pub fn received_turn(&self, id: &str) -> Option<u32> {
        self.data.records.get(id)?.received_turn
    }
    pub fn events(&self) -> impl DoubleEndedIterator<Item = &OrchEvent> {
        self.events.iter()
    }
    pub fn last_native_turn(&self, id: &str) -> Option<&str> {
        self.data.records.get(id)?.last_native_turn.as_deref()
    }
    pub fn agents(&self) -> impl Iterator<Item = &OrchAgent> {
        self.data.records.values().map(|r| &r.agent)
    }
    /// The terminal feed already owns an unlinked typed Codex session.
    /// The sidebar can match its workers to the exact provider session.
    pub fn sidebar_agents(&self) -> impl Iterator<Item = &OrchAgent> {
        self.agents().filter(|a| {
            !(self.typed(&a.id) && a.kind == AgentKind::Codex && a.surface == Surface::Headless)
        })
    }
    pub fn has_prompt(&self, key: &PromptKey) -> bool {
        self.prompts.contains_key(key)
    }
    pub fn pending_continuation(&self, id: &str) -> Option<&str> {
        self.continuations.get(id).map(String::as_str)
    }
    pub fn prompt_keys(&self) -> impl Iterator<Item = &PromptKey> {
        self.prompts.keys()
    }
    pub fn prompts(&self) -> impl Iterator<Item = &OrchPrompt> {
        self.prompts.values()
    }
    pub fn agent(&self, id: &str) -> Result<&OrchAgent> {
        self.data
            .records
            .get(id)
            .map(|r| &r.agent)
            .ok_or_else(|| error(Code::NotFound, "Unknown agent"))
    }
    pub fn summary(&self) -> OrchSummary {
        let mut summary = OrchSummary {
            running: 0,
            needs_you: vec![],
            connectors: self.connectors.clone(),
        };
        for agent in self.sidebar_agents() {
            if !ended(agent.phase) && agent.observed == Observed::Live {
                summary.running += 1;
            }
            if matches!(
                agent.phase,
                AgentPhase::NeedsApproval | AgentPhase::NeedsInput
            ) {
                summary.needs_you.push(agent.id.clone());
            }
        }
        summary
    }
    pub fn delivery(&self, id: &str) -> Option<Delivery> {
        self.data.messages.get(id).map(|m| m.delivery).or_else(|| {
            self.events.iter().rev().find_map(|e| match e {
                OrchEvent::MessageDelivered { message, .. } if message == id => {
                    Some(Delivery::Acknowledged)
                }
                OrchEvent::MessageFailed { message, .. } if message == id => Some(Delivery::Failed),
                _ => None,
            })
        })
    }
}
