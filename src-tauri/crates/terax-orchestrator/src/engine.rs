use super::*;
use journal::Store;
use std::sync::mpsc;
use std::time::{Duration, Instant};

pub trait Connector {
    fn statuses(&self) -> Vec<ConnectorStatus>;
    fn execute(&mut self, effect: Effect) -> Vec<Input>;
    fn reconcile(&mut self, endpoint: &str) -> Result<Vec<Session>>;
}

pub struct Engine<S, C> {
    pub state: State,
    store: S,
    pub connector: C,
    waits: Vec<Subscriber>,
    reserved: u64,
    unsaved: bool,
    held: VecDeque<(Input, u64)>,
}

const MAX_HELD: usize = 4096;

#[must_use]
pub struct ResultHold {
    lead: AgentId,
    worker: AgentId,
}

struct Subscriber {
    defer_receipt: bool,
    caller: Caller,
    request: OrchRequest,
    deadline: Instant,
    tx: mpsc::SyncSender<Result<OrchResponse>>,
}

pub enum Reply {
    Ready(OrchResponse),
    Waiting {
        deadline: Instant,
        initial: OrchResponse,
        rx: mpsc::Receiver<Result<OrchResponse>>,
    },
}

impl Reply {
    // Release the engine lock before waiting so connector events can advance the cursor.
    pub fn receive(self) -> Result<OrchResponse> {
        let (deadline, initial, rx) = match self {
            Self::Ready(response) => return Ok(response),
            Self::Waiting {
                deadline,
                initial,
                rx,
            } => (deadline, initial, rx),
        };
        match rx.recv_timeout(deadline.saturating_duration_since(Instant::now())) {
            Ok(response) => response,
            Err(mpsc::RecvTimeoutError::Timeout) => Ok(initial),
            Err(_) if Instant::now() >= deadline => Ok(initial),
            Err(_) => Err(error(Code::ConnectorDown, "Engine closed")),
        }
    }
}

impl<S: Store, C: Connector> Engine<S, C> {
    pub fn open(store: S, connector: C, limits: Limits, now: u64) -> Result<Self> {
        let mut state = State::load(&store, now)?;
        state.limits = limits;
        state.connectors = connector.statuses();
        let reserved = if state.data.seq > 0 && !state.events.is_empty() {
            state.save(&store)?;
            state.reservation()?
        } else {
            state.data.seq
        };
        Ok(Self {
            reserved,
            state,
            store,
            connector,
            waits: vec![],
            unsaved: false,
            held: VecDeque::new(),
        })
    }

    /// The last save failed. What agents reported since then waits in memory.
    pub fn unsaved(&self) -> bool {
        self.unsaved
    }

    pub fn holding(&self) -> bool {
        !self.held.is_empty()
    }

    pub fn reconcile(&mut self, now: u64) -> Result<()> {
        let endpoints: std::collections::BTreeSet<_> = self
            .state
            .data
            .records
            .values()
            .filter(|r| r.agent.observed != Observed::Live)
            .filter_map(|r| r.endpoint.clone())
            .collect();
        let mut first = None;
        for endpoint in endpoints {
            let outcome = self
                .connector
                .reconcile(&endpoint)
                .and_then(|sessions| self.apply(Input::Reconcile { endpoint, sessions }, now));
            if let Err(e) = outcome {
                log::warn!("Orchestration reconciliation failed ({:?})", e.code);
                first.get_or_insert(e);
            }
        }
        first.map_or(Ok(()), Err)
    }

    fn commit(&mut self, state: State) -> Result<()> {
        if state.data.seq > self.reserved || state.changed(&self.state) {
            self.unsaved = true;
            state.save(&self.store)?;
            self.unsaved = false;
            self.reserved = state.reservation()?;
        }
        self.state = state;
        Ok(())
    }

    // The lead already has this answer. Losing the receipt would repeat it.
    fn commit_receipt(&mut self, state: State) {
        if let Err(e) = self.commit(state.clone()) {
            log::error!("Failed to persist a result receipt ({:?})", e.code);
            self.state = state;
        }
    }

    /// Report what an agent did. It cannot be asked again, so a failed save
    /// keeps it here until there is room. The state never runs ahead of the disk.
    pub fn observe(&mut self, input: Input, now: u64) -> Result<()> {
        self.retry_save();
        if self.held.is_empty() {
            return self.settle(input, now);
        }
        self.hold(input, now);
        Ok(())
    }

    fn hold(&mut self, input: Input, now: u64) {
        if self.held.len() < MAX_HELD {
            self.held.push_back((input, now));
        } else {
            log::error!("Dropped an agent event. Nothing could be saved for too long.");
        }
    }

    fn settle(&mut self, input: Input, now: u64) -> Result<()> {
        let mut queue = VecDeque::from([input]);
        let mut outcome = Ok(());
        let mut first = true;
        while let Some(input) = queue.pop_front() {
            let result = self.advance(input.clone(), now, &mut queue).map(drop);
            if result.is_err() && self.unsaved {
                self.hold(input, now);
                for later in queue.drain(..) {
                    self.hold(later, now);
                }
            } else if first {
                outcome = result;
            } else if let Err(e) = result {
                log::warn!("Orchestration connector input rejected ({:?})", e.code);
            }
            first = false;
        }
        outcome
    }

    pub fn retry_save(&mut self) {
        if !self.unsaved || self.state.save(&self.store).is_err() {
            return;
        }
        self.unsaved = false;
        if let Ok(reserved) = self.state.reservation() {
            self.reserved = reserved;
        }
        let mut waiting = std::mem::take(&mut self.held);
        while let Some((input, at)) = waiting.pop_front() {
            if let Err(e) = self.settle(input, at) {
                log::warn!("A held agent event no longer applies ({:?})", e.code);
            }
            if self.unsaved {
                // The failed one is already held again, in front of the rest.
                self.held.append(&mut waiting);
                return;
            }
        }
    }

    fn notify(&mut self, effects: &mut Vec<Effect>) {
        let mut consumed = None;
        self.waits.retain(|w| {
            if Instant::now() >= w.deadline {
                return false;
            }
            let response = self.state.poll(&w.caller, &w.request);
            if matches!(
                response,
                Ok(OrchResponse::Waited {
                    timed_out: true,
                    ..
                })
            ) {
                return true;
            }
            if w.defer_receipt {
                let _ = w.tx.try_send(response);
            } else if w.tx.try_send(response.clone()).is_ok() {
                if let Ok(reply) = response {
                    consumed
                        .get_or_insert_with(|| self.state.clone())
                        .consume(&w.caller, &reply, effects);
                }
            }
            false
        });
        if let Some(state) = consumed {
            self.commit_receipt(state);
        }
    }

    fn advance(
        &mut self,
        input: Input,
        now: u64,
        queue: &mut VecDeque<Input>,
    ) -> Result<OrchResponse> {
        let sender = match &input {
            Input::Request {
                caller,
                request: OrchRequest::Send { .. },
                ..
            } => self.state.caller(caller)?.map(|a| a.root.clone()),
            _ => None,
        };
        let mut transition = self.state.reduce(input, now).inspect_err(|e| {
            if e.code == Code::BudgetExceeded {
                if let Some(root) = sender.and_then(|id| self.state.data.records.get_mut(&id)) {
                    root.agent.error = Some(e.clone());
                }
            }
        })?;
        self.commit(transition.state)?;
        self.notify(&mut transition.effects);
        for effect in transition.effects {
            queue.extend(self.connector.execute(effect));
        }
        Ok(transition.response)
    }

    pub fn apply(&mut self, input: Input, now: u64) -> Result<Reply> {
        if let Input::Request {
            caller,
            request: request @ OrchRequest::Wait { .. },
            ..
        } = input
        {
            return self.wait(caller, request);
        }
        self.retry_save();
        let mut queue = VecDeque::new();
        let response = self.advance(input, now, &mut queue)?;
        for signal in queue {
            if let Err(e) = self.observe(signal, now) {
                log::warn!("Orchestration connector input rejected ({:?})", e.code);
            }
        }
        Ok(Reply::Ready(response))
    }

    /// Control requests must keep retained previews until the MCP bridge confirms output.
    pub fn prepare_mcp(
        &mut self,
        caller: AgentId,
        request: OrchRequest,
        location: Location,
        now: u64,
    ) -> Result<(Reply, Option<ResultHold>)> {
        let caller = Caller::Agent { id: caller };
        let (reply, worker) = match request {
            OrchRequest::Read {
                agent,
                turn,
                max_bytes,
            } => {
                let source = self.state.caller(&caller)?;
                let response = self
                    .state
                    .read_result(source, agent.clone(), turn, max_bytes)?;
                (Reply::Ready(response), agent)
            }
            OrchRequest::Wait { ref agents, .. } if agents.len() == 1 => {
                let worker = agents[0].clone();
                (self.subscribe(caller.clone(), request, true)?, worker)
            }
            _ => {
                return self
                    .apply(
                        Input::Request {
                            caller,
                            request,
                            location: Some(location),
                        },
                        now,
                    )
                    .map(|reply| (reply, None))
            }
        };
        let Caller::Agent { id: lead } = caller else {
            unreachable!()
        };
        let hold = if self.state.agent(&worker)?.parent.as_ref() == Some(&lead) {
            *self.state.reading.entry(worker.clone()).or_default() += 1;
            Some(ResultHold { lead, worker })
        } else {
            None
        };
        Ok((reply, hold))
    }

    /// Release on every transport exit. Even an expired caller must not pin a batch.
    pub fn finish_mcp(&mut self, hold: ResultHold, delivered: Option<&OrchResponse>) -> Result<()> {
        let ResultHold { lead, worker } = hold;
        if let Some(count) = self.state.reading.get_mut(&worker) {
            *count -= 1;
            if *count == 0 {
                self.state.reading.remove(&worker);
            }
        }
        if let Some(response) = delivered {
            let caller = Caller::Agent { id: lead.clone() };
            self.state.caller(&caller)?;
            let mut state = self.state.clone();
            state.consume(&caller, response, &mut vec![]);
            self.commit_receipt(state);
        }
        if !self.state.reading.contains_key(&worker)
            && self
                .state
                .agent(&lead)
                .is_ok_and(|a| a.phase == AgentPhase::Idle && !self.state.requires_result_read(a))
            && self.state.queued_results(&lead).next().is_some()
        {
            self.state.pending_wakes.insert(lead);
        }
        Ok(())
    }

    pub fn wait(&mut self, caller: Caller, request: OrchRequest) -> Result<Reply> {
        self.subscribe(caller, request, false)
    }

    fn subscribe(
        &mut self,
        caller: Caller,
        request: OrchRequest,
        defer_receipt: bool,
    ) -> Result<Reply> {
        let OrchRequest::Wait { timeout_secs, .. } = request else {
            return Err(error(Code::InvalidRequest, "Expected wait"));
        };
        let deadline = Instant::now() + Duration::from_secs(timeout_secs.min(50).into());
        let initial = self.state.poll(&caller, &request)?;
        if timeout_secs == 0
            || !matches!(
                initial,
                OrchResponse::Waited {
                    timed_out: true,
                    ..
                }
            )
        {
            if !defer_receipt {
                let mut state = self.state.clone();
                state.consume(&caller, &initial, &mut vec![]);
                self.commit_receipt(state);
            }
            return Ok(Reply::Ready(initial));
        }
        let (tx, rx) = mpsc::sync_channel(1);
        self.waits.retain(|w| Instant::now() < w.deadline);
        if self.waits.len() >= 32 {
            return Err(error(Code::CapReached, "Too many waits"));
        }
        self.waits.push(Subscriber {
            defer_receipt,
            caller,
            request,
            deadline,
            tx,
        });
        Ok(Reply::Waiting {
            deadline,
            initial,
            rx,
        })
    }
}
