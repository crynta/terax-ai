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
use terax_state::agents::reducer::{ModelEvent, SignalKind};
use terax_state::agents::{Update, WindowAgents};
use terax_state::{Change, StateHub};
use tokio::sync::watch;

use super::{agent_notification, state_stream::StateStream};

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
pub struct AgentService(Mutex<Registry>);

fn now_ms() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_millis() as u64
}

// The tab badge expires after elapsed time, independently of wall-clock corrections.
fn elapsed_ms() -> u64 {
    static START: OnceLock<Instant> = OnceLock::new();
    START.get_or_init(Instant::now).elapsed().as_millis() as u64
}

impl AgentService {
    fn lock(&self) -> MutexGuard<'_, Registry> {
        self.0.lock().unwrap_or_else(PoisonError::into_inner)
    }
}

pub fn initialize(hub: &StateHub) {
    hub.publish(ENTITIES, Change::Entities(Default::default()));
    hub.publish(
        SUMMARY,
        Change::Replace(serde_json::json!(WindowAgents::default().summary())),
    );
}

fn publish(hub: &StateHub, label: &str, model: &WindowAgents, update: Update) {
    let changed = !update.entities.upsert.is_empty() || !update.entities.remove.is_empty();
    let entities = changed.then_some((ENTITIES, Change::Entities(update.entities)));
    let summary = update
        .summary_changed
        .then(|| (SUMMARY, Change::Replace(serde_json::json!(model.summary()))));
    if entities.is_some() || summary.is_some() {
        hub.publish_for(label, entities.into_iter().chain(summary));
    }
}

impl Owner {
    fn commit(
        &mut self,
        hub: &StateHub,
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
        update.summary_changed |= effect.is_some();
        publish(hub, label, &self.agents, update);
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

/// Entry point for native assistant run/managed lifecycle changes. Tauri exposes only focus and acknowledgements.
pub fn update_window<T>(
    app: &AppHandle,
    label: &str,
    action: impl FnOnce(&mut WindowAgents) -> (Update, T),
) -> T {
    let service = app.state::<AgentService>();
    let mut registry = service.lock();
    let owner = registry.windows.entry(label.to_owned()).or_default();
    let (update, result) = action(&mut owner.agents);
    let effect = owner.commit(
        &app.state::<StateStream>().hub,
        label,
        update,
        now_ms(),
        || agent_notification::settings(app),
    );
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

fn update_pty(app: &AppHandle, id: u32, apply: impl FnOnce(&mut WindowAgents, u64) -> Update) {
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
    let update = apply(&mut owner.agents, now);
    let schedule_expiry = update.schedule_expiry;
    let effect = owner
        .commit(&app.state::<StateStream>().hub, label, update, now, || {
            agent_notification::settings(app)
        })
        .map(|effect| (label.clone(), effect));
    let start_timer = schedule_expiry && !registry.expiry_running;
    if start_timer {
        registry.expiry_running = true;
    }
    drop(registry);
    if start_timer {
        let app = app.clone();
        tauri::async_runtime::spawn(async move { expire_finished(app).await });
    }
    if let Some((label, effect)) = effect {
        agent_notification::deliver(app, &label, effect);
    }
}

async fn expire_finished(app: AppHandle) {
    let service = app.state::<AgentService>();
    loop {
        let delay = {
            let mut registry = service.lock();
            let now = elapsed_ms();
            let mut next: Option<u64> = None;
            for (label, owner) in &mut registry.windows {
                let update = owner.agents.expire(now);
                publish(
                    &app.state::<StateStream>().hub,
                    label,
                    &owner.agents,
                    update,
                );
                if let Some(deadline) = owner.agents.next_expiry() {
                    next = Some(next.map_or(deadline, |at| at.min(deadline)));
                }
            }
            let Some(deadline) = next else {
                registry.expiry_running = false;
                return;
            };
            Duration::from_millis(deadline.saturating_sub(now).min(6_000))
        };
        tokio::time::sleep(delay).await;
    }
}

pub(super) fn pty_closed(app: &AppHandle, id: u32) {
    update_pty(app, id, |model, _| model.close(id));
}

pub(super) fn signal(
    app: &AppHandle,
    id: u32,
    kind: SignalKind,
    agent: Option<&str>,
    link: &super::pty::agent_detect::AgentLink,
) {
    update_pty(app, id, |model, at| {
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
    update_pty(app, event.pty_id, |model, _| {
        if !run.is_some_and(|run| link.is_current_run(run)) {
            return Update::default();
        }
        model.apply(event.pty_id, ModelEvent::Hook(event), elapsed_ms())
    });
}

pub(crate) fn reset_focus(app: &AppHandle, label: &str) {
    if let Some(owner) = app.state::<AgentService>().lock().windows.get_mut(label) {
        owner.focus = None;
    }
}

pub(crate) fn close_window(app: &AppHandle, label: &str) {
    let service = app.state::<AgentService>();
    let mut registry = service.lock();
    registry.windows.remove(label);
    app.state::<StateStream>().hub.forget_private_topics(label);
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
    agent_notification::load_settings(webview.app_handle()).await?;
    let service = webview.state::<AgentService>();
    let mut registry = service.lock();
    if webview
        .app_handle()
        .get_webview_window(webview.label())
        .is_none()
    {
        return Err("agent focus window is unavailable".into());
    }
    registry
        .windows
        .entry(webview.label().into())
        .or_default()
        .focus = Some(focus);
    Ok(())
}

#[derive(Deserialize, Type)]
#[serde(tag = "kind", rename_all = "kebab-case")]
pub enum AgentAcknowledgement {
    Activity {
        #[serde(rename = "ptyIds")]
        pty_ids: Vec<u32>,
    },
    ReadHistory,
    ClearHistory,
}

#[tauri::command]
#[specta::specta]
pub async fn agent_acknowledge(
    webview: Webview,
    acknowledgement: AgentAcknowledgement,
) -> Result<(), String> {
    if matches!(&acknowledgement, AgentAcknowledgement::Activity { pty_ids } if pty_ids.len() > 256)
    {
        return Err("too many agent acknowledgements".into());
    }
    update_window(webview.app_handle(), webview.label(), |model| {
        let now = now_ms();
        let update = match acknowledgement {
            AgentAcknowledgement::Activity { pty_ids } => model.acknowledge(&pty_ids, now),
            AgentAcknowledgement::ReadHistory => Update {
                summary_changed: model.notifications.mark_all_read(),
                ..Default::default()
            },
            AgentAcknowledgement::ClearHistory => Update {
                summary_changed: model.notifications.clear(),
                ..Default::default()
            },
        };
        (update, ())
    });
    Ok(())
}

#[cfg(test)]
#[path = "tests/agent_state.rs"]
mod tests;
