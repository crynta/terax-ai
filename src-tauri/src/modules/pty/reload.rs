//! A navigation replaces the receiver, not the native terminal. Only the main
//! window has workspace leaves. Keep their live PTYs until the new page opens
//! each leaf, including tabs it won't mount until the user selects them.
use super::{reap, PtyState, Session};
#[cfg(feature = "native-vt")]
use super::{Command, PresentationClass};
use std::collections::HashMap;
#[cfg(feature = "native-vt")]
use std::sync::Arc;

#[derive(Default)]
pub(super) struct Page {
    generation: u32,
    // PTYs at the navigation boundary. An unclaimed legacy or obsolete PTY
    // must still be reaped on boot, before the first new shell opens.
    previous: Vec<u32>,
    // Leaf -> (tab, PTY generation). Never accept a PTY id from the client.
    waiting: HashMap<u32, (u32, u32)>,
}

impl Page {
    pub(super) fn retire(&mut self) {
        self.generation = self.generation.wrapping_add(1);
        self.waiting.clear();
        self.previous.clear();
    }

    pub(super) fn pause(&mut self, id: u32, session: &Session) {
        self.previous.push(id);
        if let Some((tab, leaf)) = session
            .reconnect_target()
            .filter(|_| session.set_waiting_for_page(true))
        {
            session.let_go(super::voice_key::VoiceEnd::Closed);
            let latest = self.waiting.entry(leaf).or_insert((tab, id));
            if id > latest.1 {
                *latest = (tab, id);
            }
        } else {
            session.close_output();
        }
    }

    pub(super) fn check(&self, generation: Option<u32>) -> Result<(), String> {
        if generation.is_some_and(|id| id != self.generation) {
            return Err("The terminal page was replaced".into());
        }
        Ok(())
    }

    #[cfg(feature = "native-vt")]
    pub(super) fn claim(
        &mut self,
        state: &PtyState,
        generation: Option<u32>,
        tab: u32,
        leaf: u32,
        class: PresentationClass,
        native: bool,
    ) -> Result<Option<(u32, Arc<Session>)>, String> {
        self.check(generation)?;
        let Some(&(saved_tab, id)) = self.waiting.get(&leaf) else {
            return Ok(None);
        };
        if generation != Some(self.generation) || tab != saved_tab || !self.previous.is_empty() {
            return Err("Workspace terminal is unavailable".into());
        }
        if !native {
            return Err("This pane still has a native terminal".into());
        }
        let sessions = state.sessions.read().unwrap();
        let Some((latest, session)) = PtyState::latest_pane(&sessions, leaf, Some("main")) else {
            self.waiting.remove(&leaf);
            return Ok(None);
        };
        if id == latest && !session.set_waiting_for_page(false) {
            self.waiting.remove(&leaf);
            return Ok(None);
        }
        if id != latest || session.reconnect_target() != Some((tab, leaf)) {
            return Err("Workspace terminal has changed".into());
        }
        self.waiting.remove(&leaf);
        state.hub.submit(Command::Rebind {
            id,
            label: session.owner.clone(),
            class,
        });
        Ok(Some((id, session.clone())))
    }
}

impl PtyState {
    /// Called with the workspace locked. Return IDs so that agent shutdown
    /// and process cleanup can happen after releasing the workspace lock.
    pub(crate) fn prepare_page(&self, live: impl Fn(u32, u32) -> bool) -> (u32, Vec<u32>) {
        let mut page = self.page.lock().unwrap();
        let mut orphaned = std::mem::take(&mut page.previous);
        if !orphaned.is_empty() {
            let sessions = self.sessions.read().unwrap();
            page.waiting.retain(|&leaf, &mut (tab, id)| {
                live(tab, leaf)
                    && sessions.get(&id).and_then(|s| s.reconnect_target()) == Some((tab, leaf))
            });
            orphaned.retain(|id| {
                let Some(session) = sessions.get(id) else {
                    return false;
                };
                session
                    .pane_id
                    .and_then(|leaf| page.waiting.get(&leaf))
                    .map(|&(_, id)| id)
                    != Some(*id)
            });
        }
        (page.generation, orphaned)
    }

    pub(crate) fn reap_orphans(&self, ids: Vec<u32>) {
        for id in ids {
            if let Some(session) = self.take(id) {
                reap(id, session, "unclaimed terminal");
            }
        }
    }

    /// A hidden tab can close before the new page mounts its first receiver.
    pub(crate) fn close_waiting(&self, leaves: &[u32]) {
        if leaves.is_empty() {
            return;
        }
        let mut page = self.page.lock().unwrap();
        let ids = leaves
            .iter()
            .filter_map(|leaf| page.waiting.remove(leaf).map(|(_, id)| id))
            .collect();
        drop(page);
        self.reap_orphans(ids);
    }
}
