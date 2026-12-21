//! Anthropic JSON and SSE projections of a single Gemini generation.
use ovload_core::{
    error::ProviderError,
    event::{FinishReason, GatewayEvent, ProtocolWireEvent, ProviderEvent},
};
use ovload_protocol::gemini::{DecodedGeminiChunk, GeminiStreamPart};
use serde_json::{Value, json};

use super::{dispatch::canonical_batch, openai::invalid_stream};

#[derive(Default)]
pub(super) struct MessagesOutput {
    streaming: bool,
    started: bool,
    next_index: usize,
    active: Option<&'static str>,
    content: Vec<Value>,
    retained_bytes: usize,
    usage: Value,
}

impl MessagesOutput {
    pub(super) fn new(streaming: bool) -> Self {
        Self {
            streaming,
            usage: json!({}),
            ..Self::default()
        }
    }

    fn stop_block(&mut self, frames: &mut Vec<Value>) {
        if self.active.take().is_some() && self.streaming {
            frames.push(json!({"type":"content_block_stop","index":self.next_index - 1}));
        }
    }

    fn start_block(&mut self, kind: &'static str, block: Value, frames: &mut Vec<Value>) {
        self.stop_block(frames);
        if self.streaming {
            frames.push(
                json!({"type":"content_block_start","index":self.next_index,"content_block":block}),
            );
        } else {
            self.content.push(block);
        }
        self.next_index += 1;
        self.active = Some(kind);
    }

    fn text(&mut self, text: &str, thinking: bool, frames: &mut Vec<Value>) {
        let kind = if thinking { "thinking" } else { "text" };
        if self.active != Some(kind) {
            let mut block = json!({"type":kind});
            block[kind] = json!("");
            if thinking && self.streaming {
                block["signature"] = json!("");
            }
            self.start_block(kind, block, frames);
        }
        let index = self.next_index - 1;
        if self.streaming {
            let mut delta = json!({"type":format!("{kind}_delta")});
            delta[kind] = json!(text);
            frames.push(json!({"type":"content_block_delta","index":index,"delta":delta}));
        } else if let Value::String(value) = &mut self.content[index][kind] {
            value.push_str(text);
        }
    }

    pub(super) fn project(
        &mut self,
        frame: Option<&DecodedGeminiChunk>,
        facts: Vec<GatewayEvent>,
        id: &str,
        model: &str,
    ) -> Result<Vec<ProviderEvent>, ProviderError> {
        let mut frames = Vec::new();
        let message = || {
            json!({"type":"message","id":id,"role":"assistant","model":model,"content":[],
            "stop_reason":null,"stop_sequence":null})
        };
        if let Some(usage) = frame.and_then(|f| f.usage.as_ref()) {
            if let Some(input) = usage.prompt_token_count {
                self.usage["input_tokens"] =
                    json!(input.saturating_sub(usage.cached_content_token_count.unwrap_or(0)));
            }
            if let Some(cached) = usage.cached_content_token_count {
                self.usage["cache_read_input_tokens"] = json!(cached);
            }
            if let Some(output) = usage
                .total_token_count
                .zip(usage.prompt_token_count)
                .and_then(|(total, input)| total.checked_sub(input))
                .or_else(|| {
                    usage.candidates_token_count.map(|tokens| {
                        tokens.saturating_add(usage.thoughts_token_count.unwrap_or(0))
                    })
                })
            {
                self.usage["output_tokens"] = json!(output);
            }
        }
        if !self.started
            && (!facts.is_empty()
                || frame.is_none()
                || frame.is_some_and(|chunk| {
                    chunk
                        .raw_payload
                        .as_ref()
                        .and_then(|value| value.pointer("/candidates/0/content/parts"))
                        .and_then(Value::as_array)
                        .is_some_and(|parts| !parts.is_empty())
                }))
        {
            self.started = true;
            if self.streaming {
                let mut start = message();
                start["usage"] = self.usage.clone();
                frames.push(json!({"type":"message_start","message":start}));
            }
        }
        if let Some(frame) = frame
            && let Some(parts) = frame
                .raw_payload
                .as_ref()
                .and_then(|v| v.pointer("/candidates/0/content/parts"))
                .and_then(Value::as_array)
        {
            let mut calls = frame.parts.iter().filter_map(|part| match part {
                GeminiStreamPart::FunctionCall(call) => Some(call),
                _ => None,
            });
            for part in parts {
                if part.get("text").and_then(Value::as_str).is_none()
                    && part.get("functionCall").is_none()
                    && part.get("thoughtSignature").is_none()
                {
                    return Err(invalid_stream());
                }
                if !self.streaming {
                    self.retained_bytes =
                        self.retained_bytes.saturating_add(part.to_string().len());
                    if self.retained_bytes > 16 * 1024 * 1024 {
                        return Err(invalid_stream());
                    }
                }
                if let Some(text) = part.get("text").and_then(Value::as_str) {
                    self.text(
                        text,
                        part.get("thought").and_then(Value::as_bool) == Some(true),
                        &mut frames,
                    );
                }
                if part.get("functionCall").is_some() {
                    let call = calls.next().ok_or_else(invalid_stream)?;
                    let args = if call.args.is_null() {
                        json!({})
                    } else {
                        call.args.clone()
                    };
                    if !args.is_object() {
                        return Err(invalid_stream());
                    }
                    self.start_block(
                        "tool_use",
                        json!({"type":"tool_use","id":call.id,"name":call.name,
                        "input":if self.streaming { json!({}) } else { args.clone() }}),
                        &mut frames,
                    );
                    if self.streaming {
                        frames.push(
                            json!({"type":"content_block_delta","index":self.next_index-1,
                            "delta":{"type":"input_json_delta","partial_json":args.to_string()}}),
                        );
                    }
                    self.stop_block(&mut frames);
                } else if let Some(sig) = part
                    .get("thoughtSignature")
                    .and_then(Value::as_str)
                    .filter(|signature| !signature.is_empty())
                {
                    if self.active != Some("thinking") {
                        self.start_block(
                            "thinking",
                            json!({"type":"thinking","thinking":"","signature":""}),
                            &mut frames,
                        );
                    }
                    let index = self.next_index - 1;
                    if self.streaming {
                        frames.push(json!({"type":"content_block_delta","index":index,"delta":{"type":"signature_delta","signature":sig}}));
                    } else {
                        self.content[index]["signature"] = json!(sig);
                    }
                    self.stop_block(&mut frames);
                } else if part.get("inlineData").is_some() {
                    return Err(invalid_stream());
                }
            }
        }
        if let Some(meta) = facts.iter().find_map(|fact| match fact {
            GatewayEvent::Completed(meta) => Some(meta),
            _ => None,
        }) {
            let reason = match meta.finish_reason() {
                Some(FinishReason::Stop) => "end_turn",
                Some(FinishReason::ToolCall) => "tool_use",
                Some(FinishReason::Length) => "max_tokens",
                Some(FinishReason::ContentFilter) => "refusal",
                _ => return Err(invalid_stream()),
            };
            self.stop_block(&mut frames);
            if self.streaming {
                frames.push(json!({"type":"message_delta","delta":{"stop_reason":reason,"stop_sequence":null},"usage":self.usage}));
                frames.push(json!({"type":"message_stop"}));
            } else {
                let mut body = message();
                body["content"] = Value::Array(std::mem::take(&mut self.content));
                body["stop_reason"] = json!(reason);
                body["usage"] = self.usage.clone();
                frames.push(body);
            }
        }
        let mut events = Vec::with_capacity(frames.len());
        for frame in frames {
            let kind = self
                .streaming
                .then(|| frame["type"].as_str().unwrap_or_default().to_owned());
            let wire =
                ProtocolWireEvent::json("claude", kind, frame).map_err(|_| invalid_stream())?;
            events.push(ProviderEvent::wire(wire));
        }
        if let Some(last) = events.pop() {
            events.push(facts.into_iter().fold(last, ProviderEvent::with_fact));
        } else if let Some(event) = canonical_batch(facts) {
            events.push(event);
        }
        Ok(events)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use ovload_core::event::ResponseMeta;
    use ovload_protocol::gemini::{BoundedGenerateContentStreamDecoder, messages};

    #[test]
    fn same_upstream_parts_round_trip_as_messages_json_and_sse() {
        let parts = json!([
            {"text":"plan","thought":true,"thoughtSignature":"sig"},
            {"text":"before"},
            {"functionCall":{"name":"lookup","args":{"key":"a"}},"thoughtSignature":"tool-sig"},
            {"text":"after"}
        ]);
        let upstream = json!({"candidates":[{"content":{"parts":parts},"finishReason":"STOP"}],
            "usageMetadata":{"promptTokenCount":11,"candidatesTokenCount":4,"thoughtsTokenCount":2,"totalTokenCount":17}});
        let mut decoder = BoundedGenerateContentStreamDecoder::default();
        let frame = decoder
            .push(format!("data: {upstream}\n\n").as_bytes())
            .unwrap()
            .pop()
            .unwrap();
        let call_id = frame
            .parts
            .iter()
            .find_map(|part| match part {
                GeminiStreamPart::FunctionCall(call) => call.id.as_deref(),
                _ => None,
            })
            .unwrap();
        assert_eq!(
            frame
                .captured_signatures
                .last()
                .unwrap()
                .tool_call_id
                .as_deref(),
            Some(call_id)
        );
        let meta = ResponseMeta::new("msg_1", "model");
        let project = |stream| {
            let mut out = MessagesOutput::new(stream);
            let mut events = out
                .project(
                    Some(&frame),
                    vec![GatewayEvent::Started(meta.clone())],
                    "msg_1",
                    "model",
                )
                .unwrap();
            events.extend(
                out.project(
                    None,
                    vec![GatewayEvent::Completed(
                        meta.clone().with_finish_reason(FinishReason::ToolCall),
                    )],
                    "msg_1",
                    "model",
                )
                .unwrap(),
            );
            events
                .into_iter()
                .filter_map(|e| e.into_parts().1.map(|wire| wire.into_data()))
                .collect::<Vec<_>>()
        };
        let json = project(false);
        assert_eq!(json.len(), 1);
        let msg = &json[0];
        assert_eq!(
            msg["content"][0],
            json!({"type":"thinking","thinking":"plan","signature":"sig"})
        );
        assert_eq!(
            msg["content"][2],
            json!({"type":"tool_use","id":call_id,"name":"lookup","input":{"key":"a"}})
        );
        assert_eq!(msg["content"][3]["text"], "after");
        assert_eq!(msg["stop_reason"], "tool_use");
        assert_eq!(msg["usage"]["output_tokens"], 6);

        let events = project(true);
        assert_eq!(events.first().unwrap()["type"], "message_start");
        assert_eq!(events.last().unwrap()["type"], "message_stop");
        assert_eq!(
            events
                .iter()
                .filter(|e| e["type"] == "message_stop")
                .count(),
            1
        );
        let starts = events
            .iter()
            .filter(|e| e["type"] == "content_block_start")
            .collect::<Vec<_>>();
        assert_eq!(starts.len(), 4);
        for (i, start) in starts.iter().enumerate() {
            assert_eq!(start["index"], i);
        }
        assert_eq!(starts[2]["content_block"]["id"], call_id);
        assert_eq!(events[events.len() - 2]["delta"]["stop_reason"], "tool_use");
        let next = json!({"model":"model","max_tokens":100,"messages":[
            {"role":"user","content":"hi"},{"role":"assistant","content":msg["content"]},
            {"role":"user","content":[{"type":"tool_result","tool_use_id":call_id,"content":"found"}]}
        ]});
        let payload = messages::request_to_generate_content(&next).unwrap();
        let result = payload.contents[2].parts[0]
            .function_response
            .as_ref()
            .unwrap();
        assert_eq!(result.id.as_deref(), Some(call_id));
        assert_eq!(result.name, "lookup");
        assert_eq!(result.response["result"], "found");
    }

    #[test]
    fn unsupported_and_orphaned_tool_results_fail_before_projection() {
        for block in [
            json!({"type":"tool_result","tool_use_id":"unknown","content":"found"}),
            json!({"type":"image","source":{}}),
        ] {
            assert!(
                messages::request_to_generate_content(&json!({"model":"model","max_tokens":16,
                "messages":[{"role":"user","content":[block]}]}))
                .is_err()
            );
        }
    }
    #[test]
    fn a_standalone_signature_completes_a_thinking_block() {
        let mut decoder = BoundedGenerateContentStreamDecoder::default();
        let frames = decoder
            .push(
                br#"data: {"candidates":[{"content":{"parts":[{"thoughtSignature":"signed"}]}}]}

"#,
            )
            .unwrap();
        let meta = ResponseMeta::new("msg_2", "model");
        let mut output = MessagesOutput::new(true);
        let events = output
            .project(
                Some(&frames[0]),
                vec![GatewayEvent::Started(meta)],
                "msg_2",
                "model",
            )
            .unwrap();
        let data: Vec<_> = events
            .iter()
            .filter_map(|event| event.wire_event().map(|wire| wire.data()))
            .collect();
        assert_eq!(data[1]["content_block"]["type"], "thinking");
        assert_eq!(
            data[2]["delta"],
            json!({"type":"signature_delta","signature":"signed"})
        );
        assert_eq!(data[3]["type"], "content_block_stop");
    }
}
