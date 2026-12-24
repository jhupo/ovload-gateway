use std::collections::{BTreeMap, btree_map::Entry};

use serde_json::{Value, json};
use sha2::{Digest as _, Sha256};

use super::{
    ConversionError, MAX_FRAME_BYTES, MAX_ITEMS,
    response::{ReasoningPart, finish_reason, identity, required_text, usage},
};
use crate::openai::sse::{
    DONE_SSE_FRAME, MAX_SSE_EVENT_BUFFER_BYTES, SseEvent, SseEventDecoder, SseFrame,
    encode_sse_event_with_metadata, parse_sse_events, sse_frame_is_done,
};

/// A Responses-shaped observation for the provider's canonical billing decoder.
/// These values never replace native client wire data.
pub type NativeObservation = (String, Value);

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum NativeSseTerminal {
    Success,
    Failure,
}

impl super::UpstreamProtocol {
    #[must_use]
    pub fn sse_terminal(self, raw: &[u8]) -> Option<NativeSseTerminal> {
        let raw = std::str::from_utf8(raw).ok()?;
        if sse_frame_is_done(raw) {
            return Some(NativeSseTerminal::Success);
        }
        self.event_terminal(&parse_sse_events(raw).ok()?)
    }

    fn event_terminal(self, events: &[SseEvent]) -> Option<NativeSseTerminal> {
        events.iter().find_map(|event| {
            let value = serde_json::from_str::<Value>(&event.data).ok();
            let kind = event
                .event
                .as_deref()
                .or_else(|| value.as_ref()?.get("type")?.as_str());
            match self {
                Self::Responses => match kind {
                    Some("response.completed" | "response.incomplete") => {
                        Some(NativeSseTerminal::Success)
                    }
                    Some("response.failed" | "error") => Some(NativeSseTerminal::Failure),
                    _ => None,
                },
                Self::ChatCompletions => {
                    let value = value.as_ref()?;
                    if value.get("error").is_some_and(Value::is_object) {
                        return Some(NativeSseTerminal::Failure);
                    }
                    value
                        .get("choices")?
                        .as_array()?
                        .iter()
                        .any(|choice| choice.get("finish_reason").is_some_and(Value::is_string))
                        .then_some(NativeSseTerminal::Success)
                }
            }
        })
    }
}

pub struct NativeGeneration {
    protocol: super::UpstreamProtocol,
    sse: SseEventDecoder,
    terminal_frames: Vec<SseFrame>,
    terminal_bytes: usize,
    chat_response: Option<Value>,
    chat_finish: Option<String>,
    chat_calls: BTreeMap<(u64, u64), (usize, String)>,
}

impl NativeGeneration {
    pub fn new(protocol: super::UpstreamProtocol) -> Self {
        Self {
            protocol,
            sse: SseEventDecoder::default(),
            terminal_frames: Vec::new(),
            terminal_bytes: 0,
            chat_response: None,
            chat_finish: None,
            chat_calls: BTreeMap::new(),
        }
    }

    pub fn frames(&mut self, chunk: Option<&[u8]>) -> Result<Vec<SseFrame>, ConversionError> {
        let mut ready = Vec::new();
        let frames = match chunk {
            Some(chunk) => self.sse.push_frames(chunk),
            None => self.sse.finish_frames(),
        };
        for frame in frames {
            if self.terminal_frames.is_empty()
                && !is_done_frame(&frame)
                && self.protocol.event_terminal(frame.events()).is_none()
            {
                ready.push(frame);
                continue;
            }
            self.terminal_bytes = self.terminal_bytes.saturating_add(frame.raw().len());
            if self.terminal_bytes > MAX_SSE_EVENT_BUFFER_BYTES
                || self.terminal_frames.len() >= 65_536
            {
                return Err(ConversionError::LimitExceeded);
            }
            self.terminal_frames.push(frame);
        }
        // Keep the terminal suffix and its observations private until transport EOF.
        if chunk.is_none() {
            ready.append(&mut self.terminal_frames);
        }
        Ok(ready)
    }

    pub fn observe_sse(&mut self, frame: &SseFrame) -> Vec<NativeObservation> {
        if is_done_frame(frame) {
            return self.finish().into_iter().collect();
        }
        let mut observed = Vec::new();
        for event in frame.events() {
            let Ok(value) = serde_json::from_str::<Value>(&event.data) else {
                continue;
            };
            if self.protocol == super::UpstreamProtocol::ChatCompletions {
                self.observe_chat(&value, &mut observed);
            } else if let Some(kind) = event
                .event
                .as_deref()
                .or_else(|| value.get("type").and_then(Value::as_str))
            {
                observed.push((kind.to_owned(), value));
            }
        }
        observed
    }

    pub fn observe_json(
        &mut self,
        bytes: &[u8],
    ) -> Result<Vec<NativeObservation>, ConversionError> {
        let body: Value =
            serde_json::from_slice(bytes).map_err(|_| ConversionError::InvalidResponse)?;
        if !body.is_object()
            || body.get("error").is_some_and(|error| !error.is_null())
            || body
                .get("id")
                .and_then(Value::as_str)
                .is_none_or(str::is_empty)
        {
            return Err(ConversionError::InvalidResponse);
        }
        if self.protocol == super::UpstreamProtocol::ChatCompletions {
            let mut observed = Vec::new();
            self.observe_chat(&body, &mut observed);
            observed.push(self.finish().ok_or(ConversionError::InvalidResponse)?);
            return Ok(observed);
        }
        let kind = match body.get("status").and_then(Value::as_str) {
            Some("completed") => "response.completed",
            Some("incomplete") => "response.incomplete",
            _ => return Err(ConversionError::InvalidResponse),
        };
        let mut observed = vec![("response.created".into(), response_identity(&body))];
        if let Some(output) = body.get("output").and_then(Value::as_array) {
            for (output_index, item) in output.iter().enumerate() {
                let Some(parts) = item.get("content").and_then(Value::as_array) else {
                    continue;
                };
                for (content_index, part) in parts.iter().enumerate() {
                    if let Some(text) = part
                        .get("text")
                        .and_then(Value::as_str)
                        .filter(|text| !text.is_empty())
                    {
                        observed.push(("response.output_text.delta".into(), json!({
                            "output_index": output_index, "content_index": content_index, "delta": text,
                        })));
                    }
                }
            }
        }
        observed.push((kind.into(), json!({"response":body})));
        Ok(observed)
    }

    fn observe_chat(&mut self, body: &Value, observed: &mut Vec<NativeObservation>) {
        if let Some(error) = body.get("error").filter(|value| value.is_object()) {
            observed.push(("error".into(), json!({"error":error})));
            return;
        }
        if self.chat_response.is_none() {
            if !body.get("choices").is_some_and(Value::is_array)
                || body
                    .get("id")
                    .and_then(Value::as_str)
                    .is_none_or(str::is_empty)
            {
                return;
            }
            let identity = response_identity(body);
            self.chat_response = Some(identity["response"].clone());
            observed.push(("response.created".into(), identity));
        }
        let response = self
            .chat_response
            .as_mut()
            .expect("chat response initialized");
        // The canonical usage parser already accepts Chat Completions token names.
        for field in ["usage", "tool_usage"] {
            if let Some(value) = body.get(field).filter(|value| value.is_object()) {
                response[field] = value.clone();
            }
        }
        if let Some(tier) = body.get("service_tier").and_then(Value::as_str) {
            response["service_tier"] = json!(tier);
        }
        for (index, choice) in body
            .get("choices")
            .and_then(Value::as_array)
            .into_iter()
            .flatten()
            .enumerate()
        {
            if let Some(reason) = choice.get("finish_reason").and_then(Value::as_str) {
                self.chat_finish.get_or_insert_with(|| reason.to_owned());
            }
            let delta = choice.get("delta").or_else(|| choice.get("message"));
            for (field, kind, index) in [
                ("content", "response.output_text.delta", 0),
                ("refusal", "response.refusal.delta", 0),
                (
                    "reasoning_content",
                    "response.reasoning_summary_text.delta",
                    1,
                ),
            ] {
                if let Some(text) = delta
                    .and_then(|delta| delta.get(field))
                    .and_then(Value::as_str)
                    .filter(|text| !text.is_empty())
                {
                    observed.push((kind.into(), json!({"output_index":index,"content_index":0,"summary_index":0,"delta":text})));
                }
            }
            if let Some(calls) = delta
                .and_then(|delta| delta.get("tool_calls"))
                .and_then(Value::as_array)
            {
                let choice_index = choice
                    .get("index")
                    .and_then(Value::as_u64)
                    .unwrap_or(index as u64);
                self.observe_chat_calls(choice_index, calls, observed);
            }
        }
    }

    fn observe_chat_calls(
        &mut self,
        choice: u64,
        calls: &[Value],
        observed: &mut Vec<NativeObservation>,
    ) {
        for (index, call) in calls.iter().enumerate() {
            let key = (
                choice,
                call.get("index")
                    .and_then(Value::as_u64)
                    .unwrap_or(index as u64),
            );
            let Some(function) = call.get("function") else {
                continue;
            };
            let call_count = self.chat_calls.len();
            let (output, id) =
                match self.chat_calls.entry(key) {
                    Entry::Occupied(entry) => entry.into_mut(),
                    Entry::Vacant(entry) if call_count < MAX_ITEMS => {
                        let Some(id) = call
                            .get("id")
                            .and_then(Value::as_str)
                            .filter(|id| super::valid_tool_call_id(id))
                        else {
                            continue;
                        };
                        // Text and reasoning use the first two output indices.
                        let output = call_count + 2;
                        observed.push(("response.output_item.added".into(), json!({
                        "output_index":output,
                        "item":{"type":"function_call","call_id":id,"name":function["name"]},
                    })));
                        entry.insert((output, id.to_owned()))
                    }
                    Entry::Vacant(_) => continue,
                };
            if let Some(delta) = function
                .get("arguments")
                .and_then(Value::as_str)
                .filter(|delta| !delta.is_empty())
            {
                observed.push((
                    "response.function_call_arguments.delta".into(),
                    json!({
                        "output_index":*output,"call_id":id.as_str(),"delta":delta,
                    }),
                ));
            }
        }
    }

    pub fn finish(&mut self) -> Option<NativeObservation> {
        let reason = self.chat_finish.take()?;
        let mut response = self.chat_response.take()?;
        let kind = match reason.as_str() {
            "length" | "content_filter" => {
                response["status"] = json!("incomplete");
                response["incomplete_details"] = json!({"reason": if reason == "length" { "max_output_tokens" } else { "content_filter" }});
                "response.incomplete"
            }
            _ => {
                response["status"] = json!("completed");
                "response.completed"
            }
        };
        Some((
            kind.into(),
            json!({"response":response,"chat_finish_reason":reason}),
        ))
    }
}

fn response_identity(body: &Value) -> Value {
    json!({"response":{"id":body["id"], "model":body["model"], "output":[]}})
}

fn is_done_frame(frame: &SseFrame) -> bool {
    frame.events().is_empty() && std::str::from_utf8(frame.raw()).is_ok_and(sse_frame_is_done)
}

#[cfg(test)]
#[test]
fn native_responses_keeps_unknown_events_and_completion_bytes() {
    let raw = concat!(
        "event: response.future\r\nid: custom\r\ndata: { \"extra\": true }\r\n\r\n",
        "data: {\"type\":\"response.completed\",\"response\":{\"id\":\"resp_test\"}}\n\n",
        "data: [DONE]\n\n",
    )
    .as_bytes();
    let mut native = NativeGeneration::new(super::UpstreamProtocol::Responses);
    let mut forwarded = Vec::new();
    let mut kinds = Vec::new();
    for chunk in raw.chunks(11) {
        for frame in native.frames(Some(chunk)).unwrap() {
            forwarded.extend_from_slice(frame.raw());
            kinds.extend(native.observe_sse(&frame).into_iter().map(|(kind, _)| kind));
        }
    }
    // A read error here must drop the terminal suffix rather than expose it.
    assert_eq!(kinds, ["response.future"]);
    for frame in native.frames(None).unwrap() {
        forwarded.extend_from_slice(frame.raw());
        kinds.extend(native.observe_sse(&frame).into_iter().map(|(kind, _)| kind));
    }
    assert_eq!(forwarded, raw);
    assert_eq!(kinds, ["response.future", "response.completed"]);
}

/// Translate one Chat SSE stream into Responses frames for the canonical decoders.
#[derive(Default)]
pub struct ChatResponsesStream {
    sse: SseEventDecoder,
    response: Option<Value>,
    output: Vec<Value>,
    text_items: BTreeMap<&'static str, usize>,
    tool_items: BTreeMap<u64, usize>,
    output_bytes: usize,
    next_sequence: u64,
    finish_reason: Option<&'static str>,
    done: bool,
}

impl ChatResponsesStream {
    /// Pass `None` at EOF to flush a terminal response from relays that omit `[DONE]`.
    pub fn convert(&mut self, chunk: Option<&[u8]>) -> Result<Vec<u8>, ConversionError> {
        let source = match chunk {
            Some(bytes) => self.sse.push_frames(bytes),
            None => self.sse.finish_frames(),
        };
        let mut frames = ResponsesFrames {
            data: Vec::new(),
            next_sequence: self.next_sequence,
        };
        for frame in source {
            if self.done {
                break;
            }
            if frame.raw().len() > MAX_FRAME_BYTES {
                return Err(ConversionError::LimitExceeded);
            }
            let raw =
                std::str::from_utf8(frame.raw()).map_err(|_| ConversionError::InvalidResponse)?;
            if sse_frame_is_done(raw) {
                self.complete(&mut frames)?;
            } else {
                for event in frame
                    .events()
                    .iter()
                    .filter(|event| !event.data.trim().is_empty())
                {
                    self.project(event, &mut frames)?;
                }
            }
        }
        if chunk.is_none() && !self.done {
            self.complete(&mut frames)?;
        }
        self.next_sequence = frames.next_sequence;
        Ok(frames.data)
    }

    fn project(
        &mut self,
        event: &SseEvent,
        frames: &mut ResponsesFrames,
    ) -> Result<(), ConversionError> {
        let value: Value =
            serde_json::from_str(&event.data).map_err(|_| ConversionError::InvalidResponse)?;
        if let Some(error) = value.get("error").filter(|value| value.is_object()) {
            frames.emit(Some(event), "error", json!({"error":error}));
            self.done = true;
            return Ok(());
        }
        let id = required_text(&value, "id")?;
        if let Some(response) = &self.response {
            if response["id"].as_str() != Some(id) {
                return Err(ConversionError::InvalidResponse);
            }
        } else {
            if id.is_empty() || id.len() > 256 {
                return Err(ConversionError::InvalidResponse);
            }
            let response = json!({
                "id":id, "object":"response", "model":required_text(&value, "model")?,
                "created_at":value["created"].as_u64().ok_or(ConversionError::InvalidResponse)?,
                "status":"in_progress", "output":[]
            });
            frames.emit(
                Some(event),
                "response.created",
                json!({"response":response}),
            );
            self.response = Some(response);
        }
        let response = self
            .response
            .as_mut()
            .ok_or(ConversionError::InvalidResponse)?;
        if let Some(tier) = value.get("service_tier").and_then(Value::as_str) {
            response["service_tier"] = json!(tier);
        }
        if let Some(usage) = value.get("usage").and_then(Value::as_object) {
            response["usage"] = responses_usage(usage.clone());
        }
        let choices = value["choices"]
            .as_array()
            .ok_or(ConversionError::InvalidResponse)?;
        let choice = match choices.as_slice() {
            [] => return Ok(()),
            [choice] if choice["index"].as_u64() == Some(0) && self.finish_reason.is_none() => {
                choice
            }
            _ => return Err(ConversionError::InvalidResponse),
        };
        let delta = &choice["delta"];
        for (field, delta_type, part_field, part_type, item_type) in [
            (
                "content",
                "response.output_text.delta",
                "text",
                "output_text",
                "message",
            ),
            (
                "refusal",
                "response.refusal.delta",
                "refusal",
                "refusal",
                "message",
            ),
            (
                "reasoning_content",
                "response.reasoning_summary_text.delta",
                "text",
                "summary_text",
                "reasoning",
            ),
        ] {
            let Some(text) = delta[field].as_str().filter(|text| !text.is_empty()) else {
                continue;
            };
            self.reserve_output(text.len())?;
            let index = if let Some(&index) = self.text_items.get(field) {
                index
            } else {
                let index = self.next_output_index()?;
                let part = json!({ "type":part_type, (part_field):"" });
                let mut item = if item_type == "reasoning" {
                    json!({"id":format!("rs_{index}"), "type":"reasoning", "summary":[]})
                } else {
                    json!({"id":format!("msg_{index}"), "type":"message", "role":"assistant",
                        "status":"in_progress", "content":[]})
                };
                frames.emit(
                    Some(event),
                    "response.output_item.added",
                    json!({"output_index":index, "item":item}),
                );
                let (part_key, event_type, index_key) = if item_type == "reasoning" {
                    (
                        "summary",
                        "response.reasoning_summary_part.added",
                        "summary_index",
                    )
                } else {
                    ("content", "response.content_part.added", "content_index")
                };
                frames.emit(
                    Some(event),
                    event_type,
                    json!({
                        "output_index":index, "item_id":item["id"], (index_key):0, "part":part
                    }),
                );
                item[part_key] = json!([part]);
                self.output.push(item);
                self.text_items.insert(field, index);
                index
            };
            let item = &mut self.output[index];
            let (part_key, index_key) = if item_type == "reasoning" {
                ("summary", "summary_index")
            } else {
                ("content", "content_index")
            };
            let part = &mut item[part_key][0][part_field];
            append_text(part, text);
            frames.emit(
                Some(event),
                delta_type,
                json!({
                    "output_index":index, "item_id":item["id"], (index_key):0, "delta":text
                }),
            );
        }
        if let Some(calls) = delta.get("tool_calls").and_then(Value::as_array) {
            for call in calls {
                let tool = call["index"]
                    .as_u64()
                    .ok_or(ConversionError::InvalidResponse)?;
                let index = if let Some(&index) = self.tool_items.get(&tool) {
                    index
                } else {
                    let id = required_text(call, "id")?;
                    let name = required_text(&call["function"], "name")?;
                    if !super::valid_tool_call_id(id) || name.is_empty() || name.len() > 64 {
                        return Err(ConversionError::InvalidResponse);
                    }
                    self.reserve_output(id.len() + name.len())?;
                    let index = self.next_output_index()?;
                    let item = json!({"type":"function_call", "id":format!("fc_{index}"),
                        "call_id":id, "name":name, "arguments":"", "status":"in_progress"});
                    frames.emit(
                        Some(event),
                        "response.output_item.added",
                        json!({"output_index":index, "item":item}),
                    );
                    self.output.push(item);
                    self.tool_items.insert(tool, index);
                    index
                };
                if let Some(arguments) = call
                    .pointer("/function/arguments")
                    .and_then(Value::as_str)
                    .filter(|text| !text.is_empty())
                {
                    self.reserve_output(arguments.len())?;
                    let item = &mut self.output[index];
                    append_text(&mut item["arguments"], arguments);
                    frames.emit(Some(event), "response.function_call_arguments.delta", json!({
                        "output_index":index, "item_id":item["id"], "call_id":item["call_id"], "delta":arguments
                    }));
                }
            }
        }
        self.finish_reason = match choice["finish_reason"].as_str() {
            None if choice["finish_reason"].is_null() => None,
            Some("stop" | "tool_calls") => Some("completed"),
            Some("length") => Some("max_output_tokens"),
            Some("content_filter") => Some("content_filter"),
            _ => return Err(ConversionError::InvalidResponse),
        };
        Ok(())
    }

    fn reserve_output(&mut self, bytes: usize) -> Result<(), ConversionError> {
        self.output_bytes = self.output_bytes.saturating_add(bytes);
        if self.output_bytes > MAX_FRAME_BYTES {
            return Err(ConversionError::LimitExceeded);
        }
        Ok(())
    }

    fn next_output_index(&self) -> Result<usize, ConversionError> {
        let index = self.output.len();
        (index < MAX_ITEMS)
            .then_some(index)
            .ok_or(ConversionError::LimitExceeded)
    }

    fn complete(&mut self, frames: &mut ResponsesFrames) -> Result<(), ConversionError> {
        let reason = self.finish_reason.ok_or(ConversionError::InvalidResponse)?;
        let mut response = self
            .response
            .take()
            .ok_or(ConversionError::InvalidResponse)?;
        let status = if reason == "completed" {
            "completed"
        } else {
            "incomplete"
        };
        response["status"] = json!(status);
        if status == "incomplete" {
            response["incomplete_details"] = json!({"reason":reason});
        }
        for (index, item) in self.output.iter_mut().enumerate() {
            item["status"] = json!(status);
            match item["type"].as_str() {
                Some("message") => {
                    if let Some(part) = item["content"].get(0) {
                        let (kind, field) = if part["type"] == "refusal" {
                            ("response.refusal.done", "refusal")
                        } else {
                            ("response.output_text.done", "text")
                        };
                        frames.emit(
                            None,
                            kind,
                            json!({
                                "output_index":index, "item_id":item["id"], "content_index":0,
                                (field):part[field],
                            }),
                        );
                        frames.emit(None, "response.content_part.done", json!({
                            "output_index":index, "item_id":item["id"], "content_index":0, "part":part
                        }));
                    }
                }
                Some("reasoning") => {
                    if let Some(part) = item["summary"].get(0) {
                        let text = part["text"].as_str().unwrap_or("");
                        frames.emit(None, "response.reasoning_summary_text.done", json!({
                            "output_index":index, "item_id":item["id"], "summary_index":0, "text":text
                        }));
                        frames.emit(None, "response.reasoning_summary_part.done", json!({
                            "output_index":index, "item_id":item["id"], "summary_index":0, "part":part
                        }));
                    }
                }
                Some("function_call") => {
                    let arguments = item["arguments"].as_str().unwrap_or("");
                    frames.emit(None, "response.function_call_arguments.done", json!({
                        "output_index":index, "item_id":item["id"], "call_id":item["call_id"], "arguments":arguments
                    }));
                }
                _ => {}
            }
            frames.emit(
                None,
                "response.output_item.done",
                json!({"output_index":index, "item":item}),
            );
        }
        response["output"] = Value::Array(std::mem::take(&mut self.output));
        frames.emit(
            None,
            if status == "completed" {
                "response.completed"
            } else {
                "response.incomplete"
            },
            json!({"response":response}),
        );
        self.done = true;
        Ok(())
    }
}

fn responses_usage(mut usage: serde_json::Map<String, Value>) -> Value {
    for (chat, responses) in [
        ("prompt_tokens", "input_tokens"),
        ("completion_tokens", "output_tokens"),
        ("prompt_tokens_details", "input_tokens_details"),
        ("completion_tokens_details", "output_tokens_details"),
    ] {
        if let Some(value) = usage.shift_remove(chat) {
            usage.insert(responses.into(), value);
        }
    }
    Value::Object(usage)
}

fn append_text(value: &mut Value, text: &str) {
    if let Value::String(existing) = value {
        existing.push_str(text);
    }
}

struct ResponsesFrames {
    data: Vec<u8>,
    next_sequence: u64,
}

impl ResponsesFrames {
    fn emit(&mut self, source: Option<&SseEvent>, kind: &str, mut data: Value) {
        data["type"] = json!(kind);
        data["sequence_number"] = json!(self.next_sequence);
        self.next_sequence += 1;
        self.data.extend_from_slice(
            encode_sse_event_with_metadata(
                kind,
                &data.to_string(),
                source.and_then(|event| event.id.as_deref()),
                source.and_then(|event| event.retry),
            )
            .as_bytes(),
        );
    }
}

/// A bounded projection of one Responses stream; generated text is never retained.
pub struct ChatStreamConverter {
    model: String,
    include_usage: bool,
    identity: Option<(String, u64)>,
    items: BTreeMap<u64, OutputItem>,
    calls: BTreeMap<u64, ToolCall>,
    parts: BTreeMap<(u64, u64), ContentPart>,
    reasoning: BTreeMap<(u64, ReasoningPart, u64), ContentDigest>,
    last_text_part: Option<(u64, u64)>,
    last_refusal_part: Option<(u64, u64)>,
    terminal: Option<(String, Value)>,
    failure: bool,
    done: bool,
    pending: Vec<u8>,
}

struct OutputItem {
    kind: OutputKind,
    done: bool,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum OutputKind {
    Message,
    FunctionCall,
    Reasoning,
}

struct ToolCall {
    index: usize,
    id: String,
    name: String,
    arguments: ContentDigest,
    done: bool,
}

struct ContentPart {
    refusal: bool,
    content: ContentDigest,
    done: bool,
}

#[derive(Default)]
struct ContentDigest {
    bytes: u64,
    hash: Sha256,
}

impl ContentDigest {
    fn append(&mut self, text: &str) -> Result<(), ConversionError> {
        self.bytes = self
            .bytes
            .checked_add(text.len() as u64)
            .ok_or(ConversionError::LimitExceeded)?;
        self.hash.update(text.as_bytes());
        Ok(())
    }

    fn matches(&self, text: &str) -> bool {
        self.bytes == text.len() as u64
            && self.hash.clone().finalize() == Sha256::digest(text.as_bytes())
    }
}

impl ChatStreamConverter {
    pub fn new(model: String, include_usage: bool) -> Self {
        Self {
            model,
            include_usage,
            identity: None,
            items: BTreeMap::new(),
            calls: BTreeMap::new(),
            parts: BTreeMap::new(),
            reasoning: BTreeMap::new(),
            last_text_part: None,
            last_refusal_part: None,
            terminal: None,
            failure: false,
            done: false,
            pending: Vec::new(),
        }
    }

    pub fn push(&mut self, bytes: &[u8]) -> Result<Vec<Vec<u8>>, ConversionError> {
        if self.done {
            return Err(ConversionError::InvalidResponse);
        }
        if self
            .pending
            .len()
            .checked_add(bytes.len())
            .is_none_or(|len| len > MAX_FRAME_BYTES)
        {
            return Err(ConversionError::LimitExceeded);
        }
        self.pending.extend_from_slice(bytes);
        let Some(end) = frame_end(&self.pending) else {
            return Ok(Vec::new());
        };
        if end != self.pending.len() {
            return Err(ConversionError::InvalidResponse);
        }
        let frame =
            std::str::from_utf8(&self.pending).map_err(|_| ConversionError::InvalidResponse)?;
        let done = crate::openai::sse::sse_frame_is_done(frame);
        let events = parse_sse_events(frame).map_err(|_| ConversionError::InvalidResponse)?;
        self.pending.clear();
        if events.len() > 1 {
            return Err(ConversionError::InvalidResponse);
        }
        if done {
            if !self.failure && self.terminal.is_none() {
                return Err(ConversionError::InvalidResponse);
            }
            self.done = true;
            let mut frames = Vec::new();
            // The executor confirms terminal EOF before its encoder emits DONE.
            if let Some((reason, usage)) = self.terminal.take() {
                frames.push(self.chunk(json!({}), Some(&reason), None)?);
                if self.include_usage && !usage.is_null() {
                    frames.push(self.chunk(Value::Null, None, Some(usage))?);
                }
            }
            frames.push(DONE_SSE_FRAME.as_bytes().to_vec());
            return Ok(frames);
        }
        let Some(event) = events.into_iter().next() else {
            return Ok(Vec::new());
        };
        if event.data.trim().is_empty() {
            return Ok(Vec::new());
        }
        if self.terminal.is_some() || self.failure {
            return Err(ConversionError::InvalidResponse);
        }
        let event: Value =
            serde_json::from_str(&event.data).map_err(|_| ConversionError::InvalidResponse)?;
        let kind = required_text(&event, "type")?;
        match kind {
            "response.created" => {
                let response = event
                    .get("response")
                    .ok_or(ConversionError::InvalidResponse)?;
                let found = identity(response)?;
                if self.identity.is_some() {
                    return Err(ConversionError::InvalidResponse);
                }
                self.identity = Some(found);
                Ok(vec![self.chunk(
                    json!({"role":"assistant","content":""}),
                    None,
                    None,
                )?])
            }
            "response.in_progress" => {
                let response = event
                    .get("response")
                    .ok_or(ConversionError::InvalidResponse)?;
                if self.identity.as_ref() != Some(&identity(response)?) {
                    return Err(ConversionError::InvalidResponse);
                }
                Ok(Vec::new())
            }
            "response.metadata" => {
                // Supplemental metadata has no Chat delta. It must still belong
                // to the active response and cannot replace a terminal event.
                let response_id = required_text(&event, "response_id")?;
                if self
                    .identity
                    .as_ref()
                    .is_none_or(|(id, _)| id.strip_prefix("chatcmpl-") != Some(response_id))
                    || !event.get("metadata").is_some_and(Value::is_object)
                {
                    return Err(ConversionError::InvalidResponse);
                }
                Ok(Vec::new())
            }
            "response.output_item.added" => self.item_added(&event),
            "response.content_part.added" => {
                let part = event.get("part").ok_or(ConversionError::InvalidResponse)?;
                let key = part_key(&event)?;
                let item = self
                    .items
                    .get(&key.0)
                    .ok_or(ConversionError::InvalidResponse)?;
                if item.done || item.kind != OutputKind::Message {
                    return Err(ConversionError::InvalidResponse);
                }
                let refusal = part_kind(part)?;
                if self.parts.len() >= 256 || self.parts.contains_key(&key) {
                    return Err(ConversionError::LimitExceeded);
                }
                let text = required_text(part, if refusal { "refusal" } else { "text" })?;
                let mut content = ContentDigest::default();
                content.append(text)?;
                self.parts.insert(
                    key,
                    ContentPart {
                        refusal,
                        content,
                        done: false,
                    },
                );
                if text.is_empty() {
                    Ok(Vec::new())
                } else {
                    self.text_chunk(key, refusal, text)
                }
            }
            "response.output_text.delta" | "response.refusal.delta" => {
                let key = part_key(&event)?;
                let refusal = kind == "response.refusal.delta";
                let part = self
                    .parts
                    .get_mut(&key)
                    .ok_or(ConversionError::InvalidResponse)?;
                if part.done || part.refusal != refusal {
                    return Err(ConversionError::InvalidResponse);
                }
                let delta = required_text(&event, "delta")?;
                part.content.append(delta)?;
                self.text_chunk(key, refusal, delta)
            }
            "response.output_text.done" | "response.refusal.done" => {
                let key = part_key(&event)?;
                let refusal = kind == "response.refusal.done";
                let text = required_text(&event, if refusal { "refusal" } else { "text" })?;
                self.finish_part(key, refusal, text)?;
                Ok(Vec::new())
            }
            "response.content_part.done" => {
                let part = event.get("part").ok_or(ConversionError::InvalidResponse)?;
                let refusal = part_kind(part)?;
                let text = required_text(part, if refusal { "refusal" } else { "text" })?;
                self.finish_part(part_key(&event)?, refusal, text)?;
                Ok(Vec::new())
            }
            "response.reasoning_summary_part.added"
            | "response.reasoning_summary_part.done"
            | "response.reasoning_summary_text.delta"
            | "response.reasoning_summary_text.done" => {
                self.reasoning_event(&event, kind, ReasoningPart::Summary)
            }
            "response.reasoning_part.added"
            | "response.reasoning_part.done"
            | "response.reasoning_text.delta"
            | "response.reasoning_text.done" => {
                self.reasoning_event(&event, kind, ReasoningPart::Content)
            }
            "response.function_call_arguments.delta" => {
                let output = output_index(&event)?;
                let call = self
                    .calls
                    .get_mut(&output)
                    .ok_or(ConversionError::InvalidResponse)?;
                if call.done {
                    return Err(ConversionError::InvalidResponse);
                }
                let delta = required_text(&event, "delta")?;
                call.arguments.append(delta)?;
                let index = call.index;
                Ok(vec![self.chunk(
                    json!({"tool_calls":[{"index":index,"function":{"arguments":delta}}]}),
                    None,
                    None,
                )?])
            }
            "response.function_call_arguments.done" => {
                let call = self
                    .calls
                    .get_mut(&output_index(&event)?)
                    .ok_or(ConversionError::InvalidResponse)?;
                if !call.arguments.matches(required_text(&event, "arguments")?) {
                    return Err(ConversionError::InvalidResponse);
                }
                call.done = true;
                Ok(Vec::new())
            }
            "response.output_item.done" => {
                let item = event.get("item").ok_or(ConversionError::InvalidResponse)?;
                self.finish_item(output_index(&event)?, item)
            }
            "response.completed" | "response.incomplete" => {
                let response = event
                    .get("response")
                    .ok_or(ConversionError::InvalidResponse)?;
                if self.identity.as_ref() != Some(&identity(response)?) {
                    return Err(ConversionError::InvalidResponse);
                }
                self.validate_terminal(response)?;
                self.terminal = Some((
                    finish_reason(response, !self.calls.is_empty())?.to_owned(),
                    usage(response)?,
                ));
                Ok(Vec::new())
            }
            "response.failed" | "error" => {
                self.failure = true;
                let error = if kind == "error" {
                    event.get("error").unwrap_or(&event)
                } else {
                    event
                        .pointer("/response/error")
                        .ok_or(ConversionError::InvalidResponse)?
                };
                if !error.is_object() {
                    return Err(ConversionError::InvalidResponse);
                }
                Ok(vec![data_frame(&json!({"error":error}))])
            }
            _ => Err(ConversionError::InvalidResponse),
        }
    }

    pub fn finish(&self) -> Result<(), ConversionError> {
        if self.done && self.pending.is_empty() {
            Ok(())
        } else {
            Err(ConversionError::InvalidResponse)
        }
    }

    fn item_added(&mut self, event: &Value) -> Result<Vec<Vec<u8>>, ConversionError> {
        let item = event.get("item").ok_or(ConversionError::InvalidResponse)?;
        let output = output_index(event)?;
        let kind = output_kind(item)?;
        if self.items.len() >= MAX_ITEMS || self.items.contains_key(&output) {
            return Err(ConversionError::LimitExceeded);
        }
        self.items.insert(output, OutputItem { kind, done: false });
        match item.get("type").and_then(Value::as_str) {
            Some("message") if item.get("role").and_then(Value::as_str) == Some("assistant") => {
                Ok(Vec::new())
            }
            Some("function_call") => {
                if self.calls.len() >= MAX_ITEMS || self.calls.contains_key(&output) {
                    return Err(ConversionError::LimitExceeded);
                }
                let index = self.calls.len();
                let id = required_text(item, "call_id")?.to_owned();
                let name = required_text(item, "name")?.to_owned();
                if !super::valid_tool_call_id(&id)
                    || name.is_empty()
                    || name.len() > 64
                    || self.calls.values().any(|call| call.id == id)
                {
                    return Err(ConversionError::InvalidResponse);
                }
                let text = required_text(item, "arguments")?;
                let mut arguments = ContentDigest::default();
                arguments.append(text)?;
                self.calls.insert(
                    output,
                    ToolCall {
                        index,
                        id: id.clone(),
                        name: name.clone(),
                        arguments,
                        done: false,
                    },
                );
                Ok(vec![self.chunk(json!({"tool_calls":[{"index":index,"id":id,"type":"function","function":{"name":name,"arguments":text}}]}), None, None)?])
            }
            Some("reasoning") => Ok(Vec::new()),
            _ => Err(ConversionError::InvalidResponse),
        }
    }

    fn reasoning_event(
        &mut self,
        event: &Value,
        event_type: &str,
        kind: ReasoningPart,
    ) -> Result<Vec<Vec<u8>>, ConversionError> {
        let output = output_index(event)?;
        if self
            .items
            .get(&output)
            .is_none_or(|item| item.done || item.kind != OutputKind::Reasoning)
        {
            return Err(ConversionError::InvalidResponse);
        }
        let index_field = match kind {
            ReasoningPart::Summary => "summary_index",
            ReasoningPart::Content => "content_index",
        };
        let index = event
            .get(index_field)
            .and_then(Value::as_u64)
            .ok_or(ConversionError::InvalidResponse)?;
        let key = (output, kind, index);
        let text = if event_type.ends_with(".delta") {
            required_text(event, "delta")?
        } else if event_type.contains("_part.") {
            kind.text(event.get("part").ok_or(ConversionError::InvalidResponse)?)?
        } else {
            required_text(event, "text")?
        };
        if event_type.ends_with(".done") {
            if let Some(part) = self.reasoning.get(&key).filter(|part| part.bytes > 0) {
                return if part.matches(text) {
                    Ok(Vec::new())
                } else {
                    Err(ConversionError::InvalidResponse)
                };
            }
            return self.record_reasoning(key, text);
        }
        if event_type.ends_with(".added") && self.reasoning.contains_key(&key) {
            return Err(ConversionError::InvalidResponse);
        }
        self.record_reasoning(key, text)
    }

    fn record_reasoning(
        &mut self,
        key: (u64, ReasoningPart, u64),
        text: &str,
    ) -> Result<Vec<Vec<u8>>, ConversionError> {
        if self.reasoning.len() >= 256 && !self.reasoning.contains_key(&key) {
            return Err(ConversionError::LimitExceeded);
        }
        self.reasoning.entry(key).or_default().append(text)?;
        if text.is_empty() {
            return Ok(Vec::new());
        }
        Ok(vec![self.chunk(
            json!({"reasoning_content":text}),
            None,
            None,
        )?])
    }

    fn finish_part(
        &mut self,
        key: (u64, u64),
        refusal: bool,
        text: &str,
    ) -> Result<(), ConversionError> {
        let part = self
            .parts
            .get_mut(&key)
            .ok_or(ConversionError::InvalidResponse)?;
        if part.refusal != refusal || !part.content.matches(text) {
            return Err(ConversionError::InvalidResponse);
        }
        part.done = true;
        Ok(())
    }

    fn text_chunk(
        &mut self,
        key: (u64, u64),
        refusal: bool,
        text: &str,
    ) -> Result<Vec<Vec<u8>>, ConversionError> {
        let previous = if refusal {
            &mut self.last_refusal_part
        } else {
            &mut self.last_text_part
        };
        if previous.is_some_and(|previous| previous > key) {
            return Err(ConversionError::InvalidResponse);
        }
        *previous = Some(key);
        let delta = if refusal {
            json!({"refusal":text})
        } else {
            json!({"content":text})
        };
        Ok(vec![self.chunk(delta, None, None)?])
    }

    fn validate_item(&self, output: u64, item: &Value) -> Result<(), ConversionError> {
        let registered = self
            .items
            .get(&output)
            .ok_or(ConversionError::InvalidResponse)?;
        if registered.kind != output_kind(item)? {
            return Err(ConversionError::InvalidResponse);
        }
        match item.get("type").and_then(Value::as_str) {
            Some("function_call") => {
                let call = self
                    .calls
                    .get(&output)
                    .ok_or(ConversionError::InvalidResponse)?;
                if required_text(item, "call_id")? != call.id
                    || required_text(item, "name")? != call.name
                    || !call.arguments.matches(required_text(item, "arguments")?)
                {
                    return Err(ConversionError::InvalidResponse);
                }
            }
            Some("message") if item.get("role").and_then(Value::as_str) == Some("assistant") => {
                let content = item
                    .get("content")
                    .and_then(Value::as_array)
                    .ok_or(ConversionError::InvalidResponse)?;
                if content.len()
                    != self
                        .parts
                        .keys()
                        .filter(|(index, _)| *index == output)
                        .count()
                {
                    return Err(ConversionError::InvalidResponse);
                }
                for (index, part) in content.iter().enumerate() {
                    let refusal = part_kind(part)?;
                    let current = self
                        .parts
                        .get(&(output, index as u64))
                        .ok_or(ConversionError::InvalidResponse)?;
                    if current.refusal != refusal
                        || !current.content.matches(required_text(
                            part,
                            if refusal { "refusal" } else { "text" },
                        )?)
                    {
                        return Err(ConversionError::InvalidResponse);
                    }
                }
            }
            Some("reasoning") => {
                let mut count = 0;
                for kind in ReasoningPart::ALL {
                    for (index, part) in kind.parts(item)?.iter().enumerate() {
                        let key = (output, kind, index as u64);
                        let current = self
                            .reasoning
                            .get(&key)
                            .ok_or(ConversionError::InvalidResponse)?;
                        if !current.matches(kind.text(part)?) {
                            return Err(ConversionError::InvalidResponse);
                        }
                        count += 1;
                    }
                }
                if count
                    != self
                        .reasoning
                        .keys()
                        .filter(|(index, _, _)| *index == output)
                        .count()
                {
                    return Err(ConversionError::InvalidResponse);
                }
            }
            _ => return Err(ConversionError::InvalidResponse),
        }
        Ok(())
    }

    fn finish_item(&mut self, output: u64, item: &Value) -> Result<Vec<Vec<u8>>, ConversionError> {
        let registered = self
            .items
            .get(&output)
            .ok_or(ConversionError::InvalidResponse)?;
        if registered.done || registered.kind != output_kind(item)? {
            return Err(ConversionError::InvalidResponse);
        }
        let mut frames = Vec::new();
        if registered.kind == OutputKind::Reasoning {
            for kind in ReasoningPart::ALL {
                for (index, part) in kind.parts(item)?.iter().enumerate() {
                    let key = (output, kind, index as u64);
                    if self.reasoning.get(&key).is_none_or(|part| part.bytes == 0) {
                        frames.extend(self.record_reasoning(key, kind.text(part)?)?);
                    }
                }
            }
        }
        self.validate_item(output, item)?;
        self.items
            .get_mut(&output)
            .ok_or(ConversionError::InvalidResponse)?
            .done = true;
        if let Some(call) = self.calls.get_mut(&output) {
            call.done = true;
        }
        for ((index, _), part) in &mut self.parts {
            if *index == output {
                part.done = true;
            }
        }
        Ok(frames)
    }

    fn validate_terminal(&self, response: &Value) -> Result<(), ConversionError> {
        if self
            .items
            .iter()
            .enumerate()
            .any(|(expected, (index, item))| expected as u64 != *index || !item.done)
            || self.parts.values().any(|part| !part.done)
            || self.calls.values().any(|call| !call.done)
        {
            return Err(ConversionError::InvalidResponse);
        }
        let output = match response.get("output") {
            // A native terminal can omit its output snapshot after verified item.done events.
            None => return Ok(()),
            Some(Value::Array(output)) if output.is_empty() => return Ok(()),
            Some(Value::Array(output)) => output,
            _ => return Err(ConversionError::InvalidResponse),
        };
        super::convert_response(response, &self.model)?;
        if output.len() != self.items.len() {
            return Err(ConversionError::InvalidResponse);
        }
        let mut calls = 0;
        let mut parts = 0;
        for (index, item) in output.iter().enumerate() {
            self.validate_item(index as u64, item)?;
            if item.get("type").and_then(Value::as_str) == Some("function_call") {
                calls += 1;
            }
            if item.get("type").and_then(Value::as_str) == Some("message")
                && let Some(content) = item.get("content").and_then(Value::as_array)
            {
                parts += content.len();
            }
        }
        if calls != self.calls.len() || parts != self.parts.len() {
            return Err(ConversionError::InvalidResponse);
        }
        Ok(())
    }

    fn chunk(
        &self,
        delta: Value,
        finish: Option<&str>,
        usage: Option<Value>,
    ) -> Result<Vec<u8>, ConversionError> {
        let (id, created) = self
            .identity
            .as_ref()
            .ok_or(ConversionError::InvalidResponse)?;
        let choices = if delta.is_null() {
            Vec::new()
        } else {
            vec![json!({"index":0,"delta":delta,"finish_reason":finish,"logprobs":null})]
        };
        let mut chunk = json!({"id":id,"object":"chat.completion.chunk","created":created,"model":self.model,"choices":choices});
        if self.include_usage {
            chunk["usage"] = usage.unwrap_or(Value::Null);
        }
        Ok(data_frame(&chunk))
    }
}

fn output_kind(item: &Value) -> Result<OutputKind, ConversionError> {
    match item.get("type").and_then(Value::as_str) {
        Some("message") if item.get("role").and_then(Value::as_str) == Some("assistant") => {
            Ok(OutputKind::Message)
        }
        Some("function_call") => Ok(OutputKind::FunctionCall),
        Some("reasoning") => Ok(OutputKind::Reasoning),
        _ => Err(ConversionError::InvalidResponse),
    }
}

fn part_kind(part: &Value) -> Result<bool, ConversionError> {
    if part
        .get("annotations")
        .is_some_and(|v| !v.as_array().is_some_and(Vec::is_empty))
    {
        return Err(ConversionError::InvalidResponse);
    }
    match part.get("type").and_then(Value::as_str) {
        Some("output_text") => Ok(false),
        Some("refusal") => Ok(true),
        _ => Err(ConversionError::InvalidResponse),
    }
}

fn output_index(event: &Value) -> Result<u64, ConversionError> {
    event
        .get("output_index")
        .and_then(Value::as_u64)
        .filter(|index| *index < MAX_ITEMS as u64)
        .ok_or(ConversionError::InvalidResponse)
}

fn part_key(event: &Value) -> Result<(u64, u64), ConversionError> {
    let content = event
        .get("content_index")
        .and_then(Value::as_u64)
        .filter(|index| *index < 256)
        .ok_or(ConversionError::InvalidResponse)?;
    Ok((output_index(event)?, content))
}

fn data_frame(value: &Value) -> Vec<u8> {
    format!("data: {value}\n\n").into_bytes()
}

fn frame_end(value: &[u8]) -> Option<usize> {
    value
        .windows(2)
        .position(|p| p == b"\n\n")
        .map(|p| p + 2)
        .or_else(|| {
            value
                .windows(4)
                .position(|p| p == b"\r\n\r\n")
                .map(|p| p + 4)
        })
}
