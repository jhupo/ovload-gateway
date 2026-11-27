//! 有界内存 Gemini SSE 流式解码器（单帧 8 MiB 硬上限 + 思维签名旁路捕获）

use serde_json::Value;

use super::{
    GeminiFunctionCall, GeminiInlineData, GeminiUsageMetadata, ProtocolGeminiError,
    StreamTerminalUsage, parse_usage_metadata,
};

/// 单条 SSE 事件硬上限（8 MiB，兼顾生图 `inlineData` 与内存有界保护）
pub const MAX_SSE_EVENT_BYTES: usize = 8 * 1024 * 1024;

/// 响应流中旁路捕获到的真实 `thoughtSignature`，供 `provider-gemini` 异步写入 Redis
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CapturedThoughtSignature {
    pub tool_call_id: Option<String>,
    pub thought_text: Option<String>,
    pub signature: String,
}

/// 单帧解码出的结构化 Gemini 流事件
#[derive(Debug, Clone, Default, PartialEq)]
pub struct DecodedGeminiChunk {
    pub thinking_deltas: Vec<String>,
    pub text_deltas: Vec<String>,
    pub function_calls: Vec<GeminiFunctionCall>,
    pub inline_images: Vec<GeminiInlineData>,
    pub captured_signatures: Vec<CapturedThoughtSignature>,
    pub finish_reason: Option<String>,
    pub usage: Option<GeminiUsageMetadata>,
    pub raw_payload: Option<Value>,
}

/// 有界内存 Gemini SSE 状态机
#[derive(Debug)]
pub struct BoundedGenerateContentStreamDecoder {
    line_buffer: Vec<u8>,
    max_frame_bytes: usize,
    terminal_usage: StreamTerminalUsage,
    active_thought_text: String,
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
            max_frame_bytes,
            terminal_usage: StreamTerminalUsage::Unknown,
            active_thought_text: String::new(),
        }
    }

    /// 增量喂入上游 SSE 字节分片，严格保证缓冲不超过 `max_frame_bytes`
    pub fn push(&mut self, bytes: &[u8]) -> Result<Vec<DecodedGeminiChunk>, ProtocolGeminiError> {
        if self.line_buffer.len().saturating_add(bytes.len()) > self.max_frame_bytes {
            return Err(ProtocolGeminiError::FrameTooLarge {
                max_bytes: self.max_frame_bytes,
            });
        }
        self.line_buffer.extend_from_slice(bytes);
        let mut out = Vec::new();
        while let Some(pos) = memchr::memchr(b'\n', &self.line_buffer) {
            let mut line: Vec<u8> = self.line_buffer.drain(..=pos).collect();
            if line.ends_with(b"\n") {
                line.pop();
            }
            if line.ends_with(b"\r") {
                line.pop();
            }
            if let Some(chunk) = self.decode_sse_line(&line)? {
                out.push(chunk);
            }
        }
        Ok(out)
    }

    /// 流结束时冲洗尾部缓冲并返回最终捕获的 Usage 观测（绝不伪造 0）
    pub fn finish(&mut self) -> Result<(Option<DecodedGeminiChunk>, StreamTerminalUsage), ProtocolGeminiError> {
        let trailing = if self.line_buffer.is_empty() {
            None
        } else {
            let line = std::mem::take(&mut self.line_buffer);
            self.decode_sse_line(&line)?
        };
        Ok((trailing, self.terminal_usage.clone()))
    }

    #[must_use]
    pub const fn terminal_usage(&self) -> &StreamTerminalUsage {
        &self.terminal_usage
    }

    fn decode_sse_line(&mut self, line: &[u8]) -> Result<Option<DecodedGeminiChunk>, ProtocolGeminiError> {
        let text = std::str::from_utf8(line)
            .map_err(|_| ProtocolGeminiError::MalformedStreamEvent)?
            .trim();
        if text.is_empty() || text.starts_with(':') {
            return Ok(None);
        }
        let Some(data) = text.strip_prefix("data:") else {
            return Ok(None);
        };
        let data = data.trim();
        if data.is_empty() || data == "[DONE]" {
            return Ok(None);
        }
        let value: Value =
            serde_json::from_str(data).map_err(|_| ProtocolGeminiError::MalformedStreamEvent)?;
        // 兼容 v1internal {"response": {...}} 与标准原生 {...} 两种顶层形态
        let response = value.get("response").unwrap_or(&value);
        let mut chunk = DecodedGeminiChunk {
            raw_payload: Some(response.clone()),
            ..Default::default()
        };

        if let Some(usage_val) = response.get("usageMetadata")
            && let StreamTerminalUsage::Observed(usage) = parse_usage_metadata(usage_val)
        {
            self.terminal_usage = StreamTerminalUsage::Observed(usage.clone());
            chunk.usage = Some(usage);
        }

        if let Some(candidates) = response.get("candidates").and_then(Value::as_array)
            && let Some(first) = candidates.first()
        {
            if let Some(reason) = first.get("finishReason").and_then(Value::as_str) {
                chunk.finish_reason = Some(reason.to_owned());
            }
            if let Some(parts) = first
                .get("content")
                .and_then(|c| c.get("parts"))
                .and_then(Value::as_array)
            {
                for part in parts {
                    let is_thought = part.get("thought").and_then(Value::as_bool).unwrap_or(false);
                    let sig = part
                        .get("thoughtSignature")
                        .or_else(|| part.get("thought_signature"))
                        .and_then(Value::as_str)
                        .filter(|s| !s.is_empty())
                        .map(str::to_owned);

                    if let Some(text_part) = part.get("text").and_then(Value::as_str) {
                        if is_thought {
                            self.active_thought_text.push_str(text_part);
                            chunk.thinking_deltas.push(text_part.to_owned());
                        } else {
                            chunk.text_deltas.push(text_part.to_owned());
                        }
                    }

                    let mut call_id_for_sig = None;
                    if let Some(fc) = part.get("functionCall")
                        && let Ok(parsed_fc) = serde_json::from_value::<GeminiFunctionCall>(fc.clone())
                    {
                        call_id_for_sig = parsed_fc.id.clone();
                        chunk.function_calls.push(parsed_fc);
                    }

                    if let Some(inline) = part.get("inlineData")
                        && let Ok(parsed_img) = serde_json::from_value::<GeminiInlineData>(inline.clone())
                    {
                        chunk.inline_images.push(parsed_img);
                    }

                    if let Some(signature) = sig {
                        let thought_snapshot = if self.active_thought_text.is_empty() {
                            None
                        } else {
                            Some(self.active_thought_text.clone())
                        };
                        chunk.captured_signatures.push(CapturedThoughtSignature {
                            tool_call_id: call_id_for_sig,
                            thought_text: thought_snapshot,
                            signature,
                        });
                    }
                }
            }
        }
        Ok(Some(chunk))
    }
}
