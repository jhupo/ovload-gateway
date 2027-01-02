//! Antigravity CLI runtime client profile for Gemini OAuth requests.

use std::sync::RwLock;
use std::time::Duration;

use chrono::{DateTime, Utc};
use futures::StreamExt as _;
use ovload_core::account::OpaqueProviderData;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

pub(crate) const DEFAULT_AGY_CLI_VERSION: &str = "1.6.4";
const DEFAULT_AGY_CL: &str = "1051926885";
pub(crate) const GO_HTTP_CLIENT_UA: &str = "Go-http-client/1.1";
pub(crate) const GO_HTTP2_CLIENT_UA: &str = "Go-http-client/2.0";
const RELEASE_ENDPOINT: &str = "https://antigravity-cli-auto-updater-974169037036.us-central1.run.app/manifests/linux_amd64.json";
const MAX_RELEASE_BYTES: usize = 128 * 1024;
pub(crate) const CLI_RELEASE_POLL_INTERVAL: Duration = Duration::from_secs(24 * 60 * 60);

#[derive(Clone, Default)]
pub(crate) struct CliReleaseSnapshot {
    checked_at: Option<DateTime<Utc>>,
    latest_version: Option<String>,
    error: Option<&'static str>,
}

#[derive(Default)]
pub(crate) struct CliReleaseStatus(RwLock<CliReleaseSnapshot>);

impl CliReleaseStatus {
    pub(crate) fn snapshot(&self) -> CliReleaseSnapshot {
        self.0
            .read()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .clone()
    }

    pub(crate) async fn refresh(&self, client: &reqwest::Client) {
        let result = fetch_cli_version(client).await;
        let mut status = self
            .0
            .write()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        status.checked_at = Some(Utc::now());
        status.error = result.as_ref().err().copied();
        match result {
            Ok(version) => status.latest_version = Some(version),
            Err(error) => tracing::warn!(error, "Antigravity CLI release observation failed"),
        }
    }
}

async fn fetch_cli_version(client: &reqwest::Client) -> Result<String, &'static str> {
    let response = client
        .get(RELEASE_ENDPOINT)
        .header(reqwest::header::USER_AGENT, GO_HTTP2_CLIENT_UA)
        .header("accept", "application/json")
        .timeout(Duration::from_secs(30))
        .send()
        .await
        .and_then(reqwest::Response::error_for_status)
        .map_err(|_| "Antigravity CLI release request failed")?;
    let mut body = Vec::new();
    let mut stream = response.bytes_stream();
    while let Some(chunk) = stream.next().await {
        let chunk = chunk.map_err(|_| "Antigravity CLI release stream failed")?;
        if body.len().saturating_add(chunk.len()) > MAX_RELEASE_BYTES {
            return Err("Antigravity CLI release exceeded size limit");
        }
        body.extend_from_slice(&chunk);
    }
    parse_cli_version(&body)
}

fn parse_cli_version(body: &[u8]) -> Result<String, &'static str> {
    #[derive(Deserialize)]
    struct Manifest {
        version: String,
    }
    let Manifest { version } =
        serde_json::from_slice(body).map_err(|_| "Antigravity CLI release JSON invalid")?;
    let mut components = version.split('.');
    let valid_components = (0..3).all(|_| {
        components.next().is_some_and(|part| {
            !part.is_empty()
                && (part.len() == 1 || !part.starts_with('0'))
                && part.bytes().all(|byte| byte.is_ascii_digit())
        })
    });
    if !valid_components || components.next().is_some() {
        return Err("Antigravity CLI stable version invalid");
    }
    Ok(version)
}

pub(crate) const UA_WINDOWS_X64: &str = "antigravity/cli/1.6.4 (aidev_client; os_type=windows; arch=amd64; cl=1051926885; auth_method=consumer)";
pub(crate) const UA_MACOS_ARM64: &str = "antigravity/cli/1.6.4 (aidev_client; os_type=darwin; arch=arm64; cl=1051926885; auth_method=consumer)";
pub(crate) const UA_LINUX_X64: &str = "antigravity/cli/1.6.4 (aidev_client; os_type=linux; arch=amd64; cl=1051926885; auth_method=consumer)";

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub(crate) struct ProfileSelection {
    pub preset: String,
}

fn object(value: Value) -> OpaqueProviderData {
    OpaqueProviderData::new(value.as_object().cloned().unwrap_or_default())
}

#[must_use]
pub(crate) fn apply_account_os(os: ovload_core::account::ClientOsFamily) -> OpaqueProviderData {
    use ovload_core::account::ClientOsFamily;
    let preset = match os {
        ClientOsFamily::Windows => "windows-x64",
        ClientOsFamily::Macos => "macos-arm64",
        ClientOsFamily::Linux => "linux-x64",
    };
    object(json!({ "preset": preset }))
}

pub(crate) fn defaults() -> OpaqueProviderData {
    object(json!({ "preset": "linux-x64" }))
}

pub(crate) fn parse(value: &OpaqueProviderData) -> Result<ProfileSelection, ()> {
    let selection: ProfileSelection =
        serde_json::from_value(Value::Object(value.expose_to_provider().clone()))
            .map_err(|_| ())?;
    if !matches!(
        selection.preset.as_str(),
        "linux-x64" | "macos-arm64" | "windows-x64"
    ) {
        return Err(());
    }
    Ok(selection)
}

#[must_use]
pub(crate) fn user_agent_for_preset(preset: &str) -> &'static str {
    match preset {
        "macos-arm64" => UA_MACOS_ARM64,
        "windows-x64" => UA_WINDOWS_X64,
        _ => UA_LINUX_X64,
    }
}

#[must_use]
pub(crate) fn resolve_user_agent(selection: Option<&OpaqueProviderData>) -> &'static str {
    selection
        .and_then(|value| parse(value).ok())
        .map_or(UA_LINUX_X64, |parsed| user_agent_for_preset(&parsed.preset))
}

#[must_use]
pub(crate) fn options() -> OpaqueProviderData {
    object(json!({
        "defaults": defaults().expose_to_provider(),
        "presets": [
            { "configuration": { "preset": "windows-x64" }, "automaticAvailable": false },
            { "configuration": { "preset": "macos-arm64" }, "automaticAvailable": false },
            { "configuration": { "preset": "linux-x64" }, "automaticAvailable": false }
        ],
        "cl": DEFAULT_AGY_CL,
        "oauthOnly": true,
        "client": "Antigravity CLI"
    }))
}

pub(crate) fn preview(
    value: &OpaqueProviderData,
    release: &CliReleaseSnapshot,
) -> Result<OpaqueProviderData, ()> {
    let selection = parse(value)?;
    let user_agent = user_agent_for_preset(&selection.preset);
    Ok(object(json!({
        "configuration": selection,
        "clientIdentifier": "antigravity/cli",
        "cliVersion": DEFAULT_AGY_CLI_VERSION,
        "latestVersion": release.latest_version,
        "userAgent": user_agent,
        "versionSource": "bundled",
        "checkedAt": release.checked_at,
        "error": release.error,
        "headers": {
            "user-agent": user_agent,
            "content-type": "application/json"
        }
    })))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn account_os_user_agents() {
        use ovload_core::account::ClientOsFamily::*;
        for (os, expected) in [(Windows, UA_WINDOWS_X64), (Macos, UA_MACOS_ARM64), (Linux, UA_LINUX_X64)] {
            assert_eq!(resolve_user_agent(Some(&apply_account_os(os))), expected);
        }
    }

    #[test]
    fn parses_presets_and_builds_expected_user_agents() {
        assert_eq!(defaults().expose_to_provider()["preset"], "linux-x64");
        assert_eq!(
            options().expose_to_provider()["defaults"]["preset"],
            "linux-x64"
        );
        assert_eq!(resolve_user_agent(None), UA_LINUX_X64);
        assert_eq!(user_agent_for_preset("unknown"), UA_LINUX_X64);
        assert_eq!(
            resolve_user_agent(Some(&object(json!({ "preset": "macos-arm64" })))),
            UA_MACOS_ARM64
        );
        assert_eq!(
            resolve_user_agent(Some(&object(json!({ "preset": "windows-x64" })))),
            UA_WINDOWS_X64
        );
        assert!(parse(&object(json!({ "preset": "unknown" }))).is_err());
        let preview_doc =
            preview(&defaults(), &CliReleaseSnapshot::default()).expect("default preview");
        assert_eq!(preview_doc.expose_to_provider()["userAgent"], UA_LINUX_X64);
    }

    #[test]
    fn parses_stable_versions_from_the_official_manifest() {
        assert_eq!(
            parse_cli_version(br#"{"version":"1.6.2"}"#),
            Ok("1.6.2".to_owned())
        );
        for version in ["v1.6.2", "1.6.2-rc.1", "1..2", "1.06.2", "1.6.2.0"] {
            let manifest = json!({ "version": version });
            assert!(parse_cli_version(&serde_json::to_vec(&manifest).unwrap()).is_err());
        }
    }

    #[test]
    fn official_release_observation_keeps_the_bundled_version_and_build_together() {
        let latest_version = parse_cli_version(br#"{"version":"1.6.3"}"#).expect("stable release");
        let release = CliReleaseSnapshot {
            latest_version: Some(latest_version),
            ..Default::default()
        };
        let preview = preview(&defaults(), &release).expect("default preview");
        assert_eq!(preview.expose_to_provider()["latestVersion"], "1.6.3");
        assert_eq!(
            preview.expose_to_provider()["cliVersion"],
            DEFAULT_AGY_CLI_VERSION
        );
        assert_eq!(preview.expose_to_provider()["userAgent"], UA_LINUX_X64);
    }
}
