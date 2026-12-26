//! Checks gateway and engine error mapping to Anthropic JSON and SSE.

use axum::{body::to_bytes, http::StatusCode};
use bytes::Bytes;
use ovload_api::claude::error_response::{
    anthropic_error, engine_error, gateway_error, gateway_error_status_and_type, sse_error_frame,
};
use ovload_core::{
    engine::EngineError,
    error::{
        ClientVisibleUpstreamResponse, GatewayError, GatewayErrorKind, ProviderError,
        ProviderErrorKind,
    },
    event::ProviderResponseHeader,
    upstream::UpstreamSendState,
};
use serde_json::Value;

#[tokio::test]
async fn maps_gateway_error_kinds_and_preserves_upstream_anthropic_errors() {
    assert_eq!(
        gateway_error_status_and_type(GatewayErrorKind::Unauthorized),
        (StatusCode::UNAUTHORIZED, "authentication_error")
    );
    assert_eq!(
        gateway_error_status_and_type(GatewayErrorKind::RateLimited),
        (StatusCode::TOO_MANY_REQUESTS, "rate_limit_error")
    );
    assert_eq!(
        gateway_error_status_and_type(GatewayErrorKind::NoAvailableProvider),
        (StatusCode::SERVICE_UNAVAILABLE, "overloaded_error")
    );

    let gw = gateway_error(&GatewayError::new(
        GatewayErrorKind::InvalidRequest,
        "invalid field",
    ));
    assert_eq!(gw.status(), StatusCode::BAD_REQUEST);
    let gw_body = to_bytes(gw.into_body(), 4096).await.expect("gw body");
    let gw_json: Value = serde_json::from_slice(&gw_body).expect("gw json");
    assert_eq!(gw_json["type"], "error");
    assert_eq!(gw_json["error"]["type"], "invalid_request_error");

    let upstream_body = Bytes::from_static(
        br#"{"type":"error","error":{"type":"rate_limit_error","message":"slow down"}}"#,
    );
    let err = EngineError::Provider(
        ProviderError::new(ProviderErrorKind::RateLimited, UpstreamSendState::NotSent)
            .with_client_visible_upstream_response(
                ClientVisibleUpstreamResponse::new(
                    429,
                    Some(b"application/json".to_vec()),
                    upstream_body.clone(),
                )
                .with_headers(vec![ProviderResponseHeader::new(
                    "retry-after",
                    Bytes::from_static(b"11"),
                )]),
            ),
    );
    let resp = engine_error(&err);
    assert_eq!(resp.status(), StatusCode::TOO_MANY_REQUESTS);
    assert_eq!(resp.headers()["retry-after"], "11");
    assert_eq!(
        to_bytes(resp.into_body(), 4096).await.expect("body"),
        upstream_body
    );

    let frame = sse_error_frame(&err);
    assert!(frame.starts_with("event: error\ndata: "));
    assert!(frame.ends_with("\n\n"));

    let manual = anthropic_error(StatusCode::NOT_FOUND, "not_found_error", "missing");
    assert_eq!(manual.status(), StatusCode::NOT_FOUND);
}

#[tokio::test]
async fn forwards_terminal_anthropic_overload_as_529() {
    let body = Bytes::from_static(br#"{"type":"error","error":{"type":"overloaded_error","message":"Try again"}}"#);
    let error = EngineError::Provider(
        ProviderError::new(ProviderErrorKind::UpstreamCapacityUnavailable, UpstreamSendState::Sent)
            .with_status(529)
            .with_client_visible_upstream_response(ClientVisibleUpstreamResponse::new(529, None, body.clone())),
    );
    let response = engine_error(&error);
    assert_eq!(response.status().as_u16(), 529);
    assert_eq!(to_bytes(response.into_body(), 4096).await.unwrap(), body);
    assert!(sse_error_frame(&error).contains("overloaded_error"));
}
