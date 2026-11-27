//! OpenAI Chat Completions <-> Gemini `GenerateContentPayload` 显式双向纯转换器

use serde_json::{Value, json};

use super::{
    DecodedGeminiChunk, GeminiContent, GeminiFunctionCall, GeminiFunctionResponse,
    GeminiGenerationConfig, GeminiPart, GenerateContentPayload, ProtocolGeminiError,
};

/// 将 OpenAI `/v1/chat/completions` 请求 JSON 转换为纯 `GenerateContentPayload`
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

    let mut system_parts = Vec::new();
    let mut contents = Vec::new();

    for msg in messages {
        let role = msg.get("role").and_then(Value::as_str).unwrap_or("user");
        match role {
            "system" | "developer" => {
                if let Some(text) = extract_text_content(msg.get("content")) {
                    system_parts.push(GeminiPart {
                        text: Some(text),
                        ..Default::default()
                    });
                }
            }
            "tool" => {
                let name = msg
                    .get("name")
                    .and_then(Value::as_str)
                    .unwrap_or("tool")
                    .to_owned();
                let id = msg
                    .get("tool_call_id")
                    .and_then(Value::as_str)
                    .map(str::to_owned);
                let result_text = extract_text_content(msg.get("content")).unwrap_or_default();
                let parsed = serde_json::from_str::<Value>(&result_text)
                    .unwrap_or_else(|_| json!({ "result": result_text }));
                contents.push(GeminiContent {
                    role: Some("user".to_owned()),
                    parts: vec![GeminiPart {
                        function_response: Some(GeminiFunctionResponse {
                            id,
                            name,
                            response: parsed,
                        }),
                        ..Default::default()
                    }],
                });
            }
            "assistant" => {
                let mut parts = Vec::new();
                if let Some(reasoning) = msg.get("reasoning_content").and_then(Value::as_str)
                    && !reasoning.is_empty()
                {
                    parts.push(GeminiPart {
                        text: Some(reasoning.to_owned()),
                        thought: Some(true),
                        ..Default::default()
                    });
                }
                if let Some(text) = extract_text_content(msg.get("content"))
                    && !text.is_empty()
                {
                    parts.push(GeminiPart {
                        text: Some(text),
                        ..Default::default()
                    });
                }
                if let Some(tool_calls) = msg.get("tool_calls").and_then(Value::as_array) {
                    for tc in tool_calls {
                        let id = tc.get("id").and_then(Value::as_str).map(str::to_owned);
                        let func = tc.get("function");
                        let name = func
                            .and_then(|f| f.get("name"))
                            .and_then(Value::as_str)
                            .unwrap_or("unknown")
                            .to_owned();
                        let args_raw = func
                            .and_then(|f| f.get("arguments"))
                            .and_then(Value::as_str)
                            .unwrap_or("{}");
                        let args = serde_json::from_str::<Value>(args_raw)
                            .unwrap_or_else(|_| json!({}));
                        parts.push(GeminiPart {
                            function_call: Some(GeminiFunctionCall { id, name, args }),
                            ..Default::default()
                        });
                    }
                }
                if !parts.is_empty() {
                    contents.push(GeminiContent {
                        role: Some("model".to_owned()),
                        parts,
                    });
                }
            }
            _ => {
                if let Some(text) = extract_text_content(msg.get("content")) {
                    contents.push(GeminiContent {
                        role: Some("user".to_owned()),
                        parts: vec![GeminiPart {
                            text: Some(text),
                            ..Default::default()
                        }],
                    });
                }
            }
        }
    }

    let tools = obj.get("tools").and_then(Value::as_array).map(|arr| {
        let decls: Vec<Value> = arr
            .iter()
            .filter_map(|t| t.get("function"))
            .map(|f| {
                json!({
                    "name": f.get("name").and_then(Value::as_str).unwrap_or(""),
                    "description": f.get("description").and_then(Value::as_str).unwrap_or(""),
                    "parameters": f.get("parameters").cloned().unwrap_or_else(|| json!({"type": "object", "properties": {}})),
                })
            })
            .collect();
        vec![json!({ "functionDeclarations": decls })]
    });

    let generation_config = Some(GeminiGenerationConfig {
        temperature: obj.get("temperature").and_then(Value::as_f64),
        top_p: obj.get("top_p").and_then(Value::as_f64),
        max_output_tokens: obj
            .get("max_completion_tokens")
            .or_else(|| obj.get("max_tokens"))
            .and_then(Value::as_u64)
            .and_then(|v| u32::try_from(v).ok()),
        ..Default::default()
    });

    Ok(GenerateContentPayload {
        model,
        contents,
        system_instruction: (!system_parts.is_empty()).then_some(GeminiContent {
            role: None,
            parts: system_parts,
        }),
        tools,
        tool_config: None,
        generation_config,
        safety_settings: None,
    })
}

/// 将解码后的单帧 Gemini 增量映射为 OpenAI `chat.completion.chunk` JSON
#[must_use]
pub fn chunk_to_chat_completion_sse(id: &str, model: &str, chunk: &DecodedGeminiChunk) -> Value {
    let mut delta = serde_json::Map::new();
    if !chunk.thinking_deltas.is_empty() {
        delta.insert(
            "reasoning_content".to_owned(),
            Value::String(chunk.thinking_deltas.concat()),
        );
    }
    if !chunk.text_deltas.is_empty() {
        delta.insert("content".to_owned(), Value::String(chunk.text_deltas.concat()));
    }
    if !chunk.function_calls.is_empty() {
        let calls: Vec<Value> = chunk
            .function_calls
            .iter()
            .enumerate()
            .map(|(idx, fc)| {
                json!({
                    "index": idx,
                    "id": fc.id.clone().unwrap_or_else(|| format!("call_{}", uuid::Uuid::new_v4())),
                    "type": "function",
                    "function": {
                        "name": fc.name,
                        "arguments": fc.args.to_string(),
                    }
                })
            })
            .collect();
        delta.insert("tool_calls".to_owned(), Value::Array(calls));
    }
    let finish_reason = chunk.finish_reason.as_deref().map(|r| match r {
        "MAX_TOKENS" => "length",
        "SAFETY" | "RECITATION" => "content_filter",
        _ if !chunk.function_calls.is_empty() => "tool_calls",
        _ => "stop",
    });

    json!({
        "id": id,
        "object": "chat.completion.chunk",
        "model": model,
        "choices": [{
            "index": 0,
            "delta": Value::Object(delta),
            "finish_reason": finish_reason,
        }]
    })
}

fn extract_text_content(value: Option<&Value>) -> Option<String> {
    match value? {
        Value::String(s) => Some(s.clone()),
        Value::Array(items) => {
            let mut buf = String::new();
            for item in items {
                if let Some(t) = item.get("text").and_then(Value::as_str) {
                    buf.push_str(t);
                }
            }
            (!buf.is_empty()).then_some(buf)
        }
        _ => None,
    }
}
