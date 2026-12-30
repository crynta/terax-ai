use std::collections::{BTreeMap, BTreeSet, btree_map::Entry};

use serde_json::{Value, json};

use super::{
    ModelTarget, Protocol, Usage, WireError, WireEvent,
    sse::{Frame, Sse},
};

const MAX_STREAM_BYTES: usize = 32 * 1024 * 1024;

pub struct Decoder {
    protocol: Protocol,
    is_xai: bool,
    bedrock: bool,
    gpt_oss: Option<ReasoningPrefix>,
    last_xai_reasoning: Option<(Option<String>, String)>,
    sse: Sse,
    parts: Vec<Value>,
    blocks: BTreeMap<(u64, u64), usize>,
    calls: BTreeMap<u64, Call>,
    call_ids: BTreeSet<String>,
    usage: Option<Usage>,
    anthropic_uncached_input: u64,
    anthropic_cache_write: u64,
    finish_reason: Option<String>,
    closed: bool,
    received: usize,
}

struct Call {
    slot: usize,
    id: String,
    name: String,
    arguments: String,
    metadata: Option<Value>,
}

// Bedrock GPT-OSS can put several reasoning blocks at the start of content.
// Once answer text starts, tags are ordinary text.
#[derive(Default)]
struct ReasoningPrefix {
    pending: String,
    whitespace: usize,
    inside: bool,
    seen: bool,
}

impl ReasoningPrefix {
    fn push(&mut self, text: &str) -> Option<String> {
        const OPEN: &str = "<reasoning>";
        const CLOSE: &str = "</reasoning>";
        self.pending.push_str(text);
        let mut start = 0;
        loop {
            if self.inside {
                let Some(end) = self.pending[start..].find(CLOSE) else {
                    let keep = self
                        .pending
                        .rfind('<')
                        .filter(|&i| CLOSE.starts_with(&self.pending[i..]))
                        .unwrap_or(self.pending.len());
                    self.pending.drain(..keep);
                    return None;
                };
                start += end + CLOSE.len();
                self.inside = false;
                self.seen = true;
            }
            let content = self.pending[start + self.whitespace..].trim_start();
            if content.len() < OPEN.len() && OPEN.starts_with(content) {
                self.whitespace = self.pending.len() - start - content.len();
                self.pending.drain(..start);
                return None;
            }
            if !content.starts_with(OPEN) {
                self.pending.drain(..start);
                return Some(std::mem::take(&mut self.pending));
            }
            start = self.pending.len() - content.len() + OPEN.len();
            self.whitespace = 0;
            self.inside = true;
        }
    }
}

impl Decoder {
    pub fn new(protocol: Protocol) -> Self {
        Self {
            protocol,
            is_xai: false,
            bedrock: false,
            gpt_oss: None,
            last_xai_reasoning: None,
            sse: Sse::default(),
            parts: Vec::new(),
            blocks: BTreeMap::new(),
            calls: BTreeMap::new(),
            call_ids: BTreeSet::new(),
            usage: None,
            anthropic_uncached_input: 0,
            anthropic_cache_write: 0,
            finish_reason: None,
            closed: false,
            received: 0,
        }
    }

    pub fn for_target(target: &ModelTarget) -> Self {
        let bedrock = target.bedrock.is_some();
        Self {
            is_xai: target.provider == "xai",
            bedrock,
            gpt_oss: (bedrock && target.model_id.contains("openai.gpt-oss-"))
                .then(ReasoningPrefix::default),
            ..Self::new(target.protocol)
        }
    }

    pub fn assistant_parts(&self) -> &[Value] {
        &self.parts
    }

    pub(crate) fn snapshot_parts(&self) -> Vec<Value> {
        let mut parts = self.parts.clone();
        for call in self.calls.values() {
            let part = &mut parts[call.slot];
            if !call.arguments.is_empty() {
                part["rawInput"] = json!(call.arguments);
            }
            if let Some(metadata) = &call.metadata {
                part["callProviderMetadata"] = metadata.clone();
            }
        }
        parts
    }

    pub fn push(&mut self, bytes: &[u8]) -> Vec<WireEvent> {
        let mut events = Vec::new();
        for &byte in bytes {
            if self.closed {
                break;
            }
            self.received += 1;
            let result = if self.received > MAX_STREAM_BYTES {
                Err(WireError("Provider stream exceeds its size limit".into()))
            } else {
                self.sse.byte(byte).and_then(|frame| match frame {
                    Some(frame) => self.frame(frame, &mut events),
                    None => Ok(()),
                })
            };
            if let Err(error) = result {
                self.fail(error, &mut events);
            }
        }
        events
    }

    pub fn finish(&mut self) -> Vec<WireEvent> {
        let mut events = Vec::new();
        if self.closed {
            return events;
        }
        if !self.bedrock
            && matches!(self.protocol, Protocol::Chat | Protocol::Gemini)
            && let Some(reason) = self.finish_reason.take()
            && self.sse.at_boundary()
        {
            if let Err(error) = self.complete(&reason, None, &mut events) {
                self.fail(error, &mut events);
            }
        } else {
            self.fail(
                WireError("Provider stream ended before its terminal event".into()),
                &mut events,
            );
        }
        events
    }

    fn fail(&mut self, error: WireError, events: &mut Vec<WireEvent>) {
        self.closed = true;
        events.push(WireEvent::Error(error.0));
    }

    fn frame(&mut self, frame: Frame, events: &mut Vec<WireEvent>) -> Result<(), WireError> {
        if self.bedrock && frame.event == "error" {
            return Err(WireError("Bedrock reported a stream error".into()));
        }
        if frame.data.trim() == "[DONE]" {
            return match self.protocol {
                Protocol::Chat | Protocol::Gemini => {
                    let reason = self
                        .finish_reason
                        .take()
                        .ok_or_else(|| malformed("finish reason"))?;
                    self.complete(&reason, None, events)
                }
                _ => Err(malformed("terminal event")),
            };
        }
        if frame.data.trim().is_empty() {
            return Ok(());
        }
        let value: Value = serde_json::from_str(&frame.data)
            .map_err(|_| WireError("Provider returned malformed stream JSON".into()))?;
        if !value.is_object() {
            return Err(malformed("event object"));
        }
        let kind = value["type"].as_str().unwrap_or(&frame.event);
        if frame.event == "error" || kind == "error" || !value["error"].is_null() {
            return Err(WireError("Provider reported a stream error".into()));
        }
        match self.protocol {
            Protocol::Anthropic => self.anthropic(kind, &value, events),
            Protocol::Responses => self.responses(kind, &value, events),
            Protocol::Chat => self.chat(&value, events),
            Protocol::Gemini => self.gemini(&value, events),
        }
    }

    fn block(&mut self, location: (u64, u64), kind: &str) -> usize {
        *self.blocks.entry(location).or_insert_with(|| {
            let slot = self.parts.len();
            self.parts
                .push(json!({"type":kind, "text":"", "state":"streaming"}));
            slot
        })
    }

    fn text(
        &mut self,
        location: (u64, u64),
        delta: &str,
        reasoning: bool,
        meta: Option<Value>,
        events: &mut Vec<WireEvent>,
    ) {
        if delta.is_empty() && meta.is_none() {
            return;
        }
        let slot = self.block(location, if reasoning { "reasoning" } else { "text" });
        let part = &mut self.parts[slot];
        if !delta.is_empty() {
            // Updating the JSON part keeps assistant_parts available without a second transcript.
            let mut text = match part["text"].take() {
                Value::String(text) => text,
                _ => String::new(),
            };
            text.push_str(delta);
            part["text"] = Value::String(text);
        }
        if let Some(meta) = meta.as_ref() {
            merge_metadata(&mut part["providerMetadata"], meta);
        }
        if reasoning {
            events.push(WireEvent::ReasoningDelta {
                text: delta.into(),
                metadata: meta,
            });
        } else if !delta.is_empty() {
            events.push(WireEvent::TextDelta(delta.into()));
        }
    }

    fn start_call(
        &mut self,
        index: u64,
        id: &str,
        name: &str,
        metadata: Option<Value>,
        events: &mut Vec<WireEvent>,
    ) -> Result<(), WireError> {
        if id.is_empty()
            || name.is_empty()
            || self.calls.contains_key(&index)
            || !self.call_ids.insert(id.into())
        {
            return Err(malformed("tool call identity"));
        }
        let slot = self.parts.len();
        self.parts.push(json!({
            "type": format!("tool-{name}"), "toolCallId": id, "state": "input-streaming"
        }));
        self.calls.insert(
            index,
            Call {
                slot,
                id: id.into(),
                name: name.into(),
                arguments: String::new(),
                metadata,
            },
        );
        events.push(WireEvent::ToolCallStart {
            id: id.into(),
            name: name.into(),
        });
        Ok(())
    }

    fn arguments(
        &mut self,
        index: u64,
        delta: &str,
        events: &mut Vec<WireEvent>,
    ) -> Result<(), WireError> {
        let call = self
            .calls
            .get_mut(&index)
            .ok_or_else(|| malformed("tool argument without an open call"))?;
        if !delta.is_empty() {
            call.arguments.push_str(delta);
            events.push(WireEvent::ToolCallDelta {
                id: call.id.clone(),
                delta: delta.into(),
            });
        }
        Ok(())
    }

    fn ready(&mut self, index: u64, events: &mut Vec<WireEvent>) -> Result<(), WireError> {
        let Entry::Occupied(pending) = self.calls.entry(index) else {
            return Err(malformed("tool completion without an open call"));
        };
        let arguments = &pending.get().arguments;
        let input = if arguments.is_empty() {
            json!({})
        } else {
            serde_json::from_str(arguments).map_err(|_| malformed("tool argument JSON"))?
        };
        if !input.is_object() {
            return Err(malformed("tool arguments must be an object"));
        }
        let call = pending.remove();
        let mut part = json!({
            "type": format!("tool-{}", call.name), "toolCallId": call.id, "state": "input-available", "input": input,
        });
        if let Some(metadata) = call.metadata {
            part["callProviderMetadata"] = metadata;
        }
        self.parts[call.slot] = part;
        events.push(WireEvent::ToolCallReady {
            id: call.id,
            name: call.name,
            input,
        });
        Ok(())
    }

    fn complete(
        &mut self,
        reason: &str,
        response_id: Option<&str>,
        events: &mut Vec<WireEvent>,
    ) -> Result<(), WireError> {
        // Finish-only protocols (including most compatible endpoints) close indexed
        // calls together. Explicitly delimited protocols validate their own stops.
        while let Some((&index, _)) = self.calls.first_key_value() {
            self.ready(index, events)?;
        }
        for part in &mut self.parts {
            if part["state"] == "streaming" {
                part["state"] = json!("done");
            }
        }
        if let Some(usage) = self.usage.take() {
            events.push(WireEvent::Usage(usage));
        }
        self.closed = true;
        events.push(WireEvent::Finish {
            reason: reason.into(),
            response_id: response_id.map(str::to_owned),
        });
        Ok(())
    }

    fn anthropic(
        &mut self,
        kind: &str,
        value: &Value,
        events: &mut Vec<WireEvent>,
    ) -> Result<(), WireError> {
        match kind {
            "message_start" => {
                self.merge_anthropic_usage(&value["message"]["usage"]);
            }
            "content_block_start" => {
                let index = number(value, "index")?;
                let block = &value["content_block"];
                match block["type"].as_str() {
                    Some("text") => {
                        self.text((index, 0), string(block, "text")?, false, None, events)
                    }
                    Some("thinking") => {
                        let meta = block["signature"]
                            .as_str()
                            .filter(|signature| !signature.is_empty())
                            .map(|signature| json!({"anthropic":{"signature":signature}}));
                        self.text((index, 0), string(block, "thinking")?, true, meta, events);
                    }
                    Some("redacted_thinking") => {
                        let data = string(block, "data")?;
                        self.text(
                            (index, 0),
                            "",
                            true,
                            Some(json!({"anthropic":{"redactedData":data}})),
                            events,
                        );
                    }
                    Some("tool_use") => {
                        self.start_call(
                            index,
                            string(block, "id")?,
                            string(block, "name")?,
                            None,
                            events,
                        )?;
                        if block["input"]
                            .as_object()
                            .is_some_and(|input| !input.is_empty())
                        {
                            self.arguments(index, &block["input"].to_string(), events)?;
                        }
                    }
                    _ => {}
                }
            }
            "content_block_delta" => {
                let index = number(value, "index")?;
                let delta = &value["delta"];
                match delta["type"].as_str() {
                    Some("text_delta") => {
                        self.text((index, 0), string(delta, "text")?, false, None, events)
                    }
                    Some("thinking_delta") => {
                        self.text((index, 0), string(delta, "thinking")?, true, None, events)
                    }
                    Some("signature_delta") => {
                        let slot = self.block((index, 0), "reasoning");
                        let mut signature =
                            self.parts[slot]["providerMetadata"]["anthropic"]["signature"]
                                .as_str()
                                .unwrap_or_default()
                                .to_owned();
                        signature.push_str(string(delta, "signature")?);
                        self.text(
                            (index, 0),
                            "",
                            true,
                            Some(json!({"anthropic":{"signature":signature}})),
                            events,
                        );
                    }
                    Some("input_json_delta") => {
                        self.arguments(index, string(delta, "partial_json")?, events)?
                    }
                    _ => {}
                }
            }
            "content_block_stop" => {
                let index = number(value, "index")?;
                if self.calls.contains_key(&index) {
                    self.ready(index, events)?;
                }
            }
            "message_delta" => {
                self.merge_anthropic_usage(&value["usage"]);
                if let Some(reason) = value["delta"]["stop_reason"].as_str() {
                    self.finish_reason = Some(normalize_finish(reason).into());
                }
            }
            "message_stop" => {
                if !self.calls.is_empty() {
                    return Err(malformed("unfinished tool arguments"));
                }
                let reason = self
                    .finish_reason
                    .take()
                    .ok_or_else(|| malformed("finish reason"))?;
                self.complete(&reason, None, events)?;
            }
            _ => {}
        }
        Ok(())
    }

    fn merge_anthropic_usage(&mut self, value: &Value) {
        if !value.is_object() {
            return;
        }
        let usage = self.usage.get_or_insert_with(Usage::default);
        if let Some(input) = value["input_tokens"].as_u64() {
            self.anthropic_uncached_input = input;
        }
        if let Some(read) = value["cache_read_input_tokens"].as_u64() {
            usage.cached_input_tokens = read;
        }
        if let Some(write) = value["cache_creation_input_tokens"].as_u64() {
            self.anthropic_cache_write = write;
        }
        if let Some(output) = value["output_tokens"].as_u64() {
            usage.output_tokens = output;
        }
        usage.input_tokens = self
            .anthropic_uncached_input
            .saturating_add(usage.cached_input_tokens)
            .saturating_add(self.anthropic_cache_write);
    }

    fn responses(
        &mut self,
        kind: &str,
        value: &Value,
        events: &mut Vec<WireEvent>,
    ) -> Result<(), WireError> {
        match kind {
            "response.output_text.delta" | "response.refusal.delta" => {
                let index = number(value, "output_index")?;
                let part = value["content_index"].as_u64().unwrap_or_default();
                let meta = value["item_id"]
                    .as_str()
                    .map(|id| json!({"openai":{"itemId":id}}));
                self.text((index, part), string(value, "delta")?, false, meta, events);
            }
            "response.reasoning_text.delta" | "response.reasoning_summary_text.delta" => {
                let index = number(value, "output_index")?;
                let meta = value["item_id"]
                    .as_str()
                    .map(|id| json!({"openai":{"itemId":id}}));
                self.text((index, 0), string(value, "delta")?, true, meta, events);
            }
            "response.output_item.added" => {
                let item = &value["item"];
                let index = number(value, "output_index")?;
                match item["type"].as_str() {
                    Some("function_call") => {
                        let meta = item["id"]
                            .as_str()
                            .map(|id| json!({"openai":{"itemId":id}}));
                        self.start_call(
                            index,
                            string(item, "call_id")?,
                            string(item, "name")?,
                            meta,
                            events,
                        )?;
                        self.arguments(
                            index,
                            item["arguments"].as_str().unwrap_or_default(),
                            events,
                        )?;
                    }
                    Some("reasoning") => {
                        self.block((index, 0), "reasoning");
                    }
                    _ => {}
                }
            }
            "response.function_call_arguments.delta" => {
                self.arguments(
                    number(value, "output_index")?,
                    string(value, "delta")?,
                    events,
                )?;
            }
            "response.function_call_arguments.done" => {
                let call = self
                    .calls
                    .get_mut(&number(value, "output_index")?)
                    .ok_or_else(|| malformed("function arguments completion"))?;
                call.arguments = string(value, "arguments")?.into();
            }
            "response.output_item.done" => {
                self.responses_item_done(number(value, "output_index")?, &value["item"], events)?;
            }
            "response.completed" | "response.incomplete" => {
                let response = &value["response"];
                if !self.calls.is_empty() && kind == "response.incomplete" {
                    return Err(WireError(
                        "Provider stopped with unfinished tool arguments".into(),
                    ));
                }
                for (index, item) in array(&response["output"]).enumerate() {
                    self.responses_item_done(index as u64, item, events)?;
                }
                if !self.calls.is_empty() {
                    return Err(malformed("unfinished tool arguments"));
                }
                if response["usage"].is_object() {
                    self.usage = Some(Usage {
                        input_tokens: count(&response["usage"], "input_tokens"),
                        output_tokens: count(&response["usage"], "output_tokens"),
                        cached_input_tokens: count(
                            &response["usage"]["input_tokens_details"],
                            "cached_tokens",
                        ),
                    });
                }
                let reason = if kind == "response.incomplete" {
                    normalize_finish(
                        response["incomplete_details"]["reason"]
                            .as_str()
                            .unwrap_or("incomplete"),
                    )
                } else if self.parts.iter().any(|part| part["toolCallId"].is_string()) {
                    "tool-calls"
                } else {
                    "stop"
                };
                self.complete(reason, response["id"].as_str(), events)?;
            }
            "response.failed" => {
                return Err(WireError("Provider reported a failed response".into()));
            }
            _ => {}
        }
        Ok(())
    }

    fn responses_item_done(
        &mut self,
        index: u64,
        item: &Value,
        events: &mut Vec<WireEvent>,
    ) -> Result<(), WireError> {
        match item["type"].as_str() {
            Some("message") => {
                let mut metadata = json!({"openai": {}});
                if let Some(id) = item["id"].as_str() {
                    metadata["openai"]["itemId"] = json!(id);
                }
                if let Some(phase) = item["phase"].as_str() {
                    metadata["openai"]["phase"] = json!(phase);
                }
                for (part_index, part) in array(&item["content"]).enumerate() {
                    let output = match part["type"].as_str() {
                        Some("output_text") => string(part, "text")?,
                        Some("refusal") => string(part, "refusal")?,
                        _ => continue,
                    };
                    let location = (index, part_index as u64);
                    let output = if self.blocks.contains_key(&location) {
                        ""
                    } else {
                        output
                    };
                    self.text(location, output, false, Some(metadata.clone()), events);
                }
            }
            Some("reasoning") => {
                let slot = self.block((index, 0), "reasoning");
                let mut meta = json!({"openai": {}});
                if let Some(id) = item["id"].as_str() {
                    meta["openai"]["itemId"] = json!(id);
                }
                if let Some(content) = item["encrypted_content"].as_str() {
                    meta["openai"]["reasoningEncryptedContent"] = json!(content);
                }
                let summary = if self.parts[slot]["text"] == "" {
                    array(&item["summary"])
                        .filter_map(|part| part["text"].as_str())
                        .collect::<Vec<_>>()
                        .join("\n")
                } else {
                    String::new()
                };
                if self.parts[slot].get("providerMetadata") != Some(&meta) || !summary.is_empty() {
                    self.text((index, 0), &summary, true, Some(meta), events);
                }
            }
            Some("function_call") if item["status"] == "incomplete" => {
                return Err(malformed("unfinished tool arguments"));
            }
            Some("function_call") if self.calls.contains_key(&index) => {
                if let Some(arguments) = item["arguments"].as_str() {
                    self.calls
                        .get_mut(&index)
                        .ok_or_else(|| malformed("tool completion"))?
                        .arguments = arguments.into();
                }
                self.ready(index, events)?;
            }
            Some("function_call") => {
                let id = string(item, "call_id")?;
                if !self.call_ids.contains(id) {
                    let meta = item["id"]
                        .as_str()
                        .map(|id| json!({"openai":{"itemId":id}}));
                    self.start_call(index, id, string(item, "name")?, meta, events)?;
                    self.arguments(
                        index,
                        item["arguments"].as_str().unwrap_or_default(),
                        events,
                    )?;
                    self.ready(index, events)?;
                }
            }
            _ => {}
        }
        Ok(())
    }

    fn chat(&mut self, value: &Value, events: &mut Vec<WireEvent>) -> Result<(), WireError> {
        let usage = [&value["usage"], &value["x_groq"]["usage"]]
            .into_iter()
            .find(|value| value.is_object());
        if let Some(usage) = usage {
            self.usage = Some(Usage {
                input_tokens: count(usage, "prompt_tokens"),
                output_tokens: count(usage, "completion_tokens"),
                cached_input_tokens: usage["prompt_tokens_details"]["cached_tokens"]
                    .as_u64()
                    .unwrap_or_else(|| count(usage, "prompt_cache_hit_tokens")),
            });
        }
        let Some(choice) = array(&value["choices"])
            .find(|choice| choice["index"].as_u64().unwrap_or_default() == 0)
        else {
            return Ok(());
        };
        let delta = &choice["delta"];
        if self.bedrock
            && (self.finish_reason.is_some()
                || delta.get("role").is_some_and(|role| role != "assistant"))
        {
            return Err(malformed("Bedrock assistant delta"));
        }
        let details = delta["reasoning_details"]
            .as_array()
            .filter(|details| !details.is_empty());
        let reasoning = delta["reasoning_content"]
            .as_str()
            .or_else(|| delta["reasoning"].as_str())
            .unwrap_or_default();
        let metadata = details.map(|details| json!({"openrouter":{"reasoning_details":details}}));
        let reasoning = if self.is_xai && !reasoning.is_empty() {
            let id = value["id"].as_str();
            if self
                .last_xai_reasoning
                .as_ref()
                .is_some_and(|(previous_id, previous)| {
                    previous_id.as_deref() == id && previous == reasoning
                })
            {
                ""
            } else {
                self.last_xai_reasoning = Some((id.map(str::to_owned), reasoning.to_owned()));
                reasoning
            }
        } else {
            reasoning
        };
        self.text((0, 0), reasoning, true, metadata, events);
        if let Some(text) = delta["content"].as_str() {
            if let Some(prefix) = &mut self.gpt_oss {
                if let Some(answer) = prefix.push(text) {
                    self.gpt_oss = None;
                    self.text((0, 1), &answer, false, None, events);
                }
            } else {
                self.text((0, 1), text, false, None, events);
            }
        }
        for tool in array(&delta["tool_calls"]) {
            let index = number(tool, "index")?;
            let function = &tool["function"];
            if self.bedrock
                && (!function.is_object()
                    || tool.get("type").is_some_and(|kind| kind != "function")
                    || function
                        .get("arguments")
                        .is_some_and(|value| !value.is_string()))
            {
                return Err(malformed("Bedrock tool fragment"));
            }
            if let Some(call) = self.calls.get(&index) {
                if self.bedrock
                    && (tool.get("id").is_some_and(|id| id != &call.id)
                        || function.get("name").is_some_and(|name| name != &call.name))
                {
                    return Err(malformed("Bedrock tool identity"));
                }
            } else {
                self.start_call(
                    index,
                    string(tool, "id")?,
                    string(function, "name")?,
                    None,
                    events,
                )?;
            }
            if let Some(arguments) = function["arguments"].as_str() {
                self.arguments(index, arguments, events)?;
            }
        }
        if let Some(reason) = choice["finish_reason"].as_str() {
            if self.bedrock {
                match reason {
                    "tool_calls" if !self.calls.is_empty() => {}
                    "stop" if self.calls.is_empty() => {}
                    "length" => {
                        return Err(WireError(
                            "Bedrock reached the response length limit".into(),
                        ));
                    }
                    "content_filter" => {
                        return Err(WireError("Bedrock filtered the response".into()));
                    }
                    _ => return Err(malformed("Bedrock finish reason")),
                }
                if let Some(prefix) = self.gpt_oss.take() {
                    if prefix.inside
                        || (prefix.seen
                            && self.calls.is_empty()
                            && prefix.pending.trim().is_empty())
                    {
                        return Err(WireError("Bedrock ended during reasoning".into()));
                    }
                    self.text((0, 1), &prefix.pending, false, None, events);
                }
            }
            self.finish_reason = Some(normalize_finish(reason).into());
        }
        Ok(())
    }

    fn gemini(&mut self, value: &Value, events: &mut Vec<WireEvent>) -> Result<(), WireError> {
        if value["promptFeedback"]["blockReason"].is_string() {
            return Err(WireError("Provider blocked the prompt".into()));
        }
        let usage = &value["usageMetadata"];
        if usage.is_object() {
            self.usage = Some(Usage {
                input_tokens: count(usage, "promptTokenCount"),
                output_tokens: count(usage, "candidatesTokenCount")
                    .saturating_add(count(usage, "thoughtsTokenCount")),
                cached_input_tokens: count(usage, "cachedContentTokenCount"),
            });
        }
        let Some(candidate) = array(&value["candidates"])
            .find(|item| item["index"].as_u64().unwrap_or_default() == 0)
        else {
            return Ok(());
        };
        for part in array(&candidate["content"]["parts"]) {
            let signature = part["thoughtSignature"].as_str();
            let meta = signature.map(|signature| json!({"google":{"thoughtSignature":signature}}));
            let index = self.parts.len() as u64;
            let call = &part["functionCall"];
            if call.is_object() {
                if call["willContinue"] == true || call["partialArgs"].is_array() {
                    return Err(malformed("Gemini partial arguments on GenerateContent"));
                }
                let id = match call["id"].as_str() {
                    Some(id) => id.to_owned(),
                    None => synthetic_call_id()?,
                };
                self.start_call(index, &id, string(call, "name")?, meta, events)?;
                match &call["args"] {
                    Value::Object(_) => self.arguments(index, &call["args"].to_string(), events)?,
                    Value::String(arguments) => self.arguments(index, arguments, events)?,
                    Value::Null => {}
                    _ => return Err(malformed("Gemini tool arguments")),
                }
                self.ready(index, events)?;
            } else if part["text"].is_string() || meta.is_some() {
                self.text(
                    (index, 0),
                    part["text"].as_str().unwrap_or_default(),
                    part["thought"] == true || part["text"].is_null(),
                    meta,
                    events,
                );
            }
        }
        if let Some(reason) = candidate["finishReason"].as_str() {
            self.finish_reason = Some(
                if reason == "STOP" && self.parts.iter().any(|part| part["toolCallId"].is_string())
                {
                    "tool-calls"
                } else {
                    normalize_finish(reason)
                }
                .into(),
            );
        }
        Ok(())
    }
}

fn synthetic_call_id() -> Result<String, WireError> {
    use std::fmt::Write;

    let mut bytes = [0; 16];
    getrandom::fill(&mut bytes)
        .map_err(|_| WireError("Could not allocate a tool call ID".into()))?;
    let mut id = String::from("gemini_");
    for byte in bytes {
        let _ = write!(id, "{byte:02x}");
    }
    Ok(id)
}

fn malformed(field: &str) -> WireError {
    WireError(format!("Provider stream contains an invalid {field}"))
}

fn number(value: &Value, field: &str) -> Result<u64, WireError> {
    value[field].as_u64().ok_or_else(|| malformed(field))
}

fn string<'a>(value: &'a Value, field: &str) -> Result<&'a str, WireError> {
    value[field].as_str().ok_or_else(|| malformed(field))
}

fn array(value: &Value) -> impl Iterator<Item = &Value> {
    value.as_array().into_iter().flatten()
}

fn count(value: &Value, name: &str) -> u64 {
    value[name].as_u64().unwrap_or_default()
}

fn normalize_finish(reason: &str) -> &str {
    match reason {
        "end_turn" | "stop_sequence" | "STOP" => "stop",
        "tool_use" | "tool_calls" | "function_call" => "tool-calls",
        "max_tokens" | "max_output_tokens" | "MAX_TOKENS" | "model_context_window_exceeded" => {
            "length"
        }
        "SAFETY" | "RECITATION" | "BLOCKLIST" | "PROHIBITED_CONTENT" | "SPII" | "refusal" => {
            "content-filter"
        }
        "MALFORMED_FUNCTION_CALL" | "UNEXPECTED_TOOL_CALL" => "error",
        reason => reason,
    }
}

fn merge_metadata(target: &mut Value, source: &Value) {
    if let Some(source) = source.as_object() {
        for (key, value) in source {
            merge_metadata(&mut target[key], value);
        }
    } else if let Some(array) = source.as_array() {
        if let Some(target) = target.as_array_mut() {
            target.extend(array.iter().cloned());
        } else {
            *target = source.clone();
        }
    } else {
        *target = source.clone();
    }
}
