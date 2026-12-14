//! 原生 `/v1/messages` 与 `/v1/messages/count_tokens` 校验及 Prompt Caching 断点测试

use ovload_protocol::claude::{
    ProtocolClaudeError,
    codec::{
        MAX_CACHE_CONTROL_BREAKPOINTS, anthropic_error_body, count_cache_control_breakpoints,
        ensure_prompt_cache_breakpoints, validate_count_tokens_request, validate_messages_request,
    },
};
use serde_json::{Map, Value, json};

fn as_map(value: Value) -> Map<String, Value> {
    value.as_object().cloned().expect("json object")
}

#[test]
fn validate_messages_request_accepts_thinking_and_rejects_empty_model() {
    let valid = as_map(json!({
        "model": "claude-sonnet-4-5",
        "max_tokens": 4096,
        "thinking": { "type": "enabled", "budget_tokens": 2048 },
        "messages": [{ "role": "user", "content": "Hello" }]
    }));
    validate_messages_request(&valid).expect("valid messages payload");

    let adaptive = as_map(json!({
        "model": "claude-opus-4-6",
        "thinking": { "type": "adaptive" },
        "messages": [{ "role": "user", "content": [{ "type": "text", "text": "Hi" }] }]
    }));
    validate_messages_request(&adaptive).expect("adaptive thinking payload");

    let missing_model = as_map(json!({
        "model": "   ",
        "messages": [{ "role": "user", "content": "Hi" }]
    }));
    assert_eq!(
        validate_messages_request(&missing_model),
        Err(ProtocolClaudeError::InvalidRequest("model is required"))
    );
}

#[test]
fn prompt_cache_breakpoints_never_exceed_four_and_skip_thinking_blocks() {
    let mut payload = as_map(json!({
        "model": "claude-sonnet-4-5",
        "system": "Follow strict instructions",
        "tools": [
            { "name": "a", "input_schema": { "type": "object" } },
            { "name": "b", "input_schema": { "type": "object" } }
        ],
        "messages": [
            { "role": "user", "content": "Turn 1" },
            {
                "role": "assistant",
                "content": [{ "type": "thinking", "thinking": "thought", "signature": "sig" }]
            }
        ]
    }));

    ensure_prompt_cache_breakpoints(&mut payload);
    assert!(count_cache_control_breakpoints(&payload) <= MAX_CACHE_CONTROL_BREAKPOINTS);
    assert_eq!(payload["tools"][1]["cache_control"]["type"], "ephemeral");
    assert_eq!(payload["system"][0]["cache_control"]["type"], "ephemeral");
    // Final block is `thinking`, so it must never receive `cache_control`.
    assert!(
        payload["messages"][1]["content"][0]
            .get("cache_control")
            .is_none()
    );

    let count_req = as_map(json!({
        "model": "claude-sonnet-4-5",
        "messages": [{ "role": "user", "content": "Count me" }]
    }));
    validate_count_tokens_request(&count_req).expect("valid count_tokens request");
    let err = anthropic_error_body("invalid_request_error", "bad input");
    assert_eq!(err["type"], "error");
    assert_eq!(err["error"]["type"], "invalid_request_error");
}
