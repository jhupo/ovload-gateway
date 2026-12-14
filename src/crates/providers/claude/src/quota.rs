//! Claude OAuth quota snapshots via `/api/oauth/usage` using unified CLI fingerprint headers.

use chrono::{DateTime, Utc};
use ovload_admin::model::provider_credentials::{
    ProviderQuota, ProviderQuotaRequest, ProviderQuotaWindow, ProviderQuotaWindowRole,
    QuotaLocalUsageAttribution,
};
use ovload_admin::ports::provider::{ProviderAdminError, ProviderAdminErrorKind};
use ovload_core::account::{OpaqueProviderData, QuotaObservation, QuotaWriteOutcome};
use reqwest::header::HeaderValue;
use serde_json::{Value, json};

use super::network::{account_client, bounded_body, build_claude_headers, endpoint};
use super::{ClaudeCredential, ClaudeProvider};

fn fail(kind: ProviderAdminErrorKind) -> ProviderAdminError {
    ProviderAdminError::new(kind)
}

pub(crate) fn project_claude_quota(
    value: &Value,
    observed: Option<DateTime<Utc>>,
) -> Result<ProviderQuota, ProviderAdminError> {
    let mut windows = Vec::new();
    for (key, label, seconds, role) in [
        (
            "five_hour",
            "5h",
            18_000,
            Some(ProviderQuotaWindowRole::Primary),
        ),
        (
            "seven_day",
            "7d",
            604_800,
            Some(ProviderQuotaWindowRole::Secondary),
        ),
        ("seven_day_sonnet", "Sonnet · 7d", 604_800, None),
        ("seven_day_opus", "Opus · 7d", 604_800, None),
        ("seven_day_oauth_apps", "OAuth · 7d", 604_800, None),
    ] {
        let Some(row) = value.get(key).filter(|row| row.is_object()) else {
            continue;
        };
        let used = row
            .get("utilization")
            .and_then(Value::as_f64)
            .filter(|v| v.is_finite() && *v >= 0.0);
        let reset = row
            .get("resets_at")
            .and_then(Value::as_str)
            .and_then(|s| DateTime::parse_from_rfc3339(s).ok())
            .map(|t| t.with_timezone(&Utc));
        if used.is_none() && reset.is_none() {
            continue;
        }
        let mut window = ProviderQuotaWindow {
            key: key.to_owned(),
            group: "subscription".into(),
            label: label.to_owned(),
            limit_id: None,
            limit_name: None,
            role,
            local_usage_attribution: if role.is_some() {
                QuotaLocalUsageAttribution::AccountWide
            } else {
                QuotaLocalUsageAttribution::Unavailable
            },
            window_seconds: Some(seconds),
            used_percent: used,
            reset_at: reset,
            limit_reached: used.is_some_and(|v| v >= 100.0),
            local_usage: None,
            provider_data: None,
        };
        window.window_seconds = Some(seconds);
        windows.push(window);
    }
    if windows.is_empty() {
        return Err(fail(ProviderAdminErrorKind::BadGateway));
    }
    Ok(ProviderQuota {
        plan_type: None,
        observed_at: observed,
        refresh_token_expires_at: None,
        limit_reached: windows.iter().any(|w| w.limit_reached),
        windows,
        credits: None,
        provider_data: None,
    })
}

impl ClaudeProvider {
    pub(crate) async fn fetch_quota(
        &self,
        request: ProviderQuotaRequest,
    ) -> Result<ProviderQuota, ProviderAdminError> {
        let mut account = self
            .account(&request.account_id)
            .await
            .map_err(|_| fail(ProviderAdminErrorKind::NotFound))?;
        if account.authentication_kind() != "oauth" {
            return Err(fail(ProviderAdminErrorKind::Unsupported));
        }
        if !request.refresh {
            let snapshots = self
                .ports
                .accounts()
                .get_quotas(std::slice::from_ref(account.id()))
                .await
                .map_err(|_| fail(ProviderAdminErrorKind::Unavailable))?;
            if let Some(snapshot) = snapshots.into_iter().find(|s| {
                s.account_id == *account.id() && s.expected_revision == account.revision()
            }) {
                let value = Value::Object(snapshot.quota.expose_to_provider().clone());
                if value.get("native_quota_version") == Some(&json!(1)) {
                    return project_claude_quota(
                        &value["usage"],
                        Some(snapshot.observed_at.into()),
                    );
                }
            }
            return Ok(ProviderQuota {
                plan_type: None,
                observed_at: None,
                refresh_token_expires_at: None,
                windows: Vec::new(),
                credits: None,
                limit_reached: false,
                provider_data: None,
            });
        }
        let _slot = self
            .catalog_capacity
            .try_acquire()
            .map_err(|_| fail(ProviderAdminErrorKind::Unavailable))?;
        account = self
            .fresh_account(account)
            .await
            .map_err(|_| fail(ProviderAdminErrorKind::BadGateway))?;
        let loaded = self
            .ports
            .accounts()
            .load_credential(account.id(), account.revision())
            .await
            .map_err(|_| fail(ProviderAdminErrorKind::Unavailable))?;
        let credential = ClaudeCredential::decode(loaded.credential.expose_to_provider())
            .map_err(|_| fail(ProviderAdminErrorKind::BadGateway))?;

        let mut url = endpoint(&credential, "messages")
            .map_err(|_| fail(ProviderAdminErrorKind::BadGateway))?;
        url.set_path("/api/oauth/usage");
        let client = account_client(&account, &url)
            .await
            .map_err(|_| fail(ProviderAdminErrorKind::BadGateway))?;
        let mut headers = build_claude_headers(&self.profile, None, &credential)
            .map_err(|_| fail(ProviderAdminErrorKind::BadGateway))?;
        headers.insert(
            reqwest::header::ACCEPT,
            HeaderValue::from_static("application/json"),
        );
        let response = tokio::time::timeout(
            std::time::Duration::from_secs(30),
            client.get(url).headers(headers).send(),
        )
        .await
        .map_err(|_| fail(ProviderAdminErrorKind::BadGateway))?
        .map_err(|_| fail(ProviderAdminErrorKind::BadGateway))?;
        if !response.status().is_success() {
            return Err(fail(ProviderAdminErrorKind::BadGateway));
        }
        let bytes = bounded_body(response, 2 * 1024 * 1024)
            .await
            .map_err(|_| fail(ProviderAdminErrorKind::BadGateway))?;
        let document: Value =
            serde_json::from_slice(&bytes).map_err(|_| fail(ProviderAdminErrorKind::BadGateway))?;

        let current = self
            .account(account.id())
            .await
            .map_err(|_| fail(ProviderAdminErrorKind::NotFound))?;
        if current.revision() != account.revision()
            || super::network::egress_fingerprint(&current)
                != super::network::egress_fingerprint(&account)
        {
            return Err(fail(ProviderAdminErrorKind::Conflict));
        }
        let observed_at = std::time::SystemTime::now();
        let result = project_claude_quota(&document, Some(observed_at.into()))?;
        let value = json!({ "native_quota_version": 1, "usage": document });
        let outcome = self
            .ports
            .accounts()
            .compare_and_swap_quota(QuotaObservation {
                account_id: account.id().clone(),
                expected_revision: account.revision(),
                quota: OpaqueProviderData::new(
                    value
                        .as_object()
                        .cloned()
                        .ok_or_else(|| fail(ProviderAdminErrorKind::BadGateway))?,
                ),
                plan_type: None,
                observed_at,
                state: account.quota(),
            })
            .await
            .map_err(|_| fail(ProviderAdminErrorKind::Unavailable))?;
        if outcome == QuotaWriteOutcome::Conflict {
            return Err(fail(ProviderAdminErrorKind::Conflict));
        }
        Ok(result)
    }
}
