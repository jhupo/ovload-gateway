//! Bounded Gemini SSE decoding with thought signature capture.

use serde_json::Value;

use super::{
    GeminiFunctionCall, GeminiUsageMetadata, ProtocolGeminiError, StreamTerminalUsage,
    parse_usage_metadata,
};

/// Maximum SSE frame size, including inline image data.
pub const MAX_SSE_EVENT_BYTES: usize = 8 * 1024 * 1024;

/// A thought signature captured for provider-side persistence.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CapturedThoughtSignature {
    pub tool_call_id: Option<String>,
    pub thought_text: Option<String>,
    pub signature: String,
}

#[derive(Debug, Clone, PartialEq)]
pub enum GeminiStreamPart {
    Reasoning(String),
    Text(String),
    FunctionCall(GeminiFunctionCall),
}

/// Single GenerateContent SSE response with ordered primary candidate parts.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct DecodedGeminiChunk {
    pub parts: Vec<GeminiStreamPart>,
    pub captured_signatures: Vec<CapturedThoughtSignature>,
    pub finish_reason: Option<String>,
    pub usage: Option<GeminiUsageMetadata>,
    pub raw_payload: Option<Value>,
}

/// Bounded Gemini SSE decoder.
#[derive(Debug)]
pub struct BoundedGenerateContentStreamDecoder {
    line_buffer: Vec<u8>,
    event_data: Vec<u8>,
    has_data: bool,
    max_frame_bytes: usize,
    terminal_usage: StreamTerminalUsage,
    active_thought_text: String,
    native_tool_call_ids: bool,
}

impl Default for BoundedGenerateContentStreamDecoder {
    fn default() -> Self {
        Self::new(MAX_SSE_EVENT_BYTES)
    }
}

impl BoundedGenerateContentStreamDecoder {
    #[must_use]
    pub fn new(max_frame_bytes: usize) -> Self {
        Self {
            line_buffer: Vec::new(),
            event_data: Vec::new(),
            has_data: false,
            max_frame_bytes,
            terminal_usage: StreamTerminalUsage::Unknown,
            active_thought_text: String::new(),
            native_tool_call_ids: false,
        }
    }

    /// Keep generated call IDs visible in native output when the upstream requires their echo.
    #[must_use]
    pub fn with_native_tool_call_ids(mut self, enabled: bool) -> Self {
        self.native_tool_call_ids = enabled;
        self
    }

    /// Feed upstream bytes without buffering more than `max_frame_bytes` per frame.
    pub fn push(&mut self, bytes: &[u8]) -> Result<Vec<DecodedGeminiChunk>, ProtocolGeminiError> {
        let mut out = Vec::new();
        for segment in bytes.split_inclusive(|byte| *byte == b'\n') {
            if self
                .event_data
                .len()
                .saturating_add(self.line_buffer.len())
                .saturating_add(segment.len())
                > self.max_frame_bytes
            {
                return Err(ProtocolGeminiError::FrameTooLarge {
                    max_bytes: self.max_frame_bytes,
                });
            }
            if !segment.ends_with(b"\n") {
                self.line_buffer.extend_from_slice(segment);
                continue;
            }
            let chunk = if self.line_buffer.is_empty() {
                self.decode_sse_line(segment)?
            } else {
                self.line_buffer.extend_from_slice(segment);
                let mut line = std::mem::take(&mut self.line_buffer);
                let chunk = self.decode_sse_line(&line)?;
                line.clear();
                self.line_buffer = line;
                chunk
            };
            if let Some(chunk) = chunk {
                out.push(chunk);
            }
        }
        Ok(out)
    }

    /// Flush the final frame and report any observed usage.
    pub fn finish(
        &mut self,
    ) -> Result<(Option<DecodedGeminiChunk>, StreamTerminalUsage), ProtocolGeminiError> {
        let line = std::mem::take(&mut self.line_buffer);
        let trailing = if line.is_empty() {
            self.decode_sse_event()?
        } else {
            match self.decode_sse_line(&line)? {
                Some(chunk) => Some(chunk),
                None => self.decode_sse_event()?,
            }
        };
        Ok((trailing, self.terminal_usage.clone()))
    }

    #[must_use]
    pub const fn terminal_usage(&self) -> &StreamTerminalUsage {
        &self.terminal_usage
    }

    fn decode_sse_line(
        &mut self,
        line: &[u8],
    ) -> Result<Option<DecodedGeminiChunk>, ProtocolGeminiError> {
        let line = line.strip_suffix(b"\n").unwrap_or(line);
        let line = line.strip_suffix(b"\r").unwrap_or(line);
        if line.is_empty() {
            return self.decode_sse_event();
        }
        let data = if let Some(data) = line.strip_prefix(b"data:") {
            data.strip_prefix(b" ").unwrap_or(data)
        } else if line == b"data" {
            &[]
        } else {
            return Ok(None);
        };
        if self.has_data {
            self.event_data.push(b'\n');
        }
        self.event_data.extend_from_slice(data);
        self.has_data = true;
        Ok(None)
    }

    fn decode_sse_event(&mut self) -> Result<Option<DecodedGeminiChunk>, ProtocolGeminiError> {
        self.has_data = false;
        let payload = std::mem::take(&mut self.event_data);
        let data = std::str::from_utf8(&payload)
            .map_err(|_| ProtocolGeminiError::MalformedStreamEvent)?
            .trim();
        if data.is_empty() || data == "[DONE]" {
            return Ok(None);
        }
        self.decode_json_response(data.as_bytes()).map(Some)
    }

    /// Decode one native GenerateContent response and update terminal usage.
    pub fn decode_json_response(
        &mut self,
        bytes: &[u8],
    ) -> Result<DecodedGeminiChunk, ProtocolGeminiError> {
        if bytes.len() > self.max_frame_bytes {
            return Err(ProtocolGeminiError::FrameTooLarge {
                max_bytes: self.max_frame_bytes,
            });
        }
        let mut value: Value =
            serde_json::from_slice(bytes).map_err(|_| ProtocolGeminiError::MalformedStreamEvent)?;
        if value.get("error").is_some() {
            return Err(ProtocolGeminiError::UpstreamError);
        }
        // Cloud Code wraps the public GenerateContent response under "response".
        let mut response = match value.as_object_mut() {
            Some(object) => object.remove("response").unwrap_or(value),
            None => return Err(ProtocolGeminiError::MalformedStreamEvent),
        };
        if response.get("error").is_some() {
            return Err(ProtocolGeminiError::UpstreamError);
        }
        if !response.is_object() {
            return Err(ProtocolGeminiError::MalformedStreamEvent);
        }
        let mut chunk = DecodedGeminiChunk::default();

        if response
            .pointer("/promptFeedback/blockReason")
            .and_then(Value::as_str)
            .is_some_and(|reason| !reason.is_empty() && reason != "BLOCK_REASON_UNSPECIFIED")
        {
            chunk.finish_reason = Some("SAFETY".into());
        }

        if let Some(usage_val) = response.get("usageMetadata")
            && let StreamTerminalUsage::Observed(usage) = parse_usage_metadata(usage_val)
        {
            match &mut self.terminal_usage {
                StreamTerminalUsage::Observed(previous) => previous.merge(usage),
                StreamTerminalUsage::Unknown => {
                    self.terminal_usage = StreamTerminalUsage::Observed(usage)
                }
            }
            if let StreamTerminalUsage::Observed(total) = &self.terminal_usage {
                chunk.usage = Some(total.clone());
            }
        }

        if let Some(candidates) = response.get_mut("candidates").and_then(Value::as_array_mut) {
            for (index, candidate) in candidates.iter_mut().enumerate() {
                if index > 0 && !self.native_tool_call_ids {
                    break;
                }
                if index == 0
                    && let Some(reason) = candidate
                        .get("finishReason")
                        .and_then(Value::as_str)
                        .filter(|reason| {
                            !reason.is_empty() && *reason != "FINISH_REASON_UNSPECIFIED"
                        })
                {
                    chunk.finish_reason = Some(reason.to_owned());
                }
                if let Some(parts) = candidate
                    .pointer_mut("/content/parts")
                    .and_then(Value::as_array_mut)
                {
                    for part in parts {
                        self.decode_part(part, index == 0, &mut chunk)?;
                    }
                }
            }
        }
        chunk.raw_payload = (!response.as_object().is_some_and(serde_json::Map::is_empty))
            .then_some(response);
        Ok(chunk)
    }
    fn decode_part(
        &mut self,
        part: &mut Value,
        primary: bool,
        chunk: &mut DecodedGeminiChunk,
    ) -> Result<(), ProtocolGeminiError> {
        let thought = part
            .get("thought")
            .and_then(Value::as_bool)
            .unwrap_or(false);
        if primary && let Some(text) = part.get("text").and_then(Value::as_str) {
            if thought {
                if self.active_thought_text.len().saturating_add(text.len()) > self.max_frame_bytes
                {
                    return Err(ProtocolGeminiError::FrameTooLarge {
                        max_bytes: self.max_frame_bytes,
                    });
                }
                self.active_thought_text.push_str(text);
                chunk
                    .parts
                    .push(GeminiStreamPart::Reasoning(text.to_owned()));
            } else {
                chunk.parts.push(GeminiStreamPart::Text(text.to_owned()));
            }
        }
        let mut tool_call_id = None;
        if let Some(value) = part.get_mut("functionCall") {
            let mut call: GeminiFunctionCall = serde_json::from_value(value.clone())
                .map_err(|_| ProtocolGeminiError::MalformedStreamEvent)?;
            if call.args.is_null() {
                call.args = serde_json::json!({});
            }
            if call.name.is_empty() || !call.args.is_object() {
                return Err(ProtocolGeminiError::MalformedStreamEvent);
            }
            if call.id.as_deref().is_none_or(str::is_empty) {
                let id = format!("call_{}", uuid::Uuid::new_v4().simple());
                if self.native_tool_call_ids {
                    value["id"] = Value::String(id.clone());
                }
                call.id = Some(id);
            }
            tool_call_id.clone_from(&call.id);
            if primary {
                chunk.parts.push(GeminiStreamPart::FunctionCall(call));
            }
        }
        if let Some(signature) = part
            .get("thoughtSignature")
            .and_then(Value::as_str)
            .filter(|signature| !signature.is_empty())
        {
            let thought_text =
                (primary && tool_call_id.is_none() && !self.active_thought_text.is_empty())
                    .then(|| std::mem::take(&mut self.active_thought_text));
            if primary || tool_call_id.is_some() {
                chunk.captured_signatures.push(CapturedThoughtSignature {
                    tool_call_id,
                    thought_text,
                    signature: signature.to_owned(),
                });
            }
        }
        Ok(())
    }
}
