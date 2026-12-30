use std::collections::BTreeMap;

use serde::Serialize;
use specta::Type;
use terax_control_protocol::hook::{
    AgentEvent, HookFacts, HookKind, PermissionInfo, SubagentInfo, ToolInfo, MAX_SUBAGENTS,
};

const MAX_RUNNING_TOOLS: usize = 64;
const MAX_PENDING_PERMISSIONS: usize = 8;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Type)]
#[serde(rename_all = "kebab-case")]
pub enum AgentState {
    Starting,
    Working,
    NeedsInput,
    NeedsApproval,
    Done,
    Error,
    Idle,
    Exited,
}

impl AgentState {
    pub fn needs_attention(self) -> bool {
        matches!(
            self,
            Self::NeedsApproval | Self::NeedsInput | Self::Error | Self::Done
        )
    }

    pub(super) fn is_active(self) -> bool {
        matches!(self, Self::Working | Self::NeedsApproval | Self::NeedsInput)
    }

    fn urgency(self) -> u8 {
        match self {
            Self::NeedsApproval => 0,
            Self::NeedsInput => 1,
            Self::Error => 2,
            Self::Done => 3,
            _ => 9,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Type)]
#[serde(rename_all = "lowercase")]
pub enum WaitingReason {
    Permission,
    Input,
    Idle,
    Elicitation,
    Attention,
    Error,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Type)]
#[serde(rename_all = "lowercase")]
pub enum Provenance {
    Process,
    Osc,
    Hook,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SignalKind {
    Idle,
    Approval,
    Started,
    Working,
    Attention,
    Finished,
    CodexDone,
    Error,
    Exited,
}

pub enum ModelEvent<'a> {
    Hook(&'a AgentEvent),
    Signal {
        id: u32,
        kind: SignalKind,
        agent: Option<&'a str>,
        at: u64,
    },
    Remove,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Type)]
#[serde(rename_all = "camelCase")]
pub struct CurrentTool {
    pub id: Option<String>,
    pub name: String,
    pub input_preview: String,
    pub started_at: u64,
    #[serde(skip)]
    order: u64,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Type)]
pub struct PermissionSuggestion {
    pub label: String,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Type)]
#[serde(rename_all = "camelCase")]
pub struct PendingPermission {
    pub request_id: Option<String>,
    pub tool: String,
    pub input_preview: String,
    pub suggestions: Vec<PermissionSuggestion>,
    pub at: u64,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Type)]
#[serde(rename_all = "lowercase")]
pub enum SubagentState {
    Running,
    Done,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Type)]
#[serde(rename_all = "camelCase")]
pub struct SubagentSummary {
    pub id: String,
    #[serde(rename = "type")]
    pub agent_type: String,
    pub state: SubagentState,
    pub started_at: u64,
    pub ended_at: Option<u64>,
    pub name: Option<String>,
    #[serde(skip)]
    order: u64,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Type)]
#[serde(rename_all = "camelCase")]
pub struct Agent {
    pub pty_id: u32,
    pub pane_id: Option<u32>,
    pub agent: String,
    pub state: AgentState,
    pub waiting_reason: Option<WaitingReason>,
    pub session_id: Option<String>,
    #[serde(skip)]
    pub transcript_path: Option<String>,
    pub cwd: Option<String>,
    pub last_message: Option<String>,
    #[serde(skip)]
    pub last_prompt: Option<String>,
    pub current_tool: Option<CurrentTool>,
    // The page shows current_tool. Retain the other calls only for matching completions.
    #[serde(skip)]
    pub running_tools: BTreeMap<String, CurrentTool>,
    pub subagents: BTreeMap<String, SubagentSummary>,
    pub pending_permissions: Vec<PendingPermission>,
    pub turn: u64,
    pub provenance: Provenance,
    pub started_at: u64,
    pub updated_at: u64,
    pub state_since: u64,
    pub attention_since: Option<u64>,
    #[serde(skip)]
    event_order: u64,
    // A later approval notice is separate from the outstanding broker request.
    #[serde(skip)]
    #[specta(skip)]
    pub(super) conflicting_notice_at: Option<u64>,
}

impl Agent {
    fn new(
        pty_id: u32,
        pane_id: Option<u32>,
        agent: &str,
        provenance: Provenance,
        state: AgentState,
        at: u64,
    ) -> Self {
        Self {
            pty_id,
            pane_id,
            agent: agent.into(),
            state,
            waiting_reason: None,
            session_id: None,
            transcript_path: None,
            cwd: None,
            last_message: None,
            last_prompt: None,
            current_tool: None,
            running_tools: BTreeMap::new(),
            subagents: BTreeMap::new(),
            pending_permissions: Vec::new(),
            turn: 0,
            provenance,
            started_at: at,
            updated_at: at,
            state_since: at,
            attention_since: None,
            event_order: 0,
            conflicting_notice_at: None,
        }
    }

    pub(super) fn set_state(&mut self, state: AgentState, reason: Option<WaitingReason>, at: u64) {
        if self.state != state {
            self.state_since = at;
        }
        self.state = state;
        self.waiting_reason = reason;
        self.attention_since = state
            .needs_attention()
            .then(|| self.attention_since.unwrap_or(at));
        self.updated_at = at;
    }

    fn quiet(&mut self) {
        self.clear_activity();
        self.subagents.clear();
        self.event_order = 0;
    }

    fn clear_activity(&mut self) {
        self.current_tool = None;
        self.running_tools.clear();
        self.pending_permissions.clear();
        self.conflicting_notice_at = None;
    }

    fn helper(&mut self, facts: &HookFacts, at: u64) -> bool {
        if let Some((id, name)) = &facts.subagent_name {
            let Some(entry) = self.subagents.get_mut(id) else {
                return false;
            };
            if entry.name.as_ref() == Some(name) {
                return false;
            }
            entry.name = Some(name.clone());
            return true;
        }
        let Some(info) = &facts.subagent else {
            return false;
        };
        let stopping = facts.kind == HookKind::SubagentStop;
        if let Some(entry) = self.subagents.get_mut(&info.id) {
            if !stopping || entry.state == SubagentState::Done {
                return false;
            }
            entry.state = SubagentState::Done;
            entry.ended_at = Some(at);
            return true;
        }
        if !self.state.is_active() {
            return false;
        }
        let mut summary = SubagentSummary::running(info, None, at, self.event_order);
        if stopping {
            summary.state = SubagentState::Done;
            summary.ended_at = Some(at);
        }
        self.event_order += 1;
        self.subagents.insert(info.id.clone(), summary);
        trim_oldest(&mut self.subagents, MAX_SUBAGENTS, |entry| {
            (entry.started_at, entry.order)
        });
        true
    }

    fn reconcile_helpers(&mut self, running: &[SubagentInfo], at: u64) {
        let previous = std::mem::take(&mut self.subagents);
        for info in running.iter().take(MAX_SUBAGENTS) {
            let summary =
                SubagentSummary::running(info, previous.get(&info.id), at, self.event_order);
            self.event_order += 1;
            self.subagents.insert(info.id.clone(), summary);
        }
    }

    fn start_tool(&mut self, tool: &ToolInfo, at: u64) {
        let key = tool_key(tool);
        let entry = CurrentTool {
            id: tool.id.clone(),
            name: tool.name.clone(),
            input_preview: tool.input_preview.clone(),
            started_at: at,
            order: self
                .running_tools
                .get(&key)
                .map_or(self.event_order, |entry| entry.order),
        };
        self.event_order += 1;
        self.current_tool = Some(entry.clone());
        self.running_tools.insert(key, entry);
        trim_oldest(&mut self.running_tools, MAX_RUNNING_TOOLS, |entry| {
            (entry.started_at, entry.order)
        });
        // A background tool start can race a synchronous permission request.
        if self.state != AgentState::NeedsApproval {
            self.set_state(AgentState::Working, None, at);
        }
    }

    fn end_tool(&mut self, tool: Option<&ToolInfo>, at: u64) {
        if let Some(tool) = tool {
            let key = tool_key(tool);
            if self.running_tools.remove(&key).is_none() {
                // Distinct known IDs are distinct calls, even with equal input.
                let fallback = self
                    .running_tools
                    .iter()
                    .filter(|(_, entry)| {
                        (entry.id.is_none() || tool.id.is_none())
                            && entry.name == tool.name
                            && entry.input_preview == tool.input_preview
                    })
                    .min_by_key(|(_, entry)| entry.order)
                    .map(|(key, _)| key.clone());
                if let Some(key) = fallback {
                    self.running_tools.remove(&key);
                }
            }
            let answered = self.pending_permissions.iter().position(|pending| {
                pending.request_id.is_none()
                    && pending.tool == tool.name
                    && pending.input_preview == tool.input_preview
            });
            if let Some(index) = answered {
                self.pending_permissions.remove(index);
                if self.pending_permissions.is_empty() && self.conflicting_notice_at.is_none() {
                    self.set_state(AgentState::Working, None, at);
                }
            }
        }
        self.current_tool = self
            .running_tools
            .values()
            .max_by_key(|entry| (entry.started_at, entry.order))
            .cloned();
    }

    fn conflicts_with(&self, event: &AgentEvent) -> bool {
        self.provenance == Provenance::Hook
            && (self.agent != event.agent.as_str()
                || matches!((&self.session_id, &event.facts.session_id),
                    (Some(old), Some(new)) if old != new && !new.is_empty()))
    }

    fn has_broker_request(&self) -> bool {
        self.pending_permissions
            .iter()
            .any(|p| p.request_id.is_some())
    }

    fn conflicting_notification(&self, event: &AgentEvent) -> bool {
        self.state == AgentState::NeedsApproval
            && event.facts.kind == HookKind::Notification
            && self.conflicts_with(event)
    }

    pub(super) fn alerts_for_conflict(&self, event: &AgentEvent) -> bool {
        self.conflicting_notification(event)
            && (self.conflicting_notice_at.is_none() || self.has_broker_request())
    }

    fn protects_approval(&self, event: &AgentEvent) -> bool {
        let facts = &event.facts;
        if self.state != AgentState::NeedsApproval
            || !matches!(
                facts.kind,
                HookKind::SessionStart
                    | HookKind::Prompt
                    | HookKind::Stop
                    | HookKind::StopFailure
                    | HookKind::SessionEnd
                    | HookKind::Interrupt
            )
        {
            return false;
        }
        if event.at <= self.state_since || self.pending_permissions.iter().any(|p| event.at <= p.at)
        {
            return true;
        }
        let Some(notice) = self.conflicting_notice_at else {
            return false;
        };
        // A new identified run can replace the old one. A matching prompt
        // can resume it only after the broker has answered.
        let replacement = matches!(facts.kind, HookKind::SessionStart | HookKind::Prompt)
            && facts.reason.as_deref() != Some("compact")
            && facts.session_id.is_some()
            && self.conflicts_with(event);
        let same_run = self.agent == event.agent.as_str()
            && self.session_id.as_ref().is_some_and(|id| !id.is_empty())
            && self.session_id == facts.session_id
            && event.at > self.updated_at;
        let resumed = facts.kind == HookKind::Prompt && !self.has_broker_request();
        let finished = facts.kind == HookKind::Stop && facts.reason.as_deref() != Some("aborted");
        event.at <= notice || !(replacement || same_run && (resumed || finished))
    }

    pub(super) fn unattributed_approvals(&self) -> Option<Self> {
        self.conflicting_notice_at?;
        let mut view = Self::new(
            self.pty_id,
            self.pane_id,
            "agent",
            self.provenance,
            self.state,
            self.started_at,
        );
        view.state_since = self.state_since;
        view.updated_at = self.updated_at;
        view.attention_since = self.attention_since;
        view.waiting_reason = self.waiting_reason;
        view.pending_permissions
            .clone_from(&self.pending_permissions);
        Some(view)
    }

    fn add_permission(&mut self, info: &PermissionInfo, at: u64) {
        self.pending_permissions.retain(|pending| {
            if info.request_id.is_some() {
                pending.request_id != info.request_id
            } else {
                pending.request_id.is_some()
                    || pending.tool != info.tool
                    || pending.input_preview != info.input_preview
            }
        });
        if self.pending_permissions.len() == MAX_PENDING_PERMISSIONS {
            self.pending_permissions.remove(0);
        }
        self.pending_permissions.push(PendingPermission {
            request_id: info.request_id.clone(),
            tool: info.tool.clone(),
            input_preview: info.input_preview.clone(),
            suggestions: info
                .suggestions
                .iter()
                .map(|suggestion| PermissionSuggestion {
                    label: suggestion.label.clone(),
                })
                .collect(),
            at,
        });
    }

    fn resolve_permission(&mut self, info: &PermissionInfo, at: u64) {
        let Some(id) = info.request_id.as_deref() else {
            return;
        };
        let Some(index) = self
            .pending_permissions
            .iter()
            .position(|pending| pending.request_id.as_deref() == Some(id))
        else {
            return;
        };
        self.pending_permissions.remove(index);
        let answered = matches!(
            info.outcome.as_deref(),
            Some("allow" | "deny" | "agent-gone")
        );
        if answered && self.pending_permissions.is_empty() && self.conflicting_notice_at.is_none() {
            self.set_state(AgentState::Working, None, at);
        }
    }
}

fn tool_key(tool: &ToolInfo) -> String {
    tool.id
        .clone()
        .unwrap_or_else(|| format!("{}\0{}", tool.name, tool.input_preview))
}

/// Evict one entry after inserting into a bounded map. Older insertions win equal timestamps.
fn trim_oldest<T>(
    entries: &mut BTreeMap<String, T>,
    limit: usize,
    rank: impl Fn(&T) -> (u64, u64),
) {
    if entries.len() > limit {
        let key = entries
            .iter()
            .min_by_key(|(_, entry)| {
                let (started_at, order) = rank(entry);
                (started_at, std::cmp::Reverse(order))
            })
            .map(|(key, _)| key.clone());
        if let Some(key) = key {
            entries.remove(&key);
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct NotificationEffect {
    pub state: AgentState,
    pub reason: WaitingReason,
}

pub fn notification_effect(kind: Option<&str>) -> Option<NotificationEffect> {
    use WaitingReason as Reason;
    let (state, reason) = match kind {
        Some("permission_prompt" | "ToolPermission") => {
            (AgentState::NeedsApproval, Reason::Permission)
        }
        Some("idle_prompt") => (AgentState::Idle, Reason::Idle),
        Some("elicitation_dialog" | "elicitation_url_dialog") => {
            (AgentState::NeedsInput, Reason::Elicitation)
        }
        Some("agent_needs_input") => (AgentState::NeedsInput, Reason::Input),
        Some(
            "auth_success"
            | "elicitation_complete"
            | "elicitation_response"
            | "agent_completed"
            | "quota_auto_resume_fired"
            | "quota_auto_resume_stale"
            | "quota_auto_resume_disabled"
            | "plugin_notification",
        ) => return None,
        _ => (AgentState::NeedsInput, Reason::Attention),
    };
    Some(NotificationEffect { state, reason })
}

pub(super) fn accepted_notification(
    kind: Option<&str>,
    state: AgentState,
) -> Option<NotificationEffect> {
    notification_effect(kind).filter(|effect| {
        state != AgentState::NeedsApproval
            && (effect.state == AgentState::NeedsApproval
                || !matches!(state, AgentState::Done | AgentState::Error))
    })
}

/// Applies an event to its PTY's agent and reports whether it changed.
pub fn reduce_agent(current: &mut Option<Agent>, event: ModelEvent<'_>) -> bool {
    match event {
        ModelEvent::Hook(event) => apply_hook(current, event),
        ModelEvent::Signal {
            id,
            kind,
            agent,
            at,
        } => apply_signal(current, id, kind, agent, at),
        ModelEvent::Remove => current.take().is_some(),
    }
}

fn apply_signal(
    current: &mut Option<Agent>,
    id: u32,
    kind: SignalKind,
    name: Option<&str>,
    at: u64,
) -> bool {
    use AgentState as State;
    if kind == SignalKind::Started {
        if let Some(agent) = current
            .as_mut()
            .filter(|agent| agent.state != State::Exited)
        {
            if let Some(name) =
                name.filter(|name| !name.is_empty() && *name != "agent" && agent.agent == "agent")
            {
                agent.agent = name.into();
                return true;
            }
            return false;
        }
        let pane_id = current.as_ref().and_then(|agent| agent.pane_id);
        *current = Some(Agent::new(
            id,
            pane_id,
            name.unwrap_or("agent"),
            Provenance::Process,
            State::Starting,
            at,
        ));
        return true;
    }

    let Some(agent) = current
        .as_mut()
        .filter(|agent| agent.state != State::Exited)
    else {
        return false;
    };
    if kind == SignalKind::Exited {
        agent.quiet();
        agent.set_state(State::Exited, None, at);
        return true;
    }
    if agent.provenance == Provenance::Hook {
        return false;
    }
    agent.provenance = Provenance::Osc;
    match kind {
        SignalKind::Idle => {
            agent.quiet();
            agent.set_state(State::Idle, None, at);
        }
        SignalKind::Approval => {
            agent.set_state(State::NeedsApproval, Some(WaitingReason::Permission), at)
        }
        SignalKind::Working => agent.set_state(State::Working, None, at),
        SignalKind::Attention => {
            agent.set_state(State::NeedsInput, Some(WaitingReason::Attention), at)
        }
        SignalKind::Finished | SignalKind::CodexDone => {
            agent.quiet();
            agent.set_state(State::Done, None, at);
        }
        SignalKind::Error => {
            agent.quiet();
            agent.set_state(State::Error, Some(WaitingReason::Error), at);
        }
        SignalKind::Started | SignalKind::Exited => unreachable!(),
    }
    true
}

fn update_text(current: &mut Option<String>, incoming: &Option<String>) {
    if incoming.is_some() && current != incoming {
        current.clone_from(incoming);
    }
}

impl SubagentSummary {
    fn running(info: &SubagentInfo, previous: Option<&Self>, at: u64, order: u64) -> Self {
        Self {
            id: info.id.clone(),
            agent_type: if info.agent_type == "agent" {
                previous.map_or_else(|| info.agent_type.clone(), |p| p.agent_type.clone())
            } else {
                info.agent_type.clone()
            },
            state: SubagentState::Running,
            started_at: previous.map_or(at, |p| p.started_at),
            ended_at: None,
            name: info
                .name
                .clone()
                .or_else(|| previous.and_then(|p| p.name.clone())),
            order: previous.map_or(order, |p| p.order),
        }
    }
}

fn apply_hook(current: &mut Option<Agent>, event: &AgentEvent) -> bool {
    use AgentState as State;
    let facts = &event.facts;
    let at = event.at;
    let name = event.agent.as_str();
    if facts.helper_event() {
        return current.as_mut().is_some_and(|agent| {
            agent.state != State::Exited
                && agent.agent == name
                && agent.session_id == facts.session_id
                && agent.helper(facts, at)
        });
    }
    let agent = match current {
        Some(agent) if agent.state != State::Exited => agent,
        entry => {
            let starts_run = matches!(
                facts.kind,
                HookKind::SessionStart
                    | HookKind::Prompt
                    | HookKind::PermissionRequest
                    | HookKind::Stop
                    | HookKind::StopFailure
            );
            if !(starts_run || entry.is_none() && facts.kind == HookKind::Notification) {
                return false;
            }
            entry.insert(Agent::new(
                event.pty_id,
                Some(event.pane_id),
                name,
                Provenance::Hook,
                State::Idle,
                at,
            ))
        }
    };
    if agent.conflicting_notification(event) {
        let approval = notification_effect(facts.notification_type.as_deref())
            .is_some_and(|effect| effect.state == State::NeedsApproval);
        if !approval
            || at < agent.state_since
            || agent.conflicting_notice_at.is_some_and(|last| at <= last)
        {
            return false;
        }
        // Keep the request owner and attention start. The notice cannot relabel them.
        agent.conflicting_notice_at = Some(at);
        agent.set_state(State::NeedsApproval, Some(WaitingReason::Permission), at);
        return true;
    }
    if agent.protects_approval(event) {
        return false;
    }
    if facts.kind == HookKind::Stop
        && agent.conflicting_notice_at.is_some()
        && !agent.pending_permissions.is_empty()
    {
        // The supervisor can review this turn, but only the request owner can resolve it.
        agent.updated_at = at;
        return true;
    }
    agent.pane_id = Some(event.pane_id);
    if agent.agent != name {
        agent.agent = name.into();
    }
    agent.provenance = Provenance::Hook;
    if let (Some(previous), Some(next)) = (&agent.session_id, &facts.session_id) {
        if previous != next && !next.is_empty() {
            agent.subagents.clear();
            agent.last_message = None;
            agent.transcript_path = None;
            agent.cwd = None;
        }
    }
    update_text(&mut agent.session_id, &facts.session_id);
    update_text(&mut agent.transcript_path, &facts.transcript_path);
    update_text(&mut agent.cwd, &facts.cwd);
    agent.updated_at = at;

    match facts.kind {
        HookKind::SessionStart => {
            if facts.reason.as_deref() != Some("compact") {
                agent.quiet();
                agent.turn = 0;
                agent.last_prompt = None;
                agent.set_state(State::Idle, None, at);
            }
        }
        HookKind::Prompt => {
            agent.clear_activity();
            agent
                .subagents
                .retain(|_, entry| entry.state == SubagentState::Running);
            agent.turn += 1;
            update_text(&mut agent.last_prompt, &facts.message);
            agent.set_state(State::Working, None, at);
        }
        HookKind::ToolStart => {
            if let Some(tool) = facts.tool.as_ref().filter(|_| {
                agent.state.is_active()
                    || agent.state == State::Starting
                    || agent.state == State::Idle
                        && (agent.turn == 0 || agent.waiting_reason == Some(WaitingReason::Idle))
            }) {
                agent.start_tool(tool, at);
            }
        }
        HookKind::ToolEnd => agent.end_tool(facts.tool.as_ref(), at),
        HookKind::PermissionRequest => {
            update_text(&mut agent.last_message, &facts.message);
            if let Some(info) = &facts.permission {
                agent.add_permission(info, at);
            }
            agent.set_state(State::NeedsApproval, Some(WaitingReason::Permission), at);
        }
        HookKind::PermissionResolved => {
            if let Some(info) = &facts.permission {
                agent.resolve_permission(info, at);
            }
        }
        HookKind::Notification => {
            update_text(&mut agent.last_message, &facts.message);
            if let Some(effect) =
                accepted_notification(facts.notification_type.as_deref(), agent.state)
            {
                agent.set_state(effect.state, Some(effect.reason), at);
            }
        }
        HookKind::Stop | HookKind::StopFailure => {
            agent.clear_activity();
            agent.reconcile_helpers(&facts.running_subagents, at);
            update_text(&mut agent.last_message, &facts.message);
            let (state, reason) = if facts.kind == HookKind::StopFailure {
                (State::Error, Some(WaitingReason::Error))
            } else if facts.reason.as_deref() == Some("aborted") {
                (State::Idle, None)
            } else {
                (State::Done, None)
            };
            agent.set_state(state, reason, at);
        }
        HookKind::Interrupt | HookKind::SessionEnd => {
            agent.quiet();
            agent.set_state(State::Idle, None, at);
        }
        HookKind::SubagentStart | HookKind::SubagentStop => unreachable!("handled above"),
    }
    true
}

/// Agents that need the user, ordered from the one waiting longest.
pub fn attention_order<'a>(
    agents: impl IntoIterator<Item = &'a Agent>,
    include_done: bool,
) -> Vec<&'a Agent> {
    let mut queue: Vec<_> = agents
        .into_iter()
        .filter(|agent| {
            agent.state.needs_attention() && (include_done || agent.state != AgentState::Done)
        })
        .collect();
    queue.sort_unstable_by_key(|agent| {
        (
            agent.attention_since.unwrap_or(agent.updated_at),
            agent.state.urgency(),
            agent.pty_id,
        )
    });
    queue
}

pub fn next_attention_agent<'a>(
    agents: impl IntoIterator<Item = &'a Agent>,
    current_pty_id: Option<u32>,
    include_done: bool,
) -> Option<&'a Agent> {
    let queue = attention_order(agents, include_done);
    let Some(index) = queue
        .iter()
        .position(|agent| Some(agent.pty_id) == current_pty_id)
    else {
        return queue.first().copied();
    };
    Some(queue[(index + 1) % queue.len()])
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Type)]
pub struct SubagentCounts {
    pub running: u32,
    pub done: u32,
    pub total: u32,
}

pub fn subagent_counts(agent: &Agent) -> SubagentCounts {
    let running = agent
        .subagents
        .values()
        .filter(|entry| entry.state == SubagentState::Running)
        .count() as u32;
    let total = agent.subagents.len() as u32;
    SubagentCounts {
        running,
        done: total - running,
        total,
    }
}

#[cfg(test)]
#[path = "tests/reducer.rs"]
mod tests;
