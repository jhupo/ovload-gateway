//! Anthropic Messages request validation and prompt caching.

use serde_json::{Map, Value, json};

use super::ProtocolClaudeError;

/// Maximum size of an Anthropic request body (32 MiB).
pub const MAX_MESSAGES_BODY_BYTES: usize = 32 * 1024 * 1024;
/// Maximum number of prompt cache breakpoints per Anthropic request.
pub const MAX_CACHE_CONTROL_BREAKPOINTS: usize = 4;

/// Validates a native Messages request, including thinking and tools.
pub fn validate_messages_request(body: &Map<String, Value>) -> Result<(), ProtocolClaudeError> {
    if body
        .get("model")
        .and_then(Value::as_str)
        .is_none_or(|m| m.trim().is_empty())
    {
        return Err(ProtocolClaudeError::InvalidRequest("model is required"));
    }

    if let Some(max_tokens) = body.get("max_tokens")
        && max_tokens.as_u64().is_none_or(|n| n == 0)
    {
        return Err(ProtocolClaudeError::InvalidRequest(
            "max_tokens must be a positive integer",
        ));
    }

    if let Some(thinking) = body.get("thinking") {
        let obj = thinking
            .as_object()
            .ok_or(ProtocolClaudeError::InvalidRequest(
                "thinking must be an object",
            ))?;
        match obj.get("type").and_then(Value::as_str) {
            Some("enabled") => {
                if let Some(budget) = obj.get("budget_tokens")
                    && budget.as_u64().is_none_or(|n| n == 0)
                {
                    return Err(ProtocolClaudeError::InvalidRequest(
                        "thinking.budget_tokens must be positive",
                    ));
                }
            }
            Some("disabled" | "adaptive") => {}
            _ => {
                return Err(ProtocolClaudeError::InvalidRequest(
                    "thinking.type must be enabled, disabled, or adaptive",
                ));
            }
        }
    }

    let messages = body.get("messages").and_then(Value::as_array).ok_or(
        ProtocolClaudeError::InvalidRequest("messages array is required"),
    )?;
    if messages.is_empty() || messages.len() > 4_096 {
        return Err(ProtocolClaudeError::InvalidRequest(
            "messages must contain between 1 and 4096 entries",
        ));
    }

    for message in messages {
        let obj = message
            .as_object()
            .ok_or(ProtocolClaudeError::InvalidRequest(
                "each message must be an object",
            ))?;
        match obj.get("role").and_then(Value::as_str) {
            Some("user" | "assistant") => {}
            _ => {
                return Err(ProtocolClaudeError::InvalidRequest(
                    "message role must be user or assistant",
                ));
            }
        }
        match obj.get("content") {
            Some(Value::String(_)) => {}
            Some(Value::Array(blocks)) if blocks.len() <= 2_048 => {}
            _ => {
                return Err(ProtocolClaudeError::InvalidRequest(
                    "message content must be string or block array",
                ));
            }
        }
    }

    let encoded_len = serde_json::to_vec(body)
        .map_err(|_| ProtocolClaudeError::InvalidRequest("invalid JSON structure"))?
        .len();
    if encoded_len > MAX_MESSAGES_BODY_BYTES {
        return Err(ProtocolClaudeError::PayloadTooLarge {
            max_bytes: MAX_MESSAGES_BODY_BYTES,
        });
    }
    Ok(())
}

/// Validates a native token-count request.
pub fn validate_count_tokens_request(body: &Map<String, Value>) -> Result<(), ProtocolClaudeError> {
    if body
        .get("model")
        .and_then(Value::as_str)
        .is_none_or(|m| m.trim().is_empty())
    {
        return Err(ProtocolClaudeError::InvalidRequest("model is required"));
    }
    let messages = body.get("messages").and_then(Value::as_array).ok_or(
        ProtocolClaudeError::InvalidRequest("messages array is required"),
    )?;
    if messages.is_empty() || messages.len() > 4_096 {
        return Err(ProtocolClaudeError::InvalidRequest(
            "messages must contain between 1 and 4096 entries",
        ));
    }
    let encoded_len = serde_json::to_vec(body)
        .map_err(|_| ProtocolClaudeError::InvalidRequest("invalid JSON structure"))?
        .len();
    if encoded_len > MAX_MESSAGES_BODY_BYTES {
        return Err(ProtocolClaudeError::PayloadTooLarge {
            max_bytes: MAX_MESSAGES_BODY_BYTES,
        });
    }
    Ok(())
}

/// Counts existing Anthropic prompt cache breakpoints.
#[must_use]
pub fn count_cache_control_breakpoints(body: &Map<String, Value>) -> usize {
    let mut count = 0usize;
    if let Some(Value::Array(system_blocks)) = body.get("system") {
        count += system_blocks
            .iter()
            .filter(|b| b.get("cache_control").is_some_and(|v| !v.is_null()))
            .count();
    }
    if let Some(Value::Array(tools)) = body.get("tools") {
        count += tools
            .iter()
            .filter(|t| t.get("cache_control").is_some_and(|v| !v.is_null()))
            .count();
    }
    if let Some(Value::Array(messages)) = body.get("messages") {
        for msg in messages {
            if let Some(Value::Array(blocks)) = msg.get("content") {
                count += blocks
                    .iter()
                    .filter(|b| b.get("cache_control").is_some_and(|v| !v.is_null()))
                    .count();
            }
        }
    }
    count
}

/// Normalizes system blocks and adds prompt cache breakpoints within the limit.
pub fn ensure_prompt_cache_breakpoints(body: &mut Map<String, Value>) {
    let ephemeral = json!({ "type": "ephemeral" });

    // Normalize string system prompts before placing cache breakpoints.
    if let Some(Value::String(text)) = body.get("system").cloned()
        && !text.is_empty()
    {
        body.insert(
            "system".to_owned(),
            Value::Array(vec![json!({ "type": "text", "text": text })]),
        );
    }

    let mut remaining =
        MAX_CACHE_CONTROL_BREAKPOINTS.saturating_sub(count_cache_control_breakpoints(body));
    if remaining == 0 {
        return;
    }

    if let Some(Value::Array(tools)) = body.get_mut("tools")
        && let Some(last_tool) = tools.last_mut().and_then(Value::as_object_mut)
        && !last_tool.contains_key("cache_control")
    {
        last_tool.insert("cache_control".to_owned(), ephemeral.clone());
        remaining -= 1;
    }
    if remaining == 0 {
        return;
    }

    if let Some(Value::Array(system_blocks)) = body.get_mut("system")
        && let Some(last_sys) = system_blocks.last_mut().and_then(Value::as_object_mut)
        && !last_sys.contains_key("cache_control")
    {
        last_sys.insert("cache_control".to_owned(), ephemeral.clone());
        remaining -= 1;
    }
    if remaining == 0 {
        return;
    }

    if let Some(Value::Array(messages)) = body.get_mut("messages")
        && messages.len() >= 2
        && let Some(last_msg) = messages.last_mut().and_then(Value::as_object_mut)
    {
        match last_msg.get_mut("content") {
            Some(Value::Array(blocks)) => {
                if let Some(last_block) = blocks.last_mut().and_then(Value::as_object_mut)
                    && last_block.get("type").and_then(Value::as_str) != Some("thinking")
                    && !last_block.contains_key("cache_control")
                {
                    last_block.insert("cache_control".to_owned(), ephemeral);
                }
            }
            Some(Value::String(text)) => {
                let text = text.clone();
                last_msg.insert(
                    "content".to_owned(),
                    Value::Array(vec![json!({
                        "type": "text",
                        "text": text,
                        "cache_control": ephemeral,
                    })]),
                );
            }
            _ => {}
        }
    }
}

/// Builds a standard Anthropic Messages error body.
#[must_use]
pub fn anthropic_error_body(error_type: &str, message: &str) -> Value {
    json!({
        "type": "error",
        "error": {
            "type": error_type,
            "message": message,
        }
    })
}
