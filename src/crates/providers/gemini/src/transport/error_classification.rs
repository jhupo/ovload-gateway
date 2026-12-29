//! Classify Cloud Code failures for fallback, cooldown, and credential recovery.

use std::time::Duration;

use ovload_core::error::ProviderError;
use ovload_protocol::http::{MAX_RELAY_ERROR_BODY_BYTES, relay_has_hard_quota};
use serde_json::Value;

pub(crate) fn classify_rest_failure(
    status: http::StatusCode,
    body: &[u8],
    retry_after: Option<Duration>,
) -> ProviderError {
    let hard_quota = status == http::StatusCode::TOO_MANY_REQUESTS
        && (relay_has_hard_quota(body)
            || (body.len() <= MAX_RELAY_ERROR_BODY_BYTES
                && serde_json::from_slice::<Value>(body).is_ok_and(|document| {
                    document
                        .pointer("/error/details")
                        .and_then(Value::as_array)
                        .is_some_and(|details| {
                            details.iter().any(|detail| {
                                detail.get("@type").and_then(Value::as_str)
                                    == Some("type.googleapis.com/google.rpc.ErrorInfo")
                                    && detail.get("reason").and_then(Value::as_str)
                                        == Some("QUOTA_EXCEEDED")
                            })
                        })
                })));
    ProviderError::from_relay_http_status(status, hard_quota, retry_after)
}

#[cfg(test)]
#[test]
fn rest_rejections_keep_http_semantics_and_retry_after() {
    use ovload_core::{error::ProviderErrorKind as Kind, upstream::UpstreamSendState};
    use ovload_protocol::http::relay_retry_after;

    for (status, kind, replay_safe) in [
        (400, Kind::InvalidRequest, false),
        (401, Kind::Unauthorized, true),
        (403, Kind::PermissionDenied, true),
        (429, Kind::RateLimited, true),
        (500, Kind::Unavailable, false),
        (502, Kind::Unavailable, false),
        (503, Kind::Unavailable, false),
        (504, Kind::Unavailable, false),
    ] {
        let error = classify_rest_failure(http::StatusCode::from_u16(status).unwrap(), b"{}", None);
        assert_eq!(error.kind(), kind);
        assert_eq!(error.send_state(), UpstreamSendState::Sent);
        assert_eq!(error.replay_is_safe(), replay_safe);
    }
    for (header, delay) in [("17", 17), ("Wed, 21 Oct 2015 07:28:00 GMT", 0)] {
        let mut headers = http::HeaderMap::new();
        headers.insert(
            http::header::RETRY_AFTER,
            http::HeaderValue::from_static(header),
        );
        let retry_after = relay_retry_after(&headers);
        let status = http::StatusCode::TOO_MANY_REQUESTS;
        let rate = classify_rest_failure(
            status,
            br#"{"error":{"code":"rate_limit_exceeded"}}"#,
            retry_after,
        );
        assert_eq!(rate.retry_after(), Some(Duration::from_secs(delay)));
        assert_eq!(rate.kind(), Kind::RateLimited);
        for body in [
            r#"{"error":{"code":"quota_exceeded"}}"#,
            r#"{"error":{"details":[{"@type":"type.googleapis.com/google.rpc.ErrorInfo","reason":"QUOTA_EXCEEDED"}]}}"#,
        ] {
            let quota = classify_rest_failure(status, body.as_bytes(), retry_after);
            assert_eq!(quota.kind(), Kind::QuotaExhausted);
            assert_eq!(quota.retry_after(), rate.retry_after());
            assert_eq!(quota.relay_cooldown(), Some(Duration::from_secs(3600)));
            assert!(quota.replay_is_safe());
        }
    }
}

/// Recovery action for an upstream failure.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum GeminiFailureDisposition {
    /// Capacity failure eligible for origin fallback before a request is sent.
    SameAccountProdFallback,
    /// Rate limit with a model-group cooldown.
    ModelGroupRateLimited {
        cooldown: Duration,
    },
    /// Unauthorized response that can trigger an OAuth refresh.
    RefreshOAuthOnce,
    /// Verification required; record the verification URL and update account status.
    AccountActionRequired { verify_url: Option<String> },
    AccountBanned,
    AccountPermissionDenied,
    /// Invalid thought signature; evict the cached signature.
    ThoughtSignatureCorrupted,
    /// Other non-retryable client or protocol failures.
    TerminalUpstreamError,
}

/// Classify an HTTP status and Google RPC error body.
#[must_use]
pub fn classify_upstream_failure(status: u16, body: &[u8]) -> GeminiFailureDisposition {
    let text = String::from_utf8_lossy(body);
    let parsed = serde_json::from_slice::<Value>(body).ok();

    match status {
        502..=504 => GeminiFailureDisposition::SameAccountProdFallback,
        429 => {
            let cooldown = extract_retry_delay(parsed.as_ref()).unwrap_or(Duration::from_secs(60));
            GeminiFailureDisposition::ModelGroupRateLimited { cooldown }
        }
        401 => GeminiFailureDisposition::RefreshOAuthOnce,
        403 => {
            let text = text.to_ascii_uppercase();
            if text.contains("VALIDATION_REQUIRED") {
                let verify_url = extract_validation_url(parsed.as_ref());
                GeminiFailureDisposition::AccountActionRequired { verify_url }
            } else if ["SUSPENDED", "BANNED", "ACCOUNT_DISABLED", "ACCOUNT IS DISABLED", "TERMS_OF_SERVICE", "VIOLATION", "INELIGIBLE"]
                .into_iter().any(|reason| text.contains(reason))
            {
                GeminiFailureDisposition::AccountBanned
            } else {
                GeminiFailureDisposition::AccountPermissionDenied
            }
        }
        400 => {
            let lower = text.to_ascii_lowercase();
            if lower.contains("thought_signature") || lower.contains("thoughtsignature") {
                GeminiFailureDisposition::ThoughtSignatureCorrupted
            } else {
                GeminiFailureDisposition::TerminalUpstreamError
            }
        }
        _ => GeminiFailureDisposition::TerminalUpstreamError,
    }
}

fn extract_retry_delay(parsed: Option<&Value>) -> Option<Duration> {
    let details = parsed?.get("error")?.get("details")?.as_array()?;
    for item in details {
        if let Some(delay_str) = item
            .get("retryDelay")
            .or_else(|| item.get("metadata").and_then(|m| m.get("quotaResetDelay")))
            .and_then(Value::as_str)
            && let Some(secs) = parse_google_duration_secs(delay_str)
        {
            return Some(Duration::from_secs(secs.clamp(1, 3600)));
        }
    }
    None
}

fn extract_validation_url(parsed: Option<&Value>) -> Option<String> {
    let details = parsed?.get("error")?.get("details")?.as_array()?;
    for item in details {
        if let Some(url) = item
            .get("metadata")
            .and_then(|m| m.get("validation_url").or_else(|| m.get("verify_url")))
            .and_then(Value::as_str)
            .filter(|u| u.starts_with("https://"))
        {
            return Some(url.to_owned());
        }
    }
    None
}

fn parse_google_duration_secs(raw: &str) -> Option<u64> {
    let trimmed = raw.trim();
    if let Some(secs_part) = trimmed.strip_suffix('s') {
        let whole = secs_part.split('.').next()?;
        return whole.parse::<u64>().ok();
    }
    None
}
