pub mod managed;
pub mod policy;
pub mod reducer;

use std::collections::BTreeMap;
use std::sync::atomic::{AtomicU64, Ordering};

use managed::{ManagedAgent, ManagedPhase, ManagedRegistration, ManagedReview};
use policy::{
    LocalAgentStatus, LocalRunState, LocalRunStatus, NotificationIntent, NotificationKind,
    NotificationState,
};
use reducer::{
    accepted_notification, attention_order, reduce_agent, Agent, AgentState, ModelEvent, SignalKind,
};
use serde::Serialize;
use specta::Type;
use terax_control_protocol::hook::{AgentName, HookKind};

use crate::Entities;

const STARTING_TTL_MS: u64 = 1_000;

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Serialize, Type)]
#[serde(rename_all = "lowercase")]
pub enum Activity {
    Idle,
    Working,
    Attention,
}

#[derive(Default)]
struct Terminal {
    leaf_id: Option<u32>,
    tab_id: Option<u32>,
    generation: u64,
    agent: Option<Agent>,
    title: Option<String>,
    provider_title: Option<(String, String)>,
    starting_until: Option<u64>,
    // OSC 7501 shows a completed Codex turn but cannot request Claude review.
    finished_for_review: bool,
}

impl Terminal {
    fn live(&self) -> Option<&Agent> {
        self.agent
            .as_ref()
            .filter(|a| a.state != AgentState::Exited)
    }

    fn activity(&self) -> Option<Activity> {
        Some(match self.live()?.state {
            AgentState::Working => Activity::Working,
            AgentState::NeedsInput | AgentState::NeedsApproval | AgentState::Error => {
                Activity::Attention
            }
            _ => Activity::Idle,
        })
    }
}

#[derive(Serialize, Type)]
#[serde(rename_all = "camelCase")]
pub struct AgentEntity<'a> {
    pub pty_id: Option<u32>,
    pub leaf_id: Option<u32>,
    pub tab_id: Option<u32>,
    pub activity: Option<Activity>,
    pub title: Option<&'a str>,
    pub session: Option<&'a Agent>,
    pub managed: Option<&'a ManagedAgent>,
}

/// Native read identity only. Capture alongside the snapshot, before dispatch, because
/// a later lookup from the wire's wall-clock start alone cannot distinguish ties.
#[derive(Clone, Copy, PartialEq, Eq)]
pub struct SessionRun {
    pty: u32,
    generation: u64,
}

/// A read of one window's current pane. No messages, tool inputs or managed task text.
#[cfg_attr(test, derive(Debug, PartialEq, Eq))]
pub struct SessionFacts<'a> {
    pub provider: Option<AgentName>,
    pub session_id: Option<&'a str>,
    pub provenance: reducer::Provenance,
    pub reported_cwd: Option<&'a str>,
    pub state: AgentState,
    pub waiting_reason: Option<reducer::WaitingReason>,
    /// Badge activity can be idle while a request still needs an answer.
    pub activity: Activity,
    /// Time of the latest accepted state transition.
    pub state_updated_at: u64,
    /// Host receipt time, with no assertion about the provider's own clock or liveness.
    pub last_hook: Option<(HookKind, u64)>,
    /// State reported by the last stop in this session. Idle means aborted.
    pub last_stop: Option<(AgentState, u64)>,
    pub current_tool: Option<&'a str>,
    pub workers: Vec<(&'a str, reducer::SubagentState)>,
    pub pending_permissions: Vec<PendingRequest<'a>>,
}

#[cfg_attr(test, derive(Debug, PartialEq, Eq))]
pub struct PendingRequest<'a> {
    pub request_id: Option<&'a str>,
    pub tool: &'a str,
    pub at: u64,
}

#[derive(Default)]
pub struct Update {
    pub entities: Entities,
    pub summary_changed: bool,
    pub review_queued: bool,
    pub schedule_expiry: bool,
    pub notification: Option<NotificationIntent>,
}

#[derive(Serialize, Type)]
#[serde(rename_all = "camelCase")]
pub struct AgentsSummary {
    pub active_count: usize,
    pub waiting_count: usize,
    pub attention_queue: Vec<u32>,
    pub next_waiting: Option<u32>,
    pub local: Option<LocalAgentStatus>,
}

#[derive(Default)]
pub struct WindowAgents {
    terminals: BTreeMap<u32, Terminal>,
    managed: BTreeMap<u32, ManagedAgent>,
    local: LocalRunState,
    pub notifications: NotificationState,
}

impl WindowAgents {
    pub fn owns(&self, pty_id: u32) -> bool {
        self.terminals.contains_key(&pty_id)
    }

    fn pty_for_leaf(&self, leaf_id: u32) -> Option<u32> {
        self.terminals
            .iter()
            .rev()
            .find(|(_, terminal)| terminal.leaf_id == Some(leaf_id))
            .map(|(&id, _)| id)
    }

    pub fn open(&mut self, id: u32, leaf_id: Option<u32>, tab_id: Option<u32>) -> Update {
        let mut update = Update::default();
        let previous = leaf_id.and_then(|leaf| self.pty_for_leaf(leaf));
        self.terminals.insert(
            id,
            Terminal {
                leaf_id,
                tab_id,
                ..Default::default()
            },
        );
        if let Some(leaf) = leaf_id.filter(|leaf| self.managed.contains_key(leaf)) {
            if let Some(previous) = previous {
                self.project(previous, &mut update);
            } else {
                update.entities.remove.insert(format!("leaf:{leaf}"));
            }
            self.project(id, &mut update);
        }
        update
    }

    pub fn close(&mut self, id: u32) -> Update {
        let mut update = Update::default();
        let Some(terminal) = self.terminals.get(&id) else {
            return update;
        };
        let leaf = terminal
            .leaf_id
            .filter(|&leaf| self.pty_for_leaf(leaf) == Some(id));
        update.summary_changed = terminal.live().is_some();
        if update.summary_changed || leaf.is_some_and(|leaf| self.managed.contains_key(&leaf)) {
            update.entities.remove.insert(id.to_string());
        }
        self.terminals.remove(&id);
        if let Some(leaf) = leaf.filter(|leaf| self.managed.contains_key(leaf)) {
            if let Some(previous) = self.pty_for_leaf(leaf) {
                self.project(previous, &mut update);
            } else {
                self.managed.remove(&leaf);
            }
        }
        update
    }

    fn entity(&self, id: u32) -> Option<AgentEntity<'_>> {
        let terminal = self.terminals.get(&id)?;
        let session = terminal.live();
        let managed = terminal
            .leaf_id
            .filter(|&leaf| self.managed.contains_key(&leaf) && self.pty_for_leaf(leaf) == Some(id))
            .and_then(|leaf| self.managed.get(&leaf));
        if session.is_none() && managed.is_none() {
            return None;
        }
        Some(AgentEntity {
            pty_id: Some(id),
            leaf_id: terminal.leaf_id,
            tab_id: terminal.tab_id.or_else(|| managed.map(|m| m.tab_id)),
            activity: terminal.activity(),
            title: terminal
                .provider_title
                .as_ref()
                .map(|(_, title)| title.as_str())
                .or(terminal.title.as_deref()),
            session,
            managed,
        })
    }

    fn project(&self, id: u32, update: &mut Update) {
        if let Some(view) = self.entity(id) {
            let unattributed = view.session.and_then(Agent::unattributed_approvals);
            let view = AgentEntity {
                title: view.title.filter(|_| unattributed.is_none()),
                session: unattributed.as_ref().or(view.session),
                ..view
            };
            update
                .entities
                .upsert
                .insert(id.to_string(), serde_json::json!(view));
        } else {
            update.entities.remove.insert(id.to_string());
        }
    }

    pub fn session_run(&self, pty: u32, started_at: u64) -> Option<SessionRun> {
        let terminal = self.terminals.get(&pty)?;
        (terminal.live()?.started_at == started_at).then_some(SessionRun {
            pty,
            generation: terminal.generation,
        })
    }

    /// Resolve against the owning window again at consumption time. Missing values match
    /// only missing values. The managed supervisor's ID never identifies a provider session.
    pub fn selected_session(
        &self,
        run: SessionRun,
        leaf: u32,
        tab: u32,
        expected_provider: Option<AgentName>,
        expected_session: Option<&str>,
    ) -> Option<SessionFacts<'_>> {
        let pty = run.pty;
        if self.terminals.get(&pty)?.generation != run.generation || !self.owns_pane(pty, leaf, tab)
        {
            return None;
        }
        let view = self.entity(pty)?;
        let agent = view.session?;
        let provider = AgentName::parse(&agent.agent);
        if provider != expected_provider
            || agent.session_id.as_deref() != expected_session
            || agent.fact_scope == reducer::FactScope::Mixed
            || (agent.provenance == reducer::Provenance::Hook && agent.last_hook.is_none())
        {
            return None;
        }
        Some(SessionFacts {
            provider,
            session_id: agent.session_id.as_deref(),
            provenance: agent.provenance,
            reported_cwd: agent
                .cwd
                .as_deref()
                .filter(|_| agent.fact_scope == reducer::FactScope::Current),
            state: agent.state,
            waiting_reason: agent.waiting_reason,
            activity: view.activity?,
            state_updated_at: agent.updated_at,
            last_hook: agent.last_hook,
            last_stop: agent.last_stop,
            current_tool: agent.current_tool.as_ref().map(|tool| tool.name.as_str()),
            workers: agent
                .subagents
                .values()
                .map(|worker| (worker.id.as_str(), worker.state))
                .collect(),
            pending_permissions: agent
                .pending_permissions
                .iter()
                .map(|request| PendingRequest {
                    request_id: request.request_id.as_deref(),
                    tool: &request.tool,
                    at: request.at,
                })
                .collect(),
        })
    }

    // A hidden finder cannot keep its projection current. Hand the title
    // back to OSC without losing the last known name during the switch.
    pub fn release_session_titles(&mut self) {
        for terminal in self.terminals.values_mut() {
            if let Some((_, title)) = terminal.provider_title.take() {
                terminal.title = Some(title);
            }
        }
    }

    pub fn session_panes(&self) -> impl Iterator<Item = (&Agent, Option<u32>, Option<&str>)> {
        self.terminals
            .values()
            .filter_map(|t| Some((t.live()?, t.tab_id, t.title.as_deref())))
    }

    pub fn session_titles(
        &mut self,
        mut resolve: impl FnMut(&Agent) -> Option<(String, String)>,
    ) -> Update {
        let mut update = Update::default();
        let mut changed = Vec::new();
        for (&id, terminal) in &mut self.terminals {
            let next = terminal.live().and_then(&mut resolve);
            if terminal.provider_title != next {
                terminal.provider_title = next;
                changed.push(id);
            }
        }
        for id in changed {
            self.project(id, &mut update);
        }
        update
    }

    pub fn set_title(&mut self, id: u32, title: String) -> Update {
        let mut update = Update::default();
        let Some(terminal) = self.terminals.get_mut(&id) else {
            return update;
        };
        let Some(agent) = terminal.live() else {
            return update;
        };
        if title.is_empty() {
            terminal.title = None;
            terminal.provider_title = None;
            self.project(id, &mut update);
            return update;
        }
        let folder = agent
            .cwd
            .as_deref()
            .and_then(|cwd| cwd.rsplit(['/', '\\']).find(|part| !part.is_empty()));
        if terminal.title.as_ref() == Some(&title)
            || title.eq_ignore_ascii_case(&agent.agent)
            || folder.is_some_and(|name| title.eq_ignore_ascii_case(name))
        {
            return update;
        }
        terminal.title = Some(title);
        self.project(id, &mut update);
        update
    }

    pub fn apply(&mut self, id: u32, event: ModelEvent<'_>, now: u64) -> Update {
        let mut update = Update::default();
        let Some(terminal) = self.terminals.get_mut(&id) else {
            return update;
        };
        // Detector working repeats have no new evidence or change in presentation.
        if matches!(
            &event,
            ModelEvent::Signal {
                kind: SignalKind::Working,
                ..
            }
        ) && terminal.live().is_some_and(|a| {
            a.state == AgentState::Working && a.provenance == reducer::Provenance::Osc
        }) {
            return update;
        }
        let notification = match &event {
            ModelEvent::Signal {
                kind, id: input, ..
            } if *input == id => match kind {
                SignalKind::Attention | SignalKind::Approval => Some(NotificationKind::Attention),
                SignalKind::Finished => Some(NotificationKind::Finished),
                SignalKind::Error => Some(NotificationKind::Error),
                _ => None,
            },
            ModelEvent::Hook(e) if e.pty_id == id && Some(e.pane_id) == terminal.leaf_id => {
                match e.facts.kind {
                    HookKind::PermissionRequest => Some(NotificationKind::Attention),
                    HookKind::Notification
                        if accepted_notification(
                            e.facts.notification_type.as_deref(),
                            terminal
                                .live()
                                .map_or(AgentState::Idle, |agent| agent.state),
                        )
                        .is_some()
                            || terminal.live().is_some_and(|agent| {
                                agent.alerts_for_conflict(e)
                            }) =>
                    {
                        Some(NotificationKind::Attention)
                    }
                    HookKind::Stop if e.facts.reason.as_deref() != Some("aborted") => {
                        Some(NotificationKind::Finished)
                    }
                    HookKind::StopFailure => Some(NotificationKind::Error),
                    _ => None,
                }
            }
            _ => return update,
        };
        let admitted_hook = matches!(event, ModelEvent::Hook(_));
        let new_run = match (&event, terminal.live()) {
            (_, None) => true,
            (ModelEvent::Hook(e), Some(agent)) => agent.starts_new_session(e),
            _ => false,
        };
        let codex_done = matches!(
            event,
            ModelEvent::Signal {
                kind: SignalKind::CodexDone,
                ..
            }
        );
        let before = terminal.live().map(|a| (a.state, a.attention_since));
        if !reduce_agent(&mut terminal.agent, event) {
            return update;
        }
        if new_run {
            // A token must also expire when its owning window is recreated.
            static NEXT_RUN: AtomicU64 = AtomicU64::new(1);
            terminal.generation = NEXT_RUN.fetch_add(1, Ordering::Relaxed);
        }
        if let Some(agent) = &mut terminal.agent {
            agent.pane_id = terminal.leaf_id;
        }
        if terminal.live().is_none() {
            terminal.title = None;
            terminal.provider_title = None;
        } else if let (Some((key, _)), Some(agent)) = (&terminal.provider_title, terminal.live()) {
            if !key.split_once(':').is_some_and(|(provider, id)| {
                provider.eq_ignore_ascii_case(&agent.agent)
                    && agent
                        .session_id
                        .as_deref()
                        .is_none_or(|session| session == id)
            }) {
                terminal.provider_title = None;
            }
        }
        let after = terminal.live().map(|a| (a.state, a.attention_since));
        update.summary_changed = before != after;
        let state = after.map(|(state, _)| state);
        let notification = notification.filter(|kind| {
            matches!(
                (kind, state),
                (
                    NotificationKind::Attention,
                    Some(AgentState::NeedsApproval | AgentState::NeedsInput)
                ) | (NotificationKind::Finished, Some(AgentState::Done))
                    | (NotificationKind::Error, Some(AgentState::Error))
            )
        });
        if state == Some(AgentState::Starting) {
            if terminal.starting_until.is_none() {
                terminal.starting_until = Some(now.saturating_add(STARTING_TTL_MS));
                update.schedule_expiry = true;
            }
        } else {
            terminal.starting_until = None;
        }
        let leaf_id = terminal.leaf_id;
        if state != Some(AgentState::Done) || notification.is_some() || codex_done {
            terminal.finished_for_review = notification == Some(NotificationKind::Finished);
        }
        if let (Some(kind), Some(leaf), Some(agent)) = (notification, leaf_id, terminal.live()) {
            update.notification = Some(NotificationIntent::terminal(
                if agent.has_conflicting_request() {
                    "agent"
                } else {
                    &agent.agent
                },
                kind,
                terminal.tab_id,
                leaf,
                None,
            ));
        }
        if let Some((leaf, current)) =
            leaf_id.and_then(|leaf| self.pty_for_leaf(leaf).map(|current| (leaf, current)))
        {
            if state.is_none() && current == id {
                self.managed.remove(&leaf);
            } else if notification == Some(NotificationKind::Finished)
                && (current == id || admitted_hook)
            {
                // A hook can pass the native pane lookup immediately before a handoff.
                if let Some(managed) = self.managed.get_mut(&leaf) {
                    let was_pending = managed.pending_review;
                    managed.on_finished(None);
                    update.review_queued = !was_pending && managed.pending_review;
                    if update.review_queued && current != id {
                        self.project(current, &mut update);
                    }
                }
            }
        }
        self.project(id, &mut update);
        update
    }

    pub fn next_expiry(&self) -> Option<u64> {
        self.terminals
            .values()
            .filter_map(|t| t.starting_until)
            .min()
    }

    pub fn expire(&mut self, now: u64) -> Update {
        let mut update = Update::default();
        let expired: Vec<_> = self
            .terminals
            .iter_mut()
            .filter_map(|(&id, terminal)| {
                if terminal.starting_until.is_some_and(|until| until <= now) {
                    terminal.starting_until = None;
                    if let Some(agent) = &mut terminal.agent {
                        if agent.state == AgentState::Starting {
                            agent.set_state(
                                AgentState::Idle,
                                None,
                                agent.started_at.saturating_add(STARTING_TTL_MS),
                            );
                        }
                    }
                    Some(id)
                } else {
                    None
                }
            })
            .collect();
        for id in expired {
            self.project(id, &mut update);
        }
        update
    }

    pub fn tab_activity(&self, ids: &[u32]) -> Option<(Activity, Option<&str>)> {
        let mut best = None;
        for terminal in ids.iter().filter_map(|id| self.terminals.get(id)) {
            let Some(activity) = terminal.activity() else {
                continue;
            };
            let name = match activity {
                Activity::Working | Activity::Idle => terminal
                    .live()
                    .filter(|agent| !agent.has_conflicting_request())
                    .map(|a| a.agent.as_str())
                    .filter(|name| !name.is_empty() && *name != "agent"),
                _ => None,
            };
            if activity == Activity::Idle && name.is_none() {
                continue;
            }
            if best.is_none_or(|(old, old_name): (Activity, Option<&str>)| {
                activity > old || activity == old && old_name.is_none() && name.is_some()
            }) {
                best = Some((activity, name));
            }
        }
        best
    }

    pub fn summary(&self) -> AgentsSummary {
        let live = || self.terminals.values().filter_map(Terminal::live);
        let ranked = attention_order(live(), true);
        let next_waiting = ranked
            .iter()
            .max_by_key(|a| (a.attention_since, std::cmp::Reverse(a.pty_id)))
            .map(|a| a.pty_id);
        let local = self.local.live_status();
        let waiting_count = ranked.len() + usize::from(local == Some(LocalAgentStatus::Waiting));
        AgentsSummary {
            active_count: live().filter(|a| a.state.is_active()).count()
                + usize::from(local.is_some()),
            waiting_count,
            attention_queue: ranked.into_iter().map(|a| a.pty_id).collect(),
            next_waiting,
            local,
        }
    }

    pub fn local_status(&mut self, status: LocalRunStatus, error: Option<String>) -> Update {
        let before = self.local.live_status();
        let notification = self.local.update(status, error);
        Update {
            notification,
            summary_changed: before != self.local.live_status(),
            ..Default::default()
        }
    }

    fn project_leaf(&self, leaf: u32) -> Update {
        let mut update = Update::default();
        if let Some(id) = self.pty_for_leaf(leaf) {
            self.project(id, &mut update);
        } else if let Some(managed) = self.managed.get(&leaf) {
            let entity = AgentEntity {
                pty_id: None,
                leaf_id: Some(leaf),
                tab_id: Some(managed.tab_id),
                session: None,
                managed: Some(managed),
                activity: None,
                title: None,
            };
            update
                .entities
                .upsert
                .insert(format!("leaf:{leaf}"), serde_json::json!(entity));
        } else {
            update.entities.remove.insert(format!("leaf:{leaf}"));
        }
        update
    }

    pub fn register_managed(&mut self, registration: ManagedRegistration) -> Update {
        let leaf = registration.leaf_id;
        self.managed.insert(leaf, ManagedAgent::new(registration));
        self.project_leaf(leaf)
    }

    pub fn register_running_managed(
        &mut self,
        pty: u32,
        registration: ManagedRegistration,
    ) -> Option<Update> {
        let leaf = registration.leaf_id;
        let terminal = self.terminals.get(&pty)?;
        if self.pty_for_leaf(leaf) != Some(pty) || terminal.tab_id != Some(registration.tab_id) {
            return None;
        }
        let finished = terminal.finished_for_review;
        let mut agent = ManagedAgent::new(registration);
        agent.phase = ManagedPhase::Working;
        if finished {
            agent.on_finished(None);
        }
        self.managed.insert(leaf, agent);
        let mut update = self.project_leaf(leaf);
        update.review_queued = finished;
        Some(update)
    }

    pub fn owns_pane(&self, pty: u32, leaf: u32, tab: u32) -> bool {
        self.pty_for_leaf(leaf) == Some(pty)
            && self
                .terminals
                .get(&pty)
                .is_some_and(|terminal| terminal.tab_id == Some(tab))
    }

    pub fn accepts_claude_prompt(&self, pty: u32, leaf: u32, tab: u32) -> bool {
        self.owns_pane(pty, leaf, tab)
            && self.terminals[&pty].live().is_some_and(|agent| {
                agent.agent == "claude"
                    && !matches!(
                        agent.state,
                        AgentState::NeedsApproval | AgentState::NeedsInput | AgentState::Error
                    )
            })
    }

    pub fn managed_status(&self, pty: u32, leaf: u32, session: &str) -> Option<ManagedAgent> {
        let mut agent = self.managed.get(&leaf)?.clone();
        if agent.session_id != session || self.pty_for_leaf(leaf) != Some(pty) {
            return None;
        }
        let terminal = self.terminals.get(&pty)?;
        if terminal.tab_id != Some(agent.tab_id) {
            return None;
        }
        if agent.pending_review && terminal.finished_for_review {
            agent.phase = ManagedPhase::Reviewing;
        }
        Some(agent)
    }

    pub fn set_managed_phase(&mut self, leaf: u32, phase: ManagedPhase) -> Update {
        let Some(agent) = self.managed.get_mut(&leaf) else {
            return Update::default();
        };
        if agent.phase == phase {
            return Update::default();
        }
        agent.phase = phase;
        self.project_leaf(leaf)
    }

    pub fn bump_round(&mut self, leaf: u32) -> Update {
        let Some(agent) = self.managed.get_mut(&leaf) else {
            return Update::default();
        };
        agent.bump_round();
        self.project_leaf(leaf)
    }

    pub fn remove_managed(&mut self, leaf: u32) -> Update {
        if self.managed.remove(&leaf).is_none() {
            return Update::default();
        }
        self.project_leaf(leaf)
    }

    pub fn take_reviews(&mut self, session: &str) -> (Update, Vec<ManagedReview>) {
        let mut update = Update::default();
        let mut reviews = Vec::new();
        let pending: Vec<_> = self
            .managed
            .values()
            .filter(|m| m.pending_review && m.session_id == session)
            .map(|m| m.leaf_id)
            .collect();
        for leaf in pending {
            reviews.extend(
                self.managed
                    .get_mut(&leaf)
                    .unwrap()
                    .take_pending_review(session),
            );
            let changes = self.project_leaf(leaf).entities;
            update.entities.upsert.extend(changes.upsert);
        }
        (update, reviews)
    }
}

#[cfg(test)]
#[path = "tests/registry.rs"]
mod tests;
