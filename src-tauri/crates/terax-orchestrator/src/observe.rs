use super::*;
use AgentPhase::*;

impl State {
    fn owner(&self, key: &PromptKey) -> Result<String> {
        self.data
            .records
            .iter()
            .find(|(_, r)| {
                !ended(r.agent.phase)
                    && r.endpoint.as_ref() == Some(&key.endpoint)
                    && r.agent.native.as_ref().map(native_id) == Some(&key.native)
            })
            .map(|(id, _)| id.clone())
            .ok_or_else(|| error(Code::NotFound, "Unknown session"))
    }

    pub(super) fn bind(
        &mut self,
        id: &str,
        mut session: Session,
        now: u64,
        effects: &mut Vec<Effect>,
    ) -> Result<()> {
        let a = self.agent(id)?;
        let native = native_id(&session.native);
        if (session.endpoint == "claude:bg" && !self.typed(id) && self.worker_hash(id).is_none())
            || ended(a.phase)
            || native.is_empty()
            || session.endpoint.is_empty()
            || !matches!(
                (a.kind, &session.native),
                (AgentKind::Claude, NativeRef::Claude { .. })
                    | (AgentKind::Codex, NativeRef::Codex { .. })
                    | (AgentKind::Antigravity, NativeRef::Antigravity { .. })
            )
            || a.native.as_ref().is_some_and(|n| native_id(n) != native)
            || self.data.records[id]
                .endpoint
                .as_ref()
                .is_some_and(|e| *e != session.endpoint)
            || self.data.records.values().any(|r| {
                r.agent.id != id
                    && !ended(r.agent.phase)
                    && r.endpoint.as_ref() == Some(&session.endpoint)
                    && r.agent.native.as_ref().map(native_id) == Some(native)
            })
        {
            return Err(error(Code::CallerUnknown, "Invalid native session binding"));
        }
        let r = self.data.records.get_mut(id).unwrap();
        // A person's own session can change policy while disconnected. Only
        // a fresh verified adoption can raise its delegation ceiling.
        if r.typed && r.agent.kind == AgentKind::Codex {
            session.access = session
                .access
                .filter(|&access| cap_access(access, r.ceiling, true) == access);
        }
        let codex_worker = r.agent.kind == AgentKind::Codex && r.agent.parent.is_some();
        let refusal = match session.access {
            Some(access)
                if codex_worker
                    && r.agent.native.is_some()
                    && !access.network
                    && access.fs <= r.ceiling.fs
                    && access.fs != FsAccess::Full =>
            {
                None
            }
            Some(access) if cap_access(access, r.ceiling, true) != access => {
                Some("Connector exceeded launch access")
            }
            // Claude enforces launch settings without reporting a native profile.
            None if r.agent.kind == AgentKind::Codex && r.agent.parent.is_some() => {
                if r.agent.native.is_some() {
                    r.agent.observed = Observed::Stale {
                        since: now,
                        reason: "Could not verify worker permissions".into(),
                    };
                    return Ok(());
                }
                Some("Codex did not report a recognized worker access policy")
            }
            _ => None,
        };
        r.agent.native = Some(session.native);
        r.endpoint = Some(session.endpoint);
        self.data.workers.record(r, now);
        if let Some(message) = refusal {
            effects.push(Effect::Stop(id.to_owned()));
            return self.end(
                id,
                Failed,
                Some(error(Code::AccessExceedsLead, message)),
                now,
                effects,
            );
        }
        if matches!(session.phase, Working | NeedsApproval | NeedsInput)
            && r.agent
                .last_result
                .as_ref()
                .is_some_and(|result| result.turn == r.turn)
        {
            r.turn = r
                .turn
                .checked_add(1)
                .ok_or_else(|| error(Code::BudgetExceeded, "Turn counter exhausted"))?;
        }

        if codex_worker {
            if let Some(actual) = session.access {
                r.ceiling = cap_access(actual, r.ceiling, false);
            }
        }
        r.agent.access = session.access;
        r.agent.observed = Observed::Live;
        if ended(session.phase) {
            return self.end(id, session.phase, None, now, effects);
        }
        if r.agent.phase != Stopping {
            if session.phase == Idle {
                self.clear_prompts(id);
            }
            self.phase(id, self.prompt_phase(id).unwrap_or(session.phase), now);
            self.flush(id, effects);
        }
        Ok(())
    }

    fn prompt_phase(&self, id: &str) -> Option<AgentPhase> {
        self.prompts().find(|p| p.agent == id).map(|p| {
            if matches!(p.prompt, PromptKind::Question { .. }) {
                NeedsInput
            } else {
                NeedsApproval
            }
        })
    }

    fn resolve(&mut self, key: PromptKey) -> Option<OrchPrompt> {
        self.answering.remove(&key);
        let prompt = self.prompts.remove(&key);
        if prompt.as_ref().is_some_and(|p| self.notified.remove(&p.id)) {
            self.discard_resolved_notices();
        }
        // Request numbers start again with a restarted service.
        let known = prompt.as_ref().is_none_or(|p| {
            self.agent(&p.agent)
                .is_ok_and(|a| a.observed == Observed::Live)
        });
        if known && !self.resolved.contains(&key) {
            self.resolved.push_back(key);
            if self.resolved.len() > 256 {
                self.resolved.pop_front();
            }
        }
        prompt
    }

    pub(super) fn clear_prompts(&mut self, id: &str) {
        let keys: Vec<_> = self
            .prompts
            .iter()
            .filter(|(_, p)| p.agent == id)
            .map(|(key, _)| key.clone())
            .collect();
        for key in keys {
            self.resolve(key);
        }
    }

    pub(super) fn observe(
        &mut self,
        input: Input,
        now: u64,
        effects: &mut Vec<Effect>,
    ) -> Result<()> {
        match input {
            Input::Request { .. } | Input::Adopt { .. } => unreachable!(),
            Input::CheckDeadlines => self.check_deadlines(now, effects)?,
            Input::WakeDelivery { agent, message } => {
                if self
                    .wake_message(&agent)
                    .is_none_or(|(id, _)| id != message)
                {
                    return Err(error(Code::NotFound, "Wake no longer pending"));
                }
                let pending = self.data.messages.get_mut(&message).unwrap();
                pending.delivery = Delivery::Sent;
                pending.via_waiter = true;
                let a = &mut self.data.records.get_mut(&agent).unwrap().agent;
                a.queued_messages = a.queued_messages.saturating_sub(1);
            }
            Input::ClaudeMode { agent, mode } => {
                if self.agent(&agent)?.kind != AgentKind::Claude {
                    return Err(error(Code::CallerUnknown, "Expected Claude"));
                }
                let r = self.data.records.get_mut(&agent).unwrap();
                r.plan = Some(mode == LeadMode::ClaudePlan);
                r.ceiling.approvals = if r.typed && matches!(r.agent.surface, Surface::Pane { .. })
                {
                    mode.approvals()
                } else {
                    r.ceiling.approvals.min(mode.approvals())
                };
            }
            Input::FlushResults => {
                self.flush_scheduled = false;
                for id in std::mem::take(&mut self.pending_wakes) {
                    if self.data.records.contains_key(&id) {
                        self.flush(&id, effects);
                    }
                }
            }
            Input::Connected { agent, session } => self.bind(&agent, session, now, effects)?,
            Input::HookSession {
                agent,
                session,
                pid,
            } => {
                self.agent(&agent)?;
                let record = self.data.records.get_mut(&agent).unwrap();
                record.hook_session = Some((session, pid));
                self.data.workers.record(record, now);
            }
            Input::WorkerBlocked {
                agent,
                error: reason,
            } => {
                let a = self.agent(&agent)?;
                if ended(a.phase) {
                    return Ok(());
                }
                if a.kind != AgentKind::Claude || self.typed(&agent) {
                    return Err(error(
                        Code::InvalidRequest,
                        "Expected a managed Claude worker",
                    ));
                }
                self.clear_prompts(&agent);
                let r = self.data.records.get_mut(&agent).unwrap();
                r.worker_hash = None;
                r.before_stop = None;
                r.agent.observed = Observed::Stale {
                    since: now,
                    reason: reason.message.clone(),
                };
                r.agent.error = Some(reason);
            }
            Input::WorkerStale(id) => {
                let agent = &mut self
                    .data
                    .records
                    .get_mut(&id)
                    .ok_or_else(|| error(Code::NotFound, "Unknown worker"))?
                    .agent;
                agent.observed = Observed::Stale {
                    since: now,
                    reason: if agent.kind == AgentKind::Codex {
                        "Could not verify worker permissions"
                    } else {
                        "Incomplete worker status"
                    }
                    .into(),
                };
            }
            Input::Disconnected { endpoint, reason } => {
                self.answering.retain(|key| key.endpoint != endpoint);
                self.resolved.retain(|key| key.endpoint != endpoint);
                for r in self
                    .data
                    .records
                    .values_mut()
                    .filter(|r| r.endpoint.as_ref() == Some(&endpoint) && !ended(r.agent.phase))
                {
                    r.agent.observed = Observed::Stale {
                        since: now,
                        reason: reason.clone(),
                    };
                }
            }
            Input::Reconcile { endpoint, sessions } => {
                let ids: Vec<_> = self
                    .data
                    .records
                    .values()
                    .filter(|r| {
                        r.endpoint.as_ref() == Some(&endpoint)
                            && matches!(r.agent.observed, Observed::Stale { .. })
                    })
                    .map(|r| r.agent.id.clone())
                    .collect();
                for id in ids {
                    let native = self.agent(&id)?.native.as_ref().map(native_id);
                    let mut matches = sessions
                        .iter()
                        .filter(|s| s.endpoint == endpoint && Some(native_id(&s.native)) == native);
                    if let Some(session) = matches.next() {
                        if matches.next().is_some() {
                            return Err(error(Code::CallerUnknown, "Ambiguous session"));
                        }
                        self.bind(&id, session.clone(), now, effects)?;
                    } else {
                        self.end(&id, Lost, None, now, effects)?;
                    }
                }
            }
            Input::Prompt {
                key,
                prompt,
                choices,
            } => {
                if self.prompts.contains_key(&key) || self.resolved.contains(&key) {
                    return Ok(());
                }
                let agent = self.owner(&key)?;
                policy::live(self.agent(&agent)?)?;
                self.data.seq += 1;
                let id = format!("prompt_{:012x}", self.data.seq);
                self.prompts.insert(
                    key,
                    OrchPrompt {
                        id,
                        agent: agent.clone(),
                        prompt,
                        choices,
                        at: now,
                    },
                );
                self.phase(&agent, self.prompt_phase(&agent).unwrap(), now);
            }
            Input::AnswerFailed { key, error } => {
                if self.answering.remove(&key) {
                    if let Some(p) = self.prompts.get(&key) {
                        self.data.records.get_mut(&p.agent).unwrap().agent.error = Some(error);
                    }
                }
            }
            Input::StopFailed { agent, error } => {
                self.agent(&agent)?;
                let record = self.data.records.get_mut(&agent).unwrap();
                if record.agent.phase == Stopping && record.before_stop.is_some() {
                    if record.before_stop == Some(Starting)
                        && record.worker_hash.is_some()
                        && record.agent.kind == AgentKind::Claude
                        && !record.typed
                    {
                        return self.observe(
                            Input::WorkerBlocked {
                                agent,
                                error: crate::error(Code::AgentUnavailable, "Terax withheld the assignment but could not confirm the worker stopped. Check Claude Code before retrying."),
                            },
                            now,
                            effects,
                        );
                    }
                    record.agent.error = Some(error);
                    let mut phase = record.before_stop.take().unwrap_or(Working);
                    if matches!(phase, NeedsApproval | NeedsInput) {
                        phase = self.prompt_phase(&agent).unwrap_or(Working);
                    }
                    self.phase(&agent, phase, now);
                    self.flush(&agent, effects);
                }
            }
            Input::Resolved(key) => {
                if let Some(p) = self.resolve(key) {
                    if self.agent(&p.agent)?.phase != Stopping {
                        self.phase(
                            &p.agent,
                            self.prompt_phase(&p.agent).unwrap_or(Working),
                            now,
                        );
                        self.flush(&p.agent, effects);
                    }
                }
            }
            Input::Acknowledged { agent, message } => {
                self.settle(&agent, &message, None)?;
            }
            Input::SendFailed {
                agent,
                message,
                error,
            } => {
                let refused = error.code == Code::TargetBusyAtPrompt;
                let pending = self.settle(&agent, &message, Some(error))?;
                // A definite refusal can retry at idle. A lost reply cannot.
                for entry in pending.results {
                    self.append_result(&agent, entry, pending.manual_only || !refused);
                }
            }
            Input::Ended { agent, error } => {
                self.end(
                    &agent,
                    if error.is_some() { Failed } else { Stopped },
                    error,
                    now,
                    effects,
                )?;
            }
            Input::WorkerFinal {
                agent,
                event,
                observation,
            } => {
                if self.received_final(&agent, &event) {
                    return Ok(());
                }
                self.observe(*observation, now, effects)?;
                let record = self
                    .data
                    .records
                    .get_mut(&agent)
                    .ok_or_else(|| error(Code::NotFound, "Unknown worker"))?;
                record.final_ids.push_back(event);
                if record.final_ids.len() > 128 {
                    record.final_ids.pop_front();
                }
            }
            Input::WorkerKey { agent, hash } => {
                let a = self.agent(&agent)?;
                if a.phase != Starting
                    || a.observed != Observed::Live
                    || self.worker_hash(&agent).is_some()
                {
                    return Err(error(Code::InvalidRequest, "Unexpected worker credential"));
                }
                self.data.records.get_mut(&agent).unwrap().worker_hash = Some(hash);
            }
            Input::StopDelivery { agent, message } => {
                if self
                    .stop_message(&agent)
                    .is_none_or(|(id, _)| id != message)
                {
                    return Err(error(Code::InvalidRequest, "Message no longer queued"));
                }
                self.data.messages.get_mut(&message).unwrap().delivery = Delivery::Sent;
                self.continuations.insert(agent.clone(), message);
                self.observe(
                    Input::Finished {
                        agent,
                        status: TurnStatus::Completed,
                        text: String::new(),
                        continued: true,
                    },
                    now,
                    effects,
                )?;
            }
            Input::TerminalOnly(key) => {
                self.answering.remove(&key);
                if let Some(prompt) = self.prompts.get_mut(&key) {
                    prompt.choices = vec![PromptChoice::OpenTerminal];
                }
            }
            Input::Usage { agent, usage } => {
                policy::live(self.agent(&agent)?)?;
                self.data.records.get_mut(&agent).unwrap().agent.usage = Some(usage);
            }
            Input::Surface { agent, surface } => {
                self.agent(&agent)?;
                self.data.records.get_mut(&agent).unwrap().agent.surface = surface;
            }
            Input::Requeue { agent, message } => {
                let pending = self
                    .data
                    .messages
                    .get_mut(&message)
                    .filter(|m| m.target == agent && m.delivery == Delivery::Sent)
                    .ok_or_else(|| error(Code::NotFound, "No matching sent message"))?;
                pending.delivery = Delivery::Queued;
                pending.dispatched_text = None;
                self.data
                    .records
                    .get_mut(&agent)
                    .unwrap()
                    .agent
                    .queued_messages += 1;
                self.discard_resolved_notices();
            }
            Input::CompletedTurn {
                agent,
                native_turn,
                status,
                text,
            } => {
                if self.last_native_turn(&agent) == Some(&native_turn) {
                    return Ok(());
                }
                self.observe(
                    Input::Finished {
                        agent: agent.clone(),
                        status,
                        text,
                        continued: false,
                    },
                    now,
                    effects,
                )?;
                self.data.records.get_mut(&agent).unwrap().last_native_turn = Some(native_turn);
            }
            Input::Interrupted(agent) => {
                let a = self.agent(&agent)?;
                policy::live(a)?;
                if a.kind != AgentKind::Claude || !self.typed(&agent) {
                    return Err(error(Code::CallerUnknown, "Expected Claude lead"));
                }
                self.interrupted.insert(agent.clone());
                self.pending_wakes.remove(&agent);
                self.clear_prompts(&agent);
                self.phase(&agent, Idle, now);
                let sent: Vec<_> = self
                    .data
                    .messages
                    .iter()
                    .filter(|(_, m)| m.target == agent && m.delivery == Delivery::Sent)
                    .map(|(mid, _)| mid.clone())
                    .collect();
                for mid in sent {
                    self.unconfirmed(&mid);
                }
                self.discard_resolved_notices();
                self.flush(&agent, effects);
            }
            Input::ClaudeContinued(agent) => {
                let a = self.agent(&agent)?;
                policy::live(a)?;
                if !self.typed(&agent)
                    || a.kind != AgentKind::Claude
                    || !matches!(a.surface, Surface::Pane { .. })
                    || self.interrupted(&agent)
                    || !matches!(a.phase, Idle | Working)
                {
                    return Err(error(Code::CallerUnknown, "Expected an active Claude turn"));
                }
                // A different Stop hook kept this same turn open. No prompt or receipt.
                self.phase(&agent, Working, now);
            }
            Input::Working(agent) => {
                let a = self.agent(&agent)?;
                policy::live(a)?;
                if a.phase == Idle {
                    let r = self.data.records.get_mut(&agent).unwrap();
                    r.turn = r
                        .turn
                        .checked_add(1)
                        .ok_or_else(|| error(Code::BudgetExceeded, "Turn counter exhausted"))?;
                }
                self.interrupted.remove(&agent);
                self.clear_prompts(&agent);
                self.phase(&agent, Working, now);
                self.flush(&agent, effects);
            }
            Input::Finished {
                agent,
                status,
                text,
                continued,
            } => {
                let a = self.agent(&agent)?;
                policy::live(a)?;
                if !matches!(a.phase, Working | NeedsApproval | NeedsInput) {
                    return Err(error(Code::InvalidRequest, "No working turn"));
                }
                let parent = a.parent.clone();
                self.clear_prompts(&agent);
                if continued {
                    self.phase(&agent, Working, now);
                    self.flush(&agent, effects);
                    return Ok(());
                }
                let r = self.data.records.get_mut(&agent).unwrap();
                r.ending = terax_control_protocol::hook::last_sentence(&text);
                let preview = text[..text.floor_char_boundary(2048)].to_owned();
                let result = TurnResult {
                    turn: r.turn,
                    status,
                    truncated: preview.len() != text.len(),
                    preview,
                    at: now,
                };
                if text.len() <= self.limits.message_bytes {
                    r.text = Some(text)
                } else {
                    r.text = None
                }
                r.agent.last_result = Some(result.clone());
                self.event(|seq| OrchEvent::TurnFinished {
                    agent: agent.clone(),
                    result: result.clone(),
                    seq,
                });
                self.phase(&agent, Idle, now);
                self.flush(&agent, effects);
                if let Some(target) = parent
                    .filter(|id| self.typed(id) || self.agent(id).is_ok_and(|a| !ended(a.phase)))
                {
                    self.queue_result(&target, agent, result, effects);
                }
            }
        }
        Ok(())
    }

    pub(super) fn settle(
        &mut self,
        agent: &str,
        message: &str,
        failure: Option<OrchError>,
    ) -> Result<Pending> {
        if !self.data.messages.get(message).is_some_and(|m| {
            m.target == agent && (failure.is_some() || m.delivery == Delivery::Sent)
        }) {
            return Err(error(Code::NotFound, "No matching pending message"));
        }
        if self.pending_continuation(agent) == Some(message) {
            self.continuations.remove(agent);
        }
        let pending = self.data.messages.remove(message).unwrap();
        if failure.is_none() {
            for result in &pending.results {
                result.mark_received(&mut self.data.records);
            }
        }
        if pending.delivery == Delivery::Queued {
            let a = &mut self.data.records.get_mut(agent).unwrap().agent;
            a.queued_messages = a.queued_messages.saturating_sub(1);
        }
        self.event(|seq| match failure {
            None => OrchEvent::MessageDelivered {
                agent: agent.into(),
                message: message.into(),
                seq,
            },
            Some(error) => OrchEvent::MessageFailed {
                agent: agent.into(),
                message: message.into(),
                error,
                seq,
            },
        });
        Ok(pending)
    }

    fn end(
        &mut self,
        id: &str,
        phase: AgentPhase,
        reason: Option<OrchError>,
        now: u64,
        effects: &mut Vec<Effect>,
    ) -> Result<()> {
        if ended(self.agent(id)?.phase) {
            return Ok(());
        }
        // Nothing is lost when a worker had answered and the answer arrived.
        let phase = if phase == Lost && reason.is_none() && self.data.records[id].done() {
            Stopped
        } else {
            phase
        };
        self.clear_prompts(id);
        let r = &self.data.records[id];
        if r.agent.parent.is_some()
            && r.agent.phase != Stopping
            && r.agent
                .last_result
                .as_ref()
                .is_none_or(|result| result.turn != r.turn)
        {
            let text = reason
                .as_ref()
                .map(|e| {
                    if r.agent.phase == Starting && e.code != Code::TrustRequired {
                        format!(
                            "Worker launch failed ({}). Check Agents for details.",
                            serde_json::json!(e.code)
                        )
                    } else {
                        e.message.clone()
                    }
                })
                .unwrap_or_else(|| {
                    if phase == Lost {
                        "Worker session was lost before the turn finished.".into()
                    } else {
                        "Worker exited before the turn finished.".into()
                    }
                });
            let target = r.agent.parent.clone().unwrap();
            let result = TurnResult {
                turn: r.turn,
                status: TurnStatus::Failed,
                preview: text[..text.floor_char_boundary(2048)].into(),
                truncated: text.len() > 2048,
                at: now,
            };
            let r = self.data.records.get_mut(id).unwrap();
            r.text = (text.len() <= self.limits.message_bytes).then_some(text);
            r.agent.last_result = Some(result.clone());
            self.event(|seq| OrchEvent::TurnFinished {
                agent: id.into(),
                result: result.clone(),
                seq,
            });
            if self.typed(&target) || self.agent(&target).is_ok_and(|a| !ended(a.phase)) {
                self.queue_result(&target, id.into(), result, effects);
            }
        }
        self.rewake.remove(id);
        self.interrupted.remove(id);
        self.phase(id, phase, now);
        let a = &mut self.data.records.get_mut(id).unwrap().agent;
        a.error = reason;
        a.queued_messages = 0;
        a.observed = Observed::Live;
        self.data.records.get_mut(id).unwrap().worker_hash = None;
        self.detach(id);
        // A typed session may return. Keep undelivered results in the
        // existing acknowledgement queue, never reconstruct them from badges.
        self.continuations.remove(id);
        if self.typed(id) {
            for m in self
                .data
                .messages
                .values_mut()
                .filter(|m| m.target == id && !m.results.is_empty())
            {
                if m.delivery == Delivery::Sent && !m.results.is_empty() {
                    m.delivery = Delivery::Queued;
                    m.dispatched_text = None;
                    m.manual_only = true;
                }
            }
        }
        let pending: Vec<_> = self
            .data
            .messages
            .iter()
            .filter(|(_, m)| {
                m.target == id
                    && !(self.typed(id) && m.delivery == Delivery::Queued && !m.results.is_empty())
            })
            .map(|(k, _)| k.clone())
            .collect();
        for message in pending {
            self.settle(
                id,
                &message,
                Some(error(Code::AlreadyEnded, "Ended before acknowledgement")),
            )?;
        }
        // A detached typed lead retains worker results. Keep that wait visible
        // immediately, not only after loading the journal on the next launch.
        self.data.records.get_mut(id).unwrap().agent.queued_messages = self
            .data
            .messages
            .values()
            .filter(|m| m.target == id && m.delivery == Delivery::Queued)
            .count() as u32;
        self.event(|seq| OrchEvent::Ended {
            agent: id.into(),
            phase,
            seq,
        });
        Ok(())
    }
}
