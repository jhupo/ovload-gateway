//! Safe diagnostics for Google JSON control-plane and OAuth responses.

use secrecy::{ExposeSecret, SecretString};
use serde::{Serialize, de::DeserializeOwned};
use serde_json::Value;

use crate::config::{AICODE_ACCOUNT_TRACK_CONSUMER, AICODE_ACCOUNT_TRACK_HEADER};

const MAX_ERROR_BYTES: usize = 64 * 1024;

pub(crate) fn cloudcode_post<T: Serialize + ?Sized>(
    client: &reqwest::Client,
    url: &str,
    access_token: &SecretString,
    user_agent: &str,
    body: &T,
) -> reqwest::RequestBuilder {
    cloudcode_request(client, reqwest::Method::POST, url, access_token, user_agent).json(body)
}

pub(crate) fn cloudcode_request(
    client: &reqwest::Client,
    method: reqwest::Method,
    url: &str,
    access_token: &SecretString,
    user_agent: &str,
) -> reqwest::RequestBuilder {
    client
        .request(method, url)
        .bearer_auth(access_token.expose_secret())
        .header(reqwest::header::USER_AGENT, user_agent)
        .header(AICODE_ACCOUNT_TRACK_HEADER, AICODE_ACCOUNT_TRACK_CONSUMER)
        .header(reqwest::header::ACCEPT_ENCODING, "gzip")
}

/// Failure classification that never retains a response body, URL, or credential.
#[derive(Clone, Copy, Debug)]
pub struct RpcFailure {
    pub(crate) rpc: &'static str,
    pub(crate) source: Option<&'static str>,
    pub(crate) http_status: Option<u16>,
    pub(crate) code: Option<u16>,
    pub(crate) kind: &'static str,
    pub(crate) upstream_error_status: Option<&'static str>,
    pub(crate) upstream_reason: Option<&'static str>,
    pub(crate) upstream_message: Option<&'static str>,
}

impl std::fmt::Display for RpcFailure {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "Google {} failed ({})", self.rpc, self.kind)
    }
}

impl std::error::Error for RpcFailure {}

impl RpcFailure {
    pub(crate) fn new(rpc: &'static str, http_status: Option<u16>, kind: &'static str) -> Self {
        Self {
            rpc,
            source: None,
            http_status,
            code: None,
            kind,
            upstream_error_status: None,
            upstream_reason: None,
            upstream_message: None,
        }
    }

    pub(crate) fn transport(rpc: &'static str, error: reqwest::Error) -> Self {
        let kind = if error.is_timeout() {
            "timeout"
        } else if error.is_connect() {
            "connection_failed"
        } else {
            "transport"
        };
        Self::new(rpc, None, kind)
    }

    pub(crate) fn transient_read(self) -> bool {
        matches!(self.http_status, Some(502..=504))
            || matches!(self.kind, "timeout" | "connection_failed")
    }

    pub(crate) fn decision_status(self) -> Option<u16> {
        self.http_status
            .filter(|status| !(200..300).contains(status))
            .or(self.code)
    }

    pub(crate) fn at_origin(mut self, origin: &str) -> Self {
        self.source = Some(logical_source(origin));
        self
    }

    pub(crate) fn warn(self, account_id: Option<&str>) {
        tracing::warn!(
            provider = "gemini",
            account_id,
            source = self.source,
            rpc = self.rpc,
            upstream_status = self.http_status,
            upstream_error_status = self.upstream_error_status,
            upstream_reason = self.upstream_reason,
            upstream_message = self.upstream_message,
            error_kind = self.kind,
            "Google upstream request failed"
        );
    }
}

pub(crate) fn logical_source(origin: &str) -> &'static str {
    match origin {
        crate::config::DAILY_CLOUDCODE_PA_ORIGIN => "daily",
        crate::config::SANDBOX_CLOUDCODE_PA_ORIGIN => "sandbox",
        crate::config::PROD_CLOUDCODE_PA_ORIGIN => "production",
        _ => "configured",
    }
}

pub(crate) async fn read_json<T: DeserializeOwned>(
    rpc: &'static str,
    response: Result<reqwest::Response, reqwest::Error>,
) -> Result<(u16, T), RpcFailure> {
    let mut response = response.map_err(|error| RpcFailure::transport(rpc, error))?;
    let status = response.status().as_u16();
    if !response.status().is_success() {
        let mut bytes = Vec::new();
        loop {
            match response.chunk().await {
                Ok(Some(chunk)) if chunk.len() <= MAX_ERROR_BYTES - bytes.len() => {
                    bytes.extend_from_slice(&chunk);
                }
                Ok(None) => break,
                _ => return Err(RpcFailure::new(rpc, Some(status), "http_error")),
            }
        }
        let document = serde_json::from_slice::<Value>(&bytes).ok();
        return Err(response_failure(rpc, status, document.as_ref()));
    }
    let document: Value = response.json().await.map_err(|error| {
        let kind = if error.is_timeout() {
            "timeout"
        } else if error.is_decode() {
            "invalid_response"
        } else {
            "body_read_failed"
        };
        RpcFailure::new(rpc, Some(status), kind)
    })?;
    if document.get("error").is_some() {
        return Err(response_failure(rpc, status, Some(&document)));
    }
    serde_json::from_value(document)
        .map(|value| (status, value))
        .map_err(|_| RpcFailure::new(rpc, Some(status), "invalid_response"))
}

pub(crate) fn response_failure(
    rpc: &'static str,
    status: u16,
    document: Option<&Value>,
) -> RpcFailure {
    let kind = if (200..300).contains(&status) {
        "embedded_error"
    } else {
        "http_error"
    };
    let mut failure = RpcFailure::new(rpc, Some(status), kind);
    if let Some(error) = document.and_then(|doc| doc.get("error")) {
        let api_status = error.get("status").and_then(Value::as_str);
        failure.upstream_error_status = api_status.and_then(allowed_reason);
        failure.code = error
            .get("code")
            .and_then(Value::as_u64)
            .filter(|code| (400..=599).contains(code))
            .map(|code| code as u16)
            .or(match api_status {
                Some("UNAUTHENTICATED") => Some(401),
                Some("PERMISSION_DENIED") => Some(403),
                _ => None,
            });
        let detail_reason = error
            .get("details")
            .and_then(Value::as_array)
            .into_iter()
            .flatten()
            .filter_map(|detail| detail.get("reason").and_then(Value::as_str))
            .find_map(allowed_reason);
        failure.upstream_reason = detail_reason
            .or(failure.upstream_error_status)
            .or_else(|| error.as_str().and_then(allowed_reason));
        if error.get("message").and_then(Value::as_str).is_some()
            || document
                .and_then(|doc| doc.get("error_description"))
                .and_then(Value::as_str)
                .is_some()
        {
            failure.upstream_message = Some("Google supplied an error description");
        }
    }
    failure
}

fn allowed_reason(reason: &str) -> Option<&'static str> {
    Some(match reason {
        "ACCESS_TOKEN_SCOPE_INSUFFICIENT" => "ACCESS_TOKEN_SCOPE_INSUFFICIENT",
        "CONSUMER_INVALID" => "CONSUMER_INVALID",
        "SERVICE_DISABLED" => "SERVICE_DISABLED",
        "USER_PROJECT_DENIED" => "USER_PROJECT_DENIED",
        "UNAUTHENTICATED" => "UNAUTHENTICATED",
        "PERMISSION_DENIED" => "PERMISSION_DENIED",
        "INVALID_ARGUMENT" => "INVALID_ARGUMENT",
        "FAILED_PRECONDITION" => "FAILED_PRECONDITION",
        "RESOURCE_EXHAUSTED" => "RESOURCE_EXHAUSTED",
        "UNAVAILABLE" => "UNAVAILABLE",
        "access_denied" => "access_denied",
        "invalid_client" => "invalid_client",
        "invalid_grant" => "invalid_grant",
        "invalid_scope" => "invalid_scope",
        "redirect_uri_mismatch" => "redirect_uri_mismatch",
        "unauthorized_client" => "unauthorized_client",
        _ => return None,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[tokio::test]
    async fn embedded_permission_error_cannot_be_read_as_a_success() {
        let response = http::Response::builder()
            .status(200)
            .body(
                json!({"models": {}, "error": {"status": "PERMISSION_DENIED",
                "details": [{"reason": "SERVICE_DISABLED"}], "message": "private diagnostic"}})
                .to_string(),
            )
            .unwrap();
        let failure = read_json::<Value>("fetchAvailableModels", Ok(response.into()))
            .await
            .unwrap_err();
        assert_eq!(failure.http_status, Some(200));
        assert_eq!(failure.decision_status(), Some(403));
        assert_eq!(failure.upstream_reason, Some("SERVICE_DISABLED"));
        assert!(!failure.transient_read());
        assert!(!format!("{failure:?}").contains("private diagnostic"));
    }

    #[tokio::test]
    async fn oversized_error_retains_http_status() {
        let response = http::Response::builder()
            .status(403)
            .body("x".repeat(MAX_ERROR_BYTES + 1))
            .unwrap();
        let failure = read_json::<Value>("fetchAvailableModels", Ok(response.into()))
            .await
            .unwrap_err();
        assert_eq!(failure.decision_status(), Some(403));
        assert!(!failure.transient_read());
    }

    #[tokio::test]
    async fn actual_forbidden_status_takes_precedence_over_embedded_code() {
        let response = http::Response::builder()
            .status(403)
            .body(r#"{"error":{"code":401,"details":[{"reason":"private diagnostic"}]}}"#)
            .unwrap();
        let failure = read_json::<Value>("fetchAvailableModels", Ok(response.into()))
            .await
            .unwrap_err();
        assert_eq!(failure.decision_status(), Some(403));
        assert_eq!(failure.upstream_reason, None);
        assert!(!failure.transient_read());
    }

    #[tokio::test]
    async fn legitimate_empty_catalog_is_successful() {
        let response = http::Response::builder()
            .status(200)
            .body(r#"{"models":{}}"#)
            .unwrap();
        let (status, document) = read_json::<Value>("fetchAvailableModels", Ok(response.into()))
            .await
            .unwrap();
        assert_eq!(status, 200);
        assert_eq!(document["models"], json!({}));
    }
}
