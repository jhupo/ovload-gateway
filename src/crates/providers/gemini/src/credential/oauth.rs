//! Google OAuth authorization and token requests.

use std::time::Duration;

use chrono::{DateTime, TimeDelta, Utc};
use secrecy::{ExposeSecret, SecretString};
use serde::Deserialize;

use super::rpc::{RpcFailure, read_json};

pub const GOOGLE_OAUTH_TOKEN_URL: &str = "https://oauth2.googleapis.com/token";
pub const GOOGLE_OAUTH_AUTH_URL: &str = "https://accounts.google.com/o/oauth2/v2/auth";
pub const GEMINI_CLIENT_ID_ENV: &str = "CPR_GEMINI_OAUTH_CLIENT_ID";
pub const GEMINI_CLIENT_SECRET_ENV: &str = "CPR_GEMINI_OAUTH_CLIENT_SECRET";

pub(crate) fn refresh_grant_rejected(failure: RpcFailure) -> bool {
    failure.http_status == Some(400) && failure.upstream_reason == Some("invalid_grant")
}

#[cfg(test)]
mod tests {
    use super::refresh_grant_rejected;
    use crate::credential::rpc::response_failure;

    #[test]
    fn client_configuration_errors_do_not_expire_user_grants() {
        let rejected = |status, body| {
            let document = serde_json::from_str(body).ok();
            refresh_grant_rejected(response_failure("refresh", status, document.as_ref()))
        };
        assert!(rejected(400, r#"{"error":"invalid_grant"}"#));
        for (status, body) in [
            (401, r#"{"error":"invalid_client"}"#),
            (
                400,
                r#"{"error":"unauthorized_client","error_description":"invalid_grant"}"#,
            ),
            (500, "invalid_grant"),
        ] {
            assert!(!rejected(status, body));
        }
    }
}

#[derive(Clone, Deserialize)]
pub struct OAuthTokenResponse {
    pub access_token: String,
    #[serde(default)]
    pub scope: Option<String>,
    #[serde(default)]
    pub expires_in: Option<i64>,
    #[serde(default)]
    pub refresh_token: Option<String>,
    #[serde(default)]
    pub token_type: Option<String>,
}

/// Resolve the Google OAuth web client registered for this gateway deployment.
#[must_use]
pub fn resolve_oauth_client_credentials() -> Option<(String, String)> {
    let client_id = std::env::var(GEMINI_CLIENT_ID_ENV)
        .ok()
        .map(|v| v.trim().to_owned())
        .filter(|v| !v.is_empty())?;
    let client_secret = std::env::var(GEMINI_CLIENT_SECRET_ENV)
        .ok()
        .map(|v| v.trim().to_owned())
        .filter(|v| !v.is_empty())?;
    Some((client_id, client_secret))
}

/// Build the Google OAuth refresh-token form.
#[must_use]
fn build_refresh_form<'a>(
    client_id: &'a str,
    client_secret: &'a str,
    refresh_token: &'a str,
) -> [(&'static str, &'a str); 4] {
    [
        ("client_id", client_id),
        ("client_secret", client_secret),
        ("refresh_token", refresh_token),
        ("grant_type", "refresh_token"),
    ]
}

pub(crate) async fn refresh_token(
    client: &reqwest::Client,
    rpc: &'static str,
    client_id: &str,
    client_secret: &str,
    refresh_secret: &SecretString,
) -> Result<OAuthTokenResponse, RpcFailure> {
    let (status, grant): (_, OAuthTokenResponse) = tokio::time::timeout(Duration::from_secs(20), async {
        let response = client
            .post(GOOGLE_OAUTH_TOKEN_URL)
            .form(&build_refresh_form(client_id, client_secret, refresh_secret.expose_secret()))
            .send()
            .await;
        read_json(rpc, response).await
    })
    .await
    .map_err(|_| RpcFailure::new(rpc, None, "timeout"))??;
    if grant.access_token.trim().is_empty() {
        return Err(RpcFailure::new(rpc, Some(status), "invalid_token_grant"));
    }
    Ok(grant)
}

pub(crate) fn compute_refresh_schedule(
    now: DateTime<Utc>,
    expires_in: Option<i64>,
) -> (Option<DateTime<Utc>>, Option<DateTime<Utc>>) {
    let Some(seconds) = expires_in.filter(|&seconds| seconds > 0) else {
        return (None, None);
    };
    let seconds = seconds.min(365 * 24 * 3600);
    let expiry = now + TimeDelta::seconds(seconds);
    (Some(expiry), Some(refresh_before_expiry(now, expiry)))
}

pub(crate) fn refresh_before_expiry(now: DateTime<Utc>, expiry: DateTime<Utc>) -> DateTime<Utc> {
    let lifetime = expiry - now;
    if lifetime > TimeDelta::minutes(5) {
        expiry - TimeDelta::minutes(5)
    } else {
        now + lifetime.max(TimeDelta::zero()) / 2
    }
}
