use super::*;
use std::collections::BTreeMap;
use std::sync::{Arc, Mutex};
use std::time::Duration;
use terax_control_protocol::hook::{last_sentence, AgentEvent, AgentName, HookFacts, HookKind};
use terax_orchestrator::{
    journal::{Journal, Store},
    mcp::FlagKind,
    AgentKind, AgentPhase, Caller, ConnectorStatus, Input, Location, NativeRef, OrchAgent,
    OrchPrompt, OrchRequest, OrchResponse, PromptChoice, PromptKey, PromptKind, Session,
    StartRequest, State, TurnStatus, Workspace,
};
use terax_state::agents::{reducer::ModelEvent, WindowAgents};
use AttentionKind::*;

#[derive(Default)]
struct Evening {
    model: State,
    agents: BTreeMap<String, OrchAgent>,
    prompts: BTreeMap<String, OrchPrompt>,
    ledger: Ledger,
    time: u64,
}

impl Evening {
    fn sync(&mut self) {
        let agents = self
            .model
            .sidebar_agents()
            .map(|a| (a.id.clone(), a.clone()))
            .collect();
        let prompts = self
            .model
            .prompts()
            .map(|p| (p.id.clone(), p.clone()))
            .collect();
        self.ledger.managed(
            &self.model,
            &self.agents,
            &agents,
            &self.prompts,
            &prompts,
            self.time,
        );
        self.agents = agents;
        self.prompts = prompts;
    }
    fn step(&mut self, input: Input) -> OrchResponse {
        self.time += 1;
        let change = self.model.reduce(input, self.time).unwrap();
        self.model = change.state;
        self.sync();
        change.response
    }
    fn connect(&mut self, id: &str, phase: AgentPhase) {
        let native = if self.agents[id].kind == AgentKind::Claude {
            NativeRef::Claude {
                session_id: id.into(),
                short_id: None,
            }
        } else {
            NativeRef::Codex {
                thread_id: id.into(),
            }
        };
        self.step(Input::Connected {
            agent: id.into(),
            session: Session {
                native,
                endpoint: "test".into(),
                access: Some(terax_orchestrator::AccessProfile {
                    fs: terax_orchestrator::FsAccess::WorkspaceWrite,
                    network: false,
                    approvals: terax_orchestrator::ApprovalMode::Ask,
                }),
                phase,
            },
        });
    }
    fn start(&mut self, parent: Option<&str>, project: &str) -> String {
        let kind = if parent.is_some() {
            AgentKind::Codex
        } else {
            AgentKind::Claude
        };
        self.model.connectors.push(ConnectorStatus {
            kind,
            available: true,
            reason: None,
            version: None,
        });
        let OrchResponse::Started { agent } = self.step(Input::Request {
            caller: Caller::Person,
            request: OrchRequest::Start(StartRequest {
                kind,
                parent: parent.map(str::to_owned),
                prompt: "p".repeat(312),
                name: "Task".into(),
                model: None,
                effort: None,
                workspace: Workspace::Project,
                access: None,
            }),
            location: Some(Location {
                project: project.into(),
                cwd: project.into(),
                task_id: None,
            }),
        }) else {
            panic!()
        };
        self.connect(&agent.id, AgentPhase::Working);
        agent.id
    }
    fn finish(&mut self, id: &str, len: usize, status: TurnStatus) {
        self.step(Input::Finished {
            agent: id.into(),
            status,
            text: "x".repeat(len),
            continued: false,
        });
    }
    fn ask(&mut self, id: &str, question: bool) -> PromptKey {
        let key = PromptKey {
            endpoint: "test".into(),
            native: id.into(),
            request: self.time.to_string(),
        };
        let prompt = if question {
            PromptKind::Question {
                text: "q".repeat(85),
                options: vec![],
            }
        } else {
            PromptKind::Permissions {
                summary: "p".repeat(43),
            }
        };
        self.step(Input::Prompt {
            key: key.clone(),
            prompt,
            choices: vec![PromptChoice::OpenTerminal],
        });
        key
    }
    fn restart(&mut self) {
        let dir = tempfile::tempdir().unwrap();
        let store = Journal(dir.path().join("orchestration.json"));
        self.model.save(&store).unwrap();
        let file = Journal(dir.path().join("attention.json"));
        file.replace(&serde_json::to_vec(&self.ledger.book).unwrap())
            .unwrap();
        let text = std::fs::read_to_string(&file.0).unwrap();
        for c in ["p", "x", "q"] {
            assert!(!text.contains(&c.repeat(20)));
        }
        let previous = self.ledger.snapshot();
        self.model = State::load(&store, self.time).unwrap();
        self.ledger = Ledger::default();
        self.ledger.book = serde_json::from_slice(&file.load().unwrap().unwrap()).unwrap();
        self.agents.clear();
        self.prompts.clear();
        self.sync();
        let next = self.ledger.snapshot();
        assert_eq!(next.lines.len(), previous.lines.len());
        assert_eq!(next.needs_count, 0);
        assert_eq!(next.unchecked.len(), previous.lines.len());
        assert!(next
            .lines
            .iter()
            .all(|l| l.kind != Finished || l.text.is_empty()));
    }
}

#[derive(Clone, Copy, PartialEq)]
enum Case {
    Needs,
    Quiet,
    Failure,
}
#[test]
fn three_evenings_with_restart_and_sleep() {
    for case in [Case::Needs, Case::Quiet, Case::Failure] {
        for restart in [false, true] {
            for sleep in [false, true] {
                let mut e = Evening::default();
                let lead = e.start(None, "/terax");
                let w1 = e.start(Some(&lead), "/terax");
                let w2 = e.start(Some(&lead), "/terax");
                let design = e.start(None, "/design");
                e.ledger.focus(false, None, 1);
                e.finish(&w1, 4077, TurnStatus::Completed);
                if case == Case::Needs {
                    e.ledger
                        .flag(&lead, FlagKind::NeedsYou, "f".repeat(54), e.time)
                        .unwrap();
                    e.ask(&w2, false);
                }
                if case != Case::Failure {
                    e.finish(&lead, 6245, TurnStatus::Completed);
                }
                if restart {
                    e.restart();
                    e.connect(
                        &lead,
                        if case == Case::Failure {
                            AgentPhase::Working
                        } else {
                            AgentPhase::Idle
                        },
                    );
                    e.connect(&w1, AgentPhase::Idle);
                    e.connect(&w2, AgentPhase::Working);
                    e.connect(&design, AgentPhase::Working);
                    if case == Case::Needs {
                        e.ask(&w2, false);
                    }
                }
                if sleep {
                    e.ledger.sleep();
                    assert_eq!(e.ledger.snapshot().needs_count, 0);
                    assert!(e.ledger.snapshot().unchecked.contains(&design));
                    e.step(Input::Working(design.clone()));
                }
                if case == Case::Needs {
                    let q = e.ask(&design, true);
                    assert!(e.ledger.snapshot().lines.iter().any(|l| l.kind == Question));
                    e.step(Input::Resolved(q));
                } else {
                    e.finish(
                        &w2,
                        532,
                        if case == Case::Failure {
                            TurnStatus::Failed
                        } else {
                            TurnStatus::Completed
                        },
                    );
                }
                if case != Case::Failure {
                    for size in [120, 422, 650] {
                        e.step(Input::Working(lead.clone()));
                        e.finish(&lead, size, TurnStatus::Completed);
                    }
                }
                let view = e.ledger.snapshot();
                let kinds: Vec<_> = view.lines.iter().map(|l| l.kind).collect();
                match case {
                    Case::Needs => {
                        assert_eq!(kinds, [NeedsYou, Approval]);
                        assert_eq!(view.needs_count, if sleep { 1 } else { 2 });
                        assert_eq!(view.lines[0].since_seen, 4);
                    }
                    Case::Quiet => {
                        assert_eq!(kinds, [Finished]);
                        assert_eq!(view.needs_count, 0);
                        assert_eq!(view.lines[0].since_seen, 4);
                        assert_eq!(view.lines[0].text.chars().count(), 200);
                        assert!(view.lines[0]
                            .clauses
                            .iter()
                            .any(|c| c.kind == WorkersBack && c.text == "2"));
                    }
                    Case::Failure => {
                        assert_eq!(kinds, [Failed]);
                        assert_eq!(view.needs_count, 1);
                        assert_eq!(view.lines[0].subject, w2);
                    }
                }
                assert!(view
                    .working
                    .iter()
                    .all(|w| w.key == lead || w.key == design));
                if sleep && case != Case::Needs {
                    assert!(view.unchecked.contains(&design));
                }
            }
        }
    }
}

#[test]
fn seen_skip_and_undo_are_bounded_by_what_the_person_saw() {
    let mut l = Ledger::default();
    let t = Instant::now();
    for key in ["a", "b", "c"] {
        l.edit(key, "p", 1, |r| r.answer(1, 1, None, false));
    }
    let seq = l.book.seq;
    l.edit("a", "p", 2, |r| r.answer(2, 2, None, false));
    l.edit("c", "p", 3, |r| r.fail(Lost, 3));
    let token = l
        .skip(
            AttentionScope::Project {
                project_root: "p".into(),
            },
            seq,
            t,
        )
        .unwrap();
    l.seen("a".into(), 1);
    l.seen("c".into(), 1);
    let v = l.snapshot();
    assert_eq!(v.lines.len(), 2);
    assert_eq!(v.lines[0].kind, Lost);
    assert_eq!(v.lines[1].since_seen, 1);
    assert_eq!(l.book.rows["c"].seen, 0);
    l.dismiss(v.lines[0].id.clone()).unwrap();
    l.edit("b", "p", 3, |r| r.answer(2, 3, None, false));
    l.undo(token, t + Duration::from_secs(9)).unwrap();
    assert_eq!(l.book.rows["b"].seen, 0);
    let token = l.skip(AttentionScope::All, l.book.seq, t).unwrap();
    assert!(l.undo(token, t + Duration::from_secs(10)).is_err());
    assert!(l.snapshot().lines.is_empty());
}

fn feed(l: &mut Ledger, model: &mut WindowAgents, kind: HookKind, at: u64) {
    let mut facts = HookFacts::new(kind);
    if kind == HookKind::Notification {
        facts.notification_type = Some("agent_needs_input".into());
    }
    facts.session_id = Some("id".into());
    facts.message = Some("First. Should we?".into());
    let event = AgentEvent {
        agent: AgentName::Claude,
        pty_id: 1,
        pane_id: 2,
        facts,
        at,
    };
    model.apply(1, ModelEvent::Hook(&event), at);
    let (a, tab, _) = model.session_panes().next().unwrap();
    l.pane(a, tab.unwrap(), Some(&event));
}

#[test]
fn focused_finish_is_quiet_and_focus_alone_never_consumes_or_resolves() {
    let mut model = WindowAgents::default();
    model.open(1, Some(2), Some(3));
    let mut l = Ledger::default();
    feed(&mut l, &mut model, HookKind::Prompt, 1);
    feed(&mut l, &mut model, HookKind::Stop, 2);
    assert!(l.book.rows.is_empty());
    l.tabs.insert(3, "project".into());
    l.focus(true, Some(2), 3);
    feed(&mut l, &mut model, HookKind::Prompt, 4);
    feed(&mut l, &mut model, HookKind::Stop, 5);
    assert!(l.snapshot().lines.is_empty());
    l.focus(true, Some(8), 6);
    feed(&mut l, &mut model, HookKind::Prompt, 7);
    l.flag("claude:id", FlagKind::Ready, "Review".into(), 8)
        .unwrap();
    feed(&mut l, &mut model, HookKind::Stop, 9);
    l.focus(true, Some(2), 10);
    let snapshot = l.snapshot();
    assert_eq!(snapshot.lines[0].kind, Ready);
    assert_eq!(snapshot.lines[0].clauses[0].text, "Should we?");
    assert!(l
        .skip(AttentionScope::All, snapshot.seq, Instant::now())
        .is_none());
    feed(&mut l, &mut model, HookKind::Prompt, 11);
    assert_eq!(l.snapshot().lines[0].kind, Finished);
    assert_eq!(
        last_sentence(&"語".repeat(250)).unwrap().chars().count(),
        200
    );
}

#[test]
fn flags_follow_worker_ownership_and_cannot_hide_approvals() {
    let mut e = Evening::default();
    let lead = e.start(None, "/p");
    let worker = e.start(Some(&lead), "/p");
    assert_eq!(
        e.ledger
            .flag(&worker, FlagKind::Ready, "Review.".into(), 2)
            .unwrap(),
        Some(lead.clone())
    );
    assert!(e
        .ledger
        .flag(&worker, FlagKind::Clear, String::new(), 3)
        .is_err());
    assert!(e.ledger.snapshot().lines.is_empty());
    e.step(Input::Ended {
        agent: lead,
        error: None,
    });
    assert_eq!(e.ledger.snapshot().lines[0].kind, Ready);
    e.ask(&worker, false);
    let line = e.ledger.snapshot().lines.remove(0);
    assert_eq!(line.kind, Approval);
    assert!(e.ledger.dismiss(line.id).is_err());
    e.ledger.person_sent(&worker);
    assert_eq!(e.ledger.snapshot().lines[0].kind, Approval);
}

#[test]
fn retention_keeps_needs_and_evicts_seen_first() {
    let mut l = Ledger::default();
    l.edit("lost", "p", 1, |r| r.fail(Lost, 1));
    for n in 1..=500 {
        l.edit(&n.to_string(), "p", n, |r| r.answer(1, n, None, n == 500));
    }
    l.prune(501);
    assert_eq!(l.book.rows.len(), 500);
    assert!(!l.book.rows.contains_key("500"));
    l.prune(31 * 86_400_000);
    assert_eq!(l.book.rows.len(), 1);
    assert_eq!(l.snapshot().lines[0].kind, Lost);
}

#[test]
fn three_flags_per_session_clear_and_mute_are_independent_of_answers() {
    let mut e = Evening::default();
    let id = e.start(None, "/p");
    for i in 0..3 {
        e.ledger
            .flag(&id, FlagKind::Ready, format!("Check {i}"), e.time)
            .unwrap();
        e.finish(&id, 42, TurnStatus::Completed);
        e.step(Input::Working(id.clone()));
    }
    assert!(e
        .ledger
        .flag(&id, FlagKind::Ready, "No room".into(), e.time)
        .is_err());
    e.ledger
        .flag(&id, FlagKind::Clear, String::new(), e.time)
        .unwrap();
    assert_eq!(e.ledger.snapshot().lines[0].kind, Finished);
    e.finish(&id, 2, TurnStatus::Completed);
    e.step(Input::Working(id.clone()));
    e.ledger.mute(id.clone(), true, e.time).unwrap();
    assert!(e
        .ledger
        .flag(&id, FlagKind::Ready, "Review".into(), e.time)
        .is_err());
    e.ledger.mute(id.clone(), false, e.time).unwrap();
    e.ledger
        .flag(&id, FlagKind::Ready, "Review".into(), e.time)
        .unwrap();
    assert_eq!(e.ledger.snapshot().lines[0].since_seen, 4);
}

#[test]
fn failed_send_and_orphan_survive_until_evidence_or_dismissal() {
    let mut e = Evening::default();
    let id = e.start(None, "/p");
    let worker = e.start(Some(&id), "/p");
    let OrchResponse::Sent { message, .. } = e.step(Input::Request {
        caller: Caller::Person,
        request: OrchRequest::Send {
            agent: id.clone(),
            text: "s".repeat(444),
            interrupt: false,
        },
        location: None,
    }) else {
        panic!()
    };
    e.step(Input::SendFailed {
        agent: id.clone(),
        message,
        error: terax_orchestrator::error(
            terax_orchestrator::OrchErrorCode::ConnectorDown,
            "offline",
        ),
    });
    let failure = e.ledger.snapshot().lines.remove(0);
    assert_eq!(failure.kind, Undelivered);
    e.ledger.dismiss(failure.id).unwrap();
    e.step(Input::Ended {
        agent: id,
        error: None,
    });
    e.finish(&worker, 345, TurnStatus::Completed);
    assert_eq!(e.ledger.snapshot().lines[0].kind, Orphan);
    e.restart();
    assert_eq!(e.ledger.snapshot().lines[0].kind, Orphan);
}

#[test]
fn stream_projects_only_on_demand_and_storage_has_no_prompt_or_quote() {
    let dir = tempfile::tempdir().unwrap();
    let stream = StateStream::default();
    stream.attention.open(dir.path().into());
    let hub = stream.test_hub();
    hub.open_window("main");
    stream.attention_update(|l| {
        l.edit("s", "p", now(), |r| {
            r.waiting = Some((Approval, now()));
            r.prompt = Some("private prompt".into());
            r.answer(1, now(), Some("private answer".into()), false)
        })
    });
    stream.attention.flush().unwrap();
    let file = std::fs::read_to_string(dir.path().join("attention.json")).unwrap();
    assert!(!file.contains("private prompt"));
    assert!(!file.contains("private answer"));
    let saved: Book = serde_json::from_str(&file).unwrap();
    assert_eq!(saved.rows["s"].waiting.unwrap().0, Approval);
    assert_eq!(saved.rows["s"].version, 1);
    stream.demand_attention(true);
    hub.set_subscribed("main", TOPIC.into(), true).unwrap();
    let frames = hub.begin_poll("main", 0).unwrap().timeout().unwrap().frames;
    assert!(frames.iter().any(|f| f.topic==TOPIC && matches!(&f.change,terax_state::Change::Replace(v) if v["lines"][0]["kind"]=="approval")));
}

#[test]
fn acknowledged_worker_failure_stops_needing_a_person_and_never_resurfaces_as_an_orphan() {
    let mut e = Evening::default();
    let lead = e.start(None, "/p");
    let worker = e.start(Some(&lead), "/p");
    e.finish(&worker, 340, TurnStatus::Failed);
    assert_eq!(e.ledger.snapshot().lines[0].kind, Failed);
    e.step(Input::Request {
        caller: Caller::Agent { id: lead.clone() },
        request: OrchRequest::Read {
            agent: worker,
            turn: None,
            max_bytes: None,
        },
        location: None,
    });
    assert!(e.ledger.snapshot().lines.is_empty());
    e.step(Input::Ended {
        agent: lead,
        error: None,
    });
    assert!(e.ledger.snapshot().lines.is_empty());
}

#[test]
fn question_suffix_ranks_only_within_new_and_old_skips_cannot_swallow_a_new_answer() {
    let mut l = Ledger::default();
    l.edit("a", "p", 1, |r| {
        r.answer(1, 1, Some("Try it?".into()), false)
    });
    l.edit("b", "p", 2, |r| r.answer(1, 2, None, false));
    let before = l.snapshot();
    assert_eq!(before.lines[0].subject, "a");
    l.edit("a", "p", 3, |r| r.answer(2, 3, None, false));
    l.skip(AttentionScope::All, before.seq, Instant::now())
        .unwrap();
    let after = l.snapshot();
    assert_eq!(after.lines.len(), 1);
    assert_eq!(after.lines[0].subject, "a");
    assert_eq!(after.lines[0].group, AttentionGroup::New);
}

#[test]
fn closing_a_pane_ends_only_its_prompt_and_shutdown_keeps_it_unchecked() {
    for (event, kind) in [
        (HookKind::PermissionRequest, Approval),
        (HookKind::Notification, Question),
    ] {
        for quitting in [false, true] {
            let mut l = Ledger::default();
            let mut model = WindowAgents::default();
            model.open(1, Some(2), Some(3));
            l.tabs.insert(3, "project".into());
            feed(&mut l, &mut model, HookKind::Prompt, 1);
            l.flag("claude:id", FlagKind::Ready, "Review".into(), 2)
                .unwrap();
            feed(&mut l, &mut model, event, 3);
            let before = l.snapshot();
            assert_eq!(before.needs_count, 1);
            assert_eq!(before.lines[0].kind, kind);
            assert!(l.dismiss(before.lines[0].id.clone()).is_err());
            l.close_pane(4, false);
            assert_eq!(l.snapshot().needs_count, 1);
            // A linked provider can replace the jump target before the tab disappears.
            if kind == Question {
                l.live.get_mut("claude:id").unwrap().target = AttentionTarget::Prompt {
                    agent: "linked".into(),
                    prompt: "request".into(),
                };
            }
            l.workspace(&terax_state::workspace::Workspace::default());
            model.close(1);
            assert!(model.session_panes().next().is_none());
            l.close_pane(1, quitting);
            let after = l.snapshot();
            assert_eq!(after.needs_count, 0);
            assert_eq!(after.unchecked, ["claude:id"]);
            assert_eq!(after.lines[0].kind, if quitting { kind } else { Ready });
            assert_eq!(l.book.rows["claude:id"].prompt.is_some(), quitting);
            assert!(l.dismiss(before.lines[0].id.clone()).is_err());
            l.dismiss(after.lines[0].id.clone()).unwrap();
            assert!(l.snapshot().lines.is_empty());
        }
    }
}

#[test]
fn unchecked_prompts_can_be_dismissed_without_answering_or_stopping_the_agent() {
    for question in [false, true] {
        let mut e = Evening::default();
        let id = e.start(None, "/p");
        let prompt = e.ask(&id, question);
        let checked = e.ledger.snapshot().lines.remove(0);
        assert!(e.ledger.dismiss(checked.id.clone()).is_err());
        e.ledger.sleep();
        assert!(e.ledger.dismiss(checked.id).is_err());
        let stale = e.ledger.snapshot().lines.remove(0);
        e.step(Input::Resolved(prompt));
        e.ask(&id, question);
        assert!(e.ledger.dismiss(stale.id.clone()).is_err());
        e.ledger.sleep();
        let before = e.agents[&id].clone();
        assert!(e.ledger.dismiss(stale.id).is_err());
        let fresh = e.ledger.snapshot().lines.remove(0);
        e.ledger.dismiss(fresh.id).unwrap();
        e.sync();
        assert_eq!(e.agents[&id], before);
        assert_eq!(e.model.prompts().count(), 1);
        assert!(e.ledger.snapshot().lines.is_empty());
    }
}

#[test]
fn dismissing_a_flag_keeps_the_answer_and_the_per_turn_limit() {
    for kind in [FlagKind::Ready, FlagKind::NeedsYou] {
        let mut e = Evening::default();
        let id = e.start(None, "/p");
        e.ledger.flag(&id, kind, "First".into(), e.time).unwrap();
        let stale = e.ledger.snapshot().lines.remove(0);
        e.finish(&id, 100, TurnStatus::Completed);
        e.step(Input::Working(id.clone()));
        e.ledger.flag(&id, kind, "Second".into(), e.time).unwrap();
        assert!(e.ledger.dismiss(stale.id).is_err());
        let view = e.ledger.snapshot();
        assert_eq!(view.needs_count, 1);
        e.ledger.dismiss(view.lines[0].id.clone()).unwrap();
        assert!(e.ledger.flag(&id, kind, "Third".into(), e.time).is_err());
        let after = e.ledger.snapshot();
        assert_eq!(after.needs_count, 0);
        assert_eq!(after.lines[0].kind, Finished);
        assert!(e.ledger.dismiss(after.lines[0].id.clone()).is_err());
        assert_eq!(e.agents[&id].phase, AgentPhase::Working);
    }
}

#[test]
fn dismissals_cannot_consume_replacements_or_reopen_the_same_failure() {
    for kind in [Failed, Lost, Undelivered, Orphan] {
        for checked in [true, false] {
            let mut e = Evening::default();
            let id = e.start(None, "/p");
            if !checked {
                e.ledger.sleep();
            }
            let l = &mut e.ledger;
            l.edit(&id, "/p", 1, |r| r.fail(kind, 1));
            let stale = l.snapshot().lines.remove(0);
            l.edit(&id, "/p", 2, |r| r.fail(kind, 2));
            assert!(l.dismiss(stale.id).is_err());
            let fresh = l.snapshot().lines.remove(0);
            l.dismiss(fresh.id).unwrap();
            l.edit(&id, "/p", 3, |r| r.fail(kind, 2));
            assert!(l.snapshot().lines.is_empty());
        }
    }
}

#[test]
fn unchecked_answers_support_dismiss_seen_and_single_line_skip() {
    let mut l = Ledger::default();
    l.edit("s", "p", 1, |r| r.answer(1, 1, None, false));
    let stale = l.snapshot().lines.remove(0);
    l.edit("s", "p", 2, |r| r.answer(2, 2, None, false));
    assert!(l.dismiss(stale.id.clone()).is_err());
    l.seen(stale.id, stale.version);
    let view = l.snapshot();
    assert_eq!(view.lines[0].since_seen, 1);
    let id = view.lines[0].id.clone();
    let t = Instant::now();
    let token = l
        .skip(AttentionScope::Line { id: id.clone() }, view.seq, t)
        .unwrap();
    l.undo(token, t).unwrap();
    assert!(l.dismiss(id).is_err());
    let fresh = l.snapshot().lines.remove(0);
    l.dismiss(fresh.id).unwrap();
    assert!(l.snapshot().lines.is_empty());
}

#[test]
fn closing_the_previous_pty_does_not_clear_a_resumed_sessions_question() {
    let mut l = Ledger::default();
    let mut model = WindowAgents::default();
    model.open(1, Some(2), Some(3));
    l.tabs.insert(3, "project".into());
    feed(&mut l, &mut model, HookKind::Prompt, 1);
    feed(&mut l, &mut model, HookKind::PermissionRequest, 2);
    l.live.get_mut("claude:id").unwrap().target = AttentionTarget::Prompt {
        agent: "linked".into(),
        prompt: "old".into(),
    };
    let mut resumed = model.session_panes().next().unwrap().0.clone();
    resumed.pty_id = 4;
    resumed.state = terax_state::agents::reducer::AgentState::NeedsInput;
    resumed.state_since = 3;
    l.pane(&resumed, 3, None);
    l.close_pane(1, false);
    assert_eq!(l.snapshot().lines[0].kind, Question);
    assert_eq!(l.snapshot().needs_count, 1);
    l.close_pane(4, false);
    assert!(l.snapshot().lines.is_empty());
}

#[test]
fn the_folder_names_the_project_and_the_space_is_only_the_fallback() {
    let dir = tempfile::tempdir().unwrap();
    let home = dir.path().canonicalize().unwrap();
    let (repo, tree) = (home.join("harbor"), home.join("trees/fix"));
    let git = repo.join(".git/worktrees/fix");
    std::fs::create_dir_all(&git).unwrap();
    std::fs::create_dir_all(tree.join("src")).unwrap();
    std::fs::write(git.join("commondir"), "../..\n").unwrap();
    std::fs::write(tree.join(".git"), format!("gitdir: {}\n", git.display())).unwrap();
    let path = |p: &std::path::Path| crate::modules::fs::to_canon(p);
    let repository = crate::modules::found::repository;
    assert_eq!(repository(&path(&tree.join("src"))), Some(path(&repo)));
    assert_eq!(repository(&path(&repo)), Some(path(&repo)));

    let mut l = Ledger::default();
    let mut model = WindowAgents::default();
    model.open(1, Some(2), Some(3));
    let cwd = path(&tree);
    l.places.insert(3, (Some(cwd.clone()), path(&home)));
    l.tabs.insert(3, path(&home));
    feed(&mut l, &mut model, HookKind::Prompt, 1);
    feed(&mut l, &mut model, HookKind::Stop, 2);
    assert_eq!(l.snapshot().lines[0].project_root, path(&home));
    l.live.get_mut("claude:id").unwrap().cwd = Some(cwd.clone());
    l.placed(vec![(cwd.clone(), repository(&cwd))]);
    let line = l.snapshot().lines.remove(0);
    assert_eq!(line.project_root, path(&repo));
    assert_eq!(line.since_seen, 1);
    assert_eq!(l.project(Some("/none"), "/space"), "/space");
    assert_eq!(l.project(None, "/space"), "/space");
}

#[test]
fn lines_carry_their_open_tab_and_mute() {
    let mut l = Ledger::default();
    let mut model = WindowAgents::default();
    model.open(1, Some(2), Some(3));
    l.tabs.insert(3, "project".into());
    feed(&mut l, &mut model, HookKind::Prompt, 1);
    feed(&mut l, &mut model, HookKind::Stop, 2);
    let line = l.snapshot().lines.remove(0);
    assert_eq!((line.tab_id, line.muted), (Some(3), false));
    l.mute("claude:id".into(), true, 3).unwrap();
    assert!(l.snapshot().lines[0].muted);
    l.sleep();
    assert_eq!(l.snapshot().lines[0].tab_id, None);
}

#[test]
fn a_hidden_window_counts_as_away_even_while_it_keeps_its_focus() {
    let mut l = Ledger::default();
    l.focus(true, None, 1);
    l.hide(true, 5);
    assert_eq!(l.snapshot().away_since, Some(5));
    l.focus(true, None, 6);
    assert_eq!(l.snapshot().away_since, Some(5));
    l.hide(false, 9);
    assert_eq!(l.snapshot().away_since, None);
    l.focus(false, None, 10);
    l.hide(true, 12);
    l.hide(false, 13);
    assert_eq!(l.snapshot().away_since, Some(10));
}

#[test]
fn the_dock_shows_needs_only_and_hears_about_changes_only() {
    let stream = StateStream::default();
    let shown = Arc::new(Mutex::new(Vec::new()));
    let log = shown.clone();
    stream
        .attention
        .badge(move |count| log.lock().unwrap().push(count));
    stream.demand_attention(true);
    let mut model = WindowAgents::default();
    model.open(1, Some(2), Some(3));
    let mut step = |kind, at| {
        stream.attention_update(|l| {
            l.tabs.insert(3, "project".into());
            feed(l, &mut model, kind, at);
        });
    };
    step(HookKind::Prompt, 1);
    step(HookKind::Stop, 2);
    assert!(shown.lock().unwrap().is_empty());
    step(HookKind::Prompt, 3);
    step(HookKind::PermissionRequest, 4);
    step(HookKind::PermissionRequest, 5);
    assert_eq!(*shown.lock().unwrap(), [1]);
    step(HookKind::Prompt, 6);
    assert_eq!(*shown.lock().unwrap(), [1, 0]);
}

#[test]
fn closing_an_attach_view_keeps_approval_unchecked() {
    assert!(attach_command("/bin/claude claude attach abcdef12"));
    assert!(!attach_command("/bin/echo echo claude attach abcdef12"));
    assert!(!attach_command("/bin/claude claude --resume abcdef12"));
    retained_background_approval(true, false);
}
#[test]
fn closing_a_pane_with_a_live_background_job_keeps_approval_unchecked() {
    retained_background_approval(false, true);
}
fn retained_background_approval(attach: bool, live_job: bool) {
    let mut l = Ledger::default();
    let mut model = WindowAgents::default();
    model.open(1, Some(2), Some(3));
    l.tabs.insert(3, "project".into());
    feed(&mut l, &mut model, HookKind::Prompt, 1);
    feed(&mut l, &mut model, HookKind::PermissionRequest, 2);
    assert_eq!(l.snapshot().needs_count, 1);
    l.close_pane(1, preserve_prompt(false, attach, live_job));
    let after = l.snapshot();
    assert_eq!(after.needs_count, 0);
    assert_eq!(after.unchecked, ["claude:id"]);
    assert_eq!(after.lines[0].kind, Approval);
    assert!(l.book.rows["claude:id"].prompt.is_some());
}

#[test]
fn background_consent_is_one_volatile_needs_line_and_cannot_be_dismissed() {
    let mut l = Ledger::default();
    l.background_request("request", "session", "Review", "/project", 100);
    l.background_request("request", "session", "Renamed", "/project", 101);
    let view = l.snapshot();
    assert_eq!(view.needs_count, 1);
    assert_eq!(view.lines.len(), 1);
    assert_eq!(
        view.lines[0].text,
        "Review runs in the background and wants to work with other agents."
    );
    assert!(matches!(
        view.lines[0].target,
        AttentionTarget::BackgroundConsent { .. }
    ));
    assert!(l.dismiss("request".into()).is_err());
    assert!(l
        .skip(AttentionScope::All, view.seq, Instant::now())
        .is_none());
    l.sleep();
    assert_eq!(
        l.snapshot().needs_count,
        1,
        "detached views do not own consent"
    );
    let saved = serde_json::to_string(&l.book).unwrap();
    assert!(!saved.contains("request") && !saved.contains("Review"));
    l.background_remove("request");
    assert_eq!(l.snapshot().needs_count, 0);
}

#[test]
fn background_lead_flags_and_worker_results_share_the_existing_attention_engine() {
    let mut e = Evening::default();
    let OrchResponse::Started { agent } = e.step(Input::Adopt {
        session: Session {
            endpoint: "claude:consented".into(),
            native: NativeRef::Claude {
                session_id: "background".into(),
                short_id: None,
            },
            access: None,
            phase: AgentPhase::Working,
        },
        location: Location {
            project: "/p".into(),
            cwd: "/p".into(),
            task_id: None,
        },
        surface: terax_orchestrator::Surface::Headless,
        mode: terax_orchestrator::LeadMode::Standard,
    }) else {
        panic!()
    };
    assert_eq!(subject(&e.model, &agent), agent.id);
    e.ledger
        .flag(
            &agent.id,
            FlagKind::NeedsYou,
            "Choose the next task.".into(),
            5,
        )
        .unwrap();
    assert_eq!(e.ledger.snapshot().needs_count, 1);
    let worker = e.start(Some(&agent.id), "/p");
    e.step(Input::Finished {
        agent: worker,
        status: TurnStatus::Completed,
        text: "Result for the background lead".into(),
        continued: false,
    });
    assert!(e.model.agent(&agent.id).unwrap().queued_messages > 0);
    assert!(
        e.ledger
            .snapshot()
            .lines
            .iter()
            .any(|line| line.subject == agent.id
                && line.clauses.iter().any(|c| c.kind == WorkersBack))
    );
}

#[test]
fn a_workers_open_tab_does_not_ask_a_second_time() {
    let mut e = Evening::default();
    let lead = e.start(None, "/p");
    let worker = e.start(Some(&lead), "/p");
    let mut model = WindowAgents::default();
    model.open(1, Some(2), Some(3));
    e.ledger.tabs.insert(3, "/home".into());
    feed(&mut e.ledger, &mut model, HookKind::Prompt, 1);
    let mut tab = model.session_panes().next().unwrap().0.clone();
    tab.session_id = None;
    tab.state = terax_state::agents::reducer::AgentState::NeedsApproval;
    let show = |pty_id| worker_tab(&worker, "main", 3, pty_id);
    let needs = |l: &Ledger| -> Vec<String> {
        let lines = l.snapshot().lines.into_iter();
        lines
            .filter(|line| line.group == AttentionGroup::Needs)
            .map(|line| line.subject)
            .collect()
    };

    // The terminal can report before the worker is known to be shown there.
    e.ask(&worker, false);
    e.ledger.pane(&tab, 3, None);
    assert_eq!(needs(&e.ledger).len(), 2);
    e.step(show(1));
    assert_eq!(needs(&e.ledger), [worker.as_str()]);
    e.ledger.pane(&tab, 3, None);
    assert_eq!(needs(&e.ledger), [worker.as_str()]);

    // Closing the tab answers nothing.
    e.ledger.close_pane(1, false);
    assert_eq!(needs(&e.ledger), [worker.as_str()]);

    // Another terminal, and this one once the worker cannot answer, speak for themselves.
    e.step(show(9));
    e.ledger.pane(&tab, 3, None);
    assert_eq!(needs(&e.ledger).len(), 2);
    e.step(show(1));
    assert_eq!(needs(&e.ledger), [worker.as_str()]);
    e.step(Input::WorkerStale(worker.clone()));
    // Nothing else happens in a terminal waiting for the person.
    let view = e.ledger.snapshot();
    assert_eq!(view.needs_count, 1);
    assert_eq!(view.lines.len(), 1);
    assert!(view.lines[0].subject.starts_with("pty:1:"));
    assert!(matches!(
        view.lines[0].target,
        AttentionTarget::Pane { pty_id: 1, .. }
    ));
    e.connect(&worker, AgentPhase::NeedsApproval);
    assert_eq!(needs(&e.ledger), [worker.as_str()]);
}

fn worker_tab(worker: &str, window: &str, tab_id: u32, pty_id: u32) -> Input {
    Input::Surface {
        agent: worker.into(),
        surface: terax_orchestrator::Surface::Pane {
            window: window.into(),
            tab_id,
            leaf_id: 2,
            pty_id,
        },
    }
}

#[test]
fn worker_prompt_marks_only_its_open_tab_and_survives_close() {
    let mut e = Evening::default();
    let lead = e.start(None, "/p");
    let worker = e.start(Some(&lead), "/p");
    e.ledger.tabs.insert(3, "/p".into());
    e.ask(&worker, false);
    let check = |l: &Ledger, tab| {
        let view = l.snapshot();
        assert_eq!(view.needs_count, 1);
        assert_eq!(view.lines.len(), 1);
        assert!(matches!(
            view.lines[0].target,
            AttentionTarget::Prompt { .. }
        ));
        assert_eq!(view.lines[0].tab_id, tab);
    };
    e.step(worker_tab(&worker, "main", 3, 1));
    check(&e.ledger, Some(3));
    e.ledger.close_pane(1, false);
    check(&e.ledger, None);
    e.sync();
    check(&e.ledger, None);
    e.ledger.tabs.insert(4, "/p".into());
    e.step(worker_tab(&worker, "main", 4, 9));
    e.ledger.close_pane(1, false);
    check(&e.ledger, Some(4));
    e.ledger
        .workspace(&terax_state::workspace::Workspace::default());
    check(&e.ledger, None);
    e.step(Input::WorkerStale(worker));
    let view = e.ledger.snapshot();
    assert_eq!(view.needs_count, 0);
    assert!(matches!(
        view.lines[0].target,
        AttentionTarget::Session { .. }
    ));
}

#[test]
fn worker_view_follows_a_public_tab_across_cards_only_in_its_window() {
    use terax_state::workspace::{
        pane::PaneDirection, OpenTab, Workspace, WorkspaceCommand as Cmd,
    };

    let mut ws = Workspace::new();
    ws.apply(
        Cmd::CreateSpace {
            name: "Main".into(),
            root: None,
            env: Default::default(),
        },
        1.0,
    )
    .unwrap();
    let space_id = ws.active_id().unwrap().to_owned();
    let tab = ws.space_view(&space_id).unwrap().tabs[0].id;
    let private = ws
        .apply(
            Cmd::OpenTab {
                space_id: space_id.clone(),
                tab: OpenTab::Terminal {
                    cwd: None,
                    blocks: false,
                    private: true,
                },
                activate: false,
            },
            2.0,
        )
        .unwrap()
        .unwrap();
    let other = ws
        .apply(
            Cmd::OpenTab {
                space_id,
                tab: OpenTab::Editor {
                    path: "/p/file".into(),
                    pin: true,
                },
                activate: true,
            },
            4.0,
        )
        .unwrap()
        .unwrap();

    let mut e = Evening::default();
    e.ledger.workspace(&ws);
    let lead = e.start(None, "/p");
    let worker = e.start(Some(&lead), "/p");
    e.ask(&worker, false);
    for (window, id) in [("other", tab), ("main", private)] {
        e.step(worker_tab(&worker, window, id, 1));
        assert!(e.ledger.views.is_empty());
        assert_eq!(e.ledger.snapshot().lines[0].tab_id, None);
    }
    e.step(worker_tab(&worker, "main", tab, 2));
    assert_eq!(e.ledger.snapshot().lines[0].tab_id, Some(tab));
    ws.apply(
        Cmd::MoveToCard {
            tab_id: tab,
            target_tab_id: other,
            target_tabs: vec![tab, other],
            edge: Some(PaneDirection::Right),
        },
        5.0,
    )
    .unwrap();
    e.ledger.workspace(&ws);
    let view = e.ledger.snapshot();
    assert_eq!(view.needs_count, 1);
    assert_eq!(view.lines[0].tab_id, Some(tab));
}

#[test]
fn worker_disconnect_uses_the_last_terminal_report_only() {
    for answered in [true, false] {
        let mut e = Evening::default();
        let lead = e.start(None, "/p");
        let worker = e.start(Some(&lead), "/p");
        let mut model = WindowAgents::default();
        model.open(1, Some(2), Some(3));
        e.ledger.tabs.insert(3, "/p".into());
        e.step(worker_tab(&worker, "main", 3, 1));
        e.ask(&worker, true);
        feed(&mut e.ledger, &mut model, HookKind::Notification, 10);
        if answered {
            feed(&mut e.ledger, &mut model, HookKind::Prompt, 11);
        }
        e.step(Input::Disconnected {
            endpoint: "test".into(),
            reason: "offline".into(),
        });
        let view = e.ledger.snapshot();
        assert_eq!(view.lines.len(), usize::from(!answered));
        assert_eq!(view.needs_count, view.lines.len());
        if !answered {
            assert_eq!(view.lines[0].kind, Question);
            assert_eq!(view.lines[0].text, "First. Should we?");
            assert_eq!(view.lines[0].tab_id, Some(3));
            assert!(matches!(view.lines[0].target, AttentionTarget::Pane { .. }));
        }
    }
}

#[test]
fn terminal_approval_arriving_before_the_worker_prompt_stays_visible() {
    let mut e = Evening::default();
    let lead = e.start(None, "/p");
    let worker = e.start(Some(&lead), "/p");
    let mut model = WindowAgents::default();
    model.open(1, Some(2), Some(3));
    e.ledger.tabs.insert(3, "/p".into());
    e.step(worker_tab(&worker, "main", 3, 1));
    feed(&mut e.ledger, &mut model, HookKind::PermissionRequest, 10);
    let only = |ledger: &Ledger| {
        let mut view = ledger.snapshot();
        assert_eq!(view.needs_count, 1);
        assert_eq!(view.lines.len(), 1);
        assert_eq!(view.lines[0].tab_id, Some(3));
        view.lines.remove(0).target
    };
    assert!(matches!(only(&e.ledger), AttentionTarget::Pane { .. }));
    e.ask(&worker, false);
    assert!(matches!(only(&e.ledger), AttentionTarget::Prompt { .. }));
    e.step(Input::WorkerStale(worker));
    assert!(matches!(only(&e.ledger), AttentionTarget::Pane { .. }));
    feed(&mut e.ledger, &mut model, HookKind::Prompt, 11);
    assert!(e.ledger.snapshot().lines.is_empty());
}

#[test]
fn an_old_lost_card_goes_when_the_worker_only_ended() {
    let mut e = Evening::default();
    let lead = e.start(None, "/p");
    let worker = e.start(Some(&lead), "/p");
    e.ledger.edit(&worker, "/p", 1, |r| r.fail(Lost, 1));
    assert!(e.ledger.snapshot().lines.iter().any(|l| l.kind == Lost));
    e.step(Input::Ended {
        agent: worker,
        error: None,
    });
    assert!(e.ledger.snapshot().lines.iter().all(|l| l.kind != Lost));
}
