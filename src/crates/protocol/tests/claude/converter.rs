//! OpenAI Responses <-> Anthropic Messages 双向请求转换测试

use ovload_protocol::claude::converter::responses_to_messages_request;
use serde_json::{Map, Value, json};

fn as_map(value: Value) -> Map<String, Value> {
    value.as_object().cloned().expect("json object")
}

#[test]
fn converts_reasoning_tools_images_and_structured_outputs_to_claude_messages() {
    let req = as_map(json!({
        "model": "claude-sonnet-4-5",
        "instructions": "You are precise.",
        "reasoning": { "effort": "high" },
        "max_output_tokens": 8192,
        "text": {
            "format": {
                "type": "json_schema",
                "schema": {
                    "type": "object",
                    "properties": { "ok": { "type": "boolean" } },
                    "required": ["ok"]
                }
            }
        },
        "parallel_tool_calls": false,
        "tools": [
            {
                "type": "function",
                "name": "get_weather",
                "description": "Lookup city weather",
                "parameters": { "type": "object", "properties": { "city": { "type": "string" } } }
            },
            { "type": "web_search" }
        ],
        "input": [
            {
                "role": "user",
                "content": [
                    { "type": "input_text", "text": "Analyze this chart" },
                    { "type": "input_image", "image_url": "data:image/png;base64,iVBORw0KGgo=" }
                ]
            },
            {
                "type": "reasoning",
                "encrypted_content": "anthropic_sig_v1:abc123",
                "summary": [{ "type": "summary_text", "text": "Initial reasoning" }]
            },
            {
                "type": "function_call",
                "call_id": "call_1",
                "name": "get_weather",
                "arguments": "{\"city\":\"Shanghai\"}"
            },
            {
                "type": "function_call_output",
                "call_id": "call_1",
                "output": [
                    { "type": "input_text", "text": "22 degrees" },
                    { "type": "input_image", "image_url": "data:image/png;base64,iVBORw0KGgo=" }
                ]
            }
        ]
    }));

    let claude = responses_to_messages_request(&req).expect("convert responses to claude");
    assert_eq!(claude["model"], "claude-sonnet-4-5");
    assert_eq!(claude["max_tokens"], 8192);
    assert_eq!(claude["thinking"]["type"], "enabled");
    assert!(claude["thinking"]["budget_tokens"].as_u64().is_some());
    assert_eq!(claude["tools"][0]["name"], "get_weather");
    assert_eq!(claude["tools"][1]["type"], "web_search_20250305");
    assert_eq!(
        claude["output_config"]["format"]["schema"]["required"][0],
        "ok"
    );
    let msgs = claude["messages"].as_array().expect("messages array");
    assert_eq!(msgs.len(), 3);
    assert_eq!(msgs[0]["content"][1]["type"], "image");
    assert_eq!(msgs[0]["content"][1]["source"]["type"], "base64");
    assert_eq!(msgs[1]["role"], "assistant");
    assert_eq!(msgs[1]["content"][0]["type"], "thinking");
    assert_eq!(msgs[1]["content"][1]["type"], "tool_use");
    assert_eq!(msgs[2]["role"], "user");
    assert_eq!(msgs[2]["content"][0]["type"], "tool_result");
    let result = &msgs[2]["content"][0]["content"];
    assert_eq!(result[0], json!({"type":"text","text":"22 degrees"}));
    assert_eq!(result[1]["type"], "image");
    assert_eq!(result[1]["source"]["type"], "base64");
}

#[test]
fn explicit_output_limit_caps_or_disables_thinking() {
    for max in [32, 1_024, 1_025, 4_096] {
        let body = responses_to_messages_request(&as_map(json!({
            "model":"claude", "input":"hello", "reasoning":{"effort":"high"},
            "max_output_tokens": max
        })))
        .unwrap();
        assert_eq!(body["max_tokens"], max);
        if max <= 1_024 {
            assert!(!body.contains_key("thinking"));
        } else {
            let budget = body["thinking"]["budget_tokens"].as_u64().unwrap();
            assert!((1_024..max).contains(&budget));
        }
    }
    let default = responses_to_messages_request(&as_map(json!({
        "model":"claude", "input":"hello", "reasoning":{"effort":"high"}
    })))
    .unwrap();
    assert_eq!(default["thinking"]["budget_tokens"], 24_576);
    assert_eq!(default["max_tokens"], 32_768);
}

#[test]
fn forced_tool_choices_disable_thinking() {
    for (choice, mapped) in [
        (json!("required"), "any"),
        (json!({"type":"function","name":"lookup"}), "tool"),
        (json!("auto"), "auto"),
    ] {
        let body = responses_to_messages_request(&as_map(json!({
            "model":"claude", "input":"hello", "reasoning":{"effort":"high"},
            "tools":[{"type":"function","name":"lookup"}], "tool_choice":choice
        })))
        .unwrap();
        assert_eq!(body["tool_choice"]["type"], mapped);
        assert_eq!(body.contains_key("thinking"), mapped == "auto");
    }
}

#[test]
fn claude_web_search_preserves_domain_restrictions_or_rejects() {
    let convert = |filters| {
        responses_to_messages_request(&as_map(json!({
            "model":"claude", "input":"hello", "tools":[{"type":"web_search","filters":filters}]
        })))
    };
    let domains = json!(["example.com", "docs.example.org"]);
    let body = convert(json!({"allowed_domains":domains})).unwrap();
    assert_eq!(body["tools"][0]["allowed_domains"], domains);
    for filters in [
        json!([]),
        json!({"allowed_domains":[]}),
        json!({"allowed_domains":[1]}),
        json!({"unsupported":["example.com"]}),
    ] {
        assert!(convert(filters).is_err());
    }
}
