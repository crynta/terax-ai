use terax_orchestrator::{journal::Journal, OrchErrorCode as Code, *};

fn access() -> AccessProfile {
    AccessProfile {
        fs: FsAccess::WorkspaceWrite,
        network: false,
        approvals: ApprovalMode::Ask,
    }
}
fn request(parent: Option<&str>) -> StartRequest {
    StartRequest {
        kind: AgentKind::Claude,
        name: "Check types".into(),
        prompt: "run".into(),
        model: None,
        effort: None,
        workspace: Workspace::Project,
        access: None,
        parent: parent.map(String::from),
    }
}
fn at(project: &str) -> Location {
    Location {
        project: project.into(),
        cwd: project.into(),
        task_id: None,
    }
}
fn person(request: OrchRequest) -> Input {
    Input::Request {
        caller: Caller::Person,
        request,
        location: Some(at("/p")),
    }
}
fn as_agent(id: &str, request: OrchRequest) -> Input {
    Input::Request {
        caller: Caller::Agent { id: id.into() },
        request,
        location: Some(at("/p")),
    }
}
fn session(id: &str) -> Session {
    Session {
        endpoint: "test".into(),
        native: NativeRef::Claude {
            session_id: format!("native-{id}"),
            short_id: None,
        },
        phase: AgentPhase::Working,
        access: Some(access()),
    }
}
fn state() -> State {
    let mut s = State::default();
    s.connectors.push(ConnectorStatus {
        kind: AgentKind::Claude,
        available: true,
        reason: None,
        version: None,
    });
    s
}
fn step(s: &mut State, input: Input) -> (OrchResponse, Vec<Effect>) {
    let out = s.reduce(input, 10).unwrap();
    *s = out.state;
    (out.response, out.effects)
}
fn start(s: &mut State, parent: Option<&str>) -> String {
    let (OrchResponse::Started { agent }, effects) =
        step(s, person(OrchRequest::Start(request(parent))))
    else {
        panic!()
    };
    assert!(agent.native.is_none() && agent.access.is_none());
    assert!(matches!(&effects[..],[Effect::Start{agent,..}] if agent.access==Some(access())));
    let id = agent.id;
    step(
        s,
        Input::Connected {
            agent: id.clone(),
            session: session(&id),
        },
    );
    id
}
fn send(id: &str) -> OrchRequest {
    OrchRequest::Send {
        agent: id.into(),
        text: "follow up".into(),
        interrupt: true,
    }
}
fn finish(id: &str, continued: bool) -> Input {
    Input::Finished {
        agent: id.into(),
        text: "test result".into(),
        status: TurnStatus::Completed,
        continued,
    }
}
fn end(id: &str) -> Input {
    Input::Ended {
        agent: id.into(),
        error: None,
    }
}
fn refusal(s: &State, input: Input, code: Code) {
    assert_eq!(s.reduce(input, 11).err().unwrap().code, code)
}

#[test]
fn start_continue_result_wake_requires_evidence() {
    let mut s = state();
    let lead = start(&mut s, None);
    let worker = start(&mut s, Some(&lead));
    assert!(step(&mut s, finish(&worker, true)).1.is_empty());
    assert!(s.agent(&worker).unwrap().last_result.is_none());
    step(&mut s, finish(&lead, false));
    let (_, effects) = step(&mut s, finish(&worker, false));
    let [Effect::Send {
        agent,
        message,
        text,
        ..
    }] = &effects[..]
    else {
        panic!()
    };
    assert_eq!(agent, &lead);
    assert!(text.contains(&worker) && text.contains("test result"));
    assert_eq!(
        s.agent(&worker).unwrap().last_result.as_ref().unwrap().turn,
        1
    );
    assert_eq!(s.delivery(message), Some(Delivery::Sent));
    refusal(
        &s,
        Input::Acknowledged {
            agent: worker,
            message: message.clone(),
        },
        Code::NotFound,
    );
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
fn prompts_here_and_elsewhere_gate_all_delivery() {
    let mut s = state();
    let lead = start(&mut s, None);
    let worker = start(&mut s, Some(&lead));
    for here in [true, false] {
        let key = PromptKey {
            endpoint: "test".into(),
            native: format!("native-{worker}"),
            request: here.to_string(),
        };
        let input = Input::Prompt {
            key: key.clone(),
            prompt: PromptKind::Permissions {
                summary: "write".into(),
            },
            choices: vec![PromptChoice::Deny],
        };
        step(&mut s, input.clone());
        step(&mut s, input.clone());
        assert_eq!(s.prompts().count(), 1);
        let prompt = s.prompts().next().unwrap().id.clone();
        let answer = OrchRequest::AnswerPrompt {
            prompt,
            answer: PromptAnswer::Deny { message: None },
        };
        refusal(
            &s,
            as_agent(&lead, answer.clone()),
            Code::NotPermittedForAgents,
        );

        let (
            OrchResponse::Sent {
                message,
                delivery: Delivery::Queued,
            },
            effects,
        ) = step(&mut s, person(send(&worker)))
        else {
            panic!()
        };
        assert!(effects.is_empty());
        assert_eq!(s.agent(&worker).unwrap().queued_messages, 1);
        if here {
            assert!(matches!(
                step(&mut s, person(answer.clone())).1[..],
                [Effect::Answer(..)]
            ));
        }
        let (_, effects) = step(&mut s, Input::Resolved(key.clone()));
        assert!(matches!(&effects[..],[Effect::Send{message:id,..}] if *id==message));
        assert!(step(&mut s, Input::Resolved(key)).1.is_empty());
        step(&mut s, input);
        assert_eq!(s.prompts().count(), 0);
        refusal(&s, person(answer), Code::NotFound);
        step(
            &mut s,
            Input::SendFailed {
                agent: worker.clone(),
                message: message.clone(),
                error: error(Code::Timeout, "No submission"),
            },
        );
        assert_eq!(s.delivery(&message), Some(Delivery::Failed));
    }
}

#[test]
fn ending_and_explicit_stop_policies() {
    for policy in [None, Some(Descendants::Stop), Some(Descendants::Detach)] {
        let mut s = state();
        let lead = start(&mut s, None);
        let child = start(&mut s, Some(&lead));
        if let Some(descendants) = policy {
            let (_, effects) = step(
                &mut s,
                person(OrchRequest::Stop {
                    agent: lead.clone(),
                    descendants,
                }),
            );
            assert_eq!(
                effects.len(),
                if descendants == Descendants::Stop {
                    2
                } else {
                    1
                }
            );
        }
        step(&mut s, end(&lead));
        refusal(&s, person(send(&lead)), Code::AlreadyEnded);
        let worker = s.agent(&child).unwrap();
        if policy == Some(Descendants::Stop) {
            assert_eq!(worker.phase, AgentPhase::Stopping)
        } else {
            assert!(worker.lead_ended);
            assert_eq!(worker.phase, AgentPhase::Working);
        }
    }
}

#[test]
fn restart_preserves_an_unconfirmed_result_without_starting_another_turn() {
    let dir = tempfile::tempdir().unwrap();
    let journal = Journal(dir.path().join("test.json"));
    let mut s = state();
    let lead = start(&mut s, None);
    let worker = start(&mut s, Some(&lead));
    step(&mut s, finish(&lead, false));
    let (_, effects) = step(&mut s, finish(&worker, false));
    let [Effect::Send { message, .. }] = &effects[..] else {
        panic!()
    };
    for _ in 0..2 {
        s.save(&journal).unwrap();
        s = State::load(&journal, 10).unwrap();
        assert!(matches!(
            s.agent(&lead).unwrap().observed,
            Observed::Stale { .. }
        ));
        refusal(&s, person(send(&lead)), Code::ConnectorDown);
        let mut idle = session(&lead);
        idle.phase = AgentPhase::Idle;
        let (_, effects) = step(
            &mut s,
            Input::Reconcile {
                endpoint: "test".into(),
                sessions: vec![session("other"), idle],
            },
        );
        assert_eq!(s.agent(&worker).unwrap().phase, AgentPhase::Lost);
        assert!(effects.is_empty());
        assert_eq!(s.delivery(message), Some(Delivery::Queued));
        assert_eq!(s.agent(&lead).unwrap().queued_messages, 1);
        assert_eq!(s.received_turn(&worker), None);
        step(&mut s, Input::Working(lead.clone()));
        assert!(s.stop_message(&lead).is_none());
        assert!(step(&mut s, finish(&lead, false)).1.is_empty());
    }
    let (listed, _) = step(
        &mut s,
        as_agent(
            &lead,
            OrchRequest::List {
                include_ended: false,
            },
        ),
    );
    let hint = tool_output(&s, &lead, listed);
    assert!(hint.contains("unconfirmed") && hint.contains(&format!("agent={worker} turn=1")));
    let (read, _) = step(
        &mut s,
        as_agent(
            &lead,
            OrchRequest::Read {
                agent: worker.clone(),
                turn: Some(1),
                max_bytes: None,
            },
        ),
    );
    assert!(matches!(
        read,
        OrchResponse::ReadResult {
            result: Some(_),
            ..
        }
    ));
    assert_eq!(s.received_turn(&worker), Some(1));
    assert_eq!(s.agent(&lead).unwrap().queued_messages, 0);
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        assert_eq!(
            std::fs::metadata(&journal.0).unwrap().permissions().mode() & 0o777,
            0o600
        );
    }
    assert_eq!(std::fs::read_dir(dir.path()).unwrap().count(), 1);
}

#[test]
fn default_caps_budget_depth_and_project_isolation() {
    let mut s = state();
    let root = start(&mut s, None);
    let worker = start(&mut s, Some(&root));
    let grandchild = start(&mut s, Some(&worker));
    refusal(
        &s,
        as_agent(&grandchild, OrchRequest::Start(request(None))),
        Code::DepthExceeded,
    );
    let sibling = start(&mut s, Some(&root));
    refusal(
        &s,
        as_agent(&worker, send(&sibling)),
        Code::NotPermittedForAgents,
    );
    refusal(
        &s,
        as_agent(
            &worker,
            OrchRequest::Stop {
                agent: root.clone(),
                descendants: Descendants::Stop,
            },
        ),
        Code::NotPermittedForAgents,
    );
    let mut foreign = as_agent(&worker, OrchRequest::Start(request(None)));
    if let Input::Request { location, .. } = &mut foreign {
        *location = Some(at("/q"))
    }
    refusal(&s, foreign.clone(), Code::OutOfProject);
    if let Input::Request { caller, .. } = &mut foreign {
        *caller = Caller::Person
    }
    let (OrchResponse::Started { agent }, _) = step(&mut s, foreign) else {
        panic!()
    };
    refusal(&s, as_agent(&root, send(&agent.id)), Code::NotFound);
    for _ in 3..8 {
        start(&mut s, Some(&root));
    }
    let attempt = as_agent(&root, OrchRequest::Start(request(None)));
    refusal(&s, attempt.clone(), Code::CapReached);
    s.limits.per_project = 32;
    for _ in 8..16 {
        start(&mut s, Some(&root));
    }
    refusal(&s, attempt.clone(), Code::CapReached);
    s.limits.overall = 32;
    for _ in 16..30 {
        start(&mut s, Some(&root));
    }
    refusal(&s, attempt.clone(), Code::BudgetExceeded);
    assert!(s.reduce(attempt, 3_600_010).is_ok());
}

#[test]
fn refusal_codes_and_unknown_lead_access() {
    let mut s = state();
    let root = start(&mut s, None);
    let mut session = session(&root);
    session.access = None;
    step(
        &mut s,
        Input::Connected {
            agent: root.clone(),
            session,
        },
    );
    refusal(
        &s,
        as_agent(&root, OrchRequest::Start(request(None))),
        Code::AccessExceedsLead,
    );
    refusal(&s, as_agent("no", send(&root)), Code::CallerUnknown);
    let mut bad = request(None);
    bad.name = "x".repeat(49);
    refusal(&s, person(OrchRequest::Start(bad)), Code::InvalidName);
    refusal(
        &s,
        person(OrchRequest::Send {
            agent: root,
            text: "é".repeat(16385),
            interrupt: false,
        }),
        Code::InvalidRequest,
    );
    let launch = person(OrchRequest::Start(request(None)));
    refusal(
        &s,
        Input::Request {
            caller: Caller::Person,
            request: OrchRequest::Start(request(None)),
            location: None,
        },
        Code::UnsupportedWorkspace,
    );
    s.connectors[0].available = false;
    for code in [
        Code::TargetBusyAtPrompt,
        Code::TrustRequired,
        Code::AgentUnavailable,
        Code::VersionUnsupported,
        Code::Timeout,
        Code::ConnectorDown,
        Code::Internal,
    ] {
        s.connectors[0].reason = Some(error(code, "preflight"));
        refusal(&s, launch.clone(), code);
    }
    s.connectors.clear();
    refusal(&s, launch, Code::NotInstalled);
}

#[test]
fn two_agents_cannot_loop() {
    let mut s = state();
    let lead = start(&mut s, None);
    let worker = start(&mut s, Some(&lead));
    for _ in 0..30 {
        step(&mut s, as_agent(&worker, send(&lead)));
        step(&mut s, as_agent(&lead, send(&worker)));
    }
    refusal(&s, as_agent(&worker, send(&lead)), Code::BudgetExceeded);
    assert!(step(&mut s, finish(&worker, false)).1.is_empty());
}

#[test]
fn access_product_is_monotone_and_full_is_opt_in() {
    let mut profiles = vec![];
    for fs in [FsAccess::ReadOnly, FsAccess::WorkspaceWrite, FsAccess::Full] {
        for network in [true, false] {
            for approvals in [
                ApprovalMode::Ask,
                ApprovalMode::AutoEdits,
                ApprovalMode::Auto,
                ApprovalMode::Never,
            ] {
                profiles.push(AccessProfile {
                    fs,
                    network,
                    approvals,
                });
            }
        }
    }
    for &lead in &profiles {
        for &request in &profiles {
            for allow in [true, false] {
                let actual = cap_access(request, lead, allow);
                assert_eq!(actual.network, lead.network && request.network);
                assert_eq!(actual.approvals, lead.approvals.min(request.approvals));
                assert!(actual.fs <= lead.fs && actual.fs <= request.fs);
                assert_eq!(
                    actual.fs == FsAccess::Full,
                    allow && lead.fs == FsAccess::Full && request.fs == FsAccess::Full
                );
            }
        }
    }
}

#[test]
fn caller_join_order_replay_forgery_and_expiry() {
    use join::{Call, Join, Key};
    let item = Call {
        key: Key {
            endpoint: "endpoint".into(),
            thread: "t".into(),
            call: "c".into(),
        },
        turn: "turn".into(),
        project: "p".into(),
        server: "terax".into(),
        tool: "agent_list".into(),
        arguments: serde_json::json!({"x":1}),
    };
    let verified = Some(Caller::Agent { id: "a".into() });
    for claim_first in [true, false] {
        let mut j = Join::default();
        if claim_first {
            assert_eq!(j.claim(item.clone(), 1).unwrap(), None);
            assert_eq!(j.started(item.clone(), "a".into(), 2).unwrap(), verified);
        } else {
            assert_eq!(j.started(item.clone(), "a".into(), 1).unwrap(), None);
            assert_eq!(j.claim(item.clone(), 2).unwrap(), verified);
        }
        assert_eq!(
            j.claim(item.clone(), 3).unwrap_err().code,
            Code::CallerUnknown
        );
        assert_eq!(
            j.started(item.clone(), "a".into(), 4000).unwrap_err().code,
            Code::CallerUnknown
        );
    }
    for field in 0..8 {
        let mut j = Join::default();
        let mut altered = item.clone();
        match field {
            0 => altered.key.endpoint.push('x'),
            1 => altered.key.thread.push('x'),
            2 => altered.key.call.push('x'),
            3 => altered.server.push('x'),
            4 => altered.tool.push('x'),
            5 => altered.arguments = serde_json::json!({}),
            6 => altered.turn.push('x'),
            _ => altered.project.push('x'),
        }
        j.started(item.clone(), "a".into(), 1).unwrap();
        if field < 3 {
            assert_eq!(j.claim(altered.clone(), 2).unwrap(), None);
            assert!(j
                .expire(2002)
                .iter()
                .any(|(key, e)| key == &altered.key && e.code == Code::CallerUnknown));
        }
        assert_eq!(
            j.claim(altered, if field < 3 { 2002 } else { 2 })
                .unwrap_err()
                .code,
            Code::CallerUnknown
        );
    }
    let mut j = Join::default();
    j.claim(item.clone(), 1).unwrap();
    assert_eq!(
        j.started(item, "a".into(), 2001).unwrap_err().code,
        Code::CallerUnknown
    );
}

#[cfg(debug_assertions)]
#[test]
fn fake_connector_script_and_wait() {
    let dir = tempfile::tempdir().unwrap();
    let mut engine = Engine::open(
        Journal(dir.path().join("test")),
        fake::Fake::default(),
        Limits::default(),
        0,
    )
    .unwrap();
    let wait = |timeout_secs, after| OrchRequest::Wait {
        agents: vec![],
        timeout_secs,
        after,
    };
    let OrchResponse::Waited {
        cursor,
        timed_out: true,
        ..
    } = engine
        .wait(Caller::Person, wait(0, None))
        .unwrap()
        .receive()
        .unwrap()
    else {
        panic!()
    };
    let before = std::time::Instant::now();
    let waiter = engine
        .apply(person(wait(u32::MAX, Some(cursor))), 0)
        .unwrap();
    let after = std::time::Instant::now();
    let Reply::Waiting { deadline, .. } = &waiter else {
        panic!()
    };
    let cap = std::time::Duration::from_secs(50);
    assert!((before + cap..=after + cap).contains(deadline));
    for prompt in ["ask", "approve", "finish", "fail"] {
        let mut r = request(None);
        r.prompt = prompt.into();
        engine.apply(person(OrchRequest::Start(r)), 0).unwrap();
    }
    assert!(matches!(
        waiter.receive().unwrap(),
        OrchResponse::Waited {
            timed_out: false,
            ..
        }
    ));
    for t in 1..=3 {
        for event in engine.connector.tick() {
            engine.apply(event, t).unwrap();
        }
    }
    assert_eq!(engine.state.summary().needs_you.len(), 2);
    assert_eq!(
        engine
            .state
            .agents()
            .filter(|a| a.phase == AgentPhase::Failed)
            .count(),
        1
    );
    let p = engine.state.prompts().next().unwrap().clone();
    let answer = if p.choices.contains(&PromptChoice::Allow) {
        PromptAnswer::Allow
    } else {
        PromptAnswer::Answer { text: "All".into() }
    };
    engine
        .apply(
            person(OrchRequest::AnswerPrompt {
                prompt: p.id,
                answer,
            }),
            4,
        )
        .unwrap();
    assert_eq!(engine.state.summary().needs_you.len(), 1);
}

#[test]
fn second_review_round_allows_followups_and_another_wake() {
    let mut s = state();
    let lead = start(&mut s, None);
    let worker = start(&mut s, Some(&lead));
    step(&mut s, finish(&lead, false));
    step(&mut s, finish(&worker, false));
    step(&mut s, Input::Working(lead.clone()));
    step(&mut s, as_agent(&lead, send(&worker)));
    step(&mut s, Input::Working(worker.clone()));
    step(&mut s, as_agent(&worker, send(&lead)));
    step(&mut s, as_agent(&lead, send(&worker)));
    step(&mut s, finish(&worker, false));
    assert!(
        matches!(&step(&mut s,finish(&lead,false)).1[..],[Effect::Send{text,..}] if text.contains("turn 2"))
    );
}

#[test]
fn worker_start_rejects_network_even_when_the_lead_has_it() {
    let online = AccessProfile {
        network: true,
        ..access()
    };
    for surface in [
        Surface::Headless,
        Surface::Pane {
            window: "main".into(),
            tab_id: 1,
            leaf_id: 1,
            pty_id: 1,
        },
    ] {
        let mut s = state();
        s.connectors.push(ConnectorStatus {
            kind: AgentKind::Codex,
            ..s.connectors[0].clone()
        });
        let (OrchResponse::Started { agent: lead }, _) = step(
            &mut s,
            Input::Adopt {
                session: Session {
                    native: NativeRef::Codex {
                        thread_id: "lead".into(),
                    },
                    access: Some(online),
                    ..session("lead")
                },
                surface,
                location: at("/p"),
                mode: LeadMode::Standard,
            },
        ) else {
            panic!()
        };
        let caller = match lead.surface {
            Surface::Pane { pty_id, .. } => Caller::Pane { pane_id: pty_id },
            Surface::Headless => Caller::Agent {
                id: lead.id.clone(),
            },
        };
        for kind in [AgentKind::Claude, AgentKind::Codex] {
            let mut req = request(None);
            req.kind = kind;
            req.access = Some(online);
            let input = |req| Input::Request {
                caller: caller.clone(),
                request: OrchRequest::Start(req),
                location: Some(at("/p")),
            };
            let err = s.reduce(input(req.clone()), 11).err().unwrap();
            assert_eq!(err.code, Code::InvalidRequest);
            assert!(err.message.contains("network"));
            req.parent = Some(lead.id.clone());
            refusal(
                &s,
                person(OrchRequest::Start(req.clone())),
                Code::InvalidRequest,
            );
            req.access = None;
            let (_, effects) = step(&mut s, input(req));
            assert!(
                matches!(&effects[..], [Effect::Start { agent, .. }] if agent.access == Some(access()))
            );
            assert_eq!(s.agent(&lead.id).unwrap().access, Some(online));
        }
    }
}

#[test]
fn worker_start_requires_known_codex_policy_within_the_launch_ceiling() {
    let mut s = state();
    let lead = start(&mut s, None);
    s.connectors[0].kind = AgentKind::Codex;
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
            access,
            phase: AgentPhase::Starting,
            ..session("worker")
        },
    };
    for policy in [
        None,
        Some(AccessProfile {
            network: true,
            ..access()
        }),
        Some(AccessProfile {
            approvals: ApprovalMode::Never,
            ..access()
        }),
        Some(AccessProfile {
            fs: FsAccess::Full,
            ..access()
        }),
    ] {
        let outcome = s.reduce(bind(policy), 12).unwrap();
        assert!(matches!(&outcome.effects[..], [Effect::Stop(id)] if id == &agent.id));
        let failed = outcome.state.agent(&agent.id).unwrap();
        assert_eq!(failed.phase, AgentPhase::Failed);
        assert_eq!(failed.error.as_ref().unwrap().code, Code::AccessExceedsLead);
    }
    let stricter = Some(AccessProfile {
        fs: FsAccess::ReadOnly,
        ..access()
    });
    assert!(step(&mut s, bind(stricter)).1.is_empty());
    assert_eq!(s.agent(&agent.id).unwrap().access, stricter);
    let (_, effects) = step(&mut s, bind(None));
    let stale = s.agent(&agent.id).unwrap();
    assert!(matches!(stale.observed, Observed::Stale { .. }));
    assert_eq!(stale.access, stricter);
    assert!(effects.is_empty());
    step(&mut s, bind(stricter));
    assert_eq!(s.agent(&agent.id).unwrap().observed, Observed::Live);
}

#[test]
fn nested_worker_start_preserves_read_only_and_approval_limits() {
    let mut s = state();
    let lead = start(&mut s, None);
    let read_only = AccessProfile {
        fs: FsAccess::ReadOnly,
        ..access()
    };
    let mut req = request(Some(&lead));
    req.access = Some(read_only);
    let (OrchResponse::Started { agent }, _) = step(&mut s, person(OrchRequest::Start(req))) else {
        panic!()
    };
    step(
        &mut s,
        Input::Connected {
            agent: agent.id.clone(),
            session: Session {
                access: None,
                ..session(&agent.id)
            },
        },
    );
    step(
        &mut s,
        Input::ClaudeMode {
            agent: agent.id.clone(),
            mode: LeadMode::Standard,
        },
    );
    let mut child = request(None);
    child.access = Some(AccessProfile {
        network: true,
        ..access()
    });
    refusal(
        &s,
        as_agent(&agent.id, OrchRequest::Start(child.clone())),
        Code::InvalidRequest,
    );
    child.access = Some(AccessProfile {
        approvals: ApprovalMode::Never,
        ..access()
    });
    let (_, effects) = step(&mut s, as_agent(&agent.id, OrchRequest::Start(child)));
    assert!(
        matches!(&effects[..], [Effect::Start { agent, .. }] if agent.depth == 2 && agent.access == Some(read_only))
    );
}

#[test]
fn delegated_start_ignores_forged_parent_and_checks_reported_access() {
    let mut s = state();
    let lead = start(&mut s, None);
    let mut req = request(Some("forged"));
    let full = AccessProfile {
        fs: FsAccess::Full,
        network: true,
        approvals: ApprovalMode::Never,
    };
    req.access = Some(AccessProfile {
        network: false,
        ..full
    });
    let (OrchResponse::Started { agent }, effects) =
        step(&mut s, as_agent(&lead, OrchRequest::Start(req)))
    else {
        panic!()
    };
    assert_eq!(agent.parent, Some(lead));
    assert!(matches!(&effects[..],[Effect::Start{agent,..}] if agent.access==Some(access())));
    let mut session = session(&agent.id);
    session.access = Some(full);
    let (_, effects) = step(
        &mut s,
        Input::Connected {
            agent: agent.id.clone(),
            session,
        },
    );
    assert!(matches!(&effects[..],[Effect::Stop(id)] if id==&agent.id));
    assert_eq!(
        s.agent(&agent.id).unwrap().error.as_ref().unwrap().code,
        Code::AccessExceedsLead
    );
}

#[test]
fn queued_wake_stays_behind_reconciled_prompt_and_replays_once() {
    let dir = tempfile::tempdir().unwrap();
    let journal = Journal(dir.path().join("test"));
    let mut s = state();
    let lead = start(&mut s, None);
    let worker = start(&mut s, Some(&lead));
    let prompt = Input::Prompt {
        key: PromptKey {
            endpoint: "test".into(),
            native: format!("native-{lead}"),
            request: "r".into(),
        },
        prompt: PromptKind::Permissions {
            summary: "transient prompt detail".into(),
        },
        choices: vec![PromptChoice::Deny],
    };
    step(&mut s, prompt.clone());
    assert!(step(&mut s, finish(&worker, false)).1.is_empty());
    s.save(&journal).unwrap();
    assert!(!std::fs::read_to_string(&journal.0)
        .unwrap()
        .contains("transient prompt detail"));
    s = State::load(&journal, 10).unwrap();
    let mut active = session(&lead);
    active.phase = AgentPhase::NeedsApproval;
    assert!(step(
        &mut s,
        Input::Reconcile {
            endpoint: "test".into(),
            sessions: vec![active, session(&worker)]
        }
    )
    .1
    .is_empty());
    step(&mut s, prompt.clone());
    let Input::Prompt { key, .. } = prompt else {
        panic!()
    };
    assert!(step(&mut s, Input::Resolved(key)).1.is_empty());
    assert!(matches!(
        step(&mut s, finish(&lead, false)).1[..],
        [Effect::Send { .. }]
    ));
    s.save(&journal).unwrap();
    s = State::load(&journal, 10).unwrap();
    assert!(step(
        &mut s,
        Input::Reconcile {
            endpoint: "test".into(),
            sessions: vec![session(&lead), session(&worker)]
        }
    )
    .1
    .is_empty());
}

#[test]
fn read_limits_preserve_utf8() {
    let mut s = state();
    let agent = start(&mut s, None);
    let text = "€".repeat(900);
    step(
        &mut s,
        Input::Finished {
            agent: agent.clone(),
            status: TurnStatus::Completed,
            text,
            continued: false,
        },
    );
    let result = s.agent(&agent).unwrap().last_result.as_ref().unwrap();
    assert!(result.truncated && result.preview.len() == 2046);
    let (
        OrchResponse::ReadResult {
            text, truncated, ..
        },
        _,
    ) = step(
        &mut s,
        person(OrchRequest::Read {
            agent: agent.clone(),
            turn: Some(1),
            max_bytes: Some(5),
        }),
    )
    else {
        panic!()
    };
    assert_eq!(text, "€");
    assert!(truncated);
}

#[path = "scenarios/recovery.rs"]
mod recovery;
#[path = "scenarios/review.rs"]
mod review;

#[test]
fn resume_argv_is_for_a_live_known_thread_only_and_never_uses_user_text() {
    let mut s = state();
    s.connectors[0].kind = AgentKind::Codex;
    let thread = "01a282fb-034e-7d33-a2e1-2f67e48f5bea";
    let mut req = request(None);
    req.kind = AgentKind::Codex;
    req.prompt = "; echo arbitrary".into();
    let (OrchResponse::Started { agent }, _) = step(&mut s, person(OrchRequest::Start(req))) else {
        panic!()
    };
    let open = person(OrchRequest::OpenTerminal {
        agent: agent.id.clone(),
    });
    assert!(s.reduce(open.clone(), 2).is_err());
    assert!(!valid_thread_id("--help"));
    assert!(!valid_thread_id("01a282fb-034e-7d33-a2e1-2f67e48f5be;"));
    let binding = Session {
        endpoint: "codex:user".into(),
        native: NativeRef::Codex {
            thread_id: thread.into(),
        },
        phase: AgentPhase::Working,
        access: None,
    };
    step(
        &mut s,
        Input::Connected {
            agent: agent.id.clone(),
            session: binding.clone(),
        },
    );
    let (OrchResponse::Opened { argv, cwd }, effects) = step(&mut s, open.clone()) else {
        panic!()
    };
    assert_eq!(argv, ["codex", "--remote", "unix://", "resume", thread]);
    assert_eq!(cwd, "/p");
    assert!(effects.is_empty());
    assert!(s.agent(&agent.id).unwrap().access.is_none());
    let (OrchResponse::Sent { message, .. }, _) = step(&mut s, person(send(&agent.id))) else {
        panic!()
    };
    assert!(step(
        &mut s,
        Input::Requeue {
            agent: agent.id.clone(),
            message: message.clone()
        }
    )
    .1
    .is_empty());
    assert_eq!(s.delivery(&message), Some(Delivery::Queued));
    let (_, effects) = step(
        &mut s,
        Input::Connected {
            agent: agent.id.clone(),
            session: binding,
        },
    );
    assert!(matches!(&effects[..],[Effect::Send{message:m,..}] if m==&message));
    step(
        &mut s,
        Input::Disconnected {
            endpoint: "codex:user".into(),
            reason: "offline".into(),
        },
    );
    assert!(s.reduce(open, 3).is_err());
    step(&mut s, end(&agent.id));
    let dir = tempfile::tempdir().unwrap();
    let journal = Journal(dir.path().join("journal"));
    s.save(&journal).unwrap();
    let restored = State::load(&journal, 8 * 86_400_000).unwrap();
    assert!(restored.agent(&agent.id).is_err());
    assert!(restored
        .worker_sessions()
        .contains(&format!("codex:{thread}"), 30 * 86_400_000));
    assert!(!restored
        .worker_sessions()
        .contains(&format!("claude:{thread}"), 30 * 86_400_000));
}

#[test]
fn durable_worker_receipt_keeps_exactly_one_result_and_wake() {
    let dir = tempfile::tempdir().unwrap();
    let journal = Journal(dir.path().join("journal"));
    let mut s = state();
    let parent = start(&mut s, None);
    let agent = start(&mut s, Some(&parent));
    let event = Input::WorkerFinal {
        agent: agent.clone(),
        event: "stop-1".into(),
        observation: Box::new(finish(&agent, false)),
    };
    step(&mut s, event.clone());
    s.save(&journal).unwrap();
    let mut restored = State::load(&journal, 11).unwrap();
    assert!(restored.received_final(&agent, "stop-1"));
    assert!(step(&mut restored, event).1.is_empty());
    assert_eq!(restored.agent(&parent).unwrap().queued_messages, 1);
    assert_eq!(
        restored
            .agent(&agent)
            .unwrap()
            .last_result
            .as_ref()
            .unwrap()
            .turn,
        1
    );
}

#[test]
fn reject_unknown_model_and_effort_with_allowed_options() {
    for (key, value) in [("model", "wrong"), ("effort", "--invalid")] {
        let mut v = serde_json::to_value(request(None)).unwrap();
        v[key] = serde_json::json!(value);
        let req = serde_json::from_value(v).unwrap();
        let err = state()
            .reduce(person(OrchRequest::Start(req)), 0)
            .err()
            .unwrap();
        assert!(err
            .message
            .contains(if key == "model" { "haiku" } else { "effort" }));
    }
}
#[test]
fn agent_wait_skips_phase_changes_but_person_sees_them() {
    let mut s = state();
    let parent = start(&mut s, None);
    let child = start(&mut s, Some(&parent));
    let wait = OrchRequest::Wait {
        agents: vec![child.clone()],
        after: None,
        timeout_secs: 0,
    };
    assert!(matches!(
        step(&mut s, as_agent(&parent, wait.clone())).0,
        OrchResponse::Waited {
            timed_out: true,
            ..
        }
    ));
    assert!(matches!(
        step(&mut s, person(wait.clone())).0,
        OrchResponse::Waited {
            timed_out: false,
            ..
        }
    ));
    step(&mut s, finish(&child, false));
    assert!(matches!(
        step(&mut s, as_agent(&parent, wait)).0,
        OrchResponse::Waited {
            timed_out: false,
            ..
        }
    ));
}

fn pane(pty: u32, sid: &str, plan: bool) -> Input {
    let mut native = session(sid);
    native.access = None;
    Input::Adopt {
        session: native,
        location: at("/p"),
        surface: Surface::Pane {
            window: "main".into(),
            tab_id: pty,
            leaf_id: pty,
            pty_id: pty,
        },
        mode: LeadMode::claude(plan),
    }
}
#[test]
fn worker_history_survives_upgrade_removal_rotation_and_restart() {
    const DAY: u64 = 86_400_000;
    let dir = tempfile::tempdir().unwrap();
    let journal = Journal(dir.path().join("journal"));
    let mut s = state();
    let id = start(&mut s, None);
    let key = format!("claude:native-{id}");
    step(&mut s, pane(1, "personal", false));
    s.save(&journal).unwrap();
    let mut old: serde_json::Value =
        serde_json::from_slice(&std::fs::read(&journal.0).unwrap()).unwrap();
    old["data"]
        .as_object_mut()
        .unwrap()
        .remove("workers")
        .unwrap();
    std::fs::write(&journal.0, serde_json::to_vec(&old).unwrap()).unwrap();
    let mut s = State::load(&journal, 10).unwrap();
    assert!(s.worker_sessions().contains(&key, 10));
    assert!(!s.worker_sessions().contains("claude:native-personal", 10));
    for session in ["second", "third"] {
        step(
            &mut s,
            Input::HookSession {
                agent: id.clone(),
                session: session.into(),
                pid: 42,
            },
        );
    }
    step(&mut s, end(&id));
    step(&mut s, person(OrchRequest::Remove { agent: id.clone() }));
    // Continuing in a personal pane does not reclassify the transcript.
    step(&mut s, pane(2, &id, false));
    s.save(&journal).unwrap();
    let restored = State::load(&journal, 30 * DAY).unwrap();
    assert!(restored.agent(&id).is_err());
    for k in [&*key, "claude:second", "claude:third"] {
        assert!(restored.worker_sessions().contains(k, 30 * DAY));
        assert!(!restored.worker_sessions().contains(k, 61 * DAY));
    }
    assert!(!restored
        .worker_sessions()
        .contains("codex:second", 30 * DAY));
}

#[test]
fn separate_panes_and_resume_keep_their_own_children() {
    let mut s = state();
    let (OrchResponse::Started { agent }, effects) = step(&mut s, pane(1, "a", false)) else {
        panic!()
    };
    assert!(effects.is_empty() && agent.depth == 0 && agent.parent.is_none());
    assert!(s.reduce(pane(2, "a", false), 1).is_err());
    assert!(s.reduce(pane(1, "b", false), 1).is_err());
    step(&mut s, pane(2, "b", false));
    let id = start(&mut s, Some(&agent.id));
    step(&mut s, end(&agent.id));
    assert!(s.agent(&id).unwrap().lead_ended);
    step(&mut s, pane(3, "a", false));
    assert!(!s.agent(&id).unwrap().lead_ended);
}
#[test]
fn typed_claude_caps_and_batches_at_stop() {
    for plan in [false, true] {
        let mut s = state();
        let (OrchResponse::Started { agent }, _) = step(&mut s, pane(1, "a", plan)) else {
            panic!()
        };
        assert!(agent.access.is_none());
        for _ in 0..2 {
            let mut req = request(None);
            req.access = Some(AccessProfile {
                network: false,
                approvals: ApprovalMode::Never,
                fs: FsAccess::Full,
            });
            let (reply, effects) = step(&mut s, as_agent(&agent.id, OrchRequest::Start(req)));
            assert!(tool_output(&s, &agent.id, reply).contains("notify the lead"));
            let Effect::Start { agent: child, .. } = &effects[0] else {
                panic!()
            };
            let expected = AccessProfile {
                fs: if plan {
                    FsAccess::ReadOnly
                } else {
                    FsAccess::WorkspaceWrite
                },
                ..access()
            };
            assert_eq!(child.access, Some(expected));
            step(
                &mut s,
                Input::Connected {
                    agent: child.id.clone(),
                    session: Session {
                        access: Some(expected),
                        ..session(&child.id)
                    },
                },
            );
            step(&mut s, finish(&child.id, false));
        }
        let (message, text) = s.stop_message(&agent.id).unwrap();
        assert_eq!(text.matches("through Terax").count(), 2);
        step(
            &mut s,
            Input::StopDelivery {
                agent: agent.id.clone(),
                message,
            },
        );
        assert!(s.stop_message(&agent.id).is_none());
    }
}

#[test]
fn idle_results_in_one_window_send_once_even_across_restart() {
    let mut s = state();
    s.batch_wakes = true;
    let lead = start(&mut s, None);
    step(&mut s, finish(&lead, false));
    let a = start(&mut s, Some(&lead));
    let b = start(&mut s, Some(&lead));
    for id in [&a, &b] {
        assert!(step(&mut s, finish(id, false)).1.is_empty());
    }
    let dir = tempfile::tempdir().unwrap();
    let journal = Journal(dir.path().join("batch"));
    s.save(&journal).unwrap();
    let mut loaded = State::load(&journal, 10).unwrap();
    let (_, replayed) = step(
        &mut loaded,
        Input::Connected {
            agent: lead.clone(),
            session: Session {
                phase: AgentPhase::Idle,
                ..session(&lead)
            },
        },
    );
    let (_, sent) = step(&mut s, Input::FlushResults);
    for effects in [sent, replayed] {
        assert!(
            matches!(&effects[..],[Effect::Send{text,..}] if text.contains(&a)&&text.contains(&b))
        );
    }
    assert!(step(&mut s, Input::FlushResults).1.is_empty());
}

#[test]
fn restricted_codex_can_list_and_start_only_an_offline_reader_in_place() {
    let mut s = state();
    let read = AccessProfile {
        fs: FsAccess::ReadOnly,
        ..access()
    };
    let adopt = |mode| Input::Adopt {
        surface: Surface::Headless,
        location: at("/p"),
        session: Session {
            native: NativeRef::Codex {
                thread_id: "lead".into(),
            },
            access: Some(read),
            ..session("t")
        },
        mode,
    };
    let (OrchResponse::Started { agent }, _) = step(&mut s, adopt(LeadMode::Standard)) else {
        panic!()
    };
    let lead = &agent.id;
    let start = |r| as_agent(lead, OrchRequest::Start(r));
    let mut r = request(None);
    r.access = Some(read);
    r.workspace = Workspace::Cwd { path: "/p".into() };
    let (OrchResponse::Started { agent: old }, _) = step(&mut s, start(r.clone())) else {
        panic!()
    };
    step(
        &mut s,
        Input::Connected {
            agent: old.id.clone(),
            session: Session {
                access: None,
                ..session("old")
            },
        },
    );
    step(&mut s, adopt(LeadMode::CodexReader));
    assert!(s.reader_only(lead));
    let list = || {
        as_agent(
            lead,
            OrchRequest::List {
                include_ended: false,
            },
        )
    };
    let listed = step(&mut s, list()).0;
    assert!(tool_output(&s, lead, listed).contains("read_only=true"));
    refusal(&s, as_agent(lead, send(&old.id)), Code::AccessExceedsLead);
    for bad in [
        StartRequest {
            access: None,
            ..r.clone()
        },
        StartRequest {
            access: Some(access()),
            ..r.clone()
        },
        StartRequest {
            kind: AgentKind::Codex,
            ..r.clone()
        },
        StartRequest {
            workspace: Workspace::NewTask {
                name: "test".into(),
            },
            ..r.clone()
        },
        StartRequest {
            workspace: Workspace::Cwd {
                path: "/elsewhere".into(),
            },
            ..r.clone()
        },
    ] {
        refusal(&s, start(bad), Code::AccessExceedsLead);
    }
    let (reply, effects) = step(&mut s, start(r.clone()));
    let [Effect::Start { agent: child, .. }] = &effects[..] else {
        panic!()
    };
    assert!(s.reader_only(&child.id));
    assert_eq!(child.access, Some(read));
    assert!(tool_output(&s, lead, reply).contains("No shell"));
    step(&mut s, adopt(LeadMode::Standard));
    assert!(!s.reader_only(lead));
    assert!(s.reader_only(&child.id));
    step(
        &mut s,
        Input::Connected {
            agent: child.id.clone(),
            session: Session {
                access: None,
                ..session("child")
            },
        },
    );
    refusal(
        &s,
        as_agent(&child.id, OrchRequest::Start(r)),
        Code::NotPermittedForAgents,
    );
    let mut moved = adopt(LeadMode::CodexReader);
    if let Input::Adopt { location, .. } = &mut moved {
        location.cwd = "/p/subfolder".into();
    }
    step(&mut s, moved);
    refusal(&s, as_agent(lead, send(&child.id)), Code::AccessExceedsLead);
    step(&mut s, finish(&child.id, false));
    step(&mut s, adopt(LeadMode::CodexReader));
    let dir = tempfile::tempdir().unwrap();
    let journal = Journal(dir.path().join("journal"));
    s.save(&journal).unwrap();
    let mut restored = State::load(&journal, 11).unwrap();
    assert!(restored.reader_only(&child.id));
    step(&mut restored, adopt(LeadMode::CodexReader));
    step(
        &mut restored,
        Input::Connected {
            agent: child.id.clone(),
            session: Session {
                access: None,
                ..session("child")
            },
        },
    );
    refusal(
        &restored,
        as_agent(lead, send(&child.id)),
        Code::AccessExceedsLead,
    );
    refusal(
        &restored,
        as_agent(&child.id, OrchRequest::Start(request(None))),
        Code::NotPermittedForAgents,
    );
    assert!(matches!(
        step(
            &mut s,
            as_agent(
                lead,
                OrchRequest::Read {
                    agent: child.id.clone(),
                    turn: None,
                    max_bytes: None
                }
            )
        )
        .0,
        OrchResponse::ReadResult {
            result: Some(_),
            ..
        }
    ));
}

#[test]
fn adopted_codex_reconnect_never_interrupts_the_user_or_grants_new_access() {
    let mut s = state();
    let read = AccessProfile {
        fs: FsAccess::ReadOnly,
        ..access()
    };
    let native = |access| Session {
        native: NativeRef::Codex {
            thread_id: "personal".into(),
        },
        access: Some(access),
        ..session("t")
    };
    let adopt = |access| Input::Adopt {
        surface: Surface::Headless,
        location: at("/p"),
        session: native(access),
        mode: LeadMode::Standard,
    };
    let (OrchResponse::Started { agent }, _) = step(&mut s, adopt(read)) else {
        panic!()
    };
    let start = || as_agent(&agent.id, OrchRequest::Start(request(None)));
    let mut task = request(None);
    task.workspace = Workspace::NewTask {
        name: "test".into(),
    };
    refusal(
        &s,
        as_agent(&agent.id, OrchRequest::Start(task)),
        Code::AccessExceedsLead,
    );
    let (_, effects) = step(&mut s, start());
    assert!(
        matches!(&effects[..], [Effect::Start { agent, .. }] if agent.kind == AgentKind::Claude && agent.access == Some(read))
    );
    for wider in [
        access(),
        AccessProfile {
            approvals: ApprovalMode::AutoEdits,
            ..read
        },
    ] {
        let (_, effects) = step(
            &mut s,
            Input::Connected {
                agent: agent.id.clone(),
                session: native(wider),
            },
        );
        assert!(effects.is_empty());
        assert_eq!(s.agent(&agent.id).unwrap().phase, AgentPhase::Working);
        assert!(s.agent(&agent.id).unwrap().access.is_none());
        refusal(&s, start(), Code::AccessExceedsLead);
    }
    step(&mut s, adopt(access()));
    let (_, effects) = step(&mut s, start());
    assert!(
        matches!(&effects[..], [Effect::Start { agent, .. }] if agent.access == Some(access()))
    );
}

#[test]
fn daemon_root_without_pane_and_new_claude_id() {
    let mut s = state();
    let (OrchResponse::Started { agent }, _) = step(
        &mut s,
        Input::Adopt {
            surface: Surface::Headless,
            location: at("/p"),
            session: Session {
                native: NativeRef::Codex {
                    thread_id: "thread".into(),
                },
                ..session("t")
            },
            mode: LeadMode::Standard,
        },
    ) else {
        panic!()
    };
    let mut r = request(None);
    r.model = Some("claude-opus-5-5".into());
    let (reply, _) = step(&mut s, as_agent(&agent.id, OrchRequest::Start(r)));
    assert!(tool_output(&s, &agent.id, reply).contains("notify the lead"));
    assert_eq!(s.agents().count(), 2);
    assert_eq!(s.sidebar_agents().count(), 1);
    assert_eq!(
        s.sidebar_agents().next().unwrap().parent.as_ref(),
        Some(&agent.id)
    );
}

#[test]
fn gate_reopening_retries_a_queued_paste_once_without_a_new_turn() {
    let mut s = state();
    let (OrchResponse::Started { agent }, _) = step(&mut s, pane(1, "a", false)) else {
        panic!()
    };
    step(&mut s, finish(&agent.id, false));
    let (_, effects) = step(
        &mut s,
        person(OrchRequest::Send {
            agent: agent.id.clone(),
            text: "message".into(),
            interrupt: false,
        }),
    );
    let Effect::Send { message, .. } = &effects[0] else {
        panic!()
    };
    step(
        &mut s,
        Input::Requeue {
            agent: agent.id.clone(),
            message: message.clone(),
        },
    );
    // A draft prevents the timed retry. The next actual user turn must
    // still pick up the queued message through the normal Stop hook.
    let mut with_draft = s.clone();
    assert!(!with_draft.schedule_flush());
    let (_, resumed) = step(&mut with_draft, Input::Working(agent.id.clone()));
    assert!(resumed.is_empty());
    assert_eq!(with_draft.stop_message(&agent.id).unwrap().0, *message);
    step(
        &mut with_draft,
        Input::StopDelivery {
            agent: agent.id.clone(),
            message: message.clone(),
        },
    );
    assert!(with_draft.stop_message(&agent.id).is_none());
    s.retry_pane(&agent.id);
    s.retry_pane(&agent.id);
    assert!(s.schedule_flush());
    let (_, effects) = step(&mut s, Input::FlushResults);
    assert!(matches!(&effects[..],[Effect::Send{message:id,..}] if id==message));
    s.retry_pane(&agent.id);
    assert!(!s.schedule_flush());
}

fn tool_output(s: &State, caller: &str, response: OrchResponse) -> String {
    let reply = Reply::Ready(response);
    let context = mcp::ReplyContext::capture(s, s.agent(caller).unwrap(), &reply);
    mcp::render(&reply.receive().unwrap(), context)
}

#[test]
fn launch_receipt_does_not_claim_success_and_a_failed_start_stays_diagnosable() {
    let mut s = state();
    let lead = start(&mut s, None);
    let (reply, _) = step(&mut s, as_agent(&lead, OrchRequest::Start(request(None))));
    let OrchResponse::Started { ref agent } = reply else {
        panic!()
    };
    let id = agent.id.clone();
    let receipt = tool_output(&s, &lead, reply);
    assert!(receipt.contains(&id) && receipt.contains("Launch requested"));
    let read = || {
        as_agent(
            &lead,
            OrchRequest::Read {
                agent: id.clone(),
                turn: None,
                max_bytes: None,
            },
        )
    };
    let (reply, _) = step(&mut s, read());
    let pending = tool_output(&s, &lead, reply);
    assert!(pending.contains("Starting") && !pending.contains("Completed"));
    step(
        &mut s,
        Input::Ended {
            agent: id.clone(),
            error: Some(error(Code::AgentUnavailable, "private provider output")),
        },
    );
    let (reply, _) = step(&mut s, read());
    let failed = tool_output(&s, &lead, reply);
    assert!(
        failed.contains(&id) && failed.contains("Failed") && failed.contains("agent_unavailable")
    );
    assert!(!failed.contains("agent_list") && !failed.contains("private provider output"));
}

#[test]
fn background_lead_recovers_each_queued_turn_after_restart() {
    let mut s = state();
    let adopt = || Input::Adopt {
        session: Session {
            endpoint: "claude:consented".into(),
            access: None,
            ..session("background")
        },
        surface: Surface::Headless,
        location: at("/p"),
        mode: LeadMode::Standard,
    };
    let (OrchResponse::Started { agent }, _) = step(&mut s, adopt()) else {
        panic!()
    };
    let lead = agent.id;
    let child = start(&mut s, Some(&lead));
    step(
        &mut s,
        Input::Finished {
            agent: child.clone(),
            status: TurnStatus::Failed,
            text: "é".repeat(1100),
            continued: false,
        },
    );
    step(&mut s, Input::Working(child.clone()));
    step(&mut s, finish(&child, false));
    let dir = tempfile::tempdir().unwrap();
    let journal = Journal(dir.path().join("inbox"));
    s.save(&journal).unwrap();
    let mut s = State::load(&journal, 11).unwrap();
    step(&mut s, adopt());
    let read = |id: &str, turn| {
        as_agent(
            id,
            OrchRequest::Read {
                agent: child.clone(),
                turn,
                max_bytes: None,
            },
        )
    };
    let list = as_agent(
        &lead,
        OrchRequest::List {
            include_ended: false,
        },
    );
    let (listed, _) = step(&mut s, list);
    let hint = format!("agent={child} turn=1");
    let output = tool_output(&s, &lead, listed);
    assert!(output.contains(&hint) && output.contains("Unverified"));
    let (latest, _) = step(&mut s, read(&lead, None));
    let output = tool_output(&s, &lead, latest);
    assert!(output.contains("turn 2 Completed\ntest result") && output.contains(&hint));
    assert_eq!(s.agent(&lead).unwrap().queued_messages, 1);
    let (OrchResponse::Started { agent: other }, _) = step(&mut s, pane(2, "other", false)) else {
        panic!()
    };
    let (unrelated, _) = step(&mut s, read(&other.id, Some(1)));
    assert!(matches!(
        unrelated,
        OrchResponse::ReadResult { result: None, .. }
    ));
    assert!(!tool_output(&s, &other.id, unrelated).contains(&hint));
    let mcp::Call::Request(request) = mcp::parse(
        "agent_read",
        serde_json::json!({"agent":child,"turn":1}),
        "/p",
    )
    .unwrap() else {
        panic!()
    };
    let (earlier, effects) = step(&mut s, as_agent(&lead, request));
    assert!(matches!(earlier, OrchResponse::ReadResult {
        result: Some(TurnResult { turn: 1, status: TurnStatus::Failed, .. }),
        text, truncated: true, ..
    } if text == "é".repeat(1024)));
    assert!(effects.is_empty());
    assert_eq!(s.agent(&lead).unwrap().queued_messages, 0);
    assert_eq!(s.received_turn(&child), Some(2));
    assert!(matches!(
        step(&mut s, read(&lead, Some(1))).0,
        OrchResponse::ReadResult { result: None, .. }
    ));
}

#[test]
fn consented_background_lead_caps_workers_and_queues_results_until_read() {
    for plan in [false, true] {
        let mut s = state();
        let (OrchResponse::Started { agent: pane_lead }, _) =
            step(&mut s, pane(1, "background", plan))
        else {
            panic!()
        };
        let mut native = session("background");
        native.endpoint = "claude:consented".into();
        native.access = None;
        let (OrchResponse::Started { agent }, _) = step(
            &mut s,
            Input::Adopt {
                session: native,
                surface: Surface::Headless,
                location: at("/p"),
                mode: LeadMode::Standard,
            },
        ) else {
            panic!()
        };
        assert_eq!(agent.id, pane_lead.id);
        assert_eq!(agent.surface, Surface::Headless);
        assert!(
            s.reduce(pane(1, "background", false), 20).is_err(),
            "attachment cannot take over a consented lead"
        );
        let mut req = request(None);
        req.access = Some(AccessProfile {
            fs: FsAccess::Full,
            network: false,
            approvals: ApprovalMode::Never,
        });
        let (reply, effects) = step(&mut s, as_agent(&agent.id, OrchRequest::Start(req)));
        let output = tool_output(&s, &agent.id, reply);
        assert!(output.contains("agent_read") && !output.contains("automatically"));
        let Effect::Start { agent: child, .. } = &effects[0] else {
            panic!()
        };
        assert_eq!(
            child.access,
            Some(AccessProfile {
                fs: if plan {
                    FsAccess::ReadOnly
                } else {
                    FsAccess::WorkspaceWrite
                },
                ..access()
            })
        );
        let child = child.id.clone();
        step(
            &mut s,
            Input::Connected {
                agent: child.clone(),
                session: Session {
                    access: Some(AccessProfile {
                        fs: if plan {
                            FsAccess::ReadOnly
                        } else {
                            FsAccess::WorkspaceWrite
                        },
                        ..access()
                    }),
                    ..session(&child)
                },
            },
        );
        assert!(step(&mut s, finish(&agent.id, false)).1.is_empty());
        assert!(step(&mut s, finish(&child, false)).1.is_empty());
        assert_eq!(s.agent(&agent.id).unwrap().queued_messages, 1);
        step(&mut s, Input::Working(agent.id.clone()));
        assert!(
            s.stop_message(&agent.id).is_none(),
            "background hook delivery is not proven"
        );
        let (_, effects) = step(
            &mut s,
            as_agent(
                &agent.id,
                OrchRequest::Read {
                    agent: child,
                    turn: None,
                    max_bytes: None,
                },
            ),
        );
        assert!(effects.is_empty());
        assert_eq!(s.agent(&agent.id).unwrap().queued_messages, 0);
        step(
            &mut s,
            Input::Ended {
                agent: agent.id.clone(),
                error: None,
            },
        );
        assert!(s
            .reduce(as_agent(&agent.id, OrchRequest::Start(request(None))), 20)
            .is_err());
    }
}

#[test]
fn a_worker_with_a_received_answer_ends_and_is_never_lost() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("test.json");
    let journal = Journal(path.clone());
    let gone = || Input::Reconcile {
        endpoint: "test".into(),
        sessions: vec![],
    };
    let mut s = state();
    let lead = start(&mut s, None);
    let answered = start(&mut s, Some(&lead));
    let busy = start(&mut s, Some(&lead));
    step(&mut s, finish(&lead, false));
    let (_, effects) = step(&mut s, finish(&answered, false));
    let [Effect::Send { message, .. }] = &effects[..] else {
        panic!()
    };
    step(
        &mut s,
        Input::Acknowledged {
            agent: lead.clone(),
            message: message.clone(),
        },
    );
    assert_eq!(s.received_turn(&answered), Some(1));
    s.save(&journal).unwrap();
    s = State::load(&journal, 10).unwrap();
    step(&mut s, gone());
    assert_eq!(s.agent(&answered).unwrap().phase, AgentPhase::Stopped);
    assert_eq!(s.agent(&busy).unwrap().phase, AgentPhase::Lost);

    // A list saved by an earlier version is corrected when it is read.
    s.save(&journal).unwrap();
    let mut saved: serde_json::Value =
        serde_json::from_slice(&std::fs::read(&path).unwrap()).unwrap();
    saved["data"]["records"][&answered]["agent"]["phase"] = "lost".into();
    std::fs::write(&path, serde_json::to_vec(&saved).unwrap()).unwrap();
    s = State::load(&journal, 10).unwrap();
    assert_eq!(s.agent(&answered).unwrap().phase, AgentPhase::Stopped);
    assert_eq!(s.agent(&busy).unwrap().phase, AgentPhase::Lost);
}
