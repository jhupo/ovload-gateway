//! 原生 Gemini 模型动作解析与终态 Usage 提取测试

use ovload_protocol::gemini::{
    GeminiNativeAction, StreamTerminalUsage, parse_native_model_action, parse_usage_metadata,
};

#[test]
fn parses_valid_model_actions_and_rejects_invalid_segments() {
    assert_eq!(
        parse_native_model_action("gemini-2.5-pro:streamGenerateContent"),
        Ok((
            "gemini-2.5-pro".to_owned(),
            GeminiNativeAction::StreamGenerateContent
        ))
    );
    assert_eq!(
        parse_native_model_action("gemini-2.5-flash:generateContent"),
        Ok((
            "gemini-2.5-flash".to_owned(),
            GeminiNativeAction::GenerateContent
        ))
    );
    assert!(parse_native_model_action("gemini-2.5-pro:unknownAction").is_err());
    assert!(parse_native_model_action("../bad:generateContent").is_err());
    assert_eq!(
        parse_native_model_action("gemini-2.5-pro:countTokens"),
        Ok(("gemini-2.5-pro".to_owned(), GeminiNativeAction::CountTokens))
    );
}

#[test]
fn count_tokens_accepts_top_level_or_wrapped_contents() {
    use ovload_protocol::gemini::codec::decode_count_tokens_request;
    use serde_json::json;

    let contents = json!([{"parts": [{"text": "hello"}]}]);
    for body in [
        json!({"contents": contents}),
        json!({"generateContentRequest": {"model": "ignored", "contents": contents}}),
    ] {
        let payload = decode_count_tokens_request("path-model", &body).unwrap();
        assert_eq!(payload.model, "path-model");
        assert_eq!(payload.contents[0].parts[0].text.as_deref(), Some("hello"));
    }
    assert!(decode_count_tokens_request("model", &json!({"contents": [], "generateContentRequest": {"contents": contents}})).is_err());
}

#[test]
fn missing_usage_reports_unknown_never_zero() {
    assert_eq!(
        parse_usage_metadata(&serde_json::json!({})),
        StreamTerminalUsage::Unknown
    );
    assert!(matches!(
        parse_usage_metadata(&serde_json::json!({"promptTokenCount": 12, "candidatesTokenCount": 5})),
        StreamTerminalUsage::Observed(u) if u.prompt_token_count == Some(12) && u.candidates_token_count == Some(5)
    ));
}
