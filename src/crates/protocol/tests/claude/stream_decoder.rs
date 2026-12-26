//! Anthropic Messages SSE 增量解码与 OpenAI Responses 反向翻译测试

use ovload_protocol::claude::stream_decoder::{
    ClaudeNativeSseDecoder, ClaudeToResponsesTranslator,
};
use ovload_protocol::openai::chat::ChatStreamConverter;
use ovload_protocol::openai::sse::{DONE_SSE_FRAME, SseEventDecoder};
use serde_json::{Value, json};

#[test]
fn decodes_thinking_signature_text_and_tool_use_sse_and_reconstructs_message() {
    let sse = concat!(
        "event: message_start\n",
        "data: {\"type\":\"message_start\",\"message\":{\"id\":\"msg_1\",\"type\":\"message\",\"role\":\"assistant\",\"model\":\"claude-sonnet-4-5\",\"content\":[],\"usage\":{\"input_tokens\":10,\"cache_read_input_tokens\":5,\"cache_creation_input_tokens\":2,\"output_tokens\":0}}}\n\n",
        "event: content_block_start\n",
        "data: {\"type\":\"content_block_start\",\"index\":0,\"content_block\":{\"type\":\"thinking\",\"thinking\":\"\"}}\n\n",
        "event: content_block_delta\n",
        "data: {\"type\":\"content_block_delta\",\"index\":0,\"delta\":{\"type\":\"thinking_delta\",\"thinking\":\"Step 1\"}}\n\n",
        "event: content_block_delta\n",
        "data: {\"type\":\"content_block_delta\",\"index\":0,\"delta\":{\"type\":\"signature_delta\",\"signature\":\"sig_xyz\"}}\n\n",
        "event: content_block_stop\n",
        "data: {\"type\":\"content_block_stop\",\"index\":0}\n\n",
        "event: content_block_start\n",
        "data: {\"type\":\"content_block_start\",\"index\":1,\"content_block\":{\"type\":\"text\",\"text\":\"\"}}\n\n",
        "event: content_block_delta\n",
        "data: {\"type\":\"content_block_delta\",\"index\":1,\"delta\":{\"type\":\"text_delta\",\"text\":\"Done.\"}}\n\n",
        "event: content_block_stop\n",
        "data: {\"type\":\"content_block_stop\",\"index\":1}\n\n",
        "event: message_delta\n",
        "data: {\"type\":\"message_delta\",\"delta\":{\"stop_reason\":\"end_turn\"},\"usage\":{\"output_tokens\":12}}\n\n",
        "event: message_stop\n",
        "data: {\"type\":\"message_stop\"}\n\n"
    );

    let mut decoder = ClaudeNativeSseDecoder::new("claude-sonnet-4-5");
    let mut translator = ClaudeToResponsesTranslator::new("claude-sonnet-4-5", 1_788_105_600);
    let mut out_sse = SseEventDecoder::default();
    let mut event_names = Vec::new();

    for ev in decoder.push(sse.as_bytes()).expect("decode sse") {
        let bytes = translator.push(&ev).expect("translate to responses");
        for frame in out_sse.push(&bytes).expect("decode responses sse") {
            let v: serde_json::Value = serde_json::from_str(&frame.data).expect("json frame");
            event_names.push(v["type"].as_str().unwrap_or_default().to_owned());
        }
    }
    decoder.finish().expect("finished");

    let msg = decoder.into_non_streaming_message();
    assert_eq!(msg["id"], "msg_1");
    assert_eq!(msg["content"][0]["type"], "thinking");
    assert_eq!(msg["content"][0]["thinking"], "Step 1");
    assert_eq!(msg["content"][0]["signature"], "sig_xyz");
    assert_eq!(msg["content"][1]["type"], "text");
    assert_eq!(msg["content"][1]["text"], "Done.");
    assert_eq!(msg["usage"]["input_tokens"], 10);
    assert_eq!(msg["usage"]["cache_read_input_tokens"], 5);
    assert_eq!(msg["usage"]["output_tokens"], 12);

    assert!(event_names.iter().any(|t| t == "response.created"));
    assert!(
        event_names
            .iter()
            .any(|t| t == "response.output_text.delta")
    );
    assert!(event_names.iter().any(|t| t == "response.completed"));
}

#[test]
fn zero_argument_tool_call_translates_through_to_chat() {
    let mut decoder = ClaudeNativeSseDecoder::new("claude");
    let mut responses = ClaudeToResponsesTranslator::new("claude", 1);
    let mut sse = SseEventDecoder::default();
    let mut chat = ChatStreamConverter::new("public-model".to_owned(), false);
    let mut output = Vec::new();
    for payload in [
        json!({"type":"message_start","message":{"id":"msg_1","usage":{"input_tokens":10,"output_tokens":0}}}),
        json!({"type":"content_block_start","index":0,"content_block":{"type":"tool_use","id":"toolu_1","name":"lookup","input":{}}}),
        json!({"type":"content_block_stop","index":0}),
        json!({"type":"message_delta","delta":{"stop_reason":"tool_use"},"usage":{"output_tokens":4}}),
        json!({"type":"message_stop"}),
    ] {
        for event in decoder
            .push(format!("data: {payload}\n\n").as_bytes())
            .unwrap()
        {
            for frame in sse.push_frames(&responses.push(&event).unwrap()) {
                output.extend(chat.push(frame.raw()).unwrap());
            }
        }
    }
    decoder.finish().unwrap();
    output.extend(chat.push(DONE_SSE_FRAME.as_bytes()).unwrap());
    chat.finish().unwrap();
    let wire = String::from_utf8(output.concat()).unwrap();
    assert!(wire.contains(r#""arguments":"{}""#));
    assert!(wire.contains(r#""finish_reason":"tool_calls""#));
}

#[test]
fn refusal_translates_to_incomplete_content_filter() {
    let mut decoder = ClaudeNativeSseDecoder::new("claude");
    let mut responses = ClaudeToResponsesTranslator::new("claude", 1);
    let mut sse = SseEventDecoder::default();
    let mut events: Vec<Value> = Vec::new();
    for payload in [
        json!({"type":"message_start","message":{"id":"msg_1","usage":{"input_tokens":10,"output_tokens":0}}}),
        json!({"type":"message_delta","delta":{"stop_reason":"refusal"},"usage":{"output_tokens":4}}),
        json!({"type":"message_stop"}),
    ] {
        for event in decoder
            .push(format!("data: {payload}\n\n").as_bytes())
            .unwrap()
        {
            for frame in sse.push(&responses.push(&event).unwrap()).unwrap() {
                events.push(serde_json::from_str(&frame.data).unwrap());
            }
        }
    }
    decoder.finish().unwrap();
    let terminal = events.last().unwrap();
    assert_eq!(terminal["type"], "response.incomplete");
    assert_eq!(
        terminal["response"]["incomplete_details"]["reason"],
        "content_filter"
    );
}
