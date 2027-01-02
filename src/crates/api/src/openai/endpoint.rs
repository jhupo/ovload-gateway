// Modified for Ovload on 2026-10-27: workspace integration.

//! OpenAI Provider 原生非流式 JSON 端点的公共交付边界

use std::{future::Future, net::IpAddr};

use axum::{
    body::{Body, Bytes},
    http::{HeaderMap, HeaderName, HeaderValue, StatusCode, header::CONTENT_TYPE},
    response::{IntoResponse, Response},
};
use ovload_core::{
    engine::{
        EngineError,
        execution::{
            AuthenticatedClient, ClientTransport, ExecutionRequestMetadata,
            PreparedExecutionRequest, StartedExecution,
        },
        middleware::{MiddlewareError, MiddlewareFrame, MiddlewareFraming, MiddlewareResponse},
    },
    error::{GatewayError, GatewayErrorKind},
    operation::Operation,
    routing::PublicModelId,
};

use crate::middleware::headers::encode_headers;
use crate::openai::middleware::{
    ExpectedBody, PendingExecution, RequestInput, buffered_response, error_response,
    into_http_response, invoke_request, pending_execution_response, request_parts,
};
use ovload_core::event::{ProviderEvent, ProviderResponseHeader};

use super::{
    error::{
        engine_error_response, gateway_error_response, openai_error_response,
        protocol_error_response,
    },
    responses::{ProtocolError, ProtocolErrorBody},
    service::OpenAiService,
};

/// Provider 自有端点也先冻结身份，再通过统一请求链进入原有执行与结算路径
pub(super) async fn provider_endpoint_response<F, Fut>(
    service: OpenAiService,
    client: AuthenticatedClient,
    input: RequestInput,
    client_ip: Option<IpAddr>,
    user_agent: Option<String>,
    request_host: Option<String>,
    decode: F,
) -> Response
where
    F: FnOnce(Bytes, HeaderMap) -> Fut + Send + 'static,
    Fut: Future<Output = Result<Operation, GatewayError>> + Send,
{
    model_endpoint_response(
        service,
        client,
        input,
        client_ip,
        user_agent,
        request_host,
        move |body, headers| async move {
            decode(body, headers)
                .await
                .map(|operation| (None, operation))
        },
    )
    .await
}

pub(super) async fn model_endpoint_response<F, Fut>(
    service: OpenAiService,
    client: AuthenticatedClient,
    input: RequestInput,
    client_ip: Option<IpAddr>,
    user_agent: Option<String>,
    request_host: Option<String>,
    decode: F,
) -> Response
where
    F: FnOnce(Bytes, HeaderMap) -> Fut + Send + 'static,
    Fut: Future<Output = Result<(Option<PublicModelId>, Operation), GatewayError>> + Send,
{
    let execution = service.execution();
    let prepared = match execution.prepare_execution(client).await {
        Ok(prepared) => prepared,
        Err(error) => return gateway_error_response(&error),
    };
    let request_id = prepared.request_id().clone();
    let endpoint = input.endpoint.clone();
    let result = invoke_request(
        execution,
        prepared,
        input,
        Box::new(move |prepared, request| {
            Box::pin(async move {
                let (protocol, headers, body) = request_parts(request.clone())?;
                if protocol != "openai" {
                    return Err(MiddlewareError::Rejected);
                }
                let client_os = prepared.extension_scope().request().and_then(|request| request.client_os);
                let (model, operation) = decode(body, headers).await?;
                let operation = request.apply_capabilities(operation)?;
                let model_scoped = model.is_some();
                let started = if let Some(public_model) = model {
                    service
                        .execution()
                        .start_prepared(
                            prepared,
                            PreparedExecutionRequest {
                                public_model,
                                operation,
                                metadata: ExecutionRequestMetadata {
                                    client_os,
                                    protocol: "openai".to_owned(),
                                    endpoint,
                                    transport: ClientTransport::HttpJson,
                                    stream: false,
                                    client_ip,
                                    user_agent,
                                    request_host,
                                    previous_response_id: None,
                                },
                            },
                        )
                        .await
                } else {
                    service
                        .start_prepared_provider_endpoint(
                            prepared,
                            operation,
                            // 原生端点的模型语义由 Provider 从正文提取并检查账号政策
                            None,
                            client_ip,
                            user_agent,
                            request_host,
                            endpoint,
                        )
                        .await
                };
                let started = match started {
                    Ok(started) => started,
                    Err(error)
                        if model_scoped
                            && matches!(
                                error.kind(),
                                GatewayErrorKind::NoAvailableProvider
                                    | GatewayErrorKind::Unsupported
                            ) =>
                    {
                        return buffered_response(
                            "openai",
                            unsupported_endpoint(StatusCode::NOT_FOUND),
                        )
                        .await;
                    }
                    Err(error) => {
                        return buffered_response("openai", gateway_error_response(&error)).await;
                    }
                };
                collect_raw_json_response(started, model_scoped).await
            })
        }),
    )
    .await;
    let response = match result {
        Ok(response) => into_http_response(response, ExpectedBody::SingleJson).await,
        Err(error) => error_response(error),
    };
    if response.headers().contains_key("x-gateway-request-id") {
        response
    } else {
        super::with_model_request_id(response, &request_id)
    }
}

/// 只收集正文，不提前 commit；外层完成响应变换与校验后才提交 Core
async fn collect_raw_json_response(
    started: StartedExecution,
    model_scoped: bool,
) -> Result<MiddlewareResponse, MiddlewareError> {
    let mut execution = PendingExecution::new(started.session);
    let session = execution
        .session_mut()
        .ok_or(MiddlewareError::InvalidState)?;
    let events = session.collect_uncommitted().await;
    let transformed = events
        .as_ref()
        .is_ok_and(|events| events.iter().any(ProviderEvent::middleware_transformed));
    let response = match events {
        Ok(events) => match raw_json_body(events) {
            Some(body) => {
                let status = session
                    .response_status_code()
                    .and_then(|status| StatusCode::from_u16(status).ok())
                    .filter(StatusCode::is_success)
                    .unwrap_or(StatusCode::OK);
                json_body_response(body, status, session.response_headers())
            }
            None => invalid_upstream_response(),
        },
        Err(EngineError::Provider(error))
            if model_scoped && error.upstream_status() == Some(404) =>
        {
            unsupported_endpoint(StatusCode::NOT_FOUND)
        }
        Err(EngineError::Provider(error))
            if model_scoped && error.upstream_status() == Some(501) =>
        {
            unsupported_endpoint(StatusCode::NOT_IMPLEMENTED)
        }
        Err(error) => engine_error_response(&error),
    };
    let response = super::with_model_request_id(response, &started.request_id);
    let (parts, body) = response.into_parts();
    let framing = if parts.status.is_success() {
        MiddlewareFraming::JsonDocument
    } else {
        MiddlewareFraming::RawBytes
    };
    let bytes = axum::body::to_bytes(body, usize::MAX)
        .await
        .map_err(|_| MiddlewareError::Fault)?;
    Ok(pending_execution_response(
        "openai".to_owned(),
        parts.status.as_u16(),
        encode_headers(&parts.headers),
        MiddlewareFrame::new(bytes, framing, true).with_transformed(transformed),
        execution,
    ))
}

fn unsupported_endpoint(status: StatusCode) -> Response {
    openai_error_response(
        status,
        "This endpoint is unavailable for the requested model.",
        "invalid_request_error",
        "endpoint_not_supported",
    )
    .into_response()
}

fn raw_json_body(events: Vec<ProviderEvent>) -> Option<Bytes> {
    let mut body = None;
    for event in events {
        let (_, wire) = event.into_parts();
        let Some(wire) = wire.filter(|wire| wire.protocol() == "openai") else {
            continue;
        };
        let Some(raw) = wire.into_raw_json_body() else {
            continue;
        };
        if body.replace(raw).is_some() {
            return None;
        }
    }
    body
}

fn json_body_response(
    body: Bytes,
    status: StatusCode,
    response_headers: &[ProviderResponseHeader],
) -> Response {
    let mut response = Response::new(Body::from(body));
    *response.status_mut() = status;
    response
        .headers_mut()
        .insert(CONTENT_TYPE, HeaderValue::from_static("application/json"));
    apply_response_headers(response, response_headers)
}

fn apply_response_headers(
    mut response: Response,
    response_headers: &[ProviderResponseHeader],
) -> Response {
    let connection_options = super::responses::response_connection_options(response_headers);
    for header in response_headers {
        if !super::responses::response_header_is_forwardable(header.name(), &connection_options) {
            continue;
        }
        let Ok(name) = HeaderName::from_bytes(header.name().as_bytes()) else {
            continue;
        };
        let Ok(value) = HeaderValue::from_bytes(header.value()) else {
            continue;
        };
        response.headers_mut().append(name, value);
    }
    response
}

fn invalid_upstream_response() -> Response {
    protocol_error_response(
        StatusCode::BAD_GATEWAY,
        ProtocolErrorBody {
            error: ProtocolError {
                kind: "server_error",
                code: "invalid_upstream_response",
                message: "The gateway could not forward the upstream JSON response.".to_owned(),
                param: None,
            },
        },
    )
    .into_response()
}
