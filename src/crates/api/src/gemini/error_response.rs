//! Google Cloud RPC 标准 JSON 错误响应映射（严格脱敏内部账号与上游地址）

use axum::Json;
use axum::http::StatusCode;
use axum::response::{IntoResponse, Response};
use ovload_protocol::gemini::GeminiRpcErrorBody;

/// 构造符合 Google Cloud RPC 规范的 JSON 错误响应
#[must_use]
pub fn google_rpc_error(status: StatusCode, rpc_status: &'static str, message: &str) -> Response {
    let body = GeminiRpcErrorBody::new(status.as_u16(), rpc_status, message);
    (status, Json(body)).into_response()
}
