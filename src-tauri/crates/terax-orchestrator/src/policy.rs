use super::*;

#[derive(Clone)]
pub struct Limits {
    pub per_project: usize,
    pub overall: usize,
    pub depth: u8,
    pub hourly: usize,
    pub message_bytes: usize,
    pub messages_hourly: usize,
    pub allow_full: bool,
}

impl Default for Limits {
    fn default() -> Self {
        Self {
            per_project: 8,
            overall: 16,
            depth: 2,
            hourly: 30,
            message_bytes: 32 * 1024,
            messages_hourly: 60,
            allow_full: false,
        }
    }
}

pub fn cap_access(request: AccessProfile, lead: AccessProfile, allow_full: bool) -> AccessProfile {
    AccessProfile {
        fs: request.fs.min(lead.fs).min(if allow_full {
            FsAccess::Full
        } else {
            FsAccess::WorkspaceWrite
        }),
        network: request.network && lead.network,
        approvals: request.approvals.min(lead.approvals),
    }
}

pub(super) fn check_worker_network(network: bool) -> Result<()> {
    if network {
        return Err(error(
            Code::InvalidRequest,
            "Workers cannot use the network. Omit network or set it to false.",
        ));
    }
    Ok(())
}

pub(super) fn stoppable(agent: &OrchAgent) -> Result<()> {
    if ended(agent.phase) {
        return Err(error(Code::AlreadyEnded, "Agent has ended"));
    }
    if agent.observed != Observed::Live {
        return Err(error(Code::ConnectorDown, "Agent state is stale"));
    }
    Ok(())
}

pub(super) fn live(agent: &OrchAgent) -> Result<()> {
    stoppable(agent)?;
    if agent.phase == AgentPhase::Stopping {
        return Err(error(Code::AgentUnavailable, "Agent is stopping"));
    }
    Ok(())
}

impl State {
    pub(super) fn caller(&self, caller: &Caller) -> Result<Option<&OrchAgent>> {
        let unknown = || error(Code::CallerUnknown, "Unverified agent");
        let agent = match caller {
            Caller::Person => return Ok(None),
            Caller::Agent { id } => self.agent(id).map_err(|_| unknown())?,
            Caller::Pane { pane_id } => {
                let mut matches = self.agents().filter(|a| {
                    !ended(a.phase)
                        && matches!(a.surface, Surface::Pane{pty_id,..} if pty_id==*pane_id)
                });
                let a = matches.next().ok_or_else(unknown)?;
                if matches.next().is_some() {
                    return Err(unknown());
                }
                a
            }
        };
        live(agent)?;
        Ok(Some(agent))
    }

    pub(super) fn descendant(&self, agent: &OrchAgent, ancestor: &str) -> bool {
        let mut parent = agent.parent.as_deref();
        for _ in 0..agent.depth {
            let Some(id) = parent else { break };
            if id == ancestor {
                return true;
            }
            parent = self
                .data
                .records
                .get(id)
                .and_then(|r| r.agent.parent.as_deref());
        }
        false
    }

    pub(super) fn visible(&self, caller: Option<&OrchAgent>, id: &str) -> Result<&OrchAgent> {
        let agent = self.agent(id)?;
        if caller.is_some_and(|c| c.project_root != agent.project_root) {
            return Err(error(Code::NotFound, "Unknown agent"));
        }
        Ok(agent)
    }

    pub(super) fn check_start(
        &self,
        parent: Option<&OrchAgent>,
        req: &StartRequest,
        location: &Location,
        now: u64,
    ) -> Result<AccessProfile> {
        if req.name.trim().is_empty()
            || req.name.chars().count() > 48
            || req.name.chars().any(char::is_control)
        {
            return Err(error(Code::InvalidName, "Expected a short task name"));
        }
        self.check_text(&req.prompt)?;
        if req
            .model
            .as_ref()
            .is_some_and(|m| m.len() > 256 || m.chars().any(char::is_control))
        {
            return Err(error(Code::InvalidRequest, "Invalid model"));
        }
        if req.kind == AgentKind::Claude {
            if req.model.as_ref().is_some_and(|m| {
                !CLAUDE_MODELS.contains(&m.as_str())
                    && !m
                        .strip_prefix("claude-")
                        .is_some_and(|id| !id.is_empty() && !id.contains(char::is_whitespace))
            }) {
                return Err(error(
                    Code::InvalidRequest,
                    format!(
                        "Choose {} or a claude-* model ID.",
                        CLAUDE_MODELS.join(", ")
                    ),
                ));
            }
            if req.effort.as_ref().is_some_and(|s| {
                s.is_empty()
                    || s.len() > 48
                    || !s.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'_')
            }) {
                return Err(error(Code::InvalidRequest, "Invalid Claude effort"));
            }
        }
        let default = AccessProfile {
            fs: FsAccess::WorkspaceWrite,
            network: false,
            approvals: ApprovalMode::Ask,
        };
        let requested = req.access.unwrap_or(default);
        let mut global = 0;
        let mut project = 0;
        for a in self.agents().filter(|a| !ended(a.phase)) {
            if a.depth > 0 {
                global += 1;
                project += usize::from(a.project_root == location.project);
            }
        }
        let access = if let Some(lead) = parent {
            if location.project != lead.project_root {
                return Err(error(Code::OutOfProject, "Workspace outside lead project"));
            }
            live(lead)?;
            check_worker_network(requested.network)?;
            if self.data.records[&lead.id].reader == ReaderStatus::Unverified {
                return Err(error(Code::AccessExceedsLead, "The original tool restrictions are unverified after restart. Request a fresh reader from Codex."));
            }
            if self.reader_only(&lead.id)
                && (lead.parent.is_some()
                    || req.kind != AgentKind::Claude
                    || requested.fs != FsAccess::ReadOnly
                    || location.cwd != lead.cwd
                    || !matches!(&req.workspace, Workspace::Cwd { path } if path == &lead.cwd))
            {
                return Err(error(Code::AccessExceedsLead, "Codex has disabled approval prompts. Terax can only start a Claude reader in the current folder. Use kind=claude, read_only=true and omit worktree. No shell, writes, network or delegation."));
            }
            if lead.depth >= self.limits.depth {
                return Err(error(Code::DepthExceeded, "Worker nesting limit"));
            }
            if global >= self.limits.overall || project >= self.limits.per_project {
                return Err(error(Code::CapReached, "Live worker limit"));
            }
            let count = self
                .data
                .starts
                .get(&lead.root)
                .into_iter()
                .flatten()
                .filter(|at| now.saturating_sub(**at) < 3_600_000)
                .count();
            if count >= self.limits.hourly {
                return Err(error(Code::BudgetExceeded, "Hourly start limit"));
            }
            let authority = self.data.records[&lead.id]
                .plan
                .map(|plan| {
                    cap_access(
                        AccessProfile {
                            fs: if plan {
                                FsAccess::ReadOnly
                            } else {
                                FsAccess::WorkspaceWrite
                            },
                            network: false,
                            approvals: if plan {
                                ApprovalMode::Ask
                            } else {
                                ApprovalMode::Auto
                            },
                        },
                        self.data.records[&lead.id].ceiling,
                        false,
                    )
                })
                .or_else(|| {
                    lead.access.map(|actual| {
                        cap_access(actual, self.data.records[&lead.id].ceiling, false)
                    })
                })
                .ok_or_else(|| error(Code::AccessExceedsLead, "Lead access is unknown"))?;
            if authority.fs == FsAccess::ReadOnly
                && matches!(req.workspace, Workspace::NewTask { .. })
            {
                return Err(error(Code::AccessExceedsLead, "Read-only agents cannot create worktrees. Omit worktree to use the current checkout."));
            }
            let mut worker = cap_access(requested, authority, false);
            worker.approvals = worker.approvals.min(ApprovalMode::Auto);
            if self.reader_only(&lead.id) {
                worker.approvals = ApprovalMode::Ask;
            }
            worker
        } else {
            cap_access(requested, requested, self.limits.allow_full)
        };
        let status = self
            .connectors
            .iter()
            .find(|c| c.kind == req.kind)
            .ok_or_else(|| error(Code::NotInstalled, "No connector"))?;
        if !status.available {
            return Err(status
                .reason
                .clone()
                .unwrap_or_else(|| error(Code::AgentUnavailable, "Connector unavailable")));
        }
        Ok(access)
    }
    pub(super) fn check_text(&self, text: &str) -> Result<()> {
        if text.trim().is_empty() || text.len() > self.limits.message_bytes || text.contains('\0') {
            return Err(error(
                Code::InvalidRequest,
                "Empty, invalid or oversized message",
            ));
        }
        Ok(())
    }
}
