//! Gemini 双通道 + 模型组冷却隔离账号调度器（支持 Diagnostic 单号钉死与 Attempt 中间件）

use std::sync::Arc;

use async_trait::async_trait;
use ovload_core::{
    account::CredentialState,
    engine::{
        AttemptContext,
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
use crate::transport::catalog::{channel_supports_model, resolve_model_group};

use super::model::GeminiCredentialEnvelope;

pub struct SelectedGeminiAccount {
    pub account: ovload_core::account::ProviderAccount,
    pub envelope: GeminiCredentialEnvelope,
    pub _guard: Box<dyn ProviderLeaseGuard>,
}

pub struct GeminiAccountScheduler {
    provider: Arc<GeminiProvider>,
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
        let accounts = match context.required_account() {
            Some(required_id) => vec![self.provider.repository().get_account(required_id).await?],
            None => self.provider.repository().list_accounts().await?,
        };
        let group_scope = ProviderCooldownScope::model_group(resolve_model_group(model.as_str()));
        let cooldowns = self.provider.ports().cooldowns();
        let leases = self.provider.ports().leases();
        let is_diagnostic = context.is_diagnostic_required_account();

        for account in accounts {
            if context
                .required_account()
                .is_some_and(|required| required != account.id())
            {
                continue;
            }
            if !is_diagnostic
                && (!request
                    .candidate()
                    .account_scope()
                    .allows_model(account.id(), model.as_str())
                    || !account.model_access().allows(model.as_str()))
            {
                continue;
            }
            if !is_diagnostic
                && !matches!(
                    account.credential_state(),
                    CredentialState::Ready | CredentialState::Unknown
                )
            {
                continue;
            }
            if !is_diagnostic
                && (cooldowns.read(account.id()).await.ok().flatten().is_some()
                    || cooldowns
                        .read_scoped(account.id(), &group_scope)
                        .await
                        .ok()
                        .flatten()
                        .is_some())
            {
                continue;
            }
            let Ok(envelope) = self
                .provider
                .repository()
                .load_envelope(account.id(), account.revision())
                .await
            else {
                continue;
            };
            if !channel_supports_model(envelope.channel_kind, model.as_str()) {
                continue;
            }
            let lease_req = ProviderLeaseRequest::Scheduling(
                ProviderSchedulingLeaseRequest::new(
                    self.provider.kind().clone(),
                    account.id().clone(),
                    account.revision(),
                    account.effective_concurrency(
                        context
                            .account_selection_policy()
                            .max_concurrent_per_account(),
                    ),
                    context.deadline(),
                )
                .with_concurrency_pool(ProviderConcurrencyPool::Shared)
                .with_cancellation(context.cancellation().clone())
                .with_metadata(context.lease_metadata()),
            );
            if let Ok(ProviderLeaseAcquisition::Acquired(guard)) =
                leases.try_acquire(lease_req).await
            {
                return Ok(SelectedGeminiAccount {
                    account,
                    envelope,
                    _guard: guard,
                });
            }
        }

        Err(ProviderError::new(
            ProviderErrorKind::AccountCapacityUnavailable,
            UpstreamSendState::NotSent,
        ))
    }
}

#[async_trait]
impl AccountScheduler for GeminiAccountScheduler {
    async fn schedule(
        self: Arc<Self>,
        request: ProviderRequest,
        context: AttemptContext,
    ) -> Result<ScheduledProviderAttempt, ProviderError> {
        if request.candidate().provider() != self.provider.kind()
            || !matches!(request.operation(), Operation::Generate(_))
        {
            return Err(ProviderError::new(
                ProviderErrorKind::InvalidRequest,
                UpstreamSendState::NotSent,
            ));
        }
        let model = request
            .candidate()
            .upstream_model()
            .cloned()
            .ok_or_else(|| {
                ProviderError::new(ProviderErrorKind::InvalidRequest, UpstreamSendState::NotSent)
            })?;
        let selected = self.select_account(&request, &model, &context).await?;
        let account_id = selected.account.id().clone();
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
                                crate::provider::dispatch::stream_attempt(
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
        ))
    }
}
