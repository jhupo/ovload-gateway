//! OpenAI Responses API <-> Gemini `GenerateContentPayload` 显式双向纯转换器

use serde_json::{Value, json};

use super::{
    DecodedGeminiChunk, GeminiContent, GeminiFunctionCall, GeminiFunctionResponse,
    GeminiGenerationConfig, GeminiPart, GenerateContentPayload, ProtocolGeminiError,
};

/// 将 OpenAI `/v1/responses` 请求 JSON 转换为纯 `GenerateContentPayload`
pub fn request_to_generate_content(body: &Value) -> Result<GenerateContentPayload, ProtocolGeminiError> {
    let obj = body
        .as_object()
        .ok_or(ProtocolGeminiError::InvalidRequest("body must be JSON object"))?;
    let model = obj
        .get("model")
        .and_then(Value::as_str)
        .unwrap_or_default()
        .to_owned();

    let system_instruction = obj
        .get("instructions")
        .and_then(Value::as_str)
        .filter(|s| !s.is_empty())
        .map(|s| GeminiContent {
            role: None,
            parts: vec![GeminiPart {
                text: Some(s.to_owned()),
                ..Default::default()
            }],
        });

    let mut contents = Vec::new();
    match obj.get("input") {
        Some(Value::String(text)) => {
            contents.push(GeminiContent {
                role: Some("user".to_owned()),
                parts: vec![GeminiPart {
                    text: Some(text.clone()),
                    ..Default::default()
                }],
            });
        }
        Some(Value::Array(items)) => {
            for item in items {
                let item_type = item.get("type").and_then(Value::as_str).unwrap_or("message");
                match item_type {
                    "function_call" => {
                        let id = item.get("call_id").and_then(Value::as_str).map(str::to_owned);
                        let name = item
                            .get("name")
                            .and_then(Value::as_str)
                            .unwrap_or("unknown")
                            .to_owned();
                        let args_raw = item
                            .get("arguments")
                            .and_then(Value::as_str)
                            .unwrap_or("{}");
                        let args = serde_json::from_str::<Value>(args_raw)
                            .unwrap_or_else(|_| json!({}));
                        contents.push(GeminiContent {
                            role: Some("model".to_owned()),
                            parts: vec![GeminiPart {
                                function_call: Some(GeminiFunctionCall { id, name, args }),
                                ..Default::default()
                            }],
                        });
                    }
                    "function_call_output" => {
                        let id = item.get("call_id").and_then(Value::as_str).map(str::to_owned);
                        let name = item
                            .get("name")
                            .and_then(Value::as_str)
                            .unwrap_or("tool")
                            .to_owned();
                        let output_raw = item
                            .get("output")
                            .and_then(Value::as_str)
                            .unwrap_or("");
                        let response = serde_json::from_str::<Value>(output_raw)
                            .unwrap_or_else(|_| json!({ "result": output_raw }));
                        contents.push(GeminiContent {
                            role: Some("user".to_owned()),
                            parts: vec![GeminiPart {
                                function_response: Some(GeminiFunctionResponse {
                                    id,
                                    name,
                                    response,
                                }),
                                ..Default::default()
                            }],
                        });
                    }
                    _ => {
                        let role = match item.get("role").and_then(Value::as_str).unwrap_or("user") {
                            "assistant" => "model",
                            _ => "user",
                        };
                        let text = match item.get("content") {
                            Some(Value::String(s)) => s.clone(),
                            Some(Value::Array(parts)) => parts
                                .iter()
                                .filter_map(|p| p.get("text").and_then(Value::as_str))
                                .collect::<String>(),
                            _ => String::new(),
                        };
                        if !text.is_empty() {
                            contents.push(GeminiContent {
                                role: Some(role.to_owned()),
                                parts: vec![GeminiPart {
                                    text: Some(text),
                                    ..Default::default()
                                }],
                            });
                        }
                    }
                }
            }
        }
        _ => {
            return Err(ProtocolGeminiError::InvalidRequest("input is required"));
        }
    }

    let tools = obj.get("tools").and_then(Value::as_array).map(|arr| {
        let decls: Vec<Value> = arr
            .iter()
            .filter(|t| t.get("type").and_then(Value::as_str) == Some("function"))
            .map(|t| {
                json!({
                    "name": t.get("name").and_then(Value::as_str).unwrap_or(""),
                    "description": t.get("description").and_then(Value::as_str).unwrap_or(""),
                    "parameters": t.get("parameters").cloned().unwrap_or_else(|| json!({"type": "object", "properties": {}})),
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
                .get("max_output_tokens")
                .and_then(Value::as_u64)
                .and_then(|v| u32::try_from(v).ok()),
            ..Default::default()
        }),
        safety_settings: None,
    })
}

/// 将单帧 Gemini 增量映射为 OpenAI Responses 增量事件列表
#[must_use]
pub fn chunk_to_responses_events(chunk: &DecodedGeminiChunk) -> Vec<(&'static str, Value)> {
    let mut events = Vec::new();
    if !chunk.thinking_deltas.is_empty() {
        events.push((
            "response.reasoning_summary_text.delta",
            json!({
                "type": "response.reasoning_summary_text.delta",
                "delta": chunk.thinking_deltas.concat(),
            }),
        ));
    }
    if !chunk.text_deltas.is_empty() {
        events.push((
            "response.output_text.delta",
            json!({
                "type": "response.output_text.delta",
                "delta": chunk.text_deltas.concat(),
            }),
        ));
    }
    for fc in &chunk.function_calls {
        let call_id = fc
            .id
            .clone()
            .unwrap_or_else(|| format!("call_{}", uuid::Uuid::new_v4()));
        events.push((
            "response.function_call_arguments.done",
            json!({
                "type": "response.function_call_arguments.done",
                "call_id": call_id,
                "name": fc.name,
                "arguments": fc.args.to_string(),
            }),
        ));
    }
    events
}
