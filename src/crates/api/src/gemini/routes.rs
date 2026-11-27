//! Native Gemini `/v1beta/models` HTTP/SSE adapter with full downstream delivery commitment,
//! streaming keepalive, and canonical non-streaming chunk aggregation.

use std::collections::VecDeque;
use std::net::SocketAddr;
use std::time::Duration;

use axum::Router;
use axum::body::{Body, Bytes};
use axum::extract::{ConnectInfo, DefaultBodyLimit, Extension, Path, State};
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
use ovload_core::operation::{GenerateRequest, Operation, ProtocolPayload};
use ovload_core::routing::PublicModelId;
use ovload_protocol::gemini::{
    GeminiNativeAction, codec::decode_native_request, parse_native_model_action,
};
use serde_json::{Map, Value, json};

use crate::ApiState;
use crate::openai::{
    error::gateway_error_from_engine, middleware::PendingExecution, with_model_request_id,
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
        .route("/v1beta/models", get(list_models))
        .route(
            "/v1beta/models/{*model_action}",
            post(handle_model_action).layer(DefaultBodyLimit::disable()),
        )
}

async fn authenticate_gemini_client(
    state: &ApiState,
    headers: &HeaderMap,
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
        });
    let Some(raw_auth) = auth_header else {
        return Err(google_rpc_error(
            StatusCode::UNAUTHORIZED,
            "UNAUTHENTICATED",
            "missing Authorization Bearer or x-goog-api-key header",
        ));
    };
    let Ok(auth_req) = ClientAuthenticationRequest::new(raw_auth) else {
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
        .map_err(|_| {
            google_rpc_error(
                StatusCode::UNAUTHORIZED,
                "UNAUTHENTICATED",
                "invalid or disabled client API key",
            )
        })
}

async fn list_models(State(state): State<ApiState>, headers: HeaderMap) -> Response {
    let client = match authenticate_gemini_client(&state, &headers).await {
        Ok(client) => client,
        Err(response) => return response,
    };
    let models = state
        .openai()
        .public_models(&client)
        .into_iter()
        .map(|model| {
            let id = model.as_str();
            json!({
                "name": format!("models/{id}"),
                "baseModelId": id,
                "displayName": id,
                "supportedGenerationMethods": ["generateContent", "streamGenerateContent"],
            })
        })
        .collect::<Vec<_>>();
    (StatusCode::OK, axum::Json(json!({ "models": models }))).into_response()
}

async fn handle_model_action(
    State(state): State<ApiState>,
    connect_info: Option<Extension<ConnectInfo<SocketAddr>>>,
    Path(model_action): Path<String>,
    headers: HeaderMap,
    body: Bytes,
) -> Response {
    let client = match authenticate_gemini_client(&state, &headers).await {
        Ok(client) => client,
        Err(response) => return response,
    };
    if body.len() > MAX_GEMINI_BODY_BYTES {
        return google_rpc_error(
            StatusCode::PAYLOAD_TOO_LARGE,
            "INVALID_ARGUMENT",
            "Request body exceeds 32 MiB limit",
        );
    }

    let Ok((model, action)) = parse_native_model_action(&model_action) else {
        return google_rpc_error(
            StatusCode::BAD_REQUEST,
            "INVALID_ARGUMENT",
            "expected /v1beta/models/{model}:generateContent or :streamGenerateContent",
        );
    };
    let Ok(decoded) = decode_native_request(&model, &body) else {
        return google_rpc_error(
            StatusCode::BAD_REQUEST,
            "INVALID_ARGUMENT",
            "invalid GenerateContent JSON request body",
        );
    };
    let Ok(public_model) = PublicModelId::from_client_wire(model) else {
        return google_rpc_error(
            StatusCode::NOT_FOUND,
            "NOT_FOUND",
            "requested model identifier is invalid",
        );
    };
    let Ok(Value::Object(map)) = serde_json::to_value(&decoded) else {
        return google_rpc_error(
            StatusCode::BAD_REQUEST,
            "INVALID_ARGUMENT",
            "failed to encode GenerateContent payload",
        );
    };
    let Ok(payload) = ProtocolPayload::json_object(GEMINI_PROTOCOL, map) else {
        return google_rpc_error(
            StatusCode::BAD_REQUEST,
            "INVALID_ARGUMENT",
            "invalid protocol payload",
        );
    };

    let stream = matches!(action, GeminiNativeAction::StreamGenerateContent);
    let (client_ip, user_agent) = request_client_context(
        &headers,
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
                operation: Operation::Generate(GenerateRequest::from_protocol_payload(payload)),
                metadata: ExecutionRequestMetadata {
                    protocol: GEMINI_PROTOCOL.to_owned(),
                    endpoint: if stream {
                        "/v1beta/models/{model}:streamGenerateContent".to_owned()
                    } else {
                        "/v1beta/models/{model}:generateContent".to_owned()
                    },
                    transport: if stream {
                        ClientTransport::HttpSse
                    } else {
                        ClientTransport::HttpJson
                    },
                    stream,
                    client_ip,
                    user_agent,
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
    let encoded = serde_json::to_string(wire.data()).ok()?;
    Some(Bytes::from(format!("data: {encoded}\n\n")))
}

async fn deliver_sse_generate_content(started: StartedExecution) -> Response {
    let request_id = started.request_id;
    let mut execution = PendingExecution::new(started.session);
    let mut initial_frames = VecDeque::new();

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
    if let Err(error) = session.commit_downstream(Some(StatusCode::OK.as_u16())).await {
        let response = engine_error_response(&error);
        let response = execution.record_response_status(response).await;
        execution.cancel_and_finalize().await;
        return with_model_request_id(response, &request_id);
    }

    let body_stream = stream::try_unfold(
        GeminiSseState {
            execution,
            pending: initial_frames,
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
            () = tokio::time::sleep(SSE_KEEPALIVE_INTERVAL) => None,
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
                state.finished = true;
                let mapped = gateway_error_from_engine(&error);
                let frame = json!({
                    "error": {
                        "code": StatusCode::BAD_GATEWAY.as_u16(),
                        "message": mapped.safe_message(),
                        "status": "UNAVAILABLE",
                    }
                });
                return Ok(Some((
                    Bytes::from(format!("data: {frame}\n\n")),
                    state,
                )));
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

    let Some(merged) = merge_gemini_chunks(events) else {
        let response = google_rpc_error(
            StatusCode::BAD_GATEWAY,
            "UNAVAILABLE",
            "upstream returned no valid Gemini response payload",
        );
        let response = execution.record_response_status(response).await;
        execution.cancel_and_finalize().await;
        return with_model_request_id(response, &request_id);
    };

    if let Err(error) = session.commit_downstream(Some(StatusCode::OK.as_u16())).await {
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

    let Ok(body_bytes) = serde_json::to_vec(&merged) else {
        return with_model_request_id(
            google_rpc_error(
                StatusCode::INTERNAL_SERVER_ERROR,
                "INTERNAL",
                "failed to serialize Gemini response",
            ),
            &request_id,
        );
    };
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

/// Aggregate streamed Gemini chunks into one canonical `GenerateContentResponse`.
fn merge_gemini_chunks(events: Vec<ProviderEvent>) -> Option<Value> {
    let mut saw_chunk = false;
    let mut parts: Vec<Value> = Vec::new();
    let mut role = "model".to_owned();
    let mut finish_reason: Option<Value> = None;
    let mut safety_ratings: Option<Value> = None;
    let mut grounding_metadata: Option<Value> = None;
    let mut citation_metadata: Option<Value> = None;
    let mut usage_metadata: Option<Value> = None;
    let mut model_version: Option<Value> = None;
    let mut response_id: Option<Value> = None;

    for event in events {
        let (_, wire) = event.into_parts();
        let Some(wire) = wire.filter(|w| w.protocol() == GEMINI_PROTOCOL) else {
            continue;
        };
        let Some(obj) = wire.data().as_object() else {
            continue;
        };
        saw_chunk = true;
        if let Some(usage) = obj.get("usageMetadata") {
            usage_metadata = Some(usage.clone());
        }
        if let Some(version) = obj.get("modelVersion") {
            model_version = Some(version.clone());
        }
        if let Some(id) = obj.get("responseId") {
            response_id = Some(id.clone());
        }
        if let Some(candidate) = obj
            .get("candidates")
            .and_then(Value::as_array)
            .and_then(|arr| arr.first())
            .and_then(Value::as_object)
        {
            if let Some(reason) = candidate.get("finishReason") {
                finish_reason = Some(reason.clone());
            }
            if let Some(ratings) = candidate.get("safetyRatings") {
                safety_ratings = Some(ratings.clone());
            }
            if let Some(grounding) = candidate.get("groundingMetadata") {
                grounding_metadata = Some(grounding.clone());
            }
            if let Some(citation) = candidate.get("citationMetadata") {
                citation_metadata = Some(citation.clone());
            }
            if let Some(content) = candidate.get("content").and_then(Value::as_object) {
                if let Some(r) = content.get("role").and_then(Value::as_str) {
                    role = r.to_owned();
                }
                if let Some(chunk_parts) = content.get("parts").and_then(Value::as_array) {
                    for part in chunk_parts {
                        append_gemini_part(&mut parts, part);
                    }
                }
            }
        }
    }

    if !saw_chunk {
        return None;
    }

    let mut candidate = Map::new();
    candidate.insert(
        "content".to_owned(),
        json!({ "role": role, "parts": parts }),
    );
    candidate.insert("index".to_owned(), json!(0));
    if let Some(reason) = finish_reason {
        candidate.insert("finishReason".to_owned(), reason);
    }
    if let Some(ratings) = safety_ratings {
        candidate.insert("safetyRatings".to_owned(), ratings);
    }
    if let Some(grounding) = grounding_metadata {
        candidate.insert("groundingMetadata".to_owned(), grounding);
    }
    if let Some(citation) = citation_metadata {
        candidate.insert("citationMetadata".to_owned(), citation);
    }

    let mut response = Map::new();
    response.insert(
        "candidates".to_owned(),
        Value::Array(vec![Value::Object(candidate)]),
    );
    if let Some(usage) = usage_metadata {
        response.insert("usageMetadata".to_owned(), usage);
    }
    if let Some(version) = model_version {
        response.insert("modelVersion".to_owned(), version);
    }
    if let Some(id) = response_id {
        response.insert("responseId".to_owned(), id);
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
        && obj.get("thoughtSignature").is_none()
        && obj.get("thought_signature").is_none();
    if is_plain_text {
        let incoming_thought = obj.get("thought").and_then(Value::as_bool).unwrap_or(false);
        let incoming_text = obj.get("text").and_then(Value::as_str).unwrap_or_default();
        if let Some(last) = parts.last_mut().and_then(Value::as_object_mut) {
            let last_is_plain_text = last.get("text").and_then(Value::as_str).is_some()
                && last.get("functionCall").is_none()
                && last.get("inlineData").is_none()
                && last.get("thoughtSignature").is_none()
                && last.get("thought_signature").is_none();
            let last_thought = last.get("thought").and_then(Value::as_bool).unwrap_or(false);
            if last_is_plain_text && last_thought == incoming_thought {
                if let Some(existing) = last.get("text").and_then(Value::as_str).map(str::to_owned) {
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

    fn wire_event(payload: Value) -> ProviderEvent {
        ProviderEvent::wire(ProtocolWireEvent::json(GEMINI_PROTOCOL, None, payload).unwrap())
    }

    #[test]
    fn merge_gemini_chunks_combines_text_separates_thought_and_preserves_tools() {
        let events = vec![
            wire_event(json!({
                "responseId": "resp_1",
                "modelVersion": "gemini-2.5-pro",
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
    fn merge_gemini_chunks_returns_none_without_gemini_wire_frames() {
        assert!(merge_gemini_chunks(Vec::new()).is_none());
    }
}
