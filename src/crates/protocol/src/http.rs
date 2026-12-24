//! HTTP Retry-After and bounded relay error envelope parsing.

use std::time::{Duration, SystemTime};

use ::http::{HeaderMap, StatusCode, header::RETRY_AFTER};
use serde_json::Value;

/// Maximum response body size inspected for structured relay errors.
pub const MAX_RELAY_ERROR_BODY_BYTES: usize = 16 * 1024;

/// Parse an HTTP Retry-After value, rounding a future date up to whole seconds.
#[must_use]
pub fn parse_retry_after_seconds(value: &str) -> Option<u64> {
    let value = value.trim();
    if !value.is_empty() && value.bytes().all(|byte| byte.is_ascii_digit()) {
        return value.parse().ok();
    }
    let remaining = httpdate::parse_http_date(value)
        .ok()?
        .duration_since(SystemTime::now())
        .unwrap_or_default();
    Some(
        remaining
            .as_secs()
            .saturating_add(u64::from(remaining.subsec_nanos() != 0)),
    )
}

/// Read Retry-After on a relay response without retaining its raw header value.
#[must_use]
pub fn relay_retry_after(headers: &HeaderMap) -> Option<Duration> {
    let seconds = parse_retry_after_seconds(headers.get(RETRY_AFTER)?.to_str().ok()?)?;
    Some(Duration::from_secs(seconds))
}

/// Only inspect bodies on statuses that can report a definitive quota rejection.
#[must_use]
pub fn relay_status_may_report_hard_quota(status: StatusCode) -> bool {
    matches!(status.as_u16(), 400 | 402 | 403 | 429)
}

/// Match structured quota codes, never arbitrary upstream error messages.
#[must_use]
pub fn relay_has_hard_quota(body: &[u8]) -> bool {
    if body.len() > MAX_RELAY_ERROR_BODY_BYTES {
        return false;
    }
    let Ok(value) = serde_json::from_slice::<Value>(body) else {
        return false;
    };
    let error = value
        .get("error")
        .filter(|error| error.is_object())
        .unwrap_or(&value);
    ["code", "type"]
        .iter()
        .filter_map(|field| error.get(*field).and_then(Value::as_str))
        .any(|code| {
            matches!(
                code,
                "insufficient_quota"
                    | "billing_hard_limit_reached"
                    | "credit_balance_too_low"
                    | "quota_exceeded"
            )
        })
}

#[cfg(test)]
#[test]
fn relay_quota_requires_a_known_structured_code_in_a_bounded_envelope() {
    for code in [
        "insufficient_quota",
        "billing_hard_limit_reached",
        "credit_balance_too_low",
        "quota_exceeded",
    ] {
        let envelope = format!(r#"{{"error":{{"code":"{code}"}}}}"#);
        assert!(relay_has_hard_quota(envelope.as_bytes()));
        let oversized = format!("{}{}", " ".repeat(MAX_RELAY_ERROR_BODY_BYTES), envelope);
        assert!(!relay_has_hard_quota(oversized.as_bytes()));
    }
    assert!(!relay_has_hard_quota(
        br#"{"error":{"message":"quota_exceeded"}}"#
    ));
    assert!(!relay_has_hard_quota(
        br#"{"error":{"type":"rate_limit_exceeded"}}"#
    ));
    assert!(!relay_has_hard_quota(b"not JSON"));
}
