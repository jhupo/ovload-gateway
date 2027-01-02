//! Native Anthropic Messages and token-count HTTP/SSE routes.

use std::collections::VecDeque;
use std::net::SocketAddr;
use std::time::Duration;

use axum::{
    Router,
    body::{Body, Bytes},
    extract::{ConnectInfo, DefaultBodyLimit, Extension, State},
    http::{
        HeaderMap, HeaderValue, StatusCode,
        header::{AUTHORIZATION, CACHE_CONTROL, CONTENT_LENGTH, CONTENT_TYPE},
    },
    response::Response,
    routing::post,
};
use futures::stream;
use ovload_core::{
    engine::authentication::ClientAuthenticationRequest,
    engine::execution::{
        AuthenticatedClient, ClientTransport, ExecutionRequestMetadata, PreparedExecutionRequest,
        StartedExecution,
    },
    event::{ProtocolWireEvent, ProviderEvent},
    operation::{GenerateRequest, Operation, ProtocolPayload, RawJsonPayload, TokenCountRequest},
    routing::PublicModelId,
};
use ovload_protocol::claude::{
    ANTHROPIC_BETA_HEADER, ProtocolClaudeError,
    codec::{MAX_MESSAGES_BODY_BYTES, validate_count_tokens_request, validate_messages_request},
};
use serde_json::{Map, Value};

use crate::{
    ApiState,
    openai::{
        auth::ClientApiKeyAuthError, middleware::PendingExecution, service::OpenAiService,
        with_model_request_id,
    },
    request_context::request_client_context,
};

use super::error_response::{
    anthropic_error, client_auth_error, engine_error, gateway_error, sse_error_frame,
};

const CLAUDE_PROTOCOL: &str = "claude";
const SSE_PING_FRAME: &[u8] = b"event: ping\ndata: {\"type\":\"ping\"}\n\n";
const SSE_PING_INTERVAL: Duration = Duration::from_secs(15);

pub(crate) fn router() -> Router<ApiState> {
    Router::new()
        .route(
            "/v1/messages",
            post(create_message).layer(DefaultBodyLimit::disable()),
        )
        .route(
            "/messages",
            post(create_message).layer(DefaultBodyLimit::disable()),
        )
        .route(
            "/v1/messages/count_tokens",
            post(count_tokens).layer(DefaultBodyLimit::disable()),
        )
        .route(
            "/messages/count_tokens",
            post(count_tokens).layer(DefaultBodyLimit::disable()),
        )
}

async fn create_message(
    State(state): State<ApiState>,
    connect_info: Option<Extension<ConnectInfo<SocketAddr>>>,
    headers: HeaderMap,
    body: Bytes,
) -> Response {
    let service = state.openai();
    let client = match authenticate_claude_client(service, &headers).await {
        Ok(client) => client,
        Err(error) => return client_auth_error(error),
    };
    if body.len() > MAX_MESSAGES_BODY_BYTES {
        return anthropic_error(
            StatusCode::PAYLOAD_TOO_LARGE,
            "request_too_large",
            "Request body exceeds 32 MiB limit",
        );
    }
    let map: Map<String, Value> = match serde_json::from_slice(&body) {
        Ok(map) => map,
        Err(_) => {
            return anthropic_error(
                StatusCode::BAD_REQUEST,
                "invalid_request_error",
                "Request body must be a JSON object",
            );
        }
    };
    if let Err(err) = validate_messages_request(&map) {
        return protocol_validation_error(&err);
    }

    let public_model_raw = map
        .get("model")
        .and_then(Value::as_str)
        .unwrap_or_default()
        .to_owned();
    let Ok(public_model) = PublicModelId::from_client_wire(public_model_raw) else {
        return anthropic_error(
            StatusCode::BAD_REQUEST,
            "invalid_request_error",
            "Invalid model identifier",
        );
    };
    let stream = map.get("stream").and_then(Value::as_bool).unwrap_or(false);

    let payload = match ProtocolPayload::json_object(CLAUDE_PROTOCOL, map) {
        Ok(payload) => payload.with_context(beta_context(&headers)),
        Err(_) => {
            return anthropic_error(
                StatusCode::BAD_REQUEST,
                "invalid_request_error",
                "Invalid Claude messages payload",
            );
        }
    };
    let operation = Operation::Generate(GenerateRequest::from_protocol_payload(payload));
    let (client_ip, user_agent) = request_client_context(
        &headers,
        connect_info.map(|Extension(ConnectInfo(addr))| addr),
    );

    let execution = service.execution();
    let prepared = match execution.prepare_execution(client).await {
        Ok(prepared) => prepared,
        Err(error) => return gateway_error(&error),
    };
    let started = match execution
        .start_prepared(
            prepared,
            PreparedExecutionRequest {
                public_model,
                operation,
                metadata: ExecutionRequestMetadata {
                    client_os: crate::request_context::detect_client_os(&headers),
                    protocol: CLAUDE_PROTOCOL.to_owned(),
                    endpoint: "/v1/messages".to_owned(),
                    transport: if stream {
                        ClientTransport::HttpSse
                    } else {
                        ClientTransport::HttpJson
                    },
                    stream,
                    client_ip,
                    user_agent,
                    request_host: crate::request_context::request_host(&headers),
                    previous_response_id: None,
                },
            },
        )
        .await
    {
        Ok(started) => started,
        Err(error) => return gateway_error(&error),
    };

    if stream {
        deliver_sse_messages(started).await
    } else {
        deliver_json_response(started).await
    }
}

async fn count_tokens(
    State(state): State<ApiState>,
    connect_info: Option<Extension<ConnectInfo<SocketAddr>>>,
    headers: HeaderMap,
    body: Bytes,
) -> Response {
    let service = state.openai();
    let client = match authenticate_claude_client(service, &headers).await {
        Ok(client) => client,
        Err(error) => return client_auth_error(error),
    };
    if body.len() > MAX_MESSAGES_BODY_BYTES {
        return anthropic_error(
            StatusCode::PAYLOAD_TOO_LARGE,
            "request_too_large",
            "Request body exceeds 32 MiB limit",
        );
    }
    let map: Map<String, Value> = match serde_json::from_slice(&body) {
        Ok(map) => map,
        Err(_) => {
            return anthropic_error(
                StatusCode::BAD_REQUEST,
                "invalid_request_error",
                "Request body must be a JSON object",
            );
        }
    };
    if let Err(err) = validate_count_tokens_request(&map) {
        return protocol_validation_error(&err);
    }

    let public_model_raw = map
        .get("model")
        .and_then(Value::as_str)
        .unwrap_or_default()
        .to_owned();
    let Ok(public_model) = PublicModelId::from_client_wire(public_model_raw) else {
        return anthropic_error(
            StatusCode::BAD_REQUEST,
            "invalid_request_error",
            "Invalid model identifier",
        );
    };
    let payload = match RawJsonPayload::new(CLAUDE_PROTOCOL, body) {
        Ok(payload) => payload.with_context(beta_context(&headers)),
        Err(_) => {
            return anthropic_error(
                StatusCode::BAD_REQUEST,
                "invalid_request_error",
                "Invalid count_tokens payload",
            );
        }
    };
    let operation = Operation::CountTokens(TokenCountRequest::from_raw_json(payload));
    let (client_ip, user_agent) = request_client_context(
        &headers,
        connect_info.map(|Extension(ConnectInfo(addr))| addr),
    );

    let execution = service.execution();
    let prepared = match execution.prepare_execution(client).await {
        Ok(prepared) => prepared,
        Err(error) => return gateway_error(&error),
    };
    let started = match execution
        .start_prepared(
            prepared,
            PreparedExecutionRequest {
                public_model,
                operation,
                metadata: ExecutionRequestMetadata {
                    client_os: crate::request_context::detect_client_os(&headers),
                    protocol: CLAUDE_PROTOCOL.to_owned(),
                    endpoint: "/v1/messages/count_tokens".to_owned(),
                    transport: ClientTransport::HttpJson,
                    stream: false,
                    client_ip,
                    user_agent,
                    request_host: crate::request_context::request_host(&headers),
                    previous_response_id: None,
                },
            },
        )
        .await
    {
        Ok(started) => started,
        Err(error) => return gateway_error(&error),
    };

    deliver_json_response(started).await
}

fn beta_context(headers: &HeaderMap) -> Map<String, Value> {
    let values = headers.get_all(ANTHROPIC_BETA_HEADER);
    let betas = values
        .iter()
        .filter_map(|value| value.to_str().ok())
        .collect::<Vec<_>>();
    if betas.is_empty() {
        return Map::new();
    }
    Map::from_iter([(
        ANTHROPIC_BETA_HEADER.to_owned(),
        Value::String(betas.join(",")),
    )])
}

async fn authenticate_claude_client(
    service: &OpenAiService,
    headers: &HeaderMap,
) -> Result<AuthenticatedClient, ClientApiKeyAuthError> {
    let raw_auth = if let Some(api_key) = headers.get("x-api-key") {
        let key = api_key
            .to_str()
            .map(str::trim)
            .ok()
            .filter(|s| !s.is_empty())
            .ok_or(ClientApiKeyAuthError::MalformedAuthorization)?;
        format!("Bearer {key}")
    } else if let Some(auth) = headers.get(AUTHORIZATION) {
        auth.to_str()
            .map_err(|_| ClientApiKeyAuthError::MalformedAuthorization)?
            .to_owned()
    } else {
        return Err(ClientApiKeyAuthError::MissingAuthorization);
    };

    let request = ClientAuthenticationRequest::new(raw_auth)
        .map_err(|_| ClientApiKeyAuthError::MalformedAuthorization)?;
    let request = request.with_request_context(
        crate::middleware::current().and_then(|context| context.extensions.shared_request()),
    );
    let request = match crate::middleware::current_settings() {
        Some(settings) => request.with_settings(settings),
        None => request,
    };
    service.authenticate(request).await
}

fn protocol_validation_error(err: &ProtocolClaudeError) -> Response {
    match err {
        ProtocolClaudeError::PayloadTooLarge { .. } => anthropic_error(
            StatusCode::PAYLOAD_TOO_LARGE,
            "request_too_large",
            &err.to_string(),
        ),
        _ => anthropic_error(
            StatusCode::BAD_REQUEST,
            "invalid_request_error",
            &err.to_string(),
        ),
    }
}

async fn deliver_json_response(started: StartedExecution) -> Response {
    let request_id = started.request_id;
    let mut execution = PendingExecution::new(started.session);
    let Some(session) = execution.session_mut() else {
        return with_model_request_id(
            anthropic_error(
                StatusCode::BAD_GATEWAY,
                "api_error",
                "Execution session lost",
            ),
            &request_id,
        );
    };

    let events = match session.collect_uncommitted().await {
        Ok(events) => events,
        Err(error) => {
            let response = engine_error(&error);
            let response = execution.record_response_status(response).await;
            execution.cancel_and_finalize().await;
            return with_model_request_id(response, &request_id);
        }
    };

    let Some(body_bytes) = extract_json_wire_body(events) else {
        let response = anthropic_error(
            StatusCode::BAD_GATEWAY,
            "api_error",
            "Upstream returned invalid Claude JSON payload",
        );
        let response = execution.record_response_status(response).await;
        execution.cancel_and_finalize().await;
        return with_model_request_id(response, &request_id);
    };

    if let Err(error) = session
        .commit_downstream(Some(StatusCode::OK.as_u16()))
        .await
    {
        let response = engine_error(&error);
        let response = execution.record_response_status(response).await;
        execution.cancel_and_finalize().await;
        return with_model_request_id(response, &request_id);
    }
    if !session.is_finalized() {
        let response = anthropic_error(
            StatusCode::BAD_GATEWAY,
            "api_error",
            "Execution did not finalize cleanly",
        );
        let response = execution.record_response_status(response).await;
        execution.cancel_and_finalize().await;
        return with_model_request_id(response, &request_id);
    }
    execution.disarm();

    let content_len = body_bytes.len();
    let mut response = Response::new(Body::from(body_bytes));
    *response.status_mut() = StatusCode::OK;
    response
        .headers_mut()
        .insert(CONTENT_TYPE, HeaderValue::from_static("application/json"));
    if let Ok(len) = HeaderValue::from_str(&content_len.to_string()) {
        response.headers_mut().insert(CONTENT_LENGTH, len);
    }
    with_model_request_id(response, &request_id)
}

fn extract_json_wire_body(events: Vec<ProviderEvent>) -> Option<Bytes> {
    let mut found: Option<Bytes> = None;
    for event in events {
        let (_, wire) = event.into_parts();
        let Some(wire) = wire.filter(|w| w.protocol() == CLAUDE_PROTOCOL) else {
            continue;
        };
        if let Some(raw) = wire.clone().into_raw_json_body() {
            found = Some(raw);
        } else if let Ok(bytes) = serde_json::to_vec(&wire.into_data()) {
            found = Some(Bytes::from(bytes));
        }
    }
    found
}

fn encode_claude_sse_wire(wire: ProtocolWireEvent) -> Option<Bytes> {
    if wire.protocol() != CLAUDE_PROTOCOL {
        return None;
    }
    if let Some(raw) = wire.raw_sse_frame() {
        return Some(raw.clone());
    }
    let event_type = wire
        .event_type()
        .map(str::to_owned)
        .unwrap_or_else(|| "message".to_owned());
    let data = serde_json::to_string(&wire.into_data()).ok()?;
    Some(Bytes::from(format!(
        "event: {event_type}\ndata: {data}\n\n"
    )))
}

#[cfg(test)]
#[test]
fn native_claude_delivery_keeps_json_and_unknown_sse_bytes() {
    let raw = Bytes::from_static(b"{ \"type\": \"message\", \"future\": true }\n");
    let wire = ProtocolWireEvent::raw_json(CLAUDE_PROTOCOL, raw.clone()).unwrap();
    assert_eq!(
        extract_json_wire_body(vec![ProviderEvent::wire(wire)]),
        Some(raw)
    );

    let raw = Bytes::from_static(b"event: future\r\ndata: { \"future\": true }\r\n\r\n");
    let wire = ProtocolWireEvent::raw_sse(CLAUDE_PROTOCOL, raw.clone()).unwrap();
    assert_eq!(encode_claude_sse_wire(wire), Some(raw));
}

async fn deliver_sse_messages(started: StartedExecution) -> Response {
    let request_id = started.request_id;
    let mut execution = PendingExecution::new(started.session);
    let mut initial_frames = VecDeque::new();
    let mut native = false;
    let mut error_sent = false;

    loop {
        let next = match execution.session_mut() {
            Some(session) => session.next_event().await,
            None => {
                return with_model_request_id(
                    anthropic_error(
                        StatusCode::BAD_GATEWAY,
                        "api_error",
                        "Execution session lost",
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
                        wire.protocol() == CLAUDE_PROTOCOL && wire.raw_sse_frame().is_some()
                    });
                    if let Some(wire) = wire
                        && let Some(frame) = encode_claude_sse_wire(wire)
                    {
                        error_sent |= is_sse_error_frame(&frame);
                        initial_frames.push_back(frame);
                    }
                }
                if !initial_frames.is_empty() {
                    break;
                }
            }
            Ok(None) => {
                let response = anthropic_error(
                    StatusCode::BAD_GATEWAY,
                    "api_error",
                    "Upstream stream ended before emitting any Claude event",
                );
                let response = execution.record_response_status(response).await;
                execution.cancel_and_finalize().await;
                return with_model_request_id(response, &request_id);
            }
            Err(error) => {
                let response = engine_error(&error);
                let response = execution.record_response_status(response).await;
                execution.cancel_and_finalize().await;
                return with_model_request_id(response, &request_id);
            }
        }
    }

    let Some(session) = execution.session_mut() else {
        return with_model_request_id(
            anthropic_error(
                StatusCode::BAD_GATEWAY,
                "api_error",
                "Execution session lost",
            ),
            &request_id,
        );
    };
    if let Err(error) = session
        .commit_downstream(Some(StatusCode::OK.as_u16()))
        .await
    {
        let response = engine_error(&error);
        let response = execution.record_response_status(response).await;
        execution.cancel_and_finalize().await;
        return with_model_request_id(response, &request_id);
    }

    let stream = stream::try_unfold(
        ClaudeSseState {
            execution,
            pending: initial_frames,
            native,
            error_sent,
            finished: false,
        },
        next_sse_frame,
    );
    let mut response = Response::new(Body::from_stream(stream));
    *response.status_mut() = StatusCode::OK;
    let resp_headers = response.headers_mut();
    resp_headers.insert(CONTENT_TYPE, HeaderValue::from_static("text/event-stream"));
    resp_headers.insert(
        CACHE_CONTROL,
        HeaderValue::from_static("no-cache, no-transform"),
    );
    resp_headers.insert("x-accel-buffering", HeaderValue::from_static("no"));
    with_model_request_id(response, &request_id)
}

fn is_sse_error_frame(frame: &[u8]) -> bool {
    frame.split(|byte| *byte == b'\n').any(|line| {
        let line = line.strip_suffix(b"\r").unwrap_or(line);
        matches!(line, b"event: error" | b"event:error")
    })
}

struct ClaudeSseState {
    execution: PendingExecution,
    pending: VecDeque<Bytes>,
    native: bool,
    error_sent: bool,
    finished: bool,
}

async fn next_sse_frame(
    mut state: ClaudeSseState,
) -> Result<Option<(Bytes, ClaudeSseState)>, std::convert::Infallible> {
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
            () = tokio::time::sleep(SSE_PING_INTERVAL), if !state.native => None,
        };
        let Some(next) = next else {
            return Ok(Some((Bytes::from_static(SSE_PING_FRAME), state)));
        };
        match next {
            Ok(Some(coordinated)) => {
                for event in coordinated.into_provider_events() {
                    let (_, wire) = event.into_parts();
                    if let Some(wire) = wire
                        && let Some(frame) = encode_claude_sse_wire(wire)
                    {
                        state.error_sent |= is_sse_error_frame(&frame);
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
                if state.error_sent {
                    return Ok(None);
                }
                return Ok(Some((Bytes::from(sse_error_frame(&error)), state)));
            }
        }
    }
}
