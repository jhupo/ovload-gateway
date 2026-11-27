//! `provider-claude` integration tests entrypoint.

use serde_json::json;

#[test]
fn claude_protocol_validates_thinking_and_prompt_cache_breakpoints() {
    let mut body = json!({
        "model": "claude-sonnet-4-5",
        "messages": [
            { "role": "user", "content": "first turn" },
            { "role": "assistant", "content": "ack" },
            { "role": "user", "content": "second turn" }
        ],
        "system": "Be concise",
        "thinking": { "type": "enabled", "budget_tokens": 4096 },
        "tools": [{ "name": "lookup", "input_schema": { "type": "object" } }]
    })
    .as_object()
    .cloned()
    .unwrap();
    ovload_protocol::claude::codec::validate_messages_request(&body).unwrap();
    ovload_protocol::claude::codec::ensure_prompt_cache_breakpoints(&mut body);
    assert_eq!(body["tools"][0]["cache_control"]["type"], "ephemeral");
    assert_eq!(body["system"][0]["cache_control"]["type"], "ephemeral");
    assert_eq!(
        body["messages"][2]["content"][0]["cache_control"]["type"],
        "ephemeral"
    );
}
