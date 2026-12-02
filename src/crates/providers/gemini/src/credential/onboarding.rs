//! `loadCodeAssist` -> `onboardUser` LRO 有界轮询激活 `cloudaicompanionProject`

use std::time::Duration;

use crate::{config::GeminiConfig, credential::model::GeminiChannelKind};
use secrecy::{ExposeSecret, SecretString};
use serde_json::{Value, json};

#[derive(Debug, thiserror::Error)]
pub enum OnboardingError {
    #[error("loadCodeAssist transport failure")]
    Transport,
    #[error("project discovery returned HTTP {0}")]
    HttpStatus(u16),
    #[error("onboardUser did not yield cloudaicompanionProject within retry bound")]
    ProjectUnavailable,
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

pub(crate) fn transient_read_error(error: &reqwest::Error) -> bool {
    error.is_connect()
        || error.is_timeout()
        || error
            .status()
            .is_some_and(|s| matches!(s.as_u16(), 502..=504))
}

async fn load_account_info_with_origin(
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
            .header(reqwest::header::USER_AGENT, crate::config::GATEWAY_USER_AGENT)
            .json(&json!({ "metadata": {} }));
        if has_alternate {
            // Leave time in the ten-second plan refresh budget for a healthy origin.
            request = request.timeout(Duration::from_secs(3));
        }
        let res = match request
            .send()
            .await
            .and_then(reqwest::Response::error_for_status)
        {
            Ok(response) => require_success(response)?.json().await,
            Err(e) => Err(e),
        };
        match res {
            Ok(doc) => {
                validate_account_info(&doc)?;
                return Ok((origin, doc));
            }
            Err(e) if has_alternate && transient_read_error(&e) => continue,
            Err(e) => {
                return Err(e.status().map_or(OnboardingError::Transport, |s| {
                    OnboardingError::HttpStatus(s.as_u16())
                }));
            }
        }
    }
    Err(OnboardingError::Transport)
}

fn validate_account_info(doc: &Value) -> Result<(), OnboardingError> {
    let fields = doc.as_object().ok_or(OnboardingError::Transport)?;
    if let Some(error) = fields.get("error") {
        let status = error
            .get("code")
            .and_then(Value::as_u64)
            .filter(|code| (400..=599).contains(code));
        return Err(status.map_or(OnboardingError::Transport, |code| {
            OnboardingError::HttpStatus(code as u16)
        }));
    }
    Ok(())
}

pub fn tier_label(info: &Value, key: &str) -> Option<String> {
    let tier = info.get(key)?;
    ["name", "id"].into_iter().find_map(|field| {
        tier.get(field)?
            .as_str()
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(str::to_owned)
    })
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
        "metadata": {}
    });
    for attempt in 0..5_u64 {
        let resp = client
            .post(&onboard_url)
            .bearer_auth(access_token.expose_secret())
            .header(
                reqwest::header::USER_AGENT,
                crate::config::GATEWAY_USER_AGENT,
            )
            .json(&onboard_body)
            .send()
            .await
            .map_err(|_| OnboardingError::Transport)?;
        let lro: Value = require_success(resp)?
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

fn require_success(response: reqwest::Response) -> Result<reqwest::Response, OnboardingError> {
    if response.status().is_success() {
        Ok(response)
    } else {
        Err(OnboardingError::HttpStatus(response.status().as_u16()))
    }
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
    fn projectless_account_info_preserves_upstream_denials() {
        assert!(validate_account_info(&json!({"currentTier":{"id":"free-tier"}})).is_ok());
        assert!(matches!(
            validate_account_info(&json!({"error":{"code":403}})),
            Err(OnboardingError::HttpStatus(403))
        ));
        assert!(validate_account_info(&Value::Null).is_err());
    }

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
            let response = http::Response::builder().status(status).body("").unwrap();
            let error = reqwest::Response::from(response)
                .error_for_status()
                .unwrap_err();
            assert_eq!(transient_read_error(&error), expected, "HTTP {status}");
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
}
