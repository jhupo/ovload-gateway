//! Gemini Provider 数据面实现、冷流调度、动态目录缓存与后台监督任务

pub mod capabilities;
pub(crate) mod catalog_cache;
pub mod dispatch;
pub(crate) mod images;
mod messages;
mod openai;
pub mod workers;

use std::sync::Arc;
use std::time::{Duration, SystemTime};

use chrono::{TimeDelta, Utc};
use ovload_admin::ports::provider::{ProviderAdminError, ProviderAdminErrorKind};
use ovload_core::account::{
    AccountErrorReason, AccountStateChange, CredentialCasOutcome, CredentialCasUpdate,
    CredentialState, PlaintextCredential, ProviderAccount, ProviderAccountId,
    ProviderAccountUpdate,
};
use ovload_core::error::{ProviderError, ProviderErrorKind};
use ovload_core::provider_ports::{ProviderCooldownScope, ProviderStorePorts};
use ovload_core::routing::{ProviderKind, UpstreamModelId};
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
use crate::credential::rpc::{RpcFailure, read_json, response_failure};
use crate::transport::catalog::GeminiCatalogSnapshot;
use crate::transport::http2::GatewayHttp2Transport;

pub struct GeminiProvider {
    kind: ProviderKind,
    config: GeminiConfig,
    ports: ProviderStorePorts,
    repository: GeminiCredentialRepository,
    refresher: GeminiCredentialRefresher,
    transport: Arc<GatewayHttp2Transport>,
    pub(crate) cli_release: crate::profile::CliReleaseStatus,
    pub(crate) account_catalogs: catalog_cache::AccountCatalogCache,
}

impl GeminiProvider {
    #[must_use]
    pub fn new(
        kind: ProviderKind,
        config: GeminiConfig,
        ports: ProviderStorePorts,
        transport: Arc<GatewayHttp2Transport>,
    ) -> Self {
        let repository = GeminiCredentialRepository::new(kind.clone(), ports.accounts());
        Self {
            kind,
            config,
            ports,
            repository,
            refresher: GeminiCredentialRefresher::new(),
            transport,
            cli_release: crate::profile::CliReleaseStatus::default(),
            account_catalogs: catalog_cache::AccountCatalogCache::default(),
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
    pub fn transport(&self) -> &GatewayHttp2Transport {
        self.transport.as_ref()
    }

    #[must_use]
    pub fn current_catalog_generation(&self) -> u64 {
        self.account_catalogs.generation()
    }

    pub(crate) fn invalidate_account_catalogs(&self, accounts: &[ProviderAccountId]) {
        self.account_catalogs.invalidate(accounts);
    }

    pub(crate) async fn account_catalog(
        &self,
        account_id: &ProviderAccountId,
        refresh: bool,
    ) -> Result<catalog_cache::Observation, ProviderAdminError> {
        let account = self
            .repository()
            .get_account(account_id)
            .await
            .map_err(|e| {
                let kind = if e.kind() == ProviderErrorKind::NoEligibleAccount {
                    ProviderAdminErrorKind::NotFound
                } else {
                    ProviderAdminErrorKind::Unavailable
                };
                ProviderAdminError::new(kind)
            })?;
        self.account_catalogs
            .load(account_id, account.revision(), refresh, || {
                self.refresh_catalog_document(account)
            })
            .await
    }

    #[must_use]
    pub(crate) fn catalog_cooldown_scope(
        &self,
        account: &ProviderAccount,
        model: &UpstreamModelId,
        effort: Option<&str>,
        image: bool,
    ) -> Option<ProviderCooldownScope> {
        let observation = self
            .account_catalogs
            .published(account.id(), account.revision());
        let effort = if account.authentication_kind() == "api_key" {
            None
        } else {
            effort
        };
        let catalog = observation.as_ref().map(|observation| &observation.catalog);
        catalog
            .and_then(|catalog| cooldown_scope(catalog, model, effort, image))
            .or_else(|| {
                explicit_rest_model(account, catalog, model, image)
                    .then(|| ProviderCooldownScope::upstream_model(model.clone()))
            })
    }

    #[must_use]
    pub(crate) fn resolve_upstream_model(
        &self,
        account: &ProviderAccount,
        model: &UpstreamModelId,
        effort: Option<&str>,
        image: bool,
    ) -> Option<String> {
        let observation = self
            .account_catalogs
            .published(account.id(), account.revision());
        let catalog = observation.as_ref().map(|observation| &observation.catalog);
        let effort = if account.authentication_kind() == "api_key" {
            None
        } else {
            effort
        };
        catalog
            .and_then(|catalog| {
                if image {
                    catalog
                        .image_model(model.as_str())
                        .map(|entry| entry.id.as_str())
                } else {
                    catalog.resolve_upstream_model(model.as_str(), effort)
                }
            })
            .map(str::to_owned)
            .or_else(|| {
                explicit_rest_model(account, catalog, model, image)
                    .then(|| model.as_str().to_owned())
            })
    }

    /// Single-flight OAuth access token refresh with CAS persistence and expired-grant quarantine.
    pub async fn refresh_oauth_if_needed(
        &self,
        account: ProviderAccount,
        force: bool,
    ) -> Result<(ProviderAccount, GeminiCredentialEnvelope), ProviderError> {
        self.refresh_oauth(account, force, false).await
    }

    pub(crate) async fn refresh_profile_credential(
        &self,
        account: ProviderAccount,
        force: bool,
    ) -> Result<(ProviderAccount, GeminiCredentialEnvelope), ProviderError> {
        // Legacy imports may lack a Google subject. Only adopt a rotation from the
        // selected credential in that case.
        let require_current = account.upstream_user_id().is_none();
        self.refresh_oauth(account, force, require_current).await
    }

    /// In-flight requests may adopt a token this call rotated from the selected credential.
    /// A concurrent credential replacement requires scheduling again.
    pub(crate) async fn refresh_attempt_credential(
        &self,
        account: ProviderAccount,
        force: bool,
    ) -> Result<(ProviderAccount, GeminiCredentialEnvelope), ProviderError> {
        if account.authentication_kind() == "api_key" {
            let envelope = self
                .repository
                .load_envelope(account.id(), account.revision())
                .await?;
            if envelope.channel_kind != crate::credential::model::GeminiChannelKind::ApiKey {
                return Err(ProviderError::new(
                    ProviderErrorKind::Unauthorized,
                    UpstreamSendState::NotSent,
                ));
            }
            return Ok((account, envelope));
        }
        let revision = account.revision();
        let pair = self.refresh_oauth(account, force, true).await?;
        if pair.0.revision() != revision {
            self.account_catalog(pair.0.id(), false)
                .await
                .map_err(|_| {
                    ProviderError::new(
                        ProviderErrorKind::NoEligibleAccount,
                        UpstreamSendState::NotSent,
                    )
                })?;
        }
        Ok(pair)
    }

    async fn refresh_oauth(
        &self,
        account: ProviderAccount,
        force: bool,
        require_current: bool,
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
        if require_current && already_rotated {
            return Err(ProviderError::new(
                ProviderErrorKind::NoEligibleAccount,
                UpstreamSendState::NotSent,
            ));
        }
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
            RpcFailure::new("oauth_automatic_refresh", None, "client_not_configured")
                .warn(Some(latest.id().as_str()));
            ProviderError::new(
                ProviderErrorKind::ProviderInfrastructureUnavailable,
                UpstreamSendState::NotSent,
            )
        })?;
        let client = self
            .transport
            .build_account_reqwest_client(latest.outbound_proxy())
            .map_err(|error| {
                RpcFailure::transport("oauth_automatic_refresh", error)
                    .warn(Some(latest.id().as_str()));
                ProviderError::new(ProviderErrorKind::Transport, UpstreamSendState::NotSent)
            })?;
        let form = build_refresh_form(&client_id, &client_secret, refresh_secret.expose_secret());
        let resp = client
            .post(GOOGLE_OAUTH_TOKEN_URL)
            .form(&form)
            .send()
            .await
            .map_err(|error| {
                RpcFailure::transport("oauth_automatic_refresh", error)
                    .warn(Some(latest.id().as_str()));
                ProviderError::new(ProviderErrorKind::Transport, UpstreamSendState::NotSent)
            })?;

        let status = resp.status();
        if !status.is_success() {
            let body = read_bounded_text(resp, 64 * 1024).await;
            let document = serde_json::from_str(&body).ok();
            response_failure(
                "oauth_automatic_refresh",
                status.as_u16(),
                document.as_ref(),
            )
            .warn(Some(latest.id().as_str()));
            if crate::credential::oauth::refresh_grant_rejected(status.as_u16(), &body) {
                if let Err(error) = self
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
                    .await
                {
                    tracing::warn!(provider = "gemini", account_id = %latest.id(),
                        operation = "mark_oauth_expired", error_kind = ?error.kind(),
                        "Gemini credential state write failed");
                }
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

        let (status, refreshed): (_, OAuthTokenResponse) =
            read_json("oauth_automatic_refresh", Ok(resp))
                .await
                .map_err(|failure| {
                    failure.warn(Some(latest.id().as_str()));
                    ProviderError::new(ProviderErrorKind::Protocol, UpstreamSendState::NotSent)
                })?;
        if refreshed.access_token.trim().is_empty() {
            RpcFailure::new(
                "oauth_automatic_refresh",
                Some(status),
                "invalid_token_grant",
            )
            .warn(Some(latest.id().as_str()));
            return Err(ProviderError::new(
                ProviderErrorKind::Protocol,
                UpstreamSendState::NotSent,
            ));
        }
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
            .map_err(|error| {
                tracing::warn!(provider = "gemini", account_id = %latest.id(),
                    operation = "commit_oauth_refresh", error_kind = ?error.kind(),
                    "Gemini credential write failed");
                ProviderError::new(
                    ProviderErrorKind::ProviderInfrastructureUnavailable,
                    UpstreamSendState::NotSent,
                )
            })? {
            CredentialCasOutcome::Updated(revision) => {
                self.account_catalogs
                    .observe_revision(latest.id(), revision);
                let updated = self.repository.get_account(latest.id()).await?;
                if updated.revision() != revision {
                    return Err(ProviderError::new(
                        ProviderErrorKind::NoEligibleAccount,
                        UpstreamSendState::NotSent,
                    ));
                }
                Ok((updated, envelope))
            }
            CredentialCasOutcome::Conflict if require_current => Err(ProviderError::new(
                ProviderErrorKind::NoEligibleAccount,
                UpstreamSendState::NotSent,
            )),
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

fn explicit_rest_model(
    account: &ProviderAccount,
    catalog: Option<&GeminiCatalogSnapshot>,
    model: &UpstreamModelId,
    image: bool,
) -> bool {
    catalog.is_none_or(|catalog| {
        !catalog
            .models()
            .iter()
            .any(|entry| entry.id == model.as_str())
    }) && crate::transport::rest::explicit_model(
        account.authentication_kind(),
        account.model_access(),
        model.as_str(),
    )
    .is_some_and(|entry| !image || entry.image_generation)
}

fn cooldown_scope(
    catalog: &GeminiCatalogSnapshot,
    model: &UpstreamModelId,
    effort: Option<&str>,
    image: bool,
) -> Option<ProviderCooldownScope> {
    let record = if image {
        catalog.image_model(model.as_str())?
    } else {
        let exact = catalog.resolve_upstream_model(model.as_str(), effort)?;
        catalog.models().iter().find(|m| m.id == exact)?
    };
    Some(match &record.quota_group {
        Some(group) => ProviderCooldownScope::model_group(group.clone()),
        None => ProviderCooldownScope::upstream_model(model.clone()),
    })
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
    fn exact_model_uses_its_account_specific_group_or_its_own_scope() {
        use crate::transport::catalog::GeminiCatalogModel;
        let model = UpstreamModelId::new("gemini-4-example-high").unwrap();
        let catalog = |group: Option<&str>| {
            GeminiCatalogSnapshot::from_qualified_models(vec![GeminiCatalogModel {
                id: model.as_str().into(),
                display_name: "High".into(),
                family_display_name: Some("Gemini 4 Example".into()),
                pricing_parent: None,
                thinking_level: Some("high".into()),
                quota_group: group.map(str::to_owned),
                text_generation: true,
                image_generation: false,
            }])
        };
        assert_eq!(
            cooldown_scope(&catalog(None), &model, None, false),
            Some(ProviderCooldownScope::upstream_model(model.clone()))
        );
        for group in ["pool-a", "pool-b"] {
            assert_eq!(
                cooldown_scope(&catalog(Some(group)), &model, Some("high"), false),
                Some(ProviderCooldownScope::model_group(group))
            );
        }
        assert!(cooldown_scope(&catalog(Some("pool-a")), &model, Some("low"), false).is_none());
    }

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
