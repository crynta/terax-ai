use std::{
    collections::{HashMap, VecDeque},
    sync::{Arc, Mutex},
    time::{Duration, Instant},
};
use terax_ai::{runtime::TurnControl, tools::ToolState};

/// One writer per conversation, including while a turn is waiting for the user.
#[derive(Default, Clone)]
pub(crate) struct RuntimeState(Arc<Mutex<Registry>>);

#[derive(Default)]
struct Registry {
    busy: HashMap<String, (String, Arc<TurnControl>)>,
    legacy: HashMap<String, LegacyAccess>,
    tools: HashMap<(String, String), Arc<ToolState>>,
    inline_cancels: VecDeque<(String, Instant)>,
}

#[derive(Default)]
struct LegacyAccess {
    pending: usize,
    deletes: usize,
    deleted: bool,
}

pub(crate) struct LegacyLease {
    state: RuntimeState,
    id: String,
    deleting: bool,
}

impl LegacyLease {
    pub(crate) fn check_write(&self) -> Result<(), String> {
        let registry = self.state.0.lock().unwrap();
        if registry.legacy[&self.id].deleted {
            return Err("conversation was deleted".into());
        }
        Ok(())
    }

    pub(crate) fn mark_deleted(&self) {
        let mut registry = self.state.0.lock().unwrap();
        registry.legacy.get_mut(&self.id).unwrap().deleted = true;
    }
}

impl Drop for LegacyLease {
    fn drop(&mut self) {
        let mut registry = self.state.0.lock().unwrap();
        let access = registry.legacy.get_mut(&self.id).unwrap();
        access.pending -= 1;
        access.deletes -= usize::from(self.deleting);
        if access.pending == 0 {
            registry.legacy.remove(&self.id);
        }
    }
}

pub(super) struct Lease {
    state: RuntimeState,
    id: String,
    pub control: Arc<TurnControl>,
}

impl Drop for Lease {
    fn drop(&mut self) {
        self.state.0.lock().unwrap().busy.remove(&self.id);
    }
}

impl RuntimeState {
    pub(super) fn reserve(&self, owner: &str, id: &str) -> Result<Lease, String> {
        if !crate::modules::ai_sessions::valid_id(id) {
            return Err("invalid conversation id".into());
        }
        self.reserve_key(owner, id)
    }

    pub(super) fn reserve_key(&self, owner: &str, id: &str) -> Result<Lease, String> {
        let mut r = self.0.lock().unwrap();
        self.reserve_locked(&mut r, owner, id)
    }

    pub(super) fn reserve_inline(&self, owner: &str, key: &str) -> Result<Option<Lease>, String> {
        let mut r = self.0.lock().unwrap();
        r.expire_inline_cancels();
        if let Some(index) = r.inline_cancels.iter().position(|(id, _)| id == key) {
            r.inline_cancels.remove(index);
            return Ok(None);
        }
        self.reserve_locked(&mut r, owner, key).map(Some)
    }

    pub(super) fn cancel_inline(&self, owner: &str, key: &str) {
        let mut r = self.0.lock().unwrap();
        if let Some((window, control)) = r.busy.get(key) {
            if window == owner {
                control.cancel();
            }
            return;
        }
        // The cancel command can reach the runtime before the completion
        // command's async body is polled. Keep an admission record for that race.
        r.expire_inline_cancels();
        if r.inline_cancels.iter().any(|(id, _)| id == key) {
            return;
        }
        if r.inline_cancels.len() == 128 {
            r.inline_cancels.pop_front();
        }
        r.inline_cancels.push_back((key.into(), Instant::now()));
    }

    fn reserve_locked(&self, r: &mut Registry, owner: &str, id: &str) -> Result<Lease, String> {
        if r.busy.contains_key(id) || r.legacy.contains_key(id) {
            return Err("conversation is busy".into());
        }
        if r.busy.len() >= 16 {
            return Err("too many active conversations".into());
        }
        let control = Arc::new(TurnControl::default());
        r.busy.insert(id.into(), (owner.into(), control.clone()));
        Ok(Lease {
            state: self.clone(),
            id: id.into(),
            control,
        })
    }

    /// Keep React's queued writes ordered by the file gate and prevent a
    /// native turn from starting until all of those writes are done.
    pub(crate) fn reserve_legacy(&self, id: &str, deleting: bool) -> Result<LegacyLease, String> {
        if !crate::modules::ai_sessions::valid_id(id) {
            return Err("invalid conversation id".into());
        }
        let mut registry = self.0.lock().unwrap();
        if registry.busy.contains_key(id) {
            return Err("conversation is busy".into());
        }
        let access = registry.legacy.entry(id.into()).or_default();
        if !deleting && (access.deleted || access.deletes > 0) {
            return Err("conversation is being deleted".into());
        }
        access.pending += 1;
        access.deletes += usize::from(deleting);
        Ok(LegacyLease {
            state: self.clone(),
            id: id.into(),
            deleting,
        })
    }

    pub(super) fn control(&self, owner: &str, id: &str) -> Result<Arc<TurnControl>, String> {
        self.0
            .lock()
            .unwrap()
            .busy
            .get(id)
            .filter(|(w, _)| w == owner)
            .map(|(_, c)| c.clone())
            .ok_or_else(|| "no active turn for this window".into())
    }

    pub(super) fn tools(&self, owner: &str, id: &str) -> Result<Arc<ToolState>, String> {
        let mut registry = self.0.lock().unwrap();
        let active = registry
            .busy
            .get(id)
            .is_some_and(|(window, control)| window == owner && !*control.cancellation().borrow());
        if !active {
            return Err("turn cancelled".into());
        }
        Ok(registry
            .tools
            .entry((owner.into(), id.into()))
            .or_default()
            .clone())
    }

    pub(super) fn existing_tools(&self, owner: &str, id: &str) -> Option<Arc<ToolState>> {
        self.0
            .lock()
            .unwrap()
            .tools
            .get(&(owner.into(), id.into()))
            .cloned()
    }

    pub(crate) fn remove_session(&self, id: &str) {
        self.0
            .lock()
            .unwrap()
            .tools
            .retain(|(_, session), _| session != id);
    }

    pub(crate) fn close_window(&self, owner: &str) {
        let mut registry = self.0.lock().unwrap();
        for (window, control) in registry.busy.values() {
            if window == owner {
                control.cancel();
            }
        }
        registry.tools.retain(|(window, _), _| window != owner);
    }
}

impl Registry {
    fn expire_inline_cancels(&mut self) {
        let now = Instant::now();
        while self
            .inline_cancels
            .front()
            .is_some_and(|(_, received)| now.duration_since(*received) >= Duration::from_secs(10))
        {
            self.inline_cancels.pop_front();
        }
    }
}

#[cfg(test)]
#[path = "tests/registry.rs"]
mod tests;
