// Modified for Ovload on 2026-10-27: workspace integration.

//! xAI OAuth account selection, Redis leases, and account feedback.

use std::fmt;
use std::sync::Arc;
use std::time::{Duration, SystemTime};

use chrono::Utc;
use ovload_core::account::{
    AccountAffinity, AccountCandidate, AccountCapacitySnapshot, AccountEligibilityPolicy, AccountErrorReason,
    AccountFeedbackStats, AccountSelectionContext, AccountSelector, CredentialState,
    ProviderAccount, ProviderAccountId, QuotaAccessState, QuotaEvidence, QuotaState,
};
use ovload_core::concurrency::{CapacityWait, ConcurrencyWaitQueue};
use ovload_core::engine::policy::AccountPolicyError;
use ovload_core::provider_ports::{
    ProviderCooldown, ProviderCooldownPort, ProviderCooldownScope, ProviderLeaseAcquisition,
    ProviderLeasePort, ProviderLeaseRequest, ProviderSchedulingLeaseRequest,
    ProviderScopedCooldown,
};
use ovload_core::routing::{ProviderKind, UpstreamModelId};

use super::catalog::{GrokCatalogScope, GrokCredentialCatalogCache};
use super::quota::GrokCredentialQuotaService;
use super::repository::{GrokCredentialRepository, GrokCredentialRepositoryError};
use super::types::UpdateGrokCredentialState;
use crate::{
    GrokCredentialFailure, GrokCredentialFeedbackFuture, GrokSessionBinding, GrokSessionSelection,
    GrokSessionSelector, GrokSessionSelectorError, GrokSessionSelectorFuture, SecretValue,
    SelectedGrokSession,
};

const DEFAULT_RATE_LIMIT_COOLDOWN: Duration = Duration::from_secs(2 * 60);
const MAX_RATE_LIMIT_COOLDOWN: Duration = Duration::from_secs(24 * 60 * 60);
const STREAM_INTERRUPTION_COOLDOWN: Duration = Duration::from_secs(30);
const PAYMENT_REQUIRED_COOLDOWN: Duration = Duration::from_secs(30 * 60);
const MODEL_CAPACITY_COOLDOWN: Duration = Duration::from_secs(3 * 60);
const EMPTY_UPSTREAM_COOLDOWN: Duration = Duration::from_secs(4 * 60);
const UPSTREAM_UNAVAILABLE_COOLDOWN: Duration = Duration::from_secs(2 * 60);
const MODEL_ACCESS_DENIED_COOLDOWN: Duration = Duration::from_secs(5 * 60);
const MODEL_QUOTA_COOLDOWN: Duration = Duration::from_secs(10 * 60);
const MAX_MODEL_COOLDOWN: Duration = Duration::from_secs(24 * 60 * 60);

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum RuntimeCooldownScope {
    Account,
    Model,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct RuntimeCooldown {
    until: SystemTime,
    scope: RuntimeCooldownScope,
}

/// Selects one OAuth session using account ports, the catalog cache, and Redis leases.
pub struct GrokAccountSessionSelector {
    waiting: ConcurrencyWaitQueue<ProviderAccountId>,
    provider_kind: ProviderKind,
    repository: GrokCredentialRepository,
    catalog_cache: Arc<dyn GrokCredentialCatalogCache>,
    quota: Arc<GrokCredentialQuotaService>,
    scheduling: Arc<dyn ProviderLeasePort>,
    cooldowns: Arc<dyn ProviderCooldownPort>,
    account_feedback: Arc<AccountFeedbackStats>,
}

impl GrokAccountSessionSelector {
    #[must_use]
    pub fn new(
        provider_kind: ProviderKind,
        repository: GrokCredentialRepository,
        catalog_cache: Arc<dyn GrokCredentialCatalogCache>,
        quota: Arc<GrokCredentialQuotaService>,
        scheduling: Arc<dyn ProviderLeasePort>,
        cooldowns: Arc<dyn ProviderCooldownPort>,
        account_feedback: Arc<AccountFeedbackStats>,
    ) -> Self {
        Self {
            provider_kind,
            repository,
            catalog_cache,
            quota,
            scheduling,
            cooldowns,
            account_feedback,
            waiting: ConcurrencyWaitQueue::default(),
        }
    }

    async fn select_one(
        &self,
        request: GrokSessionSelection,
    ) -> Result<SelectedGrokSession, GrokSessionSelectorError> {
        let queue_policy = request.account_selection_policy().queue_policy();
        let mut affinity_wait = request
            .account_selection_policy()
            .preferred_account_wait(request.deadline());
        let mut affinity_primary = None;
        let mut waiting = CapacityWait::new(
            &self.waiting,
            queue_policy,
            request.deadline().at(),
            request.concurrency_wait_budget(),
        );
        if let Some(context) = &request.upstream_context {
            waiting = waiting.with_monitoring(
                context.request_id().to_string(),
                serde_json::json!({"layer":"account"}),
            );
        }
        'refresh: loop {
            let diagnostic = request.eligibility() == AccountEligibilityPolicy::BypassForDiagnostic;
            // The store excludes disabled accounts from normal scheduling.
            // Explicitly load a required account for diagnostics even when it is disabled.
            let mut accounts =
                self.repository
                    .list_accounts_for_provider()
                    .await
                    .map_err(|source| {
                        GrokSessionSelectorError::Unavailable(Some(
                            ovload_core::error::ErrorSource::new(source),
                        ))
                    })?;
            if diagnostic
                && let Some(required) = request.required_account()
                && !accounts.iter().any(|account| account.id() == required)
                && let Some(account) =
                    self.repository
                        .account_by_id(required)
                        .await
                        .map_err(|source| {
                            GrokSessionSelectorError::Unavailable(Some(
                                ovload_core::error::ErrorSource::new(source),
                            ))
                        })?
                && account.provider() == &self.provider_kind
            {
                accounts.push(account);
            }
            let accounts = if diagnostic {
                accounts
            } else {
                accounts
                    .into_iter()
                    .filter(|account| {
                        request
                            .account_scope()
                            .allows_model(account.id(), request.upstream_model().as_str())
                    })
                    .collect()
            };
            let accounts = accounts
                .into_iter()
                .filter(|account| {
                    request.upstream_context.as_ref().is_none_or(|context| {
                        context
                            .upstream_adapter_for_account(
                                &self.provider_kind,
                                request.upstream_model(),
                                account.id(),
                            )
                            .is_ok_and(|adapter| {
                                adapter.map_or(!request.adapter_required, |adapter| {
                                    adapter.supports_authentication(account.authentication_kind())
                                })
                            })
                    })
                })
                .collect::<Vec<_>>();
            let catalog_eligible = if diagnostic {
                accounts
            } else {
                // Generation and compaction both use Responses. Check support once per plan.
                let account_scopes = accounts
                    .iter()
                    .map(|account| GrokCatalogScope::for_account(account).ok())
                    .collect::<Vec<_>>();
                let unique_scopes = account_scopes
                    .iter()
                    .flatten()
                    .cloned()
                    .collect::<std::collections::BTreeSet<_>>();
                let support_reads = futures::future::join_all(unique_scopes.iter().map(|scope| {
                    self.catalog_cache
                        .observed_responses_support(scope, request.upstream_model().as_str())
                }))
                .await;
                let support_by_scope = unique_scopes
                    .into_iter()
                    .zip(support_reads)
                    .collect::<std::collections::BTreeMap<_, _>>();
                accounts
                    .into_iter()
                    .zip(account_scopes)
                    .filter_map(|(account, scope)| {
                        let unsupported = scope.is_some_and(|scope| {
                            matches!(support_by_scope.get(&scope), Some(Ok(Some(false))))
                        });
                        (!unsupported).then_some(account)
                    })
                    .collect()
            };
            if catalog_eligible.is_empty() {
                return Err(GrokSessionSelectorError::NoEligibleSession);
            }
            if !diagnostic {
                self.quota.prepare_scheduling(&catalog_eligible).await;
            }
            let account_ids = catalog_eligible
                .iter()
                .map(|account| account.id().clone())
                .collect::<Vec<_>>();
            let scheduling = self
                .scheduling
                .load_state(
                    request.client_api_key_id(),
                    &self.provider_kind,
                    &account_ids,
                    ovload_core::provider_ports::ProviderConcurrencyPool::Shared,
                )
                .await
                .map_err(|source| {
                    GrokSessionSelectorError::Unavailable(Some(
                        ovload_core::error::ErrorSource::new(source),
                    ))
                })?;
            let runtime_cooldowns = if diagnostic {
                std::collections::BTreeMap::new()
            } else {
                self.runtime_cooldowns(&catalog_eligible, request.upstream_model())
                    .await
            };
            let mut candidates = catalog_eligible
                .into_iter()
                .filter(|account| !runtime_cooldowns.contains_key(account.id()))
                .map(|account| {
                    let health = self
                        .account_feedback
                        .scheduling_signals(&self.provider_kind, account.id());
                    let signals = scheduling
                        .signals()
                        .get(account.id())
                        .cloned()
                        .ok_or(GrokSessionSelectorError::Unavailable(None))?
                        .with_provider_quota(self.quota.scheduling_signals(&account))
                        .with_runtime_health(health.0, health.1);
                    Ok(AccountCandidate { account, signals })
                })
                .collect::<Result<Vec<_>, GrokSessionSelectorError>>()?;
            if let Some(required) = request.required_account() {
                candidates.retain(|candidate| candidate.account.id() == required);
            }

            let resolve_affinity = || {
                request.affinity().and_then(|affinity| {
                    candidates
                        .iter()
                        .map(|candidate| candidate.account.id())
                        .filter(|id| !request.excluded_accounts().contains(*id))
                        .max_by_key(|id| affinity.score(id))
                        .cloned()
                })
            };
            let affinity_account = if request.account_selection_policy().openai_account_affinity()
                == AccountAffinity::Preferred
                && !diagnostic
                && request.required_account().is_none()
            {
                affinity_primary
                    .get_or_insert_with(resolve_affinity)
                    .clone()
            } else {
                resolve_affinity()
            };
            let mut context = AccountSelectionContext {
                policy: request.account_selection_policy(),
                now: SystemTime::now(),
                excluded_accounts: request.excluded_accounts().clone(),
                busy_accounts: Default::default(),
                preferred_account: request.required_account().cloned().or(affinity_account),
                preferred_account_overrides_weight: false,
                round_robin_cursor: scheduling.round_robin_cursor(),
                eligibility: request.eligibility(),
                account_scope: (!diagnostic).then(|| Arc::clone(request.account_scope())),
                reserved_concurrency: 0,
            };
            for candidate in &candidates {
                if !waiting.can_try(candidate.account.id()) {
                    context.busy_accounts.insert(candidate.account.id().clone());
                }
            }
            let mut capacity_denied = false;
            let mut retry_after = None;
            loop {
                context.excluded_accounts = request.excluded_accounts().clone();
                let selection = match request.request_policy() {
                    Some(policy) => {
                        policy
                            .select_account(
                                request.attempt_index(),
                                &self.provider_kind,
                                Some(request.upstream_model().as_str()),
                                &candidates,
                                &mut context,
                            )
                            .await
                    }
                    None => Ok(AccountSelector.select(&candidates, &context)),
                };
                let selection = match selection {
                    Ok(selection) => selection,
                    Err(AccountPolicyError::StaleCandidate) => continue 'refresh,
                    Err(AccountPolicyError::Filtered) => {
                        return Err(GrokSessionSelectorError::PolicyFiltered);
                    }
                    Err(AccountPolicyError::Rejected) => {
                        return Err(GrokSessionSelectorError::PolicyRejected);
                    }
                    Err(AccountPolicyError::Fault) => {
                        return Err(GrokSessionSelectorError::PolicyUnavailable);
                    }
                };
                let preferred_busy = request.required_account().is_none()
                    && AccountSelector.preferred_concurrency_blocked(
                        &candidates,
                        &context,
                        selection,
                    );
                if affinity_wait.recheck(preferred_busy).await {
                    continue 'refresh;
                }
                let Some(selection) = selection else {
                    if preferred_busy && affinity_wait.expired() {
                        return Err(ovload_core::concurrency::QueueRejection::Timeout.into());
                    }
                    break;
                };
                let capacity = AccountSelector.capacity_snapshot(&candidates, &context);
                let selected = selection.candidate();
                let selected_id = selected.account.id().clone();
                let selected_revision = selected.account.revision();
                let allows_account_state_mutation = !diagnostic || selected.account.enabled();
                let lease = self
                    .scheduling
                    .try_acquire(ProviderLeaseRequest::Scheduling(
                        ProviderSchedulingLeaseRequest::new(
                            self.provider_kind.clone(),
                            selected_id.clone(),
                            selected_revision,
                            selected.account.effective_concurrency(
                                request
                                    .account_selection_policy()
                                    .max_concurrent_per_account(),
                            ),
                            request.deadline(),
                        )
                        .with_metadata(request.lease_metadata.clone())
                        .with_cancellation(request.cancellation().clone()),
                    ))
                    .await
                    .map_err(|source| {
                        GrokSessionSelectorError::Unavailable(Some(
                            ovload_core::error::ErrorSource::new(source),
                        ))
                    })?;
                let guard = match lease {
                    ProviderLeaseAcquisition::Acquired(guard) => guard,
                    ProviderLeaseAcquisition::Busy {
                        retry_after: candidate_retry,
                    } => {
                        capacity_denied = true;
                        retry_after = minimum_retry_after(retry_after, candidate_retry);
                        context.busy_accounts.insert(selected_id);
                        continue;
                    }
                };

                let loaded = self
                    .repository
                    .load(&selected_id, selected_revision)
                    .await
                    .map_err(|source| {
                        GrokSessionSelectorError::InvalidSession(Some(
                            ovload_core::error::ErrorSource::new(source),
                        ))
                    })?;
                if !diagnostic
                    && loaded
                        .refresh_token_expires_at
                        .is_some_and(|expires_at| expires_at <= Utc::now())
                {
                    return Err(GrokSessionSelectorError::InvalidSession(None));
                }
                let binding = GrokSessionBinding::new(selected_id.as_str())
                    .map_err(|source| {
                        GrokSessionSelectorError::InvalidSession(Some(
                            ovload_core::error::ErrorSource::new(source),
                        ))
                    })?
                    .with_outbound_proxy(loaded.account.outbound_proxy().cloned());
                let upstream_user_id = loaded
                    .account
                    .upstream_user_id()
                    .ok_or(GrokSessionSelectorError::InvalidSession(None))?;
                let session = SelectedGrokSession::new(
                    selected_id,
                    selected_revision,
                    loaded.access_token,
                    SecretValue::new(upstream_user_id),
                    loaded
                        .account
                        .email()
                        .map(|value| SecretValue::new(value.to_owned())),
                    binding,
                    guard,
                )
                .map_err(|source| {
                    GrokSessionSelectorError::InvalidSession(Some(
                        ovload_core::error::ErrorSource::new(source),
                    ))
                })?
                .with_account_snapshot(ovload_core::account::AccountHistorySnapshot::from_account(
                    &loaded.account,
                ))
                .with_capacity_snapshot(
                    capacity.map(AccountCapacitySnapshot::with_acquired_request),
                );
                if !waiting.elapsed().is_zero() {
                    tracing::info!(
                        queue_layer = "account",
                        queue_wait_ms = waiting.elapsed().as_millis() as u64,
                        "Queued xAI request acquired an account slot"
                    );
                }
                return Ok(if allows_account_state_mutation {
                    session
                } else {
                    session.without_account_state_mutation()
                });
            }

            let wait_candidates = AccountSelector.wait_candidates(&candidates, &context);
            if !diagnostic && queue_policy.max_waiting > 0 && !wait_candidates.is_empty() {
                AccountSelector
                    .wait_for_capacity(&mut waiting, &wait_candidates, &candidates, &context)
                    .await
                    .map_err(|error| {
                        tracing::info!(
                            queue_layer = "account",
                            queue_wait_ms = waiting.elapsed().as_millis() as u64,
                            reason = %error,
                            "Queued xAI request could not acquire an account slot"
                        );
                        GrokSessionSelectorError::QueueRejected(error)
                    })?;
                continue;
            }
            if capacity_denied {
                return Err(GrokSessionSelectorError::CapacityUnavailable { retry_after });
            }
            // For pinned requests consider only the required account; otherwise use the earliest cooldown expiry.
            let cooled = match request.required_account() {
                Some(required) => runtime_cooldowns.get(required).copied(),
                None => runtime_cooldowns
                    .values()
                    .copied()
                    .min_by_key(|item| item.until),
            };
            if let Some(cooled) = cooled {
                let retry_after = cooled
                    .until
                    .duration_since(SystemTime::now())
                    .ok()
                    .filter(|remaining| !remaining.is_zero());
                return Err(match cooled.scope {
                    RuntimeCooldownScope::Account => {
                        GrokSessionSelectorError::AccountCoolingDown { retry_after }
                    }
                    RuntimeCooldownScope::Model => {
                        GrokSessionSelectorError::ModelCoolingDown { retry_after }
                    }
                });
            }
            return Err(GrokSessionSelectorError::NoEligibleSession);
        }
    }

    async fn runtime_cooldowns(
        &self,
        accounts: &[ProviderAccount],
        upstream_model: &UpstreamModelId,
    ) -> std::collections::BTreeMap<ProviderAccountId, RuntimeCooldown> {
        let now = SystemTime::now();
        let model_scope = ProviderCooldownScope::upstream_model(upstream_model.clone());
        // Read account and model cooldowns in parallel.
        let account_reads = futures::future::join_all(
            accounts
                .iter()
                .map(|account| self.cooldowns.read(account.id())),
        );
        let model_reads = futures::future::join_all(
            accounts
                .iter()
                .map(|account| self.cooldowns.read_scoped(account.id(), &model_scope)),
        );
        let (account_reads, model_reads) = futures::join!(account_reads, model_reads);
        let mut cooled = std::collections::BTreeMap::new();
        for ((account, account_read), model_read) in
            accounts.iter().zip(account_reads).zip(model_reads)
        {
            if let Ok(Some(cooldown)) = account_read
                && cooldown.until() > now
            {
                // Upstream rate limits can survive local credential rotation.
                insert_runtime_cooldown(
                    &mut cooled,
                    account.id(),
                    cooldown.until(),
                    RuntimeCooldownScope::Account,
                );
            }
            if let Ok(Some(cooldown)) = model_read
                && cooldown.until() > now
            {
                insert_runtime_cooldown(
                    &mut cooled,
                    account.id(),
                    cooldown.until(),
                    RuntimeCooldownScope::Model,
                );
            }
        }
        cooled
    }

    async fn record_runtime_cooldown(&self, session: &SelectedGrokSession, duration: Duration) {
        let cooldown_until = SystemTime::now()
            .checked_add(duration)
            .unwrap_or_else(SystemTime::now);
        let _ = self
            .cooldowns
            .put_if_later(ProviderCooldown::new(
                session.account_id().clone(),
                session.credential_revision(),
                cooldown_until,
            ))
            .await;
    }

    async fn record_model_runtime_cooldown(
        &self,
        session: &SelectedGrokSession,
        upstream_model: UpstreamModelId,
        duration: Duration,
    ) {
        let cooldown_until = SystemTime::now()
            .checked_add(duration)
            .unwrap_or_else(SystemTime::now);
        let _ = self
            .cooldowns
            .put_scoped_if_later(ProviderScopedCooldown::new(
                session.account_id().clone(),
                session.credential_revision(),
                ProviderCooldownScope::upstream_model(upstream_model),
                cooldown_until,
            ))
            .await;
    }

    async fn persist_quota_failure(
        &self,
        session: &SelectedGrokSession,
        observed_at: chrono::DateTime<Utc>,
    ) {
        // A conflict means this observation lost to a newer revision or quota update.
        if let Err(error) = self
            .repository
            .update_quota_access(
                session.account_id().clone(),
                session.credential_revision(),
                QuotaState::exhausted(QuotaEvidence::UsageLimitReached, observed_at.into(), None),
            )
            .await
            && !matches!(
                error,
                GrokCredentialRepositoryError::Conflict(_)
                    | GrokCredentialRepositoryError::StaleCredentialRevision(_)
            )
        {
            tracing::warn!(
                account_id = %session.account_id(),
                %error,
                "xAI account failure state write failed"
            );
        }
    }
}

impl fmt::Debug for GrokAccountSessionSelector {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter
            .debug_struct("GrokAccountSessionSelector")
            .field("repository", &self.repository)
            .field("catalog_cache", &"[TTL_CACHE]")
            .field("quota", &self.quota)
            .field("scheduling", &"[SCHEDULING_PORT]")
            .field("cooldowns", &"[COOLDOWN_PORT]")
            .finish()
    }
}

impl GrokSessionSelector for GrokAccountSessionSelector {
    fn select(&self, request: GrokSessionSelection) -> GrokSessionSelectorFuture<'_> {
        Box::pin(self.select_one(request))
    }

    fn record_failure<'a>(
        &'a self,
        session: &'a SelectedGrokSession,
        failure: GrokCredentialFailure,
    ) -> GrokCredentialFeedbackFuture<'a> {
        Box::pin(async move {
            if !session.allows_account_state_mutation() {
                return;
            }
            let observed_at = Utc::now();
            match failure {
                GrokCredentialFailure::Unauthorized | GrokCredentialFailure::AccessDenied => {
                    let (credential_state, error_reason, message) = if matches!(failure, GrokCredentialFailure::Unauthorized) {
                        (CredentialState::Expired, AccountErrorReason::AccessTokenExpired, "Upstream rejected the access token")
                    } else {
                        (CredentialState::Invalid, AccountErrorReason::CredentialInvalid, "Upstream account access was denied")
                    };
                    if let Err(error) = self.repository.update_state(&UpdateGrokCredentialState {
                        account_id: session.account_id().clone(),
                        expected_revision: session.credential_revision(),
                        credential_state,
                        error_reason: Some(error_reason),
                        error_message: Some(message.to_owned()),
                        observed_at,
                    }).await {
                        tracing::warn!(account_id = %session.account_id(), %error, "Grok credential state update failed");
                    }
                }
                GrokCredentialFailure::QuotaExhausted
                | GrokCredentialFailure::FreeQuotaExhausted => {
                    self.persist_quota_failure(session, observed_at).await;
                }
                // A bare 402 is not proof that the account has exhausted its quota.
                // Apply only a short runtime cooldown.
                // Persist quota exhaustion only when supported by structured evidence.
                GrokCredentialFailure::PaymentRequired { retry_after } => {
                    let retry_after = retry_after
                        .unwrap_or(PAYMENT_REQUIRED_COOLDOWN)
                        .min(MAX_RATE_LIMIT_COOLDOWN);
                    self.record_runtime_cooldown(session, retry_after).await;
                }
                // Free-model limits recover in a rolling window specific to that model.
                // Use a model-scoped runtime cooldown that can survive a restart.
                // Other models remain available on the account.
                GrokCredentialFailure::ModelQuotaExhausted {
                    upstream_model,
                    retry_after,
                } => {
                    let retry_after =
                        bounded_cooldown(retry_after, MODEL_QUOTA_COOLDOWN, MAX_MODEL_COOLDOWN);
                    self.record_model_runtime_cooldown(session, upstream_model, retry_after)
                        .await;
                }
                GrokCredentialFailure::ModelAccessDenied {
                    upstream_model,
                    retry_after,
                } => {
                    let retry_after = bounded_cooldown(
                        retry_after,
                        MODEL_ACCESS_DENIED_COOLDOWN,
                        MAX_MODEL_COOLDOWN,
                    );
                    self.record_model_runtime_cooldown(session, upstream_model, retry_after)
                        .await;
                }
                GrokCredentialFailure::ModelCapacity { upstream_model } => {
                    if upstream_model.as_str().contains("multi-agent") {
                        self.record_model_runtime_cooldown(
                            session,
                            upstream_model,
                            MODEL_CAPACITY_COOLDOWN,
                        )
                        .await;
                    } else {
                        self.record_runtime_cooldown(session, MODEL_CAPACITY_COOLDOWN)
                            .await;
                    }
                }
                GrokCredentialFailure::EmptyUpstream => {
                    self.record_runtime_cooldown(session, EMPTY_UPSTREAM_COOLDOWN)
                        .await;
                }
                GrokCredentialFailure::UpstreamUnavailable => {
                    self.record_runtime_cooldown(session, UPSTREAM_UNAVAILABLE_COOLDOWN)
                        .await;
                }
                GrokCredentialFailure::RateLimited { retry_after } => {
                    let retry_after = retry_after
                        .unwrap_or(DEFAULT_RATE_LIMIT_COOLDOWN)
                        .min(MAX_RATE_LIMIT_COOLDOWN);
                    self.record_runtime_cooldown(session, retry_after).await;
                }
                GrokCredentialFailure::StreamInterrupted => {
                    self.record_runtime_cooldown(session, STREAM_INTERRUPTION_COOLDOWN)
                        .await;
                }
            }
        })
    }

    fn record_success<'a>(
        &'a self,
        session: &'a SelectedGrokSession,
    ) -> GrokCredentialFeedbackFuture<'a> {
        Box::pin(async move {
            if !session.allows_account_state_mutation() {
                return;
            }
            let Ok(current) = self.repository.load_current(session.account_id()).await else {
                return;
            };
            let account = &current.account;
            if account.revision() != session.credential_revision() || !account.enabled() {
                return;
            }
            if let Err(error) = self.cooldowns.clear_after_success(account.id(), account.revision()).await {
                tracing::warn!(account_id = %account.id(), %error, "xAI cooldown recovery failed");
            }
            let observed_at = Utc::now();
            if account.credential_state() != CredentialState::Ready
                && let Err(error) = self
                    .repository
                    .update_state(&UpdateGrokCredentialState {
                        account_id: account.id().clone(),
                        expected_revision: account.revision(),
                        credential_state: CredentialState::Ready,
                        error_reason: None,
                        error_message: None,
                        observed_at,
                    })
                    .await
            {
                tracing::warn!(
                    account_id = %account.id(),
                    error = %error,
                    "xAI account state recovery after successful upstream response failed"
                );
            }
            // An in-flight request can succeed after a separate request reports quota exhaustion.
            // Confirmed success can restore access without proactively selecting exhausted accounts.
            if account.quota().access() == QuotaAccessState::Exhausted
                && let Err(error) = self
                    .repository
                    .update_quota_access(
                        account.id().clone(),
                        account.revision(),
                        QuotaState::allowed(observed_at.into()),
                    )
                    .await
            {
                tracing::warn!(
                    account_id = %account.id(),
                    error = %error,
                    "xAI quota recovery after successful upstream response failed"
                );
            }
        })
    }
}

fn minimum_retry_after(left: Option<Duration>, right: Option<Duration>) -> Option<Duration> {
    match (left, right) {
        (Some(left), Some(right)) => Some(left.min(right)),
        (Some(value), None) | (None, Some(value)) => Some(value),
        (None, None) => None,
    }
}

fn bounded_cooldown(
    retry_after: Option<Duration>,
    default: Duration,
    maximum: Duration,
) -> Duration {
    retry_after
        .filter(|duration| !duration.is_zero())
        .unwrap_or(default)
        .min(maximum)
}

fn insert_runtime_cooldown(
    cooldowns: &mut std::collections::BTreeMap<ProviderAccountId, RuntimeCooldown>,
    account_id: &ProviderAccountId,
    until: SystemTime,
    scope: RuntimeCooldownScope,
) {
    let replacement = RuntimeCooldown { until, scope };
    if cooldowns
        .get(account_id)
        .is_none_or(|current| current.until < until)
    {
        cooldowns.insert(account_id.clone(), replacement);
    }
}
