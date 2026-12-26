//! Cloud Code request envelopes and transient authorization headers.

use bytes::Bytes;
use ovload_core::provider_ports::{ThoughtSignatureLookup, ThoughtSignatureStorePort};
use ovload_protocol::gemini::{GeminiContent, GeminiPart, GenerateContentPayload};
use secrecy::{ExposeSecret, SecretString};
use serde_json::{Map, Value, json};
use sha2::{Digest, Sha256};

use super::{schema, signature};
use crate::config::{AICODE_ACCOUNT_TRACK_CONSUMER, AICODE_ACCOUNT_TRACK_HEADER};
use crate::credential::model::GeminiQuotaProjectId;

const SYSTEM_INSTRUCTION: &str = "<identity>\nYou are Antigravity, a powerful agentic AI assistant designed by the Google Deepmind team.\n</identity>\n<communication_style>\nKeep your responses concise, direct, and accurate.\n</communication_style>";

/// A Cloud Code request without authorization headers.
#[derive(Debug, Clone)]
pub struct RewrittenGeminiWireRequest {
    pub endpoint_path: &'static str,
    pub body_bytes: Bytes,
    pub injected_signature_keys: Vec<ThoughtSignatureLookup>,
    pub trajectory_id: uuid::Uuid,
}

/// Restore signatures, sanitize schemas, and wrap a Cloud Code request.
#[expect(clippy::too_many_arguments)]
pub async fn rewrite_request(
    mut payload: GenerateContentPayload,
    project_id: &str,
    client_key: &str,
    conversation: Option<&str>,
    model_enum: Option<&str>,
    signature_scope: &signature::SignatureScope,
    enable_google_one_credits: bool,
    sig_store: Option<&dyn ThoughtSignatureStorePort>,
    native_fields: Option<&Map<String, Value>>,
) -> Result<RewrittenGeminiWireRequest, serde_json::Error> {
    schema::antigravity_response_schema(&mut payload)?;
    let system = payload.system_instruction.get_or_insert_with(GeminiContent::default);
    system.role = Some("user".to_owned());
    if !system.parts.iter().any(|part| part.text.as_deref().is_some_and(|text| !text.trim().is_empty())) {
        system.parts.push(GeminiPart { text: Some(SYSTEM_INSTRUCTION.to_owned()), ..Default::default() });
    }
    let model = payload.model.clone();
    let native_session = native_fields
        .and_then(|fields| fields.get("sessionId"))
        .and_then(Value::as_str)
        .filter(|id| !id.trim().is_empty());
    let session_id = derive_session_id(project_id, client_key, conversation, native_session, &payload);
    let trace = AntigravityTraceIds::new(project_id, client_key, &session_id, &payload);
    let mut labels = native_fields
        .and_then(|fields| fields.get("labels"))
        .and_then(Value::as_object)
        .cloned()
        .unwrap_or_default();
    for (key, value) in [
        ("cascade_id", trace.cascade_id.to_string()),
        ("root_cascade_id", trace.cascade_id.to_string()),
        ("trajectory_id", trace.trajectory_id.to_string()),
        ("request_id", format!("{}-{}", trace.trajectory_id, trace.step_index)),
        ("last_step_index", trace.step_index.to_string()),
        ("trajectory_source", "CORTEX_TRAJECTORY_SOURCE_CLI".to_owned()),
        ("used_claude", model.starts_with("claude-").to_string()),
        ("used_claude_conservative", "false".to_owned()),
        ("used_non_gemini_model", (!model.starts_with("gemini-")).to_string()),
    ] {
        labels.insert(key.to_owned(), Value::String(value));
    }
    if let Some(model_enum) = model_enum {
        labels.insert("model_enum".to_owned(), Value::String(model_enum.to_owned()));
    } else {
        labels.remove("model_enum");
    }
    let (mut inner_request, injected_signature_keys) =
        encode_content(payload, signature_scope, sig_store).await?;
    if let Some(request) = inner_request.as_object_mut() {
        request.insert("sessionId".to_owned(), Value::String(session_id));
        request.insert("labels".to_owned(), Value::Object(labels));
    }

    let mut envelope = json!({
        "project": project_id,
        "requestId": trace.request_id,
        "requestType": "agent",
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
        trajectory_id: trace.trajectory_id,
    })
}

struct AntigravityTraceIds {
    cascade_id: uuid::Uuid,
    trajectory_id: uuid::Uuid,
    step_index: usize,
    request_id: String,
}

impl AntigravityTraceIds {
    fn new(project_id: &str, client_key: &str, session_id: &str, payload: &GenerateContentPayload) -> Self {
        let derive_id = |domain: &[u8]| {
            let mut hash = Sha256::new();
            hash.update(domain);
            for field in [project_id, client_key, session_id] {
                hash.update((field.len() as u64).to_be_bytes());
                hash.update(field.as_bytes());
            }
            let mut bytes = [0; 16];
            bytes.copy_from_slice(&hash.finalize()[..16]);
            bytes[6] = (bytes[6] & 0x0f) | 0x40;
            bytes[8] = (bytes[8] & 0x3f) | 0x80;
            uuid::Uuid::from_bytes(bytes)
        };
        let cascade_id = derive_id(b"antigravity-cascade-v1");
        let trajectory_id = derive_id(b"antigravity-trajectory-v1");
        let step_index = payload.contents.iter()
            .filter(|content| matches!(content.role.as_deref(), None | Some("user")))
            .count().saturating_sub(1);
        let epoch_ms = chrono::Utc::now().timestamp_millis();
        let step_num = step_index + 1;
        let request_id = format!("agent/{cascade_id}/{epoch_ms}/{trajectory_id}/{step_num}");
        Self { cascade_id, trajectory_id, step_index, request_id }
    }
}

fn derive_session_id(
    project_id: &str,
    client_key: &str,
    conversation: Option<&str>,
    native_session: Option<&str>,
    payload: &GenerateContentPayload,
) -> String {
    let first_turn = payload
        .contents
        .iter()
        .find(|content| matches!(content.role.as_deref(), Some("user") | None))
        .or_else(|| payload.contents.first());
    let fallback;
    let anchor = if conversation.is_some() || native_session.is_some() {
        ""
    } else if let Some(turn) = first_turn {
        if let Some(text) = turn
            .parts
            .iter()
            .filter_map(|part| part.text.as_deref())
            .find(|text| !text.trim().is_empty())
        {
            text
        } else {
            fallback = serde_json::to_string(turn).unwrap_or_default();
            fallback.as_str()
        }
    } else {
        ""
    };
    let mut hash = Sha256::new();
    hash.update(b"antigravity-session-id-v2\0");
    for field in [project_id, client_key, conversation.unwrap_or(""), native_session.unwrap_or(""), &payload.model, anchor] {
        hash.update((field.len() as u64).to_be_bytes());
        hash.update(field.as_bytes());
    }
    let digest = hash.finalize();
    let mut bytes = [0; 8];
    bytes.copy_from_slice(&digest[..8]);
    i64::from_be_bytes(bytes).to_string()
}

pub(crate) async fn encode_content(
    payload: GenerateContentPayload,
    signature_scope: &signature::SignatureScope,
    sig_store: Option<&dyn ThoughtSignatureStorePort>,
) -> Result<(serde_json::Value, Vec<ThoughtSignatureLookup>), serde_json::Error> {
    let (mut signed, keys) =
        signature::inject_thought_signatures(payload, signature_scope, sig_store).await;
    if let Some(tools) = signed.tools.as_mut() {
        schema::sanitize_function_schemas(tools);
    }
    let mut body = serde_json::to_value(signed)?;
    if let Some(object) = body.as_object_mut() {
        object.remove("model");
    }
    Ok((body, keys))
}

/// Build transient send headers and mark authorization as sensitive.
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
    headers.insert(http::header::ACCEPT_ENCODING, http::HeaderValue::from_static("gzip"));
    headers.insert(
        http::header::USER_AGENT,
        http::HeaderValue::from_static(user_agent),
    );
    headers.insert(
        AICODE_ACCOUNT_TRACK_HEADER,
        http::HeaderValue::from_static(AICODE_ACCOUNT_TRACK_CONSUMER),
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
            "key",
            None,
            Some("MODEL_PLACEHOLDER_M533"),
            &scope,
            false,
            None,
            None,
        )
        .await
        .expect("valid request");
        let body: serde_json::Value = serde_json::from_slice(&request.body_bytes).expect("JSON");
        let headers = build_transient_send_headers_with_ua(&SecretString::from("test-token".to_owned()), crate::profile::UA_LINUX_X64)
            .expect("valid headers");
        let id: Vec<_> = body["requestId"].as_str().unwrap().split('/').collect();
        assert_eq!(id.len(), 5);
        assert_eq!(id[0], "agent");
        assert_eq!(uuid::Uuid::parse_str(id[1]).unwrap().get_version_num(), 4);
        assert!(id[2].parse::<i64>().is_ok());
        assert_eq!(uuid::Uuid::parse_str(id[3]).unwrap(), request.trajectory_id);
        assert_eq!(id[4], "1");
        assert_eq!(body["request"]["labels"]["model_enum"], "MODEL_PLACEHOLDER_M533");
        assert_eq!(body["request"]["systemInstruction"]["role"], "user");
        assert_eq!(body["request"]["systemInstruction"]["parts"][0]["text"], SYSTEM_INSTRUCTION);
        assert_eq!(body["requestType"], "agent");
        assert_eq!(
            body["userAgent"],
            crate::config::ANTIGRAVITY_ENVELOPE_USER_AGENT
        );
        assert_eq!(
            headers[http::header::USER_AGENT],
            crate::config::GATEWAY_USER_AGENT
        );
        assert_eq!(headers["x-aicode-account-track"], "consumer");
        let user_agent = headers[http::header::USER_AGENT].to_str().unwrap();
        assert!(user_agent.starts_with("antigravity/cli/1.6.4 "));
        assert!(user_agent.contains("os_type=linux; arch=amd64"));
        assert!(user_agent.contains("cl=1051926885"));
        assert!(headers[http::header::AUTHORIZATION].is_sensitive());
    }

    #[tokio::test]
    async fn session_id_is_stable_across_turns_and_preserves_native_fields() {
        async fn request(body: Value, client_key: &str, conversation: Option<&str>) -> Value {
            let mut payload: GenerateContentPayload = serde_json::from_value(body.clone()).unwrap();
            payload.model = "test-model".to_owned();
            let scope =
                signature::SignatureScope::new("key", "account", "test-model", None, &payload)
                    .unwrap();
            let wire = rewrite_request(
                payload,
                "test-project",
                client_key,
                conversation,
                None,
                &scope,
                false,
                None,
                body.as_object(),
            )
            .await
            .unwrap();
            let envelope: Value = serde_json::from_slice(&wire.body_bytes).unwrap();
            envelope["request"].clone()
        }

        let first = json!({"role":"user","parts":[{"text":""},{"text":"first"}]});
        let initial_body = json!({"contents":[first.clone()]});
        let initial = request(initial_body.clone(), "key", None).await;
        for (key, conversation) in [("other-key", None), ("key", Some("other-conversation"))] {
            let other = request(initial_body.clone(), key, conversation).await;
            assert_ne!(initial["sessionId"], other["sessionId"]);
            assert_ne!(initial["labels"]["cascade_id"], other["labels"]["cascade_id"]);
            assert_ne!(initial["labels"]["trajectory_id"], other["labels"]["trajectory_id"]);
        }
        let next = request(
            json!({"contents":[first, {"role":"model","parts":[{"text":"reply"}]},
                {"role":"user","parts":[{"text":"next"}]}]}),
            "key",
            None,
        )
        .await;
        let different = request(
            json!({"contents":[{"role":"user","parts":[{"text":"different"}]}]}),
            "key",
            None,
        )
        .await;
        assert!(
            initial["sessionId"]
                .as_str()
                .unwrap()
                .parse::<i64>()
                .is_ok()
        );
        assert_eq!(initial["sessionId"], next["sessionId"]);
        assert_ne!(initial["sessionId"], different["sessionId"]);
        assert_eq!(initial["labels"]["cascade_id"], next["labels"]["cascade_id"]);
        assert_eq!(initial["labels"]["trajectory_id"], next["labels"]["trajectory_id"]);
        assert_eq!(initial["labels"]["last_step_index"], "0");
        assert_eq!(next["labels"]["last_step_index"], "1");

        let explicit = request(
            json!({"sessionId":"-4432231371985114772","labels":{"trajectory_source":"test",
                "trajectory_id":"stale","model_enum":"stale","custom":"kept"},
                "systemInstruction":{"role":"model","parts":[{"text":"Custom"}]}}),
            "key",
            None,
        )
        .await;
        assert_ne!(explicit["sessionId"], "-4432231371985114772");
        assert_eq!(explicit["labels"]["trajectory_source"], "CORTEX_TRAJECTORY_SOURCE_CLI");
        assert_ne!(explicit["labels"]["trajectory_id"], "stale");
        assert!(explicit["labels"].get("model_enum").is_none());
        assert_eq!(explicit["labels"]["custom"], "kept");
        assert_eq!(explicit["systemInstruction"], json!({"role":"user","parts":[{"text":"Custom"}]}));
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
            "key",
            None,
            None,
            &scope,
            false,
            None,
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
