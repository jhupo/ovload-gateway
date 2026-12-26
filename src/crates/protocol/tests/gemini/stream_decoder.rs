//! 有界内存 Gemini SSE 解码器与 `thoughtSignature` 捕获测试

use ovload_protocol::gemini::{
    BoundedGenerateContentStreamDecoder, GeminiStreamPart, ProtocolGeminiError, StreamTerminalUsage,
};

#[test]
fn cloud_code_metadata_tail_does_not_emit_an_empty_native_frame() {
    let mut decoder = BoundedGenerateContentStreamDecoder::default();
    let frames = decoder.push(concat!(
        "data: {\"response\":{\"candidates\":[{\"finishReason\":\"STOP\"}],\"usageMetadata\":{\"totalTokenCount\":9}}}\n\n",
        "data: {\"response\":{},\"traceId\":\"trace\",\"metadata\":{\"safetySignals\":{}}}\n\n",
    ).as_bytes()).unwrap();
    assert!(frames[0].raw_payload.is_some());
    assert!(frames[1].raw_payload.is_none());
    assert!(matches!(decoder.terminal_usage(), StreamTerminalUsage::Observed(usage)
        if usage.total_token_count == Some(9)));
}

#[test]
fn enforces_max_frame_bytes_and_captures_thought_signatures() {
    let mut tiny = BoundedGenerateContentStreamDecoder::new(16);
    assert!(matches!(
        tiny.push(b"data: {\"too_long_payload\": true}\n"),
        Err(ProtocolGeminiError::FrameTooLarge { max_bytes: 16 })
    ));

    let mut dec = BoundedGenerateContentStreamDecoder::default();
    let line = concat!(
        "data: {\"response\":{\"candidates\":[{\"content\":{\"parts\":[",
        "{\"text\":\"step 1\",\"thought\":true,\"thoughtSignature\":\"sig_abc\"}",
        "]}}],\"usageMetadata\":{\"promptTokenCount\":10,\"candidatesTokenCount\":4,\"thoughtsTokenCount\":2}}}\n\n"
    );
    let chunks = dec.push(line.as_bytes()).expect("valid sse");
    assert_eq!(chunks.len(), 1);
    assert_eq!(
        chunks[0].parts,
        vec![GeminiStreamPart::Reasoning("step 1".into())]
    );
    assert_eq!(chunks[0].captured_signatures[0].signature, "sig_abc");
    let (_, usage) = dec.finish().expect("finish");
    assert!(matches!(usage, StreamTerminalUsage::Observed(_)));
}

#[test]
fn limits_individual_sse_lines_across_transport_chunks() {
    let mut decoder = BoundedGenerateContentStreamDecoder::new(10);
    assert!(decoder.push(b"dat").unwrap().is_empty());
    let chunks = decoder.push(b"a: {}\r\n\r\ndata: {}\r\n\r\n").unwrap();
    assert_eq!(chunks.len(), 2);
    assert!(decoder.push(b"data: {").unwrap().is_empty());
    assert!(matches!(
        decoder.push(b"\"a\":1}\n"),
        Err(ProtocolGeminiError::FrameTooLarge { max_bytes: 10 })
    ));
}

#[test]
fn decodes_multiline_events_across_chunks_and_at_eof() {
    let mut decoder = BoundedGenerateContentStreamDecoder::default();
    assert!(
        decoder
            .push(b": comment\r\ndata: {\"candidates\":\r")
            .unwrap()
            .is_empty()
    );
    assert!(decoder.push(b"\nda").unwrap().is_empty());
    assert!(decoder.push(b"ta: []}\r\n\r").unwrap().is_empty());
    let chunks = decoder.push(b"\n\ndata:\n\ndata: [DONE]\n\n").unwrap();
    assert_eq!(chunks.len(), 1);
    let expected = Some(serde_json::json!({"candidates": []}));
    assert_eq!(chunks[0].raw_payload, expected);
    assert!(
        decoder
            .push(b"data: {\"candidates\":\ndata: []}")
            .unwrap()
            .is_empty()
    );
    let (trailing, _) = decoder.finish().unwrap();
    assert_eq!(trailing.unwrap().raw_payload, expected);
}

#[test]
fn limits_accumulated_event_data_and_partial_line_together() {
    let mut decoder = BoundedGenerateContentStreamDecoder::new(24);
    assert!(
        decoder
            .push(b"data: {\"candidates\":\n")
            .unwrap()
            .is_empty()
    );
    assert!(decoder.push(b"data: ").unwrap().is_empty());
    assert!(matches!(
        decoder.push(b"[1,2,3"),
        Err(ProtocolGeminiError::FrameTooLarge { max_bytes: 24 })
    ));
}

#[test]
fn unspecified_finish_does_not_override_a_blocked_prompt() {
    let mut decoder = BoundedGenerateContentStreamDecoder::default();
    let chunks = decoder.push(concat!(
        "data: {\"candidates\":[{\"finishReason\":\"FINISH_REASON_UNSPECIFIED\"}]}\n\n",
        "data: {\"promptFeedback\":{\"blockReason\":\"SAFETY\"},\"candidates\":[{\"finishReason\":\"\"}]}\n\n"
    ).as_bytes()).unwrap();
    assert_eq!(chunks[0].finish_reason, None);
    assert_eq!(chunks[1].finish_reason.as_deref(), Some("SAFETY"));
}

#[test]
fn rejects_error_frames_before_forwarding_to_the_client() {
    for (frame, error) in [
        (
            &b"data: {\"error\":{\"code\":403}}\n\n"[..],
            ProtocolGeminiError::UpstreamError,
        ),
        (
            &b"data: {\"response\":{\"error\":{\"code\":403}}}\n\n"[..],
            ProtocolGeminiError::UpstreamError,
        ),
        (
            &b"data: null\n\n"[..],
            ProtocolGeminiError::MalformedStreamEvent,
        ),
    ] {
        let mut decoder = BoundedGenerateContentStreamDecoder::default();
        assert_eq!(decoder.push(frame), Err(error));
    }
}

#[test]
fn merges_partial_usage_without_summing_and_decodes_an_argumentless_tool() {
    let mut decoder = BoundedGenerateContentStreamDecoder::default();
    let chunks = decoder.push(concat!(
        "data: {\"usageMetadata\":{\"promptTokenCount\":10,\"cachedContentTokenCount\":3}}\n\n",
        "data: {\"response\":{\"usageMetadata\":{\"thoughtsTokenCount\":2},\"candidates\":[{\"content\":{\"parts\":[{\"functionCall\":{\"id\":\"call_1\",\"name\":\"lookup\"}}]}}]}}\n\n",
        "data: {\"usageMetadata\":{\"promptTokenCount\":10,\"candidatesTokenCount\":4,\"totalTokenCount\":16}}\n\n",
    ).as_bytes()).unwrap();
    let GeminiStreamPart::FunctionCall(call) = &chunks[1].parts[0] else {
        panic!("expected an argumentless call");
    };
    assert_eq!(call.id.as_deref(), Some("call_1"));
    assert_eq!(call.args, serde_json::json!({}));

    let (_, StreamTerminalUsage::Observed(usage)) = decoder.finish().unwrap() else {
        panic!("expected observed usage");
    };
    assert_eq!(usage.prompt_token_count, Some(10));
    assert_eq!(usage.cached_content_token_count, Some(3));
    assert_eq!(usage.thoughts_token_count, Some(2));
    assert_eq!(usage.candidates_token_count, Some(4));
    assert_eq!(usage.total_token_count, Some(16));
    let malformed = b"data: {\"candidates\":[{\"content\":{\"parts\":[{\"functionCall\":{\"name\":\"lookup\",\"args\":[]}}]}}]}\n\n";
    assert_eq!(
        decoder.push(malformed),
        Err(ProtocolGeminiError::MalformedStreamEvent)
    );
}

#[test]
fn native_tool_call_id_matches_the_captured_signature() {
    let mut decoder =
        BoundedGenerateContentStreamDecoder::default().with_native_tool_call_ids(true);
    let frames = decoder
        .push(
            br#"data: {"response":{"candidates":[{"content":{"parts":[{"functionCall":{"name":"lookup"},"thoughtSignature":"sig"},{"functionCall":{"id":"upstream-id","name":"read"}}]}},{"content":{"parts":[{"functionCall":{"name":"read"},"thoughtSignature":"second"}]}}]}}

"#,
        )
        .unwrap();
    let frame = &frames[0];
    let parts = &frame.raw_payload.as_ref().unwrap()["candidates"][0]["content"]["parts"];
    let id = parts[0]["functionCall"]["id"].as_str().unwrap();
    let GeminiStreamPart::FunctionCall(first_call) = &frame.parts[0] else {
        panic!("expected a decoded call");
    };
    assert_eq!(first_call.id.as_deref(), Some(id));
    assert_eq!(
        frame.captured_signatures[0].tool_call_id.as_deref(),
        Some(id)
    );
    assert_eq!(parts[0]["thoughtSignature"], "sig");
    assert_eq!(parts[1]["functionCall"]["id"], "upstream-id");
    let second_id = frame
        .raw_payload
        .as_ref()
        .unwrap()
        .pointer("/candidates/1/content/parts/0/functionCall/id")
        .and_then(serde_json::Value::as_str)
        .unwrap();
    assert_ne!(id, second_id);
    assert_eq!(
        frame.captured_signatures[1].tool_call_id.as_deref(),
        Some(second_id)
    );
}
