//! Google OAuth2 授权端点与 Token 刷新契约

use serde::Deserialize;

pub const GOOGLE_OAUTH_TOKEN_URL: &str = "https://oauth2.googleapis.com/token";
pub const GOOGLE_OAUTH_AUTH_URL: &str = "https://accounts.google.com/o/oauth2/v2/auth";
pub const GEMINI_CLIENT_ID_ENV: &str = "CPR_GEMINI_OAUTH_CLIENT_ID";
pub const GEMINI_CLIENT_SECRET_ENV: &str = "CPR_GEMINI_OAUTH_CLIENT_SECRET";

pub(crate) fn refresh_grant_rejected(status: u16, body: &str) -> bool {
    #[derive(Deserialize)]
    struct TokenError {
        error: String,
    }
    status == 400
        && serde_json::from_str::<TokenError>(body).is_ok_and(|e| e.error == "invalid_grant")
}

#[cfg(test)]
mod tests {
    use super::refresh_grant_rejected;

    #[test]
    fn client_configuration_errors_do_not_expire_user_grants() {
        assert!(refresh_grant_rejected(400, r#"{"error":"invalid_grant"}"#));
        for (status, body) in [
            (401, r#"{"error":"invalid_client"}"#),
            (
                400,
                r#"{"error":"unauthorized_client","error_description":"invalid_grant"}"#,
            ),
            (500, "invalid_grant"),
        ] {
            assert!(!refresh_grant_rejected(status, body));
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

/// 构造 Google OAuth2 授权码交换表单参数
#[must_use]
pub fn build_refresh_form<'a>(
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
