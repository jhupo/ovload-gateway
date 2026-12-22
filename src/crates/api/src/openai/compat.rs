use std::net::SocketAddr;

use axum::{
    body::{Body, to_bytes},
    extract::{ConnectInfo, Extension, MatchedPath, State},
    http::{HeaderMap, StatusCode},
    response::{IntoResponse, Response},
};
use ovload_core::{
    engine::execution::ClientTransport,
    error::{GatewayError, GatewayErrorKind},
    operation::{
        Operation, OperationKind, ProviderHttpMethod, ProviderHttpRequest, RawHttpPayload,
        RawJsonPayload, TokenCountRequest,
    },
    routing::PublicModelId,
};
use serde_json::{Map, Value};

use super::{
    auth::{authenticate_client, client_access_error_response},
    endpoint::model_endpoint_response,
    error::openai_error_response,
    middleware::RequestInput,
};
use crate::{
    ApiState, middleware::headers::encode_headers, request_context::request_client_context,
};

const MAX_BODY_BYTES: usize = 64 * 1024 * 1024;

pub(super) async fn responses_json_endpoint(
    State(state): State<ApiState>,
    path: MatchedPath,
    connect_info: Option<Extension<ConnectInfo<SocketAddr>>>,
    headers: HeaderMap,
    body: Body,
) -> Response {
    let service = state.openai();
    let client = match authenticate_client(service, &headers).await {
        Ok(client) => client,
        Err(error) => return client_access_error_response(error),
    };
    let (endpoint, kind) = match path.as_str().rsplit('/').next() {
        Some("compact") => ("responses-compact", OperationKind::ProviderHttp),
        Some("input_tokens") => ("responses-input-tokens", OperationKind::CountTokens),
        Some("embeddings") => ("embeddings", OperationKind::ProviderHttp),
        _ => return StatusCode::NOT_FOUND.into_response(),
    };
    let body = match to_bytes(body, MAX_BODY_BYTES).await {
        Ok(body) => body,
        Err(error) => {
            use std::error::Error as _;
            let status = if error
                .source()
                .is_some_and(|source| source.is::<http_body_util::LengthLimitError>())
            {
                StatusCode::PAYLOAD_TOO_LARGE
            } else {
                StatusCode::BAD_REQUEST
            };
            return openai_error_response(
                status,
                "Unable to read the request body.",
                "invalid_request_error",
                "invalid_request",
            )
            .into_response();
        }
    };
    let (ip, user_agent) = request_client_context(
        &headers,
        connect_info.map(|Extension(ConnectInfo(address))| address),
    );
    let model_hint = request_model(&body)
        .ok()
        .map(|model| model.as_str().to_owned());
    model_endpoint_response(
        service.clone(),
        client,
        RequestInput {
            endpoint: path.as_str().to_owned(),
            protocol: "openai".to_owned(),
            operation: Some(kind),
            transport: ClientTransport::HttpJson,
            model_hint,
            headers: encode_headers(&headers),
            body,
        },
        ip,
        user_agent,
        crate::request_context::request_host(&headers),
        move |body, _| async move {
            let model = request_model(&body)?;
            let operation = if kind == OperationKind::CountTokens {
                let payload = RawJsonPayload::new("openai", body).map_err(|_| invalid())?;
                Operation::CountTokens(TokenCountRequest::from_raw_json(payload))
            } else {
                let payload = RawHttpPayload::new("openai", body).map_err(|_| invalid())?;
                Operation::ProviderHttp(
                    ProviderHttpRequest::new(
                        endpoint,
                        ProviderHttpMethod::Post,
                        None,
                        Vec::new(),
                        payload,
                    )
                    .map_err(|_| invalid())?,
                )
            };
            Ok((Some(model), operation))
        },
    )
    .await
}

fn request_model(body: &[u8]) -> Result<PublicModelId, GatewayError> {
    let body: Map<String, Value> = serde_json::from_slice(body).map_err(|_| invalid())?;
    let model = body
        .get("model")
        .and_then(Value::as_str)
        .ok_or_else(invalid)?;
    PublicModelId::from_client_wire(model).map_err(|_| invalid())
}

fn invalid() -> GatewayError {
    GatewayError::new(
        GatewayErrorKind::InvalidRequest,
        "Expected a JSON object with a model.",
    )
}
