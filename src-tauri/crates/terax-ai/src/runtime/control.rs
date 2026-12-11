use std::sync::Mutex;
use tokio::sync::{oneshot, watch};

pub fn new_id() -> Result<String, String> {
    let mut bytes = [0u8; 16];
    getrandom::fill(&mut bytes).map_err(|e| e.to_string())?;
    Ok(format!("{:032x}", u128::from_be_bytes(bytes)))
}

struct Pending {
    id: String,
    answer: oneshot::Sender<bool>,
}

pub struct TurnControl {
    cancel: watch::Sender<bool>,
    approval: Mutex<Option<Pending>>,
}

impl Default for TurnControl {
    fn default() -> Self {
        Self {
            cancel: watch::Sender::new(false),
            approval: Mutex::new(None),
        }
    }
}

impl TurnControl {
    pub fn cancellation(&self) -> watch::Receiver<bool> {
        self.cancel.subscribe()
    }

    pub fn cancel(&self) {
        self.cancel.send_replace(true);
        self.approval.lock().unwrap().take();
    }

    pub fn decide(&self, id: &str, approved: bool) -> Result<(), String> {
        let mut guard = self.approval.lock().unwrap();
        if !guard.as_ref().is_some_and(|p| p.id == id) {
            return Err("approval is no longer pending".into());
        }
        guard
            .take()
            .unwrap()
            .answer
            .send(approved)
            .map_err(|_| "turn has ended".into())
    }

    pub(super) fn request(&self) -> Result<(String, oneshot::Receiver<bool>), String> {
        let mut pending = self.approval.lock().unwrap();
        if *self.cancel.borrow() {
            return Err("turn cancelled".into());
        }
        if pending.is_some() {
            return Err("another approval is pending".into());
        }
        let (answer, receive) = oneshot::channel();
        let id = new_id()?;
        *pending = Some(Pending {
            id: id.clone(),
            answer,
        });
        Ok((id, receive))
    }
}

pub(super) async fn cancellable<T>(
    cancel: &mut watch::Receiver<bool>,
    run: impl std::future::Future<Output = T>,
) -> Result<T, String> {
    tokio::select! {
        biased;
        _ = cancel.wait_for(|v| *v) => Err("turn cancelled".into()),
        value = run => Ok(value),
    }
}
