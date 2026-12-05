//! Anthropic Messages API <-> Gemini `GenerateContentPayload` 显式双向纯转换器

use serde_json::{Map, Value, json};
use std::collections::BTreeMap;

use super::{
    GeminiContent, GeminiFunctionCall, GeminiFunctionResponse, GeminiGenerationConfig, GeminiPart,
    GeminiThinkingConfig, GenerateContentPayload, ProtocolGeminiError,
};

/// Limit Messages admission to features implemented by the Gemini adapter.
pub fn validate_options(body: &Map<String, Value>) -> Result<(), ProtocolGeminiError> {
    let invalid = ProtocolGeminiError::InvalidRequest("unsupported Messages option");
    if body.keys().any(|key| {
        !matches!(
            key.as_str(),
            "model"
                | "messages"
                | "max_tokens"
                | "stream"
                | "system"
                | "thinking"
                | "output_config"
                | "tools"
                | "tool_choice"
                | "temperature"
                | "top_k"
                | "top_p"
        )
    }) {
        return Err(invalid);
    }
    if let Some(config) = body.get("output_config")
        && (!config.as_object().is_some_and(|config| {
            config.keys().all(|key| key == "effort")
                && config.get("effort").is_none_or(|effort| {
                    matches!(
                        effort.as_str(),
                        Some("low" | "medium" | "high" | "xhigh" | "max")
                    )
                })
        }) || (config.get("effort").is_some()
            && body.get("thinking").is_some_and(|thinking| {
                thinking["type"] == "disabled" || thinking.get("budget_tokens").is_some()
            })))
    {
        return Err(invalid);
    }
    if let Some(thinking) = body.get("thinking")
        && !thinking.as_object().is_some_and(|t| {
            t.keys()
                .all(|k| matches!(k.as_str(), "type" | "budget_tokens"))
                && match t.get("type").and_then(Value::as_str) {
                    Some("enabled") => t.get("budget_tokens").is_none_or(|n| {
                        n.as_u64()
                            .is_some_and(|n| n > 0 && u32::try_from(n).is_ok())
                    }),
                    Some("adaptive" | "disabled") => !t.contains_key("budget_tokens"),
                    _ => false,
                }
        })
    {
        return Err(invalid);
    }
    if let Some(system) = body.get("system")
        && !system.is_string()
        && !system.as_array().is_some_and(|blocks| {
            blocks.iter().all(|b| {
                b.get("type").and_then(Value::as_str) == Some("text")
                    && b.get("text").is_some_and(Value::is_string)
                    && valid_cache_hint(b)
            })
        })
    {
        return Err(invalid);
    }
    if let Some(tools) = body.get("tools")
        && !tools.as_array().is_some_and(|items| {
            items.iter().all(|tool| {
                tool.as_object().is_some_and(|t| {
                    t.keys().all(|k| {
                        matches!(
                            k.as_str(),
                            "type" | "name" | "description" | "input_schema" | "cache_control"
                        )
                    })
                }) && tool
                    .get("type")
                    .is_none_or(|v| v.as_str() == Some("custom"))
                    && tool
                        .get("name")
                        .and_then(Value::as_str)
                        .is_some_and(|n| !n.is_empty())
                    && tool.get("input_schema").is_some_and(Value::is_object)
                    && valid_cache_hint(tool)
            })
        })
    {
        return Err(invalid);
    }
    if let Some(choice) = body.get("tool_choice")
        && (choice
            .get("disable_parallel_tool_use")
            .and_then(Value::as_bool)
            == Some(true)
            || !matches!(
                choice.get("type").and_then(Value::as_str),
                Some("auto" | "any" | "none" | "tool")
            )
            || (choice["type"] == "tool"
                && !choice
                    .get("name")
                    .and_then(Value::as_str)
                    .is_some_and(|name| {
                        body.get("tools")
                            .and_then(Value::as_array)
                            .is_some_and(|tools| tools.iter().any(|t| t["name"] == name))
                    })))
    {
        return Err(invalid);
    }
    Ok(())
}

fn valid_cache_hint(block: &Value) -> bool {
    // Anthropic cache hints have no direct equivalent on these Gemini turns.
    block.get("cache_control").is_none_or(|hint| {
        hint.as_object().is_some_and(|hint| {
            hint.keys()
                .all(|key| matches!(key.as_str(), "type" | "ttl"))
                && hint.get("type").and_then(Value::as_str) == Some("ephemeral")
                && hint
                    .get("ttl")
                    .is_none_or(|ttl| matches!(ttl.as_str(), Some("5m" | "1h")))
        })
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn maps_messages_inline_media_and_accepts_valid_cache_hints() {
        let mut request = json!({
            "output_config":{"effort":"high"},
            "system":[{"type":"text","text":"system","cache_control":{"type":"ephemeral","ttl":"1h"}}],
            "messages":[{"role":"user","content":[
                {"type":"image","source":{"type":"base64","media_type":"image/png","data":"aW1hZ2U="}},
                {"type":"document","source":{"type":"base64","media_type":"application/pdf","data":"cGRm"}}
            ]}],
            "tools":[{"name":"lookup","input_schema":{"type":"object"},"cache_control":{"type":"ephemeral"}}]
        });
        let wire = serde_json::to_value(request_to_generate_content(&request).unwrap()).unwrap();
        assert_eq!(
            wire["contents"][0]["parts"][0]["inlineData"]["mimeType"],
            "image/png"
        );
        assert_eq!(
            wire["contents"][0]["parts"][1]["inlineData"]["mimeType"],
            "application/pdf"
        );
        assert_eq!(
            wire["generationConfig"]["thinkingConfig"]["includeThoughts"],
            true
        );
        assert!(!wire.to_string().contains("cache_control"));
        request["thinking"] = json!({"type":"disabled"});
        assert!(request_to_generate_content(&request).is_err());
        request.as_object_mut().unwrap().remove("thinking");
        request["messages"][0]["content"][0]["source"] =
            json!({"type":"url","url":"https://example.com/image.png"});
        assert!(request_to_generate_content(&request).is_err());
    }
}

/// 将 Anthropic `/v1/messages` 请求 JSON 转换为纯 `GenerateContentPayload`
pub fn request_to_generate_content(
    body: &Value,
) -> Result<GenerateContentPayload, ProtocolGeminiError> {
    let obj = body.as_object().ok_or(ProtocolGeminiError::InvalidRequest(
        "body must be JSON object",
    ))?;
    validate_options(obj)?;
    let model = obj
        .get("model")
        .and_then(Value::as_str)
        .unwrap_or_default()
        .to_owned();
    let messages = obj.get("messages").and_then(Value::as_array).ok_or(
        ProtocolGeminiError::InvalidRequest("messages array required"),
    )?;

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

    let mut calls = BTreeMap::new();
    let mut contents = Vec::new();
    for msg in messages {
        let role = match msg.get("role").and_then(Value::as_str) {
            Some("assistant") => "model",
            Some("user") => "user",
            _ => return Err(ProtocolGeminiError::InvalidRequest("invalid message role")),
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
                    if !valid_cache_hint(block) || block.get("citations").is_some() {
                        return Err(ProtocolGeminiError::InvalidRequest(
                            "unsupported content annotation",
                        ));
                    }
                    let btype = block
                        .get("type")
                        .and_then(Value::as_str)
                        .unwrap_or_default();
                    match btype {
                        "thinking" if role == "model" => {
                            let text = block.get("thinking").and_then(Value::as_str).ok_or(
                                ProtocolGeminiError::InvalidRequest("thinking text required"),
                            )?;
                            let sig = block
                                .get("signature")
                                .and_then(Value::as_str)
                                .map(str::to_owned);
                            parts.push(GeminiPart {
                                text: Some(text.to_owned()),
                                thought: Some(true),
                                thought_signature: sig,
                                ..Default::default()
                            });
                        }
                        "tool_use" => {
                            let id = block["id"].as_str().filter(|s| !s.is_empty()).ok_or(
                                ProtocolGeminiError::InvalidRequest("tool_use id required"),
                            )?;
                            let name = block["name"].as_str().filter(|s| !s.is_empty()).ok_or(
                                ProtocolGeminiError::InvalidRequest("tool_use name required"),
                            )?;
                            let args = block["input"].as_object().ok_or(
                                ProtocolGeminiError::InvalidRequest(
                                    "tool_use object input required",
                                ),
                            )?;
                            if role != "model" || calls.insert(id, name).is_some() {
                                return Err(ProtocolGeminiError::InvalidRequest(
                                    "invalid tool_use",
                                ));
                            }
                            let (id, name, args) = (
                                Some(id.to_owned()),
                                name.to_owned(),
                                Value::Object(args.clone()),
                            );
                            parts.push(GeminiPart {
                                function_call: Some(GeminiFunctionCall { id, name, args }),
                                ..Default::default()
                            });
                        }
                        "tool_result" => {
                            let id = block["tool_use_id"].as_str().ok_or(
                                ProtocolGeminiError::InvalidRequest("tool_use_id required"),
                            )?;
                            let name = calls
                                .remove(id)
                                .ok_or(ProtocolGeminiError::InvalidRequest("unknown tool_use_id"))?
                                .to_owned();
                            if role != "user" {
                                return Err(ProtocolGeminiError::InvalidRequest(
                                    "invalid tool_result role",
                                ));
                            }
                            let field = if block["is_error"] == true {
                                "error"
                            } else {
                                "result"
                            };
                            let content = match block.get("content") {
                                None => json!(""),
                                Some(value @ Value::String(_)) => value.clone(),
                                Some(Value::Array(parts))
                                    if parts.iter().all(|p| {
                                        p["type"] == "text"
                                            && p["text"].is_string()
                                            && valid_cache_hint(p)
                                    }) =>
                                {
                                    Value::Array(
                                        parts
                                            .iter()
                                            .map(|p| json!({"type":"text","text":p["text"]}))
                                            .collect(),
                                    )
                                }
                                _ => {
                                    return Err(ProtocolGeminiError::InvalidRequest(
                                        "unsupported tool_result content",
                                    ));
                                }
                            };
                            let mut response = json!({});
                            response[field] = content;
                            let id = Some(id.to_owned());
                            parts.push(GeminiPart {
                                function_response: Some(GeminiFunctionResponse {
                                    id,
                                    name,
                                    response,
                                }),
                                ..Default::default()
                            });
                        }
                        "text" => {
                            let text = block
                                .get("text")
                                .and_then(Value::as_str)
                                .ok_or(ProtocolGeminiError::InvalidRequest("text required"))?;
                            parts.push(GeminiPart {
                                text: Some(text.to_owned()),
                                ..Default::default()
                            });
                        }
                        "image" | "document" if role == "user" => {
                            let invalid = || {
                                ProtocolGeminiError::InvalidRequest(
                                    "unsupported Messages media source",
                                )
                            };
                            let source = &block["source"];
                            if source["type"] != "base64" {
                                return Err(invalid());
                            }
                            parts.push(super::image::inline_media_part(
                                source["media_type"].as_str().ok_or_else(invalid)?,
                                source["data"].as_str().ok_or_else(invalid)?,
                                btype == "image",
                            )?);
                        }
                        _ => {
                            return Err(ProtocolGeminiError::InvalidRequest(
                                "unsupported message content block",
                            ));
                        }
                    }
                }
            }
            _ => {
                return Err(ProtocolGeminiError::InvalidRequest(
                    "invalid message content",
                ));
            }
        }
        if !parts.is_empty() {
            contents.push(GeminiContent {
                role: Some(role.to_owned()),
                parts,
            });
        }
    }

    let thinking_config = obj
        .get("thinking")
        .and_then(Value::as_object)
        .map(|t| {
            let enabled = matches!(
                t.get("type").and_then(Value::as_str),
                Some("enabled" | "adaptive")
            );
            let budget = t
                .get("budget_tokens")
                .and_then(Value::as_u64)
                .and_then(|v| u32::try_from(v).ok());
            GeminiThinkingConfig {
                include_thoughts: Some(enabled),
                thinking_budget: if enabled { budget } else { Some(0) },
                thinking_level: None,
            }
        })
        .or_else(|| {
            body.pointer("/output_config/effort")
                .map(|_| GeminiThinkingConfig {
                    include_thoughts: Some(true),
                    ..Default::default()
                })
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
        tool_config: obj.get("tool_choice").map(|choice| {
            let mode = match choice["type"].as_str() {
                Some("tool" | "any") => "ANY",
                Some("none") => "NONE",
                _ => "AUTO",
            };
            let mut config = json!({"functionCallingConfig":{"mode":mode}});
            if choice["type"] == "tool" {
                config["functionCallingConfig"]["allowedFunctionNames"] = json!([choice["name"]]);
            }
            config
        }),
        generation_config: Some(GeminiGenerationConfig {
            temperature: obj.get("temperature").and_then(Value::as_f64),
            top_k: obj
                .get("top_k")
                .and_then(Value::as_u64)
                .and_then(|v| u32::try_from(v).ok()),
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
