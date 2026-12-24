use super::*;
use crate::modules::{
    control,
    pty::{PaneTarget, PtyState},
};
use join::{Call, Key};
use serde_json::{json, Value};
use std::sync::{mpsc, LazyLock};
use std::time::Duration;
use terax_control_protocol::channel::Channel;
use terax_control_protocol::{ControlRequest, ControlResponse};

mod wake;
pub(super) use wake::Waiters;

pub(super) fn unknown() -> OrchError {
    error(Code::CallerUnknown,"caller_unknown: Terax cannot verify this call's live pane. Resume this conversation in a Terax tab with alerts and coordination set up. If it is a Claude background job, stop that job first; attaching alone does not establish tool authority.")
}
#[derive(Default)]
struct Calls {
    join: join::Join,
    waiting: BTreeMap<Key, mpsc::SyncSender<Caller>>,
}
static CALLS: LazyLock<Mutex<Calls>> = LazyLock::new(Default::default);
fn calls() -> std::sync::MutexGuard<'static, Calls> {
    let mut c = CALLS.lock().unwrap_or_else(|e| e.into_inner());
    for (key, _) in c.join.expire(now()) {
        c.waiting.remove(&key);
    }
    c
}
pub(super) fn witness(call: Call, owner: String) {
    let mut c = calls();
    let key = call.key.clone();
    if let Ok(Some(caller)) = c.join.started(call, owner, now()) {
        if let Some(tx) = c.waiting.remove(&key) {
            let _ = tx.try_send(caller);
        }
    }
}
fn verify(call: Call, owner: &str) -> Result<()> {
    let mut c = calls();
    let key = call.key.clone();
    let caller = match c.join.claim(call, now()).map_err(|_| unknown())? {
        Some(caller) => caller,
        None => {
            let (tx, rx) = mpsc::sync_channel(1);
            c.waiting.insert(key.clone(), tx);
            drop(c);
            let reply = rx.recv_timeout(Duration::from_secs(2));
            calls().waiting.remove(&key);
            reply.map_err(|_| unknown())?
        }
    };
    if matches!(caller,Caller::Agent{id} if id==owner) {
        Ok(())
    } else {
        Err(unknown())
    }
}

fn claim(p: &Value, project: &str, thread: &str) -> Result<Call> {
    let m = &p["meta"];
    let t = &m["x-codex-turn-metadata"];
    if m["threadId"] != thread || t["thread_id"] != thread {
        return Err(unknown());
    }
    Ok(Call {
        key: Key {
            endpoint: "codex:user".into(),
            thread: thread.into(),
            call: m["callId"].as_str().ok_or_else(unknown)?.into(),
        },
        turn: t["turn_id"].as_str().ok_or_else(unknown)?.into(),
        project: project.into(),
        server: "terax".into(),
        tool: p["tool"].as_str().ok_or_else(unknown)?.into(),
        arguments: p["args"].clone(),
    })
}
fn worker(state: &State, r: &ControlRequest) -> Result<OrchAgent> {
    let p = &r.params;
    let id = p["worker"].as_str().ok_or_else(unknown)?;
    let a = state.agent(id).map_err(|_| unknown())?;
    if state.typed(id)
        || state.reader_only(id)
        || r.token.len() != 64
        || !state.worker_hash(id).is_some_and(|hash| {
            control::constant_time_eq(hash.as_bytes(), claude::launch::digest(&r.token).as_bytes())
        })
    {
        return Err(unknown());
    }
    match &a.native {
        Some(NativeRef::Claude { .. })
            if state.hook_session(id).is_some_and(|(sid, pid)| {
                *pid > 1 && p["process"] == *pid && p["session"] == *sid
            }) => {}
        Some(NativeRef::Codex { .. }) => {}
        _ => return Err(unknown()),
    }
    Ok(a.clone())
}
pub(super) fn admit_worker(
    core: &mut Engine<Journal, Host>,
    r: &ControlRequest,
) -> Result<OrchAgent> {
    let a = worker(&core.state, r)?;
    if a.kind == AgentKind::Claude
        && !core
            .connector
            .claude
            .as_mut()
            .is_some_and(|b| b.accept_request(&r.id))
    {
        return Err(unknown());
    }
    Ok(a)
}
fn authenticated(
    app: &AppHandle,
    r: &ControlRequest,
    pty: Option<u32>,
    stream: &dyn Channel,
) -> Result<(OrchAgent, LeadMode)> {
    let p = &r.params;
    if let Some(pty) = pty {
        stream.verify(r).map_err(|_| unknown())?;
        return pane_caller(app, r, pty);
    }
    if p["worker"].is_null() && p["meta"]["threadId"].is_string() {
        stream.verify(r).map_err(|_| unknown())?;
        return daemon_caller(app, p);
    }
    check_file(app, r)?;
    stream.verify(r).map_err(|_| unknown())?;
    let a = run(app, |runtime| admit_worker(&mut runtime.engine, r))?;
    if let Some(NativeRef::Codex { thread_id }) = &a.native {
        verify(claim(p, &a.project_root, thread_id)?, &a.id)?;
    }
    Ok((a, LeadMode::Standard))
}
fn check_file(app: &AppHandle, r: &ControlRequest) -> Result<()> {
    let id = r.params["worker"]
        .as_str()
        .filter(|id| claude::hooks::valid_agent(id))
        .ok_or_else(unknown)?;
    let file = app
        .path()
        .app_data_dir()
        .map_err(|_| unknown())?
        .join("claude-workers")
        .join(id)
        .join("worker.json");
    let launch: Value = serde_json::from_slice(&std::fs::read(file).map_err(|_| unknown())?)
        .map_err(|_| unknown())?;
    if !launch["token"]
        .as_str()
        .is_some_and(|t| control::constant_time_eq(t.as_bytes(), r.token.as_bytes()))
    {
        return Err(unknown());
    }
    Ok(())
}
fn in_open_project(location: &Location, roots: &[String]) -> bool {
    roots.iter().any(|root| {
        !root.is_empty()
            && (std::path::Path::new(&location.cwd).starts_with(root) || root == &location.project)
    })
}

pub(super) fn open_location(app: &AppHandle, cwd: &str) -> Result<Location> {
    let outside = || {
        error(
            Code::OutOfProject,
            "Open this thread's local project in Terax before using its agent tools.",
        )
    };
    let location = location::resolve(
        app,
        &Workspace::Cwd {
            path: cwd.to_owned(),
        },
    )
    .map_err(|_| outside())?;
    if !in_open_project(
        &location,
        &crate::modules::workspace_state::open_local_roots(app),
    ) {
        return Err(outside());
    }
    Ok(location)
}

// Select a candidate without resuming the thread or spending its tool call.
pub(crate) fn locate(app: &AppHandle, r: ControlRequest) -> ControlResponse {
    let owned = (|| -> Result<Location> {
        let id = r.params["meta"]["threadId"]
            .as_str()
            .filter(|s| valid_thread_id(s))
            .ok_or_else(unknown)?;
        let sender = codex::sender(app)?;
        let cwd = codex::query(&sender, |tx| codex::Work::Directory(id.into(), tx))?;
        open_location(app, &cwd)
    })()
    .is_ok();
    ControlResponse::success(r.id, json!({"owned":owned}))
}

fn daemon_caller(app: &AppHandle, p: &Value) -> Result<(OrchAgent, LeadMode)> {
    let sender = codex::sender(app)?;
    let (location, lead) = confirm(&sender, p, |cwd| open_location(app, cwd))?;
    run(app, |rt| {
        let mut map = panes();
        let mut linked = map
            .iter_mut()
            .filter(|(pty, q)| {
                q.kind == AgentKind::Codex
                    && q.sid == p["meta"]["threadId"]
                    && app
                        .state::<PtyState>()
                        .hook_tab(**pty)
                        .is_some_and(|(_, pid)| pid == q.process)
            })
            .map(|(_, q)| q);
        let first = linked.next();
        let linked = if linked.next().is_none() { first } else { None };
        let surface = linked
            .as_ref()
            .map_or(Surface::Headless, |q| q.surface.clone());
        let mode = lead.mode;
        let agent = adopt_codex(&mut rt.engine, &sender, location, lead, surface)?;
        if let Some(pane) = linked {
            pane.id = Some(agent.id.clone());
        }
        Ok((agent, mode))
    })
}
fn confirm(
    sender: &codex::Sender,
    p: &Value,
    resolve: impl FnOnce(&str) -> Result<Location>,
) -> Result<(Location, codex::VerifiedLead)> {
    let tid = p["meta"]["threadId"]
        .as_str()
        .filter(|s| valid_thread_id(s))
        .ok_or_else(unknown)?;
    let mut call = claim(p, "", tid)?;
    let cwd = codex::query(sender, |tx| codex::Work::Directory(tid.into(), tx))?;
    let location = resolve(&cwd)?;
    call.project.clone_from(&location.project);
    let _ = mcp::parse(&call.tool, call.arguments.clone(), &cwd)?;
    let lead = codex::query(sender, |tx| codex::Work::Verify(call.clone(), cwd, tx))?;
    // A late subscription has no item/started event. Spend the daemon snapshot
    // in its own join so two concurrent claims cannot both win.
    static VERIFIED: LazyLock<Mutex<join::Join>> = LazyLock::new(Default::default);
    let mut j = VERIFIED.lock().map_err(|_| unknown())?;
    j.started(call.clone(), tid.into(), now())
        .map_err(|_| unknown())?;
    j.claim(call.clone(), now())
        .map_err(|_| unknown())?
        .ok_or_else(unknown)?;
    Ok((location, lead))
}
fn adopt_codex(
    core: &mut Engine<Journal, Host>,
    sender: &codex::Sender,
    location: Location,
    lead: codex::VerifiedLead,
    surface: Surface,
) -> Result<OrchAgent> {
    let OrchResponse::Started { agent } = core
        .apply(
            Input::Adopt {
                session: lead.session,
                location,
                surface,
                mode: lead.mode,
            },
            now(),
        )?
        .receive()?
    else {
        return Err(unknown());
    };
    sender
        .send(codex::Work::Adopt(agent.clone(), lead.turn))
        .map_err(|_| unknown())?;
    Ok(*agent)
}
fn execute(
    app: &AppHandle,
    r: &ControlRequest,
    pty: Option<u32>,
    stream: &dyn Channel,
    background: Option<OrchAgent>,
    receipt: &mut Option<Receipt>,
) -> Result<String> {
    let consented = background.is_some();
    let pty = pty.filter(|_| !consented);
    if let Some(pty) =
        pty.filter(|_| r.params["tool"] == "agent_flag" && r.params["meta"]["cli"] == true)
    {
        stream.verify(r).map_err(|_| unknown())?;
        let target = app
            .state::<PtyState>()
            .pane_target(r.caller.pane_id.ok_or_else(unknown)?, Some(pty))
            .ok_or_else(unknown)?;
        let parent = ancestry(r, target.shell_pid).ok_or_else(unknown)?;
        let (_, process) = app.state::<PtyState>().hook_tab(pty).ok_or_else(unknown)?;
        if !foreground(parent, process, target.shell_pid) {
            return Err(unknown());
        }
        let mcp::Call::Flag(kind, text) = mcp::parse("agent_flag", r.params["args"].clone(), "")?
        else {
            return Err(unknown());
        };
        let stream = app.state::<super::super::state_stream::StateStream>();
        {
            let map = panes();
            let pane = map
                .get(&pty)
                .filter(|p| p.working && p.process == process)
                .ok_or_else(unknown)?;
            let key = format!("{:?}:{}", pane.kind, pane.sid).to_lowercase();
            stream.attention_update(|l| l.flag(&key, kind, text, now()))?;
        }
        stream
            .attention
            .flush()
            .map_err(|e| error(Code::Internal, e))?;
        return Ok("Flag recorded.".into());
    }
    let (source, mode) = match background {
        Some(source) => (source, LeadMode::Standard),
        None => authenticated(app, r, pty, stream)?,
    };
    let authority = source.id.clone();
    // The provider probe and Git run outside the engine lock. A concurrent
    // adoption must not lend this call different permissions.
    let verify_access = |state: &State| -> Result<()> {
        let current = state.agent(&source.id)?;
        if current.access != source.access
            || pty.is_some_and(|id| {
                !panes().get(&id).is_some_and(|p| {
                    p.mode == mode && p.working && p.id.as_ref() == Some(&source.id)
                })
            })
            || state.reader_only(&source.id) != (mode == LeadMode::CodexReader)
            || current.surface != source.surface
            || current.native != source.native
            || current.cwd != source.cwd
        {
            return Err(unknown());
        }
        Ok(())
    };
    let call = mcp::parse(
        r.params["tool"].as_str().ok_or_else(unknown)?,
        r.params["args"].clone(),
        &source.cwd,
    )?;
    let location = location::resolve(
        app,
        &Workspace::Cwd {
            path: source.cwd.clone(),
        },
    )?;
    if location.project != source.project_root {
        return Err(unknown());
    }
    let mut request = match call {
        mcp::Call::Request(request) => request,
        mcp::Call::Flag(kind, text) => {
            let action = || {
                run(app, |rt| {
                    let state = &rt.engine.state;
                    let a = state.agent(&source.id)?;
                    if a.surface != source.surface
                        || a.native != source.native
                        || a.phase != AgentPhase::Working
                        || a.observed != Observed::Live
                        || (state.typed(&source.id) && a.surface == Surface::Headless && !consented)
                    {
                        return Err(unknown());
                    }
                    if !state.typed(&source.id) {
                        worker(state, r)?;
                    }
                    let key = super::super::attention::subject(state, a);
                    let parent = a.parent.clone();
                    let stream = app.state::<super::super::state_stream::StateStream>();
                    let lead =
                        stream.attention_update(|l| l.flag(&key, kind, text.clone(), now()))?;
                    stream
                        .attention
                        .flush()
                        .map_err(|e| error(Code::Internal, e))?;
                    if lead.is_some() {
                        let agent = parent.ok_or_else(unknown)?;
                        let text = match kind {
                            mcp::FlagKind::NeedsYou => format!("Needs a decision: {text}"),
                            mcp::FlagKind::Ready => format!("Ready to review: {text}"),
                            mcp::FlagKind::Clear => "Flags withdrawn".into(),
                        };
                        rt.engine.apply(
                            Input::Request {
                                caller: Caller::Agent { id: source.id },
                                request: OrchRequest::Send {
                                    agent,
                                    text,
                                    interrupt: false,
                                },
                                location: Some(location),
                            },
                            now(),
                        )?;
                        return Ok("Flag sent to your lead.".into());
                    }
                    Ok("Flag recorded.".into())
                })
            };
            return if consented {
                background::authorized(app, &authority, action)
            } else {
                action()
            };
        }
    };
    if mode == LeadMode::CodexReader && matches!(request, OrchRequest::Start(_)) {
        location::reader_root(std::path::Path::new(&location.cwd))?;
    }
    commands::probe(app, &mut request)?;
    let (location, note) = if let OrchRequest::Start(StartRequest {
        workspace: Workspace::NewTask { name },
        ..
    }) = &request
    {
        // Reject invalid or over-budget starts before allocating a task. The engine
        // checks again after Git returns, without holding the runtime lock over I/O.
        run(app, |rt| {
            verify_access(&rt.engine.state)?;
            rt.engine
                .state
                .reduce(
                    Input::Request {
                        caller: Caller::Agent {
                            id: source.id.clone(),
                        },
                        request: request.clone(),
                        location: Some(location.clone()),
                    },
                    now(),
                )
                .map(drop)
        })?;
        let home = dirs::home_dir().ok_or_else(unknown)?;
        location::task(
            &app.state::<crate::modules::workspace::WorkspaceRegistry>(),
            &home,
            &location,
            name,
        )?
    } else {
        (location, String::new())
    };
    let action = || {
        run(app, |rt| {
            let state = &rt.engine.state;
            verify_access(state)?;
            if let Some(pty) = pty {
                if !panes().get(&pty).is_some_and(|p| {
                    p.id.as_ref() == Some(&source.id) && p.surface == source.surface
                }) {
                    return Err(unknown());
                }
            } else if !state.typed(&source.id) {
                worker(state, r)?;
            }
            let (reply, hold) =
                rt.engine
                    .prepare_mcp(authority.clone(), request, location, now())?;
            *receipt = hold.map(|hold| Receipt {
                hold,
                caller: authority.clone(),
                reply: None,
                consented,
            });
            let context = mcp::ReplyContext::capture(&rt.engine.state, &source, &reply);
            Ok((reply, context))
        })
    };
    let started = if consented {
        background::authorized(app, &authority, action)
    } else {
        action()
    };
    let (reply, context) = started
        .and_then(|(outcome, context)| outcome.receive().map(|reply| (reply, context)))
        .map_err(|mut e| {
            e.message.push_str(&note);
            e
        })?;
    let text = mcp::render(&reply, context);
    if matches!(
        &reply,
        OrchResponse::ReadResult {
            result: Some(_),
            ..
        }
    ) || matches!(&reply, OrchResponse::Waited { events, .. }
            if events.iter().any(|e| matches!(e, OrchEvent::TurnFinished { .. })))
    {
        if let Some(pending) = receipt {
            pending.reply = Some(reply);
        }
    }
    Ok(text + &note)
}

pub(crate) struct Receipt {
    hold: ResultHold,
    caller: AgentId,
    reply: Option<OrchResponse>,
    consented: bool,
}

impl Receipt {
    pub(crate) fn needs_confirmation(&self) -> bool {
        self.reply.is_some()
    }

    pub(crate) fn finish(self, app: &AppHandle, delivered: bool) -> Result<()> {
        let mut hold = Some(self.hold);
        let mut finish = |response: Option<&OrchResponse>| {
            run(app, |rt| {
                rt.engine.finish_mcp(hold.take().unwrap(), response)
            })
        };
        if !delivered {
            return finish(None);
        }
        let result = if self.consented {
            background::authorized(app, &self.caller, || finish(self.reply.as_ref()))
        } else {
            finish(self.reply.as_ref())
        };
        if let Some(pending) = hold {
            run(app, |rt| rt.engine.finish_mcp(pending, None))?;
        }
        result
    }
}
pub(crate) fn models(app: &AppHandle, id: String) -> ControlResponse {
    // A worker can ask for its catalog during thread/start on this
    // same connector. Don't hold up tool discovery waiting for that RPC.
    let names = run(app, |r| Ok(r.engine.connector.worker.clone()))
        .ok()
        .flatten()
        .and_then(|sender| {
            let (tx, rx) = mpsc::sync_channel(1);
            sender.send(codex::Work::Models(tx)).ok()?;
            rx.recv_timeout(Duration::from_secs(1)).ok()?.ok()
        })
        .map(|models| {
            models
                .into_iter()
                .map(|m| format!("{} ({})", m.id, m.efforts.join(", ")))
                .collect::<Vec<_>>()
                .join(", ")
        });
    ControlResponse::success(
        id,
        json!({"models":names,"claudeEfforts":claude::launch::efforts().join(", ")}),
    )
}
pub(crate) fn serve(
    app: &AppHandle,
    r: ControlRequest,
    pty: Option<u32>,
    stream: &dyn Channel,
    receipt: &mut Option<Receipt>,
) -> ControlResponse {
    if r.params["tool"] == "claude_wait" {
        let wake = pty.and_then(|pty| wake::hold(app, &r, pty, stream));
        return ControlResponse::success(r.id, json!({"wake":wake}));
    }
    if r.params["tool"] == "worker_models"
        && check_file(app, &r).is_ok()
        && stream.verify(&r).is_ok()
    {
        return models(app, r.id);
    }
    let source = match background::caller(app, &r, stream) {
        Ok(source) => source,
        Err(e) => return ControlResponse::success(r.id, json!({"error":true,"text":e.message})),
    };
    if source.is_none() && r.params["background"] == true {
        return ControlResponse::success(r.id, json!({"background":false}));
    }
    let value = match execute(app, &r, pty, stream, source, receipt) {
        Ok(text) => {
            json!({"error":false,"text":text,"receipt":receipt.as_ref().is_some_and(Receipt::needs_confirmation)})
        }
        Err(e) => {
            json!({"error":true,"text":format!("{} Check the request or ask the person for help.",e.message)})
        }
    };
    ControlResponse::success(r.id, value)
}

#[derive(Clone)]
struct Pane {
    surface: Surface,
    process: u32,
    sid: String,
    cwd: String,
    mode: LeadMode,
    working: bool,
    stopped_turn: bool,
    prompt: bool,
    retrying: bool,
    rewake: bool,
    submission: u64,
    id: Option<String>,
    kind: AgentKind,
}

impl Pane {
    fn observe_mode(&mut self, event: &str, payload: &Value) {
        if matches!(
            event,
            "SessionStart"
                | "UserPromptSubmit"
                | "PermissionRequest"
                | "Notification"
                | "PreToolUse"
                | "Stop"
                | "Interrupt"
        ) {
            if let Some(value) = payload["permission_mode"].as_str() {
                self.mode = LeadMode::from_claude(Some(value));
            }
        }
    }

    fn interrupt(&mut self, service: &Service, pty: u32) {
        self.submission += 1;
        self.working = false;
        self.stopped_turn = false;
        self.prompt = false;
        service.4.cancel(pty);
    }

    fn stop(&mut self, event: &str) {
        self.stopped_turn = self.working && event == "Stop";
        self.working = false;
        self.prompt = false;
    }

    fn before_tool(
        &mut self,
        service: &Service,
        pty: u32,
        process: u32,
        payload: &Value,
        core: Option<&mut Engine<Journal, Host>>,
    ) -> Result<()> {
        let server = &payload["mcp_server"];
        if self.kind != AgentKind::Claude
            || !matches!(self.surface, Surface::Pane { pty_id, .. } if pty_id == pty)
            || self.process != process
            || payload["session_id"] != self.sid
            || !payload["agent_id"].is_null()
            || (!server.is_null() && (server["name"] != "terax" || server["source"] != "user"))
            || !payload["tool_name"]
                .as_str()
                .is_some_and(crate::modules::agent::setup::claude_mcp_tool)
            || (!self.working && !self.stopped_turn)
        {
            return Err(unknown());
        }
        if let Some(id) = &self.id {
            let core = core.ok_or_else(unknown)?;
            if core.state.agent(id)?.surface != self.surface || core.state.interrupted(id) {
                return Err(unknown());
            }
            if self.stopped_turn {
                core.apply(Input::ClaudeContinued(id.clone()), now())?;
            }
        }
        self.observe_mode("PreToolUse", payload);
        service.4.cancel(pty);
        self.stopped_turn = false;
        self.working = true;
        self.prompt = false;
        Ok(())
    }

    // Polling cannot confirm a submission or resolve a permission prompt.
    fn can_retry(&self, state: &PtyState, pty: u32) -> bool {
        !self.rewake && !self.working && !self.prompt && state.agent_input_clean(pty)
    }
}

static PANES: LazyLock<Mutex<BTreeMap<u32, Pane>>> = LazyLock::new(Default::default);
fn panes() -> std::sync::MutexGuard<'static, BTreeMap<u32, Pane>> {
    PANES.lock().unwrap_or_else(|e| e.into_inner())
}
fn ancestry(r: &ControlRequest, shell: u32) -> Option<u32> {
    #[cfg(any(target_os = "macos", target_os = "linux"))]
    {
        use crate::modules::agent_events::ancestor;
        let pid = r.id.split_once('-')?.0.parse().ok()?;
        let parent = r.params["payload"]
            .get("process")
            .unwrap_or(&r.params["process"])
            .as_u64()?
            .try_into()
            .ok()?;
        if parent != shell && pid != parent && ancestor(pid, parent) && ancestor(parent, shell) {
            return Some(parent);
        }
    }
    None
}
fn foreground(parent: u32, process: u32, shell: u32) -> bool {
    #[cfg(any(target_os = "macos", target_os = "linux"))]
    {
        use crate::modules::agent_events::ancestor;
        process != shell && ancestor(parent, process) && ancestor(process, shell)
    }
    #[cfg(not(any(target_os = "macos", target_os = "linux")))]
    {
        false
    }
}
fn take_close(service: &Service, pty: u32) -> Option<Pane> {
    let pane = panes().remove(&pty)?;
    service.4.cancel(pty);
    // The durable record already opens stale. Do not send Ended during
    // shutdown, even if a hook and the PTY exit race one another.
    (!service.quitting()).then_some(pane)
}
pub(crate) fn close(app: &AppHandle, pty: u32) {
    if let Some(pane) = take_close(&app.state::<Service>(), pty) {
        let app = app.clone();
        tauri::async_runtime::spawn_blocking(move || {
            let _ = run(&app, |r| {
                if let Some(id) = pane.id {
                    if r.engine.state.agent(&id)?.surface == pane.surface
                        && !panes().values().any(|p| p.id.as_ref() == Some(&id))
                    {
                        end(r, id)?;
                    }
                }
                Ok(())
            });
        });
    }
}
fn end(rt: &mut Runtime, agent: String) -> Result<()> {
    if let Some(w) = &rt.engine.connector.worker {
        let _ = w.send(codex::Work::Forget(agent.clone()));
    }
    rt.engine
        .observe(Input::Ended { agent, error: None }, now())
}
pub(crate) fn hook(app: &AppHandle, r: &ControlRequest, target: &PaneTarget) -> Option<String> {
    if app.state::<Service>().quitting() {
        return None;
    }
    let kind = match r.params["agent"].as_str()? {
        "claude" => AgentKind::Claude,
        "codex" => AgentKind::Codex,
        _ => return None,
    };
    let event = r.params["event"].as_str()?;
    let payload = &r.params["payload"];
    let sid = payload["session_id"]
        .as_str()
        .or_else(|| payload["thread_id"].as_str())?
        .to_owned();
    if !valid_thread_id(&sid) || payload["agent_id"].is_string() {
        return None;
    }
    let hook_parent = ancestry(r, target.shell_pid)?;
    let pty = target.pty_id;
    let (tab, process) = app.state::<PtyState>().hook_tab(pty)?;
    // Installed hooks run inside a POSIX conditional. That shell can be
    // the CLI's direct parent. Anchor the identity at the foreground job.
    if !foreground(hook_parent, process, target.shell_pid) {
        return None;
    }
    let mut map = panes();
    if matches!(event, "SessionStart" | "UserPromptSubmit")
        && map
            .get(&pty)
            .is_none_or(|p| p.sid != sid || p.process != process)
    {
        let surface = Surface::Pane {
            window: target.owner.to_string(),
            tab_id: tab,
            leaf_id: r.caller.pane_id?,
            pty_id: pty,
        };
        let old = map.insert(
            pty,
            Pane {
                surface,
                process,
                sid: sid.clone(),
                cwd: payload["cwd"].as_str()?.into(),
                mode: LeadMode::Standard,
                working: false,
                stopped_turn: false,
                prompt: false,
                retrying: false,
                rewake: false,
                submission: 0,
                id: None,
                kind,
            },
        );
        app.state::<Service>().4.cancel(pty);
        drop(map);
        if let Some(id) = old.and_then(|p| p.id) {
            let _ = run(app, |rt| end(rt, id));
        }
        map = panes();
    }
    let pane = map
        .get_mut(&pty)
        .filter(|p| p.sid == sid && p.process == process && p.kind == kind)?;
    if event == "PreToolUse" {
        let service = app.state::<Service>();
        if pane.id.is_none() {
            // The first Terax call in this session may itself follow a blocked Stop.
            pane.before_tool(&service, pty, process, payload, None)
                .ok()?;
        } else {
            let submission = pane.submission;
            drop(map);
            run(app, |rt| {
                let mut map = panes();
                let pane = map
                    .get_mut(&pty)
                    .filter(|p| p.submission == submission)
                    .ok_or_else(unknown)?;
                pane.before_tool(&service, pty, process, payload, Some(&mut rt.engine))
            })
            .ok()?;
        }
        return None;
    }
    if kind == AgentKind::Claude && matches!(event, "SessionStart" | "Stop" | "UserPromptSubmit") {
        pane.rewake = payload["terax_rewake"] == true;
    }
    pane.observe_mode(event, payload);
    match event {
        "UserPromptSubmit" => {
            pane.submission += 1;
            app.state::<Service>().4.cancel(pty);
            if kind == AgentKind::Claude {
                app.state::<PtyState>().submitted(pty);
            }
            pane.working = true;
            pane.stopped_turn = false;
            pane.prompt = false;
        }
        "Interrupt" if kind == AgentKind::Claude => pane.interrupt(&app.state::<Service>(), pty),
        "Stop" | "StopFailure" => pane.stop(event),
        "PermissionRequest" => pane.prompt = true,
        "Notification"
            if matches!(
                payload["notification_type"].as_str(),
                Some("permission_prompt" | "elicitation_dialog")
            ) =>
        {
            pane.prompt = true
        }
        "SessionEnd" => {
            app.state::<Service>().4.cancel(pty);
            let id = map.remove(&pty)?.id?;
            drop(map);
            if app.state::<Service>().quitting() {
                return None;
            }
            let _ = run(app, |r| end(r, id));
            return None;
        }
        _ => {}
    }
    let mut p = pane.clone();
    drop(map);
    if p.id.is_none() && matches!(event, "SessionStart" | "UserPromptSubmit") {
        if kind == AgentKind::Codex {
            let app = app.clone();
            tauri::async_runtime::spawn_blocking(move || {
                let _ = resume_hook(&app, pty, &p);
            });
            return None;
        }
        if event == "SessionStart" {
            app.state::<PtyState>().submitted(pty);
        }
        p.id = resume_hook(app, pty, &p).ok();
    }
    if kind == AgentKind::Codex {
        return None;
    }
    let id = p.id?;
    let reason = run(app, |rt| {
        if rt.engine.state.agent(&id)?.surface != p.surface {
            return Err(unknown());
        }
        let current = panes()
            .get(&pty)
            .filter(|q| q.id.as_ref() == Some(&id) && q.submission == p.submission)
            .cloned()
            .ok_or_else(unknown)?;
        rt.engine.state.prefer_waiter(&id, current.rewake);
        typed_event(&mut rt.engine, &id, current.mode, event, payload)
    })
    .ok()??;
    if let Some(current) = panes()
        .get_mut(&pty)
        .filter(|q| q.id.as_ref() == Some(&id) && q.submission == p.submission)
    {
        current.working = true;
    }
    Some(reason)
}

fn known_lead(state: &State, p: &Pane) -> Option<String> {
    state
        .agents()
        .find(|a| {
            state.typed(&a.id)
                && a.kind == p.kind
                && match &a.native {
                    Some(NativeRef::Claude { session_id, .. }) => session_id == &p.sid,
                    Some(NativeRef::Codex { thread_id }) => thread_id == &p.sid,
                    Some(NativeRef::Antigravity { session_id }) => session_id == &p.sid,
                    None => false,
                }
        })
        .map(|a| a.id.clone())
}

fn resume_hook(app: &AppHandle, pty: u32, p: &Pane) -> Result<String> {
    let (id, project) = run(app, |rt| {
        let state = &rt.engine.state;
        let id = known_lead(state, p).ok_or_else(unknown)?;
        let project = state.agent(&id)?.project_root.clone();
        Ok((id, project))
    })?;
    let loc = location::resolve(
        app,
        &Workspace::Cwd {
            path: p.cwd.clone(),
        },
    )?;
    if loc.project != project {
        return Err(unknown());
    }
    let codex = if p.kind == AgentKind::Codex {
        let sender = codex::sender(app)?;
        let lead = codex::query(&sender, |tx| {
            codex::Work::ResumeLead(p.sid.clone(), p.cwd.clone(), tx)
        })?;
        Some((sender, lead))
    } else {
        None
    };
    run(app, |rt| {
        let mut map = panes();
        let current = map
            .get_mut(&pty)
            .filter(|q| {
                q.id.is_none()
                    && q.sid == p.sid
                    && q.process == p.process
                    && q.surface == p.surface
                    && q.kind == p.kind
            })
            .ok_or_else(unknown)?;
        if app.state::<Service>().quitting()
            || !app
                .state::<PtyState>()
                .hook_tab(pty)
                .is_some_and(|(_, pid)| pid == p.process)
        {
            return Err(unknown());
        }
        let core = &mut rt.engine;
        if known_lead(&core.state, current).as_ref() != Some(&id)
            || core.state.agent(&id)?.project_root != loc.project
        {
            return Err(unknown());
        }
        if let Some((sender, mut lead)) = codex {
            let session = lead.session.clone();
            lead.session.phase = AgentPhase::Starting;
            adopt_codex(core, &sender, loc, lead, p.surface.clone())?;
            core.apply(
                Input::Connected {
                    agent: id.clone(),
                    session,
                },
                now(),
            )?;
        } else {
            resume_claude(core, current, loc)?;
        }
        current.id = Some(id.clone());
        Ok(id)
    })
}
fn resume_claude(core: &mut Engine<Journal, Host>, p: &Pane, location: Location) -> Result<()> {
    let id = known_lead(&core.state, p).ok_or_else(unknown)?;
    let a = core.state.agent(&id)?;
    if a.project_root != location.project {
        return Err(unknown());
    }
    let session = Session {
        native: a.native.clone().ok_or_else(unknown)?,
        endpoint: "claude:pane".into(),
        access: None,
        phase: if p.working {
            AgentPhase::Working
        } else {
            AgentPhase::Idle
        },
    };
    // Adoption can dispatch a queued paste immediately, including when
    // SessionEnd previously removed the lead from the Claude connector.
    core.state.prefer_waiter(&id, p.rewake);
    core.connector
        .claude
        .as_mut()
        .ok_or_else(unknown)?
        .adopt(id);
    core.apply(
        Input::Adopt {
            session,
            location,
            surface: p.surface.clone(),
            mode: p.mode,
        },
        now(),
    )?;
    Ok(())
}

fn typed_event(
    core: &mut Engine<Journal, Host>,
    id: &str,
    mode: LeadMode,
    event: &str,
    p: &Value,
) -> Result<Option<String>> {
    let agent = id.to_string();
    core.observe(
        Input::ClaudeMode {
            agent: agent.clone(),
            mode,
        },
        now(),
    )?;
    match event {
        "Interrupt" => {
            core.observe(Input::Interrupted(agent), now())?;
        }
        "UserPromptSubmit" => {
            let prompt = p["prompt"].as_str().unwrap_or_default();
            if core.state.interrupted(id)
                && prompt.starts_with(terax_control_protocol::hook::REWAKE_PREFIX)
            {
                return Ok(None);
            }
            if let Some((mid, text)) = wake::feedback(prompt)
                .strip_prefix("[Terax ")
                .and_then(|s| s.split_once("] "))
            {
                if core.state.submission_matches(
                    id,
                    mid,
                    text,
                    prompt.starts_with(terax_control_protocol::hook::REWAKE_PREFIX),
                ) {
                    core.observe(
                        Input::Acknowledged {
                            agent: agent.clone(),
                            message: mid.into(),
                        },
                        now(),
                    )?;
                }
            }
            core.observe(Input::Working(agent), now())?;
        }
        "Stop" | "StopFailure"
            if core.holding() || core.state.agent(id)?.phase == AgentPhase::Working =>
        {
            if let Some(mid) = core.state.pending_continuation(id) {
                let message = mid.to_owned();
                let evidence = if p["stop_hook_active"] == true {
                    Input::Acknowledged {
                        agent: agent.clone(),
                        message,
                    }
                } else {
                    Input::SendFailed {
                        agent: agent.clone(),
                        message,
                        error: error(Code::AgentUnavailable, "Continuation not confirmed"),
                    }
                };
                core.observe(evidence, now())?;
            }
            if event == "Stop" && p["stop_hook_active"] == false {
                if let Some((message, text)) = core.state.stop_message(id) {
                    let delivery = Input::StopDelivery {
                        agent: agent.clone(),
                        message: message.clone(),
                    };
                    // Unrecorded, the same results would come a second time.
                    match core.apply(delivery, now()) {
                        Err(_) if core.unsaved() => {}
                        sent => {
                            sent?;
                            return Ok(Some(format!("[Terax {message}] {text}")));
                        }
                    }
                }
            }
            core.observe(
                Input::Finished {
                    agent,
                    status: if event == "Stop" {
                        TurnStatus::Completed
                    } else {
                        TurnStatus::Failed
                    },
                    text: p["last_assistant_message"]
                        .as_str()
                        .unwrap_or_default()
                        .into(),
                    continued: false,
                },
                now(),
            )?;
        }
        _ => {}
    }
    Ok(None)
}
fn pane_caller(app: &AppHandle, r: &ControlRequest, pty: u32) -> Result<(OrchAgent, LeadMode)> {
    let p = panes().get(&pty).cloned().ok_or_else(unknown)?;
    let t = app
        .state::<PtyState>()
        .pane_target(r.caller.pane_id.ok_or_else(unknown)?, Some(pty))
        .ok_or_else(unknown)?;
    let location = location::resolve(
        app,
        &Workspace::Cwd {
            path: p.cwd.clone(),
        },
    )?;
    let _ = mcp::parse(
        r.params["tool"].as_str().ok_or_else(unknown)?,
        r.params["args"].clone(),
        &p.cwd,
    )?;
    let session = match p.kind {
        AgentKind::Claude => {
            if !p.working
                || ancestry(r, t.shell_pid) != Some(p.process)
                || r.params["session"] != p.sid
            {
                return Err(unknown());
            }
            Session {
                native: NativeRef::Claude {
                    short_id: None,
                    session_id: p.sid.clone(),
                },
                endpoint: "claude:pane".into(),
                access: None,
                phase: AgentPhase::Working,
            }
        }
        _ => return Err(unknown()),
    };
    run(app, |rt| {
        let mut map = panes();
        let current = map
            .get_mut(&pty)
            .filter(|q| q.sid == p.sid && q.process == p.process && q.surface == p.surface)
            .ok_or_else(unknown)?;
        if let Some(id) = &current.id {
            rt.engine.apply(
                Input::ClaudeMode {
                    agent: id.clone(),
                    mode: current.mode,
                },
                now(),
            )?;
            return Ok((rt.engine.state.agent(id)?.clone(), current.mode));
        }
        let OrchResponse::Started { agent } = rt
            .engine
            .apply(
                Input::Adopt {
                    session,
                    location,
                    surface: p.surface,
                    mode: current.mode,
                },
                now(),
            )?
            .receive()?
        else {
            return Err(unknown());
        };
        if p.kind == AgentKind::Claude {
            if let Some(b) = &mut rt.engine.connector.claude {
                b.adopt(agent.id.clone());
            }
        }
        current.id = Some(agent.id.clone());
        rt.engine.state.prefer_waiter(&agent.id, current.rewake);
        Ok((*agent, current.mode))
    })
}

pub(super) fn paste(app: &AppHandle, id: &str, message: &str, text: &str) -> Result<()> {
    run(app, |r| {
        let s = &r.engine.state;
        let a = s.agent(id)?;
        let Surface::Pane { pty_id, .. } = a.surface else {
            return Err(unknown());
        };
        if !s.paste_matches(id, message, text) {
            return Ok(());
        }
        let mut map = panes();
        let pane = map
            .get_mut(&pty_id)
            .filter(|p| p.id.as_deref() == Some(id) && p.surface == a.surface);
        if let Some(p) = pane
            .filter(|p| a.phase == AgentPhase::Idle && a.observed == Observed::Live && !p.working)
        {
            if !p.rewake
                && !p.prompt
                && app.state::<PtyState>().paste_agent(
                    &a.surface,
                    p.process,
                    &format!("[Terax {message}] {text}"),
                )
            {
                return Ok(());
            }
            if !p.retrying && p.can_retry(&app.state::<PtyState>(), pty_id) {
                p.retrying = true;
                retry_when_ready(app.clone(), pty_id, id.to_owned());
            }
        }
        drop(map);
        r.engine
            .apply(
                Input::Requeue {
                    agent: id.into(),
                    message: message.into(),
                },
                now(),
            )
            .map(drop)
    })
}

// A hidden prompt or a saturated writer can clear without a new hook.
// Keep one waiter per pane, outside the engine and the Claude job pool.
fn retry_when_ready(app: AppHandle, pty: u32, id: String) {
    tauri::async_runtime::spawn(async move {
        loop {
            tokio::time::sleep(Duration::from_millis(650)).await;
            let pending = panes()
                .get(&pty)
                .filter(|p| p.id.as_ref() == Some(&id))
                .cloned();
            let Some(p) = pending else { return };
            let state = app.state::<PtyState>();
            if p.can_retry(&state, pty) && !state.agent_prompt_visible(&p.surface) {
                continue;
            }
            let _ = run(&app, |rt| {
                let mut map = panes();
                if let Some(p) = map.get_mut(&pty).filter(|p| p.id.as_ref() == Some(&id)) {
                    p.retrying = false;
                    if p.can_retry(&state, pty) {
                        rt.engine.state.retry_pane(&id);
                    }
                }
                Ok(())
            });
            return;
        }
    });
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn new_session_defaults_to_standard_and_only_reported_modes_replace_it() {
        let mut pane = Pane {
            surface: Surface::Headless,
            process: 1,
            sid: "session".into(),
            cwd: "/p".into(),
            mode: LeadMode::Standard,
            working: true,
            stopped_turn: false,
            prompt: true,
            retrying: false,
            rewake: true,
            submission: 1,
            id: Some("lead".into()),
            kind: AgentKind::Claude,
        };
        pane.observe_mode("SessionStart", &json!({}));
        assert_eq!(pane.mode, LeadMode::Standard);
        pane.observe_mode("UserPromptSubmit", &json!({"permission_mode":"auto"}));
        for event in [
            "Notification",
            "PermissionRequest",
            "Stop",
            "Interrupt",
            "UserPromptSubmit",
        ] {
            pane.observe_mode(event, &json!({}));
            assert_eq!(pane.mode, LeadMode::ClaudeAuto);
        }
        pane.observe_mode("Interrupt", &json!({"permission_mode":"acceptEdits"}));
        pane.interrupt(&Service::default(), 7);
        assert_eq!(pane.mode, LeadMode::ClaudeAutoEdits);
        assert!(!pane.working && !pane.prompt);
        assert_eq!(pane.submission, 2);
    }

    #[test]
    fn main_destruction_suppresses_end_but_an_ordinary_pane_close_does_not() {
        for (pty, quitting) in [(99101, false), (99102, true)] {
            let service = Service::default();
            service.destroyed("settings");
            if quitting {
                service.destroyed("main");
            }
            panes().insert(
                pty,
                Pane {
                    surface: Surface::Pane {
                        window: "main".into(),
                        tab_id: 1,
                        leaf_id: pty,
                        pty_id: pty,
                    },
                    process: 1,
                    sid: "session".into(),
                    cwd: "/project".into(),
                    mode: LeadMode::Standard,
                    working: false,
                    stopped_turn: false,
                    prompt: false,
                    retrying: false,
                    rewake: false,
                    submission: 0,
                    id: Some("lead".into()),
                    kind: AgentKind::Claude,
                },
            );
            let (tx, rx) = mpsc::channel();
            crate::modules::pty::destroy_test_pane(pty, move || {
                let _ = tx.send(take_close(&service, pty).and_then(|p| p.id));
            });
            assert_eq!(
                rx.try_recv().unwrap().as_deref(),
                (!quitting).then_some("lead")
            );
            assert!(!panes().contains_key(&pty));
        }
    }

    #[test]
    fn registered_paths_alone_do_not_make_a_project_open() {
        let mut loc = Location {
            project: "/main".into(),
            cwd: "/linked/src".into(),
            task_id: None,
        };
        assert!(in_open_project(&loc, &["/main".into()]));
        assert!(in_open_project(&loc, &["/linked".into()]));
        assert!(!in_open_project(&loc, &[]));
        loc.cwd = "/linked-elsewhere".into();
        assert!(!in_open_project(&loc, &["/linked".into(), String::new()]));
    }

    #[test]
    fn metadata_must_match_witness_exactly_once() {
        let p = json!({"tool":"agent_list","args":{},"meta":{"threadId":"t","callId":"c","x-codex-turn-metadata":{"thread_id":"t","turn_id":"turn"}}});
        let call = claim(&p, "/p", "t").unwrap();
        assert!(claim(&p, "/p", "u").is_err());
        let mut forged = p.clone();
        forged["meta"]["x-codex-turn-metadata"]["thread_id"] = json!("u");
        assert!(claim(&forged, "/p", "t").is_err());
        witness(call.clone(), "a".into());
        assert!(verify(call.clone(), "b").is_err());
        assert!(verify(call, "a").is_err());
    }
    #[test]
    fn identical_calls_require_distinct_item_ids() {
        let p = json!({"tool":"agent_list","args":{},"meta":{"threadId":"t","callId":"first","x-codex-turn-metadata":{"thread_id":"t","turn_id":"turn"}}});
        let a = claim(&p, "/p", "t").unwrap();
        let mut b = a.clone();
        b.key.call = "second".into();
        witness(b.clone(), "worker".into());
        witness(a.clone(), "worker".into());
        assert!(verify(a.clone(), "worker").is_ok());
        assert!(verify(b.clone(), "worker").is_ok());
        assert!(verify(a, "worker").is_err());
        assert!(verify(b, "worker").is_err());
    }
}
