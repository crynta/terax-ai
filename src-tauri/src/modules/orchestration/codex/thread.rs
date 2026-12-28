use super::*;
use protocol::Request;
use std::time::Instant;

const RELOAD_REST: Duration = Duration::from_secs(60);

pub(super) struct Thread {
    pub agent: String,
    pub owner: String,
    pub native: String,
    pub cwd: String,
    project: String,
    pub effort: Option<String>,
    pub active: Option<String>,
    pub completed: Option<String>,
    pub sent: BTreeSet<String>,
    pub retries: BTreeSet<String>,
    pub requests: BTreeMap<String, Request>,
    waiting: bool,
    files: BTreeMap<String, Vec<String>>,
    pub text: String,
    pub access: Option<AccessProfile>,
    pub worker: bool,
    pub blocked: bool,
    reloaded: Option<Instant>,
}

// Keep the overflow byte used by agent_read and capture the ending before cutting.
fn answer_text(text: &str) -> String {
    const LIMIT: usize = 32 * 1024;
    if text.len() <= LIMIT {
        return text.to_owned();
    }
    let end = terax_control_protocol::hook::last_sentence(text).unwrap_or_default();
    format!("{}…\n{end}", &text[..text.floor_char_boundary(LIMIT)])
}

impl Thread {
    pub fn new(agent: &OrchAgent, native: String, completed: Option<String>) -> Self {
        Self {
            agent: agent.id.clone(),
            owner: agent.id.clone(),
            native,
            cwd: agent.cwd.clone(),
            project: agent.project_root.clone(),
            effort: agent.effort.clone(),
            active: None,
            completed,
            sent: Default::default(),
            retries: Default::default(),
            requests: Default::default(),
            waiting: false,
            files: Default::default(),
            text: String::new(),
            access: agent.access,
            worker: agent.parent.is_some(),
            blocked: false,
            reloaded: None,
        }
    }

    pub fn bind(&self, phase: AgentPhase, access: Option<AccessProfile>) -> Input {
        Input::Connected {
            agent: self.agent.clone(),
            session: Session {
                endpoint: ENDPOINT.into(),
                native: NativeRef::Codex {
                    thread_id: self.native.clone(),
                },
                phase,
                access,
            },
        }
    }

    fn key(&self, id: &Value) -> PromptKey {
        PromptKey {
            endpoint: ENDPOINT.into(),
            native: self.native.clone(),
            request: id.to_string(),
        }
    }

    /// Not over and over, should Codex refuse to keep it.
    pub fn may_reload(&mut self) -> bool {
        let now = Instant::now();
        let may = self.reloaded.is_none_or(|at| now - at >= RELOAD_REST);
        if may {
            self.reloaded = Some(now);
        }
        may
    }

    fn clear(&mut self) {
        self.files.clear();
        self.requests.clear();
        self.waiting = false;
        self.text.clear();
    }

    fn item(&mut self, item: &Value, done: bool, emit: &Emit) {
        match item["type"].as_str() {
            Some("userMessage") => {
                if let Some(message) = item["clientId"].as_str().filter(|id| self.sent.remove(*id))
                {
                    emit(Input::Acknowledged {
                        agent: self.agent.clone(),
                        message: message.into(),
                    });
                }
            }
            Some("agentMessage") if done => {
                if let Some(text) = item["text"].as_str() {
                    self.text = answer_text(text);
                }
            }
            Some("fileChange") => {
                if let Some(id) = item["id"].as_str() {
                    if done {
                        self.files.remove(id);
                    } else if let Some(changes) = item["changes"].as_array() {
                        self.files.insert(
                            id.into(),
                            changes
                                .iter()
                                .filter_map(|v| Some(v["path"].as_str()?.into()))
                                .collect(),
                        );
                    }
                }
            }
            _ => {}
        }
    }

    fn finish(&mut self, turn: &Value, emit: &Emit) {
        let Some(status) = protocol::status(turn) else {
            return;
        };
        let Some(native_turn) = self.active.take() else {
            return;
        };
        if let Some(items) = turn["items"].as_array() {
            for item in items {
                self.item(item, true, emit);
            }
        }
        let mut text = std::mem::take(&mut self.text);
        if let Some(reason) = protocol::failure(turn).filter(|_| status == TurnStatus::Failed) {
            if !text.is_empty() {
                text.push_str("\n\n");
            }
            text.push_str(&reason);
        }
        self.clear();
        self.completed = Some(native_turn.clone());
        emit(Input::CompletedTurn {
            agent: self.agent.clone(),
            native_turn,
            status,
            text,
        });
    }

    pub fn started(&mut self, turn: &Value, emit: &Emit) {
        let Some(id) = turn["id"].as_str() else {
            return;
        };
        if self.active.as_deref() != Some(id) && self.completed.as_deref() != Some(id) {
            self.clear();
            self.active = Some(id.into());
            emit(Input::Working(self.agent.clone()));
        }
    }

    pub fn event(&mut self, v: Value, emit: &Emit) {
        if self.blocked {
            return;
        }
        let p = &v["params"];
        let turn = &p["turn"];
        let Some(method) = v["method"].as_str() else {
            return;
        };
        let agent = self.agent.clone();
        let same = p["turnId"]
            .as_str()
            .is_none_or(|id| self.active.as_deref() == Some(id));
        match method {
            "turn/started" => self.started(turn, emit),
            "turn/completed" if turn["id"].as_str() == self.active.as_deref() => {
                self.finish(turn, emit)
            }
            "item/started" | "item/completed" if same => {
                if !self.owner.is_empty()
                    && method == "item/started"
                    && p["threadId"] == self.native
                    && p["turnId"].is_string()
                {
                    super::witness(p, &self.project, &self.owner);
                }
                self.item(&p["item"], method == "item/completed", emit)
            }
            "thread/tokenUsage/updated" => {
                let u = &p["tokenUsage"];
                emit(Input::Usage {
                    agent,
                    usage: Usage {
                        context_tokens: u["last"]["totalTokens"].as_u64(),
                        context_window: u["modelContextWindow"].as_u64(),
                        total_tokens: u["total"]["totalTokens"].as_u64(),
                    },
                });
            }
            "serverRequest/resolved" => {
                let key = self.key(&p["requestId"]);
                if self.requests.remove(&key.request).is_some() && self.requests.is_empty() {
                    self.waiting = false;
                }
                emit(Input::Resolved(key));
            }
            "thread/status/changed" => {
                if let Some(phase) = protocol::phase(&p["status"]) {
                    let was_waiting = self.waiting;
                    self.waiting =
                        matches!(phase, AgentPhase::NeedsApproval | AgentPhase::NeedsInput);
                    // Idle precedes turn/completed. Only the latter carries the result.
                    if self.waiting
                        || matches!(phase, AgentPhase::Failed | AgentPhase::Lost)
                        || (was_waiting
                            && phase == AgentPhase::Working
                            && self.active.is_some()
                            && self.requests.is_empty())
                    {
                        emit(self.bind(phase, self.access));
                    }
                }
            }
            _ if same && !v["id"].is_null() => {
                let paths = p["itemId"]
                    .as_str()
                    .and_then(|id| self.files.get(id))
                    .cloned()
                    .unwrap_or_default();
                if let Some((request, prompt, choices)) =
                    Request::parse(&v["id"], method, p, paths, self.worker)
                {
                    let key = self.key(&v["id"]);
                    if !self.requests.contains_key(&key.request) {
                        self.requests.insert(key.request.clone(), request);
                        emit(Input::Prompt {
                            key,
                            prompt,
                            choices,
                        });
                    }
                }
            }
            _ => {}
        }
    }

    pub async fn reconcile(
        &mut self,
        conn: &mut Connection,
        emit: &Emit,
        stale: bool,
    ) -> Result<()> {
        let id = &self.native;
        conn.allowed.insert(id.clone());
        // A restarted daemon loads the user's defaults again, including extra write roots.
        let previous = self.access.unwrap_or(AccessProfile {
            fs: FsAccess::ReadOnly,
            network: false,
            approvals: ApprovalMode::Ask,
        });
        let mut params = if self.worker {
            self.blocked = true;
            protocol::launch_policy(previous, true)
        } else {
            json!({})
        };
        params["threadId"] = json!(id);
        params["cwd"] = json!(self.cwd);
        params["excludeTurns"] = json!(true);
        let reply = conn.rpc("thread/resume", params).await?;
        if reply["thread"]["id"] != *id || reply["cwd"].as_str() != Some(self.cwd.as_str()) {
            return Err(error(
                Code::OutOfProject,
                "Unexpected Codex session or working directory",
            ));
        }
        let verified = if self.worker {
            let Some(access) =
                protocol::worker_access(&reply).filter(|actual| actual.fs <= previous.fs)
            else {
                // Leave the native job alone and keep deliveries queued until verified.
                emit(Input::WorkerStale(self.agent.clone()));
                return Ok(());
            };
            Some(access)
        } else {
            // A reconnect alone cannot establish a restricted launch route.
            // Wait for a freshly verified call to adopt that policy.
            protocol::lead_access(&reply)
                .ok()
                .and_then(|(access, mode)| (mode == LeadMode::Standard).then_some(access))
        };
        let phase = match protocol::phase(&reply["thread"]["status"]).ok_or_else(down)? {
            // The answer to a resume can still carry the status from before it.
            AgentPhase::Lost if self.worker => AgentPhase::Idle,
            phase => phase,
        };
        let history = conn
            .rpc(
                "thread/turns/list",
                json!({"threadId":id,"limit":1,"sortDirection":"desc","itemsView":"full"}),
            )
            .await?;
        let latest = &history["data"][0];
        let turn = latest["id"].as_str();
        let finished = protocol::status(latest).is_some()
            && turn.is_some()
            && turn != self.completed.as_deref();
        let busy = latest["status"] == "inProgress";
        if turn != self.active.as_deref() {
            self.text.clear();
            self.files.clear();
        }
        self.active = if busy || finished {
            turn.map(str::to_owned)
        } else {
            None
        };
        if finished || !matches!(phase, AgentPhase::NeedsApproval | AgentPhase::NeedsInput) {
            for (_, req) in std::mem::take(&mut self.requests) {
                emit(Input::Resolved(self.key(&req.id)));
            }
        }
        let actual = if finished || (busy && phase == AgentPhase::Idle) {
            AgentPhase::Working
        } else {
            phase
        };
        self.waiting = matches!(actual, AgentPhase::NeedsApproval | AgentPhase::NeedsInput);
        if !emit(self.bind(actual, verified)) {
            return Ok(());
        }
        // Show the actual reviewer, but never replay a wider terminal override.
        self.access = if self.worker {
            verified.map(|actual| cap_access(actual, previous, false))
        } else {
            verified
        };
        self.blocked = false;
        if finished {
            self.finish(latest, emit);
        } else if let Some(items) = latest["items"].as_array() {
            for item in items {
                self.item(item, true, emit);
            }
        }
        if stale {
            for message in std::mem::take(&mut self.sent) {
                emit(Input::SendFailed {
                    agent: self.agent.clone(),
                    message,
                    error: error(Code::ConnectorDown, "Delivery unconfirmed after disconnect"),
                });
            }
        }
        Ok(())
    }
}

#[test]
fn long_answer_keeps_the_real_end_after_the_read_limit() {
    let text = answer_text(&format!("{}. Is this ready?", "語".repeat(24_000)));
    assert!(text.len() > 32768 && text.len() < 34 * 1024);
    assert_eq!(
        terax_control_protocol::hook::last_sentence(&text).as_deref(),
        Some("Is this ready?")
    );
}
