//! Anthropic Messages SSE 增量解码器（同时驱动原生 `/v1/messages` 透传与 Responses 翻译）

use std::collections::BTreeMap;

use serde_json::{Value, json};

use crate::openai::sse::{SseEvent, SseEventDecoder};

use super::ProtocolClaudeError;

/// Anthropic Messages 流式响应的最大缓冲字节上限（32 MiB）
pub const MAX_CLAUDE_STREAM_BYTES: usize = 32 * 1024 * 1024;

/// 标准化后的 Anthropic 单事件 token 用量累积状态
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct ClaudeTokenUsage {
    pub uncached_input_tokens: u64,
    pub cache_read_input_tokens: u64,
    pub cache_creation_input_tokens: u64,
    pub output_tokens: u64,
}

impl ClaudeTokenUsage {
    #[must_use]
    pub fn from_message(value: &Value) -> Option<Self> {
        value.get("input_tokens")?.as_u64()?;
        value.get("output_tokens")?.as_u64()?;
        let mut usage = Self::default();
        usage.merge_from_json(value).ok()?;
        Some(usage)
    }

    /// 计算包含缓存命中与缓存写入的总输入 token（对齐网关全局输入口径）
    #[must_use]
    pub fn total_input_tokens(self) -> Option<u64> {
        self.uncached_input_tokens
            .checked_add(self.cache_read_input_tokens)
            .and_then(|n| n.checked_add(self.cache_creation_input_tokens))
    }

    #[must_use]
    pub fn total_tokens(self) -> Option<u64> {
        self.total_input_tokens()
            .and_then(|input| input.checked_add(self.output_tokens))
    }

    fn merge_from_json(&mut self, value: &Value) -> Result<(), ProtocolClaudeError> {
        if let Some(input) = value.get("input_tokens") {
            self.uncached_input_tokens = input
                .as_u64()
                .ok_or(ProtocolClaudeError::MalformedStreamEvent)?;
        }
        if let Some(read) = value.get("cache_read_input_tokens") {
            self.cache_read_input_tokens = read
                .as_u64()
                .ok_or(ProtocolClaudeError::MalformedStreamEvent)?;
        }
        if let Some(write) = value.get("cache_creation_input_tokens") {
            self.cache_creation_input_tokens = write
                .as_u64()
                .ok_or(ProtocolClaudeError::MalformedStreamEvent)?;
        }
        if let Some(output) = value.get("output_tokens") {
            self.output_tokens = output
                .as_u64()
                .ok_or(ProtocolClaudeError::MalformedStreamEvent)?;
        }
        Ok(())
    }
}

/// 单个原始 Anthropic SSE 帧及其解析后的结构化语义事实
#[derive(Debug, Clone)]
pub struct ClaudeStreamEvent {
    pub event_type: String,
    pub raw_json: Value,
    pub block_event: Option<ClaudeBlockEvent>,
    pub stop_reason: Option<String>,
    pub usage_snapshot: Option<ClaudeTokenUsage>,
    pub is_terminal: bool,
}

#[derive(Debug, Clone)]
pub enum ClaudeBlockEvent {
    MessageStarted {
        id: String,
        model: String,
    },
    TextStarted {
        index: u32,
        initial: String,
    },
    ThinkingStarted {
        index: u32,
        initial: String,
    },
    RedactedThinking {
        index: u32,
        data: String,
    },
    ToolUseStarted {
        index: u32,
        id: String,
        name: String,
    },
    TextDelta {
        index: u32,
        text: String,
    },
    ThinkingDelta {
        index: u32,
        thinking: String,
    },
    SignatureDelta {
        index: u32,
        signature: String,
    },
    ToolArgumentsDelta {
        index: u32,
        partial_json: String,
    },
    BlockStopped {
        index: u32,
    },
}

/// 增量解析 Anthropic `/v1/messages` SSE 流的状态机
///
/// 用于：
/// 1. 原生 `/v1/messages`（保留完整 raw JSON + thinking / signature_delta / cache usage）
/// 2. 重建非流式 Anthropic `message` JSON（用于 `stream: false` 调用方）
/// 3. 喂给 [`ClaudeToResponsesTranslator`] 输出标准 Responses SSE
pub struct ClaudeNativeSseDecoder {
    sse: SseEventDecoder,
    bytes_read: usize,
    message_id: Option<String>,
    model: String,
    usage: ClaudeTokenUsage,
    native_input_observed: bool,
    native_output_observed: bool,
    native_usage_invalid: bool,
    stop_reason: Option<String>,
    stop_sequence: Option<String>,
    finished: bool,
    blocks: BTreeMap<u32, AccumulatedBlock>,
}

fn is_metering_event(kind: &str) -> bool {
    matches!(kind, "message_start" | "message_delta" | "message_stop")
}

#[derive(Debug, Clone)]
enum AccumulatedBlock {
    Text {
        text: String,
    },
    Thinking {
        thinking: String,
        signature: String,
    },
    RedactedThinking {
        data: String,
    },
    ToolUse {
        id: String,
        name: String,
        json: String,
    },
}

impl ClaudeNativeSseDecoder {
    #[must_use]
    pub fn new(fallback_model: &str) -> Self {
        Self {
            sse: SseEventDecoder::default(),
            bytes_read: 0,
            message_id: None,
            model: fallback_model.to_owned(),
            usage: ClaudeTokenUsage::default(),
            native_input_observed: false,
            native_output_observed: false,
            native_usage_invalid: false,
            stop_reason: None,
            stop_sequence: None,
            finished: false,
            blocks: BTreeMap::new(),
        }
    }

    pub fn push(&mut self, chunk: &[u8]) -> Result<Vec<ClaudeStreamEvent>, ProtocolClaudeError> {
        self.bytes_read = self.bytes_read.checked_add(chunk.len()).ok_or(
            ProtocolClaudeError::PayloadTooLarge {
                max_bytes: MAX_CLAUDE_STREAM_BYTES,
            },
        )?;
        if self.bytes_read > MAX_CLAUDE_STREAM_BYTES {
            return Err(ProtocolClaudeError::PayloadTooLarge {
                max_bytes: MAX_CLAUDE_STREAM_BYTES,
            });
        }
        let frames = self
            .sse
            .push(chunk)
            .map_err(|_| ProtocolClaudeError::MalformedStreamEvent)?;
        let mut events = Vec::with_capacity(frames.len());
        for frame in frames {
            if frame.data.trim().is_empty() {
                continue;
            }
            if self.finished {
                return Err(ProtocolClaudeError::MalformedStreamEvent);
            }
            let value: Value = serde_json::from_str(&frame.data)
                .map_err(|_| ProtocolClaudeError::MalformedStreamEvent)?;
            if value.get("type").and_then(Value::as_str) == Some("error")
                || value.get("error").is_some()
            {
                return Err(ProtocolClaudeError::MalformedStreamEvent);
            }
            let event_type = frame
                .event
                .or_else(|| value.get("type").and_then(Value::as_str).map(str::to_owned))
                .ok_or(ProtocolClaudeError::MalformedStreamEvent)?;
            let parsed = self.ingest_event(event_type, value)?;
            events.push(parsed);
        }
        Ok(events)
    }

    pub fn finish(&self) -> Result<(), ProtocolClaudeError> {
        if !self.finished {
            return Err(ProtocolClaudeError::MalformedStreamEvent);
        }
        Ok(())
    }

    /// Observe a complete SSE event without accumulating a replacement message.
    pub fn observe_native_event(
        &mut self,
        frame: SseEvent,
    ) -> Result<Option<ClaudeStreamEvent>, ProtocolClaudeError> {
        let Ok(value) = serde_json::from_str::<Value>(&frame.data) else {
            self.native_usage_invalid |= frame.event.as_deref().is_some_and(is_metering_event);
            return Ok(None);
        };
        let event_type = frame
            .event
            .or_else(|| value.get("type")?.as_str().map(str::to_owned));
        if event_type.as_deref() == Some("error") || value.get("error").is_some() {
            return Err(ProtocolClaudeError::MalformedStreamEvent);
        }
        let Some(event_type) = event_type.filter(|_| !self.finished) else {
            return Ok(None);
        };
        let previous_usage = self.usage;
        let metering = is_metering_event(&event_type);
        if metering {
            let usage = if event_type == "message_start" {
                value.pointer("/message/usage")
            } else {
                value.get("usage")
            };
            self.native_usage_invalid |= !value.is_object()
                || (event_type == "message_start"
                    && !value.get("message").is_some_and(Value::is_object))
                || usage.is_some_and(|usage| {
                    !usage.is_object()
                        || (event_type == "message_stop"
                            && ClaudeTokenUsage::default().merge_from_json(usage).is_err())
                });
        }
        let event = self.ingest_event(event_type, value).ok();
        if let Some(event) = event.as_ref() {
            let usage = match event.event_type.as_str() {
                "message_start" => event.raw_json.pointer("/message/usage"),
                "message_delta" => event.raw_json.get("usage"),
                _ => None,
            };
            if let Some(usage) = usage {
                self.native_input_observed |= usage.get("input_tokens").is_some();
                self.native_output_observed |= usage.get("output_tokens").is_some();
            }
        } else {
            self.usage = previous_usage;
            self.native_usage_invalid |= metering;
        }
        self.blocks.clear();
        Ok(event)
    }

    #[must_use]
    pub fn native_usage(&self) -> Option<ClaudeTokenUsage> {
        (self.native_input_observed && self.native_output_observed && !self.native_usage_invalid)
            .then_some(self.usage)
    }

    #[must_use]
    pub const fn is_finished(&self) -> bool {
        self.finished
    }

    #[must_use]
    pub const fn usage(&self) -> ClaudeTokenUsage {
        self.usage
    }

    #[must_use]
    pub fn stop_reason(&self) -> Option<&str> {
        self.stop_reason.as_deref()
    }

    /// 根据已解码的流式块构建完整的非流式 Anthropic `message` JSON 响应
    #[must_use]
    pub fn into_non_streaming_message(&self) -> Value {
        let content: Vec<Value> = self
            .blocks
            .values()
            .map(|b| match b {
                AccumulatedBlock::Text { text } => json!({ "type": "text", "text": text }),
                AccumulatedBlock::Thinking {
                    thinking,
                    signature,
                } => {
                    json!({ "type": "thinking", "thinking": thinking, "signature": signature })
                }
                AccumulatedBlock::RedactedThinking { data } => {
                    json!({ "type": "redacted_thinking", "data": data })
                }
                AccumulatedBlock::ToolUse {
                    id,
                    name,
                    json: args,
                } => {
                    let input: Value = if args.trim().is_empty() {
                        json!({})
                    } else {
                        serde_json::from_str(args).unwrap_or_else(|_| json!({}))
                    };
                    json!({ "type": "tool_use", "id": id, "name": name, "input": input })
                }
            })
            .collect();
        let mut usage = json!({
            "input_tokens": self.usage.uncached_input_tokens,
            "output_tokens": self.usage.output_tokens,
        });
        if self.usage.cache_read_input_tokens > 0 {
            usage["cache_read_input_tokens"] = json!(self.usage.cache_read_input_tokens);
        }
        if self.usage.cache_creation_input_tokens > 0 {
            usage["cache_creation_input_tokens"] = json!(self.usage.cache_creation_input_tokens);
        }
        json!({
            "id": self.message_id.clone().unwrap_or_else(|| "msg_ovload".to_owned()),
            "type": "message",
            "role": "assistant",
            "model": self.model,
            "content": content,
            "stop_reason": self.stop_reason.clone().unwrap_or_else(|| "end_turn".to_owned()),
            "stop_sequence": self.stop_sequence,
            "usage": usage,
        })
    }

    fn ingest_event(
        &mut self,
        event_type: String,
        value: Value,
    ) -> Result<ClaudeStreamEvent, ProtocolClaudeError> {
        let mut block_event = None;
        let mut is_terminal = false;
        let mut usage_snapshot = None;

        match event_type.as_str() {
            "message_start" => {
                let message = value
                    .get("message")
                    .ok_or(ProtocolClaudeError::MalformedStreamEvent)?;
                let id = message
                    .get("id")
                    .and_then(Value::as_str)
                    .unwrap_or("msg_claude")
                    .to_owned();
                let model = message
                    .get("model")
                    .and_then(Value::as_str)
                    .filter(|m| !m.is_empty())
                    .unwrap_or(&self.model)
                    .to_owned();
                self.message_id = Some(id.clone());
                self.model = model.clone();
                if let Some(usage) = message.get("usage") {
                    self.usage.merge_from_json(usage)?;
                    usage_snapshot = Some(self.usage);
                }
                block_event = Some(ClaudeBlockEvent::MessageStarted { id, model });
            }
            "content_block_start" => {
                let index = value
                    .get("index")
                    .and_then(Value::as_u64)
                    .and_then(|v| u32::try_from(v).ok())
                    .ok_or(ProtocolClaudeError::MalformedStreamEvent)?;
                let cb = value
                    .get("content_block")
                    .ok_or(ProtocolClaudeError::MalformedStreamEvent)?;
                match cb.get("type").and_then(Value::as_str) {
                    Some("text") => {
                        let initial = cb
                            .get("text")
                            .and_then(Value::as_str)
                            .unwrap_or_default()
                            .to_owned();
                        self.blocks.insert(
                            index,
                            AccumulatedBlock::Text {
                                text: initial.clone(),
                            },
                        );
                        block_event = Some(ClaudeBlockEvent::TextStarted { index, initial });
                    }
                    Some("thinking") => {
                        let initial = cb
                            .get("thinking")
                            .and_then(Value::as_str)
                            .unwrap_or_default()
                            .to_owned();
                        let sig = cb
                            .get("signature")
                            .and_then(Value::as_str)
                            .unwrap_or_default()
                            .to_owned();
                        self.blocks.insert(
                            index,
                            AccumulatedBlock::Thinking {
                                thinking: initial.clone(),
                                signature: sig,
                            },
                        );
                        block_event = Some(ClaudeBlockEvent::ThinkingStarted { index, initial });
                    }
                    Some("redacted_thinking") => {
                        let data = cb
                            .get("data")
                            .and_then(Value::as_str)
                            .unwrap_or_default()
                            .to_owned();
                        self.blocks.insert(
                            index,
                            AccumulatedBlock::RedactedThinking { data: data.clone() },
                        );
                        block_event = Some(ClaudeBlockEvent::RedactedThinking { index, data });
                    }
                    Some("tool_use") | Some("server_tool_use") => {
                        let id = cb
                            .get("id")
                            .and_then(Value::as_str)
                            .ok_or(ProtocolClaudeError::MalformedStreamEvent)?
                            .to_owned();
                        let name = cb
                            .get("name")
                            .and_then(Value::as_str)
                            .ok_or(ProtocolClaudeError::MalformedStreamEvent)?
                            .to_owned();
                        self.blocks.insert(
                            index,
                            AccumulatedBlock::ToolUse {
                                id: id.clone(),
                                name: name.clone(),
                                json: String::new(),
                            },
                        );
                        block_event = Some(ClaudeBlockEvent::ToolUseStarted { index, id, name });
                    }
                    _ => return Err(ProtocolClaudeError::MalformedStreamEvent),
                }
            }
            "content_block_delta" => {
                let index = value
                    .get("index")
                    .and_then(Value::as_u64)
                    .and_then(|v| u32::try_from(v).ok())
                    .ok_or(ProtocolClaudeError::MalformedStreamEvent)?;
                let delta = value
                    .get("delta")
                    .ok_or(ProtocolClaudeError::MalformedStreamEvent)?;
                match delta.get("type").and_then(Value::as_str) {
                    Some("text_delta") => {
                        let text = delta
                            .get("text")
                            .and_then(Value::as_str)
                            .ok_or(ProtocolClaudeError::MalformedStreamEvent)?
                            .to_owned();
                        if let Some(AccumulatedBlock::Text { text: acc }) =
                            self.blocks.get_mut(&index)
                        {
                            acc.push_str(&text);
                        }
                        block_event = Some(ClaudeBlockEvent::TextDelta { index, text });
                    }
                    Some("thinking_delta") => {
                        let thinking = delta
                            .get("thinking")
                            .and_then(Value::as_str)
                            .ok_or(ProtocolClaudeError::MalformedStreamEvent)?
                            .to_owned();
                        if let Some(AccumulatedBlock::Thinking { thinking: acc, .. }) =
                            self.blocks.get_mut(&index)
                        {
                            acc.push_str(&thinking);
                        }
                        block_event = Some(ClaudeBlockEvent::ThinkingDelta { index, thinking });
                    }
                    Some("signature_delta") => {
                        let signature = delta
                            .get("signature")
                            .and_then(Value::as_str)
                            .ok_or(ProtocolClaudeError::MalformedStreamEvent)?
                            .to_owned();
                        if let Some(AccumulatedBlock::Thinking { signature: acc, .. }) =
                            self.blocks.get_mut(&index)
                        {
                            acc.push_str(&signature);
                        }
                        block_event = Some(ClaudeBlockEvent::SignatureDelta { index, signature });
                    }
                    Some("input_json_delta") => {
                        let partial = delta
                            .get("partial_json")
                            .and_then(Value::as_str)
                            .ok_or(ProtocolClaudeError::MalformedStreamEvent)?
                            .to_owned();
                        if let Some(AccumulatedBlock::ToolUse { json: acc, .. }) =
                            self.blocks.get_mut(&index)
                        {
                            acc.push_str(&partial);
                        }
                        block_event = Some(ClaudeBlockEvent::ToolArgumentsDelta {
                            index,
                            partial_json: partial,
                        });
                    }
                    _ => return Err(ProtocolClaudeError::MalformedStreamEvent),
                }
            }
            "content_block_stop" => {
                let index = value
                    .get("index")
                    .and_then(Value::as_u64)
                    .and_then(|v| u32::try_from(v).ok())
                    .ok_or(ProtocolClaudeError::MalformedStreamEvent)?;
                block_event = Some(ClaudeBlockEvent::BlockStopped { index });
            }
            "message_delta" => {
                if let Some(usage) = value.get("usage") {
                    self.usage.merge_from_json(usage)?;
                    usage_snapshot = Some(self.usage);
                }
                if let Some(reason) = value.pointer("/delta/stop_reason").and_then(Value::as_str) {
                    self.stop_reason = Some(reason.to_owned());
                }
                if let Some(seq) = value
                    .pointer("/delta/stop_sequence")
                    .and_then(Value::as_str)
                {
                    self.stop_sequence = Some(seq.to_owned());
                }
            }
            "message_stop" => {
                self.finished = true;
                is_terminal = true;
            }
            "ping" => {}
            _ => {}
        }

        Ok(ClaudeStreamEvent {
            event_type,
            raw_json: value,
            block_event,
            stop_reason: self.stop_reason.clone(),
            usage_snapshot,
            is_terminal,
        })
    }
}

/// 将 Anthropic 原生流事件增量翻译为 OpenAI Responses SSE 字节帧（完整支持 `thinking` 推理链与 `tool_use`）
pub struct ClaudeToResponsesTranslator {
    id: String,
    model: String,
    created_at: u64,
    sequence: u64,
    started: bool,
    outputs: Vec<Value>,
    block_to_output: BTreeMap<u32, usize>,
    last_usage: ClaudeTokenUsage,
    stop_reason: Option<String>,
}

impl ClaudeToResponsesTranslator {
    #[must_use]
    pub fn new(model: &str, created_at: u64) -> Self {
        Self {
            id: format!("resp_{}", uuid::Uuid::new_v4().simple()),
            model: model.to_owned(),
            created_at,
            sequence: 0,
            started: false,
            outputs: Vec::new(),
            block_to_output: BTreeMap::new(),
            last_usage: ClaudeTokenUsage::default(),
            stop_reason: None,
        }
    }

    pub fn push(&mut self, event: &ClaudeStreamEvent) -> Result<Vec<u8>, ProtocolClaudeError> {
        let mut wire = Vec::new();
        if !self.started {
            self.started = true;
            self.emit(
                json!({
                    "type": "response.created",
                    "response": {
                        "id": self.id,
                        "object": "response",
                        "created_at": self.created_at,
                        "model": self.model,
                        "status": "in_progress",
                        "output": []
                    }
                }),
                &mut wire,
            )?;
        }
        if let Some(u) = event.usage_snapshot {
            self.last_usage = u;
        }
        if let Some(ref reason) = event.stop_reason {
            self.stop_reason = Some(reason.clone());
        }
        if let Some(ref block) = event.block_event {
            match block {
                ClaudeBlockEvent::TextStarted { index, initial } => {
                    let out_idx = self.add_output(
                        json!({
                            "type": "message",
                            "id": format!("msg_{}_{}", self.id, self.outputs.len()),
                            "role": "assistant",
                            "status": "in_progress",
                            "content": [{ "type": "output_text", "text": "", "annotations": [] }]
                        }),
                        &mut wire,
                    )?;
                    self.block_to_output.insert(*index, out_idx);
                    if !initial.is_empty() {
                        self.push_delta(out_idx, initial, &mut wire)?;
                    }
                }
                ClaudeBlockEvent::ThinkingStarted { index, initial } => {
                    let out_idx = self.add_output(
                        json!({
                            "type": "reasoning",
                            "id": format!("rs_{}_{}", self.id, self.outputs.len()),
                            "status": "in_progress",
                            "summary": [{ "type": "summary_text", "text": "" }],
                        }),
                        &mut wire,
                    )?;
                    self.block_to_output.insert(*index, out_idx);
                    if !initial.is_empty() {
                        self.push_delta(out_idx, initial, &mut wire)?;
                    }
                }
                ClaudeBlockEvent::RedactedThinking { index, data } => {
                    let out_idx = self.add_output(
                        json!({
                            "type": "reasoning",
                            "id": format!("rs_{}_{}", self.id, self.outputs.len()),
                            "status": "in_progress",
                            "summary": [],
                            "encrypted_content": data,
                        }),
                        &mut wire,
                    )?;
                    self.block_to_output.insert(*index, out_idx);
                }
                ClaudeBlockEvent::ToolUseStarted { index, id, name } => {
                    let out_idx = self.add_output(
                        json!({
                            "type": "function_call",
                            "id": format!("fc_{}_{}", self.id, self.outputs.len()),
                            "call_id": id,
                            "name": name,
                            "arguments": "",
                            "status": "in_progress"
                        }),
                        &mut wire,
                    )?;
                    self.block_to_output.insert(*index, out_idx);
                }
                ClaudeBlockEvent::TextDelta { index, text } => {
                    if let Some(&out_idx) = self.block_to_output.get(index) {
                        self.push_delta(out_idx, text, &mut wire)?;
                    }
                }
                ClaudeBlockEvent::ThinkingDelta { index, thinking } => {
                    if let Some(&out_idx) = self.block_to_output.get(index) {
                        self.push_delta(out_idx, thinking, &mut wire)?;
                    }
                }
                ClaudeBlockEvent::SignatureDelta { index, signature } => {
                    if let Some(&out_idx) = self.block_to_output.get(index)
                        && let Some(item) = self.outputs.get_mut(out_idx)
                    {
                        let mut existing = item
                            .get("encrypted_content")
                            .and_then(Value::as_str)
                            .and_then(|s| s.strip_prefix("anthropic_sig_v1:"))
                            .unwrap_or("")
                            .to_owned();
                        existing.push_str(signature);
                        item["encrypted_content"] =
                            Value::String(format!("anthropic_sig_v1:{existing}"));
                    }
                }
                ClaudeBlockEvent::ToolArgumentsDelta {
                    index,
                    partial_json,
                } => {
                    if let Some(&out_idx) = self.block_to_output.get(index) {
                        self.push_delta(out_idx, partial_json, &mut wire)?;
                    }
                }
                ClaudeBlockEvent::MessageStarted { .. } | ClaudeBlockEvent::BlockStopped { .. } => {
                }
            }
        }
        if event.is_terminal {
            self.complete(&mut wire)?;
        }
        Ok(wire)
    }

    fn emit(&mut self, mut value: Value, wire: &mut Vec<u8>) -> Result<(), ProtocolClaudeError> {
        value["sequence_number"] = json!(self.sequence);
        self.sequence += 1;
        let kind = value
            .get("type")
            .and_then(Value::as_str)
            .ok_or(ProtocolClaudeError::MalformedStreamEvent)?;
        wire.extend_from_slice(format!("event: {kind}\ndata: ").as_bytes());
        serde_json::to_writer(&mut *wire, &value)
            .map_err(|_| ProtocolClaudeError::MalformedStreamEvent)?;
        wire.extend_from_slice(b"\n\n");
        Ok(())
    }

    fn add_output(
        &mut self,
        item: Value,
        wire: &mut Vec<u8>,
    ) -> Result<usize, ProtocolClaudeError> {
        if self.outputs.len() >= 128 {
            return Err(ProtocolClaudeError::MalformedStreamEvent);
        }
        let index = self.outputs.len();
        self.outputs.push(item.clone());
        self.emit(
            json!({
                "type": "response.output_item.added",
                "output_index": index,
                "item": item
            }),
            wire,
        )?;
        match item["type"].as_str() {
            Some("message") => {
                let part = item["content"][0].clone();
                self.emit(
                    json!({
                        "type": "response.content_part.added",
                        "output_index": index,
                        "item_id": item["id"],
                        "content_index": 0,
                        "part": part
                    }),
                    wire,
                )?;
            }
            Some("reasoning") => {
                if let Some(part) = item
                    .get("summary")
                    .and_then(Value::as_array)
                    .and_then(|s| s.first())
                    .cloned()
                {
                    self.emit(
                        json!({
                            "type": "response.reasoning_summary_part.added",
                            "output_index": index,
                            "item_id": item["id"],
                            "summary_index": 0,
                            "part": part
                        }),
                        wire,
                    )?;
                }
            }
            _ => {}
        }
        Ok(index)
    }

    fn push_delta(
        &mut self,
        index: usize,
        delta: &str,
        wire: &mut Vec<u8>,
    ) -> Result<(), ProtocolClaudeError> {
        let item = self
            .outputs
            .get_mut(index)
            .ok_or(ProtocolClaudeError::MalformedStreamEvent)?;
        let kind = item["type"].as_str().unwrap_or("").to_owned();
        let target = match kind.as_str() {
            "function_call" => item.get_mut("arguments"),
            "reasoning" => item
                .get_mut("summary")
                .and_then(Value::as_array_mut)
                .and_then(|parts| parts.first_mut())
                .and_then(|p| p.get_mut("text")),
            _ => item
                .get_mut("content")
                .and_then(Value::as_array_mut)
                .and_then(|parts| parts.first_mut())
                .and_then(|p| p.get_mut("text")),
        }
        .ok_or(ProtocolClaudeError::MalformedStreamEvent)?;
        let mut acc = target
            .as_str()
            .ok_or(ProtocolClaudeError::MalformedStreamEvent)?
            .to_owned();
        if acc.len().saturating_add(delta.len()) > 8 * 1024 * 1024 {
            return Err(ProtocolClaudeError::MalformedStreamEvent);
        }
        acc.push_str(delta);
        *target = Value::String(acc);
        let ev_type = match kind.as_str() {
            "function_call" => "response.function_call_arguments.delta",
            "reasoning" => "response.reasoning_summary_text.delta",
            _ => "response.output_text.delta",
        };
        let id = item["id"].clone();
        let mut event = json!({
            "type": ev_type,
            "output_index": index,
            "item_id": id,
            "delta": delta
        });
        match kind.as_str() {
            "reasoning" => event["summary_index"] = json!(0),
            "function_call" => {}
            _ => event["content_index"] = json!(0),
        }
        self.emit(event, wire)
    }

    fn complete(&mut self, wire: &mut Vec<u8>) -> Result<(), ProtocolClaudeError> {
        let input = self
            .last_usage
            .total_input_tokens()
            .ok_or(ProtocolClaudeError::MalformedStreamEvent)?;
        let total = self
            .last_usage
            .total_tokens()
            .ok_or(ProtocolClaudeError::MalformedStreamEvent)?;
        let usage = json!({
            "input_tokens": input,
            "output_tokens": self.last_usage.output_tokens,
            "total_tokens": total,
            "input_tokens_details": {
                "cached_tokens": self.last_usage.cache_read_input_tokens,
                "cache_write_tokens": self.last_usage.cache_creation_input_tokens,
            }
        });
        for index in 0..self.outputs.len() {
            if self.outputs[index]["type"] == "function_call"
                && self.outputs[index]["arguments"] == ""
            {
                self.push_delta(index, "{}", wire)?;
            }
            let mut item = self.outputs[index].clone();
            item["status"] = json!("completed");
            match item["type"].as_str() {
                Some("function_call") => {
                    self.emit(
                        json!({
                            "type": "response.function_call_arguments.done",
                            "output_index": index,
                            "item_id": item["id"],
                            "name": item["name"],
                            "arguments": item["arguments"]
                        }),
                        wire,
                    )?;
                }
                Some("reasoning") => {
                    if let Some(part) = item
                        .get("summary")
                        .and_then(Value::as_array)
                        .and_then(|s| s.first())
                    {
                        self.emit(
                            json!({
                                "type": "response.reasoning_summary_text.done",
                                "output_index": index,
                                "item_id": item["id"],
                                "summary_index": 0,
                                "text": part["text"]
                            }),
                            wire,
                        )?;
                        self.emit(
                            json!({
                                "type": "response.reasoning_summary_part.done",
                                "output_index": index,
                                "item_id": item["id"],
                                "summary_index": 0,
                                "part": part
                            }),
                            wire,
                        )?;
                    }
                }
                _ => {
                    if let Some(part) = item
                        .get("content")
                        .and_then(Value::as_array)
                        .and_then(|c| c.first())
                    {
                        self.emit(
                            json!({
                                "type": "response.output_text.done",
                                "output_index": index,
                                "item_id": item["id"],
                                "content_index": 0,
                                "text": part["text"]
                            }),
                            wire,
                        )?;
                        self.emit(
                            json!({
                                "type": "response.content_part.done",
                                "output_index": index,
                                "item_id": item["id"],
                                "content_index": 0,
                                "part": part
                            }),
                            wire,
                        )?;
                    }
                }
            }
            self.outputs[index] = item.clone();
            self.emit(
                json!({
                    "type": "response.output_item.done",
                    "output_index": index,
                    "item": item
                }),
                wire,
            )?;
        }
        let incomplete_reason = match self.stop_reason.as_deref() {
            Some("max_tokens") => Some("max_output_tokens"),
            Some("refusal") => Some("content_filter"),
            _ => None,
        };
        let status = if incomplete_reason.is_some() {
            "incomplete"
        } else {
            "completed"
        };
        self.emit(
            json!({
                "type": format!("response.{status}"),
                "response": {
                    "id": self.id,
                    "object": "response",
                    "created_at": self.created_at,
                    "model": self.model,
                    "status": status,
                    "output": self.outputs,
                    "usage": usage,
                    "incomplete_details": incomplete_reason.map(|reason| json!({ "reason": reason }))
                }
            }),
            wire,
        )
    }
}
