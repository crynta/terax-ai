use super::*;
use journal::Store;
use std::cell::RefCell;
use std::rc::Rc;

fn tree() -> (State, String, String) {
    let mut s = state();
    let lead = start(&mut s, None);
    let worker = start(&mut s, Some(&lead));
    (s, lead, worker)
}

#[test]
fn auto_lead_starts_an_auto_worker_via_mcp() {
    let mut s = state();
    let mut adopt = pane(1, "verified", false);
    if let Input::Adopt { session, .. } = &mut adopt {
        session.native = NativeRef::Codex {
            thread_id: "verified".into(),
        };
        session.access = Some(AccessProfile {
            approvals: ApprovalMode::Auto,
            ..access()
        });
    }
    let (OrchResponse::Started { agent }, _) = step(&mut s, adopt) else {
        panic!()
    };
    let mcp::Call::Request(start) = mcp::parse(
        "agent_start",
        serde_json::json!({"kind":"claude","name":"review","task":"check"}),
        "/p",
    )
    .unwrap() else {
        panic!()
    };
    let (receipt, effects) = step(&mut s, as_agent(&agent.id, start));
    let [Effect::Start { agent: worker, .. }] = effects.as_slice() else {
        panic!()
    };
    assert_eq!(
        worker.access,
        Some(AccessProfile {
            approvals: ApprovalMode::Auto,
            ..access()
        })
    );
    assert!(tool_output(&s, &agent.id, receipt).contains("auto"));
}

#[test]
fn verified_claude_mode_changes_only_new_children_and_cannot_free_a_grandchild() {
    let mut s = state();
    s.limits.depth = 3;
    let mut adopt = pane(7, "auto", false);
    if let Input::Adopt { mode, .. } = &mut adopt {
        *mode = LeadMode::from_claude(Some("auto"));
    }
    let (OrchResponse::Started { agent }, _) = step(&mut s, adopt) else {
        panic!()
    };
    let lead = agent.id;
    let child = |s: &mut State, parent: &str| {
        let mcp::Call::Request(start) = mcp::parse(
            "agent_start",
            serde_json::json!({"kind":"claude","name":"review","task":"check"}),
            "/p",
        )
        .unwrap() else {
            panic!()
        };
        let (OrchResponse::Started { agent }, _) = step(s, as_agent(parent, start)) else {
            panic!()
        };
        agent.id
    };
    let first = child(&mut s, &lead);
    assert_eq!(
        s.launch_access(&first).unwrap().approvals,
        ApprovalMode::Auto
    );
    step(
        &mut s,
        Input::ClaudeMode {
            agent: lead.clone(),
            mode: LeadMode::Standard,
        },
    );
    let second = child(&mut s, &lead);
    assert_eq!(
        s.launch_access(&second).unwrap().approvals,
        ApprovalMode::Ask
    );
    assert_eq!(
        s.launch_access(&first).unwrap().approvals,
        ApprovalMode::Auto
    );
    step(
        &mut s,
        Input::Connected {
            agent: second.clone(),
            session: Session {
                access: None,
                ..session("worker")
            },
        },
    );
    step(
        &mut s,
        Input::ClaudeMode {
            agent: second.clone(),
            mode: LeadMode::ClaudeAuto,
        },
    );
    let third = child(&mut s, &second);
    assert_eq!(s.launch_access(&third), Some(access()));
}

#[test]
fn every_claude_hook_mode_has_an_explicit_delegation_limit() {
    for (name, approvals, fs) in [
        (Some("default"), ApprovalMode::Ask, FsAccess::WorkspaceWrite),
        (
            Some("acceptEdits"),
            ApprovalMode::AutoEdits,
            FsAccess::WorkspaceWrite,
        ),
        (Some("auto"), ApprovalMode::Auto, FsAccess::WorkspaceWrite),
        (
            Some("bypassPermissions"),
            ApprovalMode::Auto,
            FsAccess::WorkspaceWrite,
        ),
        (Some("dontAsk"), ApprovalMode::Ask, FsAccess::WorkspaceWrite),
        (Some("plan"), ApprovalMode::Ask, FsAccess::ReadOnly),
        (Some("unknown"), ApprovalMode::Ask, FsAccess::WorkspaceWrite),
        (None, ApprovalMode::Ask, FsAccess::WorkspaceWrite),
    ] {
        let mut s = state();
        let (OrchResponse::Started { agent }, _) = step(&mut s, pane(7, "mode", false)) else {
            panic!()
        };
        step(
            &mut s,
            Input::ClaudeMode {
                agent: agent.id.clone(),
                mode: LeadMode::from_claude(name),
            },
        );
        let mut req = request(None);
        req.access = Some(AccessProfile {
            fs: FsAccess::Full,
            network: false,
            approvals: ApprovalMode::Never,
        });
        let (_, effects) = step(&mut s, as_agent(&agent.id, OrchRequest::Start(req)));
        let [Effect::Start { agent, .. }] = effects.as_slice() else {
            panic!()
        };
        assert_eq!(
            agent.access,
            Some(AccessProfile {
                fs,
                network: false,
                approvals
            }),
            "{name:?}"
        );
    }
}

#[test]
fn codex_worker_terminal_override_is_visible_but_never_inherited_or_reapplied() {
    let mut s = state();
    s.connectors.push(ConnectorStatus {
        kind: AgentKind::Codex,
        available: true,
        version: None,
        reason: None,
    });
    let lead = start(&mut s, None);
    let mut req = request(Some(&lead));
    req.kind = AgentKind::Codex;
    let (OrchResponse::Started { agent }, _) = step(&mut s, person(OrchRequest::Start(req))) else {
        panic!()
    };
    let bind = |access| Input::Connected {
        agent: agent.id.clone(),
        session: Session {
            native: NativeRef::Codex {
                thread_id: "worker".into(),
            },
            access: Some(access),
            ..session("worker")
        },
    };
    step(&mut s, bind(access()));
    let wider = AccessProfile {
        approvals: ApprovalMode::Auto,
        ..access()
    };
    step(&mut s, bind(wider));
    assert_eq!(s.agent(&agent.id).unwrap().access, Some(wider));
    assert_eq!(s.launch_access(&agent.id), Some(access()));
    let mut req = request(None);
    req.access = Some(wider);
    let (OrchResponse::Started { agent: child }, _) =
        step(&mut s, as_agent(&agent.id, OrchRequest::Start(req)))
    else {
        panic!()
    };
    assert_eq!(s.launch_access(&child.id), Some(access()));
    let store = Memory::default();
    s.save(&store).unwrap();
    assert_eq!(
        State::load(&store, 20).unwrap().launch_access(&agent.id),
        Some(access())
    );
}

#[test]
fn idle_lead_with_a_dirty_gate_uses_the_waiter_without_a_paste() {
    let mut s = state();
    let (OrchResponse::Started { agent }, _) = step(&mut s, pane(1, "draft", false)) else {
        panic!()
    };
    let lead = agent.id;
    s.prefer_waiter(&lead, true);
    let worker = start(&mut s, Some(&lead));
    step(&mut s, finish(&lead, false));
    let (_, effects) = step(&mut s, finish(&worker, false));
    assert!(
        effects.is_empty(),
        "a hidden draft must not require a terminal paste"
    );
    assert_eq!(s.agent(&lead).unwrap().queued_messages, 1);
    let (message, text) = s.wake_message(&lead).unwrap();
    assert!(text.contains("test result"));
    step(
        &mut s,
        Input::WakeDelivery {
            agent: lead.clone(),
            message: message.clone(),
        },
    );
    assert_eq!(s.delivery(&message), Some(Delivery::Sent));
    assert!(s.wake_message(&lead).is_none());
    assert!(!s.paste_matches(&lead, &message, &text));
    assert!(!s.submission_matches(&lead, &message, "wrong", true));
    assert!(s.submission_matches(&lead, &message, &text, true));
    step(
        &mut s,
        Input::Acknowledged {
            agent: lead.clone(),
            message: message.clone(),
        },
    );
    assert_eq!(s.delivery(&message), Some(Delivery::Acknowledged));
}

#[test]
fn read_before_handoff_consumes_only_the_read_turn_and_a_silent_send_expires() {
    let mut s = state();
    let (OrchResponse::Started { agent }, _) = step(&mut s, pane(1, "read", false)) else {
        panic!()
    };
    let id = agent.id;
    s.prefer_waiter(&id, true);
    let worker = start(&mut s, Some(&id));
    step(&mut s, finish(&id, false));
    step(&mut s, finish(&worker, false));
    assert!(s.wake_message(&id).is_some());
    step(
        &mut s,
        as_agent(
            &id,
            OrchRequest::Read {
                agent: worker.clone(),
                turn: None,
                max_bytes: None,
            },
        ),
    );
    assert!(s.wake_message(&id).is_none());
    step(&mut s, person(send(&id)));
    let (message, _) = s.wake_message(&id).unwrap();
    step(
        &mut s,
        Input::WakeDelivery {
            agent: id.clone(),
            message: message.clone(),
        },
    );
    s = s.reduce(Input::CheckDeadlines, 30010).unwrap().state;
    assert_eq!(s.delivery(&message), Some(Delivery::Queued));
    assert!(s.wake_message(&id).is_none());
    step(&mut s, Input::Working(worker.clone()));
    step(&mut s, finish(&worker, false));
    assert_ne!(s.wake_message(&id).unwrap().0, message);
}

#[test]
fn a_missing_receipt_goes_manual_and_unblocks_only_new_results() {
    let mut s = state();
    let (OrchResponse::Started { agent }, _) = step(&mut s, pane(1, "idle", false)) else {
        panic!()
    };
    let lead = agent.id;
    s.prefer_waiter(&lead, true);
    s.batch_wakes = true;
    let a = start(&mut s, Some(&lead));
    let b = start(&mut s, Some(&lead));
    step(&mut s, finish(&lead, false));
    step(&mut s, finish(&a, false));
    step(&mut s, finish(&b, false));
    assert!(s.wake_message(&lead).is_none());
    step(&mut s, Input::FlushResults);
    let (message, text) = s.wake_message(&lead).unwrap();
    assert!(text.contains(&a) && text.contains(&b));
    step(
        &mut s,
        Input::WakeDelivery {
            agent: lead.clone(),
            message: message.clone(),
        },
    );
    step(&mut s, Input::Working(b.clone()));
    step(&mut s, finish(&b, false));
    step(&mut s, Input::FlushResults);
    assert!(s.wake_message(&lead).is_none());
    s = s
        .reduce(Input::CheckDeadlines, s.next_deadline().unwrap())
        .unwrap()
        .state;
    assert_eq!(s.delivery(&message), Some(Delivery::Queued));
    let (next, text) = s.wake_message(&lead).unwrap();
    assert_ne!(next, message);
    assert!(text.contains(&b) && !text.contains(&a));
    let store = Memory::default();
    s.save(&store).unwrap();
    s = State::load(&store, 40000).unwrap();
    s.prefer_waiter(&lead, true);
    let mut resume = pane(2, "idle", false);
    if let Input::Adopt { session, .. } = &mut resume {
        session.phase = AgentPhase::Idle;
    }
    let (_, effects) = step(&mut s, resume);
    assert!(effects.is_empty());
    assert_eq!(s.wake_message(&lead).unwrap().0, next);
}

#[test]
fn worker_loss_and_crash_report_once_and_intentional_stop_is_silent() {
    for lost in [false, true] {
        let (mut s, lead, worker) = tree();
        step(&mut s, finish(&lead, false));
        let input = if lost {
            step(&mut s, disconnect("test"));
            let mut session = session(&lead);
            session.phase = AgentPhase::Idle;
            Input::Reconcile {
                endpoint: "test".into(),
                sessions: vec![session],
            }
        } else {
            Input::Ended {
                agent: worker.clone(),
                error: Some(error(Code::AgentUnavailable, "worker process exited 42")),
            }
        };
        let (_, effects) = step(&mut s, input);
        let reason = if lost { "lost" } else { "exited 42" };
        assert!(matches!(&effects[..], [Effect::Send { text, .. }] if text.contains(reason)));
        assert!(step(&mut s, end(&worker)).1.is_empty());
    }
    let (mut s, lead, worker) = tree();
    step(&mut s, finish(&lead, false));
    step(&mut s, stop(&worker));
    assert!(step(&mut s, end(&worker)).1.is_empty());
    assert!(s.agent(&worker).unwrap().last_result.is_none());
}

#[test]
fn a_busy_lead_never_receives_an_obsolete_prompt_notice() {
    for ends in [false, true] {
        let mut s = state();
        let (OrchResponse::Started { agent }, _) = step(&mut s, pane(1, "busy", false)) else {
            panic!()
        };
        let lead = agent.id;
        let worker = start(&mut s, Some(&lead));
        step(&mut s, prompt(&worker));
        s = s.reduce(Input::CheckDeadlines, 30010).unwrap().state;
        assert!(s.stop_message(&lead).unwrap().1.contains("is waiting"));
        let store = Memory::default();
        s.save(&store).unwrap();
        assert_eq!(
            State::load(&store, 30011)
                .unwrap()
                .agent(&lead)
                .unwrap()
                .queued_messages,
            0
        );
        if ends {
            step(&mut s, stop(&worker));
            step(&mut s, end(&worker));
        } else {
            let key = s.prompt_keys().next().unwrap().clone();
            step(&mut s, Input::Resolved(key));
        }
        assert_eq!(s.agent(&lead).unwrap().queued_messages, 0);
        assert!(s.stop_message(&lead).is_none());
    }
}

#[test]
fn only_waiter_evidence_ignores_trailing_whitespace() {
    for waiter in [true, false] {
        let mut s = state();
        let (OrchResponse::Started { agent }, _) = step(&mut s, pane(1, "trim", false)) else {
            panic!()
        };
        let lead = agent.id;
        s.prefer_waiter(&lead, waiter);
        step(&mut s, finish(&lead, false));
        let text = "first\nsecond \r\n ";
        let (OrchResponse::Sent { message, .. }, _) = step(
            &mut s,
            person(OrchRequest::Send {
                agent: lead.clone(),
                text: text.into(),
                interrupt: false,
            }),
        ) else {
            panic!()
        };
        if waiter {
            step(
                &mut s,
                Input::WakeDelivery {
                    agent: lead.clone(),
                    message: message.clone(),
                },
            );
        }
        assert!(s.submission_matches(&lead, &message, text, waiter));
        assert_eq!(
            s.submission_matches(&lead, &message, text.trim_end(), waiter),
            waiter
        );
        assert!(!s.submission_matches(&lead, &message, "first second", waiter));
    }
}

#[test]
fn continued_turn_preserves_uncertain_delivery_and_wakes_once_for_new_work() {
    let mut s = state();
    let (OrchResponse::Started { agent }, _) = step(&mut s, pane(1, "continued", false)) else {
        panic!()
    };
    let id = agent.id;
    s.prefer_waiter(&id, true);
    let worker = start(&mut s, Some(&id));
    step(&mut s, finish(&id, false));
    step(&mut s, finish(&worker, false));
    let (old, _) = s.wake_message(&id).unwrap();
    step(
        &mut s,
        Input::WakeDelivery {
            agent: id.clone(),
            message: old.clone(),
        },
    );
    let turn = s.turn(&id);
    assert!(step(&mut s, Input::ClaudeContinued(id.clone()))
        .1
        .is_empty());
    assert_eq!(s.turn(&id), turn);
    assert_eq!(s.delivery(&old), Some(Delivery::Sent));
    step(&mut s, Input::Working(worker.clone()));
    assert!(step(&mut s, finish(&worker, false)).1.is_empty());
    assert!(s.wake_message(&id).is_none());
    step(&mut s, finish(&id, false));
    assert!(s.wake_message(&id).is_none());
    s = s.reduce(Input::CheckDeadlines, 30010).unwrap().state;
    assert_eq!(s.delivery(&old), Some(Delivery::Queued));
    let (mid, text) = s.wake_message(&id).unwrap();
    assert!(text.contains("turn 2") && !text.contains("turn 1"));
    step(
        &mut s,
        Input::WakeDelivery {
            agent: id.clone(),
            message: mid.clone(),
        },
    );
    step(
        &mut s,
        Input::Acknowledged {
            agent: id.clone(),
            message: mid,
        },
    );
    assert!(s.wake_message(&id).is_none());
    step(&mut s, Input::Interrupted(id.clone()));
    assert!(s.reduce(Input::ClaudeContinued(id.clone()), 30011).is_err());
    assert!(s.interrupted(&id));
}

#[test]
fn escape_keeps_unsent_results_until_the_person_starts_another_turn() {
    for continuation in [false, true] {
        let mut s = state();
        let (OrchResponse::Started { agent }, _) = step(&mut s, pane(1, "esc", false)) else {
            panic!()
        };
        let lead = agent.id;
        s.prefer_waiter(&lead, true);
        let old = start(&mut s, Some(&lead));
        let new = start(&mut s, Some(&lead));
        step(&mut s, finish(&old, false));
        let (mid, _) = s.stop_message(&lead).unwrap();
        let delivery = if continuation {
            Input::StopDelivery {
                agent: lead.clone(),
                message: mid.clone(),
            }
        } else {
            step(&mut s, finish(&lead, false));
            Input::WakeDelivery {
                agent: lead.clone(),
                message: mid.clone(),
            }
        };
        step(&mut s, delivery);
        let before = s.agent(&lead).unwrap().last_result.clone();
        let (_, effects) = step(&mut s, Input::Interrupted(lead.clone()));
        assert!(effects.is_empty());
        assert_eq!(s.agent(&lead).unwrap().phase, AgentPhase::Idle);
        assert_eq!(s.agent(&lead).unwrap().last_result, before);
        assert_eq!(s.delivery(&mid), Some(Delivery::Queued));
        assert!(s.pending_continuation(&lead).is_none());
        assert!(step(&mut s, finish(&new, false)).1.is_empty());
        assert!(s.wake_message(&lead).is_none());
        let list = step(
            &mut s,
            as_agent(
                &lead,
                OrchRequest::List {
                    include_ended: false,
                },
            ),
        )
        .0;
        assert!(tool_output(&s, &lead, list).contains("agent_read"));
        step(&mut s, Input::Working(lead.clone()));
        let (_, text) = s.stop_message(&lead).unwrap();
        assert!(text.contains(&new) && !text.contains(&old));
    }
}

#[test]
fn only_a_still_pending_prompt_gets_one_notice_and_no_answer_authority() {
    for resolved in [false, true] {
        let (mut s, lead, worker) = tree();
        step(&mut s, finish(&lead, false));
        step(&mut s, prompt(&worker));
        assert_eq!(s.next_deadline(), Some(30010));
        if resolved {
            let key = s.prompt_keys().next().unwrap().clone();
            step(&mut s, Input::Resolved(key));
        }
        let mut t = s.reduce(Input::CheckDeadlines, 30009).unwrap();
        assert!(t.effects.is_empty());
        t = t.state.reduce(Input::CheckDeadlines, 30010).unwrap();
        if resolved {
            assert!(t.effects.is_empty());
        } else {
            assert!(
                matches!(&t.effects[..], [Effect::Send {text, ..}] if text.contains(&worker) && text.contains("Only the person") && !text.contains("write"))
            );
            assert!(t
                .state
                .reduce(Input::CheckDeadlines, 30011)
                .unwrap()
                .effects
                .is_empty());
        }
    }
}

fn disconnect(endpoint: &str) -> Input {
    Input::Disconnected {
        endpoint: endpoint.into(),
        reason: "offline".into(),
    }
}

fn prompt(id: &str) -> Input {
    Input::Prompt {
        key: PromptKey {
            endpoint: "test".into(),
            native: format!("native-{id}"),
            request: "r".into(),
        },
        prompt: PromptKind::Permissions {
            summary: "write".into(),
        },
        choices: vec![PromptChoice::Deny],
    }
}

fn answer(s: &State) -> Input {
    person(OrchRequest::AnswerPrompt {
        prompt: s.prompts().next().unwrap().id.clone(),
        answer: PromptAnswer::Deny { message: None },
    })
}

fn stop(id: &str) -> Input {
    person(OrchRequest::Stop {
        agent: id.into(),
        descendants: Descendants::Detach,
    })
}

fn wait(id: &str, after: Option<u64>) -> OrchRequest {
    OrchRequest::Wait {
        agents: vec![id.into()],
        timeout_secs: 10,
        after,
    }
}

fn cursor(s: &mut State, id: &str) -> u64 {
    let (OrchResponse::Waited { cursor, .. }, _) = step(s, person(wait(id, None))) else {
        panic!()
    };
    cursor
}

#[derive(Default, Clone)]
struct Memory(Rc<RefCell<Vec<Vec<u8>>>>);
impl Store for Memory {
    fn load(&self) -> std::io::Result<Option<Vec<u8>>> {
        Ok(self.0.borrow().last().cloned())
    }
    fn replace(&self, bytes: &[u8]) -> std::io::Result<()> {
        self.0.borrow_mut().push(bytes.into());
        Ok(())
    }
    fn set_aside(&self, _: &str) -> std::io::Result<String> {
        panic!("unexpected")
    }
}

#[derive(Default)]
struct Script {
    inputs: Vec<Input>,
    sent: Vec<String>,
    endpoints: Vec<String>,
}
impl Connector for Script {
    fn statuses(&self) -> Vec<ConnectorStatus> {
        state().connectors
    }
    fn execute(&mut self, effect: Effect) -> Vec<Input> {
        if let Effect::Send { text, .. } = effect {
            self.sent.push(text)
        }
        std::mem::take(&mut self.inputs)
    }
    fn reconcile(&mut self, endpoint: &str) -> Result<Vec<Session>> {
        self.endpoints.push(endpoint.into());
        if endpoint == "a" {
            Err(error(Code::ConnectorDown, "offline"))
        } else {
            Ok(vec![])
        }
    }
}

fn engine(s: State) -> Engine<Memory, Script> {
    let mut e = Engine::open(Memory::default(), Script::default(), Limits::default(), 0).unwrap();
    e.state = s;
    e
}

#[test]
fn mcp_wait_and_read_require_a_receipt_even_on_retry_after_restart() {
    let (s, lead, worker) = tree();
    let mut e = engine(s);
    let (waiting, hold) = e
        .prepare_mcp(lead.clone(), wait(&worker, None), at("/p"), 20)
        .unwrap();
    e.apply(finish(&worker, false), 21).unwrap();
    let reply = waiting.receive().unwrap();
    assert!(matches!(
        reply,
        OrchResponse::Waited {
            timed_out: false,
            ..
        }
    ));
    assert_eq!(e.state.received_turn(&worker), None);
    e.finish_mcp(hold.unwrap(), None).unwrap();
    e.apply(Input::Working(worker.clone()), 22).unwrap();
    e.apply(finish(&worker, false), 23).unwrap();
    let read = || OrchRequest::Read {
        agent: worker.clone(),
        turn: Some(1),
        max_bytes: None,
    };
    let prepare = |e: &mut Engine<Memory, Script>| {
        let (reply, hold) = e.prepare_mcp(lead.clone(), read(), at("/p"), 24).unwrap();
        (reply.receive().unwrap(), hold.unwrap())
    };
    // Both output streams closed before acknowledging. Only the journal survives.
    let (first, _lost) = prepare(&mut e);
    let store = Memory::default();
    e.state.save(&store).unwrap();
    let mut e = Engine::open(store, Script::default(), Limits::default(), 25).unwrap();
    e.apply(
        Input::Connected {
            agent: lead.clone(),
            session: session(&lead),
        },
        26,
    )
    .unwrap();
    let (retry, hold) = prepare(&mut e);
    assert_eq!(first, retry);
    assert!(matches!(
        retry,
        OrchResponse::ReadResult {
            result: Some(TurnResult { turn: 1, .. }),
            ..
        }
    ));
    e.finish_mcp(hold, Some(&retry)).unwrap();
    assert_eq!(e.state.received_turn(&worker), Some(1));
    let (missing, hold) = prepare(&mut e);
    e.finish_mcp(hold, None).unwrap();
    assert!(matches!(
        missing,
        OrchResponse::ReadResult { result: None, .. }
    ));
    assert_eq!(e.state.agent(&lead).unwrap().queued_messages, 1);
}

#[test]
fn mcp_wait_cursor_advances_only_through_the_returned_turn() {
    let (s, lead, worker) = tree();
    let mut e = engine(s);
    for turn in 1..=32 {
        if turn > 1 {
            e.apply(Input::Working(worker.clone()), 30).unwrap();
        }
        e.apply(
            Input::Finished {
                agent: worker.clone(),
                status: TurnStatus::Completed,
                text: "x".repeat(2048),
                continued: false,
            },
            31,
        )
        .unwrap();
    }
    let mut after = None;
    for turn in 1..=32 {
        let (reply, hold) = e
            .prepare_mcp(lead.clone(), wait(&worker, after), at("/p"), 32)
            .unwrap();
        let response = reply.receive().unwrap();
        let OrchResponse::Waited { events, cursor, .. } = &response else {
            panic!()
        };
        assert!(
            matches!(events.as_slice(), [OrchEvent::TurnFinished { result, .. }] if result.turn == turn)
        );
        after = Some(*cursor);
        assert_ne!(e.state.received_turn(&worker), Some(turn));
        e.finish_mcp(hold.unwrap(), Some(&response)).unwrap();
        assert_eq!(e.state.received_turn(&worker), Some(turn));
    }
    assert_eq!(e.state.agent(&lead).unwrap().queued_messages, 0);
}

#[test]
fn mcp_receipt_excludes_stop_and_flush_until_confirmation_or_abandon() {
    for confirmed in [false, true] {
        let mut s = state();
        let (OrchResponse::Started { agent }, _) = step(&mut s, pane(1, "lead", false)) else {
            panic!()
        };
        let lead = agent.id;
        let worker = start(&mut s, Some(&lead));
        let mut e = engine(s);
        let (reply, hold) = e
            .prepare_mcp(lead.clone(), wait(&worker, None), at("/p"), 20)
            .unwrap();
        e.apply(finish(&worker, false), 21).unwrap();
        let result = reply.receive().unwrap();
        assert!(e.state.stop_message(&lead).is_none());
        e.apply(finish(&lead, false), 22).unwrap();
        e.apply(Input::FlushResults, 23).unwrap();
        assert!(e.connector.sent.is_empty());
        e.finish_mcp(hold.unwrap(), confirmed.then_some(&result))
            .unwrap();
        e.apply(Input::FlushResults, 24).unwrap();
        assert_eq!(e.connector.sent.len(), usize::from(!confirmed));
    }
}

#[test]
fn mcp_read_does_not_strand_the_other_worker_in_a_batch() {
    let (mut s, lead, worker) = tree();
    let other = start(&mut s, Some(&lead));
    let mut e = engine(s);
    for id in [&worker, &other] {
        e.apply(finish(id, false), 21).unwrap();
    }
    let read = OrchRequest::Read {
        agent: worker.clone(),
        turn: None,
        max_bytes: None,
    };
    let (reply, hold) = e.prepare_mcp(lead.clone(), read, at("/p"), 22).unwrap();
    e.apply(finish(&lead, false), 23).unwrap();
    assert!(e.connector.sent.is_empty());
    e.finish_mcp(hold.unwrap(), Some(&reply.receive().unwrap()))
        .unwrap();
    e.apply(Input::FlushResults, 24).unwrap();
    assert_eq!(e.connector.sent.len(), 1);
    assert!(e.connector.sent[0].contains(&other) && !e.connector.sent[0].contains(&worker));
}

#[test]
fn read_after_batch_dispatch_preserves_the_exact_paste_until_the_hook() {
    let (mut s, lead, worker) = tree();
    let other = start(&mut s, Some(&lead));
    for id in [&worker, &other] {
        step(&mut s, finish(id, false));
    }
    let (_, effects) = step(&mut s, finish(&lead, false));
    let [Effect::Send { message, text, .. }] = &effects[..] else {
        panic!()
    };
    let mut e = engine(s);
    let read = OrchRequest::Read {
        agent: worker.clone(),
        turn: None,
        max_bytes: None,
    };
    let (reply, hold) = e.prepare_mcp(lead.clone(), read, at("/p"), 23).unwrap();
    e.finish_mcp(hold.unwrap(), Some(&reply.receive().unwrap()))
        .unwrap();
    for input in [
        Input::Requeue {
            agent: lead.clone(),
            message: message.clone(),
        },
        Input::SendFailed {
            agent: lead.clone(),
            message: message.clone(),
            error: error(Code::ConnectorDown, "test disconnect"),
        },
    ] {
        let mut retry = engine(e.state.clone());
        let refused = matches!(input, Input::Requeue { .. });
        retry.apply(input, 24).unwrap();
        retry.apply(Input::Working(lead.clone()), 25).unwrap();
        retry.apply(finish(&lead, false), 26).unwrap();
        if !refused {
            assert!(retry.connector.sent.is_empty());
            assert_eq!(retry.state.agent(&lead).unwrap().queued_messages, 1);
            assert_eq!(retry.state.received_turn(&worker), Some(1));
            assert_eq!(retry.state.received_turn(&other), None);
            continue;
        }
        assert_eq!(retry.connector.sent.len(), 1);
        assert!(
            retry.connector.sent[0].contains(&other) && !retry.connector.sent[0].contains(&worker)
        );
    }
    assert!(e.state.paste_matches(&lead, message, text));
    e.apply(
        Input::Acknowledged {
            agent: lead,
            message: message.clone(),
        },
        24,
    )
    .unwrap();
    assert_eq!(e.state.received_turn(&other), Some(1));
    assert_eq!(e.state.delivery(message), Some(Delivery::Acknowledged));
}

#[test]
fn busy_lead_gets_all_workers_in_one_bounded_wake() {
    let (mut s, lead, a) = tree();
    let b = start(&mut s, Some(&lead));
    s.limits.message_bytes = 128;
    for id in [&a, &b] {
        let mut input = finish(id, false);
        if let Input::Finished { text, .. } = &mut input {
            *text = "λ".repeat(2000);
        }
        assert!(step(&mut s, input).1.is_empty());
    }
    assert!(step(&mut s, finish(&lead, true)).1.is_empty());
    assert_eq!(s.agent(&lead).unwrap().queued_messages, 1);
    let (_, effects) = step(&mut s, finish(&lead, false));
    let [Effect::Send { text, .. }] = &effects[..] else {
        panic!()
    };
    assert!(text.contains(&a) && text.contains(&b) && text.len() <= 128);
}

#[test]
fn repeated_worker_turns_and_followups_survive_a_busy_review() {
    let (mut s, lead, w) = tree();
    for round in 1..=2 {
        step(&mut s, as_agent(&lead, send(&w)));
        step(&mut s, Input::Working(w.clone()));
        let mut input = finish(&w, false);
        if let Input::Finished { text, .. } = &mut input {
            *text = format!("round {round}");
        }
        step(&mut s, input);
    }
    let (_, effects) = step(&mut s, finish(&lead, false));
    assert!(
        matches!(&effects[..],[Effect::Send{text,..}] if text.contains("round 1")&&text.contains("round 2"))
    );
}

#[test]
fn only_the_leads_own_read_or_wait_consumes_the_matching_result() {
    for poll in [true, false] {
        let (mut s, lead, w) = tree();
        let other = start(&mut s, Some(&lead));
        let mut e = engine(s);
        for id in [&w, &other] {
            e.apply(finish(id, false), 20).unwrap();
        }
        let read = |id: &str| OrchRequest::Read {
            agent: id.into(),
            turn: None,
            max_bytes: None,
        };
        e.apply(person(read(&other)), 21).unwrap();
        let response = e
            .apply(
                as_agent(&lead, if poll { wait(&w, None) } else { read(&w) }),
                21,
            )
            .unwrap()
            .receive()
            .unwrap();
        assert!(matches!(
            response,
            OrchResponse::ReadResult {
                result: Some(_),
                ..
            } | OrchResponse::Waited {
                timed_out: false,
                ..
            }
        ));
        e.apply(finish(&lead, false), 22).unwrap();
        assert_eq!(e.connector.sent.len(), 1);
        assert!(e.connector.sent[0].contains(&other) && !e.connector.sent[0].contains(&w));
    }
}

#[test]
fn waiting_lead_gets_the_result_without_a_second_push() {
    for idle in [false, true] {
        let (mut s, lead, w) = tree();
        if idle {
            step(&mut s, finish(&lead, false));
        }
        let after = cursor(&mut s, &w);
        let mut e = engine(s);
        let waiting = e.apply(as_agent(&lead, wait(&w, Some(after))), 20).unwrap();
        e.apply(finish(&w, false), 21).unwrap();
        assert!(matches!(
            waiting.receive().unwrap(),
            OrchResponse::Waited {
                timed_out: false,
                ..
            }
        ));
        if !idle {
            e.apply(finish(&lead, false), 22).unwrap();
        }
        assert!(e.connector.sent.is_empty());
    }
}

#[test]
fn rolling_message_limit_is_per_root_and_a_person_can_reset_it() {
    let (mut s, root, w) = tree();
    let child = start(&mut s, Some(&w));
    let mut e = engine(s);
    for n in 0..60 {
        let input = if n % 2 == 0 {
            as_agent(&root, send(&w))
        } else {
            as_agent(&child, send(&w))
        };
        e.apply(input, 10 + n).unwrap();
    }
    let next = as_agent(&w, send(&root));
    assert_eq!(
        e.apply(next.clone(), 70).err().unwrap().code,
        Code::BudgetExceeded
    );
    assert_eq!(
        e.state.agent(&root).unwrap().error.as_ref().unwrap().code,
        Code::BudgetExceeded
    );
    e.apply(next.clone(), 3_600_010).unwrap();
    assert_eq!(
        e.apply(next.clone(), 3_600_010).err().unwrap().code,
        Code::BudgetExceeded
    );
    e.apply(person(send(&child)), 3_600_010).unwrap();
    assert!(e.state.agent(&root).unwrap().error.is_none());
    for _ in 0..60 {
        e.apply(next.clone(), 3_600_010).unwrap();
    }
}

#[test]
fn stale_agents_count_but_do_not_block_other_starts() {
    let (mut s, lead, w) = tree();
    step(&mut s, disconnect("test"));
    refusal(
        &s,
        as_agent(&lead, OrchRequest::Start(request(None))),
        Code::ConnectorDown,
    );
    let fresh = start(&mut s, None);
    s.limits.per_project = 1;
    refusal(
        &s,
        as_agent(&fresh, OrchRequest::Start(request(None))),
        Code::CapReached,
    );
    s.limits.per_project = 2;
    start(&mut s, Some(&fresh));
    assert_ne!(s.agent(&w).unwrap().observed, Observed::Live);
}

#[test]
fn forgetting_stale_agent_cleans_prompts_and_leaves_workers_alone() {
    let (mut s, lead, w) = tree();
    step(&mut s, prompt(&lead));
    step(&mut s, person(send(&lead)));
    step(&mut s, disconnect("test"));
    let (_, effects) = step(
        &mut s,
        person(OrchRequest::Remove {
            agent: lead.clone(),
        }),
    );
    assert!(effects.is_empty() && s.agent(&lead).is_err());
    assert_eq!(s.prompts().count(), 0);
    assert!(s.agent(&w).unwrap().lead_ended);
    let store = Memory::default();
    s.save(&store).unwrap();
    State::load(&store, 20).unwrap();
}

#[test]
fn answer_is_retryable_after_reconnect() {
    let (mut s, lead, _) = tree();
    step(&mut s, prompt(&lead));
    let retry = answer(&s);
    step(&mut s, retry.clone());
    step(&mut s, disconnect("test"));
    let mut active = session(&lead);
    active.phase = AgentPhase::NeedsApproval;
    step(
        &mut s,
        Input::Connected {
            agent: lead,
            session: active,
        },
    );
    assert!(matches!(step(&mut s, retry).1[..], [Effect::Answer(..)]));
}

#[test]
fn turn_evidence_clears_obsolete_prompts_and_releases_messages() {
    for working in [false, true] {
        let (mut s, lead, _) = tree();
        step(&mut s, prompt(&lead));
        step(&mut s, person(send(&lead)));
        let signal = if working {
            Input::Working(lead.clone())
        } else {
            finish(&lead, false)
        };
        let (_, effects) = step(&mut s, signal);
        assert!(matches!(effects[..], [Effect::Send { .. }]));
        assert_eq!(s.prompts().count(), 0);
        step(&mut s, prompt(&lead));
        assert_eq!(s.prompts().count(), 0);
    }
}

#[test]
fn bad_connector_followup_does_not_change_reply_or_skip_next_input() {
    let (s, lead, _) = tree();
    let mut e = engine(s);
    e.connector.inputs = vec![end("missing"), finish(&lead, false)];
    assert!(matches!(
        e.apply(person(send(&lead)), 20).unwrap().receive().unwrap(),
        OrchResponse::Sent { .. }
    ));
    assert_eq!(e.state.agent(&lead).unwrap().phase, AgentPhase::Idle);
    assert_eq!(
        e.apply(end("missing"), 21).err().unwrap().code,
        Code::NotFound
    );
}

#[test]
fn excess_access_ends_the_agent_and_stops_the_process() {
    let mut s = state();
    let (OrchResponse::Started { agent }, _) =
        step(&mut s, person(OrchRequest::Start(request(None))))
    else {
        panic!()
    };
    let mut reported = session(&agent.id);
    reported.access.as_mut().unwrap().network = true;
    let (_, effects) = step(
        &mut s,
        Input::Connected {
            agent: agent.id.clone(),
            session: reported,
        },
    );
    assert!(matches!(&effects[..],[Effect::Stop(id)] if id==&agent.id));
    let failed = s.agent(&agent.id).unwrap();
    assert_eq!(failed.phase, AgentPhase::Failed);
    assert_eq!(failed.error.as_ref().unwrap().code, Code::AccessExceedsLead);
}

#[test]
fn stop_can_be_reissued_when_the_connector_did_not_reply() {
    let (mut s, lead, _) = tree();
    step(&mut s, stop(&lead));
    assert!(matches!(step(&mut s, stop(&lead)).1[..], [Effect::Stop(_)]));
}

#[test]
fn reconcile_attempts_later_endpoints_after_error() {
    let mut s = state();
    for endpoint in ["a", "b"] {
        let (OrchResponse::Started { agent }, _) =
            step(&mut s, person(OrchRequest::Start(request(None))))
        else {
            panic!()
        };
        let mut active = session(&agent.id);
        active.endpoint = endpoint.into();
        step(
            &mut s,
            Input::Connected {
                agent: agent.id,
                session: active,
            },
        );
        step(&mut s, disconnect(endpoint));
    }
    let mut e = engine(s);
    assert_eq!(e.reconcile(20).unwrap_err().code, Code::ConnectorDown);
    assert_eq!(e.connector.endpoints, ["a", "b"]);
    assert!(e.state.agents().any(|a| a.phase == AgentPhase::Lost));
}

#[test]
fn transient_observations_do_not_write_or_rewind_the_cursor() {
    let store = Memory::default();
    let mut e = engine(state());
    let id = start(&mut e.state, None);
    e.state.save(&store).unwrap();
    let mut e = Engine::open(store.clone(), Script::default(), Limits::default(), 20).unwrap();
    e.apply(
        Input::Reconcile {
            endpoint: "test".into(),
            sessions: vec![session(&id)],
        },
        21,
    )
    .unwrap();
    let before = store.0.borrow().len();
    for i in 0..4 {
        let Input::Prompt {
            mut key,
            prompt,
            choices,
        } = prompt(&id)
        else {
            panic!()
        };
        key.request = i.to_string();
        e.apply(
            Input::Prompt {
                key: key.clone(),
                prompt,
                choices,
            },
            22 + i,
        )
        .unwrap();
        e.apply(Input::Resolved(key), 23 + i).unwrap();
    }
    e.apply(disconnect("test"), 35).unwrap();
    assert_eq!(store.0.borrow().len(), before);
    let high = cursor(&mut e.state, &id);
    let mut loaded = State::load(&store, 36).unwrap();
    assert!(cursor(&mut loaded, &id) >= high);
}

#[test]
fn spent_call_history_evicts_the_oldest_instead_of_disabling_the_join() {
    let mut j = join::Join::default();
    let call = |i: u32| join::Call {
        key: join::Key {
            endpoint: "e".into(),
            thread: "t".into(),
            call: i.to_string(),
        },
        turn: "turn".into(),
        project: "p".into(),
        server: "s".into(),
        tool: "tool".into(),
        arguments: serde_json::json!({}),
    };
    for i in 0..=65536 {
        j.started(call(i), "a".into(), 1).unwrap();
        assert!(j.claim(call(i), 2).unwrap().is_some());
    }
    assert_eq!(
        j.claim(call(65536), 3).unwrap_err().code,
        Code::CallerUnknown
    );
    assert!(j.claim(call(0), 3).unwrap().is_none());
}

#[test]
fn failed_stop_revokes_a_start_but_recovers_a_disconnected_running_worker() {
    for submitted in [false, true] {
        let mut s = state();
        let (OrchResponse::Started { agent }, _) =
            step(&mut s, person(OrchRequest::Start(request(None))))
        else {
            panic!()
        };
        let id = agent.id;
        step(
            &mut s,
            Input::WorkerKey {
                agent: id.clone(),
                hash: "key".into(),
            },
        );
        let bind = || Input::Connected {
            agent: id.clone(),
            session: Session {
                endpoint: "claude:bg".into(),
                access: None,
                phase: AgentPhase::Working,
                ..session(&id)
            },
        };
        if submitted {
            step(&mut s, bind());
        }
        step(&mut s, stop(&id));
        let store = Memory::default();
        s.save(&store).unwrap();
        let restored = State::load(&store, 30).unwrap();
        assert_eq!(restored.worker_hash(&id).is_some(), submitted);
        if !submitted {
            refusal(&restored, bind(), Code::CallerUnknown);
        }
        if submitted {
            step(&mut s, Input::WorkerStale(id.clone()));
        }
        step(
            &mut s,
            Input::StopFailed {
                agent: id.clone(),
                error: error(Code::AgentUnavailable, "stop unconfirmed"),
            },
        );
        if submitted {
            assert!(s.worker_hash(&id).is_some());
            step(&mut s, bind());
            assert_eq!(s.agent(&id).unwrap().phase, AgentPhase::Working);
        } else {
            assert!(s.worker_hash(&id).is_none());
            assert!(matches!(
                s.agent(&id).unwrap().observed,
                Observed::Stale { .. }
            ));
            refusal(&s, bind(), Code::CallerUnknown);
        }
    }
}

#[test]
fn blocked_worker_cannot_be_reauthenticated_by_a_late_hook_or_stale_listing() {
    for bound in [false, true] {
        let mut s = state();
        let (OrchResponse::Started { agent }, _) =
            step(&mut s, person(OrchRequest::Start(request(None))))
        else {
            panic!()
        };
        let id = agent.id;
        step(
            &mut s,
            Input::WorkerKey {
                agent: id.clone(),
                hash: "key".into(),
            },
        );
        let bind = || Input::Connected {
            agent: id.clone(),
            session: Session {
                endpoint: "claude:bg".into(),
                access: None,
                ..session(&id)
            },
        };
        if bound {
            step(&mut s, bind());
            let mut pending = prompt(&id);
            if let Input::Prompt { key, .. } = &mut pending {
                key.endpoint = "claude:bg".into();
            }
            step(&mut s, pending);
            assert_eq!(s.prompts().count(), 1);
        }
        let (_, effects) = step(
            &mut s,
            Input::WorkerBlocked {
                agent: id.clone(),
                error: error(Code::AgentUnavailable, "Check Claude Code"),
            },
        );
        assert!(effects.is_empty());
        let store = Memory::default();
        s.save(&store).unwrap();
        for state in [&s, &State::load(&store, 30).unwrap()] {
            assert!(state.worker_hash(&id).is_none());
            assert_eq!(state.prompts().count(), 0);
            assert!(matches!(
                state.agent(&id).unwrap().observed,
                Observed::Stale { .. }
            ));
            assert!(state
                .agent(&id)
                .unwrap()
                .error
                .as_ref()
                .unwrap()
                .message
                .contains("Claude Code"));
            refusal(state, bind(), Code::CallerUnknown);
            refusal(state, person(send(&id)), Code::ConnectorDown);
            refusal(
                state,
                Input::WorkerKey {
                    agent: id.clone(),
                    hash: "late".into(),
                },
                Code::InvalidRequest,
            );
        }
    }
}

#[test]
fn restart_fails_unconfirmed_person_messages_and_reclaims_their_slots() {
    let (mut s, lead, _) = tree();
    let mut last = String::new();
    for _ in 0..128 {
        let (OrchResponse::Sent { message, .. }, _) = step(&mut s, person(send(&lead))) else {
            panic!()
        };
        last = message;
    }
    let store = Memory::default();
    s.save(&store).unwrap();
    let mut loaded = State::load(&store, 100).unwrap();
    assert_eq!(loaded.delivery(&last), Some(Delivery::Failed));
    let (OrchResponse::Waited { events, .. }, _) = step(&mut loaded, person(wait(&lead, None)))
    else {
        panic!()
    };
    assert!(events.iter().any(|event| matches!(event,OrchEvent::MessageFailed{error,..} if error.message.contains("restart"))));
    step(
        &mut loaded,
        Input::Connected {
            agent: lead.clone(),
            session: session(&lead),
        },
    );
    step(&mut loaded, person(send(&lead)));
}

#[test]
fn failed_answer_can_be_retried_without_reconnecting() {
    let (mut s, lead, _) = tree();
    let input = prompt(&lead);
    let Input::Prompt { key, .. } = input.clone() else {
        panic!()
    };
    step(&mut s, input);
    let retry = answer(&s);
    step(&mut s, retry.clone());
    step(
        &mut s,
        Input::AnswerFailed {
            key,
            error: error(Code::Timeout, "answer timed out"),
        },
    );
    assert!(matches!(step(&mut s, retry).1[..], [Effect::Answer(..)]));
}

#[test]
fn failed_stop_restores_previous_phase_and_allows_retry() {
    let (mut s, lead, w) = tree();
    step(&mut s, stop(&lead));
    step(
        &mut s,
        Input::StopFailed {
            agent: lead.clone(),
            error: error(Code::Timeout, "stop timed out"),
        },
    );
    assert_eq!(s.agent(&lead).unwrap().phase, AgentPhase::Working);
    assert!(!s.agent(&w).unwrap().lead_ended);
    assert_eq!(
        s.agent(&lead).unwrap().error.as_ref().unwrap().code,
        Code::Timeout
    );
    assert!(matches!(step(&mut s, stop(&lead)).1[..], [Effect::Stop(_)]));
}

#[test]
fn full_send_queue_cannot_discard_worker_results() {
    let (mut s, lead, w) = tree();
    for _ in 0..128 {
        step(&mut s, person(send(&lead)));
    }
    refusal(&s, person(send(&lead)), Code::CapReached);
    step(&mut s, finish(&w, false));
    assert!(
        matches!(&step(&mut s,finish(&lead,false)).1[..],[Effect::Send{text,..}] if text.contains(&w))
    );
}

#[test]
fn removing_a_worker_drops_only_its_unconfirmed_part_of_a_batch() {
    let (mut s, lead, a) = tree();
    let b = start(&mut s, Some(&lead));
    for id in [&a, &b] {
        step(&mut s, finish(id, false));
    }
    let (_, effects) = step(&mut s, finish(&lead, false));
    let [Effect::Send { message, .. }] = &effects[..] else {
        panic!()
    };
    step(
        &mut s,
        Input::SendFailed {
            agent: lead.clone(),
            message: message.clone(),
            error: error(Code::ConnectorDown, "lost"),
        },
    );
    for id in [&a, &b] {
        step(&mut s, end(id));
        step(&mut s, person(OrchRequest::Remove { agent: id.clone() }));
        let (listed, _) = step(
            &mut s,
            as_agent(
                &lead,
                OrchRequest::List {
                    include_ended: false,
                },
            ),
        );
        let rendered = tool_output(&s, &lead, listed);
        assert!(!rendered.contains(&format!("agent={id} ")));
        assert_eq!(rendered.contains(&format!("agent={b} ")), id == &a);
        assert_eq!(s.agent(&lead).unwrap().queued_messages, u32::from(id == &a));
    }
}

#[test]
fn uncertain_delivery_cannot_absorb_or_replay_a_later_result() {
    let (mut s, lead, w) = tree();
    step(&mut s, finish(&lead, false));
    let (_, effects) = step(&mut s, finish(&w, false));
    let [Effect::Send { message, .. }] = &effects[..] else {
        panic!()
    };
    step(
        &mut s,
        Input::SendFailed {
            agent: lead.clone(),
            message: message.clone(),
            error: error(Code::Timeout, "unconfirmed"),
        },
    );
    step(&mut s, Input::Working(lead.clone()));
    assert!(s.stop_message(&lead).is_none());
    step(&mut s, Input::Working(w.clone()));
    step(&mut s, finish(&w, false));
    let (_, effects) = step(&mut s, finish(&lead, false));
    let [Effect::Send { text, .. }] = &effects[..] else {
        panic!()
    };
    assert!(text.contains("turn 2") && !text.contains("turn 1"));
    let (read, _) = step(
        &mut s,
        as_agent(
            &lead,
            OrchRequest::Read {
                agent: w.clone(),
                turn: Some(1),
                max_bytes: None,
            },
        ),
    );
    assert!(matches!(
        read,
        OrchResponse::ReadResult {
            result: Some(TurnResult { turn: 1, .. }),
            ..
        }
    ));
}

#[test]
fn rejected_wake_is_kept_for_the_next_idle_boundary() {
    let (mut s, lead, w) = tree();
    step(&mut s, finish(&lead, false));
    let (_, effects) = step(&mut s, finish(&w, false));
    let [Effect::Send { message, .. }] = &effects[..] else {
        panic!()
    };
    let (_, effects) = step(
        &mut s,
        Input::SendFailed {
            agent: lead.clone(),
            message: message.clone(),
            error: error(Code::TargetBusyAtPrompt, "new prompt"),
        },
    );
    assert!(effects.is_empty());
    assert_eq!(s.delivery(message), Some(Delivery::Failed));
    assert_eq!(s.agent(&lead).unwrap().queued_messages, 1);
    step(&mut s, Input::Working(lead.clone()));
    assert!(
        matches!(&step(&mut s,finish(&lead,false)).1[..],[Effect::Send{text,..}] if text.contains(&w))
    );
}

#[test]
fn reconnect_without_turn_evidence_can_retry_a_prompt() {
    let (mut s, lead, _) = tree();
    step(&mut s, prompt(&lead));
    let retry = answer(&s);
    step(&mut s, retry.clone());
    step(&mut s, disconnect("test"));
    step(
        &mut s,
        Input::Connected {
            agent: lead.clone(),
            session: session(&lead),
        },
    );
    assert!(matches!(step(&mut s, retry).1[..], [Effect::Answer(..)]));
}

#[cfg(debug_assertions)]
#[test]
fn scripted_review_lead_becomes_idle_to_receive_its_batch() {
    let mut e = Engine::open(
        Memory::default(),
        fake::Fake::default(),
        Limits::default(),
        0,
    )
    .unwrap();
    let mut req = request(None);
    req.prompt = "review".into();
    let OrchResponse::Started { agent } = e
        .apply(person(OrchRequest::Start(req)), 1)
        .unwrap()
        .receive()
        .unwrap()
    else {
        panic!()
    };
    let id = agent.id;
    for tick in 1..=5 {
        for event in e.connector.tick() {
            e.apply(event, tick).unwrap();
        }
        if tick == 1 {
            e.apply(person(OrchRequest::Start(request(Some(&id)))), tick)
                .unwrap();
        }
        if tick == 4 {
            assert_eq!(e.state.agent(&id).unwrap().queued_messages, 1);
        }
    }
    assert_eq!(e.state.agent(&id).unwrap().queued_messages, 0);
    assert_eq!(e.state.agent(&id).unwrap().phase, AgentPhase::Working);
}

#[test]
fn reading_after_dispatch_suppresses_replay_but_preserves_delivery_evidence() {
    let (mut s, lead, w) = tree();
    step(&mut s, finish(&lead, false));
    let (_, effects) = step(&mut s, finish(&w, false));
    let [Effect::Send { message, .. }] = &effects[..] else {
        panic!()
    };
    step(
        &mut s,
        as_agent(
            &lead,
            OrchRequest::Read {
                agent: w,
                turn: None,
                max_bytes: None,
            },
        ),
    );
    let store = Memory::default();
    s.save(&store).unwrap();
    let mut restarted = State::load(&store, 30).unwrap();
    let mut idle = session(&lead);
    idle.phase = AgentPhase::Idle;
    assert!(step(
        &mut restarted,
        Input::Connected {
            agent: lead.clone(),
            session: idle
        }
    )
    .1
    .is_empty());
    assert_eq!(s.delivery(message), Some(Delivery::Sent));
    step(
        &mut s,
        Input::Acknowledged {
            agent: lead,
            message: message.clone(),
        },
    );
    assert_eq!(s.delivery(message), Some(Delivery::Acknowledged));
}

#[test]
fn trust_failure_reaches_the_lead_after_background_start() {
    let mut s = state();
    let lead = start(&mut s, None);
    let (OrchResponse::Started { agent }, _) =
        step(&mut s, person(OrchRequest::Start(request(Some(&lead)))))
    else {
        panic!()
    };
    let reason = "Workspace not trusted. Open Claude in /p.";
    let failure = Input::Ended {
        agent: agent.id.clone(),
        error: Some(error(Code::TrustRequired, reason)),
    };
    step(&mut s, failure);
    assert_eq!(
        s.agent(&agent.id)
            .unwrap()
            .last_result
            .as_ref()
            .unwrap()
            .status,
        TurnStatus::Failed
    );
    let (_, effects) = step(&mut s, finish(&lead, false));
    assert!(matches!(&effects[..],[Effect::Send{text,..}] if text.contains(reason)));
}

#[test]
fn closing_and_resuming_a_lead_delivers_only_outstanding_turns() {
    let mut s = state();
    let (OrchResponse::Started { agent }, _) = step(&mut s, pane(1, "original", false)) else {
        panic!()
    };
    let worker = start(&mut s, Some(&agent.id));
    step(&mut s, finish(&worker, false));
    step(&mut s, end(&agent.id));
    for n in 2..=3 {
        step(&mut s, Input::Working(worker.clone()));
        step(
            &mut s,
            Input::Finished {
                agent: worker.clone(),
                text: format!("reply-{n}"),
                status: TurnStatus::Completed,
                continued: false,
            },
        );
    }
    let store = Memory::default();
    s.save(&store).unwrap();
    s = State::load(&store, 20).unwrap();
    assert_eq!(s.agent(&agent.id).unwrap().queued_messages, 1);
    let mut other = pane(2, "original", false);
    if let Input::Adopt { location, .. } = &mut other {
        *location = at("/elsewhere")
    }
    assert!(s.reduce(other, 22).is_err());
    step(&mut s, pane(2, "different", false));
    step(&mut s, pane(3, "original", false));
    let (mid, text) = s.stop_message(&agent.id).unwrap();
    assert!(text.contains("test result") && text.contains("reply-2") && text.contains("reply-3"));
    step(
        &mut s,
        Input::StopDelivery {
            agent: agent.id.clone(),
            message: mid.clone(),
        },
    );
    step(
        &mut s,
        Input::Acknowledged {
            agent: agent.id.clone(),
            message: mid,
        },
    );
    step(&mut s, end(&agent.id));
    s.save(&store).unwrap();
    s = State::load(&store, 30).unwrap();
    step(&mut s, pane(4, "original", false));
    assert!(s.stop_message(&agent.id).is_none());
}

#[test]
fn detached_results_expire_and_keep_the_latest_32_turns() {
    let mut s = state();
    let (OrchResponse::Started { agent }, _) = step(&mut s, pane(1, "a", false)) else {
        panic!()
    };
    let worker = start(&mut s, Some(&agent.id));
    step(&mut s, end(&agent.id));
    for n in 0..35 {
        step(&mut s, Input::Working(worker.clone()));
        step(
            &mut s,
            Input::Finished {
                agent: worker.clone(),
                text: format!("reply-{n:02}"),
                status: TurnStatus::Completed,
                continued: false,
            },
        );
    }
    let mut resumed = s.clone();
    step(&mut resumed, pane(2, "a", false));
    let text = resumed.stop_message(&agent.id).unwrap().1;
    assert_eq!(text.matches("reply-").count(), 32);
    assert!(!text.contains("reply-02") && text.contains("reply-34"));
    let later = s.reduce(pane(3, "a", false), 7 * 86_400_000 + 11).unwrap();
    assert!(!later.state.agents().any(|a| a.queued_messages > 0));
}

#[test]
fn a_detached_leads_retained_results_remain_visible_before_and_after_restart() {
    let mut s = state();
    let (OrchResponse::Started { agent }, _) = step(&mut s, pane(1, "visible-lead", false)) else {
        panic!()
    };
    let worker = start(&mut s, Some(&agent.id));
    step(&mut s, Input::Working(agent.id.clone()));
    step(&mut s, finish(&worker, false));
    assert_eq!(s.agent(&agent.id).unwrap().queued_messages, 1);
    step(&mut s, end(&agent.id));
    assert_eq!(s.agent(&agent.id).unwrap().queued_messages, 1);
    let store = Memory::default();
    s.save(&store).unwrap();
    let mut restarted = State::load(&store, 30).unwrap();
    assert_eq!(restarted.agent(&agent.id).unwrap().queued_messages, 1);
    assert_eq!(
        restarted.agent(&worker).unwrap().parent.as_deref(),
        Some(agent.id.as_str())
    );
    step(&mut restarted, pane(2, "visible-lead", false));
    let (_, text) = restarted.stop_message(&agent.id).unwrap();
    assert!(text.contains(&worker));
}
