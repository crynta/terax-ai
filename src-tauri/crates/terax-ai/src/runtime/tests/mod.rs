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
struct JournalStub(Mutex<Vec<Value>>, tokio::sync::Notify);

impl Journal for JournalStub {
    fn save<'a>(&'a self, tail: &'a [Value]) -> BoxFuture<'a, Result<(), String>> {
        *self.0.lock().unwrap() = tail.to_owned();
        Box::pin(async { Ok(()) })
    }

    fn save_checkpoint<'a>(
        &'a self,
        tail: &'a [Value],
        partial: Value,
    ) -> BoxFuture<'a, Result<(), String>> {
        Box::pin(async move {
            let mut snapshot = tail.to_vec();
            snapshot.push(partial);
            self.save(&snapshot).await?;
            self.1.notify_one();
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
            let tail = fixture.journal.0.lock().unwrap().clone();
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
        let tail = fixture.journal.0.lock().unwrap();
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
        part(&fixture.journal.0.lock().unwrap()[0], "tool-bash_run")["state"],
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
        part(&fixture.journal.0.lock().unwrap()[0], "text")["text"],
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
    assert_eq!(fixture.journal.0.lock().unwrap().len(), 24);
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
    let tail = fixture.journal.0.lock().unwrap();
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
        assert!(fixture.journal.0.lock().unwrap().is_empty());
        fixture.journal.1.notified().await;
        assert_eq!(started.elapsed(), std::time::Duration::from_secs(1));
        let tail = fixture.journal.0.lock().unwrap().clone();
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
    let tail = fixture.journal.0.lock().unwrap();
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
        fixture.journal.1.notified().await;
        let tail = fixture.journal.0.lock().unwrap();
        assert_eq!(part(&tail[0], "text")["text"], "Check");
        tail[0]["id"].clone()
    };
    let (result, checkpoint_id) = tokio::join!(fixture.turn(), inspect_checkpoint);
    assert_eq!(result.unwrap().steps, 1);
    let tail = fixture.journal.0.lock().unwrap();
    assert_eq!(tail.len(), 1);
    assert_eq!(tail[0]["id"], checkpoint_id);
    assert_eq!(part(&tail[0], "text")["text"], "Check done.");
    assert_eq!(tail[0]["metadata"]["finishReason"], "stop");
}
