//! 3 层 `thoughtSignature` 恢复与 400 污染驱逐
//!
//! L1: 客户端原生透传 -> L2: Redis `tool_call_id` -> L3: Redis `session_id:sha256(thought)` -> 哨兵兜底

use ovload_core::provider_ports::{ThoughtSignatureLookup, ThoughtSignatureStorePort};
use ovload_protocol::gemini::GenerateContentPayload;
use sha2::{Digest, Sha256};

/// Google Antigravity 认可的签名缺失兜底哨兵值
pub const SKIP_THOUGHT_SIGNATURE_SENTINEL: &str = "skip_thought_signature_validator";

/// 计算 `session_id + thought_text` 的确定性 SHA-256 十六进制键
#[must_use]
pub fn compute_session_text_digest(session_id: &str, thought_text: &str) -> String {
    let mut hasher = Sha256::new();
    hasher.update(session_id.as_bytes());
    hasher.update(b":");
    hasher.update(thought_text.as_bytes());
    hex::encode(hasher.finalize())
}

/// 为缺失 `thoughtSignature` 的历史思维/工具调用块注入 3 层恢复签名，并返回本次引用的 Redis 键列表
pub async fn inject_thought_signatures(
    mut payload: GenerateContentPayload,
    session_id: &str,
    store: Option<&dyn ThoughtSignatureStorePort>,
) -> (GenerateContentPayload, Vec<ThoughtSignatureLookup>) {
    let mut injected_keys = Vec::new();
    for content in &mut payload.contents {
        if content.role.as_deref() != Some("model") {
            continue;
        }
        for part in &mut content.parts {
            let needs_sig = part.thought == Some(true) || part.function_call.is_some();
            if !needs_sig {
                continue;
            }
            if part
                .thought_signature
                .as_deref()
                .is_some_and(|s| !s.is_empty())
            {
                continue;
            }
            let call_id = part.function_call.as_ref().and_then(|fc| fc.id.clone());
            let digest = part
                .text
                .as_deref()
                .filter(|t| !t.is_empty())
                .map(|t| compute_session_text_digest(session_id, t));
            let lookup = ThoughtSignatureLookup::new(call_id, digest);

            let resolved = if let Some(port) = store
                && !lookup.is_empty()
            {
                port.resolve_signature(&lookup).await.ok().flatten()
            } else {
                None
            };

            if let Some(sig) = resolved {
                injected_keys.push(lookup);
                part.thought_signature = Some(sig);
            } else {
                part.thought_signature = Some(SKIP_THOUGHT_SIGNATURE_SENTINEL.to_owned());
            }
        }
    }
    (payload, injected_keys)
}
