use serde_json::{Value, json};

use super::{
    Decoder, MODELS, ModelSettings, Protocol, StepRequest, Usage, WireEvent, encode,
    is_built_in_host, resolve_completion_model, resolve_model,
};

fn transcript(protocol: Protocol, frames: &[Value]) -> (Vec<WireEvent>, Vec<Value>) {
    let mut sse = String::from("\u{feff}: heartbeat\r\n\r\n");
    for value in frames {
        sse.push_str("data: ");
        sse.push_str(&value.to_string());
        sse.push_str("\r\n\r\n");
    }
    let mut decoder = Decoder::new(protocol);
    let mut events: Vec<_> = sse
        .as_bytes()
        .chunks(1)
        .flat_map(|chunk| decoder.push(chunk))
        .collect();
    events.extend(decoder.finish());
    (events, decoder.assistant_parts().to_vec())
}

fn request(model: &str, messages: &[Value], previous_response_id: Option<&str>) -> Value {
    let target = resolve_model(model, &ModelSettings::default()).unwrap();
    encode(
        &target,
        Some("test-key"),
        &StepRequest {
            stable_system: "stable",
            plan_system: Some("volatile"),
            messages,
            tools: &[
                json!({"name":"lookup", "description":"Look up", "parameters":{"type":"object"}}),
            ],
            previous_response_id,
            temperature: Some(0.25),
        },
    )
    .unwrap()
    .body
}

fn assistant_with_result(mut parts: Vec<Value>, output: Value) -> Value {
    for part in &mut parts {
        if part["toolCallId"].is_string() {
            part["state"] = json!("output-available");
            part["output"] = output.clone();
        }
    }
    json!({"role":"assistant", "parts":parts})
}

#[test]
fn anthropic_keeps_signed_and_redacted_blocks_and_caches_only_stable_and_tail() {
    let (events, parts) = transcript(
        Protocol::Anthropic,
        &[
            json!({"type":"message_start","message":{"usage":{"input_tokens":13,"cache_read_input_tokens":3,"cache_creation_input_tokens":4,"output_tokens":1}}}),
            json!({"type":"content_block_start","index":0,"content_block":{"type":"thinking","thinking":"","signature":""}}),
            json!({"type":"content_block_delta","index":0,"delta":{"type":"thinking_delta","thinking":"réfléchir"}}),
            json!({"type":"content_block_delta","index":0,"delta":{"type":"signature_delta","signature":"signed"}}),
            json!({"type":"content_block_delta","index":0,"delta":{"type":"signature_delta","signature":"-suffix"}}),
            json!({"type":"content_block_stop","index":0}),
            json!({"type":"content_block_start","index":1,"content_block":{"type":"redacted_thinking","data":"opaque"}}),
            json!({"type":"content_block_stop","index":1}),
            json!({"type":"content_block_start","index":2,"content_block":{"type":"tool_use","id":"toolu_a","name":"lookup","input":{}}}),
            json!({"type":"content_block_delta","index":2,"delta":{"type":"input_json_delta","partial_json":"{\"n\":"}}),
            json!({"type":"content_block_delta","index":2,"delta":{"type":"input_json_delta","partial_json":"1}"}}),
            json!({"type":"content_block_stop","index":2}),
            json!({"type":"message_delta","delta":{"stop_reason":"tool_use"},"usage":{"output_tokens":5}}),
            json!({"type":"message_stop"}),
        ],
    );
    assert_eq!(
        events[0],
        WireEvent::ReasoningDelta {
            text: "réfléchir".into(),
            metadata: None
        }
    );
    assert!(events.contains(&WireEvent::Usage(Usage {
        input_tokens: 20,
        output_tokens: 5,
        cached_input_tokens: 3
    })));
    let body = request(
        "claude-opus-4-8",
        &[
            json!({"role":"user","parts":[{"type":"text","text":"hi"}]}),
            assistant_with_result(parts, json!({"ok":true})),
        ],
        None,
    );
    assert_eq!(
        body["messages"][1]["content"][0]["signature"],
        "signed-suffix"
    );
    assert_eq!(body["messages"][1]["content"][1]["data"], "opaque");
    assert_eq!(
        body["messages"][2]["content"][0]["cache_control"]["type"],
        "ephemeral"
    );
    assert_eq!(body["system"][0]["cache_control"]["type"], "ephemeral");
    assert!(body["system"][1]["cache_control"].is_null());
    assert!(body["temperature"].is_null());
}

#[test]
fn responses_uses_developer_instructions_for_reasoning_models() {
    for model in [
        "gpt-6.3-astra",
        "gpt-6.2-sol",
        "gpt-6.1-terra",
        "gpt-6-luna",
        "gpt-5.4-mini",
    ] {
        let body = request(model, &[], None);
        assert_eq!(body["model"], model);
        assert_eq!(body["input"][0]["role"], "developer");
        assert_eq!(body["include"], json!(["reasoning.encrypted_content"]));
        assert!(body.get("temperature").is_none());
    }

    let body = request("gpt-4.1-mini", &[], None);
    assert_eq!(body["input"][0]["role"], "system");
    assert!(body.get("include").is_none());
    assert_eq!(body["temperature"], 0.25);
}

#[test]
fn responses_continuation_sends_only_tool_outputs_and_replays_encrypted_reasoning() {
    let (events, parts) = transcript(
        Protocol::Responses,
        &[
            json!({"type":"response.output_item.added","output_index":0,"item":{"type":"reasoning","id":"rs_first"}}),
            json!({"type":"response.reasoning_summary_text.delta","output_index":0,"item_id":"rs_first","delta":"Thinking"}),
            json!({"type":"response.output_item.done","output_index":0,"item":{"type":"reasoning","id":"rs_first","encrypted_content":"ciphertext"}}),
            json!({"type":"response.output_item.added","output_index":1,"item":{"type":"function_call","id":"fc_1","call_id":"lookup_1","name":"lookup","arguments":""}}),
            json!({"type":"response.function_call_arguments.delta","output_index":1,"delta":"{}"}),
            json!({"type":"response.output_item.done","output_index":1,"item":{"type":"function_call","id":"fc_1","call_id":"lookup_1","name":"lookup","arguments":"{}"}}),
            json!({"type":"response.completed","response":{"id":"resp_1","usage":{"input_tokens":30,"input_tokens_details":{"cached_tokens":11},"output_tokens":8}}}),
        ],
    );
    assert_eq!(
        events.last(),
        Some(&WireEvent::Finish {
            reason: "tool-calls".into(),
            response_id: Some("resp_1".into())
        })
    );
    let history = [assistant_with_result(parts, json!("tool answer"))];
    let body = request("gpt-5.4-mini", &history, Some("resp_1"));
    assert_eq!(body["previous_response_id"], "resp_1");
    assert_eq!(
        body["input"],
        json!([{"type":"function_call_output","call_id":"lookup_1","output":"tool answer"}])
    );
    let replay = request("gpt-5.4-mini", &history, None);
    assert_eq!(replay["input"][2]["encrypted_content"], "ciphertext");
    assert_eq!(
        replay["input"][3],
        json!({"type":"function_call","call_id":"lookup_1","name":"lookup","arguments":"{}"})
    );
}

#[test]
fn responses_full_history_replays_grouped_assistant_text_inline() {
    let (_, parts) = transcript(
        Protocol::Responses,
        &[
            json!({"type":"response.output_text.delta","output_index":0,"content_index":0,"item_id":"msg_old","delta":"first"}),
            json!({"type":"response.output_item.done","output_index":0,"item":{
                "type":"message","id":"msg_old","phase":"commentary",
                "content":[{"type":"output_text","text":"first"},{"type":"output_text","text":"second"}]
            }}),
            json!({"type":"response.output_item.done","output_index":1,"item":{
                "type":"message","id":"msg_final","phase":"final_answer",
                "content":[{"type":"output_text","text":"answer"}]
            }}),
            json!({"type":"response.completed","response":{"id":"resp_old"}}),
        ],
    );
    assert_eq!(parts[0]["providerMetadata"]["openai"]["itemId"], "msg_old");
    let replay = request(
        "gpt-5.4-mini",
        &[json!({"role":"assistant","parts":parts})],
        None,
    );
    assert_eq!(
        replay["input"].as_array().unwrap()[2..],
        [
            json!({"role":"assistant","phase":"commentary","content":[
                {"type":"output_text","text":"first"},{"type":"output_text","text":"second"}
            ]}),
            json!({"role":"assistant","phase":"final_answer","content":[{"type":"output_text","text":"answer"}]}),
        ]
    );
}

#[test]
fn responses_does_not_finalize_explicitly_incomplete_calls() {
    let item = json!({
        "type":"function_call","id":"fc_partial","call_id":"partial","name":"lookup",
        "status":"incomplete","arguments":"{}"
    });
    for terminal in [
        json!({"type":"response.output_item.done","output_index":0,"item":item}),
        json!({"type":"response.incomplete","response":{"output":[item]}}),
    ] {
        for started in [false, true] {
            let mut frames = Vec::new();
            if started {
                frames.push(
                    json!({"type":"response.output_item.added","output_index":0,"item":item}),
                );
            }
            frames.push(terminal.clone());
            let (events, parts) = transcript(Protocol::Responses, &frames);
            assert!(matches!(events.last(), Some(WireEvent::Error(_))));
            assert!(
                !events
                    .iter()
                    .any(|event| matches!(event, WireEvent::ToolCallReady { .. }))
            );
            assert!(parts.iter().all(|part| part["state"] != "input-available"));
        }
    }
}

#[test]
fn anthropic_usage_merges_omitted_and_explicit_zero_counters() {
    for (delta, input_tokens, cached_input_tokens) in [
        (json!({"input_tokens":13,"output_tokens":5}), 20, 3),
        (
            json!({"cache_read_input_tokens":0,"cache_creation_input_tokens":0,"output_tokens":5}),
            13,
            0,
        ),
    ] {
        let (events, _) = transcript(
            Protocol::Anthropic,
            &[
                json!({"type":"message_start","message":{"usage":{
                    "input_tokens":13,"cache_read_input_tokens":3,"cache_creation_input_tokens":4,"output_tokens":1
                }}}),
                json!({"type":"message_delta","delta":{"stop_reason":"end_turn"},"usage":delta}),
                json!({"type":"message_stop"}),
            ],
        );
        assert!(events.contains(&WireEvent::Usage(Usage {
            input_tokens,
            cached_input_tokens,
            output_tokens: 5,
        })));
    }
}

#[test]
fn compatible_interleaves_parallel_calls_and_folds_usage_after_finish_reason() {
    let (events, parts) = transcript(
        Protocol::Chat,
        &[
            json!({"choices":[{"index":0,"delta":{"content":"héllo","reasoning_content":"think","reasoning_details":[{"id":"r","data":"opaque"}]}}]}),
            json!({"choices":[{"index":0,"delta":{"tool_calls":[
                {"index":0,"id":"a","function":{"name":"lookup","arguments":"{\"value\":"}},
                {"index":1,"id":"b","function":{"name":"lookup","arguments":"{\"value\":"}}
            ]}}]}),
            json!({"choices":[{"index":0,"delta":{"tool_calls":[
            {"index":1,"function":{"arguments":"2}"}},
            {"index":0,"function":{"arguments":"1}"}}
        ]},"finish_reason":"tool_calls"}]}),
            json!({"choices":[],"x_groq":{"usage":{"prompt_tokens":22,"completion_tokens":10,"prompt_tokens_details":{"cached_tokens":8}}}}),
        ],
    );
    assert!(events.contains(&WireEvent::ToolCallReady {
        id: "a".into(),
        name: "lookup".into(),
        input: json!({"value":1})
    }));
    assert!(events.contains(&WireEvent::ToolCallReady {
        id: "b".into(),
        name: "lookup".into(),
        input: json!({"value":2})
    }));
    assert!(events.contains(&WireEvent::Usage(Usage {
        input_tokens: 22,
        output_tokens: 10,
        cached_input_tokens: 8
    })));
    let target = resolve_model(
        "openrouter-custom",
        &ModelSettings {
            openrouter_model_id: Some("vendor/model".into()),
            ..Default::default()
        },
    )
    .unwrap();
    let messages = [assistant_with_result(parts, json!("tool answer"))];
    let http = encode(
        &target,
        Some("test"),
        &StepRequest {
            stable_system: "stable",
            plan_system: None,
            messages: &messages,
            tools: &[],
            previous_response_id: None,
            temperature: None,
        },
    )
    .unwrap();
    assert_eq!(http.headers["http-referer"], "https://terax.ai");
    assert_eq!(http.headers["x-title"], "Terax");
    assert!(!http.allow_private);
    assert_eq!(
        http.body["messages"][1]["reasoning_details"][0]["data"],
        "opaque"
    );
}

#[test]
fn gemini_round_trips_signatures_with_correlated_tool_responses() {
    let (events, parts) = transcript(
        Protocol::Gemini,
        &[
            json!({"candidates":[{"index":0,"content":{"parts":[{"text":"thought","thought":true,"thoughtSignature":"reasoning-secret"},{"text":"answer","thoughtSignature":"text-secret"}]}}]}),
            json!({"candidates":[{"index":0,"content":{"parts":[{"functionCall":{"id":"call_model","name":"lookup","args":{"n":1}},"thoughtSignature":"fn-secret"},{"functionCall":{"name":"lookup","args":{"n":2}}}]},"finishReason":"STOP"}],"usageMetadata":{"promptTokenCount":33,"cachedContentTokenCount":2,"candidatesTokenCount":10,"thoughtsTokenCount":3}}),
        ],
    );
    assert!(events.contains(&WireEvent::Usage(Usage {
        input_tokens: 33,
        output_tokens: 13,
        cached_input_tokens: 2
    })));
    let body = request(
        "gemini-3.1-pro-preview",
        &[assistant_with_result(parts, json!({}))],
        None,
    );
    let model_parts = &body["contents"][0]["parts"];
    assert_eq!(model_parts[0]["thoughtSignature"], "reasoning-secret");
    assert_eq!(model_parts[1]["thoughtSignature"], "text-secret");
    assert_eq!(model_parts[2]["thoughtSignature"], "fn-secret");
    assert_eq!(
        body["contents"][1]["parts"][0]["functionResponse"]["id"],
        "call_model"
    );
    let generated_id = body["contents"][1]["parts"][1]["functionResponse"]["id"]
        .as_str()
        .unwrap();
    assert!(generated_id.starts_with("gemini_"));
    assert_eq!(model_parts[3]["functionCall"]["id"], generated_id);
}

#[test]
fn blank_completion_model_falls_back_to_the_configured_server_model() {
    let settings = ModelSettings {
        lmstudio_model_id: Some("loaded-model".into()),
        mlx_model_id: Some("mlx-model".into()),
        ollama_model_id: Some("ollama-model".into()),
        ..Default::default()
    };
    for (provider, model) in [
        ("lmstudio", "loaded-model"),
        ("mlx", "mlx-model"),
        ("ollama", "ollama-model"),
    ] {
        for requested in ["", "  "] {
            let target = resolve_completion_model(provider, requested, &settings).unwrap();
            assert_eq!(target.model_id, model, "{provider} {requested:?}");
        }
    }
    let explicit = resolve_completion_model("ollama", "explicit-model", &settings).unwrap();
    assert_eq!(explicit.model_id, "explicit-model");
}

#[test]
fn blank_completion_model_does_not_select_a_catalogue_or_compatible_model() {
    let settings = ModelSettings {
        openai_compatible_base_url: Some("https://example.invalid/v1".into()),
        openai_compatible_model_id: Some("configured-model".into()),
        ..Default::default()
    };
    for provider in ["mistral", "openai-compatible"] {
        for requested in ["", "  "] {
            let error = resolve_completion_model(provider, requested, &settings).unwrap_err();
            assert!(error.0.contains("no model ID"), "{provider}: {error}");
        }
    }
}

#[test]
fn local_providers_use_their_own_server_and_runtime_model() {
    let settings = ModelSettings {
        lmstudio_base_url: Some("  http://localhost:9001/studio%20dev/v1/ \r\n".into()),
        lmstudio_model_id: Some(" studio-model ".into()),
        mlx_base_url: Some("http://localhost:9002/mlx/v1/".into()),
        mlx_model_id: Some("mlx-model".into()),
        ollama_base_url: Some("http://localhost:9003/v1".into()),
        ollama_model_id: Some("ollama-model:latest".into()),
        ..Default::default()
    };
    for (provider, model, base) in [
        (
            "lmstudio",
            "studio-model",
            "http://localhost:9001/studio%20dev/v1",
        ),
        ("mlx", "mlx-model", "http://localhost:9002/mlx/v1"),
        ("ollama", "ollama-model:latest", "http://localhost:9003/v1"),
    ] {
        let id = format!("{provider}-local");
        let missing = resolve_model(&id, &ModelSettings::default()).unwrap_err();
        assert!(missing.0.contains("no model ID"), "{id}: {missing}");
        let target = resolve_model(&id, &settings).unwrap();
        assert_eq!(target.provider, provider);
        assert_eq!(target.protocol, Protocol::Chat);
        assert_eq!(target.model_id, model);
        assert_eq!(target.base_url, base);
        assert!(target.keyring_account.is_none());
        assert!(!target.key_required);
    }
}

#[test]
fn missing_or_incomplete_endpoints_never_use_another_configured_model() {
    let settings: ModelSettings = serde_json::from_value(json!({
        "openaiCompatibleBaseURL": "https://legacy.example.test/v1",
        "openaiCompatibleModelId": "legacy",
        "customEndpoints": [
            {"id":"ready","name":"Ready","baseURL":"https://ready.example.test/v1","modelId":"ready","contextLimit":4096},
            {"id":"blank","name":"Blank","baseURL":"https://blank.example.test/v1","modelId":"  ","contextLimit":4096},
            {"id":"offline","name":"Offline","baseURL":" ","modelId":"local","contextLimit":4096},
            {"id":"empty","name":"Empty","baseURL":" / ","modelId":"local","contextLimit":4096}
        ]
    })).unwrap();
    for (id, reason) in [
        ("compat-removed", "not found"),
        ("compat-blank", "no model ID"),
        ("compat-offline", "no base URL"),
        ("compat-empty", "no base URL"),
        ("unknown-provider-model", "Unknown assistant model"),
    ] {
        let error = resolve_model(id, &settings).unwrap_err();
        assert!(error.0.contains(reason), "{id}: {error}");
    }
}

#[test]
fn endpoint_policy_and_keys_follow_the_typescript_configuration() {
    let settings: ModelSettings = serde_json::from_value(json!({"customEndpoints":[
        {"id":"nightly","name":"Nightly","baseURL":" http://127.0.0.1:8888/v1/ \n","modelId":" my-model ","contextLimit":4800},
        {"id":"other","name":"Other","baseURL":"https://example.test/v1","modelId":"other","contextLimit":4800}
    ]})).unwrap();
    let target = resolve_model("compat-nightly", &settings).unwrap();
    assert_eq!(
        target.keyring_account.as_deref(),
        Some("compat-nightly-api-key")
    );
    assert_eq!(
        resolve_model("compat-other", &settings)
            .unwrap()
            .keyring_account
            .as_deref(),
        Some("compat-other-api-key")
    );
    assert_eq!(target.context_limit, 4800);
    let http = encode(
        &target,
        None,
        &StepRequest {
            stable_system: "stable",
            plan_system: None,
            messages: &[],
            tools: &[],
            previous_response_id: None,
            temperature: None,
        },
    )
    .unwrap();
    assert!(http.allow_private);
    assert_eq!(http.url, "http://127.0.0.1:8888/v1/chat/completions");
    assert_eq!(http.body["model"], "my-model");
    assert!(!http.headers.contains_key("authorization"));
}

#[test]
fn split_sse_and_midstream_error_do_not_finalize_partial_tool_calls() {
    let mut decoder = Decoder::new(Protocol::Chat);
    assert_eq!(decoder.push(b": hello\rdata: {\"choices\":[\r"), Vec::new());
    assert_eq!(
        decoder.push(b"data: {\"index\":0,\"delta\":{\"content\":\"ok\"}}]}\r\r"),
        vec![WireEvent::TextDelta("ok".into())]
    );
    let tool = decoder.push(b"data: {\"choices\":[{\"index\":0,\"delta\":{\"tool_calls\":[{\"index\":0,\"id\":\"call_partial\",\"function\":{\"name\":\"lookup\",\"arguments\":\"{\"}}]}}]}\n\n");
    assert!(matches!(
        tool.as_slice(),
        [
            WireEvent::ToolCallStart { .. },
            WireEvent::ToolCallDelta { .. }
        ]
    ));
    assert!(
        matches!(decoder.push(b"event: error\ndata: {\"message\":\"secret\"}\n\n").as_slice(), [WireEvent::Error(message)] if !message.contains("secret"))
    );
    assert!(decoder.finish().is_empty());
    let parts = decoder.snapshot_parts();
    assert_eq!(parts[1]["state"], "input-streaming");
    assert_eq!(parts[1]["rawInput"], "{");

    let mut truncated = Decoder::new(Protocol::Anthropic);
    truncated
        .push(b"data: {\"type\":\"message_delta\",\"delta\":{\"stop_reason\":\"tool_use\"}}\n\n");
    assert!(matches!(
        truncated.finish().as_slice(),
        [WireEvent::Error(_)]
    ));
}

#[test]
fn invalid_tool_arguments_preserve_partial_input_and_metadata() {
    let partial = "{\"value\":";
    let mut decoder = Decoder::new(Protocol::Responses);
    for frame in [
        json!({"type":"response.output_item.added","output_index":0,"item":{
            "type":"function_call","id":"fc_partial","call_id":"partial","name":"lookup","arguments":""
        }}),
        json!({"type":"response.function_call_arguments.delta","output_index":0,"delta":partial}),
    ] {
        decoder.push(format!("data: {frame}\n\n").as_bytes());
    }
    let terminal = json!({"type":"response.output_item.done","output_index":0,"item":{
        "type":"function_call","call_id":"partial","name":"lookup","status":"completed"
    }});
    let error = decoder.push(format!("data: {terminal}\n\n").as_bytes());
    assert!(matches!(error.as_slice(), [WireEvent::Error(_)]));
    let parts = decoder.snapshot_parts();
    assert_eq!(parts[0]["state"], "input-streaming");
    assert_eq!(parts[0]["rawInput"], partial);
    assert_eq!(
        parts[0]["callProviderMetadata"]["openai"]["itemId"],
        "fc_partial"
    );
}

#[test]
fn xai_ignores_repeated_reasoning_without_losing_tool_deltas() {
    let target = resolve_model("grok-4.5", &ModelSettings::default()).unwrap();
    let mut decoder = Decoder::for_target(&target);
    let mut events = decoder.push(b"data: {\"id\":\"a\",\"choices\":[{\"index\":0,\"delta\":{\"reasoning_content\":\"think\"}}]}\n\n");
    events.extend(decoder.push(b"data: {\"id\":\"a\",\"choices\":[{\"index\":0,\"delta\":{\"reasoning_content\":\"think\",\"tool_calls\":[{\"index\":0,\"id\":\"lookup_a\",\"function\":{\"name\":\"lookup\",\"arguments\":\"{}\"}}]},\"finish_reason\":\"tool_calls\"}]}\n\n"));
    events.extend(decoder.push(b"data: [DONE]\n\n"));
    assert_eq!(
        events
            .iter()
            .filter(|event| matches!(event, WireEvent::ReasoningDelta { .. }))
            .count(),
        1
    );
    assert!(
        events
            .iter()
            .any(|event| matches!(event, WireEvent::ToolCallReady { .. }))
    );
}

#[test]
fn responses_preserves_grouping_of_migrated_messages_tools_and_images() {
    let history = [
        json!({"role":"user", "parts":[
            {"type":"text","text":"look at this"},
            {"type":"file","url":"data:image/png;base64,YQ==","mediaType":"image/png"}
        ]}),
        json!({"role":"assistant", "parts":[
            {"type":"text","text":"It looks like"},
            {"type":"text","text":"a small image"},
            {"type":"tool-lookup","state":"output-available","toolCallId":"local_42","input":{"count":1},"output":"one item"}
        ]}),
        json!({"role":"user", "parts":[{"type":"text","text":"thanks"}]}),
    ];
    let body = request("gpt-5.4-mini", &history, None);
    assert_eq!(
        body["input"],
        json!([
            {"role":"developer","content":"stable"},
            {"role":"developer","content":"volatile"},
            {"role":"user","content":[
                {"type":"input_text","text":"look at this"},
                {"type":"input_image","image_url":"data:image/png;base64,YQ==","detail":"auto"}
            ]},
            {"role":"assistant","content":[
                {"type":"output_text","text":"It looks like"},
                {"type":"output_text","text":"a small image"}
            ]},
            {"type":"function_call","call_id":"local_42","name":"lookup","arguments":"{\"count\":1}"},
            {"type":"function_call_output","call_id":"local_42","output":"one item"},
            {"role":"user","content":[{"type":"input_text","text":"thanks"}]}
        ])
    );
}

#[test]
fn chat_route_transcripts_finish_once_and_preserve_provider_usage() {
    struct Route {
        model: &'static str,
        url: &'static str,
        private: bool,
        opening_delta: Value,
        usage: Value,
        cached: Option<u64>,
        done: bool,
    }

    let standard = || json!({"usage":{"prompt_tokens":27,"completion_tokens":5,"prompt_tokens_details":{"cached_tokens":3}}});
    let routes = [
        Route {
            model: "grok-4.5",
            url: "https://api.x.ai/v1/chat/completions",
            private: false,
            opening_delta: json!({"reasoning_content":"reason","content":"text"}),
            usage: standard(),
            cached: Some(3),
            done: true,
        },
        Route {
            model: "gpt-oss-120b",
            url: "https://api.cerebras.ai/v1/chat/completions",
            private: false,
            opening_delta: json!({"reasoning":"reason","content":"text"}),
            usage: standard(),
            cached: Some(3),
            done: true,
        },
        Route {
            model: "openai/gpt-oss-120b",
            url: "https://api.groq.com/openai/v1/chat/completions",
            private: false,
            opening_delta: json!({"reasoning":"reason","content":"text"}),
            usage: json!({"x_groq":{"usage":{"prompt_tokens":27,"completion_tokens":5,"prompt_tokens_details":{"cached_tokens":3}}}}),
            cached: Some(3),
            done: true,
        },
        Route {
            model: "deepseek-reasoner",
            url: "https://api.deepseek.com/chat/completions",
            private: false,
            opening_delta: json!({"reasoning_content":"reason","content":"text"}),
            usage: json!({"usage":{"prompt_tokens":27,"completion_tokens":5,"prompt_cache_hit_tokens":4,"prompt_cache_miss_tokens":23}}),
            cached: Some(4),
            done: true,
        },
        Route {
            model: "mistral-large-latest",
            url: "https://api.mistral.ai/v1/chat/completions",
            private: false,
            opening_delta: json!({"content":"text"}),
            usage: json!({"usage":{"prompt_tokens":27,"completion_tokens":5}}),
            cached: Some(0),
            done: true,
        },
        Route {
            model: "openrouter-custom",
            url: "https://openrouter.ai/api/v1/chat/completions",
            private: false,
            opening_delta: json!({"reasoning":"reason","reasoning_details":[{"format":"openai-responses-v1","type":"reasoning.encrypted","data":"ciphertext"}],"content":"text"}),
            usage: standard(),
            cached: Some(3),
            done: true,
        },
        Route {
            model: "openai-compatible-custom",
            url: "https://legacy.example.test/v1/chat/completions",
            private: true,
            opening_delta: json!({"content":"text"}),
            usage: standard(),
            cached: Some(3),
            done: false,
        },
        Route {
            model: "compat-private",
            url: "http://127.0.0.1:7777/v1/chat/completions",
            private: true,
            opening_delta: json!({"reasoning_content":"reason","content":"text"}),
            usage: json!({}),
            cached: None,
            done: true,
        },
        Route {
            model: "lmstudio-local",
            url: "http://localhost:1234/v1/chat/completions",
            private: true,
            opening_delta: json!({"content":"text"}),
            usage: json!({"usage":{"prompt_tokens":27,"completion_tokens":5}}),
            cached: Some(0),
            done: true,
        },
        Route {
            model: "mlx-local",
            url: "http://127.0.0.1:8080/v1/chat/completions",
            private: true,
            opening_delta: json!({"content":"text"}),
            usage: json!({}),
            cached: None,
            done: false,
        },
        Route {
            model: "ollama-local",
            url: "http://localhost:11434/v1/chat/completions",
            private: true,
            opening_delta: json!({"content":"text"}),
            usage: json!({}),
            cached: None,
            done: true,
        },
    ];
    let settings = serde_json::from_value(json!({
        "openrouterModelId":"vendor/model",
        "openaiCompatibleModelId":"legacy-model",
        "openaiCompatibleBaseURL":"https://legacy.example.test/v1",
        "customEndpoints":[{"id":"private","name":"Private","baseURL":"http://127.0.0.1:7777/v1","modelId":"private-model","contextLimit":32000}],
        "lmstudioModelId":"loaded-model",
        "mlxModelId":"mlx-model",
        "ollamaModelId":"ollama-model"
    })).unwrap();
    for route in routes {
        let target = resolve_model(route.model, &settings).unwrap();
        let request = encode(
            &target,
            Some("fixture-key"),
            &StepRequest {
                stable_system: "stable",
                plan_system: None,
                messages: &[],
                tools: &[],
                previous_response_id: None,
                temperature: None,
            },
        )
        .unwrap();
        assert_eq!(request.url, route.url);
        assert_eq!(request.allow_private, route.private);
        assert_eq!(
            request.body["stream_options"]["include_usage"] == true,
            target.provider == "xai"
        );
        assert_eq!(
            request.headers.contains_key("authorization"),
            !matches!(target.provider, "lmstudio" | "mlx" | "ollama")
        );

        let frames = [
            json!({"id":"turn","choices":[{"index":0,"delta":route.opening_delta}]}),
            json!({"id":"turn","choices":[{"index":0,"delta":{"tool_calls":[{"index":0,"id":"lookup_1","type":"function","function":{"name":"lookup","arguments":"{\"number\":"}}]}}]}),
            json!({"id":"turn","choices":[{"index":0,"delta":{"tool_calls":[{"index":0,"function":{"arguments":"7}"}}]},"finish_reason":"tool_calls"}]}),
        ];
        let mut usage = route.usage.clone();
        usage["choices"] = json!([]);
        let mut decoder = Decoder::for_target(&target);
        let mut events = Vec::new();
        // Compatible servers can include usage in more than one chunk. Each value
        // is cumulative provider accounting and must be observed only once.
        for event in frames.iter().chain([&usage, &usage]) {
            for bytes in format!("data: {event}\n\n").as_bytes().chunks(13) {
                events.extend(decoder.push(bytes));
            }
        }
        if route.done {
            events.extend(decoder.push(b"data: [DONE]\n\n"));
        }
        events.extend(decoder.finish());
        assert!(decoder.finish().is_empty(), "{}", route.model);
        assert_eq!(
            events.last(),
            Some(&WireEvent::Finish {
                reason: "tool-calls".into(),
                response_id: None
            }),
            "{} {events:?}",
            route.model
        );
        assert_eq!(
            events
                .iter()
                .filter(|event| matches!(event, WireEvent::Finish { .. }))
                .count(),
            1,
            "{}",
            route.model
        );
        assert!(
            events.contains(&WireEvent::TextDelta("text".into())),
            "{}",
            route.model
        );
        assert!(
            events.contains(&WireEvent::ToolCallReady {
                id: "lookup_1".into(),
                name: "lookup".into(),
                input: json!({"number":7})
            }),
            "{}",
            route.model
        );
        let observed_usage: Vec<_> = events
            .iter()
            .filter_map(|event| match event {
                WireEvent::Usage(usage) => Some(*usage),
                _ => None,
            })
            .collect();
        assert_eq!(
            observed_usage,
            route
                .cached
                .map(|cached_input_tokens| Usage {
                    input_tokens: 27,
                    output_tokens: 5,
                    cached_input_tokens,
                })
                .into_iter()
                .collect::<Vec<_>>(),
            "{}",
            route.model
        );
        if route.opening_delta.get("reasoning").is_some()
            || route.opening_delta.get("reasoning_content").is_some()
        {
            assert!(events.iter().any(|event| matches!(event, WireEvent::ReasoningDelta { text, .. } if text == "reason")), "{}", route.model);
        }
        if route.model == "openrouter-custom" {
            assert_eq!(
                decoder.assistant_parts()[0]["providerMetadata"]["openrouter"]["reasoning_details"]
                    [0]["data"],
                "ciphertext"
            );
        }
    }
}

#[test]
fn only_the_hosts_written_into_terax_count_as_built_in() {
    for model in MODELS {
        let Ok(target) = resolve_model(model.id, &ModelSettings::default()) else {
            continue;
        };
        let host = target.base_url.split('/').nth(2).unwrap();
        let entered = matches!(
            target.provider,
            "openai-compatible" | "lmstudio" | "mlx" | "ollama"
        );
        assert_eq!(is_built_in_host(host), !entered, "{host}");
    }
    assert!(is_built_in_host("openrouter.ai"));
    for host in ["localhost", "api.openai.com.example.test", "example.test"] {
        assert!(!is_built_in_host(host));
    }
}
