use std::collections::HashMap;
use std::sync::{Arc, Mutex};

use super::super::hub::{Command, Hub};
use super::{Session, Workspace, CLOSED, MAIN};

pub(super) fn authorize(hub: &Hub, label: &str, stream: &str) -> Result<u64, String> {
    if label != MAIN || stream.len() != 16 || !stream.bytes().all(|c| c.is_ascii_hexdigit()) {
        return Err(CLOSED.into());
    }
    u64::from_str_radix(stream, 16)
        .ok()
        .filter(|&token| hub.tokens().authorizes(label, token))
        .ok_or_else(|| CLOSED.into())
}

struct Entry {
    token: u64,
    workspace: Arc<Workspace>,
    session: Option<Arc<Session>>,
}

// A remote PTY shares the output hub, never the local pane lookup table.
#[derive(Clone)]
pub(super) struct Connections {
    pub(super) hub: Hub,
    entries: Arc<Mutex<HashMap<u32, Entry>>>,
}

impl Connections {
    pub(super) fn new(hub: Hub) -> Self {
        Self {
            hub,
            entries: Default::default(),
        }
    }

    pub(super) fn reserve(
        &self,
        id: u32,
        token: u64,
        workspace: Arc<Workspace>,
    ) -> Result<(), String> {
        let mut entries = self.entries.lock().unwrap();
        if entries.len() >= 128
            || entries.contains_key(&id)
            || !self.hub.tokens().authorizes(MAIN, token)
        {
            return Err("Cannot open another SSH session".into());
        }
        entries.insert(
            id,
            Entry {
                token,
                workspace,
                session: None,
            },
        );
        Ok(())
    }

    pub(super) fn pending(&self, id: u32) -> Result<(), String> {
        self.entries
            .lock()
            .unwrap()
            .get(&id)
            .filter(|entry| {
                entry.session.is_none() && self.hub.tokens().authorizes(MAIN, entry.token)
            })
            .ok_or(CLOSED)?
            .workspace
            .ensure_live()
    }

    pub(super) fn publish(&self, id: u32, session: &Arc<Session>) -> Result<(), String> {
        let mut entries = self.entries.lock().unwrap();
        let entry = entries
            .get_mut(&id)
            .filter(|entry| {
                entry.session.is_none() && self.hub.tokens().authorizes(MAIN, entry.token)
            })
            .ok_or(CLOSED)?;
        entry.workspace.ensure_live()?;
        entry.session = Some(session.clone());
        Ok(())
    }

    pub(super) fn session(&self, id: u32, token: u64) -> Result<Arc<Session>, String> {
        let entries = self.entries.lock().unwrap();
        let entry = entries
            .get(&id)
            .filter(|entry| entry.token == token && self.hub.tokens().authorizes(MAIN, token))
            .ok_or(CLOSED)?;
        entry.workspace.ensure_live()?;
        entry.session.clone().ok_or_else(|| CLOSED.into())
    }

    fn remove(&self, id: u32, token: Option<u64>) -> Result<Option<Arc<Session>>, String> {
        let mut entries = self.entries.lock().unwrap();
        let Some(entry) = entries.get(&id) else {
            return Ok(None);
        };
        if token.is_some_and(|token| entry.token != token) {
            return Err(CLOSED.into());
        }
        let entry = entries.remove(&id).unwrap();
        entry.workspace.disconnect();
        if entry.session.is_some() {
            self.hub.submit(Command::Unregister { id });
        }
        Ok(entry.session)
    }

    pub(super) fn exited(&self, id: u32) {
        if let Ok(Some(session)) = self.remove(id, None) {
            super::session::drop_session(session);
        }
    }

    pub(super) fn cancel(&self, id: u32) {
        if let Ok(Some(session)) = self.remove(id, None) {
            super::super::reap(id, session, "ssh");
        }
    }

    pub(super) fn close(&self, id: u32, token: u64) -> Result<(), String> {
        if let Some(session) = self.remove(id, Some(token))? {
            super::super::reap(id, session, "ssh");
        }
        Ok(())
    }

    fn cancel_if(&self, should_cancel: impl Fn(u64) -> bool) -> usize {
        let ids: Vec<_> = self
            .entries
            .lock()
            .unwrap()
            .iter()
            .filter_map(|(&id, entry)| should_cancel(entry.token).then_some(id))
            .collect();
        for &id in &ids {
            self.cancel(id);
        }
        ids.len()
    }

    pub(super) fn clear(&self) -> usize {
        self.cancel_if(|_| true)
    }

    pub(super) fn discard_stale(&self) {
        self.cancel_if(|token| !self.hub.tokens().authorizes(MAIN, token));
    }
}
