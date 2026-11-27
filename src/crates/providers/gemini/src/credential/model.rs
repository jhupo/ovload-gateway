//! Gemini 双通道凭据信封（`antigravity` vs `geminicli`）

use secrecy::SecretString;
use serde::{Deserialize, Serialize};

/// 区分 Antigravity IDE 桌面通道与 Gemini CLI 通道
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum GeminiChannelKind {
    #[default]
    Antigravity,
    GeminiCli,
}

pub const ANTIGRAVITY_USER_AGENT: &str = "antigravity/1.107.0 windows/amd64";

impl GeminiChannelKind {
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Antigravity => "antigravity",
            Self::GeminiCli => "geminicli",
        }
    }

    #[must_use]
    pub const fn envelope_user_agent(self) -> &'static str {
        match self {
            Self::Antigravity => "antigravity",
            Self::GeminiCli => "gemini-cli",
        }
    }

    #[must_use]
    pub fn http_user_agent(self, model: &str) -> String {
        match self {
            Self::Antigravity => ANTIGRAVITY_USER_AGENT.to_owned(),
            Self::GeminiCli => format!("GeminiCLI/0.1.5/{model} (win32; x64)"),
        }
    }
}

/// 存储在 `provider_accounts` 加密凭据信封中的 Gemini 账号材料
#[derive(Clone, Serialize, Deserialize)]
pub struct GeminiCredentialEnvelope {
    #[serde(default = "default_schema_version")]
    pub schema_version: u32,
    #[serde(default)]
    pub channel_kind: GeminiChannelKind,
    pub access_token: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub refresh_token: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub cloudaicompanion_project: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub expires_at_ms: Option<i64>,
    #[serde(default)]
    pub google_one_ai_credits_available: bool,
}

const fn default_schema_version() -> u32 {
    2
}

impl std::fmt::Debug for GeminiCredentialEnvelope {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("GeminiCredentialEnvelope")
            .field("schema_version", &self.schema_version)
            .field("channel_kind", &self.channel_kind)
            .field("has_refresh_token", &self.refresh_token.is_some())
            .field(
                "has_project",
                &self.cloudaicompanion_project.as_deref().is_some_and(|p| !p.is_empty()),
            )
            .field(
                "google_one_ai_credits_available",
                &self.google_one_ai_credits_available,
            )
            .finish_non_exhaustive()
    }
}

impl GeminiCredentialEnvelope {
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
