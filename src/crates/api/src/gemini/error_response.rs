//! Google Cloud RPC JSON errors that redact internal accounts and upstream addresses.

use axum::Json;
use axum::http::StatusCode;
use axum::response::{IntoResponse, Response};
use ovload_protocol::gemini::GeminiRpcErrorBody;

/// Build a Google Cloud RPC JSON error response.
#[must_use]
pub fn google_rpc_error(status: StatusCode, rpc_status: &'static str, message: &str) -> Response {
    let body = GeminiRpcErrorBody::new(status.as_u16(), rpc_status, message);
    (status, Json(body)).into_response()
}
