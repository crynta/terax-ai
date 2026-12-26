use std::collections::{BTreeMap, BTreeSet};
use std::sync::{Mutex, MutexGuard, OnceLock, PoisonError};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use serde::Deserialize;
use specta::Type;
use tauri::{AppHandle, Manager, Webview};
use terax_control_protocol::hook::AgentEvent;
use terax_state::agents::policy::{
    AgentSource, NotificationEffect, NotificationFocus, NotificationSettings,
};
use terax_state::agents::reducer::{AgentState, ModelEvent, SignalKind};
use terax_state::agents::{Update, WindowAgents};
use terax_state::Change;
use tokio::sync::watch;

use super::{agent_notification, state_stream::StateStream, workspace_state::PaneSession};

const ENTITIES: &str = "agents";
const SUMMARY: &str = "agents:summary";

#[derive(Deserialize, Type)]
#[serde(rename_all = "camelCase")]
pub struct AgentFocus {
    window_focused: bool,
    visible_leaves: BTreeSet<u32>,
    focused_leaf: Option<u32>,
    assistant_visible: bool,
}

impl AgentFocus {
    fn notification(&self, source: AgentSource, leaf: u32) -> NotificationFocus {
        NotificationFocus {
            focused: self.window_focused,
            visible: match source {
                AgentSource::Terminal => self.visible_leaves.contains(&leaf),
                AgentSource::Local => self.assistant_visible,
            },
        }
    }
}

#[derive(Default)]
struct Owner {
    agents: WindowAgents,
    // The legacy UI owns delivery until the migrated shell starts reporting focus.
    focus: Option<AgentFocus>,
    review_ready: Option<watch::Sender<()>>,
}

#[derive(Default)]
struct Registry {
    windows: BTreeMap<String, Owner>,
    expiry_running: bool,
}

#[derive(Default)]
pub struct AgentService {
    registry: Mutex<Registry>,
    expiry_changed: tokio::sync::Notify,
}

fn now_ms() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_millis() as u64
}

// Starting expires after elapsed time, independently of wall-clock corrections.
fn elapsed_ms() -> u64 {
    static START: OnceLock<Instant> = OnceLock::new();
    START.get_or_init(Instant::now).elapsed().as_millis() as u64
}

impl AgentService {
    fn lock(&self) -> MutexGuard<'_, Registry> {
        self.registry.lock().unwrap_or_else(PoisonError::into_inner)
    }
}

pub fn initialize(stream: &StateStream) {
    stream.publish_batch([
        (ENTITIES, Change::Entities(Default::default())),
        (
            SUMMARY,
            Change::Replace(serde_json::json!(WindowAgents::default().summary())),
        ),
    ]);
}

fn publish(stream: &StateStream, label: &str, model: &WindowAgents, update: Update) {
    let changed = !update.entities.upsert.is_empty() || !update.entities.remove.is_empty();
    let entities = changed.then_some((ENTITIES, Change::Entities(update.entities)));
    let summary = update
        .summary_changed
        .then(|| (SUMMARY, Change::Replace(serde_json::json!(model.summary()))));
    if entities.is_some() || summary.is_some() {
        stream.publish_for(label, entities.into_iter().chain(summary));
        if changed && label == "main" {
            stream.found.wake();
        }
    }
}

impl Owner {
    fn commit(
        &mut self,
        stream: &StateStream,
        label: &str,
        mut update: Update,
        now: u64,
        settings: impl FnOnce() -> NotificationSettings,
    ) -> Option<NotificationEffect> {
        let effect = update.notification.take().and_then(|intent| {
            let focus = self
                .focus
                .as_ref()?
                .notification(intent.target.source, intent.target.leaf_id);
            self.agents
                .notifications
                .route(intent, focus, settings(), now)
        });
        let queued = update.review_queued;
        publish(stream, label, &self.agents, update);
        if queued {
            if let Some(ready) = &self.review_ready {
                ready.send_replace(());
            }
        }
        effect
    }

    fn watch_reviews(&mut self) -> watch::Receiver<()> {
        self.review_ready
            .get_or_insert_with(|| watch::channel(()).0)
            .subscribe()
    }
}

/// The native assistant drains take_reviews for its active session on activation and on changes.
pub fn watch_reviews(app: &AppHandle, label: &str) -> watch::Receiver<()> {
    app.state::<AgentService>()
        .lock()
        .windows
        .entry(label.to_owned())
        .or_default()
        .watch_reviews()
}

/// Entry point for native assistant run/managed lifecycle changes. Tauri exposes only focus.
pub fn update_window<T>(
    app: &AppHandle,
    label: &str,
    action: impl FnOnce(&mut WindowAgents) -> (Update, T),
) -> T {
    let service = app.state::<AgentService>();
    let mut registry = service.lock();
    let owner = registry.windows.entry(label.to_owned()).or_default();
    let (update, result) = action(&mut owner.agents);
    let effect = owner.commit(&app.state::<StateStream>(), label, update, now_ms(), || {
        agent_notification::settings(app)
    });
    drop(registry);
    if let Some(effect) = effect {
        agent_notification::deliver(app, label, effect);
    }
    result
}

pub(super) fn pty_opened(
    app: &AppHandle,
    id: u32,
    owner: &str,
    leaf: Option<u32>,
    tab: Option<u32>,
) {
    update_window(app, owner, |model| (model.open(id, leaf, tab), ()));
}

enum PaneUpdate<'a> {
    Title,
    Close(bool),
    State,
    Hook(&'a AgentEvent),
}

/// Agents in the main window with their titles, and whether the assistant answers.
pub(super) fn open_agents(
    app: &AppHandle,
) -> (
    Vec<(u32, terax_state::agents::reducer::Agent, Option<String>)>,
    bool,
) {
    let service = app.state::<AgentService>();
    let registry = service.lock();
    let Some(owner) = registry.windows.get("main") else {
        return Default::default();
    };
    let agents = owner
        .agents
        .session_panes()
        .filter(|(agent, _, _)| agent.state != AgentState::Exited)
        .filter_map(|(agent, _, title)| {
            Some((agent.pane_id?, agent.clone(), title.map(str::to_owned)))
        })
        .collect();
    (agents, owner.agents.summary().local.is_some())
}

/// Claude in this pane: its folder, and whether it waits for an answer.
pub(super) fn claude_in(app: &AppHandle, pty: u32) -> Option<(Option<String>, bool)> {
    use terax_state::agents::reducer::WaitingReason::{Elicitation, Input, Permission};
    let service = app.state::<AgentService>();
    let registry = service.lock();
    let agent = registry
        .windows
        .values()
        .flat_map(|window| window.agents.session_panes())
        .map(|(agent, _, _)| agent)
        .find(|agent| agent.pty_id == pty)
        .filter(|agent| {
            agent.state != AgentState::Exited && agent.agent.eq_ignore_ascii_case("claude")
        })?;
    let asks = !agent.pending_permissions.is_empty()
        || matches!(agent.waiting_reason, Some(Permission | Input | Elicitation));
    Some((agent.cwd.clone(), asks))
}

/// The pane of an open agent, and its session once that is proven.
fn running_in(agents: &WindowAgents, pty: u32) -> Option<(u32, Option<String>)> {
    let (agent, _, _) = agents.session_panes().find(|(a, _, _)| a.pty_id == pty)?;
    if agent.state == AgentState::Exited {
        return None;
    }
    let key = agent
        .session_id
        .as_ref()
        .map(|id| format!("{}:{id}", agent.agent.to_ascii_lowercase()));
    Some((agent.pane_id?, key))
}

fn pane_session(
    before: Option<(u32, Option<String>)>,
    after: Option<(u32, Option<String>)>,
    closed: bool,
    quitting: bool,
) -> Option<(u32, PaneSession)> {
    match (before, after) {
        (Some((leaf, _)), None) if closed => Some((leaf, PaneSession::Interrupted)),
        // Terax ends every shell when it quits. That is not the person leaving.
        (Some(_), None) if quitting => None,
        (Some((leaf, _)), None) => Some((leaf, PaneSession::Left)),
        (_, Some((leaf, Some(key)))) if !closed => Some((leaf, PaneSession::Running(key))),
        _ => None,
    }
}

fn update_pty(
    app: &AppHandle,
    id: u32,
    source: PaneUpdate,
    apply: impl FnOnce(&mut WindowAgents, u64) -> Update,
) {
    let service = app.state::<AgentService>();
    let mut registry = service.lock();
    let Some((label, owner)) = registry
        .windows
        .iter_mut()
        .find(|(_, owner)| owner.agents.owns(id))
    else {
        return;
    };
    let now = now_ms();
    let keep_background = if matches!(source, PaneUpdate::Close(_)) {
        owner
            .agents
            .session_panes()
            .find(|(a, _, _)| a.pty_id == id)
            .is_some_and(|(a, _, _)| {
                a.agent.eq_ignore_ascii_case("claude")
                    && a.session_id
                        .as_deref()
                        .is_some_and(super::attention::background_session)
            })
    } else {
        false
    };
    let before = running_in(&owner.agents, id);
    let update = apply(&mut owner.agents, now);
    let session = (label == "main" && !matches!(source, PaneUpdate::Title))
        .then(|| {
            pane_session(
                before,
                running_in(&owner.agents, id),
                matches!(source, PaneUpdate::Close(_)),
                app.state::<super::orchestration::Service>().quitting(),
            )
        })
        .flatten();
    if label == "main"
        && !matches!(source, PaneUpdate::Title)
        && !matches!(source, PaneUpdate::Hook(e) if e.facts.helper_event())
        && (matches!(source, PaneUpdate::Close(_))
            || !update.entities.upsert.is_empty()
            || !update.entities.remove.is_empty())
    {
        let event = if let PaneUpdate::Hook(e) = source {
            Some(e)
        } else {
            None
        };
        let pane = owner
            .agents
            .session_panes()
            .find(|(a, _, _)| a.pty_id == id);
        app.state::<StateStream>().attention_update(|l| match pane {
            Some((agent, Some(tab), _)) => l.pane(agent, tab, event),
            // Both a process exit and a PTY close remove the live session.
            None => l.close_pane(
                id,
                super::attention::preserve_prompt(
                    app.state::<super::orchestration::Service>().quitting(),
                    matches!(source, PaneUpdate::Close(true)),
                    keep_background,
                ),
            ),
            _ => {}
        });
    }
    if !matches!(source, PaneUpdate::Title) {
        let pane = owner
            .agents
            .session_panes()
            .find(|(a, _, _)| a.pty_id == id);
        app.state::<StateStream>()
            .turns
            .pane(id, pane.map(|(agent, _, _)| agent));
    }
    let schedule_expiry = update.schedule_expiry;
    let effect = owner
        .commit(&app.state::<StateStream>(), label, update, now, || {
            agent_notification::settings(app)
        })
        .map(|effect| (label.clone(), effect));
    let start_timer = schedule_expiry && !registry.expiry_running;
    if start_timer {
        registry.expiry_running = true;
    }
    drop(registry);
    if let Some((leaf, session)) = session {
        super::workspace_state::pane_session(app, leaf, session);
    }
    if schedule_expiry && !start_timer {
        // A new launch may settle before a pending one.
        service.expiry_changed.notify_one();
    }
    if start_timer {
        let app = app.clone();
        tauri::async_runtime::spawn(async move { expire_starting(app).await });
    }
    if let Some((label, effect)) = effect {
        agent_notification::deliver(app, &label, effect);
    }
}

async fn expire_starting(app: AppHandle) {
    let service = app.state::<AgentService>();
    loop {
        let delay = {
            let mut registry = service.lock();
            let now = elapsed_ms();
            let mut next: Option<u64> = None;
            for (label, owner) in &mut registry.windows {
                let update = owner.agents.expire(now);
                publish(&app.state::<StateStream>(), label, &owner.agents, update);
                if let Some(deadline) = owner.agents.next_expiry() {
                    next = Some(next.map_or(deadline, |at| at.min(deadline)));
                }
            }
            let Some(deadline) = next else {
                registry.expiry_running = false;
                return;
            };
            Duration::from_millis(deadline.saturating_sub(now).min(1_000))
        };
        let _ = tokio::time::timeout(delay, service.expiry_changed.notified()).await;
    }
}

pub(super) fn pty_closed(app: &AppHandle, id: u32, attach: bool) {
    update_pty(app, id, PaneUpdate::Close(attach), |model, _| {
        model.close(id)
    });
}

pub(super) fn title(app: &AppHandle, id: u32, title: String) {
    update_pty(app, id, PaneUpdate::Title, |model, _| {
        model.set_title(id, title)
    });
}

pub(super) fn signal(
    app: &AppHandle,
    id: u32,
    kind: SignalKind,
    agent: Option<&str>,
    link: &super::pty::agent_detect::AgentLink,
) {
    update_pty(app, id, PaneUpdate::State, |model, at| {
        if kind == SignalKind::Exited && link.is_armed() {
            return Update::default();
        }
        model.apply(
            id,
            ModelEvent::Signal {
                id,
                kind,
                agent,
                at,
            },
            elapsed_ms(),
        )
    });
}

pub(super) fn hook(
    app: &AppHandle,
    event: &AgentEvent,
    link: &super::pty::agent_detect::AgentLink,
    run: Option<u64>,
) {
    update_pty(app, event.pty_id, PaneUpdate::Hook(event), |model, _| {
        if !run.is_some_and(|run| link.is_current_run(run)) {
            return Update::default();
        }
        model.apply(event.pty_id, ModelEvent::Hook(event), elapsed_ms())
    });
}

pub(crate) fn reset_focus(app: &AppHandle, label: &str) {
    if let Some(owner) = app.state::<AgentService>().lock().windows.get_mut(label) {
        owner.focus = None;
        if label == "main" {
            app.state::<StateStream>()
                .attention_update(|l| l.focus(false, None, now_ms()));
        }
    }
}

pub(crate) fn close_window(app: &AppHandle, label: &str) {
    let service = app.state::<AgentService>();
    let mut registry = service.lock();
    registry.windows.remove(label);
    app.state::<StateStream>().forget_private_topics(label);
}

#[tauri::command]
#[specta::specta]
pub async fn agent_focus(webview: Webview, focus: AgentFocus) -> Result<(), String> {
    if focus.visible_leaves.len() > 256
        || focus
            .focused_leaf
            .is_some_and(|leaf| !focus.visible_leaves.contains(&leaf))
    {
        return Err("invalid visible agent leaves".into());
    }
    let service = webview.state::<AgentService>();
    let mut registry = service.lock();
    if webview
        .app_handle()
        .get_webview_window(webview.label())
        .is_none()
    {
        return Err("agent focus window is unavailable".into());
    }
    if webview.label() == "main" {
        webview
            .state::<StateStream>()
            .attention_update(|l| l.focus(focus.window_focused, focus.focused_leaf, now_ms()));
    }
    registry
        .windows
        .entry(webview.label().into())
        .or_default()
        .focus = Some(focus);
    Ok(())
}

#[cfg(test)]
#[path = "tests/agent_state.rs"]
mod tests;
