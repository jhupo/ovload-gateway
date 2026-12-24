//! Gemini Antigravity CLI 凭据信封

use secrecy::SecretString;
use serde::{Deserialize, Serialize};

/// Antigravity CLI 通道标识（兼容历史凭据中的旧值反序列化）
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum GeminiChannelKind {
    #[default]
    #[serde(alias = "gemini_cli", alias = "geminicli")]
    Antigravity,
    ApiKey,
}

impl GeminiChannelKind {
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Antigravity => "antigravity",
            Self::ApiKey => "api_key",
        }
    }
}

#[derive(Clone, Serialize, Deserialize)]
#[serde(try_from = "String")]
pub struct GeminiQuotaProjectId(String);

impl TryFrom<String> for GeminiQuotaProjectId {
    type Error = &'static str;

    fn try_from(value: String) -> Result<Self, Self::Error> {
        let bytes = value.as_bytes();
        if !(6..=30).contains(&bytes.len())
            || !bytes[0].is_ascii_lowercase()
            || bytes.ends_with(b"-")
            || !bytes
                .iter()
                .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || *b == b'-')
            || value == "aicode-consumers"
        {
            return Err("invalid Gemini quota project ID");
        }
        Ok(Self(value))
    }
}

impl GeminiQuotaProjectId {
    pub fn as_str(&self) -> &str {
        &self.0
    }
}

/// 存储在 `provider_accounts` 加密凭据信封中的 Gemini 账号材料
#[derive(Clone, Serialize, Deserialize)]
pub struct GeminiCredentialEnvelope {
    #[serde(default = "default_schema_version")]
    pub schema_version: u32,
    #[serde(default)]
    pub channel_kind: GeminiChannelKind,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub api_key: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub base_url: Option<String>,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub access_token: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub refresh_token: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub cloudaicompanion_project: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub quota_project_id: Option<GeminiQuotaProjectId>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub expires_at_ms: Option<i64>,
    #[serde(default)]
    pub google_one_ai_credits_available: bool,
}

const fn default_schema_version() -> u32 {
    2
}

pub(crate) const DEFAULT_API_BASE_URL: &str = "https://generativelanguage.googleapis.com/v1beta";

pub(crate) fn parse_api_base_url(value: &str) -> Result<url::Url, &'static str> {
    use super::super::transport::proxy_connector::is_public_routable_ip;

    if value.len() > 2048 || value.trim() != value || value.chars().any(char::is_control) {
        return Err("invalid Gemini base URL");
    }
    let mut url = url::Url::parse(value).map_err(|_| "invalid Gemini base URL")?;
    if url.scheme() != "https"
        || url.host().is_none()
        || url.port_or_known_default() == Some(0)
        || !url.username().is_empty()
        || url.password().is_some()
        || url.query().is_some()
        || url.fragment().is_some()
    {
        return Err("invalid Gemini base URL");
    }
    let public = match url.host() {
        Some(url::Host::Domain(host)) => {
            let host = host.trim_end_matches('.');
            host != "localhost" && !host.ends_with(".localhost")
        }
        Some(url::Host::Ipv4(ip)) => is_public_routable_ip(ip.into()),
        Some(url::Host::Ipv6(ip)) => is_public_routable_ip(ip.into()),
        None => false,
    };
    if !public {
        return Err("Gemini base URL must use a public host");
    }
    let trimmed = url.path().trim_end_matches('/');
    if let Some((prefix, tail)) = trimmed.rsplit_once("/models/")
        && !tail.contains('/')
        && tail.contains(':')
    {
        let stripped = prefix.to_owned();
        url.set_path(&stripped);
    }
    ovload_core::upstream::normalize_api_base_path(&mut url, "/v1beta", &["/models"]);
    Ok(url)
}

impl std::fmt::Debug for GeminiCredentialEnvelope {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("GeminiCredentialEnvelope")
            .field("schema_version", &self.schema_version)
            .field("channel_kind", &self.channel_kind)
            .field("has_refresh_token", &self.refresh_token.is_some())
            .field(
                "has_project",
                &self
                    .cloudaicompanion_project
                    .as_deref()
                    .is_some_and(|p| !p.is_empty()),
            )
            .field(
                "google_one_ai_credits_available",
                &self.google_one_ai_credits_available,
            )
            .finish_non_exhaustive()
    }
}

impl GeminiCredentialEnvelope {
    pub(crate) fn for_api_key(key: &str, base_url: &str) -> Result<Self, &'static str> {
        let key = key.trim();
        if key.is_empty() || key.len() > 16_384 || key.bytes().any(|b| !b.is_ascii_graphic()) {
            return Err("invalid Gemini API key");
        }
        Ok(Self {
            schema_version: default_schema_version(),
            channel_kind: GeminiChannelKind::ApiKey,
            api_key: Some(key.to_owned()),
            base_url: Some(parse_api_base_url(base_url)?.into()),
            access_token: String::new(),
            refresh_token: None,
            cloudaicompanion_project: None,
            quota_project_id: None,
            expires_at_ms: None,
            google_one_ai_credits_available: false,
        })
    }

    pub(crate) fn api_key_header(&self) -> Result<http::HeaderValue, &'static str> {
        let key = self.api_key.as_deref().ok_or("missing Gemini API key")?;
        let mut header = http::HeaderValue::from_str(key).map_err(|_| "invalid Gemini API key")?;
        header.set_sensitive(true);
        Ok(header)
    }

    #[must_use]
    pub fn access_secret(&self) -> SecretString {
        SecretString::from(self.access_token.clone())
    }

    #[must_use]
    pub fn refresh_secret(&self) -> Option<SecretString> {
        self.refresh_token
            .as_deref()
            .filter(|v| !v.is_empty())
            .map(|v| SecretString::from(v.to_owned()))
    }
}
