use super::*;

#[derive(Clone, PartialEq, Serialize, Deserialize)]
pub(super) struct WorkerResult {
    agent: AgentId,
    name: String,
    result: TurnResult,
}

impl WorkerResult {
    pub(super) fn mark_received(&self, records: &mut BTreeMap<AgentId, Record>) {
        if let Some(r) = records.get_mut(&self.agent) {
            r.received_turn = r.received_turn.max(Some(self.result.turn));
        }
    }
    fn received(&self, response: &OrchResponse) -> bool {
        let matches_turn = |id: &str, turn: u32| id == self.agent && turn == self.result.turn;
        match response {
            OrchResponse::ReadResult {
                agent,
                result: Some(result),
                ..
            } => matches_turn(agent, result.turn),
            OrchResponse::Waited { events, .. } => events.iter().any(|e| match e {
                OrchEvent::TurnFinished { agent, result, .. } => matches_turn(agent, result.turn),
                _ => false,
            }),
            _ => false,
        }
    }

    fn compact(&self) -> String {
        format!(
            "[{} #{}] through Terax (not the person)",
            self.agent, self.result.turn
        )
    }
}

impl Pending {
    fn held(&self, reading: &BTreeMap<AgentId, usize>) -> bool {
        !reading.is_empty() && self.results.iter().any(|r| reading.contains_key(&r.agent))
    }

    fn render(&self, limit: usize) -> String {
        if self.results.is_empty() {
            return self.text.clone();
        }
        let mut headers: Vec<_> = self
            .results
            .iter()
            .map(|r| {
                format!(
                    "[Agent {} {}, turn {}, {:?}] through Terax (not the person). Use agent_read for the full latest result.",
                    r.agent, r.name, r.result.turn, r.result.status
                )
            })
            .collect();
        if headers.iter().map(String::len).sum::<usize>() + headers.len() - 1 > limit {
            headers = self.results.iter().map(WorkerResult::compact).collect();
        }
        let fixed = headers.iter().map(String::len).sum::<usize>() + headers.len() - 1;
        let mut remaining = limit.saturating_sub(fixed);
        for (i, (header, entry)) in headers.iter_mut().zip(&self.results).enumerate() {
            let preview = &entry.result.preview;
            let share = remaining / (self.results.len() - i);
            let len = preview.floor_char_boundary(share.saturating_sub(1));
            if len > 0 {
                header.push(' ');
                header.push_str(&preview[..len]);
                remaining -= 1 + len;
            }
        }
        headers.join("\n")
    }
}

impl State {
    pub(super) fn track_deadlines(&mut self, now: u64) {
        self.sent_until.retain(|mid, _| {
            self.data
                .messages
                .get(mid)
                .is_some_and(|m| m.delivery == Delivery::Sent)
        });
        self.notified
            .retain(|id| self.prompts.values().any(|p| &p.id == id));
        for (mid, m) in &self.data.messages {
            if m.delivery == Delivery::Sent && !self.sent_until.contains_key(mid) {
                self.sent_until
                    .insert(mid.clone(), now.saturating_add(30_000));
            }
        }
    }

    fn notice_deadlines(&self) -> impl Iterator<Item = (u64, &OrchPrompt, &OrchAgent)> {
        self.prompts.values().filter_map(|p| {
            let worker = self.agent(&p.agent).ok()?;
            worker.parent.as_ref()?;
            (!self.notified.contains(&p.id)).then_some((p.at.saturating_add(30_000), p, worker))
        })
    }

    pub fn next_deadline(&self) -> Option<u64> {
        self.sent_until
            .values()
            .copied()
            .chain(self.notice_deadlines().map(|(at, ..)| at))
            .min()
    }

    pub(super) fn check_deadlines(&mut self, now: u64, effects: &mut Vec<Effect>) -> Result<()> {
        let expired: Vec<_> = self
            .sent_until
            .iter()
            .filter(|(_, at)| **at <= now)
            .map(|(mid, _)| mid.clone())
            .collect();
        for mid in expired {
            if let Some(id) = self.unconfirmed(&mid) {
                self.flush(&id, effects);
            }
        }
        self.discard_resolved_notices();
        let notices: Vec<_> = self.notice_deadlines()
            .filter(|(at, ..)| *at <= now)
            .map(|(_, p, a)| {
                let kind = match &p.prompt {
                    PromptKind::Question { .. } => "an answer",
                    PromptKind::Command { .. } => "command approval",
                    PromptKind::FileChange { .. } => "file change approval",
                    PromptKind::Trust { .. } => "workspace trust",
                    PromptKind::Tool { .. } => "tool approval",
                    PromptKind::Permissions { .. } => "permission",
                };
                let text = format!(
                    "[Agent {} {}] through Terax (not the person) is waiting for {kind}. Only the person can answer.",
                    a.id, a.name
                );
                (p.id.clone(), a.parent.clone().unwrap(), text)
            }).collect();
        for (key, target, text) in notices {
            self.notified.insert(key.clone());
            if self.agent(&target).is_ok_and(|a| !ended(a.phase)) {
                if let Ok(OrchResponse::Sent { message, .. }) =
                    self.queue(&target, text, false, effects)
                {
                    self.data.messages.get_mut(&message).unwrap().notice = Some(key);
                }
            }
        }
        Ok(())
    }

    pub(super) fn unconfirmed(&mut self, mid: &str) -> Option<String> {
        let m = self.data.messages.get_mut(mid)?;
        if m.delivery != Delivery::Sent {
            return None;
        }
        let id = m.target.clone();
        m.manual_only = true;
        m.delivery = Delivery::Queued;
        m.dispatched_text = None;
        if self.pending_continuation(&id) == Some(mid) {
            self.continuations.remove(&id);
        }
        Some(id)
    }

    pub(super) fn discard_resolved_notices(&mut self) {
        self.data.messages.retain(|_, m| {
            if m.delivery == Delivery::Queued
                && m.notice
                    .as_ref()
                    .is_some_and(|id| !self.notified.contains(id))
            {
                if let Some(r) = self.data.records.get_mut(&m.target) {
                    r.agent.queued_messages = r.agent.queued_messages.saturating_sub(1);
                }
                return false;
            }
            true
        });
    }

    pub(super) fn requires_result_read(&self, agent: &OrchAgent) -> bool {
        agent.kind == AgentKind::Claude
            && agent.surface == Surface::Headless
            && self.typed(&agent.id)
    }

    pub(super) fn queued_results<'a>(
        &'a self,
        lead: &'a str,
    ) -> impl Iterator<Item = (&'a str, &'a TurnResult, bool)> {
        self.data
            .messages
            .values()
            .filter(move |m| m.target == lead && m.delivery == Delivery::Queued)
            .flat_map(|m| {
                m.results
                    .iter()
                    .map(move |r| (r.agent.as_str(), &r.result, m.manual_only))
            })
    }

    // Bound the inbox of a detached session, including several turns
    // from one worker. Never evict a live delivery awaiting acknowledgement.
    pub(super) fn prune_inboxes(&mut self, now: u64) {
        let mut counts = BTreeMap::new();
        let mut total = 0;
        for m in self.data.messages.values_mut().rev() {
            let Some(r) = self.data.records.get(&m.target) else {
                continue;
            };
            if m.delivery == Delivery::Queued {
                m.results
                    .retain(|entry| self.data.records.contains_key(&entry.agent));
            }
            if m.delivery != Delivery::Queued
                || (!m.manual_only
                    && (!r.typed || (!ended(r.agent.phase) && r.agent.observed == Observed::Live)))
            {
                continue;
            }
            let count = counts.entry(&m.target).or_insert(0);
            m.results.reverse();
            m.results.retain(|entry| {
                if *count >= 32
                    || total >= 256
                    || now.saturating_sub(entry.result.at) >= 7 * 86_400_000
                {
                    return false;
                }
                *count += 1;
                total += 1;
                true
            });
            m.results.reverse();
        }
        self.data.messages.retain(|_, m| {
            let Some(r) = self.data.records.get_mut(&m.target) else {
                return false;
            };
            if m.wake && m.results.is_empty() && m.delivery == Delivery::Queued {
                r.agent.queued_messages = r.agent.queued_messages.saturating_sub(1);
                return false;
            }
            true
        });
    }

    pub(super) fn queue(
        &mut self,
        target: &str,
        text: String,
        interrupt: bool,
        effects: &mut Vec<Effect>,
    ) -> Result<OrchResponse> {
        self.check_text(&text)?;
        if self.data.messages.values().filter(|m| !m.wake).count() >= 128 {
            let expired = self
                .data
                .messages
                .iter()
                .find(|(_, m)| !m.wake && m.manual_only)
                .map(|(mid, m)| (mid.clone(), m.target.clone()));
            let Some((mid, target)) = expired else {
                return Err(error(Code::CapReached, "Pending message limit"));
            };
            self.settle(
                &target,
                &mid,
                Some(error(
                    Code::Timeout,
                    "Delivery unconfirmed. Message was not resent.",
                )),
            )?;
        }
        let message = self.id("msg");
        self.data.messages.insert(
            message.clone(),
            Pending {
                target: target.into(),
                text,
                interrupt,
                delivery: Delivery::Queued,
                wake: false,
                results: vec![],
                manual_only: false,
                dispatched_text: None,
                via_waiter: false,
                notice: None,
            },
        );
        self.flush(target, effects);
        Ok(OrchResponse::Sent {
            delivery: self.data.messages[&message].delivery,
            message,
        })
    }

    pub(super) fn queue_result(
        &mut self,
        target: &str,
        worker: AgentId,
        result: TurnResult,
        effects: &mut Vec<Effect>,
    ) {
        let entry = WorkerResult {
            name: self.data.records[&worker].agent.name.clone(),
            agent: worker,
            result,
        };
        self.append_result(target, entry, false);
        if self.batch_wakes && self.data.records[target].agent.phase == AgentPhase::Idle {
            self.pending_wakes.insert(target.into());
        } else {
            self.flush(target, effects);
        }
    }

    pub(super) fn append_result(&mut self, target: &str, entry: WorkerResult, manual_only: bool) {
        // Keep result batches separate from the bounded queue for explicit sends.
        let limit = self.limits.message_bytes;
        let batch = self.data.messages.values_mut().rev().find(|m| {
            m.target == target
                && m.manual_only == manual_only
                && !m.results.is_empty()
                && m.delivery == Delivery::Queued
                && m.held(&self.reading) == self.reading.contains_key(&entry.agent)
        });
        if let Some(batch) = batch.filter(|m| {
            m.results
                .iter()
                .map(|r| r.compact().len() + 1)
                .sum::<usize>()
                + entry.compact().len()
                <= limit
        }) {
            batch.results.push(entry);
        } else {
            self.data
                .records
                .get_mut(target)
                .unwrap()
                .agent
                .queued_messages += 1;
            let message = self.id("msg");
            self.data.messages.insert(
                message,
                Pending {
                    target: target.into(),
                    text: String::new(),
                    interrupt: false,
                    delivery: Delivery::Queued,
                    wake: true,
                    results: vec![entry],
                    manual_only,
                    dispatched_text: None,
                    via_waiter: false,
                    notice: None,
                },
            );
        }
    }

    pub fn stop_message(&self, id: &str) -> Option<(String, String)> {
        let a = self.agent(id).ok()?;
        if a.kind != AgentKind::Claude
            || self.requires_result_read(a)
            || (!self.typed(id) && self.worker_hash(id).is_none())
            || self.pending_continuation(id).is_some()
            || a.phase != AgentPhase::Working
            || a.observed != Observed::Live
        {
            return None;
        }
        self.queued_message(id)
    }

    fn queued_message(&self, id: &str) -> Option<(String, String)> {
        self.data
            .messages
            .iter()
            .find(|(_, m)| {
                m.target == id
                    && m.delivery == Delivery::Queued
                    && !m.manual_only
                    && !m.held(&self.reading)
            })
            .map(|(key, m)| (key.clone(), m.render(self.limits.message_bytes)))
    }

    pub fn wake_message(&self, id: &str) -> Option<(String, String)> {
        let a = self.agent(id).ok()?;
        if !self.rewake.contains(id)
            || self.interrupted(id)
            || !self.typed(id)
            || a.kind != AgentKind::Claude
            || !matches!(a.surface, Surface::Pane { .. })
            || a.phase != AgentPhase::Idle
            || a.observed != Observed::Live
            || self.pending_wakes.contains(id)
            || self
                .data
                .messages
                .values()
                .any(|m| m.target == id && m.delivery == Delivery::Sent)
        {
            return None;
        }
        self.queued_message(id)
    }

    pub fn paste_matches(&self, id: &str, message: &str, text: &str) -> bool {
        self.submission_matches(id, message, text, false)
    }

    pub fn submission_matches(&self, id: &str, message: &str, text: &str, feedback: bool) -> bool {
        let matches = |original: &str| {
            if feedback {
                original.trim_end() == text.trim_end()
            } else {
                original == text
            }
        };
        self.data.messages.get(message).is_some_and(|m| {
            m.target == id
                && m.via_waiter == feedback
                && m.delivery == Delivery::Sent
                && match &m.dispatched_text {
                    Some(original) => matches(original),
                    None => matches(&m.render(self.limits.message_bytes)),
                }
        })
    }

    pub(super) fn flush(&mut self, id: &str, effects: &mut Vec<Effect>) {
        let attached = self.data.records[id].agent.kind == AgentKind::Claude
            && (self.typed(id) || self.worker_hash(id).is_some());
        let mut sending = attached
            && self
                .data
                .messages
                .values()
                .any(|m| m.target == id && m.delivery == Delivery::Sent);
        let manual = self.requires_result_read(&self.data.records[id].agent);
        let agent = &mut self.data.records.get_mut(id).unwrap().agent;
        let ready = !manual
            && !self.rewake.contains(id)
            && !self.interrupted.contains(id)
            && agent.observed == Observed::Live
            && matches!(agent.phase, AgentPhase::Idle | AgentPhase::Working)
            && agent.native.is_some();
        agent.queued_messages = 0;
        for (mid, m) in &mut self.data.messages {
            if m.target != id || m.delivery != Delivery::Queued {
                continue;
            }
            if ready
                && !m.manual_only
                && !sending
                && !m.held(&self.reading)
                && ((!m.wake && !attached) || agent.phase == AgentPhase::Idle)
            {
                let text = m.render(self.limits.message_bytes);
                if text.len() <= self.limits.message_bytes {
                    sending = attached;
                    m.delivery = Delivery::Sent;
                    effects.push(Effect::Send {
                        agent: id.into(),
                        message: mid.clone(),
                        text,
                        interrupt: m.interrupt,
                    });
                    continue;
                }
            }
            agent.queued_messages += 1;
        }
    }

    pub(super) fn consume(
        &mut self,
        caller: &Caller,
        response: &OrchResponse,
        effects: &mut Vec<Effect>,
    ) {
        if !matches!(
            response,
            OrchResponse::ReadResult {
                result: Some(_),
                ..
            } | OrchResponse::Waited { .. }
        ) {
            return;
        }
        let Ok(Some(lead)) = self.caller(caller) else {
            return;
        };
        let id = lead.id.clone();
        let mut removed = 0;
        self.data.messages.retain(|mid, m| {
            if m.target != id || m.results.is_empty() {
                return true;
            }
            let dispatch = effects
                .iter()
                .position(|e| matches!(e,Effect::Send{message,..} if message==mid));
            if m.delivery == Delivery::Sent
                && dispatch.is_none()
                && m.dispatched_text.is_none()
                && m.results.iter().any(|r| r.received(response))
            {
                // Preserve the connector's exact in-flight bytes for hook matching.
                // Only unread entries survive a retry or a restart.
                m.dispatched_text = Some(m.render(self.limits.message_bytes));
            }
            let count = m.results.len();
            m.results.retain(|r| {
                if !r.received(response) {
                    return true;
                }
                r.mark_received(&mut self.data.records);
                false
            });
            if m.results.len() == count {
                return true;
            }
            if !m.results.is_empty() {
                if let Some(Effect::Send { text, .. }) = dispatch.map(|i| &mut effects[i]) {
                    *text = m.render(self.limits.message_bytes);
                }
                return true;
            }
            if let Some(i) = dispatch {
                effects.remove(i);
            } else if m.delivery == Delivery::Sent {
                m.manual_only = true;
                return true;
            } else {
                removed += 1;
            }
            false
        });
        let agent = &mut self.data.records.get_mut(&id).unwrap().agent;
        agent.queued_messages = agent.queued_messages.saturating_sub(removed);
    }
}
