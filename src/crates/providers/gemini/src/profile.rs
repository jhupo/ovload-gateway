//! Antigravity CLI runtime client profile for Gemini OAuth requests.

use ovload_core::account::OpaqueProviderData;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

pub(crate) const DEFAULT_AGY_CLI_VERSION: &str = "1.5.21";
const DEFAULT_AGY_CL: &str = "1033148117";

pub(crate) const UA_WINDOWS_X64: &str = "antigravity/cli/1.5.21 (aidev_client; os_type=windows; arch=amd64; cl=1033148117; auth_method=consumer)";
pub(crate) const UA_MACOS_ARM64: &str = "antigravity/cli/1.5.21 (aidev_client; os_type=darwin; arch=arm64; cl=1033148117; auth_method=consumer)";
pub(crate) const UA_LINUX_X64: &str = "antigravity/cli/1.5.21 (aidev_client; os_type=linux; arch=amd64; cl=1033148117; auth_method=consumer)";

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub(crate) struct ProfileSelection {
    pub preset: String,
}

fn object(value: Value) -> OpaqueProviderData {
    OpaqueProviderData::new(value.as_object().cloned().unwrap_or_default())
}

#[must_use]
pub(crate) fn defaults() -> OpaqueProviderData {
    object(json!({ "preset": "windows-x64" }))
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
        "linux-x64" => UA_LINUX_X64,
        _ => UA_WINDOWS_X64,
    }
}

#[must_use]
pub(crate) fn resolve_user_agent(selection: Option<&OpaqueProviderData>) -> &'static str {
    selection
        .and_then(|value| parse(value).ok())
        .map_or(UA_WINDOWS_X64, |parsed| user_agent_for_preset(&parsed.preset))
}

#[must_use]
pub(crate) fn options() -> OpaqueProviderData {
    object(json!({
        "defaults": { "preset": "windows-x64" },
        "presets": [
            { "configuration": { "preset": "windows-x64" }, "automaticAvailable": true },
            { "configuration": { "preset": "macos-arm64" }, "automaticAvailable": true },
            { "configuration": { "preset": "linux-x64" }, "automaticAvailable": true }
        ],
        "latestVersion": DEFAULT_AGY_CLI_VERSION,
        "cl": DEFAULT_AGY_CL,
        "oauthOnly": true,
        "client": "Antigravity CLI"
    }))
}

pub(crate) fn preview(value: &OpaqueProviderData) -> Result<OpaqueProviderData, ()> {
    let selection = parse(value)?;
    let user_agent = user_agent_for_preset(&selection.preset);
    Ok(object(json!({
        "configuration": selection,
        "cliVersion": DEFAULT_AGY_CLI_VERSION,
        "latestVersion": DEFAULT_AGY_CLI_VERSION,
        "userAgent": user_agent,
        "versionSource": "official",
        "error": null,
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
    fn parses_presets_and_builds_expected_user_agents() {
        assert_eq!(resolve_user_agent(None), UA_WINDOWS_X64);
        assert_eq!(
            resolve_user_agent(Some(&object(json!({ "preset": "macos-arm64" })))),
            UA_MACOS_ARM64
        );
        assert_eq!(
            resolve_user_agent(Some(&object(json!({ "preset": "linux-x64" })))),
            UA_LINUX_X64
        );
        assert!(parse(&object(json!({ "preset": "unknown" }))).is_err());
        let preview_doc = preview(&defaults()).expect("default preview");
        assert_eq!(
            preview_doc.expose_to_provider()["userAgent"],
            UA_WINDOWS_X64
        );
    }
}
