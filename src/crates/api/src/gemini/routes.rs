//! Native Gemini `/v1beta/models` HTTP/SSE adapter with full downstream delivery commitment,
//! streaming keepalive, and canonical non-streaming chunk aggregation.

use std::collections::{BTreeMap, VecDeque};
use std::net::SocketAddr;
use std::time::Duration;

use axum::Router;
use axum::body::{Body, Bytes, to_bytes};
use axum::extract::{ConnectInfo, DefaultBodyLimit, Extension, Path, Request, State};
use axum::http::{HeaderMap, HeaderValue, StatusCode, header};
use axum::response::{IntoResponse, Response};
use axum::routing::{get, post};
use futures::stream;
use ovload_core::engine::EngineError;
use ovload_core::engine::authentication::ClientAuthenticationRequest;
use ovload_core::engine::execution::{
    AuthenticatedClient, ClientTransport, ExecutionRequestMetadata, PreparedExecutionRequest,
    StartedExecution,
};
use ovload_core::error::{GatewayError, GatewayErrorKind};
use ovload_core::event::{ProtocolWireEvent, ProviderEvent};
use ovload_core::operation::{
    GenerateRequest, Operation, OperationKind, ProtocolPayload, RawJsonPayload, TokenCountRequest,
};
use ovload_core::routing::{PublicModelId, PublicModelProfile};
use ovload_protocol::gemini::{
    GeminiNativeAction,
    codec::{decode_count_tokens_request, decode_native_request},
    parse_native_model_action,
};
use secrecy::ExposeSecret as _;
use serde_json::{Map, Value, json};

use crate::ApiState;
use crate::openai::{
    auth::ClientApiKeyAuthError, error::gateway_error_from_engine, middleware::PendingExecution,
    with_model_request_id,
};
use crate::request_context::request_client_context;

use super::error_response::google_rpc_error;

const GEMINI_PROTOCOL: &str = "gemini";
const MAX_GEMINI_BODY_BYTES: usize = 32 * 1024 * 1024;
const SSE_KEEPALIVE_FRAME: &[u8] = b": keepalive\n\n";
const SSE_KEEPALIVE_INTERVAL: Duration = Duration::from_secs(15);

/// Register native Gemini `/v1beta/models` routes.
pub(crate) fn router() -> Router<ApiState> {
    Router::new()
        .route("/auth/callback", get(oauth_callback))
        .route("/v1beta/models", get(list_models))
        .route(
            "/v1beta/models/{*model_action}",
            post(handle_model_action).layer(DefaultBodyLimit::disable()),
        )
}

async fn oauth_callback() -> impl IntoResponse {
    (
        [
            ("cache-control", "no-store"),
            ("referrer-policy", "no-referrer"),
            (
                "content-security-policy",
                "default-src 'none'; frame-ancestors 'none'; base-uri 'none'; form-action 'none'",
            ),
            ("x-content-type-options", "nosniff"),
            ("x-robots-tag", "noindex, nofollow"),
        ],
        axum::response::Html(
            r#"<!doctype html><html lang="zh-CN"><head><meta charset="utf-8"><title>Gemini OAuth · Ovload</title></head><body><h1>返回 Ovload 管理页面</h1><p>请复制浏览器地址栏中的完整网址，粘贴到发起本次授权的 Ovload 管理页面。提交后即可关闭此页。</p><p lang="en">Copy the complete URL from your browser’s address bar and paste it into the Ovload admin page where you started this authorization. Close this tab after submitting it.</p></body></html>"#,
        ),
    )
}

async fn authenticate_gemini_client(
    state: &ApiState,
    headers: &HeaderMap,
    query_key: Option<Extension<super::QueryKey>>,
) -> Result<AuthenticatedClient, Response> {
    let auth_header = headers
        .get(header::AUTHORIZATION)
        .and_then(|v| v.to_str().ok())
        .map(str::to_owned)
        .or_else(|| {
            headers
                .get("x-goog-api-key")
                .and_then(|v| v.to_str().ok())
                .filter(|k| !k.trim().is_empty())
                .map(|k| format!("Bearer {}", k.trim()))
        })
        .or_else(|| query_key.map(|Extension(key)| format!("Bearer {}", key.0.expose_secret())));
    let Some(raw_auth) = auth_header else {
        tracing::info!(
            provider = "gemini",
            auth_failure = "missing_authorization",
            "Gemini API key authorization failed"
        );
        return Err(google_rpc_error(
            StatusCode::UNAUTHORIZED,
            "UNAUTHENTICATED",
            "missing Gemini API key",
        ));
    };
    let Ok(auth_req) = ClientAuthenticationRequest::new(raw_auth) else {
        tracing::info!(
            provider = "gemini",
            auth_failure = "malformed_authorization",
            "Gemini API key authorization failed"
        );
        return Err(google_rpc_error(
            StatusCode::UNAUTHORIZED,
            "UNAUTHENTICATED",
            "malformed API key header",
        ));
    };
    state
        .openai()
        .authenticate(auth_req)
        .await
        .map_err(client_auth_error)
}

fn client_auth_error(error: ClientApiKeyAuthError) -> Response {
    if error == ClientApiKeyAuthError::RuntimeUnavailable {
        tracing::warn!(
            provider = "gemini",
            auth_failure = error.reason(),
            "Gemini API key authorization failed"
        );
        google_rpc_error(
            StatusCode::SERVICE_UNAVAILABLE,
            "UNAVAILABLE",
            "client authorization is temporarily unavailable",
        )
    } else {
        tracing::info!(
            provider = "gemini",
            auth_failure = error.reason(),
            "Gemini API key authorization failed"
        );
        google_rpc_error(
            StatusCode::UNAUTHORIZED,
            "UNAUTHENTICATED",
            "invalid or disabled client API key",
        )
    }
}

pub(crate) async fn list_models(
    State(state): State<ApiState>,
    headers: HeaderMap,
    query_key: Option<Extension<super::QueryKey>>,
) -> Response {
    let client = match authenticate_gemini_client(&state, &headers, query_key).await {
        Ok(client) => client,
        Err(response) => return response,
    };
    let scope = client.policy().account_scope();
    let protocol = ovload_core::routing::PublicModelProtocol::Gemini;
    let labels: BTreeMap<_, _> = scope
        .provider_kinds()
        .iter()
        .filter(|kind| protocol.allows_provider(kind))
        .flat_map(|kind| client.snapshot().profiles_for_provider_scope(kind, scope))
        .filter_map(|profile| {
            let target = client
                .snapshot()
                .mapped_model_for_scope(profile.model().as_str(), scope);
            catalog_display_label(&profile, target.as_deref())
        })
        .collect();
    let models = state
        .openai()
        .public_models(&client, protocol)
        .into_iter()
        .map(|model| {
            let id = model.as_str();
            let mut methods = Vec::new();
            if let Ok(model) = PublicModelId::new(model.clone()) {
                let snapshot = client.snapshot();
                if snapshot.supports_gemini_action(&model, scope, OperationKind::Generate) {
                    methods.extend(["generateContent", "streamGenerateContent"]);
                }
                if snapshot.supports_gemini_action(&model, scope, OperationKind::CountTokens) {
                    methods.push("countTokens");
                }
            }
            json!({
                "name": format!("models/{id}"),
                "baseModelId": id,
                "displayName": labels.get(id).map_or(id, String::as_str),
                "supportedGenerationMethods": methods,
            })
        })
        .collect::<Vec<_>>();
    (
        StatusCode::OK,
        [(header::CACHE_CONTROL, "private, no-store")],
        axum::Json(json!({ "models": models })),
    )
        .into_response()
}

fn catalog_display_label(
    profile: &PublicModelProfile,
    target: Option<&str>,
) -> Option<(String, String)> {
    let id = profile.model().as_str();
    if Some(id) != target {
        return None;
    }
    Some((
        id.to_owned(),
        profile.presentation().display_name()?.to_owned(),
    ))
}

pub(crate) async fn handle_model_action(
    State(state): State<ApiState>,
    connect_info: Option<Extension<ConnectInfo<SocketAddr>>>,
    Path(model_action): Path<String>,
    query_key: Option<Extension<super::QueryKey>>,
    request: Request,
) -> Response {
    let client = match authenticate_gemini_client(&state, request.headers(), query_key).await {
        Ok(client) => client,
        Err(response) => return response,
    };
    let (parts, body) = request.into_parts();
    let body = match to_bytes(body, MAX_GEMINI_BODY_BYTES).await {
        Ok(body) => body,
        Err(error)
            if std::error::Error::source(&error)
                .is_some_and(|source| source.is::<http_body_util::LengthLimitError>()) =>
        {
            return google_rpc_error(
                StatusCode::PAYLOAD_TOO_LARGE,
                "INVALID_ARGUMENT",
                "Request body exceeds 32 MiB limit",
            );
        }
        Err(_) => {
            return google_rpc_error(
                StatusCode::BAD_REQUEST,
                "INVALID_ARGUMENT",
                "could not read GenerateContent request body",
            );
        }
    };

    let Ok((model, action)) = parse_native_model_action(&model_action) else {
        return google_rpc_error(
            StatusCode::BAD_REQUEST,
            "INVALID_ARGUMENT",
            "expected a model followed by :generateContent, :streamGenerateContent, or :countTokens",
        );
    };
    let invalid_body = || {
        google_rpc_error(
            StatusCode::BAD_REQUEST,
            "INVALID_ARGUMENT",
            if action == GeminiNativeAction::CountTokens {
                "invalid countTokens JSON request body"
            } else {
                "invalid GenerateContent JSON request body"
            },
        )
    };
    let Ok(original @ Value::Object(_)) = serde_json::from_slice::<Value>(&body) else {
        return invalid_body();
    };
    let operation = if action == GeminiNativeAction::CountTokens {
        if decode_count_tokens_request(&model, &original).is_err() {
            return invalid_body();
        }
        let Ok(payload) = RawJsonPayload::new(GEMINI_PROTOCOL, body) else {
            return invalid_body();
        };
        Operation::CountTokens(TokenCountRequest::from_raw_json(payload))
    } else {
        if decode_native_request(&model, &original).is_err() {
            return invalid_body();
        }
        let Value::Object(original) = original else { unreachable!() };
        let mut map = original.clone();
        map.insert("model".to_owned(), Value::String(model.clone()));
        let Ok(payload) = ProtocolPayload::json_object(GEMINI_PROTOCOL, map) else {
            return invalid_body();
        };
        Operation::Generate(GenerateRequest::from_protocol_payload(payload)
            .with_http_source(GEMINI_PROTOCOL, original))
    };
    let Ok(public_model) = PublicModelId::from_client_wire(model) else {
        return google_rpc_error(
            StatusCode::NOT_FOUND,
            "NOT_FOUND",
            "requested model identifier is invalid",
        );
    };
    let stream = matches!(action, GeminiNativeAction::StreamGenerateContent);
    let (client_ip, user_agent) = request_client_context(
        &parts.headers,
        connect_info.map(|Extension(ConnectInfo(addr))| addr),
    );
    let execution = state.openai().execution();
    let Ok(prepared) = execution.prepare_execution(client).await else {
        return google_rpc_error(
            StatusCode::SERVICE_UNAVAILABLE,
            "UNAVAILABLE",
            "gateway execution runtime is temporarily unavailable",
        );
    };
    let started = match execution
        .start_prepared(
            prepared,
            PreparedExecutionRequest {
                public_model,
                operation,
                metadata: ExecutionRequestMetadata {
                    client_os: crate::request_context::detect_client_os(&parts.headers),
                    protocol: GEMINI_PROTOCOL.to_owned(),
                    endpoint: format!(
                        "{}/models/{{model}}:{}",
                        if parts.uri.path().starts_with("/v1/") {
                            "/v1"
                        } else {
                            "/v1beta"
                        },
                        action.as_str(),
                    ),
                    transport: if stream {
                        ClientTransport::HttpSse
                    } else {
                        ClientTransport::HttpJson
                    },
                    stream,
                    client_ip,
                    user_agent,
                    request_host: crate::request_context::request_host(&parts.headers),
                    previous_response_id: None,
                },
            },
        )
        .await
    {
        Ok(session) => session,
        Err(err) => return gateway_error_response(&err),
    };

    if stream {
        deliver_sse_generate_content(started).await
    } else {
        deliver_json_generate_content(started).await
    }
}

fn gateway_error_response(error: &GatewayError) -> Response {
    let (status, rpc_status) = match error.kind() {
        GatewayErrorKind::ModelNotFound => (StatusCode::NOT_FOUND, "NOT_FOUND"),
        GatewayErrorKind::RateLimited => (StatusCode::TOO_MANY_REQUESTS, "RESOURCE_EXHAUSTED"),
        GatewayErrorKind::InvalidRequest | GatewayErrorKind::Unsupported => {
            (StatusCode::BAD_REQUEST, "INVALID_ARGUMENT")
        }
        GatewayErrorKind::AccountCapacityUnavailable
        | GatewayErrorKind::ProviderInfrastructureUnavailable
        | GatewayErrorKind::MiddlewareCapacityUnavailable => {
            (StatusCode::SERVICE_UNAVAILABLE, "UNAVAILABLE")
        }
        _ => (StatusCode::BAD_GATEWAY, "UNAVAILABLE"),
    };
    google_rpc_error(status, rpc_status, error.safe_message())
}

fn engine_error_response(error: &EngineError) -> Response {
    gateway_error_response(&gateway_error_from_engine(error))
}

fn encode_gemini_sse_wire(wire: ProtocolWireEvent) -> Option<Bytes> {
    if wire.protocol() != GEMINI_PROTOCOL {
        return None;
    }
    if let Some(raw) = wire.raw_sse_frame() {
        return Some(raw.clone());
    }
    let encoded = serde_json::to_string(wire.data()).ok()?;
    Some(Bytes::from(format!("data: {encoded}\n\n")))
}

async fn deliver_sse_generate_content(started: StartedExecution) -> Response {
    let request_id = started.request_id;
    let mut execution = PendingExecution::new(started.session);
    let mut initial_frames = VecDeque::new();
    let mut native = false;

    loop {
        let next = match execution.session_mut() {
            Some(session) => session.next_event().await,
            None => {
                return with_model_request_id(
                    google_rpc_error(
                        StatusCode::BAD_GATEWAY,
                        "UNAVAILABLE",
                        "execution session lost",
                    ),
                    &request_id,
                );
            }
        };
        match next {
            Ok(Some(coordinated)) => {
                for event in coordinated.into_provider_events() {
                    let (_, wire) = event.into_parts();
                    native |= wire.as_ref().is_some_and(|wire| {
                        wire.protocol() == GEMINI_PROTOCOL && wire.raw_sse_frame().is_some()
                    });
                    if let Some(wire) = wire
                        && let Some(frame) = encode_gemini_sse_wire(wire)
                    {
                        initial_frames.push_back(frame);
                    }
                }
                if !initial_frames.is_empty() {
                    break;
                }
            }
            Ok(None) => {
                let response = google_rpc_error(
                    StatusCode::BAD_GATEWAY,
                    "UNAVAILABLE",
                    "upstream stream ended before emitting any Gemini chunk",
                );
                let response = execution.record_response_status(response).await;
                execution.cancel_and_finalize().await;
                return with_model_request_id(response, &request_id);
            }
            Err(error) => {
                let response = engine_error_response(&error);
                let response = execution.record_response_status(response).await;
                execution.cancel_and_finalize().await;
                return with_model_request_id(response, &request_id);
            }
        }
    }

    let Some(session) = execution.session_mut() else {
        return with_model_request_id(
            google_rpc_error(
                StatusCode::BAD_GATEWAY,
                "UNAVAILABLE",
                "execution session lost",
            ),
            &request_id,
        );
    };
    if let Err(error) = session
        .commit_downstream(Some(StatusCode::OK.as_u16()))
        .await
    {
        let response = engine_error_response(&error);
        let response = execution.record_response_status(response).await;
        execution.cancel_and_finalize().await;
        return with_model_request_id(response, &request_id);
    }

    let body_stream = stream::try_unfold(
        GeminiSseState {
            execution,
            pending: initial_frames,
            native,
            finished: false,
        },
        next_gemini_sse_frame,
    );
    let mut response = Response::new(Body::from_stream(body_stream));
    *response.status_mut() = StatusCode::OK;
    let resp_headers = response.headers_mut();
    resp_headers.insert(
        header::CONTENT_TYPE,
        HeaderValue::from_static("text/event-stream; charset=utf-8"),
    );
    resp_headers.insert(
        header::CACHE_CONTROL,
        HeaderValue::from_static("no-cache, no-transform"),
    );
    resp_headers.insert("x-accel-buffering", HeaderValue::from_static("no"));
    with_model_request_id(response, &request_id)
}

struct GeminiSseState {
    execution: PendingExecution,
    pending: VecDeque<Bytes>,
    native: bool,
    finished: bool,
}

async fn next_gemini_sse_frame(
    mut state: GeminiSseState,
) -> Result<Option<(Bytes, GeminiSseState)>, std::convert::Infallible> {
    if let Some(frame) = state.pending.pop_front() {
        return Ok(Some((frame, state)));
    }
    if state.finished {
        return Ok(None);
    }

    loop {
        let Some(session) = state.execution.session_mut() else {
            state.finished = true;
            return Ok(None);
        };
        let next = tokio::select! {
            biased;
            res = session.next_event() => Some(res),
            () = tokio::time::sleep(SSE_KEEPALIVE_INTERVAL), if !state.native => None,
        };
        let Some(next) = next else {
            return Ok(Some((Bytes::from_static(SSE_KEEPALIVE_FRAME), state)));
        };
        match next {
            Ok(Some(coordinated)) => {
                for event in coordinated.into_provider_events() {
                    let (_, wire) = event.into_parts();
                    if let Some(wire) = wire
                        && let Some(frame) = encode_gemini_sse_wire(wire)
                    {
                        state.pending.push_back(frame);
                    }
                }
                if let Some(frame) = state.pending.pop_front() {
                    return Ok(Some((frame, state)));
                }
            }
            Ok(None) => {
                let finalized = state
                    .execution
                    .session_mut()
                    .is_some_and(|session| session.is_finalized());
                if finalized {
                    state.execution.disarm();
                } else {
                    state.execution.cancel_and_finalize().await;
                }
                state.finished = true;
                return Ok(None);
            }
            Err(error) => {
                state.execution.cancel_and_finalize().await;
                if state.native {
                    return Ok(None);
                }
                state.finished = true;
                let mapped = gateway_error_from_engine(&error);
                let frame = json!({
                    "error": {
                        "code": StatusCode::BAD_GATEWAY.as_u16(),
                        "message": mapped.safe_message(),
                        "status": "UNAVAILABLE",
                    }
                });
                return Ok(Some((Bytes::from(format!("data: {frame}\n\n")), state)));
            }
        }
    }
}

async fn deliver_json_generate_content(started: StartedExecution) -> Response {
    let request_id = started.request_id;
    let mut execution = PendingExecution::new(started.session);
    let Some(session) = execution.session_mut() else {
        return with_model_request_id(
            google_rpc_error(
                StatusCode::BAD_GATEWAY,
                "UNAVAILABLE",
                "execution session lost",
            ),
            &request_id,
        );
    };

    let events = match session.collect_uncommitted().await {
        Ok(events) => events,
        Err(error) => {
            let response = engine_error_response(&error);
            let response = execution.record_response_status(response).await;
            execution.cancel_and_finalize().await;
            return with_model_request_id(response, &request_id);
        }
    };

    let Some(body_bytes) = json_generate_content_body(events) else {
        let response = google_rpc_error(
            StatusCode::BAD_GATEWAY,
            "UNAVAILABLE",
            "upstream returned no valid Gemini response payload",
        );
        let response = execution.record_response_status(response).await;
        execution.cancel_and_finalize().await;
        return with_model_request_id(response, &request_id);
    };

    if let Err(error) = session
        .commit_downstream(Some(StatusCode::OK.as_u16()))
        .await
    {
        let response = engine_error_response(&error);
        let response = execution.record_response_status(response).await;
        execution.cancel_and_finalize().await;
        return with_model_request_id(response, &request_id);
    }
    if !session.is_finalized() {
        let response = google_rpc_error(
            StatusCode::BAD_GATEWAY,
            "UNAVAILABLE",
            "execution did not finalize cleanly",
        );
        let response = execution.record_response_status(response).await;
        execution.cancel_and_finalize().await;
        return with_model_request_id(response, &request_id);
    }
    execution.disarm();

    let content_len = body_bytes.len();
    let mut response = Response::new(Body::from(body_bytes));
    *response.status_mut() = StatusCode::OK;
    response.headers_mut().insert(
        header::CONTENT_TYPE,
        HeaderValue::from_static("application/json"),
    );
    if let Ok(len) = HeaderValue::from_str(&content_len.to_string()) {
        response.headers_mut().insert(header::CONTENT_LENGTH, len);
    }
    with_model_request_id(response, &request_id)
}

fn json_generate_content_body(events: Vec<ProviderEvent>) -> Option<Bytes> {
    if let Some(body) = events
        .iter()
        .filter_map(ProviderEvent::wire_event)
        .filter(|wire| wire.protocol() == GEMINI_PROTOCOL)
        .find_map(ProtocolWireEvent::raw_json_body)
    {
        return Some(body.clone());
    }
    serde_json::to_vec(&merge_gemini_chunks(events)?)
        .ok()
        .map(Bytes::from)
}

/// Aggregate streamed Gemini chunks into one canonical `GenerateContentResponse`.
fn merge_gemini_chunks(events: Vec<ProviderEvent>) -> Option<Value> {
    let mut response = None;
    let mut candidates = std::collections::BTreeMap::<u64, Map<String, Value>>::new();
    let mut saw_candidates = false;
    for event in events {
        let (_, wire) = event.into_parts();
        let Some(wire) = wire.filter(|w| w.protocol() == GEMINI_PROTOCOL) else {
            continue;
        };
        let Some(obj) = wire.data().as_object() else {
            continue;
        };
        let result = response.get_or_insert_with(Map::new);
        for key in ["responseId", "modelVersion", "promptFeedback", "createTime"] {
            if let Some(value) = obj.get(key) {
                result.insert(key.to_owned(), value.clone());
            }
        }
        if let Some(usage) = obj.get("usageMetadata").and_then(Value::as_object) {
            let total = result
                .entry("usageMetadata")
                .or_insert_with(|| Value::Object(Map::new()))
                .as_object_mut()?;
            total.extend(usage.clone());
        }
        let Some(chunk_candidates) = obj.get("candidates").and_then(Value::as_array) else {
            continue;
        };
        saw_candidates = true;
        for (pos, chunk) in chunk_candidates.iter().enumerate() {
            let chunk = chunk.as_object()?;
            let index = chunk
                .get("index")
                .map(Value::as_u64)
                .unwrap_or(Some(pos as u64))?;
            let candidate = candidates.entry(index).or_default();
            candidate.insert("index".into(), json!(index));
            for (key, value) in chunk {
                if key != "content" {
                    candidate.insert(key.clone(), value.clone());
                    continue;
                }
                let value = value.as_object()?;
                let content = candidate
                    .entry("content")
                    .or_insert_with(|| json!({"parts":[]}))
                    .as_object_mut()?;
                for (key, value) in value {
                    if key == "parts" {
                        let parts = content.get_mut("parts")?.as_array_mut()?;
                        for part in value.as_array()? {
                            append_gemini_part(parts, part);
                        }
                    } else {
                        content.insert(key.clone(), value.clone());
                    }
                }
            }
        }
    }
    let mut response = response?;
    if saw_candidates {
        response.insert(
            "candidates".to_owned(),
            Value::Array(candidates.into_values().map(Value::Object).collect()),
        );
    }
    Some(Value::Object(response))
}

fn append_gemini_part(parts: &mut Vec<Value>, incoming: &Value) {
    let Some(obj) = incoming.as_object() else {
        parts.push(incoming.clone());
        return;
    };
    let is_plain_text = obj.get("text").and_then(Value::as_str).is_some()
        && obj.get("functionCall").is_none()
        && obj.get("inlineData").is_none()
        && obj.get("thoughtSignature").is_none();
    if is_plain_text {
        let incoming_thought = obj.get("thought").and_then(Value::as_bool).unwrap_or(false);
        let incoming_text = obj.get("text").and_then(Value::as_str).unwrap_or_default();
        if let Some(last) = parts.last_mut().and_then(Value::as_object_mut) {
            let last_is_plain_text = last.get("text").and_then(Value::as_str).is_some()
                && last.get("functionCall").is_none()
                && last.get("inlineData").is_none()
                && last.get("thoughtSignature").is_none();
            let last_thought = last
                .get("thought")
                .and_then(Value::as_bool)
                .unwrap_or(false);
            if last_is_plain_text && last_thought == incoming_thought {
                if let Some(existing) = last.get("text").and_then(Value::as_str).map(str::to_owned)
                {
                    last.insert("text".to_owned(), Value::String(existing + incoming_text));
                }
                return;
            }
        }
    }
    parts.push(incoming.clone());
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn auth_infrastructure_failure_has_distinct_rpc_status() {
        for (error, status, rpc_status) in [
            (
                ClientApiKeyAuthError::RuntimeUnavailable,
                StatusCode::SERVICE_UNAVAILABLE,
                "UNAVAILABLE",
            ),
            (
                ClientApiKeyAuthError::InvalidKey,
                StatusCode::UNAUTHORIZED,
                "UNAUTHENTICATED",
            ),
        ] {
            let response = client_auth_error(error);
            assert_eq!(response.status(), status);
            let body = axum::body::to_bytes(response.into_body(), 1024)
                .await
                .unwrap();
            let document: Value = serde_json::from_slice(&body).unwrap();
            assert_eq!(document["error"]["status"], rpc_status);
        }
    }

    #[test]
    fn catalog_labels_keep_group_alias_targets_private() {
        let profile = PublicModelProfile::new(
            PublicModelId::new("test-model").unwrap(),
            ovload_core::routing::ModelPresentation::new(Some("Test Model".into()), None),
        );
        assert_eq!(
            catalog_display_label(&profile, Some("test-model")),
            Some(("test-model".into(), "Test Model".into()))
        );
        assert_eq!(catalog_display_label(&profile, Some("private-model")), None);
        assert_eq!(catalog_display_label(&profile, None), None);
    }

    fn wire_event(payload: Value) -> ProviderEvent {
        ProviderEvent::wire(ProtocolWireEvent::json(GEMINI_PROTOCOL, None, payload).unwrap())
    }

    #[test]
    fn native_gemini_json_and_sse_bypass_aggregation() {
        let raw = Bytes::from_static(b"{ \"candidates\" : [], \"future\" : true }\n");
        let wire = ProtocolWireEvent::raw_json(GEMINI_PROTOCOL, raw.clone()).unwrap();
        assert_eq!(
            json_generate_content_body(vec![ProviderEvent::wire(wire)]),
            Some(raw)
        );

        let raw = Bytes::from_static(b"event: future\r\ndata: { \"future\": true }\r\n\r\n");
        let wire = ProtocolWireEvent::raw_sse(GEMINI_PROTOCOL, raw.clone()).unwrap();
        assert_eq!(encode_gemini_sse_wire(wire), Some(raw));
    }

    #[test]
    fn merge_gemini_chunks_combines_text_separates_thought_and_preserves_tools() {
        let events = vec![
            wire_event(json!({
                "responseId": "resp_1",
                "modelVersion": "gemini-2.5-pro",
                "usageMetadata": { "cachedContentTokenCount": 3 },
                "candidates": [{
                    "content": {
                        "role": "model",
                        "parts": [
                            { "thought": true, "text": "step 1 " },
                            { "thought": true, "text": "step 2" }
                        ]
                    }
                }]
            })),
            wire_event(json!({
                "candidates": [{
                    "content": {
                        "role": "model",
                        "parts": [
                            { "text": "Hello " },
                            { "text": "world!" }
                        ]
                    }
                }]
            })),
            wire_event(json!({
                "candidates": [{
                    "finishReason": "STOP",
                    "content": {
                        "role": "model",
                        "parts": [
                            { "functionCall": { "name": "lookup", "args": { "q": "test" } }, "thoughtSignature": "sig_1" }
                        ]
                    }
                }],
                "usageMetadata": {
                    "promptTokenCount": 12,
                    "candidatesTokenCount": 8,
                    "totalTokenCount": 20
                }
            })),
        ];

        let merged = merge_gemini_chunks(events).expect("merged payload");
        assert_eq!(merged["responseId"], "resp_1");
        assert_eq!(merged["modelVersion"], "gemini-2.5-pro");
        assert_eq!(merged["candidates"][0]["finishReason"], "STOP");
        assert_eq!(merged["usageMetadata"]["totalTokenCount"], 20);
        assert_eq!(merged["usageMetadata"]["cachedContentTokenCount"], 3);
        let parts = merged["candidates"][0]["content"]["parts"]
            .as_array()
            .unwrap();
        assert_eq!(parts.len(), 3);
        assert_eq!(parts[0]["thought"], true);
        assert_eq!(parts[0]["text"], "step 1 step 2");
        assert_eq!(parts[1]["text"], "Hello world!");
        assert_eq!(parts[2]["functionCall"]["name"], "lookup");
        assert_eq!(parts[2]["thoughtSignature"], "sig_1");
    }

    #[test]
    fn merge_preserves_candidate_indices_and_prompt_feedback() {
        let merged = merge_gemini_chunks(vec![
            wire_event(json!({"candidates":[{"index":1,"content":{"parts":[{"text":"b"}]}},{"index":0,"content":{"parts":[{"text":"a"}]}}]})),
            wire_event(json!({"candidates":[{"index":1,"content":{"parts":[{"text":"c"}]}}]}))
        ]).unwrap();
        assert_eq!(merged["candidates"][0]["content"]["parts"][0]["text"], "a");
        assert_eq!(merged["candidates"][1]["content"]["parts"][0]["text"], "bc");
        let feedback = json!({"promptFeedback":{"blockReason":"SAFETY"}});
        assert_eq!(
            merge_gemini_chunks(vec![wire_event(feedback.clone())]),
            Some(feedback)
        );
    }

    #[test]
    fn merge_gemini_chunks_returns_none_without_gemini_wire_frames() {
        assert!(merge_gemini_chunks(Vec::new()).is_none());
    }
}
