pub(crate) mod background;
#[cfg(unix)]
pub(crate) mod antigravity;
#[cfg(unix)]
pub(crate) mod claude;
#[cfg(unix)]
pub(crate) mod codex;
mod commands;
#[cfg(unix)]
pub(crate) mod door;
mod location;
pub use commands::*;

use std::collections::{BTreeMap, BTreeSet};
use std::sync::Mutex;
use std::time::{SystemTime, UNIX_EPOCH};
use tauri::{AppHandle, Manager};
use terax_orchestrator::{journal::Journal, OrchErrorCode as Code, *};
use terax_state::{Change, Entities};

#[cfg(unix)]
fn supported_version(
    product: &str,
    found: &str,
    minimum: [u32; 3],
    warn: &std::sync::Once,
) -> Result<String> {
    let parsed = found
        .split('.')
        .map(|n| n.parse::<u32>())
        .collect::<std::result::Result<Vec<_>, _>>()
        .ok()
        .and_then(|v| <[u32; 3]>::try_from(v).ok());
    if let Some(version) = parsed.filter(|v| v >= &minimum) {
        if version > minimum {
            warn.call_once(|| log::warn!("{product} {found} is newer than the tested version"));
        }
        return Ok(found.into());
    }
    let [a, b, c] = minimum;
    let mut reason = error(
        Code::VersionUnsupported,
        format!("{product} {found} is unsupported. Expected {a}.{b}.{c} or newer."),
    );
    reason.detail = Some(serde_json::json!({"version":found}));
    Err(reason)
}

const AGENTS: &str = "orchestration:agents";
const PROMPTS: &str = "orchestration:prompts";
const SUMMARY: &str = "orchestration:summary";

struct Host {
    #[cfg(unix)]
    claude: Option<claude::Bridge>,
    #[cfg(unix)]
    worker: Option<codex::Sender>,
    #[cfg(unix)]
    antigravity: Option<antigravity::Sender>,
    #[cfg(unix)]
    antigravity_agents: BTreeSet<AgentId>,
    #[cfg(debug_assertions)]
    fake: Option<fake::Fake>,
}

impl Connector for Host {
    fn statuses(&self) -> Vec<ConnectorStatus> {
        #[cfg(debug_assertions)]
        if let Some(fake) = &self.fake {
            return fake.statuses();
        }
        [AgentKind::Claude, AgentKind::Codex, AgentKind::Antigravity]
            .map(|kind| ConnectorStatus {
                kind,
                available: false,
                version: None,
                reason: Some(if kind == AgentKind::Codex && cfg!(unix) {
                    error(Code::ConnectorDown, "Connecting to the Codex daemon")
                } else if kind == AgentKind::Antigravity && cfg!(unix) {
                    error(Code::ConnectorDown, "Checking Antigravity CLI (agy acp)")
                } else {
                    error(Code::NotInstalled, "Connector unavailable")
                }),
            })
            .into()
    }
    fn execute(&mut self, _effect: Effect) -> Vec<Input> {
        #[cfg(debug_assertions)]
        if let Some(fake) = &mut self.fake {
            return fake.execute(_effect);
        }
        #[cfg(unix)]
        if let Some(signals) = self.claude.as_mut().and_then(|b| b.dispatch(&_effect)) {
            return signals;
        }
        #[cfg(unix)]
        {
            let for_agy = match &_effect {
                Effect::Start { agent, .. } if agent.kind == AgentKind::Antigravity => {
                    self.antigravity_agents.insert(agent.id.clone());
                    true
                }
                Effect::Send { agent, .. } | Effect::Stop(agent) => {
                    self.antigravity_agents.contains(agent)
                }
                Effect::Answer(key, _) => key.endpoint == "agy:acp",
                _ => false,
            };
            if for_agy {
                if let Some(agy) = &self.antigravity {
                    if let Err(failure) = agy.send(antigravity::Work::Effect(_effect)) {
                        let antigravity::Work::Effect(effect) = failure.0;
                        return vec![antigravity::failed(
                            effect,
                            error(Code::ConnectorDown, "Antigravity worker closed"),
                        )];
                    }
                    return vec![];
                }
                return vec![antigravity::failed(
                    _effect,
                    error(Code::NotInstalled, "Antigravity connector unavailable"),
                )];
            }
            if let Some(worker) = &self.worker {
                if let Err(failure) = worker.send(codex::Work::Effect(_effect)) {
                    if let codex::Work::Effect(effect) = failure.0 {
                        return vec![codex::failed(
                            effect,
                            error(Code::ConnectorDown, "Codex worker closed"),
                        )];
                    }
                }
            }
        }
        vec![]
    }
    fn reconcile(&mut self, _endpoint: &str) -> Result<Vec<Session>> {
        #[cfg(debug_assertions)]
        if let Some(fake) = &mut self.fake {
            return fake.reconcile(_endpoint);
        }
        Err(error(Code::ConnectorDown, "Connector unavailable"))
    }
}

#[derive(Default)]
pub struct Service(
    Mutex<Option<Runtime>>,
    Mutex<BTreeSet<String>>,
    std::sync::atomic::AtomicBool,
    #[cfg(unix)] Mutex<background::Consents>,
    #[cfg(unix)] door::Waiters,
);

impl Service {
    pub(crate) fn leaving(&self) {
        self.2.store(true, std::sync::atomic::Ordering::Release);
        #[cfg(unix)]
        self.4.clear();
    }
    pub(crate) fn destroyed(&self, label: &str) {
        if label == "main" {
            self.leaving()
        }
    }
    pub(super) fn quitting(&self) -> bool {
        self.2.load(std::sync::atomic::Ordering::Acquire)
    }
}

struct Runtime {
    engine: Engine<Journal, Host>,
    agents: BTreeMap<String, OrchAgent>,
    workers: Option<WorkerSessions>,
    titles: BTreeMap<String, String>,
    prompts: BTreeMap<String, OrchPrompt>,
    deadline: Option<u64>,
    retrying: bool,
    #[cfg(debug_assertions)]
    ticking: bool,
}

fn now() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_millis() as u64
}

fn entities<T: serde::Serialize + PartialEq>(
    old: &mut BTreeMap<String, T>,
    new: BTreeMap<String, T>,
) -> Change {
    let upsert = new
        .iter()
        .filter(|(k, v)| old.get(*k) != Some(*v))
        .map(|(k, v)| (k.clone(), serde_json::json!(v)))
        .collect();
    let remove: BTreeSet<_> = old
        .keys()
        .filter(|k| !new.contains_key(*k))
        .cloned()
        .collect();
    *old = new;
    Change::Entities(Entities { upsert, remove })
}

fn sidebar_entities(
    state: &State,
    old: &mut BTreeMap<String, OrchAgent>,
    new: BTreeMap<String, OrchAgent>,
) -> Change {
    // The terminal owns an unlinked Codex row. Only the presentation gets
    // its provider key. The engine and attention ledger keep the agent ID.
    let mut delta = Entities::default();
    for (id, agent) in &new {
        let parent = agent.parent.as_ref();
        if old.get(id) == Some(agent)
            && !parent.is_some_and(|p| old.contains_key(p) != new.contains_key(p))
        {
            continue;
        }
        let mut row = serde_json::json!(agent);
        // A provider can report idle after reconnect without returning the
        // current turn. Keep the older answer in history, not on this turn.
        if agent.phase == AgentPhase::Idle
            && agent.observed == Observed::Live
            && agent
                .last_result
                .as_ref()
                .is_some_and(|r| state.turn(id) != Some(r.turn))
        {
            row["lastResult"] = serde_json::Value::Null;
        }
        // The journal keeps no phase, so after a restart every open worker is
        // starting. Its turn tells the finished ones from those cut off.
        if agent.observed != Observed::Live
            && matches!(agent.phase, AgentPhase::Starting | AgentPhase::Idle)
        {
            let last = agent.last_result.as_ref();
            let done = last.filter(|r| state.turn(id) == Some(r.turn));
            row["phase"] =
                serde_json::json!(done.map_or(AgentPhase::Starting, |_| AgentPhase::Idle));
            if let Some(result) = done {
                row["phaseSince"] = result.at.into();
            }
        }
        if let Some(parent) = parent.filter(|p| !new.contains_key(*p) && state.typed(p)) {
            if let Some(NativeRef::Codex { thread_id }) =
                state.agent(parent).ok().and_then(|a| a.native.as_ref())
            {
                row["parent"] = serde_json::json!(format!("codex:{thread_id}"));
            }
        }
        delta.upsert.insert(id.clone(), row);
    }
    delta
        .remove
        .extend(old.keys().filter(|id| !new.contains_key(*id)).cloned());
    *old = new;
    Change::Entities(delta)
}

impl Runtime {
    fn open(app: &AppHandle) -> Result<Self> {
        let dir = app
            .path()
            .app_data_dir()
            .map_err(|e| error(Code::Internal, e.to_string()))?;
        #[cfg(debug_assertions)]
        let fake =
            (std::env::var("TERAX_ORCH_FAKE").as_deref() == Ok("1")).then(fake::Fake::default);
        let path = dir.join("orchestration.json");
        #[cfg(debug_assertions)]
        let path = if fake.is_some() {
            dir.join("orchestration-fake.json")
        } else {
            path
        };
        let host = Host {
            #[cfg(unix)]
            worker: None,
            #[cfg(unix)]
            claude: None,
            #[cfg(unix)]
            antigravity: None,
            #[cfg(unix)]
            antigravity_agents: BTreeSet::new(),
            #[cfg(debug_assertions)]
            fake,
        };
        let mut engine = Engine::open(Journal(path), host, Limits::default(), now())?;
        if let Some(kept) = engine.state.set_aside.take() {
            super::notices::kept("agents", &kept);
        }
        #[cfg(debug_assertions)]
        let real = engine.connector.fake.is_none();
        #[cfg(not(debug_assertions))]
        let real = true;
        if real {
            engine.state.batch_wakes = true;
            #[cfg(unix)]
            {
                engine.connector.claude = claude::Bridge::spawn(app, &dir, &engine.state);
                engine.connector.worker = Some(codex::launch(app.clone(), &engine.state)?);
                engine.connector.antigravity = antigravity::launch(app.clone()).ok();
            }
        } else if let Err(e) = engine.reconcile(now()) {
            log::warn!("{}", e.message);
        }
        Ok(Self {
            engine,
            agents: BTreeMap::new(),
            workers: None,
            titles: BTreeMap::new(),
            prompts: BTreeMap::new(),
            deadline: None,
            retrying: false,
            #[cfg(debug_assertions)]
            ticking: false,
        })
    }

    #[cfg(unix)]
    fn demand(&self, app: &AppHandle) {
        if let Some(worker) = &self.engine.connector.worker {
            let service = app.state::<Service>();
            let topics = service
                .1
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner);
            // The attention snapshot alone must not arm a background reconnect timer.
            let demanded = topics.iter().any(|topic| topic != super::attention::TOPIC);
            let _ = worker.send(codex::Work::Demand(demanded));
        }
    }

    fn publish(&mut self, stream: &super::state_stream::StateStream) {
        let state = &self.engine.state;
        #[cfg(unix)]
        if let Some(b) = &mut self.engine.connector.claude {
            b.prune(state);
        }
        #[cfg(unix)]
        self.engine.connector.antigravity_agents.retain(|id| {
            state.agent(id).is_ok_and(|agent| {
                !matches!(
                    agent.phase,
                    AgentPhase::Stopped | AgentPhase::Failed | AgentPhase::Lost
                )
            })
        });
        let agents = state
            .sidebar_agents()
            .map(|a| {
                let mut view = a.clone();
                if view.parent.is_some() && view.access.is_none() && !state.reader_only(&a.id) {
                    view.access = state.launch_access(&a.id);
                }
                if let Some(name) = self.titles.get(&a.id) {
                    view.name = name.clone();
                }
                (a.id.clone(), view)
            })
            .collect();
        if self.agents != agents || self.workers.as_ref() != Some(state.worker_sessions()) {
            self.workers = Some(state.worker_sessions().clone());
            stream.found.wake();
        }
        let prompts = state.prompts().map(|p| (p.id.clone(), p.clone())).collect();
        stream.attention_update(|l| {
            l.managed(state, &self.agents, &agents, &self.prompts, &prompts, now())
        });
        stream.turns.workers(agents.values());
        stream.publish_batch([
            (AGENTS, sidebar_entities(state, &mut self.agents, agents)),
            (PROMPTS, entities(&mut self.prompts, prompts)),
            (SUMMARY, Change::Replace(serde_json::json!(state.summary()))),
        ]);
    }

    #[cfg(debug_assertions)]
    fn schedule(&mut self, app: &AppHandle) {
        if !self.ticking
            && self
                .engine
                .connector
                .fake
                .as_ref()
                .is_some_and(fake::Fake::pending)
        {
            self.ticking = true;
            let app = app.clone();
            tauri::async_runtime::spawn(async move {
                tokio::time::sleep(std::time::Duration::from_secs(2)).await;
                tauri::async_runtime::spawn_blocking(move || {
                    if let Err(e) = run(&app, |runtime| {
                        runtime.ticking = false;
                        let due = runtime.engine.connector.fake.as_mut().unwrap().tick();
                        for signal in due {
                            if let Err(e) = runtime.engine.apply(signal, now()) {
                                log::warn!("{}", e.message)
                            }
                        }
                        Ok(())
                    }) {
                        log::error!("{}", e.message)
                    }
                })
                .await
                .ok();
            });
        }
    }

    #[cfg(debug_assertions)]
    fn demo(&mut self, loc: Location) -> Result<()> {
        if self.engine.connector.fake.is_none()
            || self
                .engine
                .state
                .agents()
                .any(|a| a.phase == AgentPhase::Starting)
        {
            return Ok(());
        }

        let mut parent = None;
        for (kind, name, prompt) in [
            (AgentKind::Claude, "Review changes", "review"),
            (AgentKind::Codex, "Run tests", "approve"),
            (AgentKind::Claude, "Choose coverage", "ask"),
            (AgentKind::Codex, "Check types", "finish"),
            (AgentKind::Claude, "Build preview", "fail"),
        ] {
            let request = OrchRequest::Start(StartRequest {
                kind,
                name: name.into(),
                prompt: prompt.into(),
                model: None,
                effort: None,
                workspace: Workspace::Project,
                access: None,
                parent: parent.clone(),
            });
            if let Reply::Ready(OrchResponse::Started { agent }) = self.engine.apply(
                Input::Request {
                    caller: Caller::Person,
                    request,
                    location: Some(loc.clone()),
                },
                now(),
            )? {
                if parent.is_none() {
                    parent = Some(agent.id);
                    for signal in self.engine.connector.fake.as_mut().unwrap().tick() {
                        self.engine.apply(signal, now())?;
                    }
                }
            }
        }
        Ok(())
    }
}

pub(super) fn session_titles(
    app: &AppHandle,
    mut resolve: impl FnMut(&OrchAgent, Option<String>) -> Option<String>,
) -> Option<WorkerSessions> {
    let service = app.state::<Service>();
    let mut slot = service.0.lock().ok()?;
    let runtime = slot.as_mut()?;
    let mut titles = BTreeMap::new();
    for agent in runtime.engine.state.sidebar_agents() {
        let key = session_of(agent);
        if let Some(name) = resolve(agent, key) {
            titles.insert(agent.id.clone(), name);
        }
    }
    if runtime.titles != titles {
        runtime.titles = titles;
        runtime.publish(&app.state::<super::state_stream::StateStream>());
    }
    Some(runtime.engine.state.worker_sessions().clone())
}

/// Read the engine only if it is open. Quitting must not start it.
fn peek<T: Default>(app: &AppHandle, read: impl FnOnce(&Runtime) -> T) -> T {
    app.state::<Service>()
        .0
        .lock()
        .ok()
        .and_then(|slot| slot.as_ref().map(read))
        .unwrap_or_default()
}

/// Panes that only show an agent which lives in its own service.
pub(super) fn attached_panes(app: &AppHandle) -> std::collections::HashSet<u32> {
    peek(app, |rt| {
        let agents = rt.engine.state.agents();
        agents
            .filter(|a| a.observed == Observed::Live && !ended(a.phase))
            .filter(|a| match &a.native {
                Some(NativeRef::Codex { .. } | NativeRef::Antigravity { .. }) => true,
                Some(NativeRef::Claude { short_id, .. }) => short_id.is_some(),
                None => false,
            })
            .filter_map(|a| match a.surface {
                Surface::Pane { leaf_id, .. } => Some(leaf_id),
                _ => None,
            })
            .collect()
    })
}

pub(super) fn unsaved(app: &AppHandle) -> bool {
    peek(app, |rt| rt.engine.unsaved())
}

/// None when Terax cannot tell. The caller must then offer nothing.
pub(super) fn is_worker(app: &AppHandle, key: &str) -> Option<bool> {
    run(app, |rt| {
        Ok(rt.engine.state.worker_sessions().contains(key, now()))
    })
    .ok()
    .map(|worker| {
        worker
            || key
                .split_once(':')
                .is_some_and(|(_, id)| owns_session(app, id))
    })
}

pub(super) fn ended(phase: AgentPhase) -> bool {
    matches!(
        phase,
        AgentPhase::Stopped | AgentPhase::Failed | AgentPhase::Lost
    )
}

fn session_of(agent: &OrchAgent) -> Option<String> {
    match &agent.native {
        Some(NativeRef::Codex { thread_id }) => Some(format!("codex:{thread_id}")),
        Some(NativeRef::Claude { session_id, .. }) => Some(format!("claude:{session_id}")),
        Some(NativeRef::Antigravity { session_id }) => Some(format!("agy:{session_id}")),
        None => None,
    }
}

/// Continue an ended agent that the person started: in its old terminal when
/// that is still there, in a new tab otherwise.
#[tauri::command]
#[specta::specta]
pub(crate) async fn orch_continue(
    webview: tauri::Webview,
    agent: String,
) -> std::result::Result<u32, String> {
    const GONE: &str = "Terax cannot find this session any more.";
    if webview.label() != "main" {
        return Err(GONE.into());
    }
    let app = webview.app_handle().clone();
    super::fs::blocking(move || {
        let key = run(&app, |rt| {
            let state = &rt.engine.state;
            let a = state.agent(&agent)?;
            let own = state.typed(&agent) && a.parent.is_none();
            Ok(session_of(a).filter(|_| own && ended(a.phase)))
        })
        .map_err(|e| e.message)?
        .ok_or("Only an ended session of your own can continue here.")?;
        if let Some(tab) = super::workspace_state::want_ended(&app, &key) {
            return Ok(tab);
        }
        let (_, cwd) = super::found::returned::launch(&app, &key).map_err(|_| GONE)?;
        super::workspace_state::open_agent_tab(&app, format!("found:own:{key}"), cwd)
    })
    .await
}

pub(super) fn owns_session(app: &AppHandle, session: &str) -> bool {
    let Some(service) = app.try_state::<Service>() else {
        return false;
    };
    let Ok(slot) = service.0.lock() else {
        return true;
    };
    slot.as_ref().is_some_and(|r| {
        r.engine.state.agents().any(|a| {
            !r.engine.state.typed(&a.id)
                && match &a.native {
                    Some(NativeRef::Codex { thread_id }) => thread_id == session,
                    Some(NativeRef::Claude { session_id, .. }) => session_id == session,
                    _ => false,
                }
        })
    })
}

fn run<T>(app: &AppHandle, action: impl FnOnce(&mut Runtime) -> Result<T>) -> Result<T> {
    let service = app.state::<Service>();
    let mut slot = service
        .0
        .lock()
        .map_err(|_| error(Code::Internal, "Orchestration unavailable"))?;
    if slot.is_none() {
        *slot = Some(Runtime::open(app)?);
    }
    let runtime = slot.as_mut().unwrap();
    let result = action(runtime);
    if runtime.engine.state.schedule_flush() {
        schedule_results(app);
    }
    let unsaved = runtime.engine.unsaved();
    super::notices::unsaved("agents", unsaved);
    if unsaved && !runtime.retrying {
        runtime.retrying = true;
        schedule_save(app);
    }
    #[cfg(unix)]
    service.4.notify(&runtime.engine.state);
    if let Some(at) = runtime.engine.state.next_deadline() {
        if runtime.deadline.is_none_or(|old| at < old) {
            runtime.deadline = Some(at);
            schedule_deadline(app, at);
        }
    }
    runtime.publish(&app.state::<super::state_stream::StateStream>());
    #[cfg(debug_assertions)]
    runtime.schedule(app);
    result
}

pub(super) fn subscribe(app: &AppHandle, topic: &str, subscribed: bool) -> bool {
    if !matches!(topic, AGENTS | PROMPTS | SUMMARY | super::attention::TOPIC) {
        return false;
    }
    let service = app.state::<Service>();
    {
        let mut topics = service
            .1
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        if subscribed {
            topics.insert(topic.into());
        } else {
            topics.remove(topic);
        }
    }
    #[cfg(unix)]
    if !subscribed {
        if let Some(runtime) = service
            .0
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .as_ref()
        {
            runtime.demand(app);
        }
    }
    if subscribed {
        let app = app.clone();
        tauri::async_runtime::spawn_blocking(move || {
            if let Err(e) = run(&app, |_runtime| {
                #[cfg(unix)]
                _runtime.demand(&app);
                #[cfg(debug_assertions)]
                if _runtime.engine.connector.fake.is_some() && _runtime.agents.is_empty() {
                    let path =
                        super::workspace_state::active_local_root(&app).unwrap_or_else(|| {
                            super::fs::to_canon(super::workspace::resolve_launch_dir())
                        });
                    _runtime.demo(location::resolve(&app, &Workspace::Cwd { path })?)?;
                }
                Ok(())
            }) {
                log::error!("{}", e.message)
            }
        });
    }
    true
}

#[cfg(all(test, debug_assertions))]
#[test]
fn idle_after_disconnect_does_not_present_the_previous_turn_as_completed() {
    let mut s = State::default();
    s.connectors.push(ConnectorStatus {
        kind: AgentKind::Claude,
        available: true,
        reason: None,
        version: None,
    });
    let mcp::Call::Request(request) = mcp::parse(
        "agent_start",
        serde_json::json!({"kind":"claude","name":"Rate check","task":"Check rates"}),
        "/demo",
    )
    .unwrap() else {
        panic!()
    };
    let start = s
        .reduce(
            Input::Request {
                caller: Caller::Person,
                request,
                location: Some(Location {
                    cwd: "/demo".into(),
                    project: "/demo".into(),
                    task_id: None,
                }),
            },
            1,
        )
        .unwrap();
    let OrchResponse::Started { agent } = start.response else {
        panic!()
    };
    let id = agent.id;
    let bind = |phase| Input::Connected {
        agent: id.clone(),
        session: Session {
            native: NativeRef::Claude {
                session_id: "session".into(),
                short_id: None,
            },
            endpoint: "test".into(),
            phase,
            access: None,
        },
    };
    s = start.state;
    let mut previous = BTreeMap::new();
    for (i, (input, shown)) in [
        (bind(AgentPhase::Working), false),
        (
            Input::Finished {
                agent: id.clone(),
                status: TurnStatus::Completed,
                text: "first result".into(),
                continued: false,
            },
            true,
        ),
        (Input::Working(id.clone()), true),
        (
            Input::Disconnected {
                endpoint: "test".into(),
                reason: "test".into(),
            },
            true,
        ),
        (bind(AgentPhase::Idle), false),
    ]
    .into_iter()
    .enumerate()
    {
        s = s.reduce(input, i as u64 + 2).unwrap().state;
        let next = s
            .sidebar_agents()
            .map(|a| (a.id.clone(), a.clone()))
            .collect();
        let Change::Entities(delta) = sidebar_entities(&s, &mut previous, next) else {
            panic!()
        };
        assert_eq!(
            delta.upsert[&id]["lastResult"].is_object(),
            shown,
            "transition {i}"
        );
    }
    assert_eq!(s.turn(&id), Some(2));
    assert_eq!(s.agent(&id).unwrap().last_result.as_ref().unwrap().turn, 1);

    // After a restart every open worker is starting and out of reach.
    let mut agent = s.agent(&id).unwrap().clone();
    agent.phase = AgentPhase::Starting;
    agent.observed = Observed::Stale {
        since: 9,
        reason: "test".into(),
    };
    let mut phase = |turn| {
        agent.last_result.as_mut().unwrap().turn = turn;
        let new = BTreeMap::from([(id.clone(), agent.clone())]);
        let Change::Entities(delta) = sidebar_entities(&s, &mut BTreeMap::new(), new) else {
            panic!()
        };
        delta.upsert[&id]["phase"].clone()
    };
    assert_eq!(phase(1), "starting", "cut off in its second turn");
    assert_eq!(phase(2), "idle", "its last turn had finished");
}

#[cfg(all(test, debug_assertions))]
#[test]
fn sidebar_worker_follows_the_verified_codex_session_across_pane_links() {
    let mut state = State::default();
    state.connectors.push(ConnectorStatus {
        kind: AgentKind::Claude,
        available: true,
        reason: None,
        version: None,
    });
    let location = Location {
        project: "/demo".into(),
        cwd: "/demo".into(),
        task_id: None,
    };
    let adopt = |surface| Input::Adopt {
        session: Session {
            endpoint: "codex:user".into(),
            native: NativeRef::Codex {
                thread_id: "thread".into(),
            },
            phase: AgentPhase::Working,
            access: Some(AccessProfile {
                fs: FsAccess::ReadOnly,
                network: false,
                approvals: ApprovalMode::Ask,
            }),
        },
        surface,
        location: location.clone(),
        mode: LeadMode::CodexReader,
    };
    let adopted = state.reduce(adopt(Surface::Headless), 1).unwrap();
    let OrchResponse::Started { agent: lead } = adopted.response else {
        panic!()
    };
    let mcp::Call::Request(request)=mcp::parse("agent_start",serde_json::json!({"kind":"claude","name":"Rate check","task":"Check rates","read_only":true}),"/demo").unwrap() else {panic!()};
    let start = adopted
        .state
        .reduce(
            Input::Request {
                caller: Caller::Agent {
                    id: lead.id.clone(),
                },
                request,
                location: Some(location.clone()),
            },
            2,
        )
        .unwrap();
    let OrchResponse::Started { agent: child } = start.response else {
        panic!()
    };
    state = start.state;
    let mut previous = BTreeMap::new();
    let mut check = |s: &State, parent: &str| {
        let next = s
            .sidebar_agents()
            .map(|a| (a.id.clone(), a.clone()))
            .collect();
        let Change::Entities(delta) = sidebar_entities(s, &mut previous, next) else {
            panic!()
        };
        assert_eq!(delta.upsert[&child.id]["parent"], parent);
        assert_eq!(
            previous[&child.id].parent.as_deref(),
            Some(lead.id.as_str())
        );
    };
    check(&state, "codex:thread");
    let pane = Surface::Pane {
        window: "main".into(),
        tab_id: 1,
        leaf_id: 1,
        pty_id: 1,
    };
    state = state.reduce(adopt(pane), 3).unwrap().state;
    check(&state, &lead.id);
    state = state.reduce(adopt(Surface::Headless), 4).unwrap().state;
    check(&state, "codex:thread");
}

#[cfg(all(test, debug_assertions))]
#[test]
fn demo_publishes_all_three_topics_and_prompt_removals() {
    use crate::modules::state_stream::StateStream;
    let dir = tempfile::tempdir().unwrap();
    let host = Host {
        #[cfg(unix)]
        worker: None,
        #[cfg(unix)]
        claude: None,
        #[cfg(unix)]
        antigravity: None,
        #[cfg(unix)]
        antigravity_agents: BTreeSet::new(),
        fake: Some(fake::Fake::default()),
    };
    let mut runtime = Runtime {
        engine: Engine::open(
            Journal(dir.path().join("demo")),
            host,
            Limits::default(),
            now(),
        )
        .unwrap(),
        agents: BTreeMap::new(),
        workers: None,
        titles: BTreeMap::new(),
        prompts: BTreeMap::new(),
        ticking: false,
        deadline: None,
        retrying: false,
    };
    let stream = StateStream::default();
    let hub = stream.test_hub();
    hub.open_window("test");
    for topic in [AGENTS, PROMPTS, SUMMARY] {
        hub.set_subscribed("test", topic.into(), true).unwrap();
    }
    let poll = |rev| hub.begin_poll("test", rev).unwrap().timeout().unwrap();
    runtime
        .demo(Location {
            project: "/demo".into(),
            cwd: "/demo".into(),
            task_id: None,
        })
        .unwrap();
    runtime.publish(&stream);
    let initial = poll(0);
    assert_eq!(initial.frames.len(), 3);
    assert_eq!(runtime.agents.len(), 5);
    assert_eq!(
        runtime
            .agents
            .values()
            .filter(|a| a.phase == AgentPhase::Starting)
            .count(),
        4
    );
    for _ in 0..3 {
        for signal in runtime.engine.connector.fake.as_mut().unwrap().tick() {
            runtime.engine.apply(signal, now()).unwrap();
        }
        runtime.publish(&stream);
    }
    let changes = poll(initial.rev);
    assert!(changes.frames.iter().any(|f| f.topic == SUMMARY
        && matches!(&f.change,Change::Replace(v) if v["needsYou"].as_array().unwrap().len()==2)));
    assert_eq!(runtime.prompts.len(), 2);
    assert!(runtime
        .agents
        .values()
        .any(|a| a.phase == AgentPhase::Failed));
    let prompt = runtime
        .prompts
        .values()
        .find(|p| p.choices.contains(&PromptChoice::Allow))
        .unwrap()
        .id
        .clone();
    runtime
        .engine
        .apply(
            Input::Request {
                caller: Caller::Person,
                request: OrchRequest::AnswerPrompt {
                    prompt: prompt.clone(),
                    answer: PromptAnswer::Allow,
                },
                location: None,
            },
            now(),
        )
        .unwrap();
    runtime.publish(&stream);
    assert!(poll(changes.rev).frames.iter().any(|f| f.topic == PROMPTS
        && matches!(&f.change,Change::Entities(e) if e.remove.contains(&prompt))));
}

pub(super) fn resume(
    app: &AppHandle,
    agent: String,
) -> std::result::Result<(Vec<String>, String), String> {
    if let Some(key) = agent.strip_prefix("found:") {
        return super::found::launch(app, key);
    }
    let reply = run(app, |runtime| {
        runtime.engine.apply(
            Input::Request {
                caller: Caller::Person,
                request: OrchRequest::OpenTerminal { agent },
                location: None,
            },
            now(),
        )
    })
    .and_then(Reply::receive)
    .map_err(|e| e.message)?;
    let OrchResponse::Opened { argv, cwd } = reply else {
        return Err("Missing terminal command".into());
    };
    location::resolve(app, &Workspace::Cwd { path: cwd.clone() }).map_err(|e| e.message)?;
    Ok((argv, cwd))
}

pub(super) fn surface(app: &AppHandle, agent: &str, pty_id: u32, pane: Option<(u32, u32)>) {
    if agent.starts_with("found:") {
        return;
    }
    let _ = run(app, |runtime| {
        let surface = match pane {
            Some((tab_id, leaf_id)) => Surface::Pane {
                window: "main".into(),
                tab_id,
                leaf_id,
                pty_id,
            },
            None if matches!(runtime.engine.state.agent(agent)?.surface, Surface::Pane{pty_id:id,..} if id==pty_id) => {
                Surface::Headless
            }
            None => return Ok(()),
        };
        runtime.engine.apply(
            Input::Surface {
                agent: agent.into(),
                surface,
            },
            now(),
        )?;
        Ok(())
    });
}

fn schedule_save(app: &AppHandle) {
    let app = app.clone();
    tauri::async_runtime::spawn(async move {
        tokio::time::sleep(std::time::Duration::from_secs(5)).await;
        tauri::async_runtime::spawn_blocking(move || {
            let _ = run(&app, |rt| {
                rt.retrying = false;
                rt.engine.retry_save();
                Ok(())
            });
        })
        .await
        .ok();
    });
}

fn schedule_results(app: &AppHandle) {
    let app = app.clone();
    tauri::async_runtime::spawn(async move {
        tokio::time::sleep(std::time::Duration::from_millis(100)).await;
        tauri::async_runtime::spawn_blocking(move || {
            if let Err(e) = run(&app, |rt| {
                rt.engine.apply(Input::FlushResults, now()).map(drop)
            }) {
                log::warn!("Could not flush agent results ({:?})", e.code);
            }
        })
        .await
        .ok();
    });
}

fn schedule_deadline(app: &AppHandle, at: u64) {
    let app = app.clone();
    tauri::async_runtime::spawn(async move {
        tokio::time::sleep(std::time::Duration::from_millis(
            at.saturating_sub(now()).max(100),
        ))
        .await;
        tauri::async_runtime::spawn_blocking(move || {
            if app.state::<Service>().quitting() {
                return;
            }
            if let Err(e) = run(&app, |rt| {
                if rt.deadline == Some(at) {
                    rt.deadline = None;
                    rt.engine.apply(Input::CheckDeadlines, now())?;
                }
                Ok(())
            }) {
                log::warn!("Could not process agent deadlines ({:?})", e.code);
            }
        });
    });
}
