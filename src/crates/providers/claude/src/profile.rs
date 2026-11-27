//! Claude Code CLI runtime fingerprint profile & official npm release synchronization.

use std::sync::{Arc, RwLock};
use std::time::Duration;

use chrono::{DateTime, Utc};
use futures::StreamExt as _;
use ovload_core::account::OpaqueProviderData;
use ovload_core::error::ProviderError;
use reqwest::header::{HeaderMap, HeaderValue};
use reqwest::{Client, redirect::Policy};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use url::Url;

use super::invalid;

pub(crate) const CLAUDE_CODE_RELEASE_URL: &str =
    "https://registry.npmjs.org/@anthropic-ai/claude-code/latest";
pub(crate) const CLAUDE_CODE_RELEASE_POLL_INTERVAL: Duration = Duration::from_secs(24 * 60 * 60);
const DEFAULT_CLAUDE_CLI_VERSION: &str = "2.1.318";
const MAX_RELEASE_BYTES: usize = 64 * 1024;
pub(crate) const BASELINE_OAUTH_BETAS: &[&str] = &[
    "claude-code-20250219",
    "oauth-2025-04-20",
    "interleaved-thinking-2025-05-14",
    "fine-grained-tool-streaming-2025-05-14",
];

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub(crate) struct ClaudeWireProfile {
    pub cli_version: String,
    pub verified_at: DateTime<Utc>,
}

impl Default for ClaudeWireProfile {
    fn default() -> Self {
        Self {
            cli_version: DEFAULT_CLAUDE_CLI_VERSION.to_owned(),
            verified_at: DateTime::UNIX_EPOCH + chrono::Duration::seconds(1_788_105_600),
        }
    }
}

#[derive(Debug, Clone)]
pub(crate) struct ClaudeWireProfileState(Arc<RwLock<ClaudeWireProfile>>);

impl ClaudeWireProfileState {
    #[must_use]
    pub(crate) fn new(profile: ClaudeWireProfile) -> Self {
        Self(Arc::new(RwLock::new(profile)))
    }

    #[must_use]
    pub(crate) fn snapshot(&self) -> ClaudeWireProfile {
        self.0
            .read()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .clone()
    }

    #[must_use]
    pub(crate) fn cli_version(&self) -> String {
        self.snapshot().cli_version
    }

    pub(crate) fn update_version(&self, version: &str) {
        let mut guard = self
            .0
            .write()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        if guard.cli_version != version {
            guard.cli_version = version.to_owned();
            guard.verified_at = Utc::now();
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub(crate) struct ProfileSelection {
    pub preset: String,
    #[serde(default = "default_version_mode")]
    pub version_mode: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub cli_version: Option<String>,
}

fn default_version_mode() -> String {
    "latest".to_owned()
}

pub(crate) fn defaults() -> OpaqueProviderData {
    object(json!({ "preset": "linux-x64", "versionMode": "latest" }))
}

pub(crate) fn object(value: Value) -> OpaqueProviderData {
    OpaqueProviderData::new(value.as_object().cloned().unwrap_or_default())
}

pub(crate) fn parse(value: &OpaqueProviderData) -> Result<ProfileSelection, ()> {
    let profile: ProfileSelection =
        serde_json::from_value(Value::Object(value.expose_to_provider().clone()))
            .map_err(|_| ())?;
    if !matches!(
        profile.preset.as_str(),
        "linux-x64" | "macos-arm64" | "windows-x64"
    ) {
        return Err(());
    }
    match (profile.version_mode.as_str(), profile.cli_version.as_deref()) {
        ("latest", None) => {}
        ("fixed", Some(ver)) if ver.len() <= 64 && semver::Version::parse(ver).is_ok() => {}
        _ => return Err(()),
    }
    Ok(profile)
}

pub(crate) fn options(state: &ClaudeWireProfileState) -> OpaqueProviderData {
    let current = state.snapshot().cli_version;
    object(json!({
        "defaults": { "preset": "linux-x64", "versionMode": "latest" },
        "presets": [
            { "configuration": { "preset": "linux-x64", "versionMode": "latest" }, "automaticAvailable": true },
            { "configuration": { "preset": "macos-arm64", "versionMode": "latest" }, "automaticAvailable": true },
            { "configuration": { "preset": "windows-x64", "versionMode": "latest" }, "automaticAvailable": true }
        ],
        "latestVersion": current,
        "oauthOnly": true,
        "client": "Claude Code"
    }))
}

pub(crate) fn preview(
    state: &ClaudeWireProfileState,
    release_status: &ClaudeCliReleaseSnapshot,
    value: &OpaqueProviderData,
) -> Result<OpaqueProviderData, ()> {
    let selection = parse(value)?;
    let (os, arch) = match selection.preset.as_str() {
        "macos-arm64" => ("MacOS", "arm64"),
        "windows-x64" => ("Windows", "x64"),
        _ => ("Linux", "x64"),
    };
    let latest = selection.version_mode == "latest";
    let version = if latest {
        state.cli_version()
    } else {
        selection.cli_version.clone().ok_or(())?
    };
    let user_agent = format!("claude-cli/{version} (external, cli)");
    let headers = json!({
        "user-agent": user_agent,
        "x-app": "cli",
        "anthropic-beta": BASELINE_OAUTH_BETAS.join(","),
        "x-stainless-os": os,
        "x-stainless-arch": arch,
        "x-stainless-lang": "js",
        "x-stainless-runtime": "node",
        "x-stainless-retry-count": "0",
        "x-stainless-timeout": "60",
    });
    Ok(object(json!({
        "configuration": selection,
        "cliVersion": version,
        "latestVersion": latest.then_some(release_status.latest_version.as_deref()).flatten(),
        "userAgent": user_agent,
        "versionSource": if latest { "official" } else { "custom" },
        "checkedAt": latest.then_some(release_status.checked_at).flatten(),
        "error": if latest { release_status.last_error.as_deref() } else { None },
        "headers": headers,
    })))
}

/// Applies consistent Claude Code CLI headers for OAuth requests (`/v1/oauth/token`,
/// `/api/oauth/profile`, `/api/oauth/usage`, `/v1/messages`, `/v1/models`),
/// merging any client-requested `anthropic-beta` flags cleanly without stripping OAuth betas.
pub(crate) fn apply_cli_headers(
    state: &ClaudeWireProfileState,
    selection: Option<&OpaqueProviderData>,
    headers: &mut HeaderMap,
) -> Result<(), ProviderError> {
    let fallback = defaults();
    let cfg = selection.unwrap_or(&fallback);
    let parsed = parse(cfg).map_err(|_| invalid())?;
    let (os, arch) = match parsed.preset.as_str() {
        "macos-arm64" => ("MacOS", "arm64"),
        "windows-x64" => ("Windows", "x64"),
        _ => ("Linux", "x64"),
    };
    let version = if parsed.version_mode == "latest" {
        state.cli_version()
    } else {
        parsed.cli_version.unwrap_or_else(|| state.cli_version())
    };
    let user_agent = format!("claude-cli/{version} (external, cli)");
    for (name, val) in [
        ("user-agent", user_agent.as_str()),
        ("x-app", "cli"),
        ("x-stainless-os", os),
        ("x-stainless-arch", arch),
        ("x-stainless-lang", "js"),
        ("x-stainless-runtime", "node"),
        ("x-stainless-retry-count", "0"),
        ("x-stainless-timeout", "60"),
    ] {
        headers.insert(
            reqwest::header::HeaderName::from_bytes(name.as_bytes()).map_err(|_| invalid())?,
            HeaderValue::from_str(val).map_err(|_| invalid())?,
        );
    }

    let mut betas: Vec<String> = BASELINE_OAUTH_BETAS
        .iter()
        .map(|s| (*s).to_owned())
        .collect();
    if let Some(existing) = headers.get("anthropic-beta").and_then(|v| v.to_str().ok()) {
        for flag in existing.split(',').map(str::trim).filter(|s| !s.is_empty()) {
            if !betas.iter().any(|b| b == flag) {
                betas.push(flag.to_owned());
            }
        }
    }
    headers.insert(
        "anthropic-beta",
        HeaderValue::from_str(&betas.join(",")).map_err(|_| invalid())?,
    );
    Ok(())
}

#[derive(Debug, Clone, Default)]
pub(crate) struct ClaudeCliReleaseSnapshot {
    pub checked_at: Option<DateTime<Utc>>,
    pub latest_version: Option<String>,
    pub last_error: Option<String>,
}

pub(crate) struct ClaudeCliReleaseService {
    profile: ClaudeWireProfileState,
    client: Client,
    endpoint: Url,
    status: Arc<RwLock<ClaudeCliReleaseSnapshot>>,
}

#[derive(Deserialize)]
struct NpmReleaseDoc {
    version: String,
}

impl ClaudeCliReleaseService {
    pub(crate) fn new(profile: ClaudeWireProfileState) -> Result<Self, ()> {
        let endpoint = Url::parse(CLAUDE_CODE_RELEASE_URL).map_err(|_| ())?;
        let mut builder = Client::builder()
            .use_rustls_tls()
            .https_only(true)
            .no_proxy()
            .redirect(Policy::none())
            .connect_timeout(Duration::from_secs(10))
            .timeout(Duration::from_secs(30));
        if let Ok(path) = std::env::var("OVLOAD_SSL_CERT_FILE")
            && !path.trim().is_empty()
        {
            let pem = std::fs::read(&path).map_err(|_| ())?;
            let cert = reqwest::Certificate::from_pem(&pem).map_err(|_| ())?;
            builder = builder.add_root_certificate(cert);
        }
        let client = builder.build().map_err(|_| ())?;
        Ok(Self {
            profile,
            client,
            endpoint,
            status: Arc::new(RwLock::new(ClaudeCliReleaseSnapshot::default())),
        })
    }

    pub(crate) fn status_snapshot(&self) -> ClaudeCliReleaseSnapshot {
        self.status
            .read()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .clone()
    }

    pub(crate) async fn refresh(&self) -> Result<String, &'static str> {
        let checked_at = Utc::now();
        let res = self.fetch_latest().await;
        let mut status = self
            .status
            .write()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        status.checked_at = Some(checked_at);
        match res {
            Ok(version) => {
                self.profile.update_version(&version);
                status.latest_version = Some(version.clone());
                status.last_error = None;
                Ok(version)
            }
            Err(err_msg) => {
                status.last_error = Some(err_msg.to_owned());
                Err(err_msg)
            }
        }
    }

    async fn fetch_latest(&self) -> Result<String, &'static str> {
        let response = self
            .client
            .get(self.endpoint.clone())
            .send()
            .await
            .map_err(|_| "claude-code npm release request failed")?;
        if !response.status().is_success() {
            return Err("claude-code npm release returned non-2xx status");
        }
        if response
            .content_length()
            .is_some_and(|n| n > MAX_RELEASE_BYTES as u64)
        {
            return Err("claude-code npm release exceeded size limit");
        }
        let mut body = Vec::new();
        let mut stream = response.bytes_stream();
        while let Some(chunk) = stream.next().await {
            let chunk = chunk.map_err(|_| "claude-code npm release stream failed")?;
            if body
                .len()
                .checked_add(chunk.len())
                .is_none_or(|n| n > MAX_RELEASE_BYTES)
            {
                return Err("claude-code npm release exceeded size limit");
            }
            body.extend_from_slice(&chunk);
        }
        let doc: NpmReleaseDoc =
            serde_json::from_slice(&body).map_err(|_| "claude-code npm release JSON invalid")?;
        if semver::Version::parse(&doc.version).is_err() {
            return Err("claude-code npm version invalid");
        }
        Ok(doc.version)
    }
}
