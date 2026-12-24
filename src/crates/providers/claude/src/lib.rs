//! Native Anthropic Claude Provider (`oauth` Claude Code subscription + `api_key` relays).
//!
//! Supports native `/v1/messages` & `/v1/messages/count_tokens`, bidirectional
//! OpenAI Responses / Chat Completions translation, Extended/Adaptive Thinking,
//! Prompt Caching breakpoints, unified Claude CLI OAuth fingerprinting with
//! automatic npm version synchronization, and proactive OAuth refresh workers.

mod admin;
mod execution;
mod network;
mod oauth;
mod pricing;
mod profile;
mod quota;
mod scheduler;
mod workers;

use std::collections::BTreeMap;
use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};

use async_trait::async_trait;
use futures::{StreamExt, TryStreamExt};
use ovload_admin::ports::provider::ProviderAdmin;
use ovload_core::account::{OpaqueProviderData, ProviderAccount, ProviderAccountId};
use ovload_core::concurrency::ConcurrencyWaitQueue;
use ovload_core::engine::provider::{AccountScheduler, Provider, ProviderRequestObservation};
use ovload_core::error::{ProviderError, ProviderErrorKind};
use ovload_core::operation::{Operation, OperationKind};
use ovload_core::policy::ClientApiKeyId;
use ovload_core::provider_ports::ProviderStorePorts;
use ovload_core::routing::{
    ModelCapabilities, ProviderCatalogGeneration, ProviderKind, ProviderModelCapabilities,
    UpstreamModelId,
};
use ovload_core::task::WorkerContribution;
use ovload_core::upstream::UpstreamSendState;
use serde::{Deserialize, Serialize};
use serde_json::{Map, Value};
use tokio::sync::{Mutex, Semaphore};

use profile::{ClaudeCliReleaseService, ClaudeWireProfile, ClaudeWireProfileState};

pub(crate) const CLAUDE_PROVIDER_NAME: &str = "claude";
const MAX_CACHED_CATALOGS: usize = 2_048;
const MAX_MODELS: usize = 2_048;

/// Initialized Claude provider bundle exposed to the gateway composition root.
pub struct ProviderBundle {
    core_provider: Arc<dyn Provider>,
    admin_provider: Arc<dyn ProviderAdmin>,
    worker_contributions: Vec<WorkerContribution>,
}

impl ProviderBundle {
    #[must_use]
    pub fn core_provider(&self) -> Arc<dyn Provider> {
        Arc::clone(&self.core_provider)
    }

    #[must_use]
    pub fn admin_provider(&self) -> Arc<dyn ProviderAdmin> {
        Arc::clone(&self.admin_provider)
    }

    /// Transfers background workers once to the Host supervisor.
    pub fn take_worker_contributions(&mut self) -> Vec<WorkerContribution> {
        std::mem::take(&mut self.worker_contributions)
    }
}

#[derive(Debug, thiserror::Error)]
pub enum ClaudeInitializeError {
    #[error("Claude provider kind is invalid")]
    InvalidProviderKind,
    #[error("Claude runtime policy is unavailable")]
    RuntimePolicy,
    #[error("Claude CLI release service could not initialize")]
    ReleaseService,
    #[error("Claude worker plan is invalid")]
    Worker,
}

/// Initializes native Claude execution, admin controls, and background workers.
pub async fn initialize(
    ports: ProviderStorePorts,
) -> Result<ProviderBundle, ClaudeInitializeError> {
    let kind = ProviderKind::new(CLAUDE_PROVIDER_NAME)
        .map_err(|_| ClaudeInitializeError::InvalidProviderKind)?;
    let profile = ClaudeWireProfileState::new(ClaudeWireProfile::default());
    let release_service = Arc::new(
        ClaudeCliReleaseService::new().map_err(|_| ClaudeInitializeError::ReleaseService)?,
    );

    let initial_profile = profile::defaults();
    let configured = ports
        .runtime_policy()
        .initialize_request_profile(&kind, initial_profile)
        .await
        .map_err(|_| ClaudeInitializeError::RuntimePolicy)?;
    profile::parse(&configured).map_err(|_| ClaudeInitializeError::RuntimePolicy)?;

    let provider = Arc::new(ClaudeProvider {
        kind: kind.clone(),
        ports: ports.clone(),
        profile: profile.clone(),
        release_service: Arc::clone(&release_service),
        generation: AtomicU64::new(1),
        catalogs: Mutex::new(BTreeMap::new()),
        network_capacity: Arc::new(Semaphore::new(128)),
        catalog_capacity: Semaphore::new(4),
        waiting: ConcurrencyWaitQueue::default(),
    });

    let worker_contributions = workers::worker_contributions(
        Arc::clone(&provider),
        ports.accounts(),
        kind,
        release_service,
    )
    .map_err(|_| ClaudeInitializeError::Worker)?;

    Ok(ProviderBundle {
        core_provider: Arc::clone(&provider) as Arc<dyn Provider>,
        admin_provider: provider as Arc<dyn ProviderAdmin>,
        worker_contributions,
    })
}

pub(crate) struct ClaudeProvider {
    pub(crate) kind: ProviderKind,
    pub(crate) ports: ProviderStorePorts,
    pub(crate) profile: ClaudeWireProfileState,
    pub(crate) release_service: Arc<ClaudeCliReleaseService>,
    pub(crate) generation: AtomicU64,
    pub(crate) catalogs: Mutex<BTreeMap<ProviderAccountId, Catalog>>,
    pub(crate) network_capacity: Arc<Semaphore>,
    pub(crate) catalog_capacity: Semaphore,
    pub(crate) waiting: ConcurrencyWaitQueue<ProviderAccountId>,
}

#[derive(Clone)]
pub(crate) struct Catalog {
    pub(crate) revision: ovload_core::account::CredentialRevision,
    pub(crate) egress: String,
    pub(crate) models: Vec<UpstreamModelId>,
    pub(crate) observed_at: chrono::DateTime<chrono::Utc>,
    pub(crate) expires_at: std::time::Instant,
}

#[derive(Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct ClaudeCredential {
    pub schema_version: u32,
    pub api_key: String,
    pub base_url: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub oauth: Option<oauth::Tokens>,
}

impl ClaudeCredential {
    pub(crate) fn decode(fields: &Map<String, Value>) -> Result<Self, ProviderError> {
        let material: Self =
            serde_json::from_value(Value::Object(fields.clone())).map_err(|_| {
                err(
                    ProviderErrorKind::ProviderInfrastructureUnavailable,
                    UpstreamSendState::NotSent,
                )
            })?;
        material.validate().map_err(|_| {
            err(
                ProviderErrorKind::ProviderInfrastructureUnavailable,
                UpstreamSendState::NotSent,
            )
        })?;
        Ok(material)
    }

    pub(crate) fn validate(&self) -> Result<(), ()> {
        if self.schema_version != 1
            || self.api_key.is_empty()
            || self.api_key.len() > 16_384
            || self.api_key.trim() != self.api_key
            || !self.api_key.is_ascii()
            || self.api_key.chars().any(char::is_control)
            || reqwest::header::HeaderValue::from_str(&format!("Bearer {}", self.api_key)).is_err()
        {
            return Err(());
        }
        network::base_url(&self.base_url).map(|_| ())
    }

    pub(crate) fn document(
        &self,
    ) -> Result<
        ovload_admin::model::provider_credentials::ProviderDocument,
        ovload_admin::ports::provider::ProviderAdminError,
    > {
        let fields = serde_json::to_value(self)
            .ok()
            .and_then(|value| value.as_object().cloned())
            .ok_or_else(|| {
                ovload_admin::ports::provider::ProviderAdminError::new(
                    ovload_admin::ports::provider::ProviderAdminErrorKind::Internal,
                )
            })?;
        Ok(
            ovload_admin::model::provider_credentials::ProviderDocument::new(
                OpaqueProviderData::new(fields),
            ),
        )
    }
}

pub(crate) fn err(kind: ProviderErrorKind, state: UpstreamSendState) -> ProviderError {
    ProviderError::new(kind, state)
}

pub(crate) fn invalid() -> ProviderError {
    err(
        ProviderErrorKind::InvalidRequest,
        UpstreamSendState::NotSent,
    )
    .with_retry_prohibited()
}

pub(crate) fn protocol_sent() -> ProviderError {
    err(ProviderErrorKind::Protocol, UpstreamSendState::Sent)
}

impl ClaudeProvider {
    pub(crate) async fn account(
        &self,
        id: &ProviderAccountId,
    ) -> Result<ProviderAccount, ProviderError> {
        self.ports
            .accounts()
            .get_account(id)
            .await
            .map_err(|_| {
                err(
                    ProviderErrorKind::ProviderInfrastructureUnavailable,
                    UpstreamSendState::NotSent,
                )
            })?
            .filter(|account| account.provider() == &self.kind)
            .ok_or_else(|| {
                err(
                    ProviderErrorKind::NoEligibleAccount,
                    UpstreamSendState::NotSent,
                )
            })
    }

    pub(crate) async fn accounts(
        &self,
        account_ids: Option<&[ProviderAccountId]>,
    ) -> Result<Vec<ProviderAccount>, ProviderError> {
        self.ports
            .accounts()
            .list_for_provider(&self.kind, account_ids)
            .await
            .map_err(|_| {
                err(
                    ProviderErrorKind::ProviderInfrastructureUnavailable,
                    UpstreamSendState::NotSent,
                )
            })
    }

    pub(crate) async fn catalog(
        &self,
        account: &ProviderAccount,
        refresh: bool,
    ) -> Result<Catalog, ProviderError> {
        if !refresh {
            let cached = self.catalogs.lock().await.get(account.id()).cloned();
            if let Some(cached) = cached.filter(|entry| {
                entry.revision == account.revision()
                    && entry.egress == network::egress_fingerprint(account)
                    && entry.expires_at > std::time::Instant::now()
            }) {
                return Ok(cached);
            }
        }
        let _slot = self.catalog_capacity.try_acquire().map_err(|_| {
            err(
                ProviderErrorKind::AccountCapacityUnavailable,
                UpstreamSendState::NotSent,
            )
        })?;
        let loaded = self
            .ports
            .accounts()
            .load_credential(account.id(), account.revision())
            .await
            .map_err(|_| {
                err(
                    ProviderErrorKind::ProviderInfrastructureUnavailable,
                    UpstreamSendState::NotSent,
                )
            })?;
        let credential = ClaudeCredential::decode(loaded.credential.expose_to_provider())?;
        let models = tokio::time::timeout(
            std::time::Duration::from_secs(30),
            network::fetch_models(&self.profile, account, &credential),
        )
        .await
        .map_err(|_| err(ProviderErrorKind::Timeout, UpstreamSendState::NotSent))?;
        let models = match models {
            Ok(models) => models,
            Err(failure) => {
                self.record_failure(account, &failure).await;
                return Err(failure);
            }
        };
        let catalog = Catalog {
            revision: account.revision(),
            egress: network::egress_fingerprint(account),
            models,
            observed_at: chrono::Utc::now(),
            expires_at: std::time::Instant::now() + std::time::Duration::from_secs(300),
        };
        let mut catalogs = self.catalogs.lock().await;
        if catalogs.len() >= MAX_CACHED_CATALOGS && !catalogs.contains_key(account.id()) {
            let now = std::time::Instant::now();
            catalogs.retain(|_, item| item.expires_at > now);
            if catalogs.len() >= MAX_CACHED_CATALOGS
                && let Some(evict) = catalogs
                    .iter()
                    .min_by_key(|(_, item)| item.expires_at)
                    .map(|(id, _)| id.clone())
            {
                catalogs.remove(&evict);
            }
        }
        let changed = catalogs
            .get(account.id())
            .is_none_or(|previous| previous.models != catalog.models);
        catalogs.insert(account.id().clone(), catalog.clone());
        if changed {
            self.generation.fetch_add(1, Ordering::Relaxed);
        }
        Ok(catalog)
    }

    async fn model_capabilities(&self) -> Result<Vec<ProviderModelCapabilities>, ProviderError> {
        let mut models =
            BTreeMap::<UpstreamModelId, std::collections::BTreeSet<ProviderAccountId>>::new();
        let accounts = self
            .accounts(None)
            .await?
            .into_iter()
            .filter(|account| {
                account.enabled()
                    && matches!(
                        account.credential_state(),
                        ovload_core::account::CredentialState::Unknown
                            | ovload_core::account::CredentialState::Ready
                    )
            })
            .collect::<Vec<_>>();
        let catalogs = futures::stream::iter(accounts)
            .map(|account| async move {
                let account = self.fresh_account(account).await?;
                self.catalog(&account, false)
                    .await
                    .map(|catalog| (account.id().clone(), catalog))
            })
            .buffer_unordered(4)
            .try_collect::<Vec<_>>()
            .await?;
        for (account, catalog) in catalogs {
            for model in catalog.models {
                models.entry(model).or_default().insert(account.clone());
                if models.len() > MAX_MODELS {
                    return Err(err(ProviderErrorKind::Protocol, UpstreamSendState::NotSent));
                }
            }
        }
        Ok(models
            .into_iter()
            .map(|(model, accounts)| {
                ProviderModelCapabilities::new(
                    model,
                    ModelCapabilities::new(
                        [OperationKind::Generate, OperationKind::CountTokens].into(),
                        None,
                    )
                    .with_upstream_feature_validation(),
                )
                .with_catalog_accounts(accounts)
            })
            .collect())
    }
}

#[async_trait]
impl Provider for ClaudeProvider {
    fn resolve_request_profile(
        &self,
        configuration: &OpaqueProviderData,
    ) -> Result<OpaqueProviderData, ProviderError> {
        resolve_profile(configuration)
    }

    fn default_request_profile(&self) -> Result<Option<OpaqueProviderData>, ProviderError> {
        Ok(Some(profile::defaults()))
    }

    fn request_observation(
        &self,
        operation: &Operation,
        _client_api_key_id: &ClientApiKeyId,
    ) -> ProviderRequestObservation {
        observe_operation(operation)
    }

    fn name(&self) -> &str {
        self.kind.as_str()
    }

    fn catalog_generation(&self) -> ProviderCatalogGeneration {
        ProviderCatalogGeneration::new(self.generation.load(Ordering::Relaxed))
    }

    fn model_catalog_is_exhaustive(&self) -> bool {
        false
    }

    async fn query_model_capabilities(
        &self,
    ) -> Result<Vec<ProviderModelCapabilities>, ProviderError> {
        tokio::time::timeout(
            std::time::Duration::from_secs(30),
            self.model_capabilities(),
        )
        .await
        .map_err(|_| err(ProviderErrorKind::Timeout, UpstreamSendState::NotSent))?
    }

    fn account_scheduler(self: Arc<Self>) -> Arc<dyn AccountScheduler> {
        Arc::new(scheduler::ClaudeAccountScheduler { provider: self })
    }
}

fn resolve_profile(
    configuration: &OpaqueProviderData,
) -> Result<OpaqueProviderData, ProviderError> {
    profile::parse(configuration).map_err(|_| invalid())?;
    Ok(configuration.clone())
}

fn observe_operation(operation: &Operation) -> ProviderRequestObservation {
    let Operation::Generate(request) = operation else {
        return ProviderRequestObservation::default();
    };
    let payload = request.protocol_payload();
    let body = payload.body();
    let reasoning_effort = [
        body.get("output_config")
            .and_then(|value| value.get("effort")),
        body.get("reasoning").and_then(|value| value.get("effort")),
        body.get("reasoning_effort"),
    ]
    .into_iter()
    .flatten()
    .filter_map(Value::as_str)
    .map(str::trim)
    .find(|value| !value.is_empty())
    .map(|value| {
        if value.eq_ignore_ascii_case("extra_high") {
            "xhigh".to_owned()
        } else {
            value.to_ascii_lowercase()
        }
    });
    let is_openai = payload.protocol() == "openai";
    let semantics = is_openai
        .then(|| {
            ovload_protocol::openai::codex_responses_request_semantics(body, payload.context())
        })
        .unwrap_or_default();
    ProviderRequestObservation {
        reasoning_effort: if is_openai {
            semantics.reasoning_effort.or(reasoning_effort)
        } else {
            reasoning_effort
        },
        request_kind: if is_openai {
            semantics.request_kind
        } else {
            Some("turn".to_owned())
        },
        subagent_kind: semantics.subagent_kind,
        compact: semantics.compact,
        ..Default::default()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use ovload_core::operation::{GenerateRequest, ProtocolPayload};
    use serde_json::json;

    #[test]
    fn observes_openai_compaction_and_subagent() {
        let payload = ProtocolPayload::json_object(
            "openai",
            json!({"turn_metadata": "{\"request_kind\":\"compaction\",\"subagent_kind\":\"worker\"}"})
                .as_object()
                .unwrap()
                .clone(),
        ).unwrap();
        let observation = observe_operation(&Operation::Generate(
            GenerateRequest::from_protocol_payload(payload),
        ));
        assert_eq!(observation.request_kind.as_deref(), Some("compaction"));
        assert_eq!(observation.subagent_kind.as_deref(), Some("worker"));
        assert!(observation.compact);
    }

    #[test]
    fn resolves_the_selected_preset_and_fixed_version() {
        let configuration = profile::object(json!({
            "preset":"macos-arm64", "versionMode":"fixed", "cliVersion":"2.1.100"
        }));
        let resolved = resolve_profile(&configuration).unwrap();
        assert_eq!(
            resolved.expose_to_provider(),
            configuration.expose_to_provider()
        );
    }

    #[test]
    fn observes_explicit_effort_from_supported_fields() {
        for (body, expected) in [
            (
                json!({"output_config":{"effort":" EXTRA_HIGH "},"reasoning_effort":"low"}),
                Some("xhigh"),
            ),
            (
                json!({"output_config":{"effort":" "},"reasoning":{"effort":" HIGH "}}),
                Some("high"),
            ),
            (
                json!({"reasoning":{"effort":4},"reasoning_effort":" MEDIUM "}),
                Some("medium"),
            ),
            (json!({"reasoning_effort":false}), None),
        ] {
            let payload =
                ProtocolPayload::json_object("claude", body.as_object().unwrap().clone()).unwrap();
            let operation = Operation::Generate(GenerateRequest::from_protocol_payload(payload));
            let observation = observe_operation(&operation);
            assert_eq!(observation.reasoning_effort.as_deref(), expected);
            assert_eq!(observation.request_kind.as_deref(), Some("turn"));
        }
    }
}
