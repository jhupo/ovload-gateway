//! Cloud Code project discovery and bounded onboarding polls.

use std::time::Duration;

use super::rpc::{RpcFailure, cloudcode_post, read_json};
use crate::config::GeminiConfig;
use secrecy::SecretString;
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
    access_token: &SecretString,
    user_agent: &str,
) -> Result<Value, OnboardingError> {
    load_account_info_with_origin(client, config, access_token, user_agent)
        .await
        .map(|(_, doc)| doc)
}

async fn load_account_info_with_origin(
    client: &reqwest::Client,
    config: &GeminiConfig,
    access_token: &SecretString,
    user_agent: &str,
) -> Result<(String, Value), OnboardingError> {
    let candidates: Vec<String> = config.plan_origins().map(str::to_owned).collect();
    let count = candidates.len();
    for (index, origin) in candidates.into_iter().enumerate() {
        let has_alternate = index + 1 < count;
        let mut request = cloudcode_post(
            client,
            &format!("{origin}/v1internal:loadCodeAssist"),
            access_token,
            user_agent,
            &json!({ "metadata": { "ideType": "ANTIGRAVITY" } }),
        );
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

/// Resolve the Cloud Code project, allowing at most five onboarding attempts.
pub async fn resolve_or_onboard_project(
    client: &reqwest::Client,
    config: &GeminiConfig,
    access_token: &SecretString,
    existing_project: Option<&str>,
    user_agent: &str,
) -> Result<(String, Option<Value>), OnboardingError> {
    if let Some(project) = existing_project.filter(|p| !p.trim().is_empty()) {
        return Ok((project.to_owned(), None));
    }
    let (origin, doc) =
        load_account_info_with_origin(client, config, access_token, user_agent).await?;
    if let Some(project) = extract_project_id(&doc) {
        return Ok((project, Some(doc)));
    }

    let tiers = doc
        .get("allowedTiers")
        .and_then(Value::as_array);
    let consumer = doc.pointer("/currentTier/id").and_then(Value::as_str) == Some("free-tier")
        || (doc.get("paidTier").is_some_and(Value::is_object) && tiers.is_none_or(Vec::is_empty));
    let tier_id = tiers
        .and_then(|arr| {
            arr.iter()
                .find(|t| t.get("isDefault").and_then(Value::as_bool) == Some(true))
                .or_else(|| arr.first())
        })
        .and_then(|t| t.get("id"))
        .and_then(Value::as_str)
        .unwrap_or("free-tier");

    let transient = |failure: RpcFailure| {
        failure.transient_read()
            || matches!(failure.decision_status(), Some(408 | 429 | 500..=599))
    };
    let onboard_url = format!("{origin}/v1internal:onboardUser");
    let onboard_body = json!({
        "tierId": tier_id,
        "metadata": { "ideType": "ANTIGRAVITY" }
    });
    for attempt in 0..5_u64 {
        let resp = cloudcode_post(
            client,
            &onboard_url,
            access_token,
            user_agent,
            &onboard_body,
        )
        .send()
        .await;
        let (_, lro): (_, Value) = match read_json("onboardUser", resp).await {
            Ok(parsed) => parsed,
            Err(failure) if transient(failure) => {
                failure.at_origin(&origin).warn(None);
                if attempt < 4 {
                    tokio::time::sleep(Duration::from_secs(1 + attempt)).await;
                }
                continue;
            }
            Err(failure) => return Err(failure.at_origin(&origin).into()),
        };
        if lro.get("done").and_then(Value::as_bool) == Some(true)
            && let Some(project) = lro.get("response").and_then(extract_project_id)
        {
            let refreshed = if observed_plan(&doc).is_none() {
                match load_account_info(client, config, access_token, user_agent).await {
                    Ok(refreshed) => refreshed,
                    Err(OnboardingError::Upstream(failure)) if transient(failure) => {
                        failure.warn(None);
                        doc
                    }
                    Err(error) => return Err(error),
                }
            } else {
                doc
            };
            return Ok((project, Some(refreshed)));
        }
        if attempt < 4 {
            tokio::time::sleep(Duration::from_secs(1 + attempt)).await;
        }
    }
    if consumer {
        Ok((crate::config::CONSUMER_PROJECT_ID.to_owned(), Some(doc)))
    } else {
        Err(OnboardingError::ProjectUnavailable)
    }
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

    #[tokio::test]
    async fn onboarding_reuses_the_gzipped_account_info_for_plan_detection() {
        use std::io::Write as _;

        use crate::config::GATEWAY_USER_AGENT;
        use flate2::{Compression, write::GzEncoder};
        use wiremock::matchers::{header, method, path};
        use wiremock::{Mock, MockServer, ResponseTemplate};

        let server = MockServer::start().await;
        let mut config = GeminiConfig::default();
        config.control_plane.antigravity = server.uri();
        let mut encoder = GzEncoder::new(Vec::new(), Compression::default());
        encoder
            .write_all(br#"{"paidTier":{"name":"Google AI Pro"}}"#)
            .unwrap();
        Mock::given(method("POST"))
            .and(path("/v1internal:loadCodeAssist"))
            .and(header("user-agent", GATEWAY_USER_AGENT))
            .and(header("x-aicode-account-track", "consumer"))
            .and(header("accept-encoding", "gzip"))
            .respond_with(
                ResponseTemplate::new(200)
                    .set_body_raw(encoder.finish().unwrap(), "application/json")
                    .insert_header("content-encoding", "gzip"),
            )
            .expect(1)
            .mount(&server)
            .await;
        Mock::given(method("POST"))
            .and(path("/v1internal:onboardUser"))
            .and(header("accept-encoding", "gzip"))
            .respond_with(ResponseTemplate::new(200).set_body_json(json!({
                "done": true, "response": {"cloudaicompanionProject": "test-project"}
            })))
            .expect(1)
            .mount(&server)
            .await;

        let client = reqwest::Client::builder().no_proxy().build().unwrap();
        let token = SecretString::from("test-fixture".to_owned());
        let (project, account_info) = resolve_or_onboard_project(
            &client,
            &config,
            &token,
            None,
            GATEWAY_USER_AGENT,
        )
        .await
        .unwrap();
        assert_eq!(project, "test-project");
        assert_eq!(
            account_info.as_ref().and_then(observed_plan).as_deref(),
            Some("Google AI Pro")
        );
        let existing = resolve_or_onboard_project(
            &client,
            &config,
            &token,
            Some(&project),
            GATEWAY_USER_AGENT,
        )
        .await
        .unwrap();
        assert_eq!(existing, (project, None));
    }

    #[tokio::test(start_paused = true)]
    async fn onboarding_retries_service_errors_but_propagates_rejections() {
        use wiremock::matchers::{method, path};
        use wiremock::{Mock, MockServer, ResponseTemplate};

        for (status, account_info, calls) in [
            (400, json!({"currentTier":{"id":"free-tier"}}), 1),
            (401, json!({"currentTier":{"id":"free-tier"}}), 1),
            (403, json!({"currentTier":{"id":"free-tier"}}), 1),
            (503, json!({"allowedTiers":[{"id":"pro"}]}), 5),
            (503, json!({"currentTier":{"id":"free-tier"}}), 5),
        ] {
            let server = MockServer::start().await;
            let mut config = GeminiConfig::default();
            config.control_plane.antigravity = server.uri();
            Mock::given(method("POST"))
                .and(path("/v1internal:loadCodeAssist"))
                .respond_with(ResponseTemplate::new(200).set_body_json(&account_info))
                .expect(1)
                .mount(&server)
                .await;
            Mock::given(method("POST"))
                .and(path("/v1internal:onboardUser"))
                .respond_with(ResponseTemplate::new(status))
                .expect(calls)
                .mount(&server)
                .await;
            let client = reqwest::Client::builder().no_proxy().build().unwrap();
            let result = resolve_or_onboard_project(
                &client,
                &config,
                &SecretString::from("test-fixture".to_owned()),
                None,
                crate::profile::UA_LINUX_X64,
            )
            .await;
            if status != 503 {
                assert!(matches!(result, Err(OnboardingError::Upstream(failure)) if failure.http_status == Some(status)));
            } else if account_info.get("currentTier").is_some() {
                assert_eq!(result.unwrap().0, crate::config::CONSUMER_PROJECT_ID);
            } else {
                assert!(matches!(result, Err(OnboardingError::ProjectUnavailable)));
            }
            server.verify().await;
        }
    }

    #[tokio::test]
    async fn onboarding_propagates_follow_up_permission_denial() {
        use wiremock::matchers::{method, path};
        use wiremock::{Mock, MockServer, ResponseTemplate};

        let server = MockServer::start().await;
        let mut config = GeminiConfig::default();
        config.control_plane.antigravity = server.uri();
        Mock::given(method("POST"))
            .and(path("/v1internal:loadCodeAssist"))
            .respond_with(ResponseTemplate::new(200).set_body_json(json!({})))
            .up_to_n_times(1)
            .expect(1)
            .mount(&server)
            .await;
        Mock::given(method("POST"))
            .and(path("/v1internal:loadCodeAssist"))
            .respond_with(ResponseTemplate::new(403))
            .expect(1)
            .mount(&server)
            .await;
        Mock::given(method("POST"))
            .and(path("/v1internal:onboardUser"))
            .respond_with(ResponseTemplate::new(200).set_body_json(json!({
                "done": true,
                "response": {"cloudaicompanionProject": "test-project"},
            })))
            .expect(1)
            .mount(&server)
            .await;
        let client = reqwest::Client::builder().no_proxy().build().unwrap();
        let token = SecretString::from("test-fixture".to_owned());
        let result = resolve_or_onboard_project(
            &client, &config, &token, None, crate::profile::UA_LINUX_X64,
        ).await;
        assert!(matches!(result, Err(OnboardingError::Upstream(failure))
            if failure.rpc == "loadCodeAssist" && failure.decision_status() == Some(403)));
        server.verify().await;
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
