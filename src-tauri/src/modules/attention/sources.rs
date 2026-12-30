use super::*;
use std::collections::BTreeMap;
use terax_control_protocol::hook::{last_sentence, AgentEvent, HookKind};
use terax_orchestrator::{
    AgentPhase, NativeRef, Observed, OrchAgent, OrchErrorCode, OrchEvent, OrchPrompt, PromptKind,
    State, Surface, TurnStatus,
};
use terax_state::{
    agents::reducer::{Agent, AgentState, WaitingReason},
    workspace::{TabKind, Workspace},
};
use AttentionKind::*;

pub(crate) fn subject(state: &State, a: &OrchAgent) -> String {
    if state.typed(&a.id)
        && !(a.kind == terax_orchestrator::AgentKind::Claude && a.surface == Surface::Headless)
    {
        match &a.native {
            Some(NativeRef::Claude { session_id, .. }) => return format!("claude:{session_id}"),
            Some(NativeRef::Codex { thread_id }) => return format!("codex:{thread_id}"),
            Some(NativeRef::Antigravity { session_id }) => {
                return format!("agy:{session_id}")
            }
            _ => {}
        }
    }
    a.id.clone()
}

fn prompt_text(p: &PromptKind) -> String {
    match p {
        PromptKind::Question { text, .. } => text,
        PromptKind::Command { command, .. } => command,
        PromptKind::Permissions { summary } => summary,
        PromptKind::Trust { path } => path,
        PromptKind::Tool { tool, .. } => tool,
        PromptKind::FileChange { paths, .. } => return paths.join(", "),
    }
    .clone()
}

fn terminal_preview(a: &Agent, event: Option<&AgentEvent>) -> Option<String> {
    a.pending_permissions
        .first()
        .map(|p| p.input_preview.clone())
        .or_else(|| {
            event
                .filter(|e| {
                    matches!(
                        e.facts.kind,
                        HookKind::PermissionRequest | HookKind::Notification
                    )
                })
                .and_then(|e| e.facts.message.clone())
        })
}

impl Ledger {
    pub fn workspace(&mut self, model: &Workspace) {
        let mut places = BTreeMap::new();
        for space in model.spaces() {
            for tab in &space.tabs {
                if let TabKind::Terminal(t) = &tab.kind {
                    if !t.private {
                        let root = space.meta.root.clone().unwrap_or_default();
                        places.insert(tab.id, (t.cwd.clone(), root));
                    }
                }
            }
        }
        let tabs = places
            .iter()
            .map(|(id, (cwd, root))| (*id, self.project(cwd.as_deref(), root)))
            .collect();
        self.places = places;
        if self.tabs == tabs {
            return;
        }
        self.tabs = tabs;
        // The workspace can drop the tab before the PTY close callback arrives.
        self.views.retain(|_, v| self.tabs.contains_key(&v.tab));
        self.live.retain(|_, a| {
            if let Some((tab, _)) = a.pane {
                a.checked &= self.tabs.contains_key(&tab);
                return true;
            }
            !matches!(a.target, AttentionTarget::Pane { tab_id, .. } if !self.tabs.contains_key(&tab_id))
        });
        self.refresh = true;
    }
    pub fn focus(&mut self, focused: bool, leaf: Option<u32>, now: u64) {
        self.focused = if focused { leaf } else { None };
        self.window_focused = focused;
        self.look(now);
    }
    /// A covered window or a sleeping Mac can keep its focus, but nobody looks at it.
    #[cfg(any(target_os = "macos", test))]
    pub fn hide(&mut self, hidden: bool, now: u64) {
        self.hidden = hidden;
        self.look(now);
    }
    fn look(&mut self, now: u64) {
        let old = self.away;
        if self.window_focused && !self.hidden {
            self.away = None;
        } else {
            self.away.get_or_insert(now);
        }
        self.refresh |= old != self.away;
    }
    fn watch(&mut self, key: &str, a: Live) {
        if self.live.get(key) != Some(&a) {
            self.live.insert(key.to_owned(), a);
            self.refresh = true;
        }
    }
    fn visible(&self, target: &AttentionTarget) -> bool {
        !self.hidden
            && matches!(target,AttentionTarget::Pane{leaf_id,..} if self.focused==Some(*leaf_id))
    }
    fn take_wait(&mut self, key: &str) -> Option<((AttentionKind, u64), Option<String>)> {
        let row = self.book.rows.get_mut(key)?;
        let waiting = row.waiting.take()?;
        let prompt = row.prompt.take();
        self.touch(key);
        Some((waiting, prompt))
    }

    fn take_pane(&mut self, id: u32) -> Option<(String, Live)> {
        let key = self.live.iter().find_map(|(key, a)| {
            a.pane
                .is_some_and(|(_, pty)| pty == id)
                .then(|| key.clone())
        })?;
        self.refresh = true;
        self.live.remove_entry(&key)
    }

    fn forget_terminal(&mut self, id: u32, quitting: bool) {
        let Some((key, _)) = self.take_pane(id) else {
            return;
        };
        // Shutdown is not evidence that the person dealt with a prompt.
        if !quitting {
            self.take_wait(&key);
        }
    }

    pub fn close_pane(&mut self, id: u32, quitting: bool) {
        let before = self.views.len();
        self.views.retain(|_, v| v.pty != id);
        self.refresh |= self.views.len() != before;
        self.forget_terminal(id, quitting);
    }

    pub fn pane(&mut self, a: &Agent, tab_id: u32, event: Option<&AgentEvent>) {
        let id = a.pty_id;
        let Some(root) = self.tabs.get(&tab_id) else {
            return;
        };
        let Some(leaf_id) = a.pane_id else { return };
        let waiting = match a.state {
            AgentState::NeedsApproval => Some((Approval, a.state_since)),
            AgentState::NeedsInput if a.waiting_reason != Some(WaitingReason::Attention) => {
                Some((Question, a.state_since))
            }
            _ => None,
        };
        let key = || {
            a.session_id.as_ref().map_or_else(
                || format!("pty:{id}:{}", a.started_at),
                |sid| format!("{}:{sid}", a.agent.to_lowercase()),
            )
        };
        let target = AttentionTarget::Pane {
            tab_id,
            leaf_id,
            pty_id: id,
        };
        let live = |project| Live {
            project,
            cwd: a.cwd.clone(),
            name: a.agent.clone(),
            pane: Some((tab_id, id)),
            target,
            working: (a.state == AgentState::Working).then_some(a.state_since),
            checked: true,
            received: false,
            turn: (a.started_at, a.turn),
            lead: None,
        };
        if let Some((worker, view)) = self
            .views
            .iter_mut()
            .find(|(_, v)| v.pty == id && v.tab == tab_id)
        {
            let Some(wait) = waiting else {
                let visible = matches!(view.report, TerminalReport::Visible);
                view.report = TerminalReport::Clear;
                if visible {
                    self.forget_terminal(id, false);
                }
                return;
            };
            if let Some(row) = self.book.rows.get(worker).filter(|r| r.waiting.is_some()) {
                let key = key();
                let prompt = terminal_preview(a, event).or_else(|| match &mut view.report {
                    TerminalReport::Waiting {
                        key: old,
                        waiting: previous,
                        prompt,
                        ..
                    } if *old == key && *previous == wait => prompt.take(),
                    _ => None,
                });
                view.report = TerminalReport::Waiting {
                    key,
                    live: Box::new(live(row.project.clone())),
                    waiting: wait,
                    prompt,
                };
                return;
            }
            // Until the connector has a request of its own the terminal speaks.
            view.report = TerminalReport::Visible;
        }
        let key = key();
        self.live
            .retain(|k, v| k == &key || v.pane != Some((tab_id, id)));
        if self.live.get(&key).is_some_and(|v| {
            v.pane == Some((tab_id, id)) && matches!(v.target, AttentionTarget::Prompt { .. })
        }) {
            return;
        }
        let root = self
            .places
            .get(&tab_id)
            .map_or_else(|| root.clone(), |(_, space)| space.clone());
        let project = self.project(a.cwd.as_deref(), &root);
        let live = live(project.clone());
        let focused = self.visible(&live.target);
        self.watch(&key, live);
        if a.waiting_reason == Some(WaitingReason::Attention) {
            return;
        }
        let wrote = event.is_some_and(|e| {
            e.facts.kind == HookKind::Prompt
                && !e
                    .facts
                    .message
                    .as_deref()
                    .is_some_and(|s| s.starts_with("[Terax msg"))
        });
        let at = a.state_since;
        self.edit(&key, &project, at, |row| {
            let mut changed = row.waiting != waiting;
            row.waiting = waiting;
            row.prompt = waiting.and_then(|_| {
                terminal_preview(a, event)
                    .or_else(|| if changed { None } else { row.prompt.take() })
            });
            if wrote {
                changed |= row.written();
            }
            if wrote
                || event.is_some_and(|e| {
                    e.facts.kind == HookKind::SessionStart
                        && e.facts.reason.as_deref() != Some("compact")
                })
            {
                changed |= row.failures.remove(&Failed).is_some();
                changed |= row.failures.remove(&Lost).is_some();
            }
            if a.state == AgentState::Done {
                if row.run != a.started_at {
                    row.source_turn = 0;
                    row.run = a.started_at;
                }
                let turn = if a.turn == 0 { at } else { a.turn };
                let quote = event
                    .filter(|e| e.facts.kind == HookKind::Stop)
                    .and_then(|e| e.facts.message.as_deref())
                    .and_then(last_sentence);
                changed |= row.answer(turn, at, quote, focused);
            } else if a.state == AgentState::Error {
                changed |= row.fail(Failed, at);
            }
            changed
        });
    }

    // Linked panes own turn boundaries. The orchestration connector may also hold a real prompt.
    fn linked_prompt(
        &mut self,
        state: &State,
        a: &OrchAgent,
        old: &BTreeMap<String, OrchPrompt>,
        prompts: &BTreeMap<String, OrchPrompt>,
        now: u64,
    ) {
        if a.observed != Observed::Live {
            return;
        }
        let Surface::Pane {
            ref window,
            tab_id,
            leaf_id,
            pty_id,
        } = a.surface
        else {
            return;
        };
        if window != "main" || !self.tabs.contains_key(&tab_id) {
            return;
        }
        let key = subject(state, a);
        let Some(live) = self
            .live
            .get_mut(&key)
            .filter(|live| live.pane == Some((tab_id, pty_id)))
        else {
            return;
        };
        let prompt = prompts
            .values()
            .filter(|p| p.agent == a.id)
            .min_by_key(|p| (matches!(p.prompt, PromptKind::Question { .. }), p.at));
        if let Some(p) = prompt {
            if old.get(&p.id) == Some(p)
                && matches!(&live.target,AttentionTarget::Prompt{prompt,..} if prompt==&p.id)
            {
                return;
            }
            live.target = AttentionTarget::Prompt {
                agent: a.id.clone(),
                prompt: p.id.clone(),
            };
            live.checked = true;
            self.edit(&key, &a.project_root, now, |r| {
                r.waiting = Some((
                    if matches!(p.prompt, PromptKind::Question { .. }) {
                        Question
                    } else {
                        Approval
                    },
                    p.at,
                ));
                r.prompt = Some(prompt_text(&p.prompt));
                true
            });
        } else if matches!(live.target, AttentionTarget::Prompt { .. })
            && !matches!(a.phase, AgentPhase::NeedsApproval | AgentPhase::NeedsInput)
        {
            live.target = AttentionTarget::Pane {
                tab_id,
                leaf_id,
                pty_id,
            };
            self.edit(&key, &a.project_root, now, |r| {
                r.prompt = None;
                r.waiting.take().is_some()
            });
        }
    }

    fn release_view(&mut self, worker: &str) {
        let Some(view) = self.views.remove(worker) else {
            return;
        };
        self.refresh = true;
        if matches!(
            view.report,
            TerminalReport::Unknown | TerminalReport::Visible
        ) {
            return;
        }
        // Replace the unchecked worker wait in this same publication. The
        // terminal can only supply a pane target, never a connector prompt.
        self.take_wait(worker);
        if let TerminalReport::Waiting {
            key,
            live,
            waiting,
            prompt,
        } = view.report
        {
            self.edit(&key, &live.project, waiting.1, |row| {
                row.waiting = Some(waiting);
                row.prompt = prompt;
                true
            });
            self.watch(&key, *live);
        }
    }

    fn view(&mut self, a: &OrchAgent, old: Option<&OrchAgent>, waiting: bool) {
        if a.observed != Observed::Live
            || matches!(
                a.phase,
                AgentPhase::Failed | AgentPhase::Stopped | AgentPhase::Lost
            )
        {
            self.release_view(&a.id);
            return;
        }
        // PTY close can precede Surface::Headless. An unrelated publication
        // must not reattach the closed terminal.
        let taking_over = waiting
            && self
                .views
                .get(&a.id)
                .is_some_and(|v| matches!(v.report, TerminalReport::Visible));
        if !taking_over
            && old.is_some_and(|old| old.surface == a.surface && old.observed == Observed::Live)
        {
            return;
        }
        let (tab, pty) = match &a.surface {
            Surface::Pane {
                window,
                tab_id,
                pty_id,
                ..
            } if window == "main" && self.tabs.contains_key(tab_id) => (*tab_id, *pty_id),
            _ => {
                self.refresh |= self.views.remove(&a.id).is_some();
                return;
            }
        };
        // The terminal can have reported before the worker was attached.
        let report = match self.take_pane(pty) {
            Some((key, live))
                if !waiting
                    && self
                        .book
                        .rows
                        .get(&key)
                        .is_some_and(|r| r.waiting.is_some()) =>
            {
                self.live.insert(key, live);
                TerminalReport::Visible
            }
            Some((key, live)) => match self.take_wait(&key) {
                _ if !live.checked || !matches!(live.target, AttentionTarget::Pane { .. }) => {
                    TerminalReport::Unknown
                }
                Some((waiting, prompt)) => TerminalReport::Waiting {
                    key,
                    live: Box::new(live),
                    waiting,
                    prompt,
                },
                None => TerminalReport::Clear,
            },
            None => TerminalReport::Unknown,
        };
        self.views
            .insert(a.id.clone(), WorkerView { tab, pty, report });
        self.refresh = true;
    }

    pub fn managed(
        &mut self,
        state: &State,
        old: &BTreeMap<String, OrchAgent>,
        agents: &BTreeMap<String, OrchAgent>,
        old_prompts: &BTreeMap<String, OrchPrompt>,
        prompts: &BTreeMap<String, OrchPrompt>,
        now: u64,
    ) {
        for id in old.keys().filter(|id| !agents.contains_key(*id)) {
            self.refresh |= self.live.remove(id).is_some();
            self.release_view(id);
        }
        for a in agents.values() {
            if state.typed(&a.id)
                && !(a.kind == terax_orchestrator::AgentKind::Claude
                    && a.surface == Surface::Headless)
            {
                self.release_view(&a.id);
                self.linked_prompt(state, a, old_prompts, prompts, now);
                continue;
            }
            let key = &a.id;
            let lead = a
                .parent
                .as_ref()
                .filter(|_| !a.lead_ended)
                .and_then(|id| state.agent(id).ok())
                .filter(|p| {
                    !matches!(
                        p.phase,
                        AgentPhase::Failed | AgentPhase::Stopped | AgentPhase::Lost
                    )
                })
                .map(|p| subject(state, p));
            let received = a
                .last_result
                .as_ref()
                .is_some_and(|r| state.received_turn(key) == Some(r.turn));
            let old_agent = old.get(key);
            let prompt_changed = old_prompts
                .values()
                .filter(|p| p.agent == *key)
                .ne(prompts.values().filter(|p| p.agent == *key));
            if old_agent == Some(a)
                && !prompt_changed
                && self
                    .live
                    .get(key)
                    .is_some_and(|live| live.received == received && live.lead == lead)
            {
                continue;
            }
            let prompt = prompts
                .values()
                .filter(|p| p.agent == *key)
                .min_by_key(|p| (matches!(p.prompt, PromptKind::Question { .. }), p.at));
            let evidence = prompt_changed
                || old_agent.is_none_or(|old| {
                    old.phase != a.phase
                        || old.observed != a.observed
                        || old.last_result != a.last_result
                        || old.usage != a.usage
                        || old.phase_since != a.phase_since
                });
            let checked = a.observed == Observed::Live
                && a.phase != AgentPhase::Starting
                && (evidence || self.live.get(key).is_some_and(|live| live.checked));
            let waiting = match a.phase {
                AgentPhase::NeedsApproval => Some((Approval, a.phase_since)),
                AgentPhase::NeedsInput => Some((Question, a.phase_since)),
                _ => None,
            };
            let waiting = prompt
                .map(|p| {
                    (
                        if matches!(p.prompt, PromptKind::Question { .. }) {
                            Question
                        } else {
                            Approval
                        },
                        p.at,
                    )
                })
                .or(waiting);
            self.view(a, old_agent, checked && waiting.is_some());
            let target = match &a.surface {
                Surface::Pane {
                    window,
                    tab_id,
                    leaf_id,
                    pty_id,
                } if window == "main" && self.tabs.contains_key(tab_id) => AttentionTarget::Pane {
                    tab_id: *tab_id,
                    leaf_id: *leaf_id,
                    pty_id: *pty_id,
                },
                Surface::Pane { .. } => {
                    if !checked {
                        if let Some(live) = self.live.get_mut(key) {
                            self.refresh |= live.checked;
                            live.checked = false;
                        }
                    }
                    continue;
                }
                _ => AttentionTarget::Agent { agent: key.clone() },
            };
            let focused = self.visible(&target);
            let target = prompt.map_or(target, |p| AttentionTarget::Prompt {
                agent: key.clone(),
                prompt: p.id.clone(),
            });
            let project = &a.project_root;
            self.watch(
                key,
                Live {
                    project: project.clone(),
                    cwd: None,
                    name: a.name.clone(),
                    pane: None,
                    target,
                    working: (a.phase == AgentPhase::Working).then_some(a.phase_since),
                    checked,
                    received,
                    turn: (a.started_at, u64::from(state.turn(key).unwrap_or_default())),
                    lead: lead.clone(),
                },
            );
            let mut back = false;
            self.edit(key, project, now, |row| {
                let mut changed = false;
                if checked {
                    changed |= row.waiting != waiting || prompt_changed;
                    row.waiting = waiting;
                    row.prompt = prompt.map(|p| prompt_text(&p.prompt));
                }
                if row.lead != lead && (row.changed != 0 || a.last_result.is_some()) {
                    row.lead = lead.clone();
                    changed = true;
                }
                if checked
                    && a.phase == AgentPhase::Working
                    && old_agent.is_some_and(|old| old.phase == AgentPhase::Idle)
                {
                    if let Some(at) = row.failures.remove(&Failed) {
                        row.dismissed.insert(Failed, at);
                        changed = true;
                    }
                }
                if received || lead.is_some() {
                    changed |= row.failures.remove(&Orphan).is_some();
                }
                if received
                    && a.last_result
                        .as_ref()
                        .is_some_and(|r| r.status == TurnStatus::Failed)
                {
                    changed |= row.failures.remove(&Failed).is_some();
                } else if a.phase == AgentPhase::Failed
                    || a.error
                        .as_ref()
                        .is_some_and(|e| e.code == OrchErrorCode::BudgetExceeded)
                {
                    changed |= row.fail(Failed, a.phase_since);
                } else if a.phase == AgentPhase::Lost {
                    changed |= row.fail(Lost, a.phase_since);
                }
                if a.phase != AgentPhase::Lost {
                    changed |= row.failures.remove(&Lost).is_some();
                }
                if let Some(result) = &a.last_result {
                    if result.status == TurnStatus::Failed
                        && !received
                        && a.phase != AgentPhase::Failed
                    {
                        changed |= row.fail(Failed, result.at);
                    }
                    if result.status == TurnStatus::Completed {
                        if a.parent.is_some() && lead.is_none() && !received {
                            changed |= row.fail(Orphan, result.at);
                        }
                        if a.parent.is_none() {
                            changed |= row.answer(
                                result.turn.into(),
                                result.at,
                                state.ending(key).map(str::to_owned),
                                focused,
                            );
                        } else if row.source_turn < u64::from(result.turn) {
                            row.source_turn = result.turn.into();
                            back = true;
                            changed = true;
                        }
                    }
                }
                changed
            });
            if let Some(lead) = lead.filter(|_| back) {
                self.edit(&lead, project, now, |row| {
                    row.workers.insert(key.clone(), now);
                    if row.workers.len() > 500 {
                        if let Some(id) = row
                            .workers
                            .iter()
                            .min_by_key(|(_, at)| *at)
                            .map(|(id, _)| id.clone())
                        {
                            row.workers.remove(&id);
                        }
                    }
                    true
                });
            }
        }
        for e in state.events() {
            if let OrchEvent::MessageFailed { agent, seq, .. } = e {
                if *seq <= self.cursor {
                    continue;
                }
                if let Some(a) = agents.get(agent) {
                    let key = subject(state, a);
                    if !state.typed(agent) || self.live.contains_key(&key) {
                        self.edit(&key, &a.project_root, now, |r| r.fail(Undelivered, now));
                    }
                }
                self.cursor = *seq;
            }
        }
    }
}
