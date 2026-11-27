use ovload_protocol::gemini::{GeminiContent, GeminiFunctionResponse, GeminiPart, GenerateContentPayload};
use provider_gemini::transport::turn_repair::repair_conversation_turns;
use serde_json::json;

#[test]
fn drops_orphan_function_response_and_merges_adjacent_roles() {
    let payload = GenerateContentPayload {
        model: "gemini-2.5-pro".to_owned(),
        contents: vec![
            GeminiContent {
                role: Some("user".to_owned()),
                parts: vec![GeminiPart {
                    text: Some("hi".to_owned()),
                    ..Default::default()
                }],
            },
            GeminiContent {
                role: Some("user".to_owned()),
                parts: vec![GeminiPart {
                    function_response: Some(GeminiFunctionResponse {
                        id: Some("orphan".to_owned()),
                        name: "missing_tool".to_owned(),
                        response: json!({}),
                    }),
                    ..Default::default()
                }],
            },
            GeminiContent {
                role: Some("user".to_owned()),
                parts: vec![GeminiPart {
                    text: Some("again".to_owned()),
                    ..Default::default()
                }],
            },
        ],
        ..Default::default()
    };
    let repaired = repair_conversation_turns(payload);
    assert_eq!(repaired.contents.len(), 1);
    assert_eq!(repaired.contents[0].parts.len(), 2);
}
