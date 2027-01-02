//! Claude OAuth quota snapshots via `/api/oauth/usage` using unified CLI fingerprint headers.

use std::collections::BTreeMap;
use std::sync::{Arc, Weak};
use std::time::{Duration, SystemTime};

use chrono::{DateTime, Utc};
use ovload_admin::model::provider_credentials::{
    ProviderQuota, ProviderQuotaRequest, ProviderQuotaWindow, ProviderQuotaWindowRole,
    QuotaLocalUsageAttribution,
};
use ovload_admin::ports::provider::{ProviderAdminError, ProviderAdminErrorKind};
use ovload_core::account::{
    OpaqueProviderData, ProviderAccountId, QuotaEvidence, QuotaObservation, QuotaState,
    QuotaWriteOutcome,
};
use ovload_core::provider_ports::{ProviderCooldownScope, ProviderScopedCooldown};
use serde_json::{Value, json};
use tokio::sync::{Mutex, OwnedMutexGuard};

use super::admin::admin_request_error;
use super::network::{account_client, bounded_body, build_claude_headers, status_error};
use super::{ClaudeCredential, ClaudeProvider};

pub(super) type QuotaPersistenceLocks = Mutex<BTreeMap<ProviderAccountId, Weak<Mutex<()>>>>;

async fn lock_quota_persistence(
    locks: &QuotaPersistenceLocks,
    account_id: &ProviderAccountId,
) -> OwnedMutexGuard<()> {
    let lock = {
        let mut locks = locks.lock().await;
        locks.retain(|_, lock| lock.strong_count() != 0);
        let entry = locks.entry(account_id.clone()).or_default();
        entry.upgrade().unwrap_or_else(|| {
            let lock = Arc::new(Mutex::new(()));
            *entry = Arc::downgrade(&lock);
            lock
        })
    };
    lock.lock_owned().await
}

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
        ("seven_day_sonnet", "Sonnet / 7d", 604_800, None),
        ("seven_day_opus", "Opus / 7d", 604_800, None),
        ("seven_day_oauth_apps", "OAuth / 7d", 604_800, None),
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
        let window = ProviderQuotaWindow {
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
        if request.refresh {
            return tokio::time::timeout(Duration::from_secs(30), self.fetch_quota_inner(request))
                .await
                .map_err(|_| {
                    fail(ProviderAdminErrorKind::Unavailable)
                        .with_public_message("Claude quota request timed out; retry later")
                })?;
        }
        self.fetch_quota_inner(request).await
    }

    async fn fetch_quota_inner(
        &self,
        request: ProviderQuotaRequest,
    ) -> Result<ProviderQuota, ProviderAdminError> {
        let _quota_guard = if request.refresh {
            Some(lock_quota_persistence(&self.quota_persistence_locks, &request.account_id).await)
        } else {
            None
        };
        let account = self
            .account(&request.account_id)
            .await
            .map_err(|_| fail(ProviderAdminErrorKind::NotFound))?;
        let oauth = account.authentication_kind() == "oauth";
        if !request.refresh {
            if oauth {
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
                        let mut quota = project_claude_quota(&value["usage"], Some(snapshot.observed_at.into()))?;
                        quota.plan_type = account.plan_type().map(str::to_owned);
                        return Ok(quota);
                    }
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
        if !oauth {
            return Err(fail(ProviderAdminErrorKind::Unsupported));
        }
        let _slot = self
            .quota_capacity
            .acquire()
            .await
            .map_err(|_| fail(ProviderAdminErrorKind::Unavailable))?;
        let mut account = self.fresh_account(account).await.map_err(admin_request_error)?;
        let url = reqwest::Url::parse("https://api.anthropic.com/api/oauth/usage")
            .expect("valid Claude quota URL");
        let profile = self.active_request_profile().await.map_err(admin_request_error)?;
        let mut retried = false;
        let (document, observed_at) = loop {
            let loaded = self.ports.accounts().load_credential(account.id(), account.revision())
                .await.map_err(|_| fail(ProviderAdminErrorKind::Unavailable))?;
            let credential = ClaudeCredential::decode(loaded.credential.expose_to_provider())
                .map_err(admin_request_error)?;
            let client = account_client(&account, &url).await.map_err(admin_request_error)?;
            let headers = build_claude_headers(
                loaded.account.os_persona().effective_os(),
                profile.as_ref(),
                &credential,
                false,
            )
            .map_err(admin_request_error)?;
            let response = client.get(url.clone()).headers(headers).send().await.map_err(|_| {
                fail(ProviderAdminErrorKind::BadGateway)
                    .with_public_message("Claude quota request failed; retry later")
            })?;
            // Order observations by response arrival, not body or persistence latency.
            let observed_at = SystemTime::now();
            if response.status() == reqwest::StatusCode::UNAUTHORIZED && !retried {
                drop(response);
                account = self.refresh_account(&account, true).await.map_err(admin_request_error)?;
                retried = true;
                continue;
            }
            if !response.status().is_success() {
                return Err(admin_request_error(status_error(response).await));
            }
            let bytes = bounded_body(response, 2 * 1024 * 1024).await.map_err(admin_request_error)?;
            let document = serde_json::from_slice::<Value>(&bytes)
                .map_err(|_| fail(ProviderAdminErrorKind::BadGateway))?;
            break (document, observed_at);
        };

        let mut result = project_claude_quota(&document, Some(observed_at.into()))?;
        result.plan_type = account.plan_type().map(str::to_owned);
        let value = json!({ "native_quota_version": 1, "usage": document });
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
                state: quota_state(&result.windows, current.quota(), observed_at),
            })
            .await
            .map_err(|_| fail(ProviderAdminErrorKind::Unavailable))?;
        if outcome == QuotaWriteOutcome::Conflict {
            return Err(fail(ProviderAdminErrorKind::Conflict));
        }
        for window in &result.windows {
            let group = match window.key.as_str() {
                "seven_day_sonnet" => "sonnet",
                "seven_day_opus" => "opus",
                _ => continue,
            };
            let scope = ProviderCooldownScope::model_group(group);
            if window.limit_reached {
                let until = window.reset_at.map(SystemTime::from).filter(|reset| *reset > observed_at)
                    .unwrap_or(observed_at + Duration::from_secs(60));
                self.ports.cooldowns().put_scoped_if_later(ProviderScopedCooldown::new(
                    account.id().clone(), account.revision(), scope, until,
                )).await.map_err(|_| fail(ProviderAdminErrorKind::Unavailable))?;
            } else if window.used_percent.is_some() {
                self.ports.cooldowns().clear_scoped(account.id(), &scope, account.revision())
                    .await.map_err(|_| fail(ProviderAdminErrorKind::Unavailable))?;
            }
        }
        Ok(result)
    }
}

fn quota_state(
    windows: &[ProviderQuotaWindow],
    previous: QuotaState,
    observed_at: SystemTime,
) -> QuotaState {
    let mut exhausted = false;
    let mut five_hour_available = false;
    let mut seven_day_available = false;
    let mut reset_at = None;
    for window in windows.iter().filter(|window| window.role.is_some()) {
        if window.limit_reached {
            exhausted = true;
            let reset = window.reset_at.map(SystemTime::from).filter(|reset| *reset > observed_at);
            reset_at = reset_at.max(reset);
        } else if window.used_percent.is_some() {
            match window.role {
                Some(ProviderQuotaWindowRole::Primary) => five_hour_available = true,
                Some(ProviderQuotaWindowRole::Secondary) => seven_day_available = true,
                _ => {}
            }
        }
    }
    let available = if previous.is_exhausted() {
        five_hour_available && seven_day_available
    } else {
        five_hour_available || seven_day_available
    };
    if exhausted {
        QuotaState::exhausted(QuotaEvidence::UsageLimitReached, observed_at, reset_at)
    } else if available {
        QuotaState::allowed(observed_at)
    } else {
        previous
    }
}

#[cfg(test)]
#[test]
fn quota_recovery_requires_account_wide_utilization() {
    let now = SystemTime::now();
    let exhausted = QuotaState::exhausted(QuotaEvidence::UsageLimitReached, now, None);
    for document in [
        json!({"seven_day_sonnet":{"utilization": 25}}),
        json!({"five_hour":{"utilization":25}, "seven_day":{"resets_at":"2026-12-26T00:00:00Z"}}),
    ] {
        let quota = project_claude_quota(&document, None).unwrap();
        assert_eq!(quota_state(&quota.windows, exhausted, now), exhausted);
    }
    let quota = project_claude_quota(
        &json!({"five_hour":{"utilization": 25}, "seven_day":{"utilization": 80}}),
        None,
    )
    .unwrap();
    assert_eq!(quota_state(&quota.windows, exhausted, now), QuotaState::allowed(now));
}

#[cfg(test)]
#[test]
fn five_hour_window_does_not_clear_seven_day_exhaustion() {
    let now = SystemTime::now();
    let previous = QuotaState::exhausted(
        QuotaEvidence::UsageLimitReached,
        now - Duration::from_secs(60),
        Some(now + Duration::from_secs(604_800)),
    );
    let quota = project_claude_quota(&json!({"five_hour":{"utilization": 25}}), None).unwrap();
    assert_eq!(quota_state(&quota.windows, previous, now), previous);
}

#[cfg(test)]
#[tokio::test]
async fn quota_persistence_serializes_writes_for_the_same_account() {
    let locks = QuotaPersistenceLocks::default();
    let account = ProviderAccountId::new("acct_claude_quota").unwrap();
    let other = ProviderAccountId::new("acct_claude_other").unwrap();
    let first = lock_quota_persistence(&locks, &account).await;

    let pending = lock_quota_persistence(&locks, &account);
    let independent = lock_quota_persistence(&locks, &other);
    tokio::pin!(pending, independent);
    assert!(futures::poll!(pending.as_mut()).is_pending());
    assert!(futures::poll!(independent.as_mut()).is_ready());

    drop(first);
    assert!(futures::poll!(pending.as_mut()).is_ready());
}
