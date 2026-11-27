//! Anthropic Messages API <-> Gemini `GenerateContentPayload` 显式双向纯转换器

use serde_json::{Value, json};

use super::{
    DecodedGeminiChunk, GeminiContent, GeminiFunctionCall, GeminiFunctionResponse,
    GeminiGenerationConfig, GeminiPart, GeminiThinkingConfig, GenerateContentPayload,
    ProtocolGeminiError,
};

/// 将 Anthropic `/v1/messages` 请求 JSON 转换为纯 `GenerateContentPayload`
pub fn request_to_generate_content(body: &Value) -> Result<GenerateContentPayload, ProtocolGeminiError> {
    let obj = body
        .as_object()
        .ok_or(ProtocolGeminiError::InvalidRequest("body must be JSON object"))?;
    let model = obj
        .get("model")
        .and_then(Value::as_str)
        .unwrap_or_default()
        .to_owned();
    let messages = obj
        .get("messages")
        .and_then(Value::as_array)
        .ok_or(ProtocolGeminiError::InvalidRequest("messages array required"))?;

    let system_instruction = match obj.get("system") {
        Some(Value::String(s)) if !s.is_empty() => Some(GeminiContent {
            role: None,
            parts: vec![GeminiPart {
                text: Some(s.clone()),
                ..Default::default()
            }],
        }),
        Some(Value::Array(blocks)) => {
            let parts: Vec<GeminiPart> = blocks
                .iter()
                .filter_map(|b| b.get("text").and_then(Value::as_str))
                .map(|t| GeminiPart {
                    text: Some(t.to_owned()),
                    ..Default::default()
                })
                .collect();
            (!parts.is_empty()).then_some(GeminiContent { role: None, parts })
        }
        _ => None,
    };

    let mut contents = Vec::new();
    for msg in messages {
        let role = match msg.get("role").and_then(Value::as_str).unwrap_or("user") {
            "assistant" => "model",
            _ => "user",
        };
        let mut parts = Vec::new();
        match msg.get("content") {
            Some(Value::String(s)) => {
                parts.push(GeminiPart {
                    text: Some(s.clone()),
                    ..Default::default()
                });
            }
            Some(Value::Array(blocks)) => {
                for block in blocks {
                    let btype = block.get("type").and_then(Value::as_str).unwrap_or("text");
                    match btype {
                        "thinking" => {
                            let text = block
                                .get("thinking")
                                .and_then(Value::as_str)
                                .map(str::to_owned);
                            let sig = block
                                .get("signature")
                                .and_then(Value::as_str)
                                .map(str::to_owned);
                            parts.push(GeminiPart {
                                text,
                                thought: Some(true),
                                thought_signature: sig,
                                ..Default::default()
                            });
                        }
                        "tool_use" => {
                            let id = block.get("id").and_then(Value::as_str).map(str::to_owned);
                            let name = block
                                .get("name")
                                .and_then(Value::as_str)
                                .unwrap_or("unknown")
                                .to_owned();
                            let args = block.get("input").cloned().unwrap_or_else(|| json!({}));
                            parts.push(GeminiPart {
                                function_call: Some(GeminiFunctionCall { id, name, args }),
                                ..Default::default()
                            });
                        }
                        "tool_result" => {
                            let id = block
                                .get("tool_use_id")
                                .and_then(Value::as_str)
                                .map(str::to_owned);
                            let name = block
                                .get("name")
                                .and_then(Value::as_str)
                                .unwrap_or("tool")
                                .to_owned();
                            let response = match block.get("content") {
                                Some(Value::String(s)) => json!({ "result": s }),
                                Some(other) => json!({ "result": other }),
                                None => json!({ "result": "" }),
                            };
                            parts.push(GeminiPart {
                                function_response: Some(GeminiFunctionResponse {
                                    id,
                                    name,
                                    response,
                                }),
                                ..Default::default()
                            });
                        }
                        _ => {
                            if let Some(text) = block.get("text").and_then(Value::as_str) {
                                parts.push(GeminiPart {
                                    text: Some(text.to_owned()),
                                    ..Default::default()
                                });
                            }
                        }
                    }
                }
            }
            _ => {}
        }
        if !parts.is_empty() {
            contents.push(GeminiContent {
                role: Some(role.to_owned()),
                parts,
            });
        }
    }

    let thinking_config = obj.get("thinking").and_then(Value::as_object).map(|t| {
        let enabled = t.get("type").and_then(Value::as_str) == Some("enabled");
        let budget = t
            .get("budget_tokens")
            .and_then(Value::as_u64)
            .and_then(|v| u32::try_from(v).ok());
        GeminiThinkingConfig {
            include_thoughts: Some(enabled),
            thinking_budget: budget,
            thinking_level: None,
        }
    });

    let tools = obj.get("tools").and_then(Value::as_array).map(|arr| {
        let decls: Vec<Value> = arr
            .iter()
            .map(|t| {
                json!({
                    "name": t.get("name").and_then(Value::as_str).unwrap_or(""),
                    "description": t.get("description").and_then(Value::as_str).unwrap_or(""),
                    "parameters": t.get("input_schema").cloned().unwrap_or_else(|| json!({"type": "object", "properties": {}})),
                })
            })
            .collect();
        vec![json!({ "functionDeclarations": decls })]
    });

    Ok(GenerateContentPayload {
        model,
        contents,
        system_instruction,
        tools,
        tool_config: None,
        generation_config: Some(GeminiGenerationConfig {
            temperature: obj.get("temperature").and_then(Value::as_f64),
            top_p: obj.get("top_p").and_then(Value::as_f64),
            max_output_tokens: obj
                .get("max_tokens")
                .and_then(Value::as_u64)
                .and_then(|v| u32::try_from(v).ok()),
            thinking_config,
            ..Default::default()
        }),
        safety_settings: None,
    })
}

/// 将单帧 Gemini 增量映射为 Anthropic Messages 流事件（含 `thinking_delta` / `signature_delta` / `input_json_delta`）
#[must_use]
pub fn chunk_to_anthropic_events(chunk: &DecodedGeminiChunk) -> Vec<(&'static str, Value)> {
    let mut events = Vec::new();
    if !chunk.thinking_deltas.is_empty() {
        events.push((
            "content_block_delta",
            json!({
                "type": "content_block_delta",
                "index": 0,
                "delta": {
                    "type": "thinking_delta",
                    "thinking": chunk.thinking_deltas.concat(),
                }
            }),
        ));
    }
    for sig in &chunk.captured_signatures {
        events.push((
            "content_block_delta",
            json!({
                "type": "content_block_delta",
                "index": 0,
                "delta": {
                    "type": "signature_delta",
                    "signature": sig.signature,
                }
            }),
        ));
    }
    if !chunk.text_deltas.is_empty() {
        events.push((
            "content_block_delta",
            json!({
                "type": "content_block_delta",
                "index": 1,
                "delta": {
                    "type": "text_delta",
                    "text": chunk.text_deltas.concat(),
                }
            }),
        ));
    }
    for (offset, fc) in chunk.function_calls.iter().enumerate() {
        let block_idx = 2 + offset;
        let id = fc
            .id
            .clone()
            .unwrap_or_else(|| format!("toolu_{}", uuid::Uuid::new_v4()));
        events.push((
            "content_block_start",
            json!({
                "type": "content_block_start",
                "index": block_idx,
                "content_block": {
                    "type": "tool_use",
                    "id": id,
                    "name": fc.name,
                    "input": {}
                }
            }),
        ));
        events.push((
            "content_block_delta",
            json!({
                "type": "content_block_delta",
                "index": block_idx,
                "delta": {
                    "type": "input_json_delta",
                    "partial_json": fc.args.to_string(),
                }
            }),
        ));
    }
    events
}
