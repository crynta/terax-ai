//! Server side of `terax hook`: validates a hook delivered over the control
//! socket, turns it into a `terax:agent-event`, keeps the legacy
//! `terax:agent-signal` stream in step, and brokers permission decisions.

use std::collections::{HashMap, HashSet};
use std::io::Write;
use std::net::TcpStream;
use std::sync::mpsc::{self, Receiver, RecvTimeoutError, SyncSender};
use std::sync::Mutex;
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use serde_json::json;
use tauri::{Emitter, Manager};
use terax_control_protocol::hook::{
    normalize, AgentEvent, AgentName, HookDecision, HookFacts, HookKind, HookParams, HookResult,
    NormalizeError, MAX_DECISION_SECS,
};
use terax_control_protocol::{ControlRequest, ControlResponse};

use crate::modules::agent_state;
use crate::modules::pty::agent_detect::{AgentLink, AgentSignal, HookIntent};
use crate::modules::pty::PaneTarget;

pub const AGENT_EVENT: &str = "terax:agent-event";
const SIGNAL_EVENT: &str = "terax:agent-signal";

const MAX_PENDING_DECISIONS: usize = 16;
const MAX_PENDING_PER_PANE: usize = 4;
const DECISION_POLL: Duration = Duration::from_millis(200);
const BUCKET_CAPACITY: f64 = 100.0;
const BUCKET_REFILL_PER_SEC: f64 = 50.0;
const BUCKET_IDLE: Duration = Duration::from_secs(60);

/// Everything the hook handler needs from the running app.
pub trait AgentHost: Send + Sync {
    fn pane(&self, pane_id: u32, expected_pty: Option<u32>) -> Option<PaneTarget>;
    fn emit_event(&self, owner: &str, event: &AgentEvent, link: &AgentLink, run: Option<u64>);
    fn emit_signal(&self, signal: AgentSignal);
}

pub struct TauriAgentHost<'a>(pub &'a tauri::AppHandle);

impl AgentHost for TauriAgentHost<'_> {
    fn pane(&self, pane_id: u32, expected_pty: Option<u32>) -> Option<PaneTarget> {
        self.0
            .try_state::<crate::modules::pty::PtyState>()?
            .pane_target(pane_id, expected_pty)
    }

    fn emit_event(&self, owner: &str, event: &AgentEvent, link: &AgentLink, run: Option<u64>) {
        agent_state::hook(self.0, event, link, run);
        let _ = self.0.emit_to(owner, AGENT_EVENT, event);
    }

    fn emit_signal(&self, signal: AgentSignal) {
        let _ = self.0.emit(SIGNAL_EVENT, signal);
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Cancel {
    UiGone,
    PaneClosed,
    AgentGone,
    Timeout,
}

impl Cancel {
    fn outcome(self) -> &'static str {
        match self {
            Cancel::UiGone => "ui-gone",
            Cancel::PaneClosed => "pane-closed",
            Cancel::AgentGone => "agent-gone",
            Cancel::Timeout => "timeout",
        }
    }
}

#[derive(Debug, PartialEq)]
pub enum Verdict {
    Decided(HookDecision),
    Cancelled(Cancel),
}

#[derive(Debug, PartialEq, Eq)]
pub enum Busy {
    UiUnavailable,
    Global,
    Pane,
}

struct Pending {
    pty_id: u32,
    window: String,
    sender: SyncSender<HookDecision>,
}

/// Pending permission requests awaiting an answer from the Terax UI.
#[derive(Default)]
pub struct DecisionBroker {
    ready_windows: Mutex<HashSet<String>>,
    pending: Mutex<HashMap<String, Pending>>,
}

impl DecisionBroker {
    #[cfg(test)]
    pub(crate) fn pending_count(&self) -> usize {
        self.pending.lock().unwrap().len()
    }

    /// Whether `window` shows decisions; only that window receives the events.
    pub fn ui_ready(&self, window: &str) -> bool {
        self.ready_windows
            .lock()
            .unwrap_or_else(|poison| poison.into_inner())
            .contains(window)
    }

    /// A window announces (or withdraws) that it shows decisions. Withdrawing,
    /// or the window's page reloading, releases the agents waiting on it to
    /// their own prompt.
    pub fn set_window_ready(&self, window: &str, ready: bool) {
        let mut windows = self
            .ready_windows
            .lock()
            .unwrap_or_else(|poison| poison.into_inner());
        if ready {
            windows.insert(window.to_string());
            return;
        }
        windows.remove(window);
        self.pending
            .lock()
            .unwrap_or_else(|poison| poison.into_inner())
            .retain(|_, entry| entry.window != window);
    }

    pub fn reset_all(&self) {
        let mut windows = self
            .ready_windows
            .lock()
            .unwrap_or_else(|poison| poison.into_inner());
        windows.clear();
        self.pending
            .lock()
            .unwrap_or_else(|poison| poison.into_inner())
            .clear();
    }

    pub fn register(
        &self,
        pty_id: u32,
        window: &str,
    ) -> Result<(String, Receiver<HookDecision>), Busy> {
        let windows = self
            .ready_windows
            .lock()
            .unwrap_or_else(|poison| poison.into_inner());
        if !windows.contains(window) {
            return Err(Busy::UiUnavailable);
        }
        let mut pending = self
            .pending
            .lock()
            .unwrap_or_else(|poison| poison.into_inner());
        if pending.len() >= MAX_PENDING_DECISIONS {
            return Err(Busy::Global);
        }
        if pending
            .values()
            .filter(|entry| entry.pty_id == pty_id)
            .count()
            >= MAX_PENDING_PER_PANE
        {
            return Err(Busy::Pane);
        }
        let id = random_id();
        let (sender, receiver) = mpsc::sync_channel(1);
        pending.insert(
            id.clone(),
            Pending {
                pty_id,
                window: window.to_string(),
                sender,
            },
        );
        Ok((id, receiver))
    }

    /// Delivers the owning window's answer while the request is pending.
    pub fn resolve(&self, window: &str, id: &str, decision: HookDecision) -> bool {
        let mut pending = self
            .pending
            .lock()
            .unwrap_or_else(|poison| poison.into_inner());
        if pending.get(id).is_none_or(|entry| entry.window != window) {
            return false;
        }
        let entry = pending.remove(id);
        drop(pending);
        entry.is_some_and(|entry| entry.sender.send(decision).is_ok())
    }

    pub fn discard(&self, id: &str) {
        self.pending
            .lock()
            .unwrap_or_else(|poison| poison.into_inner())
            .remove(id);
    }

    #[cfg(test)]
    fn len(&self) -> usize {
        self.pending.lock().unwrap().len()
    }
}

fn random_id() -> String {
    let mut bytes = [0_u8; 16];
    if getrandom::fill(&mut bytes).is_err() {
        let nanos = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map_or(0, |elapsed| elapsed.as_nanos());
        bytes = nanos.to_le_bytes();
    }
    let mut id = String::with_capacity(34);
    id.push_str("d-");
    for byte in bytes {
        use std::fmt::Write as _;
        let _ = write!(id, "{byte:02x}");
    }
    id
}

/// Waits for the UI's answer, checking for cancellation every `tick`.
pub fn await_decision(
    receiver: &Receiver<HookDecision>,
    timeout: Duration,
    tick: Duration,
    mut check: impl FnMut() -> Option<Cancel>,
) -> Verdict {
    let deadline = Instant::now() + timeout;
    loop {
        let now = Instant::now();
        if now >= deadline {
            return Verdict::Cancelled(Cancel::Timeout);
        }
        match receiver.recv_timeout(tick.min(deadline - now)) {
            Ok(decision) => return Verdict::Decided(decision),
            Err(RecvTimeoutError::Disconnected) => return Verdict::Cancelled(Cancel::UiGone),
            Err(RecvTimeoutError::Timeout) => {
                if let Some(cancel) = check() {
                    return Verdict::Cancelled(cancel);
                }
            }
        }
    }
}

struct Bucket {
    tokens: f64,
    at: Instant,
}

/// Per-pane token bucket for high-frequency hook kinds.
#[derive(Default)]
pub struct HookLimiter {
    buckets: HashMap<u32, Bucket>,
}

impl HookLimiter {
    pub fn allow(&mut self, pane_id: u32, now: Instant) -> bool {
        if self.buckets.len() > 64 {
            self.buckets
                .retain(|_, bucket| now.saturating_duration_since(bucket.at) < BUCKET_IDLE);
        }
        let bucket = self.buckets.entry(pane_id).or_insert(Bucket {
            tokens: BUCKET_CAPACITY,
            at: now,
        });
        let elapsed = now.saturating_duration_since(bucket.at).as_secs_f64();
        bucket.tokens = (bucket.tokens + elapsed * BUCKET_REFILL_PER_SEC).min(BUCKET_CAPACITY);
        bucket.at = now;
        if bucket.tokens < 1.0 {
            return false;
        }
        bucket.tokens -= 1.0;
        true
    }
}

#[derive(Default)]
pub struct HookState {
    pub broker: DecisionBroker,
    limiter: Mutex<HookLimiter>,
}

fn droppable(kind: HookKind) -> bool {
    matches!(
        kind,
        HookKind::ToolStart
            | HookKind::ToolEnd
            | HookKind::SubagentStart
            | HookKind::SubagentStop
            | HookKind::Notification
    )
}

const INFORMATIONAL_NOTIFICATIONS: &[&str] = &[
    "auth_success",
    "elicitation_complete",
    "elicitation_response",
    "agent_completed",
    "quota_auto_resume_fired",
    "quota_auto_resume_stale",
    "quota_auto_resume_disabled",
    "plugin_notification",
];

/// What a hook means for the legacy working/attention/finished signals.
pub fn intent_for(facts: &HookFacts) -> HookIntent {
    match facts.kind {
        HookKind::SessionStart => HookIntent::Start,
        HookKind::Prompt => HookIntent::Working,
        HookKind::ToolStart
        | HookKind::ToolEnd
        | HookKind::SubagentStart
        | HookKind::SubagentStop => HookIntent::Activity,
        HookKind::PermissionRequest | HookKind::StopFailure => HookIntent::Attention,
        HookKind::Notification => {
            let informational = facts
                .notification_type
                .as_deref()
                .is_some_and(|kind| INFORMATIONAL_NOTIFICATIONS.contains(&kind));
            if informational {
                HookIntent::Quiet
            } else {
                HookIntent::Attention
            }
        }
        HookKind::Stop | HookKind::Interrupt => HookIntent::Finished,
        HookKind::SessionEnd | HookKind::PermissionResolved => HookIntent::Quiet,
    }
}

fn now_ms() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |elapsed| elapsed.as_millis() as u64)
}

fn peer_closed(stream: &TcpStream) -> bool {
    if stream.set_nonblocking(true).is_err() {
        return true;
    }
    let mut byte = [0_u8; 1];
    let closed = match stream.peek(&mut byte) {
        Ok(0) => true,
        Ok(_) => false,
        Err(error) => !matches!(
            error.kind(),
            std::io::ErrorKind::WouldBlock | std::io::ErrorKind::Interrupted
        ),
    };
    let _ = stream.set_nonblocking(false);
    closed
}

/// Tells the CLI the request is waiting for the UI, so it can tell a slow
/// decision from an endpoint that never answers.
fn write_held(stream: &TcpStream, request: &ControlRequest) -> std::io::Result<()> {
    let held = ControlResponse::success(
        request.id.clone(),
        json!(HookResult {
            accepted: true,
            held: true,
            decision: None,
        }),
    );
    let mut bytes = serde_json::to_vec(&held).map_err(std::io::Error::other)?;
    bytes.push(b'\n');
    let mut writer = stream;
    writer.write_all(&bytes)?;
    writer.flush()
}

fn reject(request: &ControlRequest, code: &str, message: &str) -> ControlResponse {
    ControlResponse::failure(request.id.clone(), code, message)
}

fn accepted(request: &ControlRequest, decision: Option<HookDecision>) -> ControlResponse {
    let result = HookResult {
        accepted: true,
        decision,
        ..HookResult::default()
    };
    ControlResponse::success(request.id.clone(), json!(result))
}

/// Handles one authenticated `hook` request. May block for a decision.
pub fn handle_bound(
    stream: &TcpStream,
    request: &ControlRequest,
    state: &HookState,
    host: &dyn AgentHost,
    expected_pty: u32,
) -> ControlResponse {
    handle_impl(stream, request, state, host, Some(expected_pty))
}

#[cfg(test)]
pub fn handle(
    stream: &TcpStream,
    request: &ControlRequest,
    state: &HookState,
    host: &dyn AgentHost,
) -> ControlResponse {
    handle_impl(stream, request, state, host, None)
}

fn handle_impl(
    stream: &TcpStream,
    request: &ControlRequest,
    state: &HookState,
    host: &dyn AgentHost,
    expected_pty: Option<u32>,
) -> ControlResponse {
    let params: HookParams = match serde_json::from_value(request.params.clone()) {
        Ok(params) => params,
        Err(error) => {
            return reject(
                request,
                "invalid_params",
                &format!("invalid hook parameters: {error}"),
            );
        }
    };
    let Some(agent) = AgentName::parse(&params.agent) else {
        return reject(request, "invalid_params", "unknown agent");
    };
    let Some(pane_id) = request.caller.pane_id else {
        return reject(request, "unknown_pane", "hook requires a Terax pane");
    };
    let Some(target) = host.pane(pane_id, expected_pty) else {
        return if expected_pty.is_some() {
            reject(
                request,
                "unauthorized",
                "pane credential generation expired",
            )
        } else {
            reject(request, "unknown_pane", "pane has no live terminal")
        };
    };
    let mut facts = match normalize(agent, &params.event, &params.payload) {
        Ok(facts) => facts,
        Err(NormalizeError::UnsupportedEvent) => {
            return ControlResponse::success(
                request.id.clone(),
                json!(HookResult {
                    accepted: false,
                    ..HookResult::default()
                }),
            );
        }
    };
    if droppable(facts.kind) {
        let allowed = state
            .limiter
            .lock()
            .unwrap_or_else(|poison| poison.into_inner())
            .allow(target.pty_id, Instant::now());
        if !allowed {
            return ControlResponse::success(
                request.id.clone(),
                json!(HookResult {
                    accepted: false,
                    ..HookResult::default()
                }),
            );
        }
    }

    let intent = intent_for(&facts);
    let (transitions, run) = target.link.apply_hook(agent.as_str(), intent);

    let wait = params
        .wait_secs
        .filter(|_| facts.decision_capable)
        .map(|secs| Duration::from_secs(u64::from(secs.min(MAX_DECISION_SECS))));
    let pending = wait.and_then(
        |wait| match state.broker.register(target.pty_id, &target.owner) {
            Ok((id, receiver)) => Some((wait, id, receiver)),
            Err(_) => None,
        },
    );
    if let Some((_, id, _)) = &pending {
        if let Some(permission) = facts.permission.as_mut() {
            permission.request_id = Some(id.clone());
        }
    }
    let event = |facts: HookFacts| AgentEvent {
        pane_id,
        pty_id: target.pty_id,
        agent,
        facts,
        at: now_ms(),
    };
    let preview = facts.permission.clone();
    host.emit_event(&target.owner, &event(facts), &target.link, run);
    for transition in transitions {
        host.emit_signal(transition.into_signal(target.pty_id));
    }

    let Some((wait, id, receiver)) = pending else {
        return accepted(request, None);
    };
    let verdict = if write_held(stream, request).is_err() {
        Verdict::Cancelled(Cancel::AgentGone)
    } else {
        await_decision(&receiver, wait, DECISION_POLL, || {
            if !state.broker.ui_ready(&target.owner) {
                Some(Cancel::UiGone)
            } else if host.pane(pane_id, Some(target.pty_id)).is_none() {
                Some(Cancel::PaneClosed)
            } else if peer_closed(stream) {
                Some(Cancel::AgentGone)
            } else {
                None
            }
        })
    };
    state.broker.discard(&id);

    let (decision, outcome) = match verdict {
        Verdict::Decided(decision) => {
            let outcome = match &decision {
                HookDecision::Allow { .. } => "allow",
                HookDecision::Deny { .. } => "deny",
                HookDecision::Ask => "ask",
            };
            (decision, outcome)
        }
        Verdict::Cancelled(cancel) => (HookDecision::Ask, cancel.outcome()),
    };
    let mut resolved = HookFacts::new(HookKind::PermissionResolved);
    resolved.session_id = None;
    resolved.permission = preview.map(|mut permission| {
        permission.request_id = Some(id);
        permission.suggestions.clear();
        permission.outcome = Some(outcome.to_string());
        permission
    });
    host.emit_event(&target.owner, &event(resolved), &target.link, run);
    accepted(request, Some(decision))
}

#[tauri::command]
#[specta::specta]
pub fn agent_decisions_ready(
    webview: tauri::Webview,
    state: tauri::State<'_, crate::modules::control::ControlState>,
    ready: bool,
) {
    state
        .hooks()
        .broker
        .set_window_ready(webview.label(), ready);
}

/// Answers a pending permission request owned by the caller.
#[tauri::command]
#[specta::specta]
pub fn agent_decision_respond(
    webview: tauri::Webview,
    state: tauri::State<'_, crate::modules::control::ControlState>,
    request_id: String,
    decision: HookDecision,
) -> bool {
    state
        .hooks()
        .broker
        .resolve(webview.label(), &request_id, decision)
}

#[cfg(test)]
pub(crate) mod test_host {
    use super::*;
    use crate::modules::pty::agent_detect::AgentLink;
    use std::sync::Arc;

    pub(crate) struct FakeHost {
        pub(crate) live: Mutex<Option<PaneTarget>>,
        pub(crate) events: Mutex<Vec<AgentEvent>>,
        pub(crate) signals: Mutex<Vec<String>>,
    }

    impl FakeHost {
        pub(crate) fn new(pane_open: bool) -> Arc<Self> {
            Arc::new(Self {
                live: Mutex::new(pane_open.then(|| PaneTarget {
                    pty_id: 9,
                    owner: Arc::from("main"),
                    link: AgentLink::new(),
                })),
                events: Mutex::new(Vec::new()),
                signals: Mutex::new(Vec::new()),
            })
        }

        pub(crate) fn kinds(&self) -> Vec<HookKind> {
            self.events
                .lock()
                .unwrap()
                .iter()
                .map(|e| e.facts.kind)
                .collect()
        }
    }

    impl AgentHost for FakeHost {
        fn pane(&self, pane_id: u32, expected_pty: Option<u32>) -> Option<PaneTarget> {
            (pane_id == 3)
                .then(|| self.live.lock().unwrap().clone())
                .flatten()
                .filter(|target| expected_pty.is_none_or(|id| id == target.pty_id))
        }

        fn emit_event(&self, _: &str, event: &AgentEvent, _: &AgentLink, _: Option<u64>) {
            self.events.lock().unwrap().push(event.clone());
        }

        fn emit_signal(&self, signal: AgentSignal) {
            self.signals.lock().unwrap().push(format!(
                "{}:{}",
                signal.kind,
                signal.agent.unwrap_or_default()
            ));
        }
    }
}

#[cfg(test)]
#[path = "tests/agent_events.rs"]
mod tests;
