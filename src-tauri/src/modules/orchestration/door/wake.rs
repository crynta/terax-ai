use super::*;
use crate::modules::{agent_events, workspace_state};
use std::io::{pipe, PipeReader, PipeWriter};
use std::time::Instant;
use terax_control_protocol::hook::{REWAKE_PREFIX, REWAKE_SECS};

struct Slot {
    agent: String,
    request: String,
    signal: Option<PipeWriter>,
}

#[derive(Default)]
pub(in crate::modules::orchestration) struct Waiters(Mutex<BTreeMap<u32, Slot>>);

struct Registration<'a> {
    book: &'a Waiters,
    pty: u32,
    request: &'a str,
}

impl Drop for Registration<'_> {
    fn drop(&mut self) {
        let mut slots = self.book.0.lock().unwrap();
        if slots
            .get(&self.pty)
            .is_some_and(|s| s.request == self.request)
        {
            slots.remove(&self.pty);
        }
    }
}

impl Waiters {
    pub(in crate::modules::orchestration) fn clear(&self) {
        self.0.lock().unwrap().clear();
    }

    pub(super) fn cancel(&self, pty: u32) {
        self.0.lock().unwrap().remove(&pty);
    }

    fn register<'a>(
        &'a self,
        pty: u32,
        agent: &str,
        request: &'a str,
    ) -> Option<(Registration<'a>, PipeReader)> {
        let (reader, writer) = pipe().ok()?;
        let mut slots = self.0.lock().unwrap();
        // Leave at least half the control connection budget for other calls.
        if slots.len() >= 16 && !slots.values().any(|slot| slot.agent == agent) {
            return None;
        }
        slots.retain(|_, slot| slot.agent != agent);
        slots.insert(
            pty,
            Slot {
                agent: agent.into(),
                request: request.into(),
                signal: Some(writer),
            },
        );
        Some((
            Registration {
                book: self,
                pty,
                request,
            },
            reader,
        ))
    }

    pub(in crate::modules::orchestration) fn notify(&self, state: &State) {
        for slot in self.0.lock().unwrap().values_mut() {
            if slot.signal.is_some() && state.wake_message(&slot.agent).is_some() {
                slot.signal.take();
            }
        }
    }
}

impl Registration<'_> {
    fn current(&self) -> bool {
        self.book
            .0
            .lock()
            .unwrap()
            .get(&self.pty)
            .is_some_and(|s| s.request == self.request)
    }

    fn rearm(&self) -> Option<PipeReader> {
        let (reader, writer) = pipe().ok()?;
        let mut slots = self.book.0.lock().unwrap();
        let slot = slots
            .get_mut(&self.pty)
            .filter(|s| s.request == self.request)?;
        slot.signal = Some(writer);
        Some(reader)
    }
}

fn verified(
    app: &AppHandle,
    r: &ControlRequest,
    pty: u32,
    stream: &dyn Channel,
) -> Option<(String, u32, u64)> {
    stream.verify(r).ok()??;
    let leaf = r.caller.pane_id?;
    let state = app.state::<PtyState>();
    let target = state.pane_target(leaf, Some(pty))?;
    let (tab, process) = state.hook_tab(pty)?;
    if !foreground(ancestry(r, target.shell_pid)?, process, target.shell_pid) {
        return None;
    }
    let context =
        serde_json::to_value(workspace_state::control_context(app, Some(leaf)).ok()?).ok()?;
    workspace_state::assistant::check_agent_leaf(
        app,
        context["space_id"].as_str()?,
        &crate::modules::workspace::WorkspaceEnv::Local,
        tab,
        leaf,
    )
    .ok()?;
    let map = panes();
    let p = map.get(&pty)?;
    if p.kind != AgentKind::Claude
        || p.sid != r.params["session"]
        || process != p.process
        || !p.rewake
    {
        return None;
    }
    Some((p.id.clone()?, process, p.submission))
}

pub(super) fn hold(
    app: &AppHandle,
    r: &ControlRequest,
    pty: u32,
    stream: &dyn Channel,
) -> Option<String> {
    let service = app.state::<Service>();
    let (id, pid, submission) = verified(app, r, pty, stream)?;
    let (registration, mut signal) = run(app, |rt| {
        let map = panes();
        let p = map.get(&pty).ok_or_else(unknown)?;
        if p.id.as_ref() != Some(&id)
            || p.process != pid
            || p.submission != submission
            || !p.rewake
            || rt.engine.state.interrupted(&id)
            || rt.engine.state.agent(&id)?.surface != p.surface
            || service.quitting()
        {
            return Err(unknown());
        }
        service.4.register(pty, &id, &r.id).ok_or_else(unknown)
    })
    .ok()?;
    if service.quitting() {
        return None;
    }
    agent_events::write_held(stream, r).ok()?;
    let deadline = Instant::now() + Duration::from_secs(REWAKE_SECS - 30);
    loop {
        if !stream.wait_for_signal(&signal, deadline.saturating_duration_since(Instant::now()))
            || !registration.current()
            || service.quitting()
            || verified(app, r, pty, stream)? != (id.clone(), pid, submission)
        {
            return None;
        }
        let result = run(app, |rt| {
            let map = panes();
            let pane = map.get(&pty).ok_or_else(unknown)?;
            let core = &mut rt.engine;
            if !registration.current()
                || service.quitting()
                || pane.id.as_ref() != Some(&id)
                || pane.working
                || pane.prompt
                || pane.process != pid
                || !pane.rewake
                || core.state.agent(&id)?.surface != pane.surface
                || stream.closed()
            {
                return Err(unknown());
            }
            // An agent_read receipt can consume a result between notification and handoff.
            let Some((message, text)) = core.state.wake_message(&id) else {
                signal = registration.rearm().ok_or_else(unknown)?;
                return Ok(None);
            };
            core.apply(
                Input::WakeDelivery {
                    agent: id.clone(),
                    message: message.clone(),
                },
                now(),
            )?;
            Ok(Some(format!("[Terax {message}] {text}")))
        })
        .ok()?;
        if result.is_some() {
            return result;
        }
    }
}

pub(super) fn feedback(prompt: &str) -> &str {
    let Some(body) = prompt.strip_prefix(REWAKE_PREFIX) else {
        return prompt;
    };
    body.strip_suffix("</system-reminder>")
        .unwrap_or(body)
        .trim_end_matches(['\r', '\n'])
}

#[cfg(all(test, any(target_os = "macos", target_os = "linux")))]
mod tests {
    use super::*;
    use std::os::unix::net::UnixStream;
    use terax_control_protocol::channel::unix::Socket;

    #[test]
    fn claude_escape_leaves_no_answer_failure_or_attention() {
        use crate::modules::state_stream::StateStream;
        use terax_control_protocol::hook::{normalize, AgentEvent, AgentName};
        use terax_state::agents::{
            reducer::{AgentState, ModelEvent},
            WindowAgents,
        };
        use terax_state::workspace::{
            persistence::{boot_workspace, BootOptions},
            Workspace,
        };

        let mut workspace = Workspace::new();
        boot_workspace(
            &mut workspace,
            BootOptions {
                explicit_launch_dir: Some("/project".into()),
                ..Default::default()
            },
        )
        .unwrap();
        let tab = workspace.spaces()[0].tabs[0].id;
        let stream = StateStream::default();
        stream.attention_update(|l| l.workspace(&workspace));
        let mut model = WindowAgents::default();
        model.open(1, Some(2), Some(tab));
        for (at, kind) in [(1, "UserPromptSubmit"), (2, "Interrupt")] {
            let event = AgentEvent {
                agent: AgentName::Claude,
                pty_id: 1,
                pane_id: 2,
                at,
                facts: normalize(
                    AgentName::Claude,
                    kind,
                    &json!({"session_id":"fixture","reason":"stop","permission_mode":"auto"}),
                )
                .unwrap(),
            };
            let update = model.apply(1, ModelEvent::Hook(&event), at);
            assert!(update.notification.is_none());
            let (agent, _, _) = model.session_panes().next().unwrap();
            stream.attention_update(|l| l.pane(agent, tab, Some(&event)));
            assert_eq!(
                agent.state,
                if at == 1 {
                    AgentState::Working
                } else {
                    AgentState::Idle
                }
            );
        }
        let snapshot = stream.attention_update(|l| json!(l.snapshot()));
        assert_eq!(snapshot["lines"], json!([]));
        assert_eq!(snapshot["working"], json!([]));
    }

    #[test]
    fn replacement_prompt_close_and_quit_wake_only_the_registered_socket() {
        let service = Service::default();
        let (_client, stream) = UnixStream::pair().unwrap();
        let socket = Socket::accept(stream).unwrap();
        let wait = |signal: &PipeReader| socket.wait_for_signal(signal, Duration::from_secs(1));
        let (old, first) = service.4.register(7, "lead", "a").unwrap();
        let (new, second) = service.4.register(7, "lead", "b").unwrap();
        assert!(wait(&first));
        assert!(!old.current());
        drop(old);
        assert!(new.current());
        assert!(!socket.wait_for_signal(&second, Duration::from_millis(5)));
        service.4.cancel(7);
        assert!(wait(&second) && !new.current());
        let (last, signal) = service.4.register(7, "lead", "c").unwrap();
        service.leaving();
        assert!(wait(&signal) && !last.current());
    }

    #[test]
    fn one_queued_result_signals_a_hidden_lead_without_a_terminal_write() {
        let (_client, stream) = UnixStream::pair().unwrap();
        let socket = Socket::accept(stream).unwrap();
        let mut state = State::default();
        let t = state
            .reduce(
                Input::Adopt {
                    session: Session {
                        native: NativeRef::Claude {
                            session_id: "lead".into(),
                            short_id: None,
                        },
                        endpoint: "claude:pane".into(),
                        phase: AgentPhase::Idle,
                        access: None,
                    },
                    location: Location {
                        project: "/p".into(),
                        cwd: "/p".into(),
                        task_id: None,
                    },
                    surface: Surface::Pane {
                        window: "main".into(),
                        tab_id: 1,
                        leaf_id: 7,
                        pty_id: 7,
                    },
                    mode: LeadMode::Standard,
                },
                1,
            )
            .unwrap();
        state = t.state;
        let OrchResponse::Started { agent } = t.response else {
            panic!()
        };
        let id = agent.id;
        state.prefer_waiter(&id, true);
        let book = Waiters::default();
        let (registration, signal) = book.register(7, &id, "request").unwrap();
        let t = state
            .reduce(
                Input::Request {
                    caller: Caller::Person,
                    location: None,
                    request: OrchRequest::Send {
                        agent: id.clone(),
                        text: "done".into(),
                        interrupt: false,
                    },
                },
                2,
            )
            .unwrap();
        assert!(t.effects.is_empty());
        book.notify(&t.state);
        assert!(socket.wait_for_signal(&signal, Duration::from_secs(1)));
        assert!(registration.current());
        let (message, text) = t.state.wake_message(&id).unwrap();
        assert_eq!(text, "done");
        let t = t
            .state
            .reduce(
                Input::WakeDelivery {
                    agent: id.clone(),
                    message,
                },
                3,
            )
            .unwrap();
        assert!(t.state.wake_message(&id).is_none());
    }

    #[test]
    fn verified_terax_tool_continues_the_same_turn_and_cancels_the_stop_waiter() {
        let dir = tempfile::tempdir().unwrap();
        let host = Host {
            worker: None,
            claude: None,
            antigravity: None,
            antigravity_agents: BTreeSet::new(),
            #[cfg(debug_assertions)]
            fake: None,
        };
        let mut core = Engine::open(
            Journal(dir.path().join("journal")),
            host,
            Limits::default(),
            now(),
        )
        .unwrap();
        let service = Service::default();
        let mut pane = Pane {
            surface: Surface::Pane {
                window: "main".into(),
                tab_id: 1,
                leaf_id: 7,
                pty_id: 7,
            },
            sid: "fixture".into(),
            process: 42,
            kind: AgentKind::Claude,
            cwd: "/p".into(),
            mode: LeadMode::Standard,
            working: false,
            stopped_turn: false,
            submission: 0,
            prompt: false,
            retrying: false,
            rewake: true,
            id: None,
        };
        let start = Input::Adopt {
            session: Session {
                native: NativeRef::Claude {
                    session_id: pane.sid.clone(),
                    short_id: None,
                },
                endpoint: "claude:pane".into(),
                phase: AgentPhase::Idle,
                access: None,
            },
            location: Location {
                project: "/p".into(),
                cwd: "/p".into(),
                task_id: None,
            },
            surface: pane.surface.clone(),
            mode: pane.mode,
        };
        let OrchResponse::Started { agent } = core.apply(start, now()).unwrap().receive().unwrap()
        else {
            panic!()
        };
        let id = agent.id;
        pane.id = Some(id.clone());
        core.state.prefer_waiter(&id, true);
        pane.working = true;
        pane.submission = 1;
        typed_event(
            &mut core,
            &id,
            pane.mode,
            "UserPromptSubmit",
            &json!({"prompt":"test"}),
        )
        .unwrap();
        let turn = core.state.turn(&id);
        pane.stop("Stop");
        typed_event(
            &mut core,
            &id,
            pane.mode,
            "Stop",
            &json!({"stop_hook_active":false}),
        )
        .unwrap();
        assert_eq!(core.state.agent(&id).unwrap().phase, AgentPhase::Idle);
        let tool = json!({"session_id":"fixture", "tool_name":"mcp__terax__agent_list",
            "mcp_server":{"name":"terax","source":"user"}});
        let mut first_call = pane.clone();
        first_call.id = None;
        first_call
            .before_tool(&service, 7, 42, &tool, None)
            .unwrap();
        assert!(first_call.working && first_call.id.is_none());
        let (waiter, _) = service.4.register(7, &id, "stop").unwrap();
        for (pid, invalid) in [
            (43, tool.clone()),
            (
                42,
                json!({"session_id":"other","tool_name":"mcp__terax__agent_list"}),
            ),
            (
                42,
                json!({"session_id":"fixture","tool_name":"mcp__terax__agent_list","agent_id":"sub"}),
            ),
            (42, json!({"session_id":"fixture","tool_name":"Bash"})),
            (
                42,
                json!({"session_id":"fixture","tool_name":"mcp__terax__agent_unknown"}),
            ),
            (
                42,
                json!({"session_id":"fixture","tool_name":"mcp__terax__agent_list","mcp_server":{"name":"terax","source":"project"}}),
            ),
        ] {
            assert!(pane
                .before_tool(&service, 7, pid, &invalid, Some(&mut core))
                .is_err());
            assert!(!pane.working && waiter.current());
        }
        pane.before_tool(&service, 7, 42, &tool, Some(&mut core))
            .unwrap();
        assert!(pane.working && !waiter.current());
        assert_eq!(pane.submission, 1);
        assert_eq!(core.state.turn(&id), turn);
        assert_eq!(core.state.agent(&id).unwrap().phase, AgentPhase::Working);
        typed_event(&mut core, &id, pane.mode, "PostToolUse", &tool).unwrap();
        pane.stop("Stop");
        typed_event(
            &mut core,
            &id,
            pane.mode,
            "Stop",
            &json!({"stop_hook_active":true}),
        )
        .unwrap();
        assert_eq!(core.state.agent(&id).unwrap().phase, AgentPhase::Idle);
        pane.interrupt(&service, 7);
        typed_event(
            &mut core,
            &id,
            pane.mode,
            "Interrupt",
            &json!({"reason":"stop"}),
        )
        .unwrap();
        assert!(pane
            .before_tool(&service, 7, 42, &tool, Some(&mut core))
            .is_err());
        assert!(!pane.working && core.state.interrupted(&id));
    }

    #[test]
    fn a_dead_peer_wins_even_when_a_result_becomes_ready() {
        let (client, stream) = UnixStream::pair().unwrap();
        let socket = Socket::accept(stream).unwrap();
        let (signal, writer) = pipe().unwrap();
        drop(client);
        drop(writer);
        assert!(!socket.wait_for_signal(&signal, Duration::from_secs(1)));
        assert!(socket.closed());
    }

    #[test]
    fn only_the_recorded_feedback_envelope_is_unwrapped() {
        let body = "[Terax msg_1] a\nb";
        assert_eq!(
            feedback(&format!("{REWAKE_PREFIX}{body}\n</system-reminder>")),
            body
        );
        assert_ne!(feedback(&format!("other {body}")), body);
    }
}
