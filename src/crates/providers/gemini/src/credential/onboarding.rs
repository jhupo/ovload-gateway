//! `loadCodeAssist` -> `onboardUser` LRO 有界轮询激活 `cloudaicompanionProject`

use std::time::Duration;

use secrecy::{ExposeSecret, SecretString};
use serde_json::{Value, json};

use crate::credential::model::GeminiChannelKind;

#[derive(Debug, thiserror::Error)]
pub enum OnboardingError {
    #[error("loadCodeAssist transport failure")]
    Transport,
    #[error("onboardUser did not yield cloudaicompanionProject within retry bound")]
    ProjectUnavailable,
}

/// 若凭据尚未绑定 `cloudaicompanionProject`，按有界轮询（最多 5 轮）激活项目 ID
pub async fn resolve_or_onboard_project(
    client: &reqwest::Client,
    origin: &str,
    channel: GeminiChannelKind,
    access_token: &SecretString,
    existing_project: Option<&str>,
) -> Result<String, OnboardingError> {
    if let Some(project) = existing_project.filter(|p| !p.trim().is_empty()) {
        return Ok(project.to_owned());
    }
    let load_url = format!("{origin}/v1internal:loadCodeAssist");
    let metadata = json!({
        "metadata": {
            "ideType": "IDE_UNSPECIFIED",
            "platform": "PLATFORM_UNSPECIFIED",
            "pluginType": "GEMINI",
        }
    });
    let resp = client
        .post(&load_url)
        .bearer_auth(access_token.expose_secret())
        .header(reqwest::header::USER_AGENT, channel.http_user_agent("onboarding"))
        .json(&metadata)
        .send()
        .await
        .map_err(|_| OnboardingError::Transport)?;
    let doc: Value = resp
        .json()
        .await
        .map_err(|_| OnboardingError::Transport)?;
    if let Some(project) = extract_project_id(&doc) {
        return Ok(project);
    }

    let tier_id = doc
        .get("allowedTiers")
        .and_then(Value::as_array)
        .and_then(|arr| arr.iter().find(|t| t.get("isDefault").and_then(Value::as_bool) == Some(true)).or_else(|| arr.first()))
        .and_then(|t| t.get("id"))
        .and_then(Value::as_str)
        .unwrap_or("free-tier");

    let onboard_url = format!("{origin}/v1internal:onboardUser");
    let onboard_body = json!({
        "tierId": tier_id,
        "metadata": {
            "ideType": "IDE_UNSPECIFIED",
            "platform": "PLATFORM_UNSPECIFIED",
            "pluginType": "GEMINI",
        }
    });
    for attempt in 0..5_u64 {
        let resp = client
            .post(&onboard_url)
            .bearer_auth(access_token.expose_secret())
            .header(reqwest::header::USER_AGENT, channel.http_user_agent("onboarding"))
            .json(&onboard_body)
            .send()
            .await
            .map_err(|_| OnboardingError::Transport)?;
        let lro: Value = resp
            .json()
            .await
            .map_err(|_| OnboardingError::Transport)?;
        if lro.get("done").and_then(Value::as_bool) == Some(true)
            && let Some(project) = lro.get("response").and_then(extract_project_id)
        {
            return Ok(project);
        }
        tokio::time::sleep(Duration::from_secs(1 + attempt)).await;
    }
    Err(OnboardingError::ProjectUnavailable)
}

fn extract_project_id(doc: &Value) -> Option<String> {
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
