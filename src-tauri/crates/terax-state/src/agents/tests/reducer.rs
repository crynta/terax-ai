use super::*;
use terax_control_protocol::hook::{AgentName, HookFacts, SubagentInfo, Suggestion};

use AgentState as State;
use HookKind as Hook;
use SignalKind as Signal;
use WaitingReason as Reason;

const PTY: u32 = 4;

#[derive(Default)]
struct Run {
    entry: Option<Agent>,
    at: u64,
}

impl Run {
    fn agent(&self) -> &Agent {
        self.entry.as_ref().expect("agent missing")
    }

    fn event(&mut self, kind: Hook, configure: impl FnOnce(&mut HookFacts)) -> AgentEvent {
        self.at += 10;
        let mut facts = HookFacts::new(kind);
        configure(&mut facts);
        AgentEvent {
            pane_id: 2,
            pty_id: PTY,
            agent: AgentName::Claude,
            facts,
            at: self.at,
        }
    }

    fn hook_with(&mut self, kind: Hook, configure: impl FnOnce(&mut HookFacts)) -> bool {
        let event = self.event(kind, configure);
        reduce_agent(&mut self.entry, ModelEvent::Hook(&event))
    }

    fn hook(&mut self, kind: Hook) -> bool {
        self.hook_with(kind, |_| {})
    }

    fn signal(&mut self, kind: Signal, agent: Option<&str>) -> bool {
        self.at += 10;
        reduce_agent(
            &mut self.entry,
            ModelEvent::Signal {
                id: PTY,
                kind,
                agent,
                at: self.at,
            },
        )
    }

    fn tool(&mut self, kind: Hook, name: &str, input: &str, id: Option<&str>) {
        self.hook_with(kind, |facts| {
            facts.tool = Some(ToolInfo {
                name: name.into(),
                input_preview: input.into(),
                id: id.map(str::to_owned),
                ..ToolInfo::default()
            });
        });
    }

    fn permission(&mut self, id: Option<&str>, input: &str, message: Option<&str>) {
        self.hook_with(Hook::PermissionRequest, |facts| {
            facts.message = message.map(str::to_owned);
            facts.permission = Some(PermissionInfo {
                request_id: id.map(str::to_owned),
                tool: "Bash".into(),
                input_preview: input.into(),
                suggestions: vec![Suggestion {
                    label: "Always allow Bash(npm test)".into(),
                }],
                outcome: None,
            });
        });
    }

    fn resolve(&mut self, id: Option<&str>, outcome: Option<&str>) {
        self.hook_with(Hook::PermissionResolved, |facts| {
            facts.permission = Some(PermissionInfo {
                request_id: id.map(str::to_owned),
                outcome: outcome.map(str::to_owned),
                ..PermissionInfo::default()
            });
        });
    }

    fn notify(&mut self, kind: Option<&str>, message: &str) {
        self.hook_with(Hook::Notification, |facts| {
            facts.notification_type = kind.map(str::to_owned);
            facts.message = Some(message.into());
        });
    }

    fn subagent(&mut self, kind: Hook, id: &str, agent_type: &str, message: Option<&str>) {
        self.hook_with(kind, |facts| {
            facts.message = message.map(str::to_owned);
            facts.subagent = Some(SubagentInfo {
                id: id.into(),
                agent_type: agent_type.into(),
                name: None,
                state: if kind == Hook::SubagentStart {
                    terax_control_protocol::hook::SubagentState::Running
                } else {
                    terax_control_protocol::hook::SubagentState::Done
                },
            });
        });
    }
}

fn working() -> Run {
    let mut run = Run::default();
    run.hook(Hook::Prompt);
    run
}

impl Run {
    fn claude(&mut self, event: &str, mut payload: serde_json::Value) {
        use terax_control_protocol::hook::{normalize, trim_payload, MAX_PAYLOAD_BYTES};
        payload["hook_event_name"] = event.into();
        if payload["session_id"].is_null() {
            payload["session_id"] = "fixture".into();
        }
        let trimmed = trim_payload(&payload, MAX_PAYLOAD_BYTES);
        let facts = normalize(AgentName::Claude, event, &trimmed).unwrap();
        self.hook_with(facts.kind, |f| *f = facts);
    }
}

#[test]
fn background_helper_survives_parent_stop_without_changing_the_answer() {
    use serde_json::json;
    let mut run = Run::default();
    let helper = json!({"agent_id":"a", "agent_type":"general-purpose"});
    let running = json!({"type":"subagent","id":"a","status":"running",
        "description":"Count files","agent_type":"general-purpose"});
    run.claude("UserPromptSubmit", json!({"prompt":"go"}));
    run.claude("SubagentStart", helper.clone());
    let started = run.at;
    run.claude(
        "PostToolUse",
        json!({"tool_name":"Agent",
        "tool_input":{"description":"Count files","prompt":"PRIVATE"},
        "tool_response":{"agentId":"a","prompt":"PRIVATE"}}),
    );
    assert_eq!(
        run.agent().subagents["a"].name.as_deref(),
        Some("Count files")
    );
    run.claude(
        "Stop",
        json!({"last_assistant_message":"STARTED","background_tasks":[running]}),
    );
    assert_eq!(run.agent().subagents["a"].started_at, started);
    let parent = run.agent().clone();
    run.claude(
        "SubagentStop",
        json!({"agent_id":"a","agent_type":"general-purpose",
        "last_assistant_message":"PRIVATE", "background_tasks":[running],"cwd":"/helper"}),
    );
    assert_eq!(run.agent().subagents["a"].state, SubagentState::Done);
    assert_eq!(run.agent().state, State::Done);
    let mut after = run.agent().clone();
    after.subagents = parent.subagents.clone();
    assert_eq!(after, parent);
    assert!(!serde_json::to_string(run.agent())
        .unwrap()
        .contains("PRIVATE"));
    run.claude(
        "UserPromptSubmit",
        json!({"prompt":"<task-notification>completed</task-notification>"}),
    );
    assert!(run.agent().subagents.is_empty());
    run.claude("Stop", json!({"background_tasks":[]}));
    assert_eq!(run.agent().turn, 2);
}

#[test]
fn stop_snapshot_and_new_prompt_keep_only_running_helpers() {
    use serde_json::json;
    let mut run = Run::default();
    run.claude("UserPromptSubmit", json!({}));
    run.claude("SubagentStart", json!({"agent_id":"foreground"}));
    let tasks = json!({"background_tasks":[
        {"type":"subagent","status":"running","id":"one","description":"  First  "},
        {"type":"subagent","status":"running","id":"two","agent_type":"Explore"},
        {"type":"subagent","status":"completed","id":"foreground"},
        {"type":"bash","status":"running","id":"shell"}]});
    run.claude("Stop", tasks.clone());
    assert_eq!(run.agent().subagents.len(), 2);
    assert_eq!(run.agent().subagents["one"].name.as_deref(), Some("First"));
    run.claude("SubagentStop", json!({"agent_id":"one"}));
    run.claude("UserPromptSubmit", json!({}));
    assert_eq!(run.agent().subagents.len(), 1);
    assert_eq!(run.agent().subagents["two"].agent_type, "Explore");
    run.claude("SessionStart", json!({"source":"compact"}));
    assert_eq!(run.agent().subagents.len(), 1);
    for (event, payload) in [
        ("Interrupt", json!({"reason":"stop"})),
        ("Stop", json!({})),
        ("Stop", json!({"background_tasks":[]})),
        ("SessionStart", json!({"source":"startup"})),
        ("SessionEnd", json!({})),
    ] {
        run.claude(event, payload);
        assert!(run.agent().subagents.is_empty(), "{event}");
        run.claude("Stop", tasks.clone());
        assert_eq!(run.agent().subagents.len(), 2);
    }
}

#[test]
fn late_names_and_starts_never_resurrect_a_finished_helper_or_cross_sessions() {
    use serde_json::json;
    let mut run = Run::default();
    run.claude("UserPromptSubmit", json!({}));
    let name = json!({"tool_name":"Agent", "tool_response":{"agentId":"a"},
        "tool_input":{"description":"A"}, "cwd":"/elsewhere"});
    let helper = json!({"agent_id":"a","agent_type":"Explore"});
    run.claude("PostToolUse", name.clone());
    assert!(run.agent().subagents.is_empty());
    run.claude("SubagentStart", helper.clone());
    run.claude("SubagentStop", helper.clone());
    run.claude("PostToolUse", name.clone());
    run.claude("SubagentStart", helper.clone());
    assert_eq!(run.agent().subagents["a"].state, SubagentState::Done);
    assert_eq!(run.agent().state, State::Working);
    run.claude("Stop", json!({"background_tasks":[]}));
    run.claude("PostToolUse", name);
    assert!(run.agent().subagents.is_empty());
    run.claude(
        "SessionStart",
        json!({"session_id":"other","source":"startup"}),
    );
    run.claude("UserPromptSubmit", json!({"session_id":"other"}));
    let other = run.agent().clone();
    run.claude("SubagentStart", helper);
    assert_eq!(run.agent(), &other);
}

fn pending() -> Run {
    let mut run = working();
    run.permission(Some("d-1"), "npm test", None);
    run
}

fn pending_ids(run: &Run) -> Vec<Option<&str>> {
    run.agent()
        .pending_permissions
        .iter()
        .map(|p| p.request_id.as_deref())
        .collect()
}

#[test]
fn hook_turn_lifecycle() {
    let mut run = Run::default();
    run.hook_with(Hook::SessionStart, |facts| {
        facts.session_id = Some("s-1".into());
        facts.transcript_path = Some("/t.jsonl".into());
        facts.cwd = Some("/repo".into());
        facts.reason = Some("startup".into());
    });
    let agent = run.agent();
    assert_eq!(agent.state, State::Idle);
    assert_eq!(agent.session_id.as_deref(), Some("s-1"));
    assert_eq!(agent.transcript_path.as_deref(), Some("/t.jsonl"));
    assert_eq!(agent.cwd.as_deref(), Some("/repo"));
    assert_eq!(agent.turn, 0);
    assert_eq!(agent.pane_id, Some(2));
    assert_eq!(agent.provenance, Provenance::Hook);
    assert_eq!(agent.attention_since, None);

    run.hook_with(Hook::Prompt, |facts| facts.message = Some("fix it".into()));
    assert_eq!(run.agent().state, State::Working);
    assert_eq!(run.agent().turn, 1);
    assert_eq!(run.agent().last_prompt.as_deref(), Some("fix it"));

    run.tool(Hook::ToolStart, "Bash", "ls", None);
    let tool = run.agent().current_tool.as_ref().unwrap();
    assert_eq!(tool.name, "Bash");
    assert_eq!(tool.input_preview, "ls");
    run.tool(Hook::ToolEnd, "Bash", "ls", None);
    assert_eq!(run.agent().current_tool, None);
    assert_eq!(run.agent().state, State::Working);

    run.hook_with(Hook::Stop, |facts| facts.message = Some("All done".into()));
    assert_eq!(run.agent().state, State::Done);
    assert_eq!(run.agent().last_message.as_deref(), Some("All done"));
    assert_eq!(run.agent().current_tool, None);
    assert_eq!(run.agent().attention_since, Some(run.at));
    run.hook(Hook::Prompt);
    assert_eq!(run.agent().attention_since, None);
    assert_eq!(run.agent().turn, 2);
}

#[test]
fn counts_turns_and_resets_on_new_session() {
    let mut run = Run::default();
    run.hook_with(Hook::SessionStart, |facts| {
        facts.reason = Some("startup".into())
    });
    for kind in [
        Hook::Prompt,
        Hook::Stop,
        Hook::Prompt,
        Hook::Stop,
        Hook::Prompt,
    ] {
        run.hook(kind);
    }
    assert_eq!(run.agent().turn, 3);
    run.hook_with(Hook::SessionStart, |facts| {
        facts.reason = Some("clear".into());
        facts.session_id = Some("s-2".into());
    });
    assert_eq!(run.agent().turn, 0);
    assert_eq!(run.agent().state, State::Idle);
    assert_eq!(run.agent().session_id.as_deref(), Some("s-2"));
}

#[test]
fn compaction_preserves_the_run_and_missing_metadata_preserves_session_id() {
    let mut run = working();
    run.hook_with(Hook::SessionStart, |facts| {
        facts.reason = Some("compact".into());
        facts.session_id = Some("s-9".into());
    });
    assert_eq!(run.agent().state, State::Working);
    assert_eq!(run.agent().turn, 1);
    assert_eq!(run.agent().session_id.as_deref(), Some("s-9"));
    run.hook(Hook::Prompt);
    assert_eq!(run.agent().session_id.as_deref(), Some("s-9"));
    run.hook_with(Hook::Stop, |facts| facts.session_id = Some("s-9".into()));
    assert_eq!(run.agent().session_id.as_deref(), Some("s-9"));
}

#[test]
fn interrupt_aborted_stop_and_session_end_are_idle() {
    for (kind, reason) in [
        (Hook::Interrupt, None),
        (Hook::Stop, Some("aborted")),
        (Hook::SessionEnd, Some("other")),
    ] {
        let mut run = working();
        run.hook_with(kind, |facts| facts.reason = reason.map(str::to_owned));
        assert_eq!(run.agent().state, State::Idle, "{kind:?}");
        assert_eq!(run.agent().attention_since, None, "{kind:?}");
    }
}

#[test]
fn failures_raise_attention_until_the_next_prompt() {
    let mut run = working();
    run.hook_with(Hook::StopFailure, |facts| {
        facts.reason = Some("rate_limit".into());
        facts.message = Some("Rate limited".into());
    });
    assert_eq!(run.agent().state, State::Error);
    assert_eq!(run.agent().waiting_reason, Some(Reason::Error));
    assert_eq!(run.agent().last_message.as_deref(), Some("Rate limited"));
    run.hook(Hook::Prompt);
    assert_eq!(run.agent().state, State::Working);
}

#[test]
fn approval_carries_details_and_resumes_work_after_allow() {
    let mut run = working();
    run.permission(Some("d-1"), "npm test", Some("Run tests"));
    let agent = run.agent();
    assert_eq!(agent.state, State::NeedsApproval);
    assert_eq!(agent.waiting_reason, Some(Reason::Permission));
    assert_eq!(agent.last_message.as_deref(), Some("Run tests"));
    assert_eq!(agent.attention_since, Some(run.at));
    let request = &agent.pending_permissions[0];
    assert_eq!(request.request_id.as_deref(), Some("d-1"));
    assert_eq!(request.tool, "Bash");
    assert_eq!(request.input_preview, "npm test");
    assert_eq!(request.suggestions[0].label, "Always allow Bash(npm test)");
    run.resolve(Some("d-1"), Some("allow"));
    assert_eq!(run.agent().state, State::Working);
    assert!(run.agent().pending_permissions.is_empty());
    assert_eq!(run.agent().attention_since, None);
}

#[test]
fn approval_resolution_depends_on_outcome() {
    for (outcome, state) in [
        ("allow", State::Working),
        ("deny", State::Working),
        ("ask", State::NeedsApproval),
        ("timeout", State::NeedsApproval),
        ("agent-gone", State::Working),
        ("pane-closed", State::NeedsApproval),
        ("ui-gone", State::NeedsApproval),
    ] {
        let mut run = pending();
        run.resolve(Some("d-1"), Some(outcome));
        assert_eq!(run.agent().state, state, "{outcome}");
        assert!(run.agent().pending_permissions.is_empty(), "{outcome}");
    }
}

#[test]
fn resolution_ignores_other_requests_and_records_unanswerable_requests() {
    let mut run = pending();
    run.resolve(Some("d-0"), Some("allow"));
    assert_eq!(pending_ids(&run), [Some("d-1")]);
    assert_eq!(run.agent().state, State::NeedsApproval);
    let mut run = working();
    run.permission(None, "npm test", None);
    assert_eq!(pending_ids(&run), [None]);
}

#[test]
fn matching_tool_end_resumes_work_after_approval() {
    let mut run = working();
    run.permission(None, "npm test", None);
    run.tool(Hook::ToolEnd, "Bash", "npm test", None);
    assert_eq!(run.agent().state, State::Working);
    assert!(run.agent().pending_permissions.is_empty());
}

#[test]
fn a_stale_tool_end_cannot_answer_a_later_request_with_the_same_input() {
    let mut run = working();
    let mut end = run.event(Hook::ToolEnd, |facts| {
        facts.tool = Some(ToolInfo {
            name: "Bash".into(),
            input_preview: "npm test".into(),
            ..ToolInfo::default()
        });
    });
    run.permission(None, "npm test", None);
    for at in [end.at, run.at] {
        end.at = at;
        reduce_agent(&mut run.entry, ModelEvent::Hook(&end));
        assert_eq!(pending_ids(&run), [None]);
        assert_eq!(run.agent().state, State::NeedsApproval);
    }
    run.tool(Hook::ToolEnd, "Bash", "npm test", None);
    assert_eq!(run.agent().state, State::Working);
}

#[test]
fn trailing_tool_start_and_unrelated_tool_traffic_preserve_approval() {
    let mut run = pending();
    let since = run.agent().attention_since;
    run.tool(Hook::ToolStart, "Bash", "npm test", Some("t-1"));
    assert_eq!(run.agent().state, State::NeedsApproval);
    assert_eq!(run.agent().waiting_reason, Some(Reason::Permission));
    assert_eq!(pending_ids(&run), [Some("d-1")]);
    assert_eq!(run.agent().attention_since, since);
    run.tool(Hook::ToolStart, "Read", "/a.ts", Some("t-2"));
    run.tool(Hook::ToolEnd, "Read", "/a.ts", Some("t-2"));
    run.tool(Hook::ToolEnd, "Bash", "ls", None);
    assert_eq!(run.agent().state, State::NeedsApproval);
    assert_eq!(run.agent().pending_permissions[0].tool, "Bash");
    run.tool(Hook::ToolEnd, "Bash", "npm test", Some("t-1"));
    assert_eq!(pending_ids(&run), [Some("d-1")]);
    assert_eq!(run.agent().attention_since, since);
    run.resolve(Some("d-1"), Some("allow"));
    assert_eq!(run.agent().state, State::Working);
    assert!(run.agent().pending_permissions.is_empty());
    assert_eq!(run.agent().attention_since, None);
    assert!(run.agent().running_tools.is_empty());
}

#[test]
fn tools_resume_work_from_an_idle_prompt() {
    for (name, input) in [("Read", "/a.ts"), ("Read", "a")] {
        let mut run = working();
        run.notify(Some("idle_prompt"), "Waiting");
        run.tool(Hook::ToolStart, name, input, Some("t-2"));
        assert_eq!(run.agent().state, State::Working);
    }
}

fn current_tool_id(run: &Run) -> Option<&str> {
    run.agent()
        .current_tool
        .as_ref()
        .and_then(|tool| tool.id.as_deref())
}

#[test]
fn parallel_tools_track_distinct_ids_and_end_the_right_call() {
    let mut run = working();
    run.tool(Hook::ToolStart, "Bash", "npm test", Some("t-1"));
    run.tool(Hook::ToolStart, "Read", "/a.ts", Some("t-2"));
    assert_eq!(
        run.agent()
            .running_tools
            .keys()
            .map(String::as_str)
            .collect::<Vec<_>>(),
        ["t-1", "t-2"]
    );
    assert_eq!(current_tool_id(&run), Some("t-2"));
    run.tool(Hook::ToolEnd, "Read", "/a.ts", Some("t-2"));
    assert_eq!(current_tool_id(&run), Some("t-1"));
    run.tool(Hook::ToolEnd, "Bash", "npm test", Some("t-1"));
    assert!(run.agent().current_tool.is_none());
    assert!(run.agent().running_tools.is_empty());
}

#[test]
fn tool_end_matches_by_call_when_id_is_missing() {
    for (start, end) in [(None, Some("t-9")), (Some("t-9"), None)] {
        let mut run = working();
        run.tool(Hook::ToolStart, "Bash", "make", start);
        assert_eq!(run.agent().running_tools.len(), 1);
        run.tool(Hook::ToolEnd, "Bash", "make", end);
        assert!(run.agent().running_tools.is_empty());
    }
}

#[test]
fn same_tool_input_with_distinct_ids_does_not_match() {
    let mut run = working();
    run.tool(Hook::ToolStart, "Bash", "npm test", Some("t-1"));
    run.tool(Hook::ToolEnd, "Bash", "npm test", Some("t-2"));
    assert_eq!(
        run.agent()
            .running_tools
            .keys()
            .map(String::as_str)
            .collect::<Vec<_>>(),
        ["t-1"]
    );
    run.tool(Hook::ToolEnd, "Bash", "npm test", Some("t-1"));
    assert!(run.agent().running_tools.is_empty());
}

#[test]
fn turn_end_clears_tools_and_late_tool_events_do_not_revive_it() {
    let mut run = working();
    run.tool(Hook::ToolStart, "Bash", "npm test", Some("t-1"));
    run.hook(Hook::Stop);
    assert!(run.agent().running_tools.is_empty());
    assert_eq!(run.agent().current_tool, None);
    run.tool(Hook::ToolStart, "Bash", "late", None);
    assert_eq!(run.agent().state, State::Done);
    assert_eq!(run.agent().current_tool, None);
    run.hook(Hook::ToolEnd);
    assert_eq!(run.agent().state, State::Done);
}

#[test]
fn notifications_have_the_same_states_and_waiting_reasons() {
    for (kind, reason) in [
        (Some("permission_prompt"), Some(Reason::Permission)),
        (Some("ToolPermission"), Some(Reason::Permission)),
        (Some("idle_prompt"), Some(Reason::Idle)),
        (Some("elicitation_dialog"), Some(Reason::Elicitation)),
        (Some("elicitation_url_dialog"), Some(Reason::Elicitation)),
        (Some("agent_needs_input"), Some(Reason::Input)),
        (None, Some(Reason::Attention)),
        (Some("something_new"), Some(Reason::Attention)),
        (Some("auth_success"), None),
        (Some("elicitation_complete"), None),
        (Some("elicitation_response"), None),
        (Some("agent_completed"), None),
        (Some("quota_auto_resume_fired"), None),
        (Some("quota_auto_resume_stale"), None),
        (Some("quota_auto_resume_disabled"), None),
        (Some("plugin_notification"), None),
    ] {
        let mut run = working();
        run.notify(kind, "Waiting for your input");
        let state = match reason {
            None => State::Working,
            Some(Reason::Permission) => State::NeedsApproval,
            Some(Reason::Idle) => State::Idle,
            _ => State::NeedsInput,
        };
        assert_eq!(run.agent().state, state, "{kind:?}");
        assert_eq!(run.agent().waiting_reason, reason, "{kind:?}");
        assert_eq!(
            run.agent().last_message.as_deref(),
            Some("Waiting for your input")
        );
        assert_eq!(
            notification_effect(kind).map(|effect| effect.reason),
            reason
        );
    }
}

#[test]
fn idle_notifications_keep_finished_and_approval_states() {
    let mut done = working();
    done.hook(Hook::Stop);
    done.notify(Some("idle_prompt"), "Waiting");
    assert_eq!(done.agent().state, State::Done);

    let mut run = pending();
    for kind in ["idle_prompt", "permission_prompt"] {
        run.notify(Some(kind), "Waiting");
        assert_eq!(run.agent().state, State::NeedsApproval);
    }
}

#[test]
fn continued_attention_preserves_when_it_began() {
    let mut run = working();
    run.notify(Some("agent_needs_input"), "Waiting");
    let since = run.agent().attention_since;
    let state_since = run.agent().state_since;
    run.notify(Some("agent_needs_input"), "Still waiting");
    assert_eq!(run.agent().state_since, state_since);
    run.permission(None, "npm test", None);
    assert_eq!(run.agent().attention_since, since);
    assert_eq!(run.agent().state_since, run.at);
    assert_eq!(run.agent().updated_at, run.at);
}

#[test]
fn prompts_drop_only_finished_helpers_and_allow_stop_without_start() {
    let mut run = working();
    run.subagent(Hook::SubagentStart, "a1", "reviewer", None);
    let started_at = run.at;
    run.subagent(Hook::SubagentStart, "a2", "explorer", None);
    run.subagent(Hook::SubagentStop, "a1", "reviewer", Some("No issues"));
    let entries = &run.agent().subagents;
    assert_eq!(entries.len(), 2);
    assert_eq!(entries["a1"].state, SubagentState::Done);
    assert_eq!(entries["a1"].name, None);
    assert_eq!(entries["a1"].started_at, started_at);
    assert_eq!(entries["a1"].ended_at, Some(run.at));
    assert_eq!(entries["a2"].state, SubagentState::Running);
    assert_eq!(entries["a2"].ended_at, None);
    run.hook(Hook::Prompt);
    assert_eq!(run.agent().subagents.len(), 1);
    assert!(run.agent().subagents.contains_key("a2"));
    run.subagent(Hook::SubagentStop, "z", "x", None);
    assert_eq!(run.agent().subagents["z"].state, SubagentState::Done);
}

#[test]
fn process_start_and_osc_transitions() {
    for (kind, state) in [
        (Signal::Working, State::Working),
        (Signal::Attention, State::NeedsInput),
        (Signal::Finished, State::Done),
    ] {
        let mut run = Run::default();
        assert!(run.signal(Signal::Started, Some("codex")));
        assert_eq!(run.agent().agent, "codex");
        assert_eq!(run.agent().state, State::Starting);
        assert_eq!(run.agent().provenance, Provenance::Process);
        assert_eq!(run.agent().pane_id, None);
        assert!(run.signal(kind, None));
        assert_eq!(run.agent().state, state);
        assert_eq!(run.agent().provenance, Provenance::Osc);
    }
}

#[test]
fn hints_without_start_are_ignored_and_provenance_only_strengthens() {
    let mut run = Run::default();
    for kind in [Signal::Working, Signal::Finished] {
        assert!(!run.signal(kind, None));
        assert!(run.entry.is_none());
    }
    run.signal(Signal::Started, Some("claude"));
    assert_eq!(run.agent().provenance, Provenance::Process);
    run.signal(Signal::Working, None);
    assert_eq!(run.agent().provenance, Provenance::Osc);
    run.hook(Hook::Prompt);
    for kind in [Signal::Working, Signal::Finished, Signal::Attention] {
        assert!(!run.signal(kind, None));
        assert_eq!(run.agent().state, State::Working);
        assert_eq!(run.agent().provenance, Provenance::Hook);
    }
}

#[test]
fn exit_retains_agent_but_clears_attention_and_starts_fresh_on_next_process() {
    let mut run = pending();
    run.hook(Hook::Prompt);
    run.permission(Some("d-1"), "npm test", None);
    assert!(run.signal(Signal::Exited, None));
    assert_eq!(run.agent().state, State::Exited);
    assert_eq!(run.agent().attention_since, None);
    assert!(run.agent().pending_permissions.is_empty());
    assert_eq!(run.agent().current_tool, None);
    let exited = run.agent().clone();
    assert!(!run.signal(Signal::Exited, None));
    assert_eq!(run.agent(), &exited);
    run.signal(Signal::Started, Some("codex"));
    assert_eq!(run.agent().agent, "codex");
    assert_eq!(run.agent().state, State::Starting);
    assert_eq!(run.agent().turn, 0);
    assert_eq!(run.agent().provenance, Provenance::Process);
}

#[test]
fn only_hooks_that_prove_a_run_create_or_revive_an_agent() {
    let mut run = Run::default();
    for kind in [Hook::ToolStart, Hook::ToolEnd, Hook::SessionEnd] {
        assert!(!run.hook(kind));
        assert!(run.entry.is_none());
    }
    run.hook(Hook::Prompt);
    run.signal(Signal::Exited, None);
    for kind in [Hook::ToolEnd, Hook::SessionEnd, Hook::Notification] {
        assert!(!run.hook(kind));
        assert_eq!(run.agent().state, State::Exited);
    }
    assert!(run.hook(Hook::SessionStart));
    assert_eq!(run.agent().state, State::Idle);
    assert_eq!(run.agent().turn, 0);

    let mut run = Run::default();
    assert!(run.hook(Hook::Notification));
    assert_eq!(run.agent().state, State::NeedsInput);
}

#[test]
fn process_start_can_name_an_unknown_agent() {
    let mut run = Run::default();
    run.signal(Signal::Started, None);
    run.signal(Signal::Started, Some("gemini"));
    assert_eq!(run.agent().agent, "gemini");
    assert!(!run.signal(Signal::Started, Some("codex")));
    assert_eq!(run.agent().agent, "gemini");
}

#[test]
fn pty_entries_are_independent_and_ignored_events_do_not_mutate_them() {
    let mut run = working();
    let mut other = None;
    let mut other_event = run.event(Hook::Prompt, |_| {});
    other_event.pane_id = 9;
    other_event.pty_id = 77;
    other_event.agent = AgentName::Codex;
    reduce_agent(&mut other, ModelEvent::Hook(&other_event));
    let before = other.clone();
    run.hook(Hook::Stop);
    assert_eq!(run.agent().state, State::Done);
    assert_eq!(other, before);
    assert_eq!(other.as_ref().unwrap().state, State::Working);
    assert_eq!(other.as_ref().unwrap().agent, "codex");

    assert!(reduce_agent(&mut run.entry, ModelEvent::Remove));
    assert!(run.entry.is_none());
    assert!(!reduce_agent(&mut run.entry, ModelEvent::Remove));
    assert_eq!(other, before);
}

#[test]
fn reducing_a_copy_leaves_the_previous_snapshot_unchanged() {
    let mut run = working();
    let snapshot = run.entry.clone();
    let before = serde_json::to_string(&snapshot).unwrap();
    run.permission(None, "npm test", None);
    run.hook(Hook::Stop);
    run.signal(Signal::Exited, None);
    assert_eq!(serde_json::to_string(&snapshot).unwrap(), before);
}

fn two_pending() -> Run {
    let mut run = pending();
    run.permission(Some("d-2"), "npm run lint", None);
    run
}

#[test]
fn parallel_approvals_stay_blocked_until_all_requests_are_answered() {
    let mut run = two_pending();
    assert_eq!(run.agent().state, State::NeedsApproval);
    assert_eq!(pending_ids(&run), [Some("d-1"), Some("d-2")]);
    run.resolve(Some("d-1"), Some("allow"));
    assert_eq!(run.agent().state, State::NeedsApproval);
    assert_eq!(pending_ids(&run), [Some("d-2")]);
    run.resolve(Some("d-2"), Some("deny"));
    assert_eq!(run.agent().state, State::Working);
    assert!(run.agent().pending_permissions.is_empty());
}

#[test]
fn tool_end_does_not_clear_a_broker_request_for_the_same_tool_and_input() {
    let mut run = working();
    run.tool(
        Hook::ToolStart,
        "Bash",
        "npm test",
        Some("already-authorized"),
    );
    run.permission(Some("d-1"), "npm test", None);
    run.tool(
        Hook::ToolEnd,
        "Bash",
        "npm test",
        Some("already-authorized"),
    );
    assert!(run.agent().running_tools.is_empty());
    assert_eq!(run.agent().state, State::NeedsApproval);
    assert_eq!(pending_ids(&run), [Some("d-1")]);
    run.resolve(Some("d-1"), Some("allow"));
    assert_eq!(run.agent().state, State::Working);
}

#[test]
fn repeated_request_replaces_entry_and_unknown_resolutions_do_not_remove_it() {
    let mut run = two_pending();
    run.permission(Some("d-1"), "npm test", None);
    assert_eq!(pending_ids(&run), [Some("d-2"), Some("d-1")]);
    run.resolve(Some("d-9"), Some("allow"));
    assert_eq!(pending_ids(&run), [Some("d-2"), Some("d-1")]);
    run.resolve(None, None);
    assert_eq!(pending_ids(&run), [Some("d-2"), Some("d-1")]);
}

#[test]
fn bounds_keep_newest_tools_approvals_and_subagents() {
    let mut run = working();
    for index in 0..200 {
        run.tool(
            Hook::ToolStart,
            "Bash",
            &format!("cmd {index}"),
            Some(&format!("t-{index}")),
        );
    }
    let tools = &run.agent().running_tools;
    assert_eq!(tools.len(), 64);
    assert!(tools.contains_key("t-199"));
    assert!(!tools.contains_key("t-0"));
    assert_eq!(current_tool_id(&run), Some("t-199"));

    for index in 0..20 {
        run.permission(Some(&format!("d-{index}")), "npm test", None);
    }
    for index in 0..100 {
        run.subagent(Hook::SubagentStart, &format!("a-{index}"), "x", None);
    }
    let agent = run.agent();
    assert_eq!(agent.pending_permissions.len(), 8);
    assert_eq!(pending_ids(&run).last(), Some(&Some("d-19")));
    assert_eq!(agent.subagents.len(), 64);
    assert!(agent.subagents.contains_key("a-99"));
    assert!(!agent.subagents.contains_key("a-0"));
}

fn agent(pty_id: u32, state: AgentState, since: Option<u64>) -> Agent {
    let mut agent = Agent::new(pty_id, Some(pty_id), "claude", Provenance::Hook, state, 0);
    agent.attention_since = since;
    agent.updated_at = since.unwrap_or_default();
    agent
}

fn queue_ids(agents: &[Agent], include_done: bool) -> Vec<u32> {
    attention_order(agents, include_done)
        .into_iter()
        .map(|agent| agent.pty_id)
        .collect()
}

#[test]
fn attention_orders_oldest_first_and_may_exclude_done() {
    let agents = [
        agent(1, State::Working, None),
        agent(2, State::NeedsInput, Some(300)),
        agent(3, State::NeedsApproval, Some(100)),
        agent(4, State::Done, Some(200)),
        agent(5, State::Error, Some(50)),
        agent(6, State::Idle, None),
        agent(7, State::Exited, None),
        agent(8, State::Starting, None),
    ];
    assert_eq!(queue_ids(&agents, true), [5, 3, 4, 2]);
    assert_eq!(queue_ids(&agents, false), [5, 3, 2]);
    assert!(queue_ids(&[], true).is_empty());
    assert!(queue_ids(&agents[..1], true).is_empty());
}

#[test]
fn attention_breaks_ties_by_urgency_then_pty_and_falls_back_to_update_time() {
    let mut agents = [
        agent(9, State::Done, Some(100)),
        agent(5, State::NeedsInput, Some(100)),
        agent(7, State::NeedsApproval, Some(100)),
        agent(3, State::NeedsApproval, Some(100)),
    ];
    assert_eq!(queue_ids(&agents, true), [3, 7, 5, 9]);

    agents[0].attention_since = None;
    agents[0].updated_at = 50;
    assert_eq!(queue_ids(&agents, true), [9, 3, 7, 5]);
}

#[test]
fn next_attention_starts_at_oldest_and_cycles() {
    let agents = [
        agent(1, State::NeedsInput, Some(10)),
        agent(2, State::NeedsApproval, Some(20)),
        agent(3, State::Done, Some(30)),
    ];
    for (current, next) in [
        (None, 1),
        (Some(1), 2),
        (Some(2), 3),
        (Some(3), 1),
        (Some(99), 1),
    ] {
        assert_eq!(
            next_attention_agent(&agents, current, true).map(|agent| agent.pty_id),
            Some(next)
        );
    }
    assert_eq!(next_attention_agent([], Some(1), true), None);
}

#[test]
fn attention_helper_covers_each_state_and_counts_subagents() {
    for (state, expected) in [
        (State::Starting, false),
        (State::Working, false),
        (State::NeedsInput, true),
        (State::NeedsApproval, true),
        (State::Done, true),
        (State::Error, true),
        (State::Idle, false),
        (State::Exited, false),
    ] {
        assert_eq!(state.needs_attention(), expected, "{state:?}");
    }
    let mut run = working();
    assert_eq!(subagent_counts(run.agent()), SubagentCounts::default());
    run.subagent(Hook::SubagentStart, "a", "x", None);
    run.subagent(Hook::SubagentStop, "b", "x", None);
    assert_eq!(
        subagent_counts(run.agent()),
        SubagentCounts {
            running: 1,
            done: 1,
            total: 2
        }
    );
}

#[test]
fn a_new_provider_session_drops_metadata_from_the_previous_session() {
    let mut run = working();
    run.hook_with(Hook::Stop, |facts| {
        facts.session_id = Some("old".into());
        facts.message = Some("old result".into());
        facts.transcript_path = Some("/old/transcript".into());
        facts.cwd = Some("/old".into());
    });
    run.hook_with(Hook::SessionStart, |facts| {
        facts.session_id = Some("new".into());
    });
    let agent = run.agent();
    assert_eq!(agent.session_id.as_deref(), Some("new"));
    assert_eq!(agent.last_message, None);
    assert_eq!(agent.transcript_path, None);
    assert_eq!(agent.cwd, None);
}

#[test]
fn a_delayed_replacement_cannot_discard_a_later_approval() {
    for kind in [Hook::Prompt, Hook::SessionStart] {
        let mut run = Run::default();
        let mut old = run.event(kind, |f| f.session_id = Some("old".into()));
        run.hook_with(Hook::SessionStart, |f| f.session_id = Some("new".into()));
        run.permission(Some("pending"), "check", None);
        let waiting = run.agent().clone();
        for at in [old.at, run.at] {
            old.at = at;
            assert!(!reduce_agent(&mut run.entry, ModelEvent::Hook(&old)));
            assert_eq!(run.agent(), &waiting);
        }
        assert!(run.hook_with(kind, |f| f.session_id = Some("next".into())));
        assert_eq!(run.agent().session_id.as_deref(), Some("next"));
    }
}

#[test]
fn trailing_reports_cannot_displace_a_replacement_with_an_open_request() {
    let mut run = Run::default();
    for id in ["first", "second"] {
        run.hook_with(Hook::SessionStart, |facts| {
            facts.session_id = Some(id.into())
        });
    }
    run.permission(Some("request"), "check", None);
    let before = run.agent().clone();
    for kind in [
        Hook::Stop,
        Hook::StopFailure,
        Hook::ToolEnd,
        Hook::SessionEnd,
    ] {
        assert!(!run.hook_with(kind, |facts| facts.session_id = Some("first".into())));
        assert_eq!(run.agent(), &before);
    }
    assert_eq!(pending_ids(&run), [Some("request")]);
}

#[test]
fn anonymous_start_forgets_old_identity_but_compaction_preserves_it() {
    let mut run = Run::default();
    run.hook_with(Hook::Prompt, |facts| {
        facts.session_id = Some("previous".into());
        facts.cwd = Some("/previous".into());
        facts.transcript_path = Some("/previous/log".into());
    });
    run.hook_with(Hook::SessionStart, |facts| {
        facts.reason = Some("compact".into())
    });
    assert_eq!(run.agent().session_id.as_deref(), Some("previous"));
    assert_eq!(run.agent().cwd.as_deref(), Some("/previous"));
    assert_eq!(run.agent().state, State::Working);
    run.hook(Hook::SessionStart);
    assert_eq!(run.agent().session_id, None);
    assert_eq!(run.agent().cwd, None);
    assert_eq!(run.agent().transcript_path, None);
}

#[test]
fn identical_ids_from_distinct_providers_do_not_share_metadata() {
    let mut run = Run::default();
    run.hook_with(Hook::Stop, |facts| {
        facts.session_id = Some("same".into());
        facts.cwd = Some("/previous".into());
        facts.message = Some("previous answer".into());
    });
    let mut next = run.event(Hook::SessionStart, |facts| {
        facts.session_id = Some("same".into())
    });
    next.agent = AgentName::Codex;
    assert!(reduce_agent(&mut run.entry, ModelEvent::Hook(&next)));
    assert_eq!(run.agent().agent, "codex");
    assert_eq!(run.agent().session_id.as_deref(), Some("same"));
    assert_eq!(run.agent().cwd, None);
    assert_eq!(run.agent().last_message, None);
    assert!(!run.hook_with(Hook::Stop, |facts| facts.session_id = Some("same".into())));
    assert_eq!(run.agent().agent, "codex");
}

#[test]
fn retired_stop_and_end_cannot_claim_an_anonymous_replacement() {
    let mut run = Run::default();
    run.hook_with(Hook::SessionStart, |f| f.session_id = Some("old".into()));
    run.hook(Hook::SessionStart);
    run.permission(Some("d1"), "check", None);
    assert_eq!(run.agent().session_id, None);
    assert_eq!(pending_ids(&run), [Some("d1")]);
    let before = run.agent().clone();
    for kind in [Hook::Stop, Hook::SessionEnd] {
        assert!(!run.hook_with(kind, |f| f.session_id = Some("old".into())));
        assert_eq!(run.agent(), &before);
    }
    assert!(run.hook_with(Hook::Prompt, |f| f.session_id = Some("new".into())));
    assert_eq!(run.agent().session_id.as_deref(), Some("new"));
}

#[test]
fn restarting_the_process_cannot_rearm_reports_from_an_old_session() {
    for next in [Some("claude"), None] {
        let mut run = Run::default();
        run.hook_with(Hook::SessionStart, |f| f.session_id = Some("old".into()));
        run.signal(Signal::Exited, None);
        run.signal(Signal::Started, next);
        run.hook(Hook::SessionStart);
        run.permission(Some("d1"), "check", None);
        let waiting = run.agent().clone();
        assert!(!run.hook_with(Hook::Stop, |f| f.session_id = Some("old".into())));
        assert_eq!(run.agent(), &waiting);
        run.resolve(Some("d1"), Some("deny"));
        assert!(run.hook_with(Hook::SessionStart, |f| f.session_id = Some("old".into())));
        assert!(run.hook_with(Hook::Stop, |f| f.session_id = Some("old".into())));
        assert_eq!(run.agent().state, State::Done);
    }
}

#[test]
fn an_older_stop_cannot_identify_the_new_run_after_multiple_sessions() {
    let mut run = Run::default();
    for session in ["first", "second"] {
        run.hook_with(Hook::SessionStart, |f| f.session_id = Some(session.into()));
    }
    run.signal(Signal::Exited, None);
    run.signal(Signal::Started, Some("claude"));
    run.hook(Hook::SessionStart);
    run.permission(Some("d1"), "check", None);
    let waiting = run.agent().clone();
    for session in ["first", "second"] {
        assert!(!run.hook_with(Hook::Stop, |f| f.session_id = Some(session.into())));
        assert_eq!(run.agent(), &waiting);
    }
    run.resolve(Some("d1"), Some("deny"));
    assert!(run.hook_with(Hook::Prompt, |f| f.session_id = Some("third".into())));
    assert!(run.hook_with(Hook::Stop, |f| f.session_id = Some("third".into())));
    assert_eq!(run.agent().state, State::Done);
}

#[test]
fn anonymous_reports_cannot_answer_a_replacement_runs_broker_request() {
    let mut run = Run::default();
    for session in ["first", "second"] {
        run.hook_with(Hook::SessionStart, |f| f.session_id = Some(session.into()));
    }
    run.signal(Signal::Exited, None);
    run.signal(Signal::Started, Some("claude"));
    run.hook(Hook::SessionStart);
    run.permission(Some("d1"), "check", None);
    let waiting = run.agent().clone();
    for kind in [
        Hook::Stop,
        Hook::StopFailure,
        Hook::SessionEnd,
        Hook::Interrupt,
        Hook::SessionStart,
    ] {
        assert!(!run.hook(kind), "{kind:?}");
        assert_eq!(run.agent(), &waiting);
        assert_eq!(pending_ids(&run), [Some("d1")]);
    }
    run.resolve(Some("d1"), Some("deny"));
    assert!(run.hook(Hook::Stop));
    assert_eq!(run.agent().state, State::Done);
}

#[test]
fn anonymous_start_cannot_replace_an_identified_pending_approval() {
    let mut run = Run::default();
    run.hook_with(Hook::SessionStart, |f| f.session_id = Some("a".into()));
    run.permission(Some("d1"), "check", None);
    let waiting = run.agent().clone();
    for provider in [AgentName::Claude, AgentName::Codex] {
        let mut start = run.event(Hook::SessionStart, |_| {});
        start.agent = provider;
        assert!(!reduce_agent(&mut run.entry, ModelEvent::Hook(&start)));
        assert_eq!(run.agent(), &waiting);
    }
    assert!(run.hook_with(Hook::SessionStart, |f| f.session_id = Some("b".into())));
    assert_eq!(run.agent().session_id.as_deref(), Some("b"));
    assert!(pending_ids(&run).is_empty());
    run.permission(Some("d2"), "check", None);
    run.resolve(Some("d2"), Some("deny"));
    assert!(run.hook(Hook::SessionStart));
    assert_eq!(run.agent().session_id, None);
    assert_eq!(run.agent().state, State::Idle);
}

#[test]
fn replaying_an_anonymous_start_keeps_the_pending_approval() {
    let mut run = Run::default();
    run.hook(Hook::SessionStart);
    run.permission(Some("d1"), "check", None);
    let before = run.agent().clone();
    assert!(!run.hook(Hook::SessionStart));
    assert_eq!(run.agent(), &before);
    assert!(run.signal(Signal::Exited, None));
    assert_eq!(run.agent().state, State::Exited);
    assert!(pending_ids(&run).is_empty());
}

#[test]
fn resolving_an_older_request_does_not_clear_a_conflicting_notice() {
    let mut run = Run::default();
    run.hook_with(Hook::SessionStart, |f| f.session_id = Some("old".into()));
    run.permission(Some("d1"), "first", None);
    let since = run.agent().attention_since;
    assert!(run.hook_with(Hook::Notification, |f| {
        f.session_id = Some("new".into());
        f.notification_type = Some("permission_prompt".into());
    }));
    assert_eq!(pending_ids(&run), [Some("d1")]);
    run.resolve(Some("d1"), Some("deny"));
    assert!(pending_ids(&run).is_empty());
    assert_eq!(run.agent().state, State::NeedsApproval);
    assert_eq!(run.agent().attention_since, since);
    assert!(run.agent().unattributed_approvals().is_some());
    assert!(!run.hook_with(Hook::Stop, |f| f.session_id = Some("old".into())));
    assert!(run.hook_with(Hook::Prompt, |f| f.session_id = Some("new".into())));
    assert_eq!(run.agent().state, State::Working);
    assert!(!run.agent().has_conflicting_request());
}

#[test]
fn a_conflicting_request_cannot_redirect_a_stop_to_the_current_session() {
    let mut run = Run::default();
    run.hook_with(Hook::SessionStart, |f| {
        f.session_id = Some("current".into())
    });
    run.permission(Some("d1"), "keep", None);
    run.hook_with(Hook::PermissionRequest, |f| {
        f.session_id = Some("other".into());
        f.cwd = Some("/other".into());
        f.permission = Some(PermissionInfo {
            request_id: Some("d2".into()),
            ..Default::default()
        });
    });
    assert!(!run.hook_with(Hook::Stop, |f| f.session_id = Some("other".into())));
    for kind in [
        Hook::Stop,
        Hook::StopFailure,
        Hook::SessionEnd,
        Hook::Interrupt,
    ] {
        assert!(!run.hook_with(kind, |f| f.session_id = Some("current".into())));
        assert_eq!(run.agent().state, State::NeedsApproval);
        assert_eq!(pending_ids(&run), [Some("d1"), Some("d2")]);
    }
    assert_eq!(run.agent().session_id.as_deref(), Some("current"));
    assert_eq!(run.agent().cwd, None);
    assert_eq!(pending_ids(&run), [Some("d1"), Some("d2")]);
    assert_eq!(run.agent().last_hook, None);
    run.resolve(Some("d2"), Some("deny"));
    assert_eq!(pending_ids(&run), [Some("d1")]);
    assert_eq!(run.agent().state, State::NeedsApproval);
}

#[test]
fn repeated_session_start_does_not_answer_the_broker() {
    let mut run = Run::default();
    run.hook_with(Hook::SessionStart, |f| f.session_id = Some("same".into()));
    run.permission(Some("d1"), "keep", None);
    let since = run.agent().attention_since;
    run.hook_with(Hook::SessionStart, |f| f.session_id = Some("same".into()));
    assert_eq!(pending_ids(&run), [Some("d1")]);
    assert_eq!(run.agent().state, State::NeedsApproval);
    assert_eq!(run.agent().attention_since, since);
    run.resolve(Some("d1"), Some("deny"));
    assert_eq!(run.agent().state, State::Working);
}

#[test]
fn conflicting_compaction_cannot_rebind_an_open_request() {
    let mut run = Run::default();
    run.hook_with(Hook::SessionStart, |f| {
        f.session_id = Some("current".into())
    });
    run.hook_with(Hook::PermissionRequest, |f| {
        f.session_id = Some("current".into());
        f.permission = Some(PermissionInfo {
            request_id: Some("d1".into()),
            ..Default::default()
        });
    });
    let before = run.agent().clone();
    assert!(!run.hook_with(Hook::SessionStart, |f| {
        f.reason = Some("compact".into());
        f.session_id = Some("old".into());
    }));
    assert!(!run.hook_with(Hook::Stop, |f| f.session_id = Some("old".into())));
    assert_eq!(run.agent(), &before);
}

#[test]
fn a_late_broker_reply_cannot_relabel_the_replacement_provider() {
    let mut run = pending();
    let mut next = run.event(Hook::SessionStart, |f| {
        f.session_id = Some("current".into());
        f.cwd = Some("/current".into());
    });
    next.agent = AgentName::Codex;
    assert!(reduce_agent(&mut run.entry, ModelEvent::Hook(&next)));
    next.at += 1;
    next.facts = HookFacts::new(Hook::PermissionRequest);
    next.facts.permission = Some(PermissionInfo {
        request_id: Some("d-2".into()),
        ..Default::default()
    });
    assert!(reduce_agent(&mut run.entry, ModelEvent::Hook(&next)));
    let before = run.agent().clone();
    run.resolve(Some("d-1"), Some("deny"));
    assert_eq!(run.agent(), &before);
    assert_eq!(pending_ids(&run), [Some("d-2")]);

    next.at -= 1;
    next.facts.kind = Hook::PermissionResolved;
    next.facts.permission.as_mut().unwrap().outcome = Some("deny".into());
    assert!(reduce_agent(&mut run.entry, ModelEvent::Hook(&next)));
    assert!(run.agent().pending_permissions.is_empty());
    assert_eq!(run.agent().state, State::Working);
    assert_eq!(run.agent().last_hook, before.last_hook);
}

#[test]
fn first_tool_is_evidence_even_without_a_prompt_hook() {
    let mut run = Run::default();
    run.hook(Hook::SessionStart);
    run.tool(Hook::ToolStart, "Read", "file", None);
    assert_eq!(run.agent().state, State::Working);
    run.notify(Some("idle_prompt"), "Waiting");
    assert_eq!(run.agent().state, State::Idle);
    assert_eq!(run.agent().attention_since, None);
}
