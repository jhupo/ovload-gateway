//! Google OAuth2 授权端点与 Token 刷新契约

use serde::Deserialize;

pub const GOOGLE_OAUTH_TOKEN_URL: &str = "https://oauth2.googleapis.com/token";
pub const GOOGLE_OAUTH_AUTH_URL: &str = "https://accounts.google.com/o/oauth2/v2/auth";
pub const GEMINI_CLIENT_ID_ENV: &str = "CPR_ANTIGRAVITY_CLIENT_ID";
pub const GEMINI_CLIENT_SECRET_ENV: &str = "CPR_ANTIGRAVITY_CLIENT_SECRET";

#[derive(Debug, Clone, Deserialize)]
pub struct OAuthTokenResponse {
    pub access_token: String,
    #[serde(default)]
    pub expires_in: Option<i64>,
    #[serde(default)]
    pub refresh_token: Option<String>,
    #[serde(default)]
    pub token_type: Option<String>,
}

/// Resolve Antigravity / Google OAuth client credentials from environment.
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
