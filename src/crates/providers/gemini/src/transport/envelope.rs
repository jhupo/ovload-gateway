//! `rewrite_request` 五步管线：`v1internal` 信封组装、积分注入与发包瞬间瞬态鉴权头构造

use bytes::Bytes;
use ovload_core::provider_ports::{ThoughtSignatureLookup, ThoughtSignatureStorePort};
use ovload_protocol::gemini::GenerateContentPayload;
use secrecy::{ExposeSecret, SecretString};
use serde_json::json;

use super::{schema, signature};
use crate::credential::model::{GeminiChannelKind, GeminiQuotaProjectId};

/// 经五步 `rewrite_request` 转换完成的 `v1internal` 线格式请求（不含密钥头）
#[derive(Debug, Clone)]
pub struct RewrittenGeminiWireRequest {
    pub endpoint_path: &'static str,
    pub body_bytes: Bytes,
    pub injected_signature_keys: Vec<ThoughtSignatureLookup>,
}

/// 执行五步 `rewrite_request` 管线：签名恢复 -> Schema 清洗 -> `v1internal` 信封包装
pub async fn rewrite_request(
    mut payload: GenerateContentPayload,
    project_id: &str,
    request_id: &str,
    signature_scope: &signature::SignatureScope,
    channel: GeminiChannelKind,
    enable_google_one_credits: bool,
    sig_store: Option<&dyn ThoughtSignatureStorePort>,
) -> Result<RewrittenGeminiWireRequest, serde_json::Error> {
    if channel == GeminiChannelKind::Antigravity {
        schema::antigravity_response_schema(&mut payload)?;
    }
    let model = payload.model.clone();
    let (inner_request, injected_signature_keys) =
        encode_content(payload, signature_scope, sig_store).await?;

    let mut envelope = json!({
        "project": project_id,
        "requestId": request_id,
        "model": model,
        "userAgent": crate::config::ANTIGRAVITY_ENVELOPE_USER_AGENT,
        "request": inner_request,
    });
    if enable_google_one_credits && let Some(obj) = envelope.as_object_mut() {
        obj.insert("enabledCreditTypes".to_owned(), json!(["GOOGLE_ONE_AI"]));
    }

    let body_vec = serde_json::to_vec(&envelope)?;
    Ok(RewrittenGeminiWireRequest {
        endpoint_path: "/v1internal:streamGenerateContent?alt=sse",
        body_bytes: Bytes::from(body_vec),
        injected_signature_keys,
    })
}

pub(crate) async fn encode_content(
    payload: GenerateContentPayload,
    signature_scope: &signature::SignatureScope,
    sig_store: Option<&dyn ThoughtSignatureStorePort>,
) -> Result<(serde_json::Value, Vec<ThoughtSignatureLookup>), serde_json::Error> {
    let (signed, keys) =
        signature::inject_thought_signatures(payload, signature_scope, sig_store).await;
    let mut body = serde_json::to_value(schema::sanitize_function_schemas(signed))?;
    if let Some(object) = body.as_object_mut() {
        object.remove("model");
    }
    Ok((body, keys))
}

/// 仅在发包最后一刻从 `SecretString` 构造瞬态 HTTP 头，并标记 `authorization` 为敏感头
pub fn build_transient_send_headers(
    access_token: &SecretString,
) -> Result<http::HeaderMap, http::header::InvalidHeaderValue> {
    build_transient_send_headers_with_ua(access_token, crate::config::GATEWAY_USER_AGENT)
}

pub fn build_transient_send_headers_with_ua(
    access_token: &SecretString,
    user_agent: &'static str,
) -> Result<http::HeaderMap, http::header::InvalidHeaderValue> {
    let mut headers = http::HeaderMap::new();
    headers.insert(
        http::header::CONTENT_TYPE,
        http::HeaderValue::from_static("application/json"),
    );
    let mut auth =
        http::HeaderValue::from_str(&format!("Bearer {}", access_token.expose_secret()))?;
    auth.set_sensitive(true);
    headers.insert(http::header::AUTHORIZATION, auth);
    headers.insert(
        http::header::USER_AGENT,
        http::HeaderValue::from_static(user_agent),
    );
    Ok(headers)
}

pub(crate) fn apply_quota_project_header(
    headers: &mut http::HeaderMap,
    resource_project: &str,
    quota_project: Option<&GeminiQuotaProjectId>,
) -> Result<(), http::header::InvalidHeaderValue> {
    const HEADER: &str = "x-goog-user-project";
    headers.remove(HEADER);
    if resource_project != "aicode-consumers"
        && let Some(project) = quota_project
    {
        headers.insert(HEADER, http::HeaderValue::from_str(project.as_str())?);
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn quota_header_uses_only_the_bound_project_and_skips_consumer_requests() {
        let mut headers = http::HeaderMap::new();
        let header = "x-goog-user-project";
        headers.insert(header, http::HeaderValue::from_static("middleware-project"));
        apply_quota_project_header(&mut headers, "resource-project", None).unwrap();
        assert!(!headers.contains_key(header));
        let bound: GeminiQuotaProjectId = serde_json::from_value(json!("billing-project")).unwrap();
        assert_eq!(
            serde_json::to_value(&bound).unwrap(),
            json!("billing-project")
        );
        headers.append(header, http::HeaderValue::from_static("other-project"));
        headers.append(header, http::HeaderValue::from_static("third-project"));
        apply_quota_project_header(&mut headers, "resource-project", Some(&bound)).unwrap();
        assert_eq!(headers.get_all(header).iter().count(), 1);
        assert_eq!(headers[header], "billing-project");
        apply_quota_project_header(&mut headers, "aicode-consumers", Some(&bound)).unwrap();
        assert!(!headers.contains_key(header));
        for invalid in [
            "",
            "Bad Project",
            "0123456",
            "my-project-",
            "aicode-consumers",
            "invalid\r\nheader",
        ] {
            assert!(serde_json::from_value::<GeminiQuotaProjectId>(json!(invalid)).is_err());
        }
    }

    #[tokio::test]
    async fn request_uses_gateway_identity_and_correlation_id() {
        let payload = GenerateContentPayload {
            model: "test-model".into(),
            ..Default::default()
        };
        let scope = signature::SignatureScope::new("key", "account", "test-model", None, &payload)
            .expect("valid scope");
        let request = rewrite_request(
            payload,
            "test-project",
            "gateway-request",
            &scope,
            GeminiChannelKind::Antigravity,
            false,
            None,
        )
        .await
        .expect("valid request");
        let body: serde_json::Value = serde_json::from_slice(&request.body_bytes).expect("JSON");
        let headers = build_transient_send_headers(&SecretString::from("test-token".to_owned()))
            .expect("valid headers");
        assert_eq!(body["requestId"], "gateway-request");
        assert_eq!(
            body["userAgent"],
            crate::config::ANTIGRAVITY_ENVELOPE_USER_AGENT
        );
        assert_eq!(
            headers[http::header::USER_AGENT],
            crate::config::GATEWAY_USER_AGENT
        );
        assert!(body["request"].get("sessionId").is_none());
        assert!(headers[http::header::AUTHORIZATION].is_sensitive());
    }

    #[tokio::test]
    async fn structured_output_uses_the_antigravity_response_schema_field() {
        let schema = json!({
            "type":"object", "properties":{"answer":{"$ref":"#/$defs/answer"}},
            "required":["answer"], "additionalProperties":false,
            "$defs":{"answer":{"type":["string","null"]}}
        });
        let payload = ovload_protocol::gemini::responses::request_to_generate_content(&json!({
            "model":"test-model", "input":"hello",
            "text":{"format":{"type":"json_schema","name":"answer","schema":schema}}
        }))
        .unwrap();
        let scope =
            signature::SignatureScope::new("key", "account", "test-model", None, &payload).unwrap();
        let request = rewrite_request(
            payload,
            "test-project",
            "test-request",
            &scope,
            GeminiChannelKind::Antigravity,
            false,
            None,
        )
        .await
        .unwrap();
        let wire: serde_json::Value = serde_json::from_slice(&request.body_bytes).unwrap();
        let config = &wire["request"]["generationConfig"];
        assert_eq!(config["responseMimeType"], "application/json");
        assert_eq!(
            config["responseSchema"]["properties"]["answer"]["type"],
            "string"
        );
        assert_eq!(
            config["responseSchema"]["properties"]["answer"]["nullable"],
            true
        );
        assert_eq!(config["responseSchema"]["required"], json!(["answer"]));
        assert!(config.get("responseJsonSchema").is_none());
    }

    #[test]
    fn structured_output_rejects_active_antigravity_tools_and_omits_disabled_tools() {
        let mut payload = ovload_protocol::gemini::responses::request_to_generate_content(&json!({
            "model":"test-model", "input":"hello",
            "text":{"format":{"type":"json_schema","name":"answer","schema":{"type":"object"}}},
            "tools":[{"type":"function","name":"lookup","parameters":{"type":"object"}}]
        }))
        .unwrap();
        assert!(schema::antigravity_response_schema(&mut payload).is_err());
        payload.tool_config = Some(json!({"functionCallingConfig":{"mode":"NONE"}}));
        schema::antigravity_response_schema(&mut payload).unwrap();
        assert!(payload.tools.is_none());
        assert!(payload.tool_config.is_none());
    }
}
