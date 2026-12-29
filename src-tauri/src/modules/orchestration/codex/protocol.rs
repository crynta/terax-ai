use super::*;

pub(super) fn version(result: &Value) -> Result<String> {
    let found = result["userAgent"]
        .as_str()
        .and_then(|s| s.split_whitespace().next())
        .and_then(|s| s.split_once('/'))
        .map_or("unknown", |(_, v)| v);
    static WARN: std::sync::Once = std::sync::Once::new();
    supported_version("Codex", found, [0, 178, 0], &WARN)
}

pub(super) fn start(agent: &OrchAgent, access: AccessProfile) -> Value {
    let mut params = launch_policy(access, agent.parent.is_some());
    params["cwd"] = json!(agent.cwd);
    params["model"] = json!(agent.model);
    params
}

pub(super) fn launch_policy(access: AccessProfile, worker: bool) -> Value {
    let sandbox = match access.fs {
        FsAccess::ReadOnly => "read-only",
        FsAccess::WorkspaceWrite => "workspace-write",
        FsAccess::Full => "danger-full-access",
    };
    let (policy, reviewer) = match access.approvals {
        ApprovalMode::Ask => ("untrusted", "user"),
        ApprovalMode::AutoEdits => ("on-request", "user"),
        ApprovalMode::Auto => ("on-request", "auto_review"),
        ApprovalMode::Never => ("never", "user"),
    };
    let mut params =
        json!({"sandbox":sandbox,"approvalPolicy":policy,"approvalsReviewer":reviewer});
    if access.fs == FsAccess::WorkspaceWrite {
        params["config"] = if worker {
            // Otherwise the app server adds writable paths from the user's profile.
            json!({
                "sandbox_workspace_write.writable_roots": [],
                "sandbox_workspace_write.network_access": false,
                "sandbox_workspace_write.exclude_tmpdir_env_var": true,
                "sandbox_workspace_write.exclude_slash_tmp": true,
            })
        } else {
            json!({"sandbox_workspace_write.network_access":access.network})
        };
    }
    params
}

fn sandbox_access(result: &Value, approvals: ApprovalMode) -> Option<AccessProfile> {
    let sandbox = &result["sandbox"];
    let fs = match sandbox["type"].as_str()? {
        "readOnly" => FsAccess::ReadOnly,
        "workspaceWrite" => FsAccess::WorkspaceWrite,
        "dangerFullAccess" => FsAccess::Full,
        _ => return None,
    };
    let network = fs == FsAccess::Full || sandbox["networkAccess"].as_bool()?;
    Some(AccessProfile {
        fs,
        network,
        approvals,
    })
}

pub(super) fn effective(result: &Value) -> Option<AccessProfile> {
    let approvals = match (
        result["approvalPolicy"].as_str()?,
        result["approvalsReviewer"].as_str()?,
    ) {
        ("untrusted", "user") => ApprovalMode::Ask,
        ("on-request", "user") => ApprovalMode::AutoEdits,
        ("on-request" | "untrusted", "auto_review") => ApprovalMode::Auto,
        ("never", "user" | "auto_review" | "guardian_subagent") => ApprovalMode::Never,
        _ => return None,
    };
    sandbox_access(result, approvals)
}

pub(super) fn lead_access(result: &Value) -> Result<(AccessProfile, LeadMode)> {
    let blocked = |field: &str| {
        error(Code::AccessExceedsLead, format!("Terax verified the Codex caller but could not verify {field}. Keep your permissions unchanged."))
    };
    if !matches!(
        result["approvalsReviewer"].as_str(),
        Some("user" | "auto_review" | "guardian_subagent")
    ) {
        return Err(blocked("the Codex approval reviewer"));
    }
    let sandbox = sandbox_access(result, ApprovalMode::Ask)
        .ok_or_else(|| blocked("the Codex sandbox or its network setting"))?;
    let Some(policy) = result["approvalPolicy"].as_object() else {
        return effective(result)
            .map(|mut p| {
                p.approvals = p.approvals.min(ApprovalMode::Auto);
                (p, LeadMode::Standard)
            })
            .ok_or_else(|| blocked("the Codex approval policy"));
    };
    let invalid = || blocked("the granular Codex approval fields");
    let flags = policy
        .get("granular")
        .and_then(Value::as_object)
        .ok_or_else(invalid)?;
    let required = ["sandbox_approval", "rules", "mcp_elicitations"];
    if policy.len() != 1
        || !required.iter().all(|key| flags.contains_key(*key))
        || flags.iter().any(|(key, value)| {
            !value.is_boolean()
                || !(required.contains(&key.as_str())
                    || matches!(key.as_str(), "request_permissions" | "skill_approval"))
        })
    {
        return Err(invalid());
    }
    // Never translate an auto-rejected prompt into permission to ask. Only a
    // file reader with no shell or MCP can run under these narrower limits.
    if required.iter().any(|key| flags[*key] == false) {
        return Ok((
            AccessProfile {
                fs: FsAccess::ReadOnly,
                network: false,
                approvals: ApprovalMode::Ask,
            },
            LeadMode::CodexReader,
        ));
    }
    let approvals = if result["approvalsReviewer"] == "auto_review" {
        ApprovalMode::Auto
    } else {
        ApprovalMode::Ask
    };
    Ok((
        AccessProfile {
            approvals,
            ..sandbox
        },
        LeadMode::Standard,
    ))
}

pub(super) fn worker_access(result: &Value) -> Option<AccessProfile> {
    let access = effective(result)?;
    if access.network || access.fs == FsAccess::Full {
        return None;
    }
    let sandbox = &result["sandbox"];
    if access.fs == FsAccess::WorkspaceWrite
        && (!sandbox["writableRoots"].as_array()?.is_empty()
            || sandbox["excludeTmpdirEnvVar"] != true
            || sandbox["excludeSlashTmp"] != true)
    {
        return None;
    }
    Some(access)
}

pub(super) fn phase(status: &Value) -> Option<AgentPhase> {
    let flag = |name: &str| {
        status["activeFlags"]
            .as_array()
            .is_some_and(|a| a.iter().any(|v| v == name))
    };
    Some(match status["type"].as_str()? {
        "active" if flag("waitingOnApproval") => AgentPhase::NeedsApproval,
        "active" if flag("waitingOnUserInput") => AgentPhase::NeedsInput,
        "active" => AgentPhase::Working,
        // After a system error the thread takes the next turn like an idle one.
        // The failed turn itself ends with turn/completed, which carries the reason.
        "idle" | "systemError" => AgentPhase::Idle,
        "notLoaded" => AgentPhase::Lost,
        _ => return None,
    })
}

pub(super) fn status(turn: &Value) -> Option<TurnStatus> {
    Some(match turn["status"].as_str()? {
        "completed" => TurnStatus::Completed,
        "interrupted" => TurnStatus::Interrupted,
        "failed" => TurnStatus::Failed,
        _ => return None,
    })
}

/// What Codex says about a failed turn, for example a reached usage limit.
pub(super) fn failure(turn: &Value) -> Option<String> {
    let text = |v: &Value| {
        v.as_str()
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(|s| s[..s.floor_char_boundary(2048)].to_owned())
    };
    let error = &turn["error"];
    let message = text(&error["message"])?;
    Some(match text(&error["additionalDetails"]) {
        Some(details) if details != message => format!("{message}\n{details}"),
        _ => message,
    })
}

/// The command inside Codex's own login shell. Anything less obvious stays as it is.
fn plain(command: &str) -> &str {
    ["/bin/zsh -lc ", "/bin/bash -lc "]
        .iter()
        .find_map(|shell| command.strip_prefix(shell))
        .and_then(|rest| {
            let single = rest.strip_prefix('\'').and_then(|r| r.strip_suffix('\''));
            let double = rest.strip_prefix('"').and_then(|r| r.strip_suffix('"'));
            single
                .filter(|body| !body.contains('\''))
                .or_else(|| double.filter(|body| !body.contains(['"', '\\', '$', '`', '!'])))
        })
        .filter(|body| !body.trim().is_empty())
        .unwrap_or(command)
}

pub(super) struct Request {
    pub id: Value,
    mode: AnswerMode,
}

enum AnswerMode {
    Decision,
    Permissions(Option<Value>),
    Question(String),
    Terminal,
}

impl Request {
    pub fn parse(
        id: &Value,
        method: &str,
        p: &Value,
        paths: Vec<String>,
        worker: bool,
    ) -> Option<(Self, PromptKind, Vec<PromptChoice>)> {
        use PromptChoice::*;
        if !id.is_string() && !id.is_number() {
            return None;
        }
        let reason = p["reason"].as_str().map(str::to_owned);
        let mut choices = vec![Allow, Deny, OpenTerminal];
        let (mode, prompt) = match method {
            "item/commandExecution/requestApproval" => {
                let command = p["command"].as_str().unwrap_or("");
                if command.is_empty()
                    || p["networkApprovalContext"].is_object()
                    || p["kind"].as_str().is_some_and(|v| v != "command")
                {
                    choices = vec![Deny, OpenTerminal];
                }
                (
                    AnswerMode::Decision,
                    PromptKind::Command {
                        command: plain(command).into(),
                        cwd: p["cwd"].as_str().unwrap_or("").into(),
                        reason,
                    },
                )
            }
            "item/fileChange/requestApproval" => {
                if paths.is_empty() || p["grantRoot"].is_string() {
                    choices = vec![Deny, OpenTerminal];
                }
                (
                    AnswerMode::Decision,
                    PromptKind::FileChange { paths, reason },
                )
            }
            "item/permissions/requestApproval" => {
                let permissions = p["permissions"].clone();
                let summary = format!(
                    "{} {}",
                    reason.as_deref().unwrap_or("Requested permissions"),
                    permissions
                );
                // A compact approval must not grant an entire profile for a worker's turn.
                if worker {
                    choices = vec![Deny, OpenTerminal];
                }
                (
                    AnswerMode::Permissions((!worker).then_some(permissions)),
                    PromptKind::Permissions { summary },
                )
            }
            "item/tool/requestUserInput" => {
                let q = &p["questions"][0];
                choices = vec![OpenTerminal];
                let mode = if p["questions"].as_array()?.len() == 1 && q["isSecret"] != true {
                    choices.insert(0, Answer);
                    AnswerMode::Question(q["id"].as_str()?.into())
                } else {
                    AnswerMode::Terminal
                };
                let options = q["options"]
                    .as_array()
                    .into_iter()
                    .flatten()
                    .filter_map(|o| o["label"].as_str().map(str::to_owned))
                    .collect();
                (
                    mode,
                    PromptKind::Question {
                        text: q["question"].as_str()?.into(),
                        options,
                    },
                )
            }
            "mcpServer/elicitation/request" => {
                choices = vec![OpenTerminal];
                (
                    AnswerMode::Terminal,
                    PromptKind::Tool {
                        tool: p["serverName"].as_str()?.into(),
                        input_preview: p["message"].as_str()?.into(),
                    },
                )
            }
            _ => return None,
        };
        Some((
            Self {
                id: id.clone(),
                mode,
            },
            prompt,
            choices,
        ))
    }

    pub fn answer(&self, answer: &PromptAnswer) -> Result<Value> {
        use PromptAnswer::*;
        let result = match (&self.mode, answer) {
            (AnswerMode::Decision, Allow) => json!({"decision":"accept"}),
            (AnswerMode::Decision, Deny { .. }) => json!({"decision":"decline"}),
            (AnswerMode::Permissions(Some(value)), Allow) => {
                json!({"permissions":value,"scope":"turn"})
            }
            (AnswerMode::Permissions(_), Deny { .. }) => json!({"permissions":{},"scope":"turn"}),
            (AnswerMode::Question(id), Answer { text }) => {
                json!({"answers":{(id):{"answers":[text]}}})
            }
            _ => {
                return Err(error(
                    Code::InvalidRequest,
                    "Answer this request in the terminal",
                ))
            }
        };
        Ok(json!({"id":self.id,"result":result}))
    }
}
