//! 有界内存 Gemini SSE 解码器与 `thoughtSignature` 捕获测试

use ovload_protocol::gemini::{
    BoundedGenerateContentStreamDecoder, ProtocolGeminiError, StreamTerminalUsage,
};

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
        "]}}],\"usageMetadata\":{\"promptTokenCount\":10,\"candidatesTokenCount\":4,\"thoughtsTokenCount\":2}}}\n"
    );
    let chunks = dec.push(line.as_bytes()).expect("valid sse");
    assert_eq!(chunks.len(), 1);
    assert_eq!(chunks[0].thinking_deltas, vec!["step 1"]);
    assert_eq!(chunks[0].captured_signatures[0].signature, "sig_abc");
    let (_, usage) = dec.finish().expect("finish");
    assert!(matches!(usage, StreamTerminalUsage::Observed(_)));
}
