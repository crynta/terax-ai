mod daemon;
mod protocol;
#[cfg(test)]
mod tests;
mod thread;
pub(crate) mod transport;

use super::*;
use serde_json::{json, Value};
use std::time::Duration;
use thread::Thread;
use tokio::sync::mpsc::{self, UnboundedReceiver, UnboundedSender};
use transport::{Connection, Endpoint};

const ENDPOINT: &str = "codex:user";
type Emit = dyn Fn(Input) -> bool + Send + Sync;

#[derive(Debug)]
pub(super) struct VerifiedLead {
    pub session: Session,
    pub turn: Option<String>,
    pub mode: LeadMode,
}

pub(super) enum Work {
    Directory(String, Response<String>),
    Verify(join::Call, String, Response<VerifiedLead>),
    Models(Response<Vec<Model>>),
    ResumeLead(String, String, Response<VerifiedLead>),
    Recheck(String, Response<()>),
    Adopt(Box<OrchAgent>, Option<String>),
    Effect(Effect),
    Demand(bool),
    Forget(String),
    Probe(Response<()>),
}

pub(super) type Sender = UnboundedSender<Work>;

fn down() -> OrchError {
    error(
        Code::ConnectorDown,
        "Connection to the Codex daemon was lost",
    )
}

pub(super) fn failed(effect: Effect, error: OrchError) -> Input {
    match effect {
        Effect::Start { agent, .. } => Input::Ended {
            agent: agent.id,
            error: Some(error),
        },
        Effect::Stop(agent) => Input::StopFailed { agent, error },
        Effect::Send { agent, message, .. } => Input::SendFailed {
            agent,
            message,
            error,
        },
        Effect::Answer(key, _) => Input::AnswerFailed { key, error },
    }
}

pub(super) fn launch(app: AppHandle, state: &State) -> Result<Sender> {
    let launch = app
        .try_state::<crate::modules::control::ControlState>()
        .and_then(|s| s.worker_endpoint())
        .and_then(|(address, cli)| {
            let root = app.path().app_data_dir().ok()?.join("claude-workers");
            claude::publish_endpoint(&root, &address).ok()?;
            Some((root, cli))
        });
    let mut threads = BTreeMap::new();
    for agent in state
        .agents()
        .filter(|a| !state.typed(&a.id) && matches!(a.observed, Observed::Stale { .. }))
    {
        if let Some(NativeRef::Codex { thread_id }) = &agent.native {
            if valid_thread_id(thread_id) {
                let mut thread = Thread::new(
                    agent,
                    thread_id.clone(),
                    state.last_native_turn(&agent.id).map(str::to_owned),
                );
                if thread.worker {
                    thread.access = thread
                        .access
                        .zip(state.launch_access(&agent.id))
                        .map(|(reported, stored)| cap_access(reported, stored, false));
                }
                threads.insert(thread_id.clone(), thread);
            }
        }
    }
    let (tx, rx) = mpsc::unbounded_channel();
    let runtime = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .map_err(|_| down())?;
    std::thread::Builder::new()
        .name("orchestration".into())
        .spawn(move || {
            let handle = app.clone();
            let emit = move |input: Input| {
                run(&handle, |r| {
                    if handle.state::<Service>().quitting() {
                        let ending = match &input {
                            Input::Ended { agent, .. } => Some(agent),
                            Input::Connected { agent, session }
                                if matches!(
                                    session.phase,
                                    AgentPhase::Failed | AgentPhase::Lost | AgentPhase::Stopped
                                ) =>
                            {
                                Some(agent)
                            }
                            _ => None,
                        };
                        if ending.is_some_and(|id| r.engine.state.typed(id)) {
                            return Ok(false);
                        }
                    }
                    let binding = match &input {
                        Input::Connected { agent, .. } => Some(agent.clone()),
                        _ => None,
                    };
                    if binding.is_some() {
                        r.engine.apply(input, now())?;
                    } else {
                        r.engine.observe(input, now())?;
                    }
                    Ok(binding.is_none_or(|id| {
                        r.engine.state.agent(&id).is_ok_and(|a| {
                            a.observed == Observed::Live
                                && !matches!(
                                    a.phase,
                                    AgentPhase::Stopping
                                        | AgentPhase::Failed
                                        | AgentPhase::Stopped
                                        | AgentPhase::Lost
                                )
                        })
                    }))
                })
                .unwrap_or_else(|e| {
                    log::warn!("Codex event rejected ({:?})", e.code);
                    false
                })
            };
            let report = move |outcome: Result<String>| {
                let _ = run(&app, |r| {
                    let status = ConnectorStatus {
                        kind: AgentKind::Codex,
                        available: outcome.is_ok(),
                        version: match &outcome {
                            Ok(version) => Some(version.clone()),
                            Err(e) => e
                                .detail
                                .as_ref()
                                .and_then(|d| d["version"].as_str())
                                .map(str::to_owned),
                        },
                        reason: outcome.err(),
                    };
                    if let Some(s) = r
                        .engine
                        .state
                        .connectors
                        .iter_mut()
                        .find(|s| s.kind == AgentKind::Codex)
                    {
                        *s = status;
                    }
                    Ok(())
                });
            };
            runtime.block_on(
                Worker {
                    launch,
                    threads,
                    rx,
                    demand: false,
                    emit: Box::new(emit),
                    report: Box::new(report),
                }
                .drive(Endpoint::UserDaemon),
            );
        })
        .map_err(|_| down())?;
    Ok(tx)
}

type Response<T> = std::sync::mpsc::SyncSender<Result<T>>;
#[derive(Clone, Debug)]
pub(super) struct Model {
    pub id: String,
    pub efforts: Vec<String>,
    pub default: bool,
}
#[derive(Default)]
struct Catalog {
    cached: Option<(std::time::Instant, Vec<Model>)>,
}
impl Catalog {
    async fn list(&mut self, conn: &mut Connection) -> Result<Vec<Model>> {
        if let Some((at, m)) = &self.cached {
            if at.elapsed() < Duration::from_secs(300) {
                return Ok(m.clone());
            }
        }
        let mut models = vec![];
        let mut cursor = Value::Null;
        for _ in 0..32 {
            let page = conn.rpc("model/list", json!({"cursor":cursor})).await?;
            for m in page["data"].as_array().ok_or_else(down)? {
                let Some(id) = m["model"].as_str() else {
                    continue;
                };
                let efforts = m["supportedReasoningEfforts"]
                    .as_array()
                    .into_iter()
                    .flatten()
                    .filter_map(|e| e["reasoningEffort"].as_str().map(str::to_owned))
                    .collect();
                models.push(Model {
                    id: id.into(),
                    efforts,
                    default: m["isDefault"] == true,
                });
            }
            cursor = page["nextCursor"].clone();
            if cursor.is_null() {
                break;
            }
        }
        if models.is_empty() || !cursor.is_null() {
            return Err(down());
        }
        self.cached = Some((std::time::Instant::now(), models.clone()));
        Ok(models)
    }
}
struct Worker {
    launch: Option<(std::path::PathBuf, std::path::PathBuf)>,
    threads: BTreeMap<String, Thread>,
    rx: UnboundedReceiver<Work>,
    demand: bool,
    emit: Box<Emit>,
    report: Box<dyn Fn(Result<String>) + Send>,
}

impl Worker {
    fn forget(&mut self, agent: &str) {
        if let Some((root, _)) = &self.launch {
            if self.threads.values().any(|t| t.agent == agent) {
                claude::launch::cleanup(root, agent);
            }
        }
        self.threads.retain(|_, t| t.agent != agent);
    }

    async fn drive(mut self, endpoint: Endpoint) {
        let mut backoff = 1;
        let mut probe: Option<Response<()>> = None;
        loop {
            let result = endpoint.connect().await;
            let failure = match result {
                Err(e) => e,
                Ok((mut conn, version)) => {
                    (self.report)(Ok(version));
                    if let Some(done) = probe.take() {
                        let _ = done.send(Ok(()));
                    }
                    let start = std::time::Instant::now();
                    let outcome = self.connected(&mut conn).await;
                    if outcome.is_ok() {
                        return;
                    }
                    if start.elapsed() > Duration::from_secs(30) {
                        backoff = 1;
                    }
                    (self.emit)(Input::Disconnected {
                        endpoint: ENDPOINT.into(),
                        reason: down().message,
                    });
                    down()
                }
            };
            crate::modules::agent_events::DAEMON_PID.store(0, std::sync::atomic::Ordering::Relaxed);
            (self.report)(Err(failure.clone()));
            if let Some(done) = probe.take() {
                let _ = done.send(Err(failure.clone()));
            }
            let delay = tokio::time::sleep(Duration::from_secs(backoff));
            tokio::pin!(delay);
            loop {
                tokio::select! {
                    _ = &mut delay, if (self.demand || !self.threads.is_empty())
                        && failure.code != Code::VersionUnsupported => {
                        backoff = (backoff * 2).min(60);
                        break
                    }
                    work = self.rx.recv() => match work {
                        None => return,
                        // A waiting caller must learn why, not only that nobody answered.
                        Some(Work::Models(tx)) => refuse(tx, &failure),
                        Some(Work::Directory(_, tx)) => refuse(tx, &failure),
                        Some(Work::Recheck(_, tx)) => refuse(tx, &failure),
                        Some(Work::Verify(_, _, tx) | Work::ResumeLead(_, _, tx)) => {
                            refuse(tx, &failure)
                        }
                        Some(Work::Adopt(..)) => {}
                        Some(Work::Demand(value)) => self.demand = value,
                        Some(Work::Forget(agent)) => self.forget(&agent),
                        Some(Work::Probe(done)) => {
                            probe = Some(done);
                            break
                        }
                        Some(Work::Effect(Effect::Send { agent, message, .. })) => {
                            // This effect never reached the daemon.
                            (self.emit)(Input::Requeue { agent, message });
                        }
                        Some(Work::Effect(effect)) => {(self.emit)(failed(effect, failure.clone()));}
                    }
                }
            }
        }
    }

    async fn connected(&mut self, conn: &mut Connection) -> Result<()> {
        let mut catalog = Catalog::default();
        for t in self.threads.values_mut() {
            if let Err(e) = t.reconcile(conn, &*self.emit, true).await {
                if e.code == Code::ConnectorDown {
                    return Err(e);
                }
                if t.worker && e.code != Code::NotFound {
                    (self.emit)(Input::WorkerStale(t.agent.clone()));
                    continue;
                }
                conn.allowed.remove(&t.native);
                (self.emit)(Input::Ended {
                    agent: t.agent.clone(),
                    error: Some(e),
                });
            }
        }
        self.threads.retain(|id, _| conn.allowed.contains(id));
        loop {
            let v = if let Some(v) = conn.events.pop_front() {
                v
            } else {
                tokio::select! {
                    v = conn.read() => v?,
                    work = self.rx.recv() => {
                        let Some(work)=work else{return Ok(())};
                        self.work(conn,&mut catalog,work).await?;
                        continue
                    }
                }
            };
            if let Some(t) = v["params"]["threadId"]
                .as_str()
                .and_then(|id| self.threads.get_mut(id))
            {
                // Codex drops an idle thread from memory. It is still saved.
                if t.worker
                    && v["method"] == "thread/status/changed"
                    && v["params"]["status"]["type"] == "notLoaded"
                    && t.may_reload()
                {
                    match t.reconcile(conn, &*self.emit, false).await {
                        Ok(()) => {}
                        Err(e) if e.code == Code::ConnectorDown => return Err(e),
                        Err(_) => {
                            (self.emit)(Input::WorkerStale(t.agent.clone()));
                        }
                    }
                    continue;
                }
                let ended = !t.blocked
                    && v["method"] == "thread/status/changed"
                    && matches!(
                        protocol::phase(&v["params"]["status"]),
                        Some(AgentPhase::Failed | AgentPhase::Lost)
                    );
                t.event(v, &*self.emit);
                if ended {
                    conn.allowed.remove(&t.native);
                    let agent = t.agent.clone();
                    self.forget(&agent);
                }
            }
        }
    }

    async fn work(
        &mut self,
        conn: &mut Connection,
        catalog: &mut Catalog,
        work: Work,
    ) -> Result<()> {
        match work {
            Work::Models(tx) => {
                let _ = tx.send(catalog.list(conn).await);
            }
            Work::Directory(id, tx) => {
                let result = conn
                    .rpc("thread/read", json!({"threadId":id,"includeTurns":false}))
                    .await
                    .and_then(|v| {
                        let t = &v["thread"];
                        if t["id"]==id && t["status"]["type"]=="notLoaded" {
                            return Err(error(Code::CallerUnknown,"Codex is not using the shared daemon for this thread. Attach to the shared daemon and try again."));
                        }
                        if t["id"] != id || t["status"]["type"] != "active" {
                            return Err(door::unknown());
                        }
                        t["cwd"]
                            .as_str()
                            .map(str::to_owned)
                            .ok_or_else(door::unknown)
                    });
                let _ = tx.send(result);
            }
            Work::Recheck(agent, tx) => {
                let result = async {
                    let t = self
                        .threads
                        .values_mut()
                        .find(|t| t.agent == agent && t.worker)
                        .ok_or_else(door::unknown)?;
                    if t.blocked {
                        t.reconcile(conn, &*self.emit, true).await?;
                        if t.blocked {
                            return Err(error(
                                Code::AccessExceedsLead,
                                "Could not verify worker permissions",
                            ));
                        }
                    }
                    Ok(())
                }
                .await;
                let disconnected = result
                    .as_ref()
                    .is_err_and(|e| e.code == Code::ConnectorDown);
                let _ = tx.send(result);
                if disconnected {
                    return Err(down());
                }
            }
            Work::ResumeLead(id, cwd, tx) => {
                // A hook can only reattach an already known, loaded lead.
                // Do not load an archived thread on the strength of a hook.
                let fresh = !conn.allowed.contains(&id);
                let result = async {
                    let snapshot = conn
                        .rpc("thread/read", json!({"threadId":id,"includeTurns":false}))
                        .await?;
                    let thread = &snapshot["thread"];
                    if thread["id"] != id
                        || thread["cwd"] != cwd
                        || !matches!(
                            thread["status"]["type"].as_str(),
                            Some("idle" | "active" | "systemError")
                        )
                    {
                        return Err(door::unknown());
                    }
                    conn.allowed.insert(id.clone());
                    let v = conn.rpc("thread/resume", json!({"threadId":id})).await?;
                    resumed_lead(&v, &id, &cwd)
                }
                .await;
                if result.is_err() && fresh && conn.allowed.remove(&id) {
                    let _ = conn.rpc("thread/unsubscribe", json!({"threadId":id})).await;
                }
                let _ = tx.send(result);
            }
            Work::Verify(call, cwd, tx) => {
                let id = &call.key.thread;
                let fresh = conn.allowed.insert(id.clone());
                let result = conn
                    .rpc("thread/resume", json!({"threadId":id}))
                    .await
                    .and_then(|v| active_call(&v, &call, &cwd));
                if result.is_err() && fresh {
                    conn.allowed.remove(id);
                    let _ = conn.rpc("thread/unsubscribe", json!({"threadId":id})).await;
                }
                let _ = tx.send(result);
            }
            Work::Adopt(agent, turn) => {
                if let Some(NativeRef::Codex { thread_id: id }) = &agent.native {
                    let t = self
                        .threads
                        .entry(id.clone())
                        .or_insert_with(|| Thread::new(&agent, id.clone(), None));
                    t.cwd.clone_from(&agent.cwd);
                    t.active = turn;
                    t.owner.clear();
                    t.access = agent.access;
                }
            }
            Work::Demand(value) => self.demand = value,
            Work::Probe(done) => {
                let _ = done.send(Ok(()));
            }
            Work::Forget(agent) => {
                self.forget(&agent);
                conn.allowed.retain(|id| self.threads.contains_key(id));
            }
            Work::Effect(effect) => self.dispatch(conn, effect).await?,
        }
        Ok(())
    }

    async fn dispatch(&mut self, conn: &mut Connection, effect: Effect) -> Result<()> {
        let Err(e) = self.execute(conn, &effect).await else {
            return Ok(());
        };
        if let Effect::Send { agent, message, .. } = &effect {
            if let Some(t) = self.threads.values_mut().find(|t| &t.agent == agent) {
                if e.code == Code::TargetBusyAtPrompt && t.retries.insert(message.clone()) {
                    // The daemon refused the steer. A failed refresh must not settle it.
                    (self.emit)(Input::Requeue {
                        agent: agent.clone(),
                        message: message.clone(),
                    });
                    if let Err(reason) = t.reconcile(conn, &*self.emit, false).await {
                        t.retries.remove(message);
                        if reason.code == Code::ConnectorDown {
                            return Err(reason);
                        }
                        if t.worker {
                            (self.emit)(Input::WorkerStale(agent.clone()));
                        } else {
                            (self.emit)(failed(effect, reason));
                        }
                    }
                    return Ok(());
                }
                t.retries.remove(message);
            }
        }
        let lost = e.code == Code::ConnectorDown;
        if let Effect::Start { agent, .. } = &effect {
            // A dropped turn/start reply can still mean the daemon accepted it.
            if lost && self.threads.values().any(|t| t.agent == agent.id) {
                return Err(down());
            }
            if let Some((root, _)) = &self.launch {
                claude::launch::cleanup(root, &agent.id);
            }
            if let Ok(t) = self.find(&agent.id) {
                conn.allowed.remove(&t.native);
            }
            self.forget(&agent.id);
        }
        (self.emit)(failed(effect, e));
        if lost {
            Err(down())
        } else {
            Ok(())
        }
    }

    fn find(&mut self, agent: &str) -> Result<&mut Thread> {
        self.threads
            .values_mut()
            .find(|t| t.agent == agent)
            .ok_or_else(|| error(Code::NotFound, "Unknown Codex thread"))
    }

    async fn execute(&mut self, conn: &mut Connection, effect: &Effect) -> Result<()> {
        match effect {
            Effect::Start { agent, prompt } => {
                let ceiling = agent
                    .access
                    .ok_or_else(|| error(Code::InvalidRequest, "Missing launch access"))?;
                let mut params = protocol::start(agent, ceiling);
                if let Some((root, cli)) = &self.launch {
                    use std::os::unix::fs::DirBuilderExt;
                    let dir = root.join(&agent.id);
                    std::fs::DirBuilder::new()
                        .mode(0o700)
                        .create(&dir)
                        .map_err(|_| down())?;
                    let file = dir.join("worker.json");
                    let token = crate::modules::control::generate_token().map_err(|_| down())?;
                    claude::launch::save(&file, json!({"agent":agent.id,"token":token}))
                        .map_err(|_| down())?;
                    if !(self.emit)(Input::WorkerKey {
                        agent: agent.id.clone(),
                        hash: claude::launch::digest(&token),
                    }) {
                        return Err(down());
                    }
                    params["config"]["mcp_servers"] = json!({"terax":{"command":cli,"args":["mcp"],"env":{"TERAX_WORKER_FILE":file},"default_tools_approval_mode":"approve"}});
                }
                let result = conn.rpc("thread/start", params).await?;
                let id = result["thread"]["id"]
                    .as_str()
                    .filter(|s| valid_thread_id(s) && !self.threads.contains_key(*s))
                    .ok_or_else(|| error(Code::AgentUnavailable, "Invalid Codex thread id"))?
                    .to_owned();
                let mut thread = Thread::new(agent, id.clone(), None);
                thread.access = if thread.worker {
                    protocol::worker_access(&result)
                } else {
                    protocol::effective(&result)
                };
                conn.allowed.insert(id.clone());
                let accepted = (self.emit)(thread.bind(AgentPhase::Starting, thread.access))
                    && (!thread.worker || thread.access.is_some());
                thread.blocked = thread.worker && !accepted;
                self.threads.insert(id.clone(), thread);
                if !accepted {
                    return Ok(());
                }
                if let (Some(wanted), Some(actual)) = (&agent.model, result["model"].as_str()) {
                    if wanted != actual {
                        return Err(error(Code::InvalidRequest,format!("Codex selected {actual} instead of {wanted}. Choose an available model.")));
                    }
                }
                if result["cwd"].as_str() != Some(agent.cwd.as_str()) {
                    return Err(error(
                        Code::OutOfProject,
                        "Unexpected Codex working directory",
                    ));
                }
                if let Err(e) = conn
                    .rpc("thread/name/set", json!({"threadId":id,"name":agent.name}))
                    .await
                {
                    if e.code == Code::ConnectorDown {
                        return Err(e);
                    }
                    log::warn!("Could not name thread ({:?})", e.code);
                }
                let params = json!({"threadId":id,"cwd":agent.cwd,"effort":agent.effort,"input":[{"type":"text","text":prompt}]});
                let reply = conn.rpc("turn/start", params).await?;
                // Stop may arrive before the first turn/started notification.
                self.threads
                    .get_mut(&id)
                    .unwrap()
                    .started(&reply["turn"], &*self.emit);
            }
            Effect::Answer(key, answer) => {
                let req = self
                    .threads
                    .get(&key.native)
                    .filter(|t| !t.blocked && key.endpoint == ENDPOINT)
                    .and_then(|t| t.requests.get(&key.request))
                    .ok_or_else(|| error(Code::NotFound, "Approval no longer pending"))?;
                conn.write(req.answer(answer)?).await?;
            }
            Effect::Stop(agent) => {
                let t = self.find(agent)?;
                if let Some(turn) = &t.active {
                    conn.rpc("turn/interrupt", json!({"threadId":t.native,"turnId":turn}))
                        .await?;
                }
                conn.rpc("thread/unsubscribe", json!({"threadId":t.native}))
                    .await?;
                conn.allowed.remove(&t.native);
                self.forget(agent);
                (self.emit)(Input::Ended {
                    agent: agent.clone(),
                    error: None,
                });
            }
            Effect::Send {
                agent,
                message,
                text,
                ..
            } => {
                let emit = &*self.emit;
                let t = self
                    .threads
                    .values_mut()
                    .find(|t| &t.agent == agent)
                    .ok_or_else(down)?;
                if t.blocked {
                    emit(Input::Requeue {
                        agent: agent.clone(),
                        message: message.clone(),
                    });
                    return Ok(());
                }
                let mut params = json!({"threadId":t.native,"clientUserMessageId":message,"input":[{"type":"text","text":text}]});
                let method = if let Some(turn) = &t.active {
                    params["expectedTurnId"] = json!(turn);
                    "turn/steer"
                } else {
                    params["cwd"] = json!(t.cwd);
                    params["effort"] = json!(t.effort);
                    "turn/start"
                };
                let reply = conn.rpc(method, params).await?;
                if method == "turn/start" {
                    t.started(&reply["turn"], emit);
                }
                t.retries.remove(message);
                t.sent.insert(message.clone());
            }
        }
        Ok(())
    }
}

fn witness(p: &Value, project: &str, agent: &str) {
    let item = &p["item"];
    if item["type"] != "mcpToolCall" || item["server"] != "terax" {
        return;
    }
    let text = |v: &Value| v.as_str().unwrap_or_default().to_owned();
    door::witness(
        join::Call {
            key: join::Key {
                endpoint: ENDPOINT.into(),
                thread: text(&p["threadId"]),
                call: text(&item["id"]),
            },
            project: project.into(),
            turn: text(&p["turnId"]),
            server: text(&item["server"]),
            tool: text(&item["tool"]),
            arguments: item["arguments"].clone(),
        },
        agent.into(),
    )
}

fn resumed_lead(v: &Value, id: &str, cwd: &str) -> Result<VerifiedLead> {
    let t = &v["thread"];
    if t["id"] != id || v["cwd"] != cwd {
        return Err(door::unknown());
    }
    let phase = protocol::phase(&t["status"]).ok_or_else(door::unknown)?;
    let turn = match phase {
        AgentPhase::Idle => None,
        AgentPhase::Working | AgentPhase::NeedsApproval | AgentPhase::NeedsInput => {
            let active = t["turns"]
                .as_array()
                .and_then(|turns| turns.last())
                .filter(|turn| turn["status"] == "inProgress")
                .ok_or_else(door::unknown)?;
            Some(active["id"].as_str().ok_or_else(door::unknown)?.to_owned())
        }
        _ => return Err(door::unknown()),
    };
    let (access, mode) = protocol::lead_access(v)?;
    Ok(VerifiedLead {
        session: Session {
            native: NativeRef::Codex {
                thread_id: id.to_owned(),
            },
            endpoint: ENDPOINT.into(),
            phase,
            access: Some(access),
        },
        turn,
        mode,
    })
}

fn active_call(v: &Value, c: &join::Call, cwd: &str) -> Result<VerifiedLead> {
    let t = &v["thread"];
    let turn = t["turns"]
        .as_array()
        .and_then(|turns| turns.last())
        .ok_or_else(door::unknown)?;
    if t["id"] != c.key.thread
        || t["status"]["type"] != "active"
        || v["cwd"] != cwd
        || turn["id"] != c.turn
        || turn["status"] != "inProgress"
        || c.server != "terax"
        || c.key.endpoint != ENDPOINT
    {
        return Err(door::unknown());
    }
    let items = turn["items"].as_array().ok_or_else(door::unknown)?;
    if !items.iter().any(|i| {
        i["type"] == "mcpToolCall"
            && i["status"] == "inProgress"
            && i["id"] == c.key.call
            && i["server"] == c.server
            && i["tool"] == c.tool
            && i["arguments"] == c.arguments
    }) {
        return Err(door::unknown());
    }
    resumed_lead(v, &c.key.thread, cwd)
}
pub(super) fn query<T>(sender: &Sender, make: impl FnOnce(Response<T>) -> Work) -> Result<T> {
    let (tx, rx) = std::sync::mpsc::sync_channel(1);
    sender.send(make(tx)).map_err(|_| down())?;
    rx.recv_timeout(Duration::from_secs(22))
        .map_err(|_| down())?
}
/// The connection to a Codex service that is already running.
pub(super) fn sender(app: &AppHandle) -> Result<Sender> {
    connect(app, None)
}

/// Like `sender`, but starts the Codex service when it is not running. Only for
/// requests that hand work to a Codex worker, never for looking around.
pub(super) fn sender_for_work(app: &AppHandle) -> Result<Sender> {
    connect(app, Some(&daemon::start))
}

fn connect(app: &AppHandle, start: Option<&dyn Fn() -> Result<()>>) -> Result<Sender> {
    let (sender, available) = run(app, |r| {
        Ok((
            r.engine.connector.worker.clone().ok_or_else(down)?,
            r.engine
                .state
                .connectors
                .iter()
                .any(|s| s.kind == AgentKind::Codex && s.available),
        ))
    })?;
    // The first terminal may have started the daemon after the app's initial probe.
    if !available {
        reach(&sender, start)?;
    }
    Ok(sender)
}

fn reach(sender: &Sender, start: Option<&dyn Fn() -> Result<()>>) -> Result<()> {
    let failure = match probe(sender) {
        Err(e) if e.code == Code::ConnectorDown => e,
        outcome => return outcome,
    };
    let Some(start) = start else {
        return Err(failure);
    };
    // Two workers started together must not start the service twice.
    static STARTING: std::sync::Mutex<()> = std::sync::Mutex::new(());
    let _one = STARTING.lock().unwrap_or_else(|e| e.into_inner());
    if probe(sender).is_ok() {
        return Ok(());
    }
    start()?;
    probe(sender)
}

fn probe(sender: &Sender) -> Result<()> {
    let (tx, rx) = std::sync::mpsc::sync_channel(1);
    sender.send(Work::Probe(tx)).map_err(|_| down())?;
    rx.recv_timeout(Duration::from_secs(11))
        .map_err(|_| down())?
}

fn refuse<T>(waiting: Response<T>, failure: &OrchError) {
    let _ = waiting.send(Err(failure.clone()));
}

pub(super) fn select(req: &mut StartRequest, models: &[Model]) -> Result<()> {
    if let Some((name, level)) = req.model.as_deref().and_then(|s| s.rsplit_once(' ')) {
        if req.effort.is_none()
            && models
                .iter()
                .any(|m| m.efforts.iter().any(|e| e.eq_ignore_ascii_case(level)))
        {
            req.effort = Some(level.to_ascii_lowercase());
            req.model = Some(name.to_owned());
        }
    }
    let model = if let Some(wanted) = &req.model {
        let key = wanted.to_ascii_lowercase();
        let mut matches: Vec<_> = models
            .iter()
            .filter(|m| m.id.eq_ignore_ascii_case(wanted))
            .collect();
        if matches.is_empty() && !key.is_empty() {
            matches = models
                .iter()
                .filter(|m| m.id.to_ascii_lowercase().split('-').any(|s| s == key))
                .collect();
        }
        if matches.len() != 1 {
            let choices = if matches.is_empty() {
                models.iter().collect()
            } else {
                matches
            };
            return Err(error(
                Code::InvalidRequest,
                format!(
                    "Choose an exact Codex model from {}",
                    choices
                        .iter()
                        .map(|m| m.id.as_str())
                        .collect::<Vec<_>>()
                        .join(", ")
                ),
            ));
        }
        req.model = Some(matches[0].id.clone());
        Some(matches[0])
    } else {
        models.iter().find(|m| m.default)
    };
    if let Some(e) = &req.effort {
        let m = model.ok_or_else(|| {
            error(
                Code::InvalidRequest,
                "Specify an exact model to select effort.",
            )
        })?;
        if !m.efforts.contains(e) {
            return Err(error(
                Code::InvalidRequest,
                format!(
                    "Choose an effort for {} from {}",
                    m.id,
                    m.efforts.join(", ")
                ),
            ));
        }
    }
    Ok(())
}
