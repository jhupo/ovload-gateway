//! Gemini Provider 数据面实现、冷流调度、动态目录缓存与后台监督任务

pub mod capabilities;
pub mod dispatch;
pub mod workers;

use std::collections::HashMap;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, RwLock};
use std::time::{Duration, SystemTime};

use chrono::{TimeDelta, Utc};
use ovload_core::account::{
    AccountErrorReason, AccountStateChange, CredentialCasOutcome, CredentialCasUpdate,
    CredentialState, PlaintextCredential, ProviderAccount, ProviderAccountId,
    ProviderAccountUpdate,
};
use ovload_core::error::{ProviderError, ProviderErrorKind};
use ovload_core::provider_ports::ProviderStorePorts;
use ovload_core::routing::ProviderKind;
use ovload_core::upstream::UpstreamSendState;
use secrecy::ExposeSecret;

use crate::config::GeminiConfig;
use crate::credential::model::GeminiCredentialEnvelope;
use crate::credential::oauth::{
    GOOGLE_OAUTH_TOKEN_URL, OAuthTokenResponse, build_refresh_form,
    resolve_oauth_client_credentials,
};
use crate::credential::refresh::GeminiCredentialRefresher;
use crate::credential::repository::GeminiCredentialRepository;
use crate::telemetry::queue::AntigravityTelemetryQueue;
use crate::transport::catalog::{GeminiCatalogModel, GeminiCatalogSnapshot};
use crate::transport::h2_fingerprint::HyperH2AntigravityTransport;

pub struct GeminiProvider {
    kind: ProviderKind,
    config: GeminiConfig,
    ports: ProviderStorePorts,
    repository: GeminiCredentialRepository,
    refresher: GeminiCredentialRefresher,
    transport: Arc<HyperH2AntigravityTransport>,
    telemetry_queue: AntigravityTelemetryQueue,
    catalog_generation: AtomicU64,
    account_catalogs: RwLock<HashMap<ProviderAccountId, GeminiCatalogSnapshot>>,
    shared_catalog: RwLock<Option<GeminiCatalogSnapshot>>,
}

impl GeminiProvider {
    #[must_use]
    pub fn new(
        kind: ProviderKind,
        config: GeminiConfig,
        ports: ProviderStorePorts,
        transport: Arc<HyperH2AntigravityTransport>,
        telemetry_queue: AntigravityTelemetryQueue,
    ) -> Self {
        let repository = GeminiCredentialRepository::new(kind.clone(), ports.accounts());
        Self {
            kind,
            config,
            ports,
            repository,
            refresher: GeminiCredentialRefresher::new(),
            transport,
            telemetry_queue,
            catalog_generation: AtomicU64::new(1),
            account_catalogs: RwLock::new(HashMap::new()),
            shared_catalog: RwLock::new(None),
        }
    }

    #[must_use]
    pub const fn kind(&self) -> &ProviderKind {
        &self.kind
    }

    #[must_use]
    pub const fn config(&self) -> &GeminiConfig {
        &self.config
    }

    #[must_use]
    pub const fn ports(&self) -> &ProviderStorePorts {
        &self.ports
    }

    #[must_use]
    pub const fn repository(&self) -> &GeminiCredentialRepository {
        &self.repository
    }

    #[must_use]
    pub const fn refresher(&self) -> &GeminiCredentialRefresher {
        &self.refresher
    }

    #[must_use]
    pub fn transport(&self) -> &HyperH2AntigravityTransport {
        self.transport.as_ref()
    }

    #[must_use]
    pub const fn telemetry_queue(&self) -> &AntigravityTelemetryQueue {
        &self.telemetry_queue
    }

    #[must_use]
    pub fn current_catalog_generation(&self) -> u64 {
        self.catalog_generation.load(Ordering::Relaxed)
    }

    pub fn bump_catalog_generation(&self) {
        self.catalog_generation.fetch_add(1, Ordering::Relaxed);
    }

    #[must_use]
    pub fn cached_account_catalog(
        &self,
        account_id: &ProviderAccountId,
    ) -> Option<GeminiCatalogSnapshot> {
        self.account_catalogs
            .read()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .get(account_id)
            .cloned()
    }

    pub fn store_account_catalog(
        &self,
        account_id: ProviderAccountId,
        snapshot: GeminiCatalogSnapshot,
    ) {
        if snapshot.is_empty() {
            return;
        }
        self.account_catalogs
            .write()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .insert(account_id, snapshot.clone());
        *self
            .shared_catalog
            .write()
            .unwrap_or_else(std::sync::PoisonError::into_inner) = Some(snapshot);
        self.bump_catalog_generation();
    }

    #[must_use]
    pub fn shared_catalog_models(&self) -> Vec<GeminiCatalogModel> {
        self.shared_catalog
            .read()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .as_ref()
            .map(|snap| snap.models().to_vec())
            .unwrap_or_default()
    }

    #[must_use]
    pub fn resolve_upstream_model(
        &self,
        account_id: &ProviderAccountId,
        requested_model: &str,
        effort: Option<&str>,
    ) -> String {
        if let Some(snap) = self.cached_account_catalog(account_id) {
            return snap.resolve_upstream_model(requested_model, effort);
        }
        if let Some(snap) = self
            .shared_catalog
            .read()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .as_ref()
        {
            return snap.resolve_upstream_model(requested_model, effort);
        }
        requested_model.to_owned()
    }

    /// Single-flight OAuth access token refresh with CAS persistence and expired-grant quarantine.
    pub async fn refresh_oauth_if_needed(
        &self,
        account: ProviderAccount,
        force: bool,
    ) -> Result<(ProviderAccount, GeminiCredentialEnvelope), ProviderError> {
        let margin = self
            .ports
            .runtime_policy()
            .load_refresh_policy()
            .await
            .map(|p| p.margin())
            .unwrap_or_else(|_| Duration::from_secs(300));

        if account.authentication_kind() != "oauth"
            || (!force
                && account
                    .access_token_expires_at()
                    .is_none_or(|exp| exp > SystemTime::now() + margin))
        {
            let envelope = self
                .repository
                .load_envelope(account.id(), account.revision())
                .await?;
            return Ok((account, envelope));
        }

        let lock = self.refresher.lock_for_account(account.id()).await;
        let _guard = lock.lock().await;

        let latest = self.repository.get_account(account.id()).await?;
        let mut envelope = self
            .repository
            .load_envelope(latest.id(), latest.revision())
            .await?;

        let already_rotated = latest.revision() != account.revision();
        if (!force || already_rotated)
            && latest
                .access_token_expires_at()
                .is_none_or(|exp| exp > SystemTime::now() + margin)
        {
            return Ok((latest, envelope));
        }

        let refresh_secret = envelope.refresh_secret().ok_or_else(|| {
            ProviderError::new(ProviderErrorKind::Unauthorized, UpstreamSendState::NotSent)
        })?;
        let (client_id, client_secret) = resolve_oauth_client_credentials().ok_or_else(|| {
            ProviderError::new(
                ProviderErrorKind::ProviderInfrastructureUnavailable,
                UpstreamSendState::NotSent,
            )
        })?;
        let proxy_url = latest.outbound_proxy().map(|p| p.expose_url().to_owned());
        let client = self
            .transport
            .build_account_reqwest_client(proxy_url.as_deref())
            .map_err(|_| {
                ProviderError::new(ProviderErrorKind::Transport, UpstreamSendState::NotSent)
            })?;
        let form = build_refresh_form(&client_id, &client_secret, refresh_secret.expose_secret());
        let resp = client
            .post(GOOGLE_OAUTH_TOKEN_URL)
            .form(&form)
            .send()
            .await
            .map_err(|_| {
                ProviderError::new(ProviderErrorKind::Transport, UpstreamSendState::NotSent)
            })?;

        let status = resp.status();
        if !status.is_success() {
            let body = read_bounded_text(resp, 64 * 1024).await;
            let permanent_invalid = status.as_u16() == 401
                || (status.as_u16() == 400
                    && (body.contains("invalid_grant") || body.contains("unauthorized_client")));
            if permanent_invalid {
                let _ = self
                    .ports
                    .accounts()
                    .apply_state_change(AccountStateChange {
                        account_id: latest.id().clone(),
                        expected_revision: latest.revision(),
                        expected_state: Some(latest.credential_state()),
                        credential_state: CredentialState::Expired,
                        observed_at: SystemTime::now(),
                        error_reason: Some(AccountErrorReason::CredentialExpired),
                        message: None,
                    })
                    .await;
                return Err(ProviderError::new(
                    ProviderErrorKind::Unauthorized,
                    UpstreamSendState::NotSent,
                ));
            }
            return Err(ProviderError::new(
                ProviderErrorKind::ProviderInfrastructureUnavailable,
                UpstreamSendState::NotSent,
            ));
        }

        let refreshed: OAuthTokenResponse = resp.json().await.map_err(|_| {
            ProviderError::new(ProviderErrorKind::Protocol, UpstreamSendState::NotSent)
        })?;
        envelope.access_token = refreshed.access_token;
        if let Some(next_refresh) = refreshed.refresh_token.filter(|v| !v.is_empty()) {
            envelope.refresh_token = Some(next_refresh);
        }
        let now = Utc::now();
        let (expires_at, next_refresh_at) = compute_refresh_schedule(now, refreshed.expires_in);
        envelope.expires_at_ms = expires_at.map(|t| t.timestamp_millis());

        let fields = serde_json::to_value(&envelope)
            .ok()
            .and_then(|v| v.as_object().cloned())
            .ok_or_else(|| {
                ProviderError::new(ProviderErrorKind::Protocol, UpstreamSendState::NotSent)
            })?;
        let update = CredentialCasUpdate::new(
            latest.id().clone(),
            latest.revision(),
            ProviderAccountUpdate {
                account_id: latest.id().clone(),
                name: latest.name().to_owned(),
                email: latest.email().map(str::to_owned),
                plan_type: latest.plan_type().map(str::to_owned),
            },
            PlaintextCredential::new(fields),
            envelope.refresh_token.is_some(),
            expires_at.map(SystemTime::from),
            next_refresh_at.map(SystemTime::from),
        )
        .map_err(|_| ProviderError::new(ProviderErrorKind::Protocol, UpstreamSendState::NotSent))?
        .preserving_profile();

        match self
            .ports
            .accounts()
            .compare_and_swap_credential(update)
            .await
            .map_err(|_| {
                ProviderError::new(
                    ProviderErrorKind::ProviderInfrastructureUnavailable,
                    UpstreamSendState::NotSent,
                )
            })? {
            CredentialCasOutcome::Updated(_) => {
                let updated = self.repository.get_account(latest.id()).await?;
                Ok((updated, envelope))
            }
            CredentialCasOutcome::Conflict => {
                let current = self.repository.get_account(latest.id()).await?;
                let current_env = self
                    .repository
                    .load_envelope(current.id(), current.revision())
                    .await?;
                Ok((current, current_env))
            }
        }
    }
}

async fn read_bounded_text(mut resp: reqwest::Response, max_bytes: usize) -> String {
    let mut buf = Vec::new();
    while let Ok(Some(chunk)) = resp.chunk().await {
        let remaining = max_bytes.saturating_sub(buf.len());
        if remaining == 0 {
            break;
        }
        let take = chunk.len().min(remaining);
        buf.extend_from_slice(&chunk[..take]);
        if buf.len() >= max_bytes {
            break;
        }
    }
    String::from_utf8_lossy(&buf).into_owned()
}

fn compute_refresh_schedule(
    now: chrono::DateTime<Utc>,
    expires_in: Option<i64>,
) -> (Option<chrono::DateTime<Utc>>, Option<chrono::DateTime<Utc>>) {
    let Some(secs) = expires_in.filter(|&s| s > 0) else {
        return (None, None);
    };
    let clamped = secs.min(365 * 24 * 3600);
    let expires_at = now + TimeDelta::seconds(clamped);
    let next_refresh_at = if clamped > 300 {
        expires_at - TimeDelta::minutes(5)
    } else {
        now + TimeDelta::seconds((clamped / 2).max(1))
    };
    (Some(expires_at), Some(next_refresh_at))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn compute_refresh_schedule_handles_edge_cases() {
        let now = Utc::now();
        assert_eq!(compute_refresh_schedule(now, None), (None, None));
        assert_eq!(compute_refresh_schedule(now, Some(0)), (None, None));
        assert_eq!(compute_refresh_schedule(now, Some(-60)), (None, None));

        let (exp, next) = compute_refresh_schedule(now, Some(3600));
        assert_eq!(exp.unwrap(), now + TimeDelta::seconds(3600));
        assert_eq!(next.unwrap(), now + TimeDelta::seconds(3300));

        let (short_exp, short_next) = compute_refresh_schedule(now, Some(120));
        assert_eq!(short_exp.unwrap(), now + TimeDelta::seconds(120));
        assert_eq!(short_next.unwrap(), now + TimeDelta::seconds(60));
    }
}
