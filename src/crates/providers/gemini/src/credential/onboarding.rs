//! `loadCodeAssist` -> `onboardUser` LRO 有界轮询激活 `cloudaicompanionProject`

use std::time::Duration;

use super::rpc::{RpcFailure, read_json};
use crate::{
    config::{AICODE_ACCOUNT_TRACK_CONSUMER, AICODE_ACCOUNT_TRACK_HEADER, GeminiConfig},
    credential::model::GeminiChannelKind,
};
use secrecy::{ExposeSecret, SecretString};
use serde_json::{Value, json};

#[derive(Debug, thiserror::Error)]
pub enum OnboardingError {
    #[error(transparent)]
    Upstream(#[from] RpcFailure),
    #[error("onboardUser did not yield cloudaicompanionProject within retry bound")]
    ProjectUnavailable,
}

impl From<OnboardingError> for RpcFailure {
    fn from(error: OnboardingError) -> Self {
        match error {
            OnboardingError::Upstream(failure) => failure,
            OnboardingError::ProjectUnavailable => {
                Self::new("onboardUser", None, "project_unavailable")
            }
        }
    }
}

pub async fn load_account_info(
    client: &reqwest::Client,
    config: &GeminiConfig,
    channel: GeminiChannelKind,
    access_token: &SecretString,
) -> Result<Value, OnboardingError> {
    load_account_info_with_origin(client, config, channel, access_token)
        .await
        .map(|(_, doc)| doc)
}

pub(crate) async fn load_account_info_with_origin(
    client: &reqwest::Client,
    config: &GeminiConfig,
    channel: GeminiChannelKind,
    access_token: &SecretString,
) -> Result<(String, Value), OnboardingError> {
    let candidates: Vec<String> = config.plan_origins(channel).map(str::to_owned).collect();
    let count = candidates.len();
    for (index, origin) in candidates.into_iter().enumerate() {
        let has_alternate = index + 1 < count;
        let mut request = client
            .post(format!("{origin}/v1internal:loadCodeAssist"))
            .bearer_auth(access_token.expose_secret())
            .header(
                reqwest::header::USER_AGENT,
                crate::config::GATEWAY_USER_AGENT,
            )
            .header(AICODE_ACCOUNT_TRACK_HEADER, AICODE_ACCOUNT_TRACK_CONSUMER)
            .json(&json!({ "metadata": { "ideType": "ANTIGRAVITY" } }));
        if has_alternate {
            // Leave time in the ten-second plan refresh budget for a healthy origin.
            request = request.timeout(Duration::from_secs(3));
        }
        match read_json::<serde_json::Map<String, Value>>("loadCodeAssist", request.send().await)
            .await
        {
            Ok((_, doc)) => return Ok((origin, Value::Object(doc))),
            Err(failure) if has_alternate && failure.transient_read() => continue,
            Err(failure) => return Err(failure.at_origin(&origin).into()),
        }
    }
    Err(RpcFailure::new("loadCodeAssist", None, "source_unavailable").into())
}

pub fn tier_label(info: &Value, key: &str) -> Option<String> {
    let tier = info.get(key)?;
    let field = |field: &str| {
        tier.get(field)?
            .as_str()
            .map(str::trim)
            .filter(|s| !s.is_empty())
    };
    field("name")
        .or_else(|| {
            Some(match field("id")? {
                "ws-gemini-teams-standard-tier" => "Team Standard",
                "ws-gemini-teams-premium-tier" => "Team Premium",
                id => id,
            })
        })
        .map(str::to_owned)
}

pub fn observed_plan(info: &Value) -> Option<String> {
    tier_label(info, "paidTier").or_else(|| tier_label(info, "currentTier"))
}

/// 若凭据尚未绑定 `cloudaicompanionProject`，按有界轮询（最多 5 轮）激活项目 ID
pub async fn resolve_or_onboard_project(
    client: &reqwest::Client,
    config: &GeminiConfig,
    channel: GeminiChannelKind,
    access_token: &SecretString,
    existing_project: Option<&str>,
) -> Result<String, OnboardingError> {
    if let Some(project) = existing_project.filter(|p| !p.trim().is_empty()) {
        return Ok(project.to_owned());
    }
    let (origin, doc) =
        load_account_info_with_origin(client, config, channel, access_token).await?;
    if let Some(project) = extract_project_id(&doc) {
        return Ok(project);
    }

    let tier_id = doc
        .get("allowedTiers")
        .and_then(Value::as_array)
        .and_then(|arr| {
            arr.iter()
                .find(|t| t.get("isDefault").and_then(Value::as_bool) == Some(true))
                .or_else(|| arr.first())
        })
        .and_then(|t| t.get("id"))
        .and_then(Value::as_str)
        .unwrap_or("free-tier");

    let onboard_url = format!("{origin}/v1internal:onboardUser");
    let onboard_body = json!({
        "tierId": tier_id,
        "metadata": { "ideType": "ANTIGRAVITY" }
    });
    for attempt in 0..5_u64 {
        let resp = client
            .post(&onboard_url)
            .bearer_auth(access_token.expose_secret())
            .header(
                reqwest::header::USER_AGENT,
                crate::config::GATEWAY_USER_AGENT,
            )
            .header(AICODE_ACCOUNT_TRACK_HEADER, AICODE_ACCOUNT_TRACK_CONSUMER)
            .json(&onboard_body)
            .send()
            .await;
        let (_, lro): (_, Value) = match read_json("onboardUser", resp).await {
            Ok(parsed) => parsed,
            Err(_) => return Ok(crate::config::CONSUMER_PROJECT_ID.to_owned()),
        };
        if lro.get("done").and_then(Value::as_bool) == Some(true)
            && let Some(project) = lro.get("response").and_then(extract_project_id)
        {
            return Ok(project);
        }
        tokio::time::sleep(Duration::from_secs(1 + attempt)).await;
    }
    Ok(crate::config::CONSUMER_PROJECT_ID.to_owned())
}

pub(crate) fn extract_project_id(doc: &Value) -> Option<String> {
    let field = doc.get("cloudaicompanionProject")?;
    if let Some(s) = field.as_str().filter(|v| !v.trim().is_empty()) {
        return Some(s.to_owned());
    }
    field
        .get("id")
        .and_then(Value::as_str)
        .filter(|v| !v.trim().is_empty())
        .map(str::to_owned)
}

#[cfg(test)]
mod plan_tests {
    use super::*;

    #[test]
    fn alternate_origins_are_limited_to_service_failures() {
        for (status, expected) in [
            (401, false),
            (403, false),
            (404, false),
            (429, false),
            (500, false),
            (502, true),
            (503, true),
            (504, true),
        ] {
            let failure = RpcFailure::new("loadCodeAssist", Some(status), "http_error");
            assert_eq!(failure.transient_read(), expected, "HTTP {status}");
        }
    }

    #[test]
    fn plan_uses_observed_membership() {
        assert_eq!(
            observed_plan(
                &json!({"paidTier":{"name":"Google AI Pro"},"currentTier":{"id":"standard-tier"}})
            )
            .as_deref(),
            Some("Google AI Pro")
        );
        assert_eq!(observed_plan(&json!({"allowedTiers":[{"id":"pro"}]})), None);
    }

    #[test]
    fn team_tiers_use_readable_labels_when_no_name_is_available() {
        let info = json!({
            "paidTier": {"name":" ","id":"ws-gemini-teams-standard-tier"},
            "currentTier": {"id":"ws-gemini-teams-premium-tier"},
            "namedTier": {"name":"Google Workspace","id":"ws-gemini-teams-standard-tier"},
            "otherTier": {"id":"standard-tier"},
        });
        for (key, label) in [
            ("paidTier", "Team Standard"),
            ("currentTier", "Team Premium"),
            ("namedTier", "Google Workspace"),
            ("otherTier", "standard-tier"),
        ] {
            assert_eq!(tier_label(&info, key).as_deref(), Some(label));
        }
    }
}
