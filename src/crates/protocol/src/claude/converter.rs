//! Request conversion between OpenAI and Anthropic Messages.

use std::collections::BTreeMap;

use serde_json::{Map, Value, json};

use super::{DEFAULT_MAX_TOKENS, ProtocolClaudeError};

/// Converts an OpenAI Responses request to an Anthropic Messages request.
///
/// Supported fields include:
/// - Extended Thinking (`reasoning.effort` -> `thinking: { type: "enabled", budget_tokens }`)
/// - History `reasoning` / `function_call` / `function_call_output`
/// - Tools & `tool_choice` & `disable_parallel_tool_use`
/// - Structured Outputs (`text.format` json_schema -> `output_config`)
/// - Image URLs and base64, PDF/text attachments, and prompt caching.
pub fn responses_to_messages_request(
    body: &Map<String, Value>,
) -> Result<Map<String, Value>, ProtocolClaudeError> {
    let model = body
        .get("model")
        .and_then(Value::as_str)
        .filter(|m| !m.trim().is_empty())
        .ok_or(ProtocolClaudeError::InvalidRequest("model is required"))?;

    let mut system_blocks: Vec<Value> = Vec::new();
    if let Some(instructions) = body
        .get("instructions")
        .and_then(Value::as_str)
        .filter(|s| !s.is_empty())
    {
        system_blocks.push(json!({ "type": "text", "text": instructions }));
    }

    let input_items = match body.get("input") {
        Some(Value::String(text)) => vec![json!({ "role": "user", "content": text })],
        Some(Value::Array(items)) => items.clone(),
        _ => {
            return Err(ProtocolClaudeError::InvalidRequest(
                "input string or array is required",
            ));
        }
    };

    let mut messages: Vec<Value> = Vec::new();
    let mut seen_tool_names: BTreeMap<String, String> = BTreeMap::new();

    for item in input_items {
        let item_type = item
            .get("type")
            .and_then(Value::as_str)
            .unwrap_or("message");
        let (role, blocks) = match item_type {
            "reasoning" => {
                let mut blocks = Vec::new();
                if let Some(encrypted) = item
                    .get("encrypted_content")
                    .and_then(Value::as_str)
                    .filter(|s| !s.is_empty())
                {
                    let summary = extract_reasoning_text(&item);
                    if let Some(sig) = decode_signature_if_present(encrypted) {
                        blocks.push(json!({
                            "type": "thinking",
                            "thinking": summary.unwrap_or_default(),
                            "signature": sig,
                        }));
                    } else {
                        blocks.push(json!({
                            "type": "redacted_thinking",
                            "data": encrypted,
                        }));
                    }
                }
                if blocks.is_empty() {
                    continue;
                }
                ("assistant", blocks)
            }
            "function_call" => {
                let id = item
                    .get("call_id")
                    .or_else(|| item.get("id"))
                    .and_then(Value::as_str)
                    .filter(|s| !s.is_empty())
                    .ok_or(ProtocolClaudeError::InvalidRequest(
                        "function_call requires call_id",
                    ))?;
                let name = item
                    .get("name")
                    .and_then(Value::as_str)
                    .filter(|s| !s.is_empty())
                    .ok_or(ProtocolClaudeError::InvalidRequest(
                        "function_call requires name",
                    ))?;
                let raw_args = item
                    .get("arguments")
                    .and_then(Value::as_str)
                    .unwrap_or("{}");
                let args: Value = if raw_args.trim().is_empty() {
                    json!({})
                } else {
                    serde_json::from_str(raw_args).map_err(|_| {
                        ProtocolClaudeError::InvalidRequest("function_call arguments must be JSON")
                    })?
                };
                if !args.is_object() {
                    return Err(ProtocolClaudeError::InvalidRequest(
                        "function_call arguments must be a JSON object",
                    ));
                }
                seen_tool_names.insert(id.to_owned(), name.to_owned());
                (
                    "assistant",
                    vec![json!({
                        "type": "tool_use",
                        "id": id,
                        "name": name,
                        "input": args,
                    })],
                )
            }
            "function_call_output" => {
                let id = item
                    .get("call_id")
                    .and_then(Value::as_str)
                    .filter(|s| !s.is_empty())
                    .ok_or(ProtocolClaudeError::InvalidRequest(
                        "function_call_output requires call_id",
                    ))?;
                let _ = seen_tool_names.get(id);
                let content = match item.get("output") {
                    Some(Value::Array(parts)) => Value::Array(
                        parts
                            .iter()
                            .map(convert_content_part)
                            .collect::<Result<Vec<_>, _>>()?,
                    ),
                    Some(Value::String(s)) => Value::String(s.clone()),
                    Some(other) => other.clone(),
                    None => Value::String(String::new()),
                };
                let is_error = item.get("is_error").and_then(Value::as_bool);
                let mut block = json!({
                    "type": "tool_result",
                    "tool_use_id": id,
                    "content": content,
                });
                if let Some(flag) = is_error {
                    block["is_error"] = Value::Bool(flag);
                }
                ("user", vec![block])
            }
            "message" => {
                let role = item
                    .get("role")
                    .and_then(Value::as_str)
                    .ok_or(ProtocolClaudeError::InvalidRequest("message role required"))?;
                let blocks = match item.get("content") {
                    Some(Value::String(text)) => vec![json!({ "type": "text", "text": text })],
                    Some(Value::Array(parts)) => parts
                        .iter()
                        .map(convert_content_part)
                        .collect::<Result<Vec<_>, _>>()?,
                    _ => {
                        return Err(ProtocolClaudeError::InvalidRequest(
                            "message content must be string or array",
                        ));
                    }
                };
                if matches!(role, "system" | "developer") {
                    for block in blocks {
                        if let Some(text) = block.get("text").and_then(Value::as_str)
                            && !text.is_empty()
                        {
                            system_blocks.push(json!({ "type": "text", "text": text }));
                        }
                    }
                    continue;
                }
                if blocks.is_empty() {
                    continue;
                }
                (
                    if role == "assistant" {
                        "assistant"
                    } else {
                        "user"
                    },
                    blocks,
                )
            }
            _ => {
                return Err(ProtocolClaudeError::UnsupportedFeature(
                    "unsupported input item type",
                ));
            }
        };

        if let Some(last) = messages
            .last_mut()
            .filter(|last| last.get("role").and_then(Value::as_str) == Some(role))
        {
            last.get_mut("content")
                .and_then(Value::as_array_mut)
                .ok_or(ProtocolClaudeError::InvalidRequest(
                    "invalid message content",
                ))?
                .extend(blocks);
        } else {
            messages.push(json!({ "role": role, "content": blocks }));
        }
    }

    if messages.is_empty() {
        return Err(ProtocolClaudeError::InvalidRequest(
            "at least one user or assistant message is required",
        ));
    }

    let requested_max_tokens = body
        .get("max_output_tokens")
        .or_else(|| body.get("max_tokens"))
        .and_then(Value::as_u64)
        .filter(|n| *n > 0);

    let mut native = Map::new();
    native.insert("model".to_owned(), Value::String(model.to_owned()));
    native.insert("messages".to_owned(), Value::Array(messages));
    native.insert("stream".to_owned(), Value::Bool(true));

    if !system_blocks.is_empty() {
        native.insert("system".to_owned(), Value::Array(system_blocks));
    }

    // Structured output mapping (`text.format: { type: "json_schema", schema }`)
    if let Some(format) = body
        .get("text")
        .and_then(|v| v.get("format"))
        .and_then(Value::as_object)
        && format.get("type").and_then(Value::as_str) == Some("json_schema")
        && let Some(schema) = format.get("schema").filter(|v| v.is_object())
    {
        native.insert(
            "output_config".to_owned(),
            json!({
                "format": {
                    "type": "json_schema",
                    "schema": schema,
                }
            }),
        );
    }

    if let Some(tools) = body
        .get("tools")
        .and_then(Value::as_array)
        .filter(|t| !t.is_empty())
    {
        let mut converted_tools = Vec::with_capacity(tools.len());
        for tool in tools {
            let kind = tool
                .get("type")
                .and_then(Value::as_str)
                .unwrap_or("function");
            if matches!(kind, "web_search" | "web_search_preview") {
                let mut search = json!({"type": "web_search_20250305", "name": "web_search"});
                if let Some(filters) = tool.get("filters").filter(|value| !value.is_null()) {
                    let invalid =
                        || ProtocolClaudeError::InvalidRequest("unsupported web search filters");
                    let filters = filters.as_object().ok_or_else(invalid)?;
                    if filters.keys().any(|key| key != "allowed_domains") {
                        return Err(invalid());
                    }
                    if let Some(domains) = filters.get("allowed_domains") {
                        let domains = domains.as_array().ok_or_else(invalid)?;
                        if domains.is_empty()
                            || domains
                                .iter()
                                .any(|d| d.as_str().is_none_or(|s| s.trim().is_empty()))
                        {
                            return Err(invalid());
                        }
                        search["allowed_domains"] = Value::Array(domains.clone());
                    }
                }
                converted_tools.push(search);
                continue;
            }
            let Some(name) = tool.get("name").and_then(Value::as_str) else {
                continue;
            };
            let mut out = json!({
                "name": name,
                "input_schema": tool.get("parameters")
                    .or_else(|| tool.get("input_schema"))
                    .cloned()
                    .unwrap_or_else(|| json!({"type": "object", "properties": {}})),
            });
            if let Some(desc) = tool.get("description") {
                out["description"] = desc.clone();
            }
            converted_tools.push(out);
        }
        if !converted_tools.is_empty() {
            native.insert("tools".to_owned(), Value::Array(converted_tools));
        }

        if let Some(choice) = body.get("tool_choice") {
            let mut mapped_choice = match choice.as_str() {
                Some("auto") => json!({ "type": "auto" }),
                Some("none") => json!({ "type": "none" }),
                Some("required") => json!({ "type": "any" }),
                _ => {
                    let name = choice.get("name").and_then(Value::as_str).ok_or(
                        ProtocolClaudeError::InvalidRequest("tool_choice name required"),
                    )?;
                    json!({ "type": "tool", "name": name })
                }
            };
            if body.get("parallel_tool_calls") == Some(&Value::Bool(false))
                && mapped_choice.get("type").and_then(Value::as_str) != Some("none")
            {
                mapped_choice["disable_parallel_tool_use"] = Value::Bool(true);
            }
            native.insert("tool_choice".to_owned(), mapped_choice);
        } else if body.get("parallel_tool_calls") == Some(&Value::Bool(false)) {
            native.insert(
                "tool_choice".to_owned(),
                json!({ "type": "auto", "disable_parallel_tool_use": true }),
            );
        }
    }

    let forced_tool = matches!(
        native
            .get("tool_choice")
            .and_then(|choice| choice["type"].as_str()),
        Some("any" | "tool")
    );
    let thinking_budget = resolve_thinking_budget(body)
        .filter(|_| !forced_tool && requested_max_tokens.is_none_or(|max| max > 1_024))
        .map(|budget| match requested_max_tokens {
            Some(max) if max <= budget => max.saturating_sub(1_024).max(1_024),
            _ => budget,
        });
    let max_tokens = requested_max_tokens.unwrap_or_else(|| {
        thinking_budget.map_or(DEFAULT_MAX_TOKENS, |budget| {
            budget.saturating_add(8_192).max(DEFAULT_MAX_TOKENS)
        })
    });
    native.insert("max_tokens".to_owned(), json!(max_tokens));
    if let Some(budget) = thinking_budget {
        native.insert(
            "thinking".to_owned(),
            json!({"type":"enabled","budget_tokens":budget}),
        );
    } else {
        for field in ["temperature", "top_p"] {
            if let Some(value) = body.get(field) {
                native.insert(field.to_owned(), value.clone());
            }
        }
    }
    Ok(native)
}

fn resolve_thinking_budget(body: &Map<String, Value>) -> Option<u64> {
    let effort = body
        .get("reasoning")
        .and_then(|v| v.get("effort"))
        .and_then(Value::as_str)
        .or_else(|| body.get("reasoning_effort").and_then(Value::as_str))?;
    match effort.trim().to_ascii_lowercase().as_str() {
        "none" | "disabled" => None,
        "minimal" => Some(1_024),
        "low" => Some(4_096),
        "medium" => Some(10_240),
        "high" => Some(24_576),
        "xhigh" | "extra_high" | "max" => Some(32_000),
        _ => Some(10_240),
    }
}

fn extract_reasoning_text(item: &Value) -> Option<String> {
    let parts = item
        .get("summary")
        .and_then(Value::as_array)
        .or_else(|| item.get("content").and_then(Value::as_array))?;
    let combined: String = parts
        .iter()
        .filter_map(|p| p.get("text").and_then(Value::as_str))
        .collect::<Vec<_>>()
        .join("\n");
    (!combined.is_empty()).then_some(combined)
}

fn decode_signature_if_present(encrypted: &str) -> Option<String> {
    encrypted
        .strip_prefix("anthropic_sig_v1:")
        .filter(|s| !s.is_empty())
        .map(str::to_owned)
}

fn convert_content_part(part: &Value) -> Result<Value, ProtocolClaudeError> {
    let obj = part.as_object().ok_or(ProtocolClaudeError::InvalidRequest(
        "content part must be object",
    ))?;
    match obj.get("type").and_then(Value::as_str) {
        Some("input_text" | "output_text" | "text") => {
            let text = obj.get("text").and_then(Value::as_str).ok_or(
                ProtocolClaudeError::InvalidRequest("text part missing text"),
            )?;
            Ok(json!({ "type": "text", "text": text }))
        }
        Some("input_image") => {
            let url = obj
                .get("image_url")
                .and_then(|v| v.as_str().or_else(|| v.get("url").and_then(Value::as_str)))
                .or_else(|| obj.get("file_id").and_then(Value::as_str))
                .filter(|s| !s.is_empty())
                .ok_or(ProtocolClaudeError::InvalidRequest("image source required"))?;
            if let Some((mime, data)) = parse_data_url(url)? {
                Ok(json!({
                    "type": "image",
                    "source": { "type": "base64", "media_type": mime, "data": data }
                }))
            } else if url.starts_with("https://") || url.starts_with("http://") {
                Ok(json!({
                    "type": "image",
                    "source": { "type": "url", "url": url }
                }))
            } else {
                Err(ProtocolClaudeError::InvalidRequest(
                    "invalid image URL scheme",
                ))
            }
        }
        Some("input_file") => {
            let filename = obj.get("filename").and_then(Value::as_str);
            let mime = filename.map_or("application/pdf", file_mime);
            if let Some(data) = obj.get("file_data").and_then(Value::as_str) {
                let (actual_mime, b64) = match parse_data_url(data)? {
                    Some((m, d)) => (m, d),
                    None => (mime.to_owned(), data.to_owned()),
                };
                Ok(json!({
                    "type": "document",
                    "source": { "type": "base64", "media_type": actual_mime, "data": b64 }
                }))
            } else if let Some(url) = obj
                .get("file_url")
                .or_else(|| obj.get("file_id"))
                .and_then(Value::as_str)
                .filter(|u| u.starts_with("https://") || u.starts_with("http://"))
            {
                Ok(json!({
                    "type": "document",
                    "source": { "type": "url", "url": url }
                }))
            } else {
                Err(ProtocolClaudeError::InvalidRequest("file source required"))
            }
        }
        Some("input_audio") => Err(ProtocolClaudeError::UnsupportedFeature(
            "claude does not support audio input",
        )),
        _ => Err(ProtocolClaudeError::UnsupportedFeature(
            "unsupported content part type",
        )),
    }
}

fn parse_data_url(raw: &str) -> Result<Option<(String, String)>, ProtocolClaudeError> {
    let Some(rest) = raw.strip_prefix("data:") else {
        return Ok(None);
    };
    let (meta, data) = rest
        .split_once(',')
        .ok_or(ProtocolClaudeError::InvalidRequest("malformed data URL"))?;
    let mut parts = meta.split(';');
    let mime = parts
        .next()
        .filter(|m| !m.is_empty() && m.contains('/'))
        .ok_or(ProtocolClaudeError::InvalidRequest("invalid data URL mime"))?;
    if !parts.any(|p| p.eq_ignore_ascii_case("base64")) {
        return Err(ProtocolClaudeError::InvalidRequest(
            "data URL must be base64",
        ));
    }
    Ok(Some((mime.to_owned(), data.to_owned())))
}

fn file_mime(filename: &str) -> &str {
    match filename
        .rsplit_once('.')
        .map(|(_, ext)| ext.to_ascii_lowercase())
        .as_deref()
    {
        Some("pdf") => "application/pdf",
        Some("txt" | "md" | "csv") => "text/plain",
        Some("json") => "application/json",
        Some("html" | "htm") => "text/html",
        Some("png") => "image/png",
        Some("jpg" | "jpeg") => "image/jpeg",
        Some("webp") => "image/webp",
        Some("gif") => "image/gif",
        _ => "application/octet-stream",
    }
}
