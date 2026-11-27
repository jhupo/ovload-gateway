//! Anthropic Messages API 标准 JSON / SSE 错误映射

use axum::{
    Json,
    body::Body,
    http::{HeaderName, HeaderValue, StatusCode, header::CONTENT_TYPE},
    response::{IntoResponse, Response},
};
use ovload_core::{
    engine::EngineError,
    error::{GatewayError, GatewayErrorKind, ProviderErrorKind},
};
use ovload_protocol::claude::codec::anthropic_error_body;
use serde_json::Value;

use crate::openai::{auth::ClientApiKeyAuthError, error::gateway_error_from_engine};

/// 构造标准 Anthropic Messages JSON 错误响应
#[must_use]
pub fn anthropic_error(status: StatusCode, error_type: &str, message: &str) -> Response {
    (status, Json(anthropic_error_body(error_type, message))).into_response()
}

/// 将 Client API key 鉴权错误映射为 Anthropic `authentication_error` / `overloaded_error`
#[must_use]
pub(crate) fn client_auth_error(error: ClientApiKeyAuthError) -> Response {
    if error == ClientApiKeyAuthError::RuntimeUnavailable {
        anthropic_error(
            StatusCode::SERVICE_UNAVAILABLE,
            "overloaded_error",
            "Runtime is temporarily unavailable",
        )
    } else {
        anthropic_error(
            StatusCode::UNAUTHORIZED,
            "authentication_error",
            "Missing or invalid API key",
        )
    }
}

/// 将 Gateway 错误分类映射为 (HTTP 状态码, Anthropic error.type)
#[must_use]
pub const fn gateway_error_status_and_type(kind: GatewayErrorKind) -> (StatusCode, &'static str) {
    match kind {
        GatewayErrorKind::InvalidRequest | GatewayErrorKind::Unsupported => {
            (StatusCode::BAD_REQUEST, "invalid_request_error")
        }
        GatewayErrorKind::Unauthorized => (StatusCode::UNAUTHORIZED, "authentication_error"),
        GatewayErrorKind::PolicyDenied => (StatusCode::FORBIDDEN, "permission_error"),
        GatewayErrorKind::ModelNotFound => (StatusCode::NOT_FOUND, "not_found_error"),
        GatewayErrorKind::MessageTooBig => (StatusCode::PAYLOAD_TOO_LARGE, "request_too_large"),
        GatewayErrorKind::RateLimited
        | GatewayErrorKind::ConcurrencyQueueFull
        | GatewayErrorKind::ConcurrencyQueueTimeout => {
            (StatusCode::TOO_MANY_REQUESTS, "rate_limit_error")
        }
        GatewayErrorKind::NoAvailableProvider
        | GatewayErrorKind::AccountCapacityUnavailable
        | GatewayErrorKind::ProviderInfrastructureUnavailable
        | GatewayErrorKind::MiddlewareCapacityUnavailable => {
            (StatusCode::SERVICE_UNAVAILABLE, "overloaded_error")
        }
        GatewayErrorKind::UpstreamUnavailable => (StatusCode::BAD_GATEWAY, "api_error"),
        GatewayErrorKind::Timeout => (StatusCode::GATEWAY_TIMEOUT, "timeout_error"),
        GatewayErrorKind::Cancelled => (StatusCode::REQUEST_TIMEOUT, "timeout_error"),
        GatewayErrorKind::Internal => (StatusCode::INTERNAL_SERVER_ERROR, "api_error"),
        _ => (StatusCode::INTERNAL_SERVER_ERROR, "api_error"),
    }
}

/// 将 `GatewayError` 转为 Anthropic HTTP JSON 错误响应
#[must_use]
pub fn gateway_error(error: &GatewayError) -> Response {
    let (status, error_type) = gateway_error_status_and_type(error.kind());
    let mut response = anthropic_error(status, error_type, error.client_message());
    if let Some(retry_after) = error.retry_after()
        && let Ok(value) = HeaderValue::from_str(&retry_after.as_secs().max(1).to_string())
    {
        response.headers_mut().insert("retry-after", value);
    }
    response
}

/// 将首帧提交前发生的 `EngineError` 转为 Anthropic HTTP 错误响应
pub fn engine_error(error: &EngineError) -> Response {
    let capacity_unavailable = matches!(
        error,
        EngineError::Provider(provider)
            if matches!(
                provider.kind(),
                ProviderErrorKind::AccountCapacityUnavailable
                    | ProviderErrorKind::UpstreamCapacityUnavailable
            )
    );
    if let EngineError::Provider(provider) = error
        && let Some(upstream) = provider.client_visible_upstream_response()
        && let Ok(status) = StatusCode::from_u16(upstream.status())
        && (status.is_client_error() || status.is_server_error())
        && serde_json::from_slice::<Value>(upstream.body()).is_ok()
    {
        let mut response = Response::new(Body::from(upstream.body().clone()));
        *response.status_mut() = if capacity_unavailable {
            StatusCode::SERVICE_UNAVAILABLE
        } else {
            status
        };
        if let Some(content_type) = upstream.content_type()
            && let Ok(ct) = HeaderValue::from_bytes(content_type)
        {
            response.headers_mut().insert(CONTENT_TYPE, ct);
        } else {
            response
                .headers_mut()
                .insert(CONTENT_TYPE, HeaderValue::from_static("application/json"));
        }
        for header in upstream.headers() {
            let Ok(name) = HeaderName::from_bytes(header.name().as_bytes()) else {
                continue;
            };
            let Ok(value) = HeaderValue::from_bytes(header.value()) else {
                continue;
            };
            response.headers_mut().append(name, value);
        }
        return response;
    }

    let mapped = gateway_error_from_engine(error);
    let mut response = gateway_error(&mapped);
    if capacity_unavailable {
        *response.status_mut() = StatusCode::SERVICE_UNAVAILABLE;
    }
    if let EngineError::Provider(provider) = error
        && let Some(request_id) = provider.upstream_request_id()
        && let Ok(value) = HeaderValue::from_str(request_id.as_str())
    {
        response.headers_mut().insert("request-id", value);
    }
    response
}

/// 构造流内 `event: error` SSE 帧载荷
#[must_use]
pub fn sse_error_frame(error: &EngineError) -> String {
    let mapped = gateway_error_from_engine(error);
    let (_, error_type) = gateway_error_status_and_type(mapped.kind());
    let body = anthropic_error_body(error_type, mapped.client_message());
    format!("event: error\ndata: {body}\n\n")
}
