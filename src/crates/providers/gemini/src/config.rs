//! Gemini Provider 运行配置

use std::path::Path;

use serde::{Deserialize, Serialize};

pub const SANDBOX_CLOUDCODE_PA_ORIGIN: &str = "https://daily-cloudcode-pa.sandbox.googleapis.com";
pub const PROD_CLOUDCODE_PA_ORIGIN: &str = "https://cloudcode-pa.googleapis.com";

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct GeminiConfig {
    pub sandbox_origin: String,
    pub production_origin: String,
    pub enable_google_one_ai_credits: bool,
    pub enable_telemetry: bool,
    pub enable_unleash_heartbeat: bool,
    pub max_pooled_h2_sessions: usize,
    pub thought_signature_ttl_seconds: u64,
}

impl Default for GeminiConfig {
    fn default() -> Self {
        Self {
            sandbox_origin: SANDBOX_CLOUDCODE_PA_ORIGIN.to_owned(),
            production_origin: PROD_CLOUDCODE_PA_ORIGIN.to_owned(),
            enable_google_one_ai_credits: true,
            enable_telemetry: true,
            enable_unleash_heartbeat: true,
            max_pooled_h2_sessions: 512,
            thought_signature_ttl_seconds: 7200,
        }
    }
}

impl GeminiConfig {
    pub fn resolve_and_validate(&mut self, _runtime_data_dir: &Path) -> Result<(), GeminiConfigError> {
        for origin in [&self.sandbox_origin, &self.production_origin] {
            let parsed = url::Url::parse(origin).map_err(|_| GeminiConfigError::InvalidOrigin)?;
            if parsed.scheme() != "https" || parsed.host_str().is_none() {
                return Err(GeminiConfigError::InvalidOrigin);
            }
        }
        if self.max_pooled_h2_sessions == 0 || self.max_pooled_h2_sessions > 8192 {
            return Err(GeminiConfigError::InvalidPoolSize);
        }
        if self.thought_signature_ttl_seconds == 0 {
            return Err(GeminiConfigError::InvalidTtl);
        }
        Ok(())
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, thiserror::Error)]
pub enum GeminiConfigError {
    #[error("gemini upstream origin must be a valid https URL")]
    InvalidOrigin,
    #[error("gemini H2 pool size must be within 1..=8192")]
    InvalidPoolSize,
    #[error("thought signature TTL must be positive")]
    InvalidTtl,
}
