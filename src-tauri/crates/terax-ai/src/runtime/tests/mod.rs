mod bedrock;

use std::{collections::VecDeque, sync::Mutex};

use bytes::Bytes;
use futures_util::{StreamExt, stream};
use tokio::sync::mpsc;

use super::*;
use crate::tools::{Cancellation, HostRequest};
use crate::wire::{HttpRequest, ModelSettings, resolve_model};

enum Reply {
    Body(Vec<Result<Bytes, String>>),
    PendingAfter(Bytes),
    CompletesAfter(Bytes),
    RetryableFailure,
    MissingPreviousResponse,
}

struct TransportStub {
    replies: Mutex<VecDeque<Reply>>,
    requests: Mutex<Vec<Value>>,
}

impl Transport for TransportStub {
    fn send(&self, request: HttpRequest) -> BoxFuture<'_, Result<Body, RequestError>> {
        self.requests.lock().unwrap().push(request.body);
        let reply = self
            .replies
            .lock()
            .unwrap()
            .pop_front()
            .expect("unexpected request");
        Box::pin(async move {
            match reply {
                Reply::Body(body) => Ok(stream::iter(body).boxed()),
                Reply::PendingAfter(first) => Ok(stream::once(async { Ok(first) })
                    .chain(stream::pending())
                    .boxed()),
                Reply::CompletesAfter(first) => {
                    let terminal = stream::once(async {
                        tokio::time::sleep(std::time::Duration::from_secs(2)).await;
                        Ok(Bytes::from(format!(
                            "{}data: [DONE]\n\n",
                            String::from_utf8_lossy(&sse(
                                json!({"content": " done."}),
                                Some("stop")
                            )),
                        )))
                    });
                    Ok(stream::once(async { Ok(first) }).chain(terminal).boxed())
                }
                Reply::RetryableFailure => Err(RequestError {
                    message: "busy".into(),
                    retryable: true,
                    previous_response_missing: false,
                }),
                Reply::MissingPreviousResponse => Err(RequestError {
                    message: "provider returned HTTP 400".into(),
                    retryable: false,
                    previous_response_missing: true,
                }),
            }
        })
    }
}

#[derive(Default)]
struct HostStub {
    shell: Mutex<Vec<String>>,
}

impl ToolHost for HostStub {
    fn scope_id(&self) -> String {
        "test".into()
    }

    fn call<'a>(
        &'a self,
        _: &'a ToolContext,
        request: HostRequest,
        _: Cancellation,
    ) -> BoxFuture<'a, Result<Value, String>> {
        let HostRequest::ShellRun { command, .. } = request else {
            panic!("unexpected host operation");
        };
        self.shell.lock().unwrap().push(command);
        Box::pin(async { Ok(json!({"stdout":"types passed","exitCode":0})) })
    }
}

#[derive(Default)]
struct JournalStub {
    saved: Mutex<Vec<Value>>,
    checkpoint: tokio::sync::Notify,
    fail_checkpoint_once: std::sync::atomic::AtomicBool,
    fail_tool_state: Option<&'static str>,
}

impl JournalStub {
    async fn wait_for_checkpoint(&self) {
        tokio::time::timeout(
            std::time::Duration::from_secs(8),
            self.checkpoint.notified(),
        )
        .await
        .expect("timed out waiting for a saved checkpoint");
    }
}

impl Journal for JournalStub {
    fn save<'a>(&'a self, tail: &'a [Value]) -> BoxFuture<'a, Result<(), String>> {
        if let Some(state) = self.fail_tool_state
            && tail
                .iter()
                .flat_map(|m| m["parts"].as_array().into_iter().flatten())
                .any(|p| p["state"] == state)
        {
            return Box::pin(async { Err("journal unavailable".into()) });
        }
        *self.saved.lock().unwrap() = tail.to_owned();
        Box::pin(async { Ok(()) })
    }

    fn save_checkpoint<'a>(
        &'a self,
        tail: &'a [Value],
        partial: Value,
    ) -> BoxFuture<'a, Result<(), String>> {
        Box::pin(async move {
            if self
                .fail_checkpoint_once
                .swap(false, std::sync::atomic::Ordering::Relaxed)
            {
                return Err("transient checkpoint failure".into());
            }
            let mut snapshot = tail.to_vec();
            snapshot.push(partial);
            self.save(&snapshot).await?;
            self.checkpoint.notify_one();
            Ok(())
        })
    }
}

struct Sink(mpsc::UnboundedSender<Value>);

impl EventSink for Sink {
    fn publish(&self, event: Event<'_>) {
        let _ = self.0.send(serde_json::to_value(event).unwrap());
    }
}

struct Fixture {
    target: ModelTarget,
    http: TransportStub,
    host: HostStub,
    tools: ToolContext,
    sink: Sink,
    journal: JournalStub,
    control: TurnControl,
}

impl Fixture {
    fn new(replies: Vec<Reply>) -> (Self, mpsc::UnboundedReceiver<Value>) {
        let (sender, events) = mpsc::unbounded_channel();
        (
            Self {
                target: resolve_model("deepseek-v4-pro", &ModelSettings::default()).unwrap(),
                http: TransportStub {
                    replies: Mutex::new(replies.into()),
                    requests: Mutex::default(),
                },
                host: HostStub::default(),
                tools: ToolContext {
                    session_id: "test-session".into(),
                    cwd: None,
                    workspace_root: None,
                    plan_mode: false,
                    read_only: false,
                    state: Default::default(),
                },
                sink: Sink(sender),
                journal: JournalStub::default(),
                control: TurnControl::default(),
            },
            events,
        )
    }

    async fn turn(&self) -> Result<Outcome, String> {
        Turn {
            target: &self.target,
            key: Some("fixture-key"),
            http: &self.http,
            host: &self.host,
            tools: &self.tools,
            events: &self.sink,
            journal: &self.journal,
            control: &self.control,
        }
        .run(
            vec![
                json!({"id":"u1","role":"user","parts":[{"type":"text","text":"Check Settings."}]}),
            ],
            "Assistant",
        )
        .await
    }
}

fn sse(delta: Value, reason: Option<&str>) -> Bytes {
    Bytes::from(format!(
        "data: {}\n\n",
        json!({
            "id": "fixture-step",
            "object": "chat.completion.chunk",
            "choices": [{"index":0,"delta":delta,"finish_reason":reason}]
        })
    ))
}

fn complete() -> Reply {
    Reply::Body(vec![
        Ok(sse(json!({"content":"Checked."}), None)),
        Ok(sse(json!({}), Some("stop"))),
        Ok(Bytes::from_static(b"data: [DONE]\n\n")),
    ])
}

fn tool_call(id: usize, name: &str, input: &Value) -> Reply {
    Reply::Body(vec![
        Ok(sse(
            json!({"tool_calls":[{
                "index":0, "id":format!("call_{id}"), "type":"function",
                "function":{"name":name,"arguments":input.to_string()}
            }]}),
            None,
        )),
        Ok(sse(json!({}), Some("tool_calls"))),
        Ok(Bytes::from_static(b"data: [DONE]\n\n")),
    ])
}

fn part<'a>(message: &'a Value, kind: &str) -> &'a Value {
    message["parts"]
        .as_array()
        .unwrap()
        .iter()
        .find(|part| part["type"] == kind)
        .unwrap_or_else(|| panic!("missing {kind} in {message}"))
}

async fn until(
    events: &mut mpsc::UnboundedReceiver<Value>,
    predicate: impl Fn(&Value) -> bool,
) -> Value {
    loop {
        let event = tokio::time::timeout(std::time::Duration::from_secs(5), events.recv())
            .await
            .expect("timed out waiting for turn event")
            .expect("event stream ended");
        if predicate(&event) {
            return event;
        }
        assert_ne!(event["type"], "failed", "turn failed before event: {event}");
        assert_ne!(
            event["type"], "finished",
            "turn finished before event: {event}"
        );
    }
}

#[tokio::test]
async fn approval_and_denial_persist_and_resume() {
    for approved in [true, false] {
        let (fixture, mut events) = Fixture::new(vec![
            tool_call(1, "bash_run", &json!({"command":"pnpm check-types"})),
            complete(),
        ]);
        let decision = async {
            let event = until(&mut events, |event| event["type"] == "approval").await;
            let id = event["value"]["id"].as_str().unwrap();
            let tail = fixture.journal.saved.lock().unwrap().clone();
            let tool_part = part(&tail[0], "tool-bash_run");
            assert_eq!(tool_part["approval"]["id"], id);
            assert_eq!(tool_part["state"], "approval-requested");
            assert!(fixture.host.shell.lock().unwrap().is_empty());
            assert!(fixture.control.decide("old-approval", true).is_err());
            fixture.control.decide(id, approved).unwrap();
            assert!(fixture.control.decide(id, approved).is_err());
        };
        let (outcome, ()) = tokio::join!(fixture.turn(), decision);
        assert_eq!(outcome.unwrap().steps, 2);
        let shell = fixture.host.shell.lock().unwrap();
        assert_eq!(shell.len(), usize::from(approved));
        let tail = fixture.journal.saved.lock().unwrap();
        let tool_part = part(&tail[0], "tool-bash_run");
        assert_eq!(tool_part["approval"]["approved"], approved);
        assert_eq!(
            tool_part["state"],
            if approved {
                "output-available"
            } else {
                "output-denied"
            }
        );
        assert_eq!(part(&tail[1], "text")["text"], "Checked.");
        let requests = fixture.http.requests.lock().unwrap();
        assert_eq!(requests.len(), 2);
        assert!(
            requests[1]["messages"]
                .as_array()
                .unwrap()
                .iter()
                .any(|message| {
                    message["role"] == "tool" && message["tool_call_id"] == "call_1"
                })
        );
    }
}

#[tokio::test]
async fn responses_continuation_recovers_expired_response_with_saved_tool_output() {
    let responses = |frames: &[Value]| {
        Reply::Body(
            frames
                .iter()
                .map(|frame| Ok(Bytes::from(format!("data: {frame}\n\n"))))
                .collect(),
        )
    };
    let (mut fixture, mut events) = Fixture::new(vec![
        responses(&[
            json!({"type":"response.output_item.done","output_index":0,"item":{
                "id":"msg_old","type":"message","phase":"commentary",
                "content":[{"type":"output_text","text":"I will check."}]
            }}),
            json!({"type":"response.output_item.done","output_index":1,"item":{
                "id":"fc_old","type":"function_call","call_id":"call_1","name":"bash_run",
                "status":"completed","arguments":json!({"command":"pnpm check-types"}).to_string()
            }}),
            json!({"type":"response.completed","response":{"id":"resp_expired"}}),
        ]),
        Reply::MissingPreviousResponse,
        responses(&[
            json!({"type":"response.output_text.delta","output_index":0,"delta":"Checked."}),
            json!({"type":"response.completed","response":{"id":"resp_fresh"}}),
        ]),
    ]);
    fixture.target = resolve_model("gpt-5.4-mini", &ModelSettings::default()).unwrap();
    let decision = async {
        let event = until(&mut events, |event| event["type"] == "approval").await;
        fixture
            .control
            .decide(event["value"]["id"].as_str().unwrap(), true)
            .unwrap();
    };
    let (outcome, ()) = tokio::join!(fixture.turn(), decision);
    assert_eq!(outcome.unwrap().steps, 2);
    assert_eq!(*fixture.host.shell.lock().unwrap(), ["pnpm check-types"]);

    let requests = fixture.http.requests.lock().unwrap();
    assert_eq!(requests.len(), 3);
    assert_eq!(requests[1]["previous_response_id"], "resp_expired");
    let continuation = requests[1]["input"].as_array().unwrap();
    assert_eq!(continuation.len(), 1);
    assert_eq!(continuation[0]["type"], "function_call_output");
    assert_eq!(continuation[0]["call_id"], "call_1");
    assert!(requests[2].get("previous_response_id").is_none());
    let replay = requests[2]["input"].as_array().unwrap();
    assert!(replay.iter().any(|item| item["role"] == "user"));
    assert!(
        replay
            .iter()
            .any(|item| item["content"][0]["text"] == "I will check.")
    );
    assert!(
        replay
            .iter()
            .any(|item| item["type"] == "function_call" && item["call_id"] == "call_1")
    );
    assert_eq!(replay.last(), continuation.first());
}

#[tokio::test]
async fn cancellation_during_approval_never_calls_the_host() {
    let (fixture, mut events) = Fixture::new(vec![tool_call(
        1,
        "bash_run",
        &json!({"command":"pnpm check-types"}),
    )]);
    let cancel = async {
        let event = until(&mut events, |event| event["type"] == "approval").await;
        fixture.control.cancel();
        assert!(
            fixture
                .control
                .decide(event["value"]["id"].as_str().unwrap(), true)
                .is_err()
        );
    };
    let (outcome, ()) = tokio::join!(fixture.turn(), cancel);
    assert_eq!(outcome.unwrap_err(), "turn cancelled");
    assert!(fixture.host.shell.lock().unwrap().is_empty());
    assert_eq!(
        part(&fixture.journal.saved.lock().unwrap()[0], "tool-bash_run")["state"],
        "output-denied"
    );
}

#[tokio::test]
async fn cancellation_interrupts_a_stalled_stream_and_keeps_partial_text() {
    let (fixture, mut events) = Fixture::new(vec![Reply::PendingAfter(sse(
        json!({"content":"Started"}),
        None,
    ))]);
    let cancel = async {
        until(&mut events, |event| {
            event["type"] == "wire" && event["value"]["type"] == "textDelta"
        })
        .await;
        fixture.control.cancel();
    };
    let (outcome, ()) = tokio::join!(fixture.turn(), cancel);
    assert_eq!(outcome.unwrap_err(), "turn cancelled");
    assert_eq!(
        part(&fixture.journal.saved.lock().unwrap()[0], "text")["text"],
        "Started"
    );
    assert_eq!(fixture.http.requests.lock().unwrap().len(), 1);
}

#[tokio::test(start_paused = true)]
async fn retries_before_the_first_byte_but_never_after_a_partial_frame() {
    let (fixture, _) = Fixture::new(vec![
        Reply::RetryableFailure,
        Reply::Body(vec![Err("socket closed".into())]),
        complete(),
    ]);
    assert_eq!(fixture.turn().await.unwrap().steps, 1);
    assert_eq!(fixture.http.requests.lock().unwrap().len(), 3);

    let (fixture, _) = Fixture::new(vec![Reply::Body(vec![
        Ok(Bytes::from_static(b"data: {")),
        Err("socket closed".into()),
    ])]);
    assert_eq!(fixture.turn().await.unwrap_err(), "socket closed");
    assert_eq!(fixture.http.requests.lock().unwrap().len(), 1);
}

#[tokio::test]
async fn parent_tool_loop_stops_at_twenty_four_steps() {
    let replies = (0..24)
        .map(|id| tool_call(id, "suggest_command", &json!({"command":"echo ok"})))
        .collect();
    let (fixture, _) = Fixture::new(replies);
    let outcome = fixture.turn().await.unwrap();
    assert_eq!(outcome.steps, 24);
    assert!(outcome.hit_step_cap);
    assert_eq!(fixture.journal.saved.lock().unwrap().len(), 24);
}

#[tokio::test]
async fn child_caps_at_twelve_and_denies_tools_outside_its_read_only_set() {
    let mut replies = vec![tool_call(
        0,
        "run_subagent",
        &json!({"type":"explore","prompt":"Inspect Settings."}),
    )];
    replies.extend(
        (1..=12).map(|id| tool_call(id, "bash_run", &json!({"command":"pnpm check-types"}))),
    );
    replies.push(complete());
    let (fixture, mut events) = Fixture::new(replies);
    assert_eq!(fixture.turn().await.unwrap().steps, 2);
    assert!(fixture.host.shell.lock().unwrap().is_empty());
    let requests = fixture.http.requests.lock().unwrap();
    assert_eq!(requests.len(), 14);
    let child_tools = requests[1]["tools"].as_array().unwrap();
    assert!(
        child_tools
            .iter()
            .any(|tool| tool["function"]["name"] == "read_file")
    );
    assert!(
        !child_tools
            .iter()
            .any(|tool| tool["function"]["name"] == "bash_run")
    );
    let tail = fixture.journal.saved.lock().unwrap();
    assert_eq!(
        part(&tail[0], "tool-run_subagent")["output"]["stepCount"],
        12
    );
    while let Ok(event) = events.try_recv() {
        assert_ne!(event["type"], "approval");
    }
}

#[tokio::test(start_paused = true)]
async fn a_quiet_stream_checkpoints_partial_parts_then_abort_flushes_the_same_message() {
    let frame = sse(
        json!({
            "content": "Checking",
            "reasoning_content": "Inspect the source",
            "tool_calls": [{
                "index": 0, "id": "call_partial", "type": "function",
                "function": {"name": "read_file", "arguments": "{\"path\":\"src/"}
            }]
        }),
        None,
    );
    let (fixture, mut events) = Fixture::new(vec![Reply::PendingAfter(frame)]);
    let inspect_checkpoint = async {
        until(&mut events, |event| {
            event["type"] == "wire" && event["value"]["type"] == "toolCallDelta"
        })
        .await;
        let started = tokio::time::Instant::now();
        assert!(fixture.journal.saved.lock().unwrap().is_empty());
        fixture.journal.wait_for_checkpoint().await;
        assert_eq!(started.elapsed(), std::time::Duration::from_secs(1));
        let tail = fixture.journal.saved.lock().unwrap().clone();
        assert_eq!(part(&tail[0], "text")["text"], "Checking");
        assert_eq!(part(&tail[0], "reasoning")["text"], "Inspect the source");
        let tool = part(&tail[0], "tool-read_file");
        assert_eq!(tool["state"], "input-streaming");
        assert_eq!(tool["rawInput"], "{\"path\":\"src/");
        fixture.control.cancel();
        tail[0]["id"].clone()
    };
    let (result, checkpoint_id) = tokio::join!(fixture.turn(), inspect_checkpoint);
    assert_eq!(result.unwrap_err(), "turn cancelled");
    let tail = fixture.journal.saved.lock().unwrap();
    assert_eq!(tail.len(), 1);
    assert_eq!(tail[0]["id"], checkpoint_id);
    assert_eq!(tail[0]["metadata"]["error"], "turn cancelled");
    assert_eq!(
        part(&tail[0], "tool-read_file")["rawInput"],
        "{\"path\":\"src/"
    );
}

#[tokio::test(start_paused = true)]
async fn terminal_stream_flush_replaces_a_checkpoint_with_the_completed_message() {
    let (fixture, _) = Fixture::new(vec![Reply::CompletesAfter(sse(
        json!({"content": "Check"}),
        None,
    ))]);
    let inspect_checkpoint = async {
        fixture.journal.wait_for_checkpoint().await;
        let tail = fixture.journal.saved.lock().unwrap();
        assert_eq!(part(&tail[0], "text")["text"], "Check");
        tail[0]["id"].clone()
    };
    let (result, checkpoint_id) = tokio::join!(fixture.turn(), inspect_checkpoint);
    assert_eq!(result.unwrap().steps, 1);
    let tail = fixture.journal.saved.lock().unwrap();
    assert_eq!(tail.len(), 1);
    assert_eq!(tail[0]["id"], checkpoint_id);
    assert_eq!(part(&tail[0], "text")["text"], "Check done.");
    assert_eq!(tail[0]["metadata"]["finishReason"], "stop");
}

#[tokio::test]
async fn approval_survives_a_failed_result_save_and_a_failed_intent_save_prevents_dispatch() {
    for (failure, calls, saved) in [
        ("output-error", 0, "approval-requested"),
        ("output-available", 1, "output-error"),
    ] {
        let (mut fixture, mut events) = Fixture::new(vec![tool_call(
            1,
            "bash_run",
            &json!({"command":"echo ok"}),
        )]);
        fixture.journal.fail_tool_state = Some(failure);
        let approve = async {
            let event = until(&mut events, |e| e["type"] == "approval").await;
            fixture
                .control
                .decide(event["value"]["id"].as_str().unwrap(), true)
                .unwrap();
        };
        let (outcome, ()) = tokio::join!(fixture.turn(), approve);
        assert_eq!(outcome.unwrap_err(), "journal unavailable");
        assert_eq!(fixture.host.shell.lock().unwrap().len(), calls);
        let snapshot = fixture.journal.saved.lock().unwrap();
        let tool = part(&snapshot[0], "tool-bash_run");
        assert_eq!(tool["state"], saved);
        if calls == 1 {
            assert_eq!(tool["approval"]["approved"], true);
            assert!(
                tool["errorText"]
                    .as_str()
                    .unwrap()
                    .contains("outcome is unknown")
            );
        }
    }
}

#[tokio::test(start_paused = true)]
async fn retries_a_failed_checkpoint_while_the_stream_is_quiet() {
    let (fixture, mut events) = Fixture::new(vec![Reply::PendingAfter(sse(
        json!({"content":"partial"}),
        None,
    ))]);
    fixture
        .journal
        .fail_checkpoint_once
        .store(true, std::sync::atomic::Ordering::Relaxed);
    let inspect = async {
        until(&mut events, |e| e["type"] == "checkpointFailed").await;
        let failed_at = tokio::time::Instant::now();
        fixture.journal.wait_for_checkpoint().await;
        assert_eq!(failed_at.elapsed(), std::time::Duration::from_secs(2));
        assert_eq!(
            part(&fixture.journal.saved.lock().unwrap()[0], "text")["text"],
            "partial"
        );
        fixture.control.cancel();
    };
    let (result, ()) = tokio::join!(fixture.turn(), inspect);
    assert_eq!(result.unwrap_err(), "turn cancelled");
}

#[test]
fn labels_use_the_filename_for_either_path_separator() {
    for path in [r"C:\work\src\main.rs", "/work/src/main.rs"] {
        assert_eq!(
            label::step_label(&[json!({"type":"tool-read_file","input":{"path":path}})]).as_deref(),
            Some("Reading main.rs")
        );
    }
}
