//! `rewrite_request` 五步管线：`v1internal` 信封组装、积分注入与发包瞬间瞬态鉴权头构造

use bytes::Bytes;
use ovload_core::provider_ports::{ThoughtSignatureLookup, ThoughtSignatureStorePort};
use ovload_protocol::gemini::GenerateContentPayload;
use secrecy::{ExposeSecret, SecretString};
use serde_json::{Value, json};

use crate::credential::model::GeminiChannelKind;

use super::{schema, signature, turn_repair};

/// 可安全落库/抓包的脱敏请求摘要（物理不包含 OAuth Bearer 或 Refresh Token）
#[derive(Debug, Clone)]
pub struct RedactedWireMetadata {
    pub endpoint_path: &'static str,
    pub model: String,
    pub channel_kind: GeminiChannelKind,
    pub request_id: String,
    pub body_bytes_len: usize,
    pub google_one_ai_credits_enabled: bool,
}

/// 经五步 `rewrite_request` 转换完成的 `v1internal` 线格式请求（不含密钥头）
#[derive(Debug, Clone)]
pub struct RewrittenGeminiWireRequest {
    pub endpoint_path: &'static str,
    pub body_bytes: Bytes,
    pub redacted: RedactedWireMetadata,
    pub injected_signature_keys: Vec<ThoughtSignatureLookup>,
}

/// 执行五步 `rewrite_request` 管线：轮次自愈 -> 3 层签名恢复 -> Schema 清洗 -> `v1internal` 信封包装
pub async fn rewrite_request(
    payload: GenerateContentPayload,
    channel: GeminiChannelKind,
    project_id: &str,
    session_id: &str,
    stream: bool,
    enable_google_one_credits: bool,
    sig_store: Option<&dyn ThoughtSignatureStorePort>,
) -> Result<RewrittenGeminiWireRequest, serde_json::Error> {
    let model = payload.model.clone();
    let repaired = turn_repair::repair_conversation_turns(payload);
    let (signed, injected_signature_keys) =
        signature::inject_thought_signatures(repaired, session_id, sig_store).await;
    let sanitized = schema::sanitize_function_schemas(signed);

    let request_id = format!("agent-{}", uuid::Uuid::now_v7());
    let endpoint_path = if stream {
        "/v1internal:streamGenerateContent?alt=sse"
    } else {
        "/v1internal:generateContent"
    };

    let mut inner_request = serde_json::to_value(&sanitized)?;
    if let Some(obj) = inner_request.as_object_mut() {
        obj.remove("model");
        obj.insert("sessionId".to_owned(), Value::String(session_id.to_owned()));
    }

    let mut envelope = json!({
        "project": project_id,
        "requestId": request_id,
        "model": model,
        "userAgent": channel.envelope_user_agent(),
        "request": inner_request,
    });
    if enable_google_one_credits
        && let Some(obj) = envelope.as_object_mut()
    {
        obj.insert("enabledCreditTypes".to_owned(), json!(["GOOGLE_ONE_AI"]));
    }

    let body_vec = serde_json::to_vec(&envelope)?;
    let body_bytes_len = body_vec.len();
    let redacted = RedactedWireMetadata {
        endpoint_path,
        model,
        channel_kind: channel,
        request_id,
        body_bytes_len,
        google_one_ai_credits_enabled: enable_google_one_credits,
    };

    Ok(RewrittenGeminiWireRequest {
        endpoint_path,
        body_bytes: Bytes::from(body_vec),
        redacted,
        injected_signature_keys,
    })
}

/// 仅在发包最后一刻从 `SecretString` 构造瞬态 HTTP 头，并标记 `authorization` 为敏感头
pub fn build_transient_send_headers(
    channel: GeminiChannelKind,
    access_token: &SecretString,
    model: &str,
) -> Result<http::HeaderMap, http::header::InvalidHeaderValue> {
    let mut headers = http::HeaderMap::new();
    headers.insert(
        http::header::CONTENT_TYPE,
        http::HeaderValue::from_static("application/json"),
    );
    let mut auth = http::HeaderValue::from_str(&format!("Bearer {}", access_token.expose_secret()))?;
    auth.set_sensitive(true);
    headers.insert(http::header::AUTHORIZATION, auth);
    headers.insert(
        http::header::USER_AGENT,
        http::HeaderValue::from_str(&channel.http_user_agent(model))?,
    );
    headers.insert(
        http::header::HeaderName::from_static("x-goog-api-client"),
        http::HeaderValue::from_static("gl-node/22.12.0"),
    );
    Ok(headers)
}
