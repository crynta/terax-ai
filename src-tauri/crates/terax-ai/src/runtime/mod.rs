mod control;
mod label;
mod stream;

use crate::prompt;
use crate::tools::{self, ToolContext, ToolHost};
use crate::wire::{ModelTarget, StepRequest, WireEvent};
use control::cancellable;
pub use control::{TurnControl, new_id};
use futures_util::future::BoxFuture;
use serde::Serialize;
use serde_json::{Value, json};
use std::time::Instant;
pub use stream::{Body, RequestError, Transport};

#[derive(Serialize)]
#[serde(tag = "type", content = "value", rename_all = "camelCase")]
pub enum Event<'a> {
    Step(usize),
    StepLabel(Option<String>),
    Wire(&'a WireEvent),
    Compacted(usize),
    Approval { id: &'a str, call: &'a Value },
    ToolResult(&'a Value),
    SubagentStep { kind: &'a str, step: usize },
    Finished(&'a Outcome),
    Failed(&'a str),
    CheckpointSaved,
    CheckpointFailed(&'a str),
}

pub trait EventSink: Send + Sync {
    fn publish(&self, event: Event<'_>);
}

pub trait Journal: Send + Sync {
    /// Replace the generated tail atomically while preserving the original conversation.
    fn save<'a>(&'a self, tail: &'a [Value]) -> BoxFuture<'a, Result<(), String>>;
    fn save_checkpoint<'a>(
        &'a self,
        tail: &'a [Value],
        partial: Value,
    ) -> BoxFuture<'a, Result<(), String>> {
        Box::pin(async move {
            let mut snapshot = tail.to_owned();
            snapshot.push(partial);
            self.save(&snapshot).await
        })
    }
}

#[derive(Serialize, Debug, specta::Type)]
#[serde(rename_all = "camelCase")]
pub struct Outcome {
    pub steps: usize,
    pub hit_step_cap: bool,
    pub finish_reason: String,
}

pub struct Turn<'a> {
    pub target: &'a ModelTarget,
    pub key: Option<&'a str>,
    pub http: &'a dyn Transport,
    pub host: &'a dyn ToolHost,
    pub tools: &'a ToolContext,
    pub events: &'a dyn EventSink,
    pub journal: &'a dyn Journal,
    pub control: &'a TurnControl,
}

const MAX_STEPS: usize = 24;
const SUBAGENT_STEPS: usize = 12;

impl Turn<'_> {
    pub async fn run(&self, history: Vec<Value>, system: &str) -> Result<Outcome, String> {
        let result = self.steps(history, system, self.tools, None).await;
        self.events.publish(Event::StepLabel(None));
        match result {
            Ok((outcome, _)) => {
                self.events.publish(Event::Finished(&outcome));
                Ok(outcome)
            }
            Err(e) => {
                self.events.publish(Event::Failed(&e));
                Err(e)
            }
        }
    }

    async fn steps(
        &self,
        mut history: Vec<Value>,
        system: &str,
        ctx: &ToolContext,
        child: Option<&str>,
    ) -> Result<(Outcome, String), String> {
        let dropped = prompt::prepare_history(
            &mut history,
            self.target.keeps_reasoning,
            self.target.context_limit,
        );
        if dropped > 0 && child.is_none() {
            self.events.publish(Event::Compacted(dropped));
        }
        let tools = tools::schemas(ctx);
        let mut cancel = self.control.cancellation();
        let mut previous = None;
        let original = history.len();
        let mut last_saved = None;
        let max = if child.is_some() {
            SUBAGENT_STEPS
        } else {
            MAX_STEPS
        };
        for step in 1..=max {
            let events: &dyn EventSink = if let Some(kind) = child {
                self.events.publish(Event::SubagentStep { kind, step });
                &Silent
            } else {
                self.events.publish(Event::Step(step));
                self.events
            };
            let request = StepRequest {
                stable_system: system,
                plan_system: (ctx.plan_mode && child.is_none()).then_some(prompt::PLAN.trim_end()),
                tools: &tools,
                messages: &history,
                previous_response_id: previous.as_deref(),
                temperature: None,
            };
            let id = new_id()?;
            let checkpoint = child.is_none().then(|| {
                stream::Checkpoint::new(self.journal, &history[original..], &id, &mut last_saved)
            });
            let streamed = stream::stream_step(
                self.http,
                self.target,
                self.key,
                &request,
                events,
                &mut cancel,
                checkpoint,
            )
            .await;
            let s = match streamed {
                Ok(s) => s,
                Err(failure) => {
                    if child.is_none() && !failure.parts.is_empty() {
                        history.push(json!({"role":"assistant","id":id,"parts":failure.parts,"metadata":{"error":failure.error}}));
                        self.journal.save(&history[original..]).await?;
                    }
                    return Err(failure.error);
                }
            };
            if let Some(label) = label::step_label(&s.parts) {
                events.publish(Event::StepLabel(Some(label)));
            }
            previous = s.response_id;
            history.push(json!({"role":"assistant","id":id,"parts":s.parts,"metadata":{"usage":s.usage,"finishReason":s.reason,"responseId":previous}}));
            if *cancel.borrow() {
                if child.is_none() {
                    self.journal.save(&history[original..]).await?;
                }
                return Err("turn cancelled".into());
            }
            let last = history.len() - 1;
            let count = history[last]["parts"].as_array().unwrap().len();
            let mut called = false;
            for i in 0..count {
                let part = &history[last]["parts"][i];
                if part["state"] != "input-available" {
                    continue;
                }
                let Some(name) = tool_name(part).map(str::to_owned) else {
                    continue;
                };
                let input = part["input"].clone();
                called = true;
                let mut approved = false;
                let available = tools.iter().any(|t| t["name"] == name);
                if available && tools::requires_approval(&name) {
                    let (id, answer) = match self.control.request() {
                        Ok(pending) => pending,
                        Err(error) => {
                            self.journal.save(&history[original..]).await?;
                            return Err(error);
                        }
                    };
                    let part = &mut history[last]["parts"][i];
                    part["state"] = "approval-requested".into();
                    part["approval"] = json!({"id":id});
                    self.journal.save(&history[original..]).await?;
                    events.publish(Event::Approval {
                        id: &id,
                        call: &history[last]["parts"][i],
                    });
                    let decision = cancellable(&mut cancel, answer)
                        .await
                        .and_then(|r| r.map_err(|_| "turn cancelled".to_string()));
                    let part = &mut history[last]["parts"][i];
                    approved = decision.as_ref().copied().unwrap_or(false);
                    part["approval"]["approved"] = approved.into();
                    if !approved {
                        part["state"] = "output-denied".into();
                        events.publish(Event::ToolResult(part));
                        self.journal.save(&history[original..]).await?;
                        decision?;
                        continue;
                    }
                    // If dispatch is interrupted, the saved result must be safe to replay
                    // as history even when the tool already changed the workspace.
                    part["state"] = "output-error".into();
                    part["errorText"] = "Execution approved. The outcome is unknown until a result is saved. Check the workspace before retrying.".into();
                    self.journal.save(&history[original..]).await?;
                }
                let output = if !available
                    || (child.is_some()
                        && !matches!(
                            name.as_str(),
                            "read_file" | "list_directory" | "grep" | "glob"
                        )) {
                    json!({"error":"tool is unavailable in this context"})
                } else if name == "run_subagent" {
                    Box::pin(self.subagent(&input, ctx))
                        .await
                        .unwrap_or_else(|e| json!({"error":e,"type":input["type"]}))
                } else {
                    tools::execute(self.host, ctx, &name, input, approved, cancel.clone()).await
                };
                let part = &mut history[last]["parts"][i];
                if approved {
                    part.as_object_mut().unwrap().remove("errorText");
                }
                part["state"] = "output-available".into();
                part["output"] = output;
                events.publish(Event::ToolResult(part));
                if child.is_none() {
                    self.journal.save(&history[original..]).await?;
                }
                if *cancel.borrow() {
                    return Err("turn cancelled".into());
                }
            }
            if child.is_none() {
                if !called {
                    self.journal.save(&history[original..]).await?;
                }
                last_saved = Some(tokio::time::Instant::now());
            }
            if !called || step == max {
                let text = if child.is_some() {
                    history[last]["parts"]
                        .as_array()
                        .unwrap()
                        .iter()
                        .filter(|p| p["type"] == "text")
                        .filter_map(|p| p["text"].as_str())
                        .collect()
                } else {
                    String::new()
                };
                return Ok((
                    Outcome {
                        steps: step,
                        hit_step_cap: step == max,
                        finish_reason: s.reason,
                    },
                    text,
                ));
            }
        }
        unreachable!("both step budgets are nonzero")
    }

    async fn subagent(&self, input: &Value, parent: &ToolContext) -> Result<Value, String> {
        let kind = input["type"].as_str().ok_or("missing subagent type")?;
        let prompt = input["prompt"].as_str().ok_or("missing subagent prompt")?;
        let child = ToolContext {
            session_id: parent.session_id.clone(),
            cwd: parent.cwd.clone(),
            workspace_root: parent.workspace_root.clone(),
            plan_mode: false,
            read_only: true,
            state: parent.state.clone(),
        };
        let start = Instant::now();
        let message = prompt::user_message(new_id()?, prompt, vec![])?;
        let (outcome, summary) = self
            .steps(vec![message], prompt::subagent(kind)?, &child, Some(kind))
            .await?;
        Ok(
            json!({"type":kind,"description":input["description"],"summary":if summary.is_empty() {"(no output)"} else {&summary},"stepCount":outcome.steps,"durationMs":start.elapsed().as_millis()}),
        )
    }
}

fn tool_name(part: &Value) -> Option<&str> {
    if part["type"] == "dynamic-tool" {
        part["toolName"].as_str()
    } else {
        part["type"].as_str()?.strip_prefix("tool-")
    }
}

pub struct Silent;
impl EventSink for Silent {
    fn publish(&self, _: Event<'_>) {}
}

#[cfg(test)]
mod tests;
