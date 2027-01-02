//! Claude Code CLI runtime fingerprint profile & official npm release synchronization.

use std::sync::RwLock;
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

use super::infrastructure_unavailable;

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

pub(crate) fn apply_account_os(
    profile: &OpaqueProviderData,
    os: ovload_core::account::ClientOsFamily,
) -> OpaqueProviderData {
    use ovload_core::account::ClientOsFamily;
    let preset = match os {
        ClientOsFamily::Windows => "windows-x64",
        ClientOsFamily::Macos => "macos-arm64",
        ClientOsFamily::Linux => "linux-x64",
    };
    let mut fields = profile.expose_to_provider().clone();
    fields.insert("preset".into(), json!(preset));
    OpaqueProviderData::new(fields)
}

#[test]
fn account_os_headers() {
    use ovload_core::account::ClientOsFamily::*;
    for (os, name, arch) in [(Windows, "Windows", "x64"), (Macos, "MacOS", "arm64"), (Linux, "Linux", "x64")] {
        let profile = apply_account_os(&defaults(), os);
        for messages in [true, false] {
            let mut headers = HeaderMap::new();
            apply_cli_headers(Some(&profile), &mut headers, messages).unwrap();
            assert_eq!(headers["x-stainless-os"], name);
            assert_eq!(headers["x-stainless-arch"], arch);
            assert_eq!(headers["user-agent"], format!("claude-cli/{DEFAULT_CLAUDE_CLI_VERSION} (external, cli)"));
        }
    }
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
    match (
        profile.version_mode.as_str(),
        profile.cli_version.as_deref(),
    ) {
        ("latest", None) => {}
        ("fixed", Some(ver)) if ver.len() <= 64 && semver::Version::parse(ver).is_ok() => {}
        _ => return Err(()),
    }
    Ok(profile)
}

pub(crate) fn options() -> OpaqueProviderData {
    let current = DEFAULT_CLAUDE_CLI_VERSION;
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
        DEFAULT_CLAUDE_CLI_VERSION.to_owned()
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
        "x-stainless-timeout": "600",
        "x-stainless-runtime-version": "v22.0.0",
        "x-stainless-package-version": "0.78.0",
        "anthropic-dangerous-direct-browser-access": "true",
    });
    Ok(object(json!({
        "configuration": selection,
        "clientIdentifier": "claude-cli",
        "cliVersion": version,
        "latestVersion": latest.then_some(release_status.latest_version.as_deref()).flatten(),
        "userAgent": user_agent,
        "versionSource": if latest { "bundled" } else { "custom" },
        "checkedAt": latest.then_some(release_status.checked_at).flatten(),
        "error": if latest { release_status.last_error.as_deref() } else { None },
        "headers": headers,
    })))
}

/// Applies consistent Claude Code CLI headers for OAuth requests (`/v1/oauth/token`,
/// `/api/oauth/profile`, `/api/oauth/usage`, `/v1/messages`, `/v1/models`),
/// merging any client-requested `anthropic-beta` flags cleanly without stripping OAuth betas.
pub(crate) fn apply_cli_headers(
    selection: Option<&OpaqueProviderData>,
    headers: &mut HeaderMap,
    messages: bool,
) -> Result<(), ProviderError> {
    let fallback = defaults();
    let cfg = selection.unwrap_or(&fallback);
    let parsed = parse(cfg).map_err(|_| infrastructure_unavailable())?;
    let (os, arch) = match parsed.preset.as_str() {
        "macos-arm64" => ("MacOS", "arm64"),
        "windows-x64" => ("Windows", "x64"),
        _ => ("Linux", "x64"),
    };
    let version = parsed.cli_version.as_deref().unwrap_or(DEFAULT_CLAUDE_CLI_VERSION);
    let user_agent = format!("claude-cli/{version} (external, cli)");
    headers.insert("user-agent", HeaderValue::from_str(&user_agent).map_err(|_| infrastructure_unavailable())?);
    headers.insert("x-app", HeaderValue::from_static("cli"));
    headers.insert("x-stainless-os", HeaderValue::from_static(os));
    headers.insert("x-stainless-arch", HeaderValue::from_static(arch));
    if !messages {
        headers.insert("anthropic-beta", HeaderValue::from_static("oauth-2025-04-20"));
        return Ok(());
    }
    for (name, val) in [
        ("x-stainless-lang", "js"),
        ("x-stainless-runtime", "node"),
        ("x-stainless-retry-count", "0"),
        ("x-stainless-timeout", "600"),
        ("x-stainless-runtime-version", "v22.0.0"),
        ("x-stainless-package-version", "0.78.0"),
        ("anthropic-dangerous-direct-browser-access", "true"),
    ] {
        headers.insert(
            reqwest::header::HeaderName::from_bytes(name.as_bytes()).map_err(|_| infrastructure_unavailable())?,
            HeaderValue::from_str(val).map_err(|_| infrastructure_unavailable())?,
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
        HeaderValue::from_str(&betas.join(",")).map_err(|_| infrastructure_unavailable())?,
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
    client: Client,
    endpoint: Url,
    status: RwLock<ClaudeCliReleaseSnapshot>,
}

#[derive(Deserialize)]
struct NpmReleaseDoc {
    version: String,
}

impl ClaudeCliReleaseService {
    pub(crate) fn new() -> Result<Self, ()> {
        let endpoint = Url::parse(CLAUDE_CODE_RELEASE_URL).map_err(|_| ())?;
        let builder = Client::builder()
            .use_rustls_tls()
            .https_only(true)
            .no_proxy()
            .redirect(Policy::none())
            .connect_timeout(Duration::from_secs(10))
            .timeout(Duration::from_secs(30));
        let client = super::network::build_custom_ca_client(builder).map_err(|_| ())?;
        Ok(Self {
            client,
            endpoint,
            status: RwLock::new(ClaudeCliReleaseSnapshot::default()),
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
                // Release discovery does not change the bundled wire fingerprint.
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
            .header(reqwest::header::USER_AGENT, "npm/10.9.0")
            .header(reqwest::header::ACCEPT, "application/json")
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
