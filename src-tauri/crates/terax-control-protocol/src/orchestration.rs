use serde::{Deserialize, Serialize};

pub type AgentId = String;
pub type PromptId = String;
pub type MessageId = String;

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize, Copy)]
#[cfg_attr(feature = "specta", derive(specta::Type))]
#[serde(rename_all = "lowercase")]
pub enum AgentKind {
    Claude,
    Codex,
    Antigravity,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize, Copy)]
#[cfg_attr(feature = "specta", derive(specta::Type))]
#[serde(rename_all = "camelCase")]
pub enum AgentPhase {
    Starting,
    Working,
    NeedsApproval,
    NeedsInput,
    Idle,
    Stopping,
    Stopped,
    Failed,
    Lost,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "specta", derive(specta::Type))]
#[serde(
    tag = "kind",
    rename_all = "camelCase",
    rename_all_fields = "camelCase"
)]
pub enum Observed {
    Live,
    Stale { since: u64, reason: String },
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "specta", derive(specta::Type))]
#[serde(
    tag = "kind",
    rename_all = "camelCase",
    rename_all_fields = "camelCase"
)]
pub enum Surface {
    Headless,
    Pane {
        window: String,
        tab_id: u32,
        leaf_id: u32,
        pty_id: u32,
    },
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "specta", derive(specta::Type))]
#[serde(
    tag = "kind",
    rename_all = "camelCase",
    rename_all_fields = "camelCase"
)]
pub enum NativeRef {
    Claude {
        short_id: Option<String>,
        session_id: String,
    },
    Codex {
        thread_id: String,
    },
    Antigravity {
        session_id: String,
    },
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize, Copy, PartialOrd, Ord)]
#[cfg_attr(feature = "specta", derive(specta::Type))]
#[serde(rename_all = "camelCase")]
pub enum FsAccess {
    ReadOnly,
    WorkspaceWrite,
    Full,
}
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize, Copy, PartialOrd, Ord)]
#[cfg_attr(feature = "specta", derive(specta::Type))]
#[serde(rename_all = "camelCase")]
pub enum ApprovalMode {
    Ask,
    AutoEdits,
    Auto,
    Never,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize, Copy)]
#[cfg_attr(feature = "specta", derive(specta::Type))]
#[serde(rename_all = "camelCase")]
pub struct AccessProfile {
    pub fs: FsAccess,
    pub network: bool,
    pub approvals: ApprovalMode,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize, Copy)]
#[cfg_attr(feature = "specta", derive(specta::Type))]
#[serde(rename_all = "camelCase")]
pub enum TurnStatus {
    Completed,
    Interrupted,
    Failed,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "specta", derive(specta::Type))]
#[serde(rename_all = "camelCase")]
pub struct TurnResult {
    pub turn: u32,
    pub status: TurnStatus,
    pub preview: String,
    pub truncated: bool,
    pub at: u64,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "specta", derive(specta::Type))]
#[serde(rename_all = "camelCase")]
pub struct Usage {
    pub context_tokens: Option<u64>,
    pub context_window: Option<u64>,
    pub total_tokens: Option<u64>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "specta", derive(specta::Type))]
#[serde(rename_all = "camelCase")]
pub struct OrchAgent {
    pub id: AgentId,
    pub kind: AgentKind,
    pub name: String,
    pub model: Option<String>,
    pub effort: Option<String>,
    pub parent: Option<AgentId>,
    pub root: AgentId,
    pub depth: u8,
    pub project_root: String,
    pub cwd: String,
    pub task_id: Option<String>,
    pub native: Option<NativeRef>,
    pub surface: Surface,
    pub phase: AgentPhase,
    pub observed: Observed,
    pub access: Option<AccessProfile>,
    pub started_at: u64,
    pub phase_since: u64,
    pub last_result: Option<TurnResult>,
    pub queued_messages: u32,
    pub usage: Option<Usage>,
    pub error: Option<OrchError>,
    pub lead_ended: bool,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "specta", derive(specta::Type))]
#[serde(
    tag = "kind",
    rename_all = "camelCase",
    rename_all_fields = "camelCase"
)]
pub enum PromptKind {
    Command {
        command: String,
        cwd: String,
        reason: Option<String>,
    },
    FileChange {
        paths: Vec<String>,
        reason: Option<String>,
    },
    Permissions {
        summary: String,
    },
    Tool {
        tool: String,
        input_preview: String,
    },
    Question {
        text: String,
        options: Vec<String>,
    },
    Trust {
        path: String,
    },
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "specta", derive(specta::Type))]
#[serde(rename_all = "camelCase")]
pub struct OrchPrompt {
    pub id: PromptId,
    pub agent: AgentId,
    pub prompt: PromptKind,
    pub choices: Vec<PromptChoice>,
    pub at: u64,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize, Copy)]
#[cfg_attr(feature = "specta", derive(specta::Type))]
#[serde(rename_all = "camelCase")]
pub enum PromptChoice {
    Allow,
    AllowForSession,
    Deny,
    Answer,
    OpenTerminal,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "specta", derive(specta::Type))]
#[serde(
    tag = "kind",
    rename_all = "camelCase",
    rename_all_fields = "camelCase"
)]
pub enum PromptAnswer {
    Allow,
    AllowForSession,
    Deny { message: Option<String> },
    Answer { text: String },
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "specta", derive(specta::Type))]
#[serde(rename_all = "camelCase")]
pub struct OrchSummary {
    pub running: u32,
    pub needs_you: Vec<AgentId>,
    pub connectors: Vec<ConnectorStatus>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "specta", derive(specta::Type))]
#[serde(rename_all = "camelCase")]
pub struct ConnectorStatus {
    pub kind: AgentKind,
    pub available: bool,
    pub version: Option<String>,
    pub reason: Option<OrchError>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "specta", derive(specta::Type))]
#[serde(
    tag = "kind",
    rename_all = "camelCase",
    rename_all_fields = "camelCase"
)]
pub enum Workspace {
    Project,
    Cwd { path: String },
    NewTask { name: String },
    Task { id: String },
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "specta", derive(specta::Type))]
#[serde(rename_all = "camelCase")]
pub struct StartRequest {
    pub kind: AgentKind,
    pub name: String,
    pub prompt: String,
    pub model: Option<String>,
    pub effort: Option<String>,
    pub workspace: Workspace,
    pub access: Option<AccessProfile>,
    pub parent: Option<AgentId>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "specta", derive(specta::Type))]
#[serde(
    tag = "method",
    content = "params",
    rename_all = "camelCase",
    rename_all_fields = "camelCase"
)]
pub enum OrchRequest {
    Start(StartRequest),
    Send {
        agent: AgentId,
        text: String,
        interrupt: bool,
    },
    Wait {
        agents: Vec<AgentId>,
        timeout_secs: u32,
        after: Option<u64>,
    },
    Read {
        agent: AgentId,
        turn: Option<u32>,
        max_bytes: Option<u32>,
    },
    List {
        include_ended: bool,
    },
    Stop {
        agent: AgentId,
        descendants: Descendants,
    },

    Remove {
        agent: AgentId,
    },
    AnswerPrompt {
        prompt: PromptId,
        answer: PromptAnswer,
    },
    OpenTerminal {
        agent: AgentId,
    },
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize, Copy)]
#[cfg_attr(feature = "specta", derive(specta::Type))]
#[serde(rename_all = "camelCase")]
pub enum Descendants {
    Stop,
    Detach,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "specta", derive(specta::Type))]
#[serde(
    tag = "kind",
    rename_all = "camelCase",
    rename_all_fields = "camelCase"
)]
pub enum Caller {
    Person,
    Pane { pane_id: u32 },
    Agent { id: AgentId },
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "specta", derive(specta::Type))]
#[serde(
    tag = "kind",
    rename_all = "camelCase",
    rename_all_fields = "camelCase"
)]
pub enum OrchResponse {
    Started {
        agent: Box<OrchAgent>,
    },
    Sent {
        message: MessageId,
        delivery: Delivery,
    },
    Waited {
        events: Vec<OrchEvent>,
        cursor: u64,
        timed_out: bool,
    },
    ReadResult {
        agent: AgentId,
        result: Option<TurnResult>,
        text: String,
        truncated: bool,
    },
    Listed {
        agents: Vec<OrchAgent>,
    },
    Stopped {
        agents: Vec<AgentId>,
    },
    Opened {
        argv: Vec<String>,
        cwd: String,
    },
    Done,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize, Copy)]
#[cfg_attr(feature = "specta", derive(specta::Type))]
#[serde(rename_all = "camelCase")]
pub enum Delivery {
    Queued,
    Sent,
    Acknowledged,
    Failed,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "specta", derive(specta::Type))]
#[serde(
    tag = "kind",
    rename_all = "camelCase",
    rename_all_fields = "camelCase"
)]
pub enum OrchEvent {
    PhaseChanged {
        agent: AgentId,
        phase: AgentPhase,
        seq: u64,
        at: u64,
    },
    TurnFinished {
        agent: AgentId,
        result: TurnResult,
        seq: u64,
    },
    MessageDelivered {
        agent: AgentId,
        message: MessageId,
        seq: u64,
    },
    MessageFailed {
        agent: AgentId,
        message: MessageId,
        error: OrchError,
        seq: u64,
    },
    Ended {
        agent: AgentId,
        phase: AgentPhase,
        seq: u64,
    },
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "specta", derive(specta::Type))]
#[serde(rename_all = "camelCase")]
pub struct OrchError {
    pub code: OrchErrorCode,
    pub message: String,
    pub detail: Option<serde_json::Value>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize, Copy)]
#[cfg_attr(feature = "specta", derive(specta::Type))]
#[serde(rename_all = "snake_case")]
pub enum OrchErrorCode {
    NotFound,
    CallerUnknown,
    OutOfProject,
    CapReached,
    DepthExceeded,
    BudgetExceeded,
    AccessExceedsLead,
    InvalidName,
    InvalidRequest,
    TrustRequired,
    AgentUnavailable,
    VersionUnsupported,
    NotInstalled,
    ConnectorDown,
    TargetBusyAtPrompt,
    AlreadyEnded,
    UnsupportedWorkspace,
    NotPermittedForAgents,
    Timeout,
    Internal,
}

pub const CLAUDE_MODELS: &[&str] = &["haiku", "sonnet", "opus", "fable"];
