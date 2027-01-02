//! Claude account selection, scoped concurrency waiting, health feedback, and dispatch.

use std::collections::BTreeSet;
use std::sync::Arc;
use std::time::{Duration, Instant, SystemTime};

use async_trait::async_trait;
use ovload_core::account::{
    AccountCandidate, AccountEligibilityPolicy, AccountErrorReason, AccountRuntimeSignals,
    AccountSelectionContext, AccountSelector, AccountStateChange, CredentialState, ProviderAccount,
};
use ovload_core::concurrency::CapacityWait;
use ovload_core::engine::AttemptContext;
use ovload_core::engine::provider::{AccountScheduler, ProviderRequest, ProviderSelectionObservation, ScheduledProviderAttempt};
use ovload_core::error::{ProviderError, ProviderErrorKind};
use ovload_core::operation::Operation;
use ovload_core::provider_ports::{
    ProviderConcurrencyPool, ProviderCooldown, ProviderCooldownScope, ProviderLeaseAcquisition, ProviderLeaseGuard,
    ProviderLeaseRequest, ProviderSchedulingLeaseRequest,
};
use ovload_core::routing::UpstreamModelId;
use ovload_core::upstream::UpstreamSendState;

use super::{ClaudeCredential, ClaudeProvider, err, execution};

pub(crate) struct ClaudeAccountScheduler {
    pub(crate) provider: Arc<ClaudeProvider>,
}

pub(crate) struct SelectedClaudeAccount {
    pub(crate) account: ProviderAccount,
    pub(crate) credential: ClaudeCredential,
    pub(crate) observation: ProviderSelectionObservation,
    pub(crate) _guard: Box<dyn ProviderLeaseGuard>,
}

fn denied() -> ProviderError {
    err(
        ProviderErrorKind::RequestPolicyDenied,
        UpstreamSendState::NotSent,
    )
    .with_retry_prohibited()
}

fn infra() -> ProviderError {
    err(
        ProviderErrorKind::ProviderInfrastructureUnavailable,
        UpstreamSendState::NotSent,
    )
}

fn can_refresh(candidate: &AccountCandidate, now: SystemTime) -> bool {
    let account = &candidate.account;
    account.authentication_kind() == "oauth"
        && account.has_refresh_token()
        && account.enabled()
        && matches!(account.credential_state(), CredentialState::Unknown | CredentialState::Ready)
        && !account.quota().is_exhausted()
        && !candidate.signals.cooldown.is_some_and(|cooldown| cooldown.is_active(now))
}

fn should_refresh_after_lease(
    candidate: &AccountCandidate,
    now: SystemTime,
    refreshed: bool,
) -> bool {
    can_refresh(candidate, now)
        && !(refreshed
            && candidate.account.access_token_expires_at().is_some_and(|expiry| expiry > now))
}

#[cfg(test)]
#[test]
fn short_lived_refreshed_token_is_reused_until_expiry() {
    use ovload_core::account::{CredentialRevision, ProviderAccountId};
    use ovload_core::routing::ProviderKind;

    let now = std::time::UNIX_EPOCH + Duration::from_secs(60);
    let expiry = now + Duration::from_secs(1);
    let account = ProviderAccount::new(
        ProviderAccountId::new("acct_claude_refresh").unwrap(),
        ProviderKind::new("claude").unwrap(),
        "test".into(),
        None,
        "oauth".into(),
        CredentialRevision::new(2).unwrap(),
        Some(expiry),
    )
    .with_refresh_schedule(true, Some(now));
    let candidate = AccountCandidate {
        account,
        signals: AccountRuntimeSignals {
            in_flight: 0,
            last_started_at: None,
            quota_reset_at: None,
            quota_remaining_rank: None,
            cooldown: None,
            failure_rate_basis_points: None,
            first_output_latency_ms: None,
        },
    };
    assert!(should_refresh_after_lease(&candidate, now, false));
    assert!(!should_refresh_after_lease(&candidate, now, true));
    assert!(should_refresh_after_lease(&candidate, expiry, true));
}

#[async_trait]
impl AccountScheduler for ClaudeAccountScheduler {
    async fn schedule(
        self: Arc<Self>,
        request: ProviderRequest,
        context: AttemptContext,
    ) -> Result<ScheduledProviderAttempt, ProviderError> {
        if request.candidate().provider() != &self.provider.kind
            || !matches!(
                request.operation(),
                Operation::Generate(_) | Operation::CountTokens(_)
            )
        {
            return Err(denied());
        }
        let model = request
            .candidate()
            .upstream_model()
            .cloned()
            .ok_or_else(denied)?;

        let selected = tokio::select! {
            biased;
            _ = context.cancellation().cancelled() => return Err(err(ProviderErrorKind::Cancelled, UpstreamSendState::NotSent)),
            _ = context.deadline().wait() => return Err(err(ProviderErrorKind::Timeout, UpstreamSendState::NotSent)),
            selected = self.select(&request, &context, &model) => selected?,
        };
        let account_id = selected.account.id().clone();
        let needs_lock = selected.account.needs_auto_os_lock();
        let adapter =
            context.upstream_adapter_for_account(&self.provider.kind, &model, &account_id)?;
        let selected = Arc::new(selected);
        let provider = Arc::clone(&self.provider);
        let kind = provider.kind.clone();
        let operation = request.operation().clone();
        let requirements = operation.capability_requirements();
        let terminal_context = context.clone();
        let middleware_model = model.as_str().to_owned();
        Ok(ScheduledProviderAttempt::new(
            kind.clone(),
            account_id.clone(),
            Box::pin(async move {
                context
                    .execute_middleware(
                        operation,
                        kind,
                        Some(middleware_model),
                        account_id,
                        Box::new(move |operation, headers| {
                            Box::pin(async move {
                                if operation.capability_requirements() != requirements {
                                    return Err(denied());
                                }
                                if let Some(adapter) = adapter {
                                    return execution::run_managed_adapter(
                                        provider,
                                        selected,
                                        model,
                                        terminal_context,
                                        operation,
                                        headers,
                                        adapter,
                                    );
                                }
                                execution::stream_operation(
                                    provider,
                                    selected,
                                    model,
                                    terminal_context,
                                    operation,
                                    headers,
                                )
                            })
                        }),
                    )
                    .await
            }),
        ).with_auto_os_lock(needs_lock))
    }
}

impl ClaudeAccountScheduler {
    async fn select(
        &self,
        request: &ProviderRequest,
        context: &AttemptContext,
        model: &UpstreamModelId,
    ) -> Result<SelectedClaudeAccount, ProviderError> {
        let started = Instant::now();
        let policy = context.account_selection_policy().queue_policy();
        let mut waiting = CapacityWait::new(
            &self.provider.waiting,
            policy,
            context.deadline().at(),
            context.concurrency_wait_budget(),
        );
        let account_ids = match context.required_account() {
            Some(account) => vec![account.clone()],
            None => request
                .candidate()
                .account_scope()
                .account_ids_for_model(&self.provider.kind, model.as_str())
                .cloned()
                .collect(),
        };
        let preferred = context.preferred_cache_account(request.operation(), account_ids.iter());
        let mut affinity_wait = context
            .account_selection_policy()
            .preferred_account_wait(context.deadline());
        let mut refresh_failure = None;
        let mut refresh_excluded = BTreeSet::new();
        let mut expiry_recovery_attempted = BTreeSet::new();
        let mut refreshed_accounts = BTreeSet::new();
        'refresh: loop {
            let mut accounts = Vec::new();
            for account in self.provider.accounts(Some(&account_ids)).await? {
                if context
                    .required_account()
                    .is_some_and(|required| required != account.id())
                    || (!context.is_diagnostic_required_account()
                        && !request
                            .candidate()
                            .account_scope()
                            .allows_model(account.id(), model.as_str()))
                    || context.excluded_accounts().contains(account.id())
                    || refresh_excluded.contains(account.id())
                    || (!context.is_diagnostic_required_account() && (!account.enabled()
                        || !matches!(account.credential_state(), CredentialState::Unknown | CredentialState::Ready)))
                    || !account.model_access().allows(model.as_str())
                {
                    continue;
                }

                let adapter = context.upstream_adapter_for_account(
                    &self.provider.kind,
                    model,
                    account.id(),
                )?;
                if adapter.is_some_and(|adapter| {
                    !adapter.supports_authentication(account.authentication_kind())
                }) {
                    continue;
                }
                accounts.push(account);
            }
            if accounts.is_empty()
                && let Some(error) = refresh_failure
            {
                return Err(error);
            }
            let ids = accounts.iter().map(|a| a.id().clone()).collect::<Vec<_>>();
            let state = self
                .provider
                .ports
                .leases()
                .load_state(
                    context.client_api_key_ref(),
                    &self.provider.kind,
                    &ids,
                    ProviderConcurrencyPool::Shared,
                )
                .await
                .map_err(|_| infra())?;
            let mut candidates = Vec::with_capacity(accounts.len());
            for account in accounts {
                let mut cooldown = self
                    .provider
                    .ports
                    .cooldowns()
                    .read(account.id())
                    .await
                    .map_err(|_| infra())?
                    .filter(|c| c.credential_revision() == account.revision())
                    .map(|c| c.scheduling_state());
                if let Some(group) = ["sonnet", "opus"].into_iter().find(|group| {
                    model.as_str().split('-').any(|part| part.eq_ignore_ascii_case(group))
                }) {
                    let scope = ProviderCooldownScope::model_group(group);
                    if let Some(scoped) = self.provider.ports.cooldowns().read_scoped(account.id(), &scope)
                        .await.map_err(|_| infra())?
                        .filter(|scoped| {
                            let revision = scoped.credential_revision();
                            // Subscription quota spans OAuth token rotations, but a stale
                            // account snapshot must not consume a newer revision's state.
                            revision == account.revision()
                                || (account.authentication_kind() == "oauth" && revision < account.revision())
                        })
                        .filter(|scoped| cooldown.as_ref().is_none_or(|current| scoped.until() > current.until))
                    {
                        cooldown = Some(ProviderCooldown::new(account.id().clone(), account.revision(), scoped.until()).scheduling_state());
                    }
                }
                let health = self
                    .provider
                    .ports
                    .account_feedback()
                    .scheduling_signals(&self.provider.kind, account.id());
                let signals = state
                    .signals()
                    .get(account.id())
                    .cloned()
                    .unwrap_or(AccountRuntimeSignals {
                        in_flight: 0,
                        last_started_at: None,
                        quota_reset_at: None,
                        quota_remaining_rank: None,
                        cooldown: None,
                        failure_rate_basis_points: None,
                        first_output_latency_ms: None,
                    })
                    .with_rate_limit(cooldown)
                    .with_runtime_health(health.0, health.1);
                candidates.push(AccountCandidate { account, signals });
            }
            let mut selection_context = AccountSelectionContext {
                client_os: None,
                tenant_tracker: None,
                caller_key: None,
                policy: context.account_selection_policy(),
                now: SystemTime::now(),
                excluded_accounts: context.excluded_accounts().clone(),
                busy_accounts: BTreeSet::new(),
                preferred_account: preferred.clone(),
                preferred_account_overrides_weight: false,
                round_robin_cursor: state.round_robin_cursor(),
                eligibility: if context.is_diagnostic_required_account() {
                    AccountEligibilityPolicy::BypassForDiagnostic
                } else {
                    AccountEligibilityPolicy::Enforce
                },
                account_scope: context.account_scope().cloned(),
                reserved_concurrency: 0,
            };
            for candidate in &candidates {
                if !waiting.can_try(candidate.account.id()) {
                    selection_context
                        .busy_accounts
                        .insert(candidate.account.id().clone());
                }
            }
            // Core excludes expired access tokens. Try one recovery at a time only
            // when no account can otherwise be scheduled or queued.
            if !context.is_diagnostic_required_account()
                && let Some(expired) = candidates.iter().find(|candidate| {
                    let account = &candidate.account;
                    !expiry_recovery_attempted.contains(account.id())
                        && can_refresh(candidate, selection_context.now)
                        && account.access_token_expires_at().is_some_and(|expires| expires <= selection_context.now)
                        && selection_context.account_scope.as_ref().is_none_or(|scope| scope.allows(account.id()))
                })
                && AccountSelector.wait_candidates(&candidates, &selection_context).is_empty()
            {
                expiry_recovery_attempted.insert(expired.account.id().clone());
                match self.provider.refresh_account(&expired.account, false).await {
                    Ok(_) => {
                        refreshed_accounts.insert(expired.account.id().clone());
                    }
                    Err(failure) => refresh_failure = Some(failure),
                }
                continue 'refresh;
            }
            loop {
                let selection = match context
                    .select_account(
                        &self.provider.kind,
                        Some(model.as_str()),
                        &candidates,
                        &mut selection_context,
                    )
                    .await
                {
                    Ok(selection) => selection,
                    Err(ovload_core::engine::policy::AccountPolicyError::StaleCandidate) => {
                        continue 'refresh;
                    }
                    Err(ovload_core::engine::policy::AccountPolicyError::Fault) => {
                        return Err(infra());
                    }
                    Err(_) => return Err(denied()),
                };
                let preferred_busy = AccountSelector.preferred_concurrency_blocked(
                    &candidates,
                    &selection_context,
                    selection,
                );
                if affinity_wait.recheck(preferred_busy).await {
                    continue 'refresh;
                }
                let Some(selection) = selection else {
                    if preferred_busy && affinity_wait.expired() {
                        return Err(err(
                            ProviderErrorKind::ConcurrencyQueueTimeout,
                            UpstreamSendState::NotSent,
                        ));
                    }
                    let keys = AccountSelector.wait_candidates(&candidates, &selection_context);
                    if !context.is_diagnostic_required_account()
                        && policy.max_waiting > 0
                        && !keys.is_empty()
                    {
                        AccountSelector
                            .wait_for_capacity(&mut waiting, &keys, &candidates, &selection_context)
                            .await
                            .map_err(|f| err(f.provider_kind(), UpstreamSendState::NotSent))?;
                        continue 'refresh;
                    }
                    if keys.is_empty() && let Some(failure) = refresh_failure {
                        return Err(failure);
                    }
                    return Err(err(
                        if keys.is_empty() {
                            ProviderErrorKind::NoEligibleAccount
                        } else {
                            ProviderErrorKind::AccountCapacityUnavailable
                        },
                        UpstreamSendState::NotSent,
                    ));
                };
                let account = &selection.candidate().account;
                let lease = ProviderSchedulingLeaseRequest::new(
                    self.provider.kind.clone(),
                    account.id().clone(),
                    account.revision(),
                    selection_context.concurrency_limit(account),
                    context.deadline(),
                )
                .with_cancellation(context.cancellation().clone())
                .with_metadata(context.lease_metadata());
                match self
                    .provider
                    .ports
                    .leases()
                    .try_acquire(ProviderLeaseRequest::Scheduling(lease))
                    .await
                    .map_err(|_| infra())?
                {
                    ProviderLeaseAcquisition::Busy { .. } => {
                        selection_context.busy_accounts.insert(account.id().clone());
                    }
                    ProviderLeaseAcquisition::Acquired(guard) => {
                        if should_refresh_after_lease(
                            selection.candidate(),
                            SystemTime::now(),
                            refreshed_accounts.contains(account.id()),
                        ) {
                            match self.provider.fresh_account(account.clone()).await {
                                Ok(fresh) if fresh.revision() == account.revision() => {}
                                Ok(_) => {
                                    refreshed_accounts.insert(account.id().clone());
                                    continue 'refresh;
                                }
                                Err(failure) => {
                                    refresh_failure = Some(failure);
                                    refresh_excluded.insert(account.id().clone());
                                    continue 'refresh;
                                }
                            }
                        }
                        let observation = ProviderSelectionObservation::new(
                            u64::try_from(started.elapsed().as_millis()).unwrap_or(u64::MAX),
                            AccountSelector.capacity_snapshot(&candidates, &selection_context)
                                .map(|capacity| capacity.with_acquired_request()),
                        );
                        let loaded = self
                            .provider
                            .ports
                            .accounts()
                            .load_credential(account.id(), account.revision())
                            .await
                            .map_err(|_| infra())?;
                        if loaded.account.provider() != &self.provider.kind
                            || !loaded.account.model_access().allows(model.as_str())
                        {
                            return Err(denied());
                        }
                        if !context.is_diagnostic_required_account()
                            && (!loaded.account.enabled()
                                || !matches!(
                                    loaded.account.credential_state(),
                                    CredentialState::Unknown | CredentialState::Ready
                                ))
                        {
                            drop(guard);
                            continue 'refresh;
                        }
                        let credential =
                            ClaudeCredential::decode(loaded.credential.expose_to_provider())?;
                        return Ok(SelectedClaudeAccount {
                            account: loaded.account,
                            credential,
                            observation,
                            _guard: guard,
                        });
                    }
                }
            }
        }
    }
}

fn credential_failure(
    failure: &ProviderError,
    oauth: bool,
) -> Option<(CredentialState, AccountErrorReason, &'static str)> {
    let (state, reason, message) = match failure.kind() {
        ProviderErrorKind::Unauthorized if oauth => (
            CredentialState::Expired,
            AccountErrorReason::AccessTokenExpired,
            "Upstream rejected the access token",
        ),
        ProviderErrorKind::Unauthorized | ProviderErrorKind::PermissionDenied => {
            let suspended = failure.kind() == ProviderErrorKind::PermissionDenied
                && failure.raw_upstream_error()
                    .and_then(|body| serde_json::from_str::<serde_json::Value>(body.as_str()).ok())
                    .is_some_and(|body| {
                        ["type", "message"].into_iter().any(|field| {
                            body["error"][field].as_str().is_some_and(|value| {
                                let value = value.to_ascii_lowercase();
                                value.contains("suspended") || value.contains("banned")
                            })
                        })
                    });
            if suspended {
                (CredentialState::Banned, AccountErrorReason::AccountBanned, "Upstream suspended the account")
            } else {
                (CredentialState::Invalid, AccountErrorReason::CredentialInvalid, "Upstream account access was denied")
            }
        }
        _ => return None,
    };
    Some((state, reason, message))
}

#[cfg(test)]
#[test]
fn unauthorized_and_forbidden_responses_map_to_account_errors() {
    for (status, oauth, body, expected) in [
        (401, true, "", (CredentialState::Expired, AccountErrorReason::AccessTokenExpired)),
        (401, false, "", (CredentialState::Invalid, AccountErrorReason::CredentialInvalid)),
        (403, true, "", (CredentialState::Invalid, AccountErrorReason::CredentialInvalid)),
        (403, true, r#"{"error":{"message":"Account suspended"}}"#,
            (CredentialState::Banned, AccountErrorReason::AccountBanned)),
    ] {
        let failure = ProviderError::from_relay_status(status)
            .with_raw_upstream_error(ovload_core::error::RawUpstreamError::new(body.to_owned()));
        assert_eq!(credential_failure(&failure, oauth).map(|(state, reason, _)| (state, reason)), Some(expected));
    }
}

impl ClaudeProvider {
    pub(crate) async fn record_failure(&self, account: &ProviderAccount, failure: &ProviderError) {
        if failure.send_state() == UpstreamSendState::NotSent
            && !matches!(failure.upstream_status(), Some(401 | 403))
        {
            return;
        }
        let update = async {
            let oauth = account.authentication_kind() == "oauth";
            let cred_failure = credential_failure(failure, oauth);
            let default_cooldown = match failure.kind() {
                ProviderErrorKind::RateLimited | ProviderErrorKind::UpstreamCapacityUnavailable => {
                    failure.retry_after()
                }
                ProviderErrorKind::QuotaExhausted => {
                    Some(failure.retry_after().unwrap_or(Duration::from_secs(3600)))
                }
                _ => None,
            };
            if account.authentication_kind() == "api_key" {
                match account.effective_api_retry_policy().classify_failure(
                    failure,
                    cred_failure.is_some(),
                    default_cooldown,
                ) {
                    ovload_core::account::ApiAccountFailureAction::Ignore => return Ok(()),
                    ovload_core::account::ApiAccountFailureAction::MarkInvalid => {
                        let (state, reason, message) = cred_failure.unwrap_or((
                            CredentialState::Invalid,
                            AccountErrorReason::CredentialInvalid,
                            "Upstream account access was denied",
                        ));
                        return self
                            .write_state(account, state, false, Some((reason, message)))
                            .await
                            .map(|_| ());
                    }
                    ovload_core::account::ApiAccountFailureAction::Cooldown(delay) => {
                        let until = SystemTime::now().checked_add(delay).ok_or(())?;
                        self.ports
                            .cooldowns()
                            .put_if_later(ProviderCooldown::new(
                                account.id().clone(),
                                account.revision(),
                                until,
                            ))
                            .await
                            .map_err(|_| ())?;
                        return Ok(());
                    }
                }
            }
            if let Some((state, reason, message)) = cred_failure {
                return self.write_state(account, state, false, Some((reason, message)))
                    .await.map(|_| ());
            }
            let Some(delay) = default_cooldown else {
                return Ok(());
            };
            let until = SystemTime::now().checked_add(delay).ok_or(())?;
            self.ports
                .cooldowns()
                .put_if_later(ProviderCooldown::new(
                    account.id().clone(),
                    account.revision(),
                    until,
                ))
                .await
                .map_err(|_| ())?;
            Ok(())
        };
        let reason = match tokio::time::timeout(Duration::from_secs(2), update).await {
            Ok(Ok(())) => return,
            Ok(Err(())) => "write_failed",
            Err(_) => "timeout",
        };
        tracing::warn!(
            provider = "claude",
            account_id = %account.id(),
            credential_revision = account.revision().get(),
            operation = "record_provider_failure_state",
            reason,
            "Provider credential state update failed"
        );
    }

    pub(crate) async fn record_success(&self, account: &ProviderAccount, diagnostic: bool) {
        let update = async {
            if !self
                .write_state(account, CredentialState::Ready, diagnostic, None)
                .await?
            {
                return Ok(());
            }
            self.ports
                .cooldowns()
                .clear_after_success(account.id(), account.revision())
                .await
                .map_err(|_| ())?;
            Ok::<(), ()>(())
        };
        let reason = match tokio::time::timeout(Duration::from_secs(2), update).await {
            Ok(Ok(())) => return,
            Ok(Err(())) => "write_failed",
            Err(_) => "timeout",
        };
        tracing::warn!(
            provider = "claude",
            account_id = %account.id(),
            credential_revision = account.revision().get(),
            operation = "record_provider_success_state",
            reason,
            "Provider credential state update failed"
        );
    }

    async fn write_state(
        &self,
        account: &ProviderAccount,
        state: CredentialState,
        diagnostic: bool,
        error: Option<(AccountErrorReason, &'static str)>,
    ) -> Result<bool, ()> {
        let current = self.account(account.id()).await.map_err(|_| ())?;
        if current.revision() != account.revision() || !current.enabled() {
            return Ok(false);
        }
        if state == CredentialState::Ready
            && !diagnostic
            && !matches!(
                current.credential_state(),
                CredentialState::Unknown | CredentialState::Ready
            )
        {
            return Ok(false);
        }
        if current.credential_state() != state || current.last_error_reason() != error.map(|(reason, _)| reason) {
            self.ports
                .accounts()
                .apply_state_change(AccountStateChange {
                    account_id: current.id().clone(),
                    expected_revision: current.revision(),
                    expected_state: (state == CredentialState::Ready && !diagnostic)
                        .then_some(current.credential_state()),
                    credential_state: state,
                    observed_at: SystemTime::now(),
                    error_reason: error.map(|(reason, _)| reason),
                    message: error.map(|(_, message)| message.to_owned()),
                })
                .await
                .map_err(|_| ())?;
        }
        Ok(true)
    }
}
