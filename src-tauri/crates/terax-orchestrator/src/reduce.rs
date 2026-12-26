use super::*;
use policy::live;
use AgentPhase::*;

pub fn valid_thread_id(id: &str) -> bool {
    id.len() == 36
        && id.bytes().enumerate().all(|(i, b)| {
            if matches!(i, 8 | 13 | 18 | 23) {
                b == b'-'
            } else {
                b.is_ascii_hexdigit()
            }
        })
}

pub struct Transition {
    pub state: State,
    pub effects: Vec<Effect>,
    pub response: OrchResponse,
}

impl State {
    pub fn reduce(&self, input: Input, now: u64) -> Result<Transition> {
        let mut state = self.clone();
        let mut effects = vec![];
        let response = match input {
            Input::Request {
                caller,
                request,
                location,
            } => {
                let response = state.request(&caller, request, location, now, &mut effects)?;
                state.consume(&caller, &response, &mut effects);
                response
            }
            Input::Adopt {
                session,
                surface,
                location,
                mode,
            } => state.adopt(session, surface, location, mode, now, &mut effects)?,
            signal => {
                state.observe(signal, now, &mut effects)?;
                OrchResponse::Done
            }
        };
        state.prune(now);
        state.track_deadlines(now);
        Ok(Transition {
            state,
            effects,
            response,
        })
    }

    pub(super) fn id(&mut self, prefix: &str) -> String {
        self.data.serial += 1;
        format!("{prefix}_{:012x}", self.data.serial)
    }

    pub(super) fn event(&mut self, make: impl FnOnce(u64) -> OrchEvent) {
        self.data.seq += 1;
        self.events.push_back(make(self.data.seq));
        if self.events.len() > 512 {
            self.events.pop_front();
        }
    }

    pub(super) fn phase(&mut self, id: &str, phase: AgentPhase, now: u64) {
        let a = &mut self.data.records.get_mut(id).unwrap().agent;
        if a.phase == phase {
            return;
        }
        a.phase = phase;
        a.phase_since = now;
        self.event(|seq| OrchEvent::PhaseChanged {
            agent: id.into(),
            phase,
            seq,
            at: now,
        });
    }

    pub(super) fn poll(&self, caller: &Caller, request: &OrchRequest) -> Result<OrchResponse> {
        let source = self.caller(caller)?;
        let OrchRequest::Wait { agents, after, .. } = request else {
            unreachable!()
        };
        for id in agents {
            self.visible(source, id)?;
        }
        let mut events = vec![];
        for event in &self.events {
            let (id, seq) = match event {
                OrchEvent::PhaseChanged { agent, seq, .. }
                | OrchEvent::TurnFinished { agent, seq, .. }
                | OrchEvent::MessageDelivered { agent, seq, .. }
                | OrchEvent::MessageFailed { agent, seq, .. }
                | OrchEvent::Ended { agent, seq, .. } => (agent, *seq),
            };
            if source.is_some()
                && !matches!(
                    event,
                    OrchEvent::TurnFinished { .. }
                        | OrchEvent::MessageFailed { .. }
                        | OrchEvent::Ended { .. }
                        | OrchEvent::PhaseChanged {
                            phase: NeedsInput | NeedsApproval,
                            ..
                        }
                )
            {
                continue;
            }
            if seq > after.unwrap_or(0)
                && (agents.is_empty() || agents.contains(id))
                && self.visible(source, id).is_ok()
            {
                events.push(event.clone());
                // An MCP wait returns one event. Leave the cursor on that event so
                // the next call cannot skip a second result in a busy worker's history.
                if source.is_some() {
                    return Ok(OrchResponse::Waited {
                        events,
                        timed_out: false,
                        cursor: seq,
                    });
                }
            }
        }
        Ok(OrchResponse::Waited {
            timed_out: events.is_empty(),
            events,
            cursor: self.data.seq,
        })
    }

    fn create(
        &mut self,
        parent: Option<OrchAgent>,
        req: &StartRequest,
        loc: Location,
        ceiling: AccessProfile,
        now: u64,
    ) -> OrchAgent {
        let depth = parent.as_ref().map_or(0, |p| p.depth + 1);
        let root = parent.as_ref().map(|p| p.root.clone());
        // Freeze the launch restriction before asynchronous dispatch. A later
        // policy change in the lead must never change this worker's tools.
        let reader = parent
            .as_ref()
            .map_or(ReaderStatus::Regular, |p| self.data.records[&p.id].reader);
        let parent = parent.map(|p| p.id.clone());
        let id = self.id("ag");
        if let Some(root) = &root {
            self.data.starts.entry(root.clone()).or_default().push(now);
        }
        let agent = OrchAgent {
            id: id.clone(),
            kind: req.kind,
            name: req.name.clone(),
            model: req.model.clone(),
            effort: req.effort.clone(),
            parent,
            root: root.unwrap_or_else(|| id.clone()),
            depth,
            project_root: loc.project,
            cwd: loc.cwd,
            task_id: loc.task_id,
            native: None,
            surface: Surface::Headless,
            phase: Starting,
            observed: Observed::Live,
            access: None,
            started_at: now,
            phase_since: now,
            last_result: None,
            queued_messages: 0,
            usage: None,
            error: None,
            lead_ended: false,
        };
        self.data.records.insert(
            id.clone(),
            Record {
                agent: agent.clone(),
                endpoint: None,
                ceiling,
                typed: false,
                reader,
                plan: None,
                turn: 1,
                last_native_turn: None,
                worker_hash: None,
                hook_session: None,
                final_ids: Default::default(),
                before_stop: None,
                text: None,
                whole: None,
                ending: None,
                received_turn: None,
            },
        );
        self.event(|seq| OrchEvent::PhaseChanged {
            agent: id,
            phase: Starting,
            seq,
            at: now,
        });

        agent
    }

    fn adopt(
        &mut self,
        session: Session,
        surface: Surface,
        location: Location,
        mode: LeadMode,
        now: u64,
        effects: &mut Vec<Effect>,
    ) -> Result<OrchResponse> {
        self.prune(now);
        let unknown = || error(Code::CallerUnknown, "Unverified pane session");
        let pty_id = match surface {
            Surface::Pane { pty_id, .. } => Some(pty_id),
            Surface::Headless
                if matches!(session.native, NativeRef::Codex { .. })
                    || session.endpoint == "claude:consented" =>
            {
                None
            }
            _ => return Err(unknown()),
        };
        let (kind, ceiling) = match &session.native {
            NativeRef::Claude { short_id: None, .. } => (
                AgentKind::Claude,
                AccessProfile {
                    fs: FsAccess::WorkspaceWrite,
                    network: false,
                    approvals: if matches!(surface, Surface::Pane { .. }) {
                        mode.approvals()
                    } else {
                        ApprovalMode::Ask
                    },
                },
            ),
            NativeRef::Codex { .. } => (AgentKind::Codex, session.access.ok_or_else(unknown)?),
            NativeRef::Antigravity { .. } => (
                AgentKind::Antigravity,
                session.access.unwrap_or(AccessProfile {
                    fs: FsAccess::WorkspaceWrite,
                    network: false,
                    approvals: ApprovalMode::Ask,
                }),
            ),
            _ => return Err(unknown()),
        };
        if mode == LeadMode::CodexReader
            && (kind != AgentKind::Codex
                || ceiling.fs != FsAccess::ReadOnly
                || ceiling.network
                || ceiling.approvals != ApprovalMode::Ask)
        {
            return Err(unknown());
        }
        let mut existing = None;
        for r in self.data.records.values() {
            let a = &r.agent;
            let live = !ended(a.phase) && a.observed == Observed::Live;
            if a.native.as_ref() == Some(&session.native) {
                let linked = (kind == AgentKind::Codex
                    && (a.surface == Surface::Headless || surface == Surface::Headless))
                    || (kind == AgentKind::Claude
                        && session.endpoint == "claude:consented"
                        && surface == Surface::Headless);
                if !r.typed
                    || a.project_root != location.project
                    || live && surface != a.surface && !linked
                {
                    return Err(unknown());
                }
                existing = Some(a.id.clone());
            } else if live && matches!(a.surface,Surface::Pane{pty_id:p,..} if Some(p)==pty_id) {
                return Err(unknown());
            }
        }
        let id = if let Some(id) = existing {
            let r = self.data.records.get_mut(&id).unwrap();
            if ended(r.agent.phase) {
                r.agent.phase = Starting;
            }
            r.agent.error = None;
            if kind == AgentKind::Claude
                && (session.endpoint == "claude:consented"
                    || r.endpoint.as_deref() == Some("claude:consented"))
            {
                r.endpoint = Some(session.endpoint.clone());
            }
            r.agent.cwd = location.cwd;
            r.ceiling = ceiling;
            for child in self
                .data
                .records
                .values_mut()
                .filter(|r| r.agent.parent.as_deref() == Some(&id))
            {
                child.agent.lead_ended = false;
            }
            id
        } else {
            self.create(
                None,
                &StartRequest {
                    kind,
                    name: format!("{kind:?}"),
                    model: None,
                    effort: None,
                    prompt: String::new(),
                    parent: None,
                    access: None,
                    workspace: Workspace::Project,
                },
                location,
                ceiling,
                now,
            )
            .id
        };
        let r = self.data.records.get_mut(&id).unwrap();
        r.typed = true;
        r.reader = if mode == LeadMode::CodexReader {
            ReaderStatus::Restricted
        } else {
            ReaderStatus::Regular
        };
        r.plan = (kind == AgentKind::Claude).then_some(
            mode == LeadMode::ClaudePlan
                || (session.endpoint == "claude:consented" && r.plan == Some(true)),
        );
        r.agent.surface = surface;
        self.bind(&id, session, now, effects)?;
        Ok(OrchResponse::Started {
            agent: Box::new(self.agent(&id)?.clone()),
        })
    }

    pub(super) fn read_result(
        &self,
        source: Option<&OrchAgent>,
        agent: AgentId,
        turn: Option<u32>,
        max_bytes: Option<u32>,
    ) -> Result<OrchResponse> {
        let a = self.visible(source, &agent)?;
        let latest = a
            .last_result
            .as_ref()
            .filter(|r| turn.is_none_or(|t| t == r.turn));
        // Earlier turns survive only as previews in the original lead's inbox.
        let result = latest.or_else(|| {
            let requested = turn?;
            self.queued_results(&source?.id)
                .find(|(id, r, _)| *id == agent && r.turn == requested)
                .map(|(_, r, _)| r)
        });
        let mut text = String::new();
        let mut truncated = false;
        if let Some(r) = result {
            let full = latest.and_then(|_| self.data.records[&agent].text.as_deref());
            let raw = full.unwrap_or(&r.preview);
            let limit = self
                .limits
                .message_bytes
                .min(max_bytes.unwrap_or(u32::MAX) as usize);
            text = raw[..raw.floor_char_boundary(limit)].into();
            truncated = text.len() < raw.len() || (full.is_none() && r.truncated);
        }
        Ok(OrchResponse::ReadResult {
            agent,
            result: result.cloned(),
            text,
            truncated,
        })
    }

    fn request(
        &mut self,
        caller: &Caller,
        req: OrchRequest,
        location: Option<Location>,
        now: u64,
        effects: &mut Vec<Effect>,
    ) -> Result<OrchResponse> {
        use OrchRequest::*;
        let forbidden = || error(Code::NotPermittedForAgents, "Person action only");
        if *caller != Caller::Person
            && matches!(
                req,
                AnswerPrompt { .. } | OpenTerminal { .. } | Remove { .. }
            )
        {
            return Err(forbidden());
        }
        let source = self.caller(caller)?;
        if source.is_some_and(|s| self.reader_only(&s.id) && s.parent.is_some()) {
            return Err(forbidden());
        }
        match req {
            Start(req) => {
                let loc = location.ok_or_else(|| {
                    error(
                        Code::UnsupportedWorkspace,
                        "Expected authorized local workspace",
                    )
                })?;
                let parent = match source {
                    Some(a) => Some(a),
                    None => req.parent.as_deref().map(|id| self.agent(id)).transpose()?,
                };
                let ceiling = self.check_start(parent, &req, &loc, now)?;
                let agent = self.create(parent.cloned(), &req, loc, ceiling, now);
                effects.push(Effect::Start {
                    agent: Box::new(OrchAgent {
                        access: Some(ceiling),
                        ..agent.clone()
                    }),
                    prompt: req.prompt,
                });
                Ok(OrchResponse::Started {
                    agent: Box::new(agent),
                })
            }
            List { include_ended } => Ok(OrchResponse::Listed {
                agents: self
                    .agents()
                    .filter(|a| {
                        (include_ended || !ended(a.phase)) && self.visible(source, &a.id).is_ok()
                    })
                    .cloned()
                    .collect(),
            }),
            Read {
                agent,
                turn,
                max_bytes,
            } => self.read_result(source, agent, turn, max_bytes),
            Wait { .. } => self.poll(caller, &req),
            Send {
                agent,
                text,
                interrupt,
            } => {
                let target = self.visible(source, &agent)?;
                live(target)?;
                if source.is_some_and(|s| {
                    self.reader_only(&s.id)
                        && (self.data.records[&agent].reader != ReaderStatus::Restricted
                            || target.cwd != s.cwd)
                }) {
                    return Err(error(Code::AccessExceedsLead, "This Codex session can only send tasks to verified Claude readers in the current folder. Start a new read-only worker if the previous one predates a restart."));
                }
                if source.is_some_and(|s| {
                    s.parent.as_deref() != Some(&agent) && !self.descendant(target, &s.id)
                }) {
                    return Err(forbidden());
                }
                self.check_text(&text)?;
                let root = target.root.clone();
                let automated = source.is_some();
                if automated
                    && self
                        .data
                        .sends
                        .get(&root)
                        .into_iter()
                        .flatten()
                        .filter(|t| now.saturating_sub(**t) < 3_600_000)
                        .count()
                        >= self.limits.messages_hourly
                {
                    return Err(error(
                        Code::BudgetExceeded,
                        "Hourly agent message limit reached. A message from a person resets it.",
                    ));
                }
                let text = if let Some(s) = source {
                    format!("[Agent {}] through Terax (not the person)\n{text}", s.id)
                } else {
                    text
                };
                let reply = self.queue(&agent, text, interrupt, effects)?;
                if automated {
                    self.data.sends.entry(root).or_default().push(now);
                } else {
                    self.data.sends.remove(&root);
                    if let Some(record) = self.data.records.get_mut(&root) {
                        if record
                            .agent
                            .error
                            .as_ref()
                            .is_some_and(|e| e.code == Code::BudgetExceeded)
                        {
                            record.agent.error = None;
                        }
                    }
                }
                Ok(reply)
            }
            Stop { agent, descendants } => {
                let target = self.visible(source, &agent)?;
                policy::stoppable(target)?;
                if source.is_some_and(|s| !self.descendant(target, &s.id)) {
                    return Err(forbidden());
                }
                let mut agents = vec![agent.clone()];
                if descendants == Descendants::Stop {
                    for a in self
                        .agents()
                        .filter(|a| !ended(a.phase) && self.descendant(a, &agent))
                    {
                        policy::stoppable(a)?;
                        agents.push(a.id.clone());
                    }
                }
                for id in agents.iter().rev() {
                    let record = self.data.records.get_mut(id).unwrap();
                    record.before_stop.get_or_insert(record.agent.phase);
                    self.phase(id, Stopping, now);
                    effects.push(Effect::Stop(id.clone()));
                }

                Ok(OrchResponse::Stopped { agents })
            }
            Remove { agent } => {
                let a = self.agent(&agent)?;
                if !ended(a.phase) && a.observed == Observed::Live {
                    return Err(error(Code::InvalidRequest, "Stop before removing"));
                }
                self.clear_prompts(&agent);
                self.data.messages.retain(|_, m| m.target != agent);
                self.detach(&agent);
                self.remove_record(&agent, now);
                Ok(OrchResponse::Done)
            }
            AnswerPrompt { prompt, answer } => {
                let (key, p) = self
                    .prompts
                    .iter()
                    .find(|(_, p)| p.id == prompt)
                    .ok_or_else(|| error(Code::NotFound, "Unknown prompt"))?;
                live(self.agent(&p.agent)?)?;
                let choice = match &answer {
                    PromptAnswer::Allow => PromptChoice::Allow,
                    PromptAnswer::AllowForSession => PromptChoice::AllowForSession,
                    PromptAnswer::Deny { message } => {
                        if let Some(m) = message {
                            self.check_text(m)?
                        }
                        PromptChoice::Deny
                    }
                    PromptAnswer::Answer { text } => {
                        self.check_text(text)?;
                        PromptChoice::Answer
                    }
                };
                if !p.choices.contains(&choice) {
                    return Err(error(Code::InvalidRequest, "Invalid prompt choice"));
                }
                if !self.answering.insert(key.clone()) {
                    return Err(error(Code::InvalidRequest, "Answer pending resolution"));
                }
                effects.push(Effect::Answer(key.clone(), answer));
                Ok(OrchResponse::Done)
            }
            OpenTerminal { agent } => {
                let a = self.agent(&agent)?;
                live(a)?;
                if let Some(NativeRef::Claude {
                    short_id: Some(short),
                    session_id,
                }) = &a.native
                {
                    if self.worker_hash(&agent).is_some()
                        && valid_thread_id(session_id)
                        && short.len() == 8
                        && session_id.starts_with(short)
                    {
                        return Ok(OrchResponse::Opened {
                            argv: vec!["claude".into(), "attach".into(), short.clone()],
                            cwd: a.cwd.clone(),
                        });
                    }
                }
                if let Some(NativeRef::Codex { thread_id }) = &a.native {
                    if valid_thread_id(thread_id) {
                        return Ok(OrchResponse::Opened {
                            argv: vec![
                                "codex".into(),
                                "--remote".into(),
                                "unix://".into(),
                                "resume".into(),
                                thread_id.clone(),
                            ],
                            cwd: a.cwd.clone(),
                        });
                    }
                }
                Err(error(
                    Code::AgentUnavailable,
                    "Terminal attachment unavailable",
                ))
            }
        }
    }

    pub(super) fn detach(&mut self, id: &str) {
        for r in self
            .data
            .records
            .values_mut()
            .filter(|r| r.agent.parent.as_deref() == Some(id) && !ended(r.agent.phase))
        {
            r.agent.lead_ended = true;
        }
    }

    pub(super) fn prune(&mut self, now: u64) {
        self.data.workers.prune(now);
        for history in [&mut self.data.starts, &mut self.data.sends] {
            history.retain(|_, times| {
                times.retain(|t| now.saturating_sub(*t) < 3_600_000);
                !times.is_empty()
            });
        }
        let mut history: Vec<_> = self
            .agents()
            .filter(|a| ended(a.phase))
            .map(|a| (a.phase_since, a.id.clone()))
            .collect();
        history.sort_unstable();
        for (i, (at, id)) in history.into_iter().rev().enumerate() {
            if i >= 200 || now.saturating_sub(at) >= 7 * 86_400_000 {
                self.remove_record(&id, now);
            }
        }
        self.prune_inboxes(now);
    }
}
