use std::collections::{BTreeMap, BTreeSet};

use serde_json::{Value, json};

use super::{BedrockProfile, ModelTarget, Protocol, WireError};

pub struct HttpRequest {
    pub url: String,
    pub headers: BTreeMap<String, String>,
    pub body: Value,
    pub allow_private: bool,
    pub bedrock: Option<BedrockProfile>,
}

#[derive(Clone, Copy)]
pub struct StepRequest<'a> {
    pub stable_system: &'a str,
    pub plan_system: Option<&'a str>,
    pub messages: &'a [Value],
    pub tools: &'a [Value],
    pub previous_response_id: Option<&'a str>,
    pub temperature: Option<f64>,
}

pub fn encode(
    target: &ModelTarget,
    key: Option<&str>,
    step: &StepRequest<'_>,
) -> Result<HttpRequest, WireError> {
    if step
        .messages
        .iter()
        .any(|message| role(message) == "system")
    {
        return Err(WireError(
            "System messages are forbidden in conversation history".into(),
        ));
    }
    let mut headers = BTreeMap::from([
        ("content-type".into(), "application/json".into()),
        ("accept".into(), "text/event-stream".into()),
    ]);
    let key = key.filter(|key| !key.is_empty());
    if target.key_required && key.is_none() {
        return Err(WireError(format!(
            "No API key configured for {}",
            target.provider
        )));
    }
    if let Some(key) = key.filter(|_| target.keyring_account.is_some()) {
        let (name, value) = match target.protocol {
            Protocol::Anthropic => ("x-api-key", key.into()),
            Protocol::Gemini => ("x-goog-api-key", key.into()),
            Protocol::Responses | Protocol::Chat => ("authorization", format!("Bearer {key}")),
        };
        headers.insert(name.into(), value);
    }
    let allow_private = matches!(
        target.provider,
        "openai-compatible" | "lmstudio" | "mlx" | "ollama"
    );
    if target.provider == "openrouter" {
        headers.insert("http-referer".into(), "https://terax.ai".into());
        headers.insert("x-title".into(), "Terax".into());
    }
    let mut body = match target.protocol {
        Protocol::Anthropic => {
            headers.insert("anthropic-version".into(), "2023-06-01".into());
            anthropic(target, step)?
        }
        Protocol::Responses => responses(target, step)?,
        Protocol::Chat => chat(target, step)?,
        Protocol::Gemini => gemini(target, step)?,
    };
    let temperature = step
        .temperature
        .filter(|value| value.is_finite() && target.supports_temperature);
    let path = match target.protocol {
        Protocol::Anthropic => "/messages".into(),
        Protocol::Responses => "/responses".into(),
        Protocol::Chat => "/chat/completions".into(),
        Protocol::Gemini => format!(
            "/models/{}:streamGenerateContent?alt=sse",
            path_segment(&target.model_id)
        ),
    };
    if target.protocol == Protocol::Gemini {
        if let Some(temperature) = temperature {
            body["generationConfig"] = json!({"temperature": temperature});
        }
    } else {
        body["model"] = json!(target.model_id);
        body["stream"] = json!(true);
        if let Some(temperature) = temperature {
            body["temperature"] = json!(temperature);
        }
    }
    Ok(HttpRequest {
        url: format!("{}{path}", target.base_url),
        bedrock: target.bedrock.clone(),
        headers,
        body,
        allow_private,
    })
}

fn path_segment(id: &str) -> String {
    use std::fmt::Write;
    let mut escaped = String::new();
    for byte in id.bytes() {
        if byte.is_ascii_alphanumeric() || matches!(byte, b'-' | b'_' | b'.' | b'~') {
            escaped.push(char::from(byte));
        } else {
            let _ = write!(escaped, "%{byte:02X}");
        }
    }
    escaped
}

fn values(value: &Value) -> impl Iterator<Item = &Value> {
    value.as_array().into_iter().flatten()
}

fn role(message: &Value) -> &str {
    message["role"].as_str().unwrap_or_default()
}

fn part_type(part: &Value) -> &str {
    part["type"].as_str().unwrap_or_default()
}

fn text(part: &Value) -> &str {
    part["text"].as_str().unwrap_or_default()
}

fn metadata<'a>(part: &'a Value, provider: &str) -> &'a Value {
    [
        &part["providerMetadata"],
        &part["callProviderMetadata"],
        &part["providerOptions"],
    ]
    .into_iter()
    .find_map(|value| value.get(provider))
    .unwrap_or(&Value::Null)
}

fn system_strings<'a>(step: &StepRequest<'a>) -> impl Iterator<Item = &'a str> {
    std::iter::once(step.stable_system).chain(step.plan_system)
}

struct Call<'a> {
    id: &'a str,
    name: &'a str,
    input: &'a Value,
    output: Option<Value>,
    is_error: bool,
}

fn call(part: &Value) -> Option<Call<'_>> {
    let id = part["toolCallId"].as_str()?;
    let name = match part_type(part) {
        "dynamic-tool" => part["toolName"].as_str()?,
        kind => kind.strip_prefix("tool-")?,
    };
    let (output, is_error) = match part["state"].as_str()? {
        "output-available" => (Some(part["output"].clone()), false),
        "output-error" => (Some(part["errorText"].clone()), true),
        "output-denied" => (
            Some(json!(
                part["approval"]["reason"]
                    .as_str()
                    .unwrap_or("Tool execution denied.")
            )),
            true,
        ),
        _ => return None,
    };
    Some(Call {
        id,
        name,
        input: part
            .get("input")
            .or_else(|| part.get("rawInput"))
            .unwrap_or(&Value::Null),
        output,
        is_error,
    })
}

fn output_text(output: &Value) -> String {
    output
        .as_str()
        .map_or_else(|| output.to_string(), str::to_owned)
}

fn image_url(part: &Value) -> Result<&str, WireError> {
    let url = part["url"]
        .as_str()
        .filter(|url| !url.is_empty())
        .ok_or_else(|| WireError("Image attachment is missing its URL".into()))?;
    if !url.starts_with("data:image/") {
        return Err(WireError(
            "Image attachments must be embedded image data".into(),
        ));
    }
    Ok(url)
}

fn image_data(part: &Value) -> Result<(&str, &str), WireError> {
    image_url(part)?
        .strip_prefix("data:")
        .and_then(|url| url.split_once(";base64,"))
        .ok_or_else(|| WireError("Image attachment is missing base64 data".into()))
}

fn is_image(part: &Value) -> bool {
    part_type(part) == "file"
        && part["mediaType"]
            .as_str()
            .is_some_and(|mime| mime.starts_with("image/"))
}

fn set_tools(body: &mut Value, tools: &[Value], mut encode: impl FnMut(&Value) -> Value) {
    if !tools.is_empty() {
        body["tools"] = Value::Array(tools.iter().map(&mut encode).collect());
    }
}

fn anthropic(target: &ModelTarget, step: &StepRequest<'_>) -> Result<Value, WireError> {
    let ephemeral = json!({"type": "ephemeral"});
    let system: Vec<_> = system_strings(step)
        .enumerate()
        .map(|(index, text)| {
            let mut block = json!({"type": "text", "text": text});
            if index == 0 {
                block["cache_control"] = ephemeral.clone();
            }
            block
        })
        .collect();
    let mut messages = Vec::new();
    for message in step.messages {
        let role = role(message);
        if !matches!(role, "user" | "assistant") {
            continue;
        }
        let mut blocks = Vec::new();
        let mut results = Vec::new();
        for part in values(&message["parts"]) {
            match part_type(part) {
                "text" if !text(part).is_empty() => {
                    blocks.push(json!({"type": "text", "text": text(part)}))
                }
                "reasoning" if role == "assistant" && target.keeps_reasoning => {
                    let meta = metadata(part, "anthropic");
                    if let Some(signature) = meta["signature"].as_str() {
                        blocks.push(json!({"type": "thinking", "thinking": text(part), "signature": signature}));
                    } else if let Some(data) = meta["redactedData"].as_str() {
                        blocks.push(json!({"type": "redacted_thinking", "data": data}));
                    }
                }
                _ if role == "user" && is_image(part) => {
                    let (media_type, data) = image_data(part)?;
                    blocks.push(json!({"type": "image", "source": {"type": "base64", "media_type": media_type, "data": data}}));
                }
                _ if role == "assistant" => {
                    if let Some(call) = call(part) {
                        blocks.push(json!({"type": "tool_use", "id": call.id, "name": call.name, "input": call.input}));
                        if let Some(output) = call.output {
                            results.push(json!({"type": "tool_result", "tool_use_id": call.id, "content": output_text(&output), "is_error": call.is_error}));
                        }
                    }
                }
                _ => {}
            }
        }
        push_blocks(&mut messages, role, "content", blocks);
        push_blocks(&mut messages, "user", "content", results);
    }
    if let Some(last) = messages
        .last_mut()
        .and_then(|message| message["content"].as_array_mut())
        .and_then(|parts| {
            parts
                .last_mut()
                .filter(|part| !matches!(part_type(part), "thinking" | "redacted_thinking"))
        })
    {
        last["cache_control"] = ephemeral;
    }
    let max_tokens = if target.model_id == "claude-haiku-4-5" {
        64_000
    } else {
        128_000
    };
    let mut body = json!({"system": system, "messages": messages, "max_tokens": max_tokens});
    set_tools(&mut body, step.tools, |tool| {
        json!({
            "name": tool["name"], "description": tool["description"], "input_schema": tool["parameters"]
        })
    });
    Ok(body)
}

fn push_blocks(messages: &mut Vec<Value>, role: &str, key: &str, blocks: Vec<Value>) {
    if blocks.is_empty() {
        return;
    }
    if let Some(last) = messages
        .last_mut()
        .filter(|message| message["role"] == role && message["phase"].is_null())
        && let Some(parts) = last[key].as_array_mut()
    {
        parts.extend(blocks);
    } else {
        messages.push(json!({"role": role, (key): blocks}));
    }
}

fn responses(target: &ModelTarget, step: &StepRequest<'_>) -> Result<Value, WireError> {
    let mut input = Vec::new();
    let mut seen_items = BTreeSet::new();
    let previous_id = step.previous_response_id;
    let reasoning = target.keeps_reasoning || target.model_id.starts_with("gpt-5");
    if previous_id.is_none() {
        let role = if reasoning { "developer" } else { "system" };
        input.extend(system_strings(step).map(|text| json!({"role": role, "content":text})));
    }
    let messages = if previous_id.is_some() {
        &step.messages[step.messages.len().saturating_sub(1)..]
    } else {
        step.messages
    };
    for message in messages {
        let role = role(message);
        if !matches!(role, "user" | "assistant") {
            continue;
        }
        let mut items = Vec::new();
        let mut text_items = BTreeMap::<&str, usize>::new();
        let mut last_identified_text = None;
        let mut results = Vec::new();
        for part in values(&message["parts"]) {
            if previous_id.is_none() {
                let meta = metadata(part, "openai");
                let item_id = meta["itemId"].as_str();
                match part_type(part) {
                    "text" if role == "user" => push_blocks(
                        &mut items,
                        "user",
                        "content",
                        vec![json!({"type": "input_text", "text": text(part)})],
                    ),
                    "text" => {
                        let content = json!({"type": "output_text", "text": text(part)});
                        if let Some(&index) = item_id.and_then(|id| text_items.get(id)) {
                            items[index]["content"]
                                .as_array_mut()
                                .expect("assistant content")
                                .push(content);
                        } else if item_id.is_none()
                            && meta["phase"].is_null()
                            && last_identified_text != items.len().checked_sub(1)
                        {
                            push_blocks(&mut items, "assistant", "content", vec![content]);
                        } else {
                            if let Some(id) = item_id {
                                text_items.insert(id, items.len());
                                last_identified_text = Some(items.len());
                            }
                            let mut message = json!({"role":"assistant","content":[content]});
                            if let Some(phase) = meta["phase"].as_str() {
                                message["phase"] = json!(phase);
                            }
                            items.push(message);
                        }
                    }
                    "reasoning" if role == "assistant" => {
                        // Local replay can only carry reasoning that the provider made portable.
                        if let Some(encrypted) = meta["reasoningEncryptedContent"].as_str() {
                            let mut item = json!({"type":"reasoning", "encrypted_content":encrypted, "summary":[]});
                            if let Some(id) = item_id {
                                if !seen_items.insert(id) {
                                    continue;
                                }
                                item["id"] = json!(id);
                            }
                            if !text(part).is_empty() {
                                item["summary"] =
                                    json!([{"type":"summary_text", "text":text(part)}]);
                            }
                            items.push(item);
                        }
                    }
                    _ if role == "user" && is_image(part) => push_blocks(
                        &mut items,
                        "user",
                        "content",
                        vec![
                            json!({"type": "input_image", "image_url": image_url(part)?, "detail": "auto"}),
                        ],
                    ),
                    _ => {}
                }
            }
            if role == "assistant"
                && let Some(call) = call(part)
            {
                if previous_id.is_none() {
                    let arguments = if call.input.is_null() {
                        "{}".into()
                    } else {
                        call.input.to_string()
                    };
                    items.push(json!({"type": "function_call", "call_id": call.id, "name": call.name, "arguments": arguments}));
                }
                if let Some(output) = call.output {
                    results.push(json!({"type": "function_call_output", "call_id": call.id, "output": output_text(&output)}));
                }
            }
        }
        input.extend(items);
        input.extend(results);
    }
    let mut body = json!({"input": input, "store": true});
    if reasoning {
        body["include"] = json!(["reasoning.encrypted_content"]);
    }
    if let Some(previous_id) = previous_id {
        body["previous_response_id"] = json!(previous_id);
        body["instructions"] = json!(system_strings(step).collect::<Vec<_>>().join("\n\n"));
    }
    set_tools(&mut body, step.tools, |tool| {
        json!({
            "type":"function", "name":tool["name"], "description":tool["description"], "parameters":tool["parameters"]
        })
    });
    Ok(body)
}

fn chat(target: &ModelTarget, step: &StepRequest<'_>) -> Result<Value, WireError> {
    let mut messages: Vec<Value> = system_strings(step)
        .map(|text| json!({"role": "system", "content": text}))
        .collect();
    for message in step.messages {
        let role = role(message);
        if !matches!(role, "user" | "assistant") {
            continue;
        }
        let mut content = Vec::new();
        let mut reasoning = String::new();
        let mut reasoning_details = Vec::new();
        let mut calls = Vec::new();
        let mut results = Vec::new();
        for part in values(&message["parts"]) {
            match part_type(part) {
                "text" if !text(part).is_empty() => {
                    content.push(json!({"type": "text", "text": text(part)}))
                }
                "reasoning" if role == "assistant" && target.keeps_reasoning => {
                    reasoning.push_str(text(part));
                    reasoning_details.extend(
                        values(&metadata(part, target.provider)["reasoning_details"]).cloned(),
                    );
                }
                _ if role == "user" && is_image(part) => {
                    content
                        .push(json!({"type": "image_url", "image_url": {"url": image_url(part)?}}));
                }
                _ if role == "assistant" => {
                    if let Some(call) = call(part) {
                        calls.push(json!({"type": "function", "id": call.id, "function": {"name": call.name, "arguments": call.input.to_string()}}));
                        if let Some(output) = call.output {
                            results.push(json!({"role": "tool", "tool_call_id": call.id, "content": output_text(&output)}));
                        }
                    }
                }
                _ => {}
            }
        }
        if content.is_empty()
            && reasoning.is_empty()
            && reasoning_details.is_empty()
            && calls.is_empty()
        {
            continue;
        }
        let content = if content.iter().all(|part| part_type(part) == "text") {
            json!(content.iter().map(text).collect::<String>())
        } else {
            Value::Array(content)
        };
        let mut message = json!({"role": role, "content": content});
        if !reasoning.is_empty() && !matches!(target.provider, "xai" | "bedrock") {
            let field = if matches!(target.provider, "cerebras" | "groq") {
                "reasoning"
            } else {
                "reasoning_content"
            };
            message[field] = json!(reasoning);
        }
        if !reasoning_details.is_empty() && target.provider == "openrouter" {
            message["reasoning_details"] = json!(reasoning_details);
        }
        if !calls.is_empty() {
            message["tool_calls"] = Value::Array(calls);
        }
        messages.push(message);
        messages.extend(results);
    }
    let mut body = json!({"messages": messages});
    if matches!(target.provider, "xai" | "bedrock") {
        body["stream_options"] = json!({"include_usage": true});
    }
    set_tools(&mut body, step.tools, |tool| {
        json!({
            "type":"function", "function":tool
        })
    });
    Ok(body)
}

fn gemini(target: &ModelTarget, step: &StepRequest<'_>) -> Result<Value, WireError> {
    let system: Vec<Value> = system_strings(step)
        .map(|text| json!({"text": text}))
        .collect();
    let mut contents = Vec::new();
    for message in step.messages {
        let role = role(message);
        if !matches!(role, "user" | "assistant") {
            continue;
        }
        let mut parts = Vec::new();
        let mut results = Vec::new();
        for part in values(&message["parts"]) {
            let google = metadata(part, "google");
            let signature = google["thoughtSignature"].as_str();
            let mut encoded = match part_type(part) {
                "text" if !text(part).is_empty() || signature.is_some() => {
                    json!({"text": text(part)})
                }
                "reasoning"
                    if role == "assistant" && (target.keeps_reasoning || signature.is_some()) =>
                {
                    json!({"text": text(part), "thought": true})
                }
                _ if role == "user" && is_image(part) => {
                    let (mime, data) = image_data(part)?;
                    json!({"inlineData": {"mimeType": mime, "data": data}})
                }
                _ if role == "assistant" => {
                    let Some(call) = call(part) else {
                        continue;
                    };
                    if let Some(output) = call.output {
                        results.push(json!({"functionResponse": {
                            "id":call.id, "name":call.name, "response":{"name":call.name,"content":output}
                        }}));
                    }
                    let function_call =
                        json!({"id":call.id, "name": call.name, "args": call.input});
                    let mut encoded = json!({"functionCall": function_call});
                    if signature.is_none() && target.model_id.starts_with("gemini-3") {
                        encoded["thoughtSignature"] = json!("skip_thought_signature_validator");
                    }
                    encoded
                }
                _ => continue,
            };
            if let Some(signature) = signature {
                encoded["thoughtSignature"] = json!(signature);
            }
            parts.push(encoded);
        }
        push_blocks(
            &mut contents,
            if role == "assistant" { "model" } else { "user" },
            "parts",
            parts,
        );
        push_blocks(&mut contents, "user", "parts", results);
    }
    let is_gemma = target.model_id.starts_with("gemma-");
    if is_gemma
        && let Some(parts) = contents
            .first_mut()
            .filter(|message| message["role"] == "user")
            .and_then(|message| message["parts"].as_array_mut())
    {
        let system = system_strings(step).collect::<Vec<_>>().join("\n\n");
        parts.insert(0, json!({"text": format!("{system}\n\n")}));
    }
    let mut body = json!({"contents": contents});
    if !is_gemma {
        body["systemInstruction"] = json!({"parts": system});
    }
    if !step.tools.is_empty() {
        let declarations: Vec<_> = step
            .tools
            .iter()
            .map(|tool| {
                let mut declaration =
                    json!({"name": tool["name"], "description": tool["description"]});
                if let Some(parameters) = gemini_schema(&tool["parameters"], true) {
                    declaration["parameters"] = parameters;
                }
                declaration
            })
            .collect();
        body["tools"] = json!([{"functionDeclarations": declarations}]);
    }
    Ok(body)
}

// GenerateContent parameters use OpenAPI schema, including a separate nullable
// flag and an enum for literals.
fn gemini_schema(schema: &Value, root: bool) -> Option<Value> {
    if schema.is_null() {
        return None;
    }
    if schema.is_boolean() {
        return Some(json!({"type":"boolean", "properties":{}}));
    }
    if schema["type"] == "object"
        && schema["properties"]
            .as_object()
            .is_none_or(serde_json::Map::is_empty)
        && (schema["additionalProperties"].is_null() || schema["additionalProperties"] == false)
    {
        return (!root).then(|| {
            let mut result = json!({"type":"object"});
            if let Some(description) = schema.get("description") {
                result["description"] = description.clone();
            }
            result
        });
    }
    let mut result = serde_json::Map::new();
    for key in ["description", "required", "format", "minLength"] {
        if let Some(value) = schema.get(key) {
            result.insert(key.into(), value.clone());
        }
    }
    if let Some(choices) = schema
        .get("enum")
        .cloned()
        .or_else(|| schema.get("const").map(|constant| json!([constant])))
    {
        result.insert("enum".into(), choices);
    }
    if let Some(types) = schema["type"].as_array() {
        let non_null: Vec<_> = types
            .iter()
            .filter(|item| *item != "null")
            .map(|item| json!({"type": item}))
            .collect();
        if non_null.is_empty() {
            result.insert("type".into(), json!("null"));
        } else {
            if non_null.len() < types.len() {
                result.insert("nullable".into(), json!(true));
            }
            result.insert("anyOf".into(), json!(non_null));
        }
    } else if let Some(kind) = schema.get("type") {
        result.insert("type".into(), kind.clone());
    }
    if let Some(properties) = schema["properties"].as_object() {
        let properties = properties
            .iter()
            .filter_map(|(key, child)| {
                gemini_schema(child, false).map(|child| (key.clone(), child))
            })
            .collect();
        result.insert("properties".into(), Value::Object(properties));
    }
    if let Some(items) = schema["items"].as_array() {
        result.insert(
            "items".into(),
            Value::Array(
                items
                    .iter()
                    .filter_map(|item| gemini_schema(item, false))
                    .collect(),
            ),
        );
    } else if let Some(items) = gemini_schema(&schema["items"], false) {
        result.insert("items".into(), items);
    }
    for key in ["allOf", "anyOf", "oneOf"] {
        if let Some(schemas) = schema[key].as_array() {
            let nullable = key == "anyOf" && schemas.iter().any(|item| item["type"] == "null");
            let converted: Vec<_> = schemas
                .iter()
                .filter(|item| !nullable || item["type"] != "null")
                .filter_map(|item| gemini_schema(item, false))
                .collect();
            if nullable {
                result.insert("nullable".into(), json!(true));
            }
            if nullable && let [Value::Object(fields)] = converted.as_slice() {
                result.extend(fields.clone());
            } else {
                result.insert(key.into(), Value::Array(converted));
            }
        }
    }
    Some(Value::Object(result))
}
