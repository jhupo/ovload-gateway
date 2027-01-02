//! Gemini provider runtime, model catalog, and background tasks.

pub mod capabilities;
pub(crate) mod catalog_cache;
pub mod dispatch;
pub(crate) mod images;
mod messages;
mod openai;
pub mod workers;

use std::sync::Arc;
use std::time::{Duration, SystemTime};

use chrono::Utc;
use ovload_admin::ports::provider::{ProviderAdminError, ProviderAdminErrorKind};
use ovload_core::account::{
    AccountErrorReason, AccountStateChange, CredentialCasOutcome, CredentialCasUpdate,
    CredentialState, PlaintextCredential, ProviderAccount, ProviderAccountId,
    ProviderAccountUpdate,
};
use ovload_core::error::{ProviderError, ProviderErrorKind};
use ovload_core::operation::OperationKind;
use ovload_core::provider_ports::{ProviderCooldownScope, ProviderStorePorts};
use ovload_core::routing::{ProviderKind, UpstreamModelId};
use ovload_core::upstream::UpstreamSendState;

use crate::config::GeminiConfig;
use crate::credential::model::GeminiCredentialEnvelope;
use crate::credential::oauth::{
    compute_refresh_schedule, refresh_grant_rejected, refresh_token, resolve_oauth_client_credentials,
};
use crate::credential::refresh::GeminiCredentialRefresher;
use crate::credential::repository::GeminiCredentialRepository;
use crate::credential::rpc::RpcFailure;
use crate::transport::catalog::GeminiCatalogSnapshot;
use crate::transport::http2::GatewayHttp2Transport;

#[cfg(test)]
tokio::task_local! {
    static TEST_REFRESH_FAILURE: RpcFailure;
}

pub struct GeminiProvider {
    pub(crate) waiting: ovload_core::concurrency::ConcurrencyWaitQueue<ovload_core::account::ProviderAccountId>,
    kind: ProviderKind,
    config: GeminiConfig,
    ports: ProviderStorePorts,
    repository: GeminiCredentialRepository,
    refresher: GeminiCredentialRefresher,
    transport: Arc<GatewayHttp2Transport>,
    pub(crate) cli_release: crate::profile::CliReleaseStatus,
    pub(crate) account_catalogs: catalog_cache::AccountCatalogCache,
    pub(crate) companion: crate::credential::companion::CompanionSync,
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
            waiting: Default::default(),
            config,
            ports,
            repository,
            refresher: GeminiCredentialRefresher::new(),
            transport,
            cli_release: crate::profile::CliReleaseStatus::default(),
            account_catalogs: catalog_cache::AccountCatalogCache::default(),
            companion: crate::credential::companion::CompanionSync::default(),
        }
    }

    #[must_use]
    pub const fn kind(&self) -> &ProviderKind {
        &self.kind
    }

    pub(crate) async fn active_user_agent(
        &self,
        os: Option<ovload_core::account::ClientOsFamily>,
    ) -> &'static str {
        if let Some(os) = os {
            return crate::profile::resolve_user_agent(Some(&crate::profile::apply_account_os(os)));
        }
        match self.ports.runtime_policy().load_request_profile(&self.kind).await {
            Ok(profile) => crate::profile::resolve_user_agent(profile.as_ref()),
            Err(error) => {
                tracing::warn!(kind = ?error.kind(), "Could not load the Gemini request profile");
                crate::profile::UA_LINUX_X64
            }
        }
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
        self.account_catalog_with_state_mutation(account_id, refresh, true).await
    }

    pub(crate) async fn account_catalog_with_state_mutation(
        &self,
        account_id: &ProviderAccountId,
        refresh: bool,
        allows_state_mutation: bool,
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
                self.refresh_catalog_document(account, allows_state_mutation)
            })
            .await
    }

    #[must_use]
    pub(crate) fn catalog_cooldown_scope(
        &self,
        account: &ProviderAccount,
        model: &UpstreamModelId,
        effort: Option<&str>,
        operation: OperationKind,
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
            .and_then(|catalog| cooldown_scope(catalog, model, effort, operation))
            .or_else(|| {
                explicit_rest_model(account, catalog, model, operation)
                    .then(|| ProviderCooldownScope::upstream_model(model.clone()))
            })
    }

    #[must_use]
    pub(crate) fn resolve_upstream_model(
        &self,
        account: &ProviderAccount,
        model: &UpstreamModelId,
        effort: Option<&str>,
        operation: OperationKind,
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
            .and_then(|catalog| catalog.resolve_for_operation(model.as_str(), effort, operation))
            .map(|entry| entry.id.clone())
            .or_else(|| {
                explicit_rest_model(account, catalog, model, operation)
                    .then(|| model.as_str().to_owned())
            })
    }

    /// Single-flight OAuth access token refresh with CAS persistence and expired-grant quarantine.
    pub async fn refresh_oauth_if_needed(
        &self,
        account: ProviderAccount,
        force: bool,
    ) -> Result<(ProviderAccount, GeminiCredentialEnvelope), ProviderError> {
        self.refresh_oauth(account, force, false, true).await
    }

    pub(crate) async fn refresh_profile_credential(
        &self,
        account: ProviderAccount,
        force: bool,
    ) -> Result<(ProviderAccount, GeminiCredentialEnvelope), ProviderError> {
        // Legacy imports may lack a Google subject. Only adopt a rotation from the
        // selected credential in that case.
        let require_current = account.upstream_user_id().is_none();
        self.refresh_oauth(account, force, require_current, true).await
    }

    /// In-flight requests may adopt a token this call rotated from the selected credential.
    /// A concurrent credential replacement requires scheduling again.
    pub(crate) async fn refresh_attempt_credential(
        &self,
        account: ProviderAccount,
        force: bool,
        allows_state_mutation: bool,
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
        let pair = self.refresh_oauth(account, force, true, allows_state_mutation).await?;
        if pair.0.revision() != revision {
            self.account_catalog_with_state_mutation(pair.0.id(), false, allows_state_mutation)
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

    pub(crate) async fn lock_account_refresh(
        &self,
        account_id: &ProviderAccountId,
    ) -> tokio::sync::OwnedMutexGuard<()> {
        self.refresher.lock_for_account(account_id).await.lock_owned().await
    }

    pub(crate) async fn refresh_oauth(
        &self,
        account: ProviderAccount,
        force: bool,
        require_current: bool,
        allows_state_mutation: bool,
    ) -> Result<(ProviderAccount, GeminiCredentialEnvelope), ProviderError> {
        let margin = self
            .ports
            .runtime_policy()
            .load_refresh_policy()
            .await
            .map(|p| p.margin())
            .unwrap_or_else(|_| {
                tracing::warn!(provider = "gemini", account_id = %account.id(), "Gemini refresh policy unavailable; using default refresh margin");
                Duration::from_secs(300)
            });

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

        let _guard = self.lock_account_refresh(account.id()).await;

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
        let exchange = async {
            let (client_id, client_secret) = resolve_oauth_client_credentials().ok_or_else(|| {
                RpcFailure::new("oauth_automatic_refresh", None, "client_not_configured")
                    .warn(Some(latest.id().as_str()));
                ProviderError::new(
                    ProviderErrorKind::ProviderInfrastructureUnavailable,
                    UpstreamSendState::NotSent,
                )
            })?;
            let client = self.transport.build_account_reqwest_client(latest.outbound_proxy())
                .map_err(|error| {
                    RpcFailure::transport("oauth_automatic_refresh", error)
                        .warn(Some(latest.id().as_str()));
                    ProviderError::new(ProviderErrorKind::Transport, UpstreamSendState::NotSent)
                })?;
            Ok::<_, ProviderError>(refresh_token(
                &client, "oauth_automatic_refresh", &client_id, &client_secret, &refresh_secret,
            ).await)
        };
        #[cfg(test)]
        let grant = match TEST_REFRESH_FAILURE.try_with(|failure| *failure) {
            Ok(failure) => Err(failure),
            Err(_) => exchange.await?,
        };
        #[cfg(not(test))]
        let grant = exchange.await?;
        let refreshed = match grant {
            Ok(grant) => grant,
            Err(failure) if refresh_grant_rejected(failure) => {
                failure.warn(Some(latest.id().as_str()));
                if allows_state_mutation && let Err(error) = self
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
                return Err(ProviderError::new(ProviderErrorKind::Unauthorized, UpstreamSendState::NotSent));
            }
            Err(failure) => {
                failure.warn(Some(latest.id().as_str()));
                let kind = match failure.kind {
                    "timeout" | "connection_failed" | "transport" => ProviderErrorKind::Transport,
                    "invalid_response" | "invalid_token_grant" => ProviderErrorKind::Protocol,
                    _ => ProviderErrorKind::ProviderInfrastructureUnavailable,
                };
                return Err(ProviderError::new(kind, UpstreamSendState::NotSent));
            }
        };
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
                os_persona: None,
                quality_schedule_override: None,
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
        let update = if allows_state_mutation && latest.credential_state() == CredentialState::Unknown {
            update.with_account_state(CredentialState::Ready, SystemTime::from(now), None, None)
        } else {
            update
        };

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
    operation: OperationKind,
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
    .is_some_and(|entry| entry.supports(operation))
}

fn cooldown_scope(
    catalog: &GeminiCatalogSnapshot,
    model: &UpstreamModelId,
    effort: Option<&str>,
    operation: OperationKind,
) -> Option<ProviderCooldownScope> {
    let record = catalog.resolve_for_operation(model.as_str(), effort, operation)?;
    Some(match &record.quota_group {
        Some(group) => ProviderCooldownScope::model_group(group.clone()),
        None => ProviderCooldownScope::upstream_model(model.clone()),
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use chrono::TimeDelta;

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
                count_tokens: true,
                image_generation: false,
                model_enum: None,
                supports_thinking: true,
                max_output_tokens: None,
            }])
        };
        assert_eq!(
            cooldown_scope(&catalog(None), &model, None, OperationKind::Generate),
            Some(ProviderCooldownScope::upstream_model(model.clone()))
        );
        for group in ["pool-a", "pool-b"] {
            assert_eq!(
                cooldown_scope(&catalog(Some(group)), &model, Some("high"), OperationKind::CountTokens),
                Some(ProviderCooldownScope::model_group(group))
            );
        }
        assert!(cooldown_scope(&catalog(Some("pool-a")), &model, Some("low"), OperationKind::Generate).is_none());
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
