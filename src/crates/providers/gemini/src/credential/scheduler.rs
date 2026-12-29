//! Gemini account selection with model-group cooldowns and diagnostic pinning.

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

pub struct SelectedGeminiAccount {
    pub account: ovload_core::account::ProviderAccount,
    pub cooldown_scope: ProviderCooldownScope,
    pub _guard: Box<dyn ProviderLeaseGuard>,
}

pub struct GeminiAccountScheduler {
    provider: Arc<GeminiProvider>,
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

        'refresh: loop {
            let mut accounts = match context.required_account() {
                Some(required_id) => {
                    vec![self.provider.repository().get_account(required_id).await?]
                }
                None => self.provider.repository().list_accounts().await?,
            };
            if let Some(preferred) = &preferred
                && let Some(position) = accounts
                    .iter()
                    .position(|account| account.id() == preferred)
            {
                accounts[..=position].rotate_right(1);
            }
            let mut catalog_mismatch = false;
            let mut capacity_limited = false;
            let mut preferred_busy = false;

            for account in accounts {
                if context
                    .required_account()
                    .is_some_and(|required| required != account.id())
                {
                    continue;
                }
                if !is_diagnostic
                    && (!account.enabled() || context.excluded_accounts().contains(account.id()))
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
                    && (!matches!(
                        account.credential_state(),
                        CredentialState::Ready | CredentialState::Unknown
                    ) || account.quota().is_exhausted())
                {
                    continue;
                }
                if is_diagnostic
                    && crate::transport::rest::explicit_model(
                        account.authentication_kind(),
                        account.model_access(),
                        model.as_str(),
                    )
                    .is_none()
                {
                    self.provider
                        .account_catalog_with_state_mutation(account.id(), false, account.enabled())
                        .await
                        .map_err(|_| {
                            ProviderError::new(
                                ProviderErrorKind::ProviderInfrastructureUnavailable,
                                UpstreamSendState::NotSent,
                            )
                        })?;
                }
                let Some(cooldown_scope) = self.provider.catalog_cooldown_scope(
                    &account,
                    model,
                    effort.as_deref(),
                    request.operation().kind(),
                ) else {
                    catalog_mismatch = true;
                    continue;
                };
                if !is_diagnostic {
                    let (global, scoped) = tokio::try_join!(
                        cooldowns.read(account.id()),
                        cooldowns.read_scoped(account.id(), &cooldown_scope),
                    )
                    .map_err(|_| {
                        ProviderError::new(
                            ProviderErrorKind::ProviderInfrastructureUnavailable,
                            UpstreamSendState::NotSent,
                        )
                    })?;
                    if global.is_some_and(|c| c.credential_revision() == account.revision())
                        || scoped.is_some_and(|c| c.credential_revision() == account.revision())
                    {
                        capacity_limited = true;
                        continue;
                    }
                }
                let Ok(envelope) = self
                    .provider
                    .repository()
                    .load_envelope(account.id(), account.revision())
                    .await
                else {
                    continue;
                };
                let is_api_key =
                    envelope.channel_kind == crate::credential::model::GeminiChannelKind::ApiKey;
                if is_api_key != (account.authentication_kind() == "api_key")
                    || (is_api_key && envelope.api_key_header().is_err())
                {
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
                match leases.try_acquire(lease_req).await {
                    Ok(ProviderLeaseAcquisition::Acquired(guard)) => {
                        return Ok(SelectedGeminiAccount {
                            account,
                            cooldown_scope,
                            _guard: guard,
                        });
                    }
                    Ok(ProviderLeaseAcquisition::Busy { .. }) => {
                        if preferred.as_ref() == Some(account.id()) {
                            preferred_busy = true;
                            if affinity_wait.recheck(true).await {
                                continue 'refresh;
                            }
                        }
                        capacity_limited = true;
                    }
                    Err(_) => {
                        return Err(ProviderError::new(
                            ProviderErrorKind::ProviderInfrastructureUnavailable,
                            UpstreamSendState::NotSent,
                        ));
                    }
                }
            }

            return Err(ProviderError::new(
                if preferred_busy && affinity_wait.expired() {
                    ProviderErrorKind::ConcurrencyQueueTimeout
                } else if catalog_mismatch && !capacity_limited {
                    ProviderErrorKind::InvalidRequest
                } else {
                    ProviderErrorKind::AccountCapacityUnavailable
                },
                UpstreamSendState::NotSent,
            ));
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
        ))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use ovload_core::operation::{GenerateRequest, ProtocolPayload};
    use serde_json::json;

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
