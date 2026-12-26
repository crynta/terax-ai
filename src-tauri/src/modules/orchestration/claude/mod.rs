mod boundary;
pub(super) mod hooks;
pub(super) mod launch;
#[cfg(test)]
mod tests;

use super::*;
use crate::modules::{control, lsp};
pub(crate) use hooks::hook;
pub(crate) use launch::publish_endpoint;
use serde_json::{json, Value};
use std::path::{Path, PathBuf};
use std::sync::mpsc::{self, SyncSender};
use std::time::{Duration, Instant};
use terax_control_protocol::{ControlRequest, ControlResponse};

const ENDPOINT: &str = "claude:bg";
type Core = Engine<Journal, Host>;

#[derive(Clone)]
enum Driver {
    App(AppHandle),
    #[cfg(test)]
    Test(std::sync::Arc<Mutex<Core>>),
}
impl Driver {
    // Polling an in-flight job must not republish all three UI topics.
    fn read<T>(&self, f: impl FnOnce(&State) -> Result<T>) -> Result<T> {
        match self {
            Self::App(app) => {
                let service = app.state::<Service>();
                let slot = service.0.lock().map_err(|_| unavailable())?;
                f(&slot.as_ref().ok_or_else(unavailable)?.engine.state)
            }
            #[cfg(test)]
            Self::Test(core) => f(&core.lock().unwrap().state),
        }
    }
    fn with<T>(&self, f: impl FnOnce(&mut Core) -> Result<T>) -> Result<T> {
        match self {
            Self::App(app) => run(app, |runtime| f(&mut runtime.engine)),
            #[cfg(test)]
            Self::Test(core) => {
                let mut core = core.lock().unwrap();
                let result = f(&mut core);
                let Engine {
                    state, connector, ..
                } = &mut *core;
                if let Some(b) = &mut connector.claude {
                    b.prune(state)
                }
                result
            }
        }
    }
    fn emit(&self, input: Input) {
        if let Err(e) = self.with(|core| observed(core, input)) {
            log::warn!("Background observation rejected ({:?})", e.code)
        }
    }
}

enum Work {
    Effect(Effect),
    Forget(String),
    Ready(SyncSender<()>),
}

pub(super) struct Bridge {
    tx: mpsc::Sender<Work>,
    ids: BTreeSet<String>,
    held: BTreeMap<PromptKey, SyncSender<PromptAnswer>>,
    seen: std::collections::VecDeque<String>,
}

fn unavailable() -> OrchError {
    error(Code::ConnectorDown, "Claude worker unavailable")
}

pub(super) fn live(a: &OrchAgent) -> bool {
    a.kind == AgentKind::Claude
        && !matches!(
            a.phase,
            AgentPhase::Lost | AgentPhase::Failed | AgentPhase::Stopped
        )
}

const RETRY: Duration = Duration::from_secs(60);

/// Start Claude, and keep trying while workers wait for it. It can be missing
/// or half updated right when Terax opens. None once Terax drops the bridge.
fn connect<T>(
    driver: &Driver,
    rx: &mpsc::Receiver<Work>,
    root: &Path,
    retry: Duration,
    mut init: impl FnMut() -> Result<(T, String)>,
) -> Option<T> {
    let mut asked: Option<SyncSender<()>> = None;
    loop {
        let result = init();
        let _ = driver.with(|core| {
            if let Some(status) = core
                .state
                .connectors
                .iter_mut()
                .find(|s| s.kind == AgentKind::Claude)
            {
                status.available = result.is_ok();
                status.version = match &result {
                    Ok((_, v)) => Some(v.clone()),
                    Err(e) => e
                        .detail
                        .as_ref()
                        .and_then(|d| d["version"].as_str())
                        .map(str::to_owned),
                };
                status.reason = result.as_ref().err().cloned();
            }
            if let Err(e) = &result {
                // Nobody can check on the workers. Say why.
                observed(
                    core,
                    Input::Disconnected {
                        endpoint: ENDPOINT.into(),
                        reason: e.message.clone(),
                    },
                )?;
            }
            Ok(())
        });
        if let Some(done) = asked.take() {
            let _ = done.send(());
        }
        let failure = match result {
            Ok((ready, _)) => return Some(ready),
            Err(e) => e,
        };
        let next = Instant::now() + retry;
        loop {
            let work = if bridge_empty(driver) {
                rx.recv().ok()?
            } else {
                match rx.recv_timeout(next.saturating_duration_since(Instant::now())) {
                    Ok(work) => work,
                    Err(mpsc::RecvTimeoutError::Timeout) => break,
                    Err(mpsc::RecvTimeoutError::Disconnected) => return None,
                }
            };
            match work {
                Work::Ready(done) => {
                    asked = Some(done);
                    break;
                }
                Work::Forget(id) => launch::cleanup(root, &id),
                Work::Effect(effect) => driver.emit(codex::failed(effect, failure.clone())),
            }
        }
    }
}

impl Bridge {
    pub fn spawn(app: &AppHandle, dir: &Path, state: &State) -> Option<Self> {
        let (address, cli) = app
            .try_state::<control::ControlState>()?
            .worker_endpoint()?;
        let root = dir.join("claude-workers");
        let (bridge, rx) = Self::channel(state);
        let driver = Driver::App(app.clone());
        std::thread::Builder::new()
            .name("claude-connector".into())
            .spawn(move || {
                // Final hooks are local evidence even if Claude was uninstalled.
                let _ = driver.with(|core| {
                    let agents = core
                        .state
                        .agents()
                        .filter(|a| a.kind == AgentKind::Claude && !core.state.typed(&a.id))
                        .map(|a| a.id.clone())
                        .collect::<Vec<_>>();
                    for id in agents {
                        if hooks::drain(core, &root.join(&id), &id).is_err() {
                            log::warn!("Could not restore a saved Claude event");
                        } else if core.state.agent(&id).is_ok_and(|a| !live(a)) {
                            launch::cleanup(&root, &id);
                        }
                    }
                    Ok(())
                });
                let runner = connect(&driver, &rx, &root, RETRY, || {
                    let binary = lsp::env::resolve_binary("claude").ok_or_else(|| {
                        error(
                            Code::NotInstalled,
                            "Terax cannot find Claude on this computer.",
                        )
                    })?;
                    let runner = launch::Runner {
                        root: root.clone(),
                        cli: cli.clone(),
                        binary,
                    };
                    let version = runner.version()?;
                    if !bridge_empty(&driver) {
                        publish_endpoint(&runner.root, &address).map_err(|_| unavailable())?;
                    }
                    Ok((runner, version))
                });
                let Some(runner) = runner else { return };
                runner.drive(driver, rx, &address);
            })
            .ok()?;
        Some(bridge)
    }

    fn channel(state: &State) -> (Self, mpsc::Receiver<Work>) {
        let (tx, rx) = mpsc::channel();
        let ids = state
            .agents()
            .filter(|a| live(a))
            .map(|a| a.id.clone())
            .collect();
        (
            Self {
                tx,
                ids,
                held: Default::default(),
                seen: Default::default(),
            },
            rx,
        )
    }
    pub fn prune(&mut self, state: &State) {
        let ended: Vec<_> = self
            .ids
            .iter()
            .filter(|id| !state.agent(id).is_ok_and(live))
            .cloned()
            .collect();
        for id in ended {
            self.forget(&id);
        }
        self.held.retain(|key, tx| {
            if state.has_prompt(key) {
                return true;
            }
            // Dropping a held channel would fall back to Claude's own prompt.
            let _ = tx.try_send(PromptAnswer::Deny { message: None });
            false
        });
    }
    pub(super) fn accept_request(&mut self, id: &str) -> bool {
        if self.seen.iter().any(|previous| previous == id) {
            return false;
        }
        self.seen.push_back(id.to_owned());
        if self.seen.len() > 4096 {
            self.seen.pop_front();
        }
        true
    }
    pub(super) fn adopt(&mut self, id: String) {
        self.ids.insert(id);
    }
    pub fn ready(&self, done: SyncSender<()>) -> bool {
        self.tx.send(Work::Ready(done)).is_ok()
    }
    pub fn forget(&mut self, agent: &str) {
        if self.ids.remove(agent) {
            let _ = self.tx.send(Work::Forget(agent.into()));
        }
    }
    pub fn dispatch(&mut self, effect: &Effect) -> Option<Vec<Input>> {
        let owned = match effect {
            Effect::Start { agent, .. } if agent.kind == AgentKind::Claude => {
                self.ids.insert(agent.id.clone());
                true
            }
            Effect::Send { agent, .. } | Effect::Stop(agent) => self.ids.contains(agent),
            Effect::Answer(key, answer) if key.endpoint == ENDPOINT => {
                let sent = self
                    .held
                    .remove(key)
                    .is_some_and(|tx| tx.try_send(answer.clone()).is_ok());
                return Some(if sent {
                    vec![]
                } else {
                    vec![Input::TerminalOnly(key.clone())]
                });
            }
            _ => false,
        };
        if !owned {
            return None;
        }
        Some(if self.tx.send(Work::Effect(effect.clone())).is_ok() {
            vec![]
        } else {
            vec![codex::failed(effect.clone(), unavailable())]
        })
    }
}

fn managed(state: &State, a: &OrchAgent) -> bool {
    live(a) && !state.typed(&a.id) && state.worker_hash(&a.id).is_some()
}

fn bridge_empty(driver: &Driver) -> bool {
    driver
        .read(|state| Ok(!state.agents().any(|a| managed(state, a))))
        .unwrap_or(true)
}

fn apply(core: &mut Core, input: Input) -> Result<()> {
    core.apply(input, now()).map(drop)
}

// Claude reports each event once. Unlike a saved one, it has no other copy.
fn observed(core: &mut Core, input: Input) -> Result<()> {
    core.observe(input, now())
}

fn binding(id: &str, sid: &str, phase: AgentPhase) -> Input {
    Input::Connected {
        agent: id.into(),
        session: Session {
            endpoint: ENDPOINT.into(),
            phase,
            access: None,
            native: NativeRef::Claude {
                session_id: sid.into(),
                short_id: Some(sid[..8].into()),
            },
        },
    }
}

fn session(a: &OrchAgent) -> Option<&str> {
    match a.native.as_ref()? {
        NativeRef::Claude { session_id, .. } if valid_thread_id(session_id) => Some(session_id),
        _ => None,
    }
}
