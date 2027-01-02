//! Gemini account selection with model-group cooldowns and diagnostic pinning.

use std::{collections::BTreeSet, sync::Arc};

use async_trait::async_trait;
use ovload_core::{
    account::{
        AccountCandidate, AccountEligibilityPolicy, AccountSelectionContext, AccountSelector,
        CredentialState, ProviderAccount, ProviderAccountId,
    },
    engine::{
        AttemptContext,
        policy::AccountPolicyError,
        provider::{AccountScheduler, ProviderRequest, ScheduledProviderAttempt},
    },
    error::{ProviderError, ProviderErrorKind},
    operation::Operation,
    provider_ports::{
        ProviderConcurrencyPool, ProviderCooldownScope, ProviderLeaseAcquisition,
        ProviderLeaseGuard, ProviderLeaseRequest, ProviderSchedulingLeaseRequest,
    },
    routing::UpstreamModelId,
    upstream::UpstreamSendState,
};

use crate::provider::GeminiProvider;

pub struct SelectedGeminiAccount {
    pub account: ProviderAccount,
    pub cooldown_scope: ProviderCooldownScope,
    pub _guard: Box<dyn ProviderLeaseGuard>,
}

pub struct GeminiAccountScheduler {
    provider: Arc<GeminiProvider>,
}

fn recovery_candidate<'a>(
    candidates: &'a [AccountCandidate],
    selection: &AccountSelectionContext,
    attempted: &BTreeSet<ProviderAccountId>,
) -> Option<&'a ProviderAccount> {
    if selection.eligibility.bypasses_local_eligibility() {
        return None;
    }
    let candidate = candidates.iter().find(|candidate| {
        let account = &candidate.account;
        account.authentication_kind() == "oauth"
            && account.has_refresh_token()
            && match account.credential_state() {
                CredentialState::Unknown => true,
                CredentialState::Ready => account.access_token_expires_at()
                    .is_some_and(|expiry| expiry <= selection.now),
                _ => false,
            }
            && !attempted.contains(account.id())
            && !selection.excluded_accounts.contains(account.id())
            && account.enabled()
            && !account.quota().is_exhausted()
            && !candidate.signals.cooldown.is_some_and(|limit| limit.is_active(selection.now))
    })?;
    (selection.policy.queue_policy().max_waiting == 0
        || AccountSelector.wait_candidates(candidates, selection).is_empty())
    .then_some(&candidate.account)
}

fn validate_operation(operation: &Operation) -> Result<(), ProviderError> {
    match operation {
        Operation::Generate(request) if request.protocol_payload().protocol() == "claude" => {
            ovload_protocol::gemini::messages::validate_options(request.protocol_payload().body())
                .map_err(|_| {
                    ProviderError::new(ProviderErrorKind::Unsupported, UpstreamSendState::NotSent)
                })
        }
        Operation::Generate(request) if request.protocol_payload().protocol() == "openai" => {
            ovload_protocol::gemini::responses::validate_hosted_options(
                request.protocol_payload().body(),
            )
            .map_err(|_| {
                ProviderError::new(ProviderErrorKind::Unsupported, UpstreamSendState::NotSent)
            })
        }
        Operation::Generate(request) if request.protocol_payload().protocol() == "gemini" => Ok(()),
        Operation::CountTokens(request) if request.payload().protocol() == "gemini" => Ok(()),
        Operation::GenerateImage(request) => {
            crate::provider::images::request_payload(request, "").map(drop)
        }
        _ => Err(ProviderError::new(
            ProviderErrorKind::InvalidRequest,
            UpstreamSendState::NotSent,
        )),
    }
}

impl GeminiAccountScheduler {
    #[must_use]
    pub fn new(provider: Arc<GeminiProvider>) -> Self {
        Self { provider }
    }

    async fn select_account(
        &self,
        request: &ProviderRequest,
        model: &UpstreamModelId,
        context: &AttemptContext,
    ) -> Result<SelectedGeminiAccount, ProviderError> {
        let cooldowns = self.provider.ports().cooldowns();
        let leases = self.provider.ports().leases();
        let is_diagnostic = context.is_diagnostic_required_account();
        let effort = crate::provider::dispatch::extract_requested_effort(request.operation())?;
        let preferred = context.preferred_cache_account(
            request.operation(),
            request
                .candidate()
                .account_scope()
                .account_ids_for_model(self.provider.kind(), model.as_str()),
        );
        let mut affinity_wait = context
            .account_selection_policy()
            .preferred_account_wait(context.deadline());

        let policy = context.account_selection_policy();
        let mut waiting = ovload_core::concurrency::CapacityWait::new(
            &self.provider.waiting,
            policy.queue_policy(),
            context.deadline().at(),
            context.concurrency_wait_budget(),
        );
        let feedback = self.provider.ports().account_feedback();
        let error = |kind| ProviderError::new(kind, UpstreamSendState::NotSent);
        let unavailable = || error(ProviderErrorKind::ProviderInfrastructureUnavailable);
        let mut recovery_attempted = BTreeSet::new();
        let mut recovery_failure = None;
        'refresh: loop {
            let mut accounts = match context.required_account() {
                Some(id) => vec![self.provider.repository().get_account(id).await?],
                None => self.provider.repository().list_accounts().await?,
            };
            accounts.retain(|account| {
                is_diagnostic || (request.candidate().account_scope().allows_model(account.id(), model.as_str())
                    && account.model_access().allows(model.as_str()))
            });
            let ids = accounts.iter().map(|a| a.id().clone()).collect::<Vec<_>>();
            let state = leases.load_state(
                context.client_api_key_ref(), self.provider.kind(), &ids, ProviderConcurrencyPool::Shared,
            ).await.map_err(|_| unavailable())?;
            let mut candidates = Vec::with_capacity(accounts.len());
            let mut scopes = std::collections::HashMap::new();
            let mut catalog_mismatch = false;
            for account in accounts {
                if is_diagnostic && crate::transport::rest::explicit_model(
                    account.authentication_kind(), account.model_access(), model.as_str(),
                ).is_none() {
                    self.provider.account_catalog_with_state_mutation(account.id(), false, account.enabled())
                        .await.map_err(|_| unavailable())?;
                }
                let Some(scope) = self.provider.catalog_cooldown_scope(
                    &account, model, effort.as_deref(), request.operation().kind(),
                ) else {
                    catalog_mismatch = true;
                    continue;
                };
                let cooldown = if is_diagnostic {
                    None
                } else {
                    let (global, scoped) = tokio::try_join!(
                        cooldowns.read(account.id()),
                        cooldowns.read_scoped(account.id(), &scope),
                    ).map_err(|_| unavailable())?;
                    global.filter(|c| c.credential_revision() == account.revision())
                        .map(|c| c.scheduling_state())
                        .into_iter()
                        .chain(scoped.filter(|c| c.credential_revision() == account.revision())
                            .map(|c| ovload_core::provider_ports::ProviderCooldown::new(
                                account.id().clone(), account.revision(), c.until(),
                            ).scheduling_state()))
                        .max_by_key(|c| c.until)
                };
                let health = feedback.scheduling_signals(self.provider.kind(), account.id());
                let signals = state.signals().get(account.id()).cloned().ok_or_else(unavailable)?
                    .with_rate_limit(cooldown)
                    .with_runtime_health(health.0, health.1);
                scopes.insert(account.id().clone(), scope);
                candidates.push(AccountCandidate { account, signals });
            }
            if candidates.is_empty() && catalog_mismatch {
                return Err(recovery_failure.unwrap_or_else(|| error(ProviderErrorKind::InvalidRequest)));
            }
            let mut selection = AccountSelectionContext {
                excluded_accounts: context.excluded_accounts().clone(),
                busy_accounts: ids.into_iter().filter(|id| !waiting.can_try(id)).collect(),
                preferred_account: preferred.clone(),
                round_robin_cursor: state.round_robin_cursor(),
                eligibility: if is_diagnostic {
                    AccountEligibilityPolicy::BypassForDiagnostic
                } else {
                    AccountEligibilityPolicy::Enforce
                },
                account_scope: (!is_diagnostic).then(|| Arc::clone(request.candidate().account_scope())),
                ..AccountSelectionContext::new(policy, std::time::SystemTime::now())
            };
            loop {
                let selected = match context.select_account(
                    self.provider.kind(), Some(model.as_str()), &candidates, &mut selection,
                ).await {
                    Ok(selected) => selected,
                    Err(AccountPolicyError::StaleCandidate) => continue 'refresh,
                    Err(AccountPolicyError::Fault) => return Err(unavailable()),
                    Err(_) => return Err(error(ProviderErrorKind::RequestPolicyDenied)),
                };
                if selected.is_none()
                    && let Some(account) = recovery_candidate(&candidates, &selection, &recovery_attempted)
                {
                    recovery_attempted.insert(account.id().clone());
                    // Unknown credentials may have no expiry, so the normal margin check is insufficient.
                    let force = account.credential_state() == CredentialState::Unknown;
                    if let Err(failure) = self.provider.refresh_attempt_credential(account.clone(), force, true).await {
                        recovery_failure = Some(failure);
                    }
                    continue 'refresh;
                }
                let busy = AccountSelector.preferred_concurrency_blocked(&candidates, &selection, selected);
                if affinity_wait.recheck(busy).await {
                    continue 'refresh;
                }
                let Some(selected) = selected else {
                    if busy && affinity_wait.expired() {
                        return Err(error(ProviderErrorKind::ConcurrencyQueueTimeout));
                    }
                    let keys = AccountSelector.wait_candidates(&candidates, &selection);
                    if keys.is_empty() && let Some(failure) = recovery_failure {
                        return Err(failure);
                    }
                    if is_diagnostic || policy.queue_policy().max_waiting == 0 || keys.is_empty() {
                        return Err(error(ProviderErrorKind::AccountCapacityUnavailable));
                    }
                    AccountSelector.wait_for_capacity(&mut waiting, &keys, &candidates, &selection)
                        .await.map_err(|failure| error(failure.provider_kind()))?;
                    continue 'refresh;
                };
                let account = &selected.candidate().account;
                let Ok(envelope) = self.provider.repository().load_envelope(account.id(), account.revision()).await else {
                    selection.excluded_accounts.insert(account.id().clone());
                    continue;
                };
                let api_key = envelope.channel_kind == crate::credential::model::GeminiChannelKind::ApiKey;
                if api_key != (account.authentication_kind() == "api_key") || (api_key && envelope.api_key_header().is_err()) {
                    selection.excluded_accounts.insert(account.id().clone());
                    continue;
                }
                let lease = ProviderLeaseRequest::Scheduling(
                    ProviderSchedulingLeaseRequest::new(
                        self.provider.kind().clone(), account.id().clone(), account.revision(),
                        selection.concurrency_limit(account), context.deadline(),
                    )
                    .with_concurrency_pool(ProviderConcurrencyPool::Shared)
                    .with_cancellation(context.cancellation().clone())
                    .with_metadata(context.lease_metadata()),
                );
                match leases.try_acquire(lease).await.map_err(|_| unavailable())? {
                    ProviderLeaseAcquisition::Acquired(guard) => {
                        return Ok(SelectedGeminiAccount {
                            account: account.clone(),
                            cooldown_scope: scopes.remove(account.id()).ok_or_else(unavailable)?,
                            _guard: guard,
                        });
                    }
                    ProviderLeaseAcquisition::Busy { .. } => {
                        selection.busy_accounts.insert(account.id().clone());
                    }
                }
            }
        }
    }
}

#[async_trait]
impl AccountScheduler for GeminiAccountScheduler {
    async fn schedule(
        self: Arc<Self>,
        request: ProviderRequest,
        context: AttemptContext,
    ) -> Result<ScheduledProviderAttempt, ProviderError> {
        if request.candidate().provider() != self.provider.kind() {
            return Err(ProviderError::new(
                ProviderErrorKind::InvalidRequest,
                UpstreamSendState::NotSent,
            ));
        }
        validate_operation(request.operation())?;
        let candidate_model = request.candidate().upstream_model().cloned();
        let model = candidate_model
            .clone()
            .or_else(|| {
                if context.is_diagnostic_required_account()
                    && matches!(request.operation(), Operation::GenerateImage(_))
                {
                    return UpstreamModelId::new(context.requested_model()?.as_str().to_owned())
                        .ok();
                }
                None
            })
            .ok_or_else(|| {
                ProviderError::new(
                    ProviderErrorKind::InvalidRequest,
                    UpstreamSendState::NotSent,
                )
            })?;
        let selected = tokio::select! {
            biased;
            () = context.cancellation().cancelled() => return Err(ProviderError::new(ProviderErrorKind::Cancelled, UpstreamSendState::NotSent)),
            () = context.deadline().wait() => return Err(ProviderError::new(ProviderErrorKind::Timeout, UpstreamSendState::NotSent)),
            selected = self.select_account(&request, &model, &context) => selected?,
        };
        let account_id = selected.account.id().clone();
        let needs_lock = selected.account.needs_auto_os_lock();
        let provider = Arc::clone(&self.provider);
        let kind = provider.kind().clone();
        let operation = request.operation().clone();
        let requirements = operation.capability_requirements();
        let terminal_context = context.clone();
        let middleware_model = model.as_str().to_owned();
        let selected = Arc::new(selected);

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
                                    return Err(ProviderError::new(
                                        ProviderErrorKind::RequestPolicyDenied,
                                        UpstreamSendState::NotSent,
                                    ));
                                }
                                validate_operation(&operation)?;
                                crate::provider::dispatch::stream_attempt(
                                    provider,
                                    selected,
                                    candidate_model,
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

#[cfg(test)]
mod tests {
    use super::*;
    use ovload_core::operation::{GenerateRequest, ProtocolPayload};
    use serde_json::json;

    fn selection_context(max_waiting: u32) -> AccountSelectionContext {
        use ovload_core::account::{AccountSelectionPolicy, RotationStrategy};
        use ovload_core::concurrency::ConcurrencyQueuePolicy;

        AccountSelectionContext::new(
            AccountSelectionPolicy::new(RotationStrategy::Smart, std::num::NonZeroU32::MIN)
                .with_queue(ConcurrencyQueuePolicy {
                    max_waiting,
                    timeout: std::time::Duration::from_secs(5),
                }),
            std::time::SystemTime::now(),
        )
    }

    fn candidate(id: &str, state: CredentialState, expiry: Option<std::time::SystemTime>) -> AccountCandidate {
        use ovload_core::account::{AccountRuntimeSignals, CredentialRevision, QuotaState};
        use ovload_core::routing::ProviderKind;

        AccountCandidate {
            account: ProviderAccount::new(
                ProviderAccountId::new(id).unwrap(), ProviderKind::new("gemini").unwrap(),
                "test".into(), None, "oauth".into(), CredentialRevision::new(1).unwrap(), expiry,
            )
            .with_account_facts(true, state, QuotaState::unknown(), None, None)
            .with_refresh_schedule(true, None),
            signals: AccountRuntimeSignals {
                in_flight: 0,
                last_started_at: None,
                quota_reset_at: None,
                quota_remaining_rank: None,
                cooldown: None,
                failure_rate_basis_points: None,
                first_output_latency_ms: None,
            },
        }
    }

    fn saturated_account() -> AccountCandidate {
        let mut busy = candidate("acct_ready", CredentialState::Ready, None);
        busy.signals.in_flight = 1;
        busy
    }

    #[test]
    fn oauth_recovery_is_bounded_and_selects_refreshed_account_when_queue_disabled() {
        let selection = selection_context(0);
        for (state, expiry) in [
            (CredentialState::Ready, Some(std::time::UNIX_EPOCH)),
            (CredentialState::Unknown, None),
        ] {
            let mut candidates = [candidate("acct_gemini", state, expiry), saturated_account()];
            let mut attempted = BTreeSet::new();
            assert!(AccountSelector.select(&candidates, &selection).is_none());
            assert_eq!(AccountSelector.wait_candidates(&candidates, &selection).len(), 1);
            let id = recovery_candidate(&candidates, &selection, &attempted).unwrap().id().clone();
            assert_eq!(id.as_str(), "acct_gemini");
            attempted.insert(id.clone());
            assert!(recovery_candidate(&candidates, &selection, &attempted).is_none());
            candidates[0].account = candidates[0].account.clone().with_refresh_schedule(false, None);
            assert!(recovery_candidate(&candidates, &selection, &BTreeSet::new()).is_none());
            candidates[0] = candidate(id.as_str(), CredentialState::Ready, None);
            let selected = AccountSelector.select(&candidates, &selection).unwrap();
            assert_eq!(selected.candidate().account.id(), &id);
        }
    }

    #[tokio::test]
    async fn saturated_ready_account_queues_instead_of_refreshing_when_waiting_is_enabled() {
        use ovload_core::concurrency::{CapacityWait, ConcurrencyWaitBudget, ConcurrencyWaitQueue};

        let selection = selection_context(1);
        let mut candidates = [candidate("acct_gemini", CredentialState::Unknown, None), saturated_account()];
        let attempted = BTreeSet::new();
        assert!(recovery_candidate(&candidates[..1], &selection, &attempted).is_some());
        assert!(AccountSelector.select(&candidates, &selection).is_none());
        assert!(recovery_candidate(&candidates, &selection, &attempted).is_none());
        let keys = AccountSelector.wait_candidates(&candidates, &selection);
        let queue = ConcurrencyWaitQueue::default();
        let budget = ConcurrencyWaitBudget::default();
        let mut waiting = CapacityWait::new(&queue, selection.policy.queue_policy(), None, &budget);
        AccountSelector.wait_for_capacity(&mut waiting, &keys, &candidates, &selection).await.unwrap();
        assert!(queue.has_waiters(candidates[1].account.id()));
        candidates[1].signals.in_flight = 0;
        let selected = AccountSelector.select(&candidates, &selection).unwrap();
        assert_eq!(selected.candidate().account.id().as_str(), "acct_ready");
    }

    #[test]
    fn explicit_reasoning_levels_from_either_protocol_must_agree() {
        let parse = |protocol, body: serde_json::Value| {
            let op = Operation::Generate(GenerateRequest::from_protocol_payload(
                ProtocolPayload::json_object(protocol, body.as_object().unwrap().clone()).unwrap(),
            ));
            crate::provider::dispatch::extract_requested_effort(&op)
        };
        let native = json!({"generationConfig":{"thinkingConfig":{"thinkingLevel":"EXTRA_HIGH"}}});
        assert_eq!(parse("gemini", native).unwrap().as_deref(), Some("xhigh"));
        let messages = json!({"output_config":{"effort":"high"}});
        assert_eq!(
            parse("claude", messages.clone()).unwrap().as_deref(),
            Some("high")
        );
        assert_eq!(parse("openai", messages).unwrap(), None);
        let conflict = json!({"reasoning":{"effort":"high"},"reasoning_effort":"low"});
        assert_eq!(
            parse("openai", conflict).unwrap_err().kind(),
            ProviderErrorKind::InvalidRequest
        );
        assert!(parse("openai", json!({"reasoning_effort": 3})).is_err());
    }

    #[test]
    fn responses_search_filter_is_rejected_before_send() {
        let body = json!({"input":"search","tools":[{"type":"web_search","filters":{"allowed_domains":["example.org"]}}]});
        let op = Operation::Generate(GenerateRequest::from_protocol_payload(
            ProtocolPayload::json_object("openai", body.as_object().unwrap().clone()).unwrap(),
        ));
        let error = validate_operation(&op).unwrap_err();
        assert_eq!(error.kind(), ProviderErrorKind::Unsupported);
        assert_eq!(error.send_state(), UpstreamSendState::NotSent);
    }

    #[test]
    fn messages_custom_tools_are_admitted_for_generation() {
        let body = json!({
            "model":"shared-model","messages":[{"role":"user","content":"lookup"}],
            "max_tokens":64,"tools":[{"name":"lookup","input_schema":{"type":"object"}}],
            "tool_choice":{"type":"tool","name":"lookup"}
        });
        let operation = Operation::Generate(GenerateRequest::from_protocol_payload(
            ProtocolPayload::json_object("claude", body.as_object().unwrap().clone()).unwrap(),
        ));
        validate_operation(&operation).unwrap();
    }

    #[test]
    fn unimplemented_messages_features_are_rejected_before_send() {
        for options in [
            json!({"tools": [{"type": "web_search_20250305", "name": "web_search"}]}),
            json!({"context_management": {"edits": []}}),
        ] {
            let body = options.as_object().unwrap().clone();
            let operation = Operation::Generate(GenerateRequest::from_protocol_payload(
                ProtocolPayload::json_object("claude", body).unwrap(),
            ));
            let error = validate_operation(&operation).unwrap_err();
            assert_eq!(error.kind(), ProviderErrorKind::Unsupported);
            assert_eq!(error.send_state(), UpstreamSendState::NotSent);
        }
    }
}
