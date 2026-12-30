use super::*;
use crate::wire::Decoder;

fn target() -> ModelTarget {
    let settings = serde_json::from_value(json!({"customEndpoints": [{
        "id":"aws", "name":"AWS", "baseURL":"", "contextLimit":128000,
        "modelId":"openai.gpt-oss-20b-1:0", "bedrock":{"profile":"work","region":"us-east-1"}
    }]}))
    .unwrap();
    resolve_model("compat-aws", &settings).unwrap()
}

#[tokio::test]
async fn bedrock_dispatches_only_a_complete_assistant_tool_step() {
    for (role, finish, done, valid) in [
        ("assistant", "tool_calls", true, true),
        ("user", "tool_calls", true, false),
        ("assistant", "length", true, false),
        ("assistant", "content_filter", true, false),
        ("assistant", "stop", true, false),
        ("assistant", "function_call", true, false),
        ("assistant", "tool_calls", false, false),
    ] {
        assert_dispatch(role, finish, done, None, valid).await;
    }
}

#[tokio::test]
async fn bedrock_rejects_a_malformed_tool_continuation() {
    for (delta, valid) in [
        (json!({"index":0, "function":{"arguments":""}}), true),
        (
            json!({"index":0, "id":"call_1", "function":{"name":"bash_run", "arguments":""}}),
            true,
        ),
        (
            json!({"index":0, "function":{"arguments":{"command":"changed"}}}),
            false,
        ),
        (
            json!({"index":1, "id":"bad", "function":{"name":"bash_run", "arguments":"{"}}),
            false,
        ),
        (
            json!({"index":1, "id":"call_1", "function":{"name":"bash_run", "arguments":"{}"}}),
            false,
        ),
        (
            json!({"index":0, "id":"other", "function":{"arguments":""}}),
            false,
        ),
        (
            json!({"index":0, "function":{"name":"other", "arguments":""}}),
            false,
        ),
    ] {
        assert_dispatch("assistant", "tool_calls", true, Some(delta), valid).await;
    }
}

async fn assert_dispatch(role: &str, finish: &str, done: bool, extra: Option<Value>, valid: bool) {
    let mut packets = vec![
        Ok(sse(json!({"role":role}), None)),
        Ok(sse(
            json!({"tool_calls":[{
                "index":0, "id":"call_1", "type":"function",
                "function":{"name":"bash_run", "arguments":"{\"command\":\"example\"}"}
            }]}),
            None,
        )),
    ];
    if let Some(delta) = &extra {
        packets.push(Ok(sse(json!({"tool_calls":[delta]}), None)));
    }
    packets.push(Ok(sse(json!({}), Some(finish))));
    if done {
        packets.push(Ok(Bytes::from_static(b"data: [DONE]\n\n")));
    }
    let (mut fixture, mut events) = Fixture::new(vec![Reply::Body(packets), complete()]);
    fixture.target = target();
    let turn = fixture.turn();
    tokio::pin!(turn);
    let outcome = loop {
        tokio::select! {
            result = &mut turn => break result,
            Some(event) = events.recv() => {
                if event["type"] == "approval" {
                    fixture.control.decide(event["value"]["id"].as_str().unwrap(), true).unwrap();
                }
            }
        }
    };
    assert_eq!(
        fixture.host.shell.lock().unwrap().len(),
        usize::from(valid),
        "{role} {finish} done={done} extra={extra:?}"
    );
    assert_eq!(outcome.is_ok(), valid);
    let requests = fixture.http.requests.lock().unwrap();
    assert_eq!(requests.len(), 1 + usize::from(valid));
    assert_eq!(requests[0]["stream_options"]["include_usage"], true);
    if valid {
        assert_eq!(
            requests[1]["messages"].as_array().unwrap().last().unwrap()["tool_call_id"],
            "call_1"
        );
    }
}

#[test]
fn bedrock_preserves_whitespace_across_many_deltas() {
    let hidden = sse(json!({"content":"<reasoning>hidden</reasoning>"}), None);
    let spaces = sse(json!({"content":"    "}), None);
    let mut decoder = Decoder::for_target(&target());
    assert!(decoder.push(&hidden).is_empty());
    for _ in 0..4096 {
        assert!(decoder.push(&spaces).is_empty());
    }
    let value = format!("{}return value", "    ".repeat(4096));
    let visible = decoder.push(&sse(json!({"content":"return value"}), Some("stop")));
    assert_eq!(visible, [WireEvent::TextDelta(value)]);
}

#[test]
fn bedrock_gpt_oss_separates_leading_reasoning_from_the_answer() {
    for (chunks, finish, expected) in [
        (
            vec![
                "<rea",
                "soning>hidden</rea",
                "soning>\n<reasoning>more</reasoning>",
                "OK <reasoning>sample</reasoning>",
            ],
            "stop",
            Some("OK <reasoning>sample</reasoning>"),
        ),
        (vec!["<rea", "dme>"], "stop", Some("<readme>")),
        (vec!["<reasoni"], "stop", Some("<reasoni")),
        (vec!["  code"], "stop", Some("  code")),
        (
            vec!["<reasoning>hidden</reasoning>", "    return value"],
            "stop",
            Some("    return value"),
        ),
        (
            vec![
                "<reasoning>hidden</reasoning>\n<reasoning>more</reasoning>",
                "\t",
                "return value",
            ],
            "stop",
            Some("\treturn value"),
        ),
        (
            vec!["<reasoning>hidden</reasoning>  <", "readme>"],
            "stop",
            Some("  <readme>"),
        ),
        (
            vec!["<reasoning>hidden</reasoning>\r", "\n\u{2003}", "<p>"],
            "stop",
            Some("\r\n\u{2003}<p>"),
        ),
        (
            vec!["<reasoning>hidden</reasoning>", "  <"],
            "stop",
            Some("  <"),
        ),
        (vec!["<reasoning>hidden"], "length", None),
        (vec!["<reasoning>"], "stop", None),
        (
            vec!["<reasoning>hidden</reasoning>\n<rea", "soning>"],
            "stop",
            None,
        ),
    ] {
        let mut decoder = Decoder::for_target(&target());
        let mut events = Vec::new();
        for text in chunks {
            events.extend(decoder.push(&sse(json!({"content":text}), None)));
        }
        events.extend(decoder.push(&sse(json!({}), Some(finish))));
        events.extend(decoder.push(b"data: [DONE]\n\n"));
        assert!(!format!("{events:?}").contains("hidden"));
        match expected {
            Some(answer) => {
                assert!(matches!(events.last(), Some(WireEvent::Finish { .. })));
                assert_eq!(decoder.assistant_parts()[0]["text"], answer);
                let visible: String = events
                    .iter()
                    .filter_map(|event| match event {
                        WireEvent::TextDelta(text) => Some(text.as_str()),
                        _ => None,
                    })
                    .collect();
                assert_eq!(visible, answer);
            }
            None => assert!(
                matches!(events.last(), Some(WireEvent::Error(message)) if finish != "length" || message.contains("length"))
            ),
        }
    }
}
