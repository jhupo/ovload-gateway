//! Gemini Provider 运行配置

use std::path::Path;

use crate::credential::model::GeminiChannelKind;
use serde::{Deserialize, Serialize};
pub const GATEWAY_USER_AGENT: &str = concat!("Ovload-Gateway/", env!("CARGO_PKG_VERSION"));

pub const SANDBOX_CLOUDCODE_PA_ORIGIN: &str = "https://daily-cloudcode-pa.sandbox.googleapis.com";
pub const PROD_CLOUDCODE_PA_ORIGIN: &str = "https://cloudcode-pa.googleapis.com";
pub const DAILY_CLOUDCODE_PA_ORIGIN: &str = "https://daily-cloudcode-pa.googleapis.com";

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct GeminiConfig {
    oauth_redirect_uri: Option<String>,
    pub control_plane: ControlPlaneOrigins,
    pub inference_origin: Option<String>,
    pub inference_failover_origin: Option<String>,
    pub enable_google_one_ai_credits: bool,
    pub max_pooled_h2_sessions: usize,
    pub thought_signature_ttl_seconds: u64,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct ControlPlaneOrigins {
    pub antigravity: String,
    pub gemini_cli: String,
}
impl Default for ControlPlaneOrigins {
    fn default() -> Self {
        Self {
            antigravity: DAILY_CLOUDCODE_PA_ORIGIN.into(),
            gemini_cli: PROD_CLOUDCODE_PA_ORIGIN.into(),
        }
    }
}

impl Default for GeminiConfig {
    fn default() -> Self {
        Self {
            oauth_redirect_uri: None,
            control_plane: ControlPlaneOrigins::default(),
            inference_origin: None,
            inference_failover_origin: None,
            enable_google_one_ai_credits: true,
            max_pooled_h2_sessions: 512,
            thought_signature_ttl_seconds: 7200,
        }
    }
}

impl GeminiConfig {
    /// The application passes the normalized deployment origin after API configuration validation.
    pub fn configure_oauth_origin(&mut self, origin: &str) {
        if self.oauth_redirect_uri.is_some() {
            return;
        }
        self.oauth_redirect_uri = url::Url::parse(origin)
            .ok()
            .filter(|url| {
                (url.scheme() == "https"
                    || (url.scheme() == "http"
                        && matches!(url.host_str(), Some("localhost" | "127.0.0.1" | "[::1]"))))
                    && url.host_str().is_some()
                    && url.username().is_empty()
                    && url.password().is_none()
                    && url.query().is_none()
                    && url.fragment().is_none()
                    && url.path() == "/"
            })
            .map(|url| format!("{}/auth/callback", url.origin().ascii_serialization()));
    }

    pub(crate) fn oauth_redirect_uri(&self) -> Option<&str> {
        self.oauth_redirect_uri.as_deref()
    }

    pub fn control_plane_origin(&self, channel: GeminiChannelKind) -> &str {
        match channel {
            GeminiChannelKind::Antigravity => &self.control_plane.antigravity,
            GeminiChannelKind::GeminiCli => &self.control_plane.gemini_cli,
        }
    }
    /// Only the built-in Antigravity endpoint family has implicit alternate origins.
    pub(crate) fn catalog_fallback(&self, channel: GeminiChannelKind) -> Option<&'static str> {
        (channel == GeminiChannelKind::Antigravity
            && self.control_plane_origin(channel) == DAILY_CLOUDCODE_PA_ORIGIN)
            .then_some(SANDBOX_CLOUDCODE_PA_ORIGIN)
    }

    pub(crate) fn plan_origins(&self, channel: GeminiChannelKind) -> impl Iterator<Item = &str> {
        let sandbox = self.catalog_fallback(channel);
        std::iter::once(self.control_plane_origin(channel))
            .chain(sandbox)
            .chain(sandbox.map(|_| PROD_CLOUDCODE_PA_ORIGIN))
    }

    pub(crate) fn inference_origins(&self, channel: GeminiChannelKind) -> (&str, Option<&str>) {
        let (default_primary, default_secondary) = match channel {
            GeminiChannelKind::Antigravity => {
                (DAILY_CLOUDCODE_PA_ORIGIN, SANDBOX_CLOUDCODE_PA_ORIGIN)
            }
            GeminiChannelKind::GeminiCli => (SANDBOX_CLOUDCODE_PA_ORIGIN, PROD_CLOUDCODE_PA_ORIGIN),
        };
        let primary = self.inference_origin.as_deref().unwrap_or(default_primary);
        let secondary = self
            .inference_failover_origin
            .as_deref()
            .or_else(|| (primary == default_primary).then_some(default_secondary))
            .filter(|secondary| *secondary != primary);
        (primary, secondary)
    }
    pub fn resolve_and_validate(
        &mut self,
        _runtime_data_dir: &Path,
    ) -> Result<(), GeminiConfigError> {
        if let Some(redirect) = &self.oauth_redirect_uri {
            let url = url::Url::parse(redirect).map_err(|_| GeminiConfigError::InvalidOrigin)?;
            if (url.scheme() != "https"
                && !(url.scheme() == "http"
                    && matches!(url.host_str(), Some("localhost" | "127.0.0.1" | "[::1]"))))
                || url.host_str().is_none()
                || !url.username().is_empty()
                || url.password().is_some()
                || url.query().is_some()
                || url.fragment().is_some()
            {
                return Err(GeminiConfigError::InvalidOrigin);
            }
        }
        for origin in [
            &mut self.control_plane.antigravity,
            &mut self.control_plane.gemini_cli,
        ]
        .into_iter()
        .chain(self.inference_origin.iter_mut())
        .chain(self.inference_failover_origin.iter_mut())
        {
            let parsed =
                url::Url::parse(origin.as_str()).map_err(|_| GeminiConfigError::InvalidOrigin)?;
            if parsed.scheme() != "https"
                || parsed.host_str().is_none()
                || !parsed.username().is_empty()
                || parsed.password().is_some()
                || parsed.query().is_some()
                || parsed.fragment().is_some()
                || parsed.path() != "/"
            {
                return Err(GeminiConfigError::InvalidOrigin);
            }
            *origin = parsed.origin().ascii_serialization();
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn default_endpoints_preserve_channel_and_operation_boundaries() {
        let config = GeminiConfig::default();
        let ag = GeminiChannelKind::Antigravity;
        let cli = GeminiChannelKind::GeminiCli;
        assert_eq!(
            config.plan_origins(ag).collect::<Vec<_>>(),
            [
                DAILY_CLOUDCODE_PA_ORIGIN,
                SANDBOX_CLOUDCODE_PA_ORIGIN,
                PROD_CLOUDCODE_PA_ORIGIN,
            ]
        );
        assert_eq!(
            config.plan_origins(cli).collect::<Vec<_>>(),
            [PROD_CLOUDCODE_PA_ORIGIN]
        );
        assert_eq!(
            config.inference_origins(ag),
            (DAILY_CLOUDCODE_PA_ORIGIN, Some(SANDBOX_CLOUDCODE_PA_ORIGIN))
        );
        assert_eq!(
            config.inference_origins(cli),
            (SANDBOX_CLOUDCODE_PA_ORIGIN, Some(PROD_CLOUDCODE_PA_ORIGIN))
        );
        assert_eq!(
            config.catalog_fallback(ag),
            Some(SANDBOX_CLOUDCODE_PA_ORIGIN)
        );
        assert_eq!(config.catalog_fallback(cli), None);
    }

    #[test]
    fn custom_upstreams_use_only_explicit_origins() {
        let mut config = GeminiConfig::default();
        let primary = "https://gateway.example";
        let secondary = "https://backup.example";
        let channel = GeminiChannelKind::Antigravity;
        config.control_plane.antigravity = primary.into();
        config.inference_origin = Some(primary.into());
        assert_eq!(config.plan_origins(channel).collect::<Vec<_>>(), [primary]);
        assert_eq!(config.catalog_fallback(channel), None);
        assert_eq!(config.inference_origins(channel), (primary, None));
        config.inference_failover_origin = Some(secondary.into());
        assert_eq!(
            config.inference_origins(channel),
            (primary, Some(secondary))
        );
        config.inference_failover_origin = Some(primary.into());
        assert_eq!(config.inference_origins(channel), (primary, None));
    }

    #[test]
    fn control_plane_configuration_cannot_change_inference() {
        let mut config: GeminiConfig = serde_json::from_value(serde_json::json!({
            "control_plane": {"antigravity": "https://catalog.example.test/"}
        }))
        .unwrap();
        config.resolve_and_validate(Path::new(".")).unwrap();
        assert_eq!(
            config.control_plane_origin(GeminiChannelKind::Antigravity),
            "https://catalog.example.test"
        );
        assert_eq!(
            config.inference_origin,
            GeminiConfig::default().inference_origin
        );
        assert!(
            serde_json::from_value::<GeminiConfig>(serde_json::json!({
                "sandbox_origin": "https://old.example.test"
            }))
            .is_err()
        );
        for invalid in [
            "http://catalog.test",
            "https://user@catalog.test",
            "https://catalog.test/path",
            "https://catalog.test/?a=b",
        ] {
            config.control_plane.antigravity = invalid.into();
            assert!(config.resolve_and_validate(Path::new(".")).is_err());
        }
    }
}

#[cfg(test)]
mod oauth_origin_tests {
    use super::GeminiConfig;

    #[test]
    fn configured_registered_callback_survives_origin_resolution() {
        let mut config: GeminiConfig = serde_json::from_value(serde_json::json!({
            "oauth_redirect_uri": "https://authorization.example/oauth-callback"
        }))
        .unwrap();
        config.configure_oauth_origin("https://gateway.example");
        config
            .resolve_and_validate(std::path::Path::new("."))
            .unwrap();
        assert_eq!(
            config.oauth_redirect_uri(),
            Some("https://authorization.example/oauth-callback")
        );
        for invalid in [
            "http://external.example/callback",
            "https://user@example/callback",
            "https://example/callback?code=secret",
            "https://example/callback#code",
        ] {
            config.oauth_redirect_uri = Some(invalid.into());
            assert!(
                config
                    .resolve_and_validate(std::path::Path::new("."))
                    .is_err()
            );
        }
    }

    #[test]
    fn callback_is_derived_only_from_a_registered_https_or_loopback_origin() {
        for origin in [
            "https://gateway.example",
            "http://127.0.0.1:8080",
            "http://[::1]:3000",
        ] {
            let mut config = GeminiConfig::default();
            config.configure_oauth_origin(origin);
            assert_eq!(
                config.oauth_redirect_uri().unwrap(),
                format!("{origin}/auth/callback")
            );
        }
        for origin in [
            "http://gateway.example",
            "https://user@gateway.example",
            "https://gateway.example/path",
            "https://gateway.example/?source=x",
        ] {
            let mut config = GeminiConfig::default();
            config.configure_oauth_origin(origin);
            assert!(config.oauth_redirect_uri().is_none());
        }
    }
}
