// Modified for Ovload on 2026-10-27: workspace integration.

//! 插件只替换业务 wire；账号租约、凭据解释与费用来源仍属于 OpenAI

use super::*;
use crate::transport::usage::{OpenAiBillingUsage, openai_billing_breakdown_with_override};
use ovload_core::{
    account::{CredentialRevision, OutboundProxy, ProviderAccountId},
    engine::upstream_adapter::{
        UpstreamAccountConnection, UpstreamAdapter, UpstreamAdapterInvocation,
    },
    metering::{CalculatedCost, Usage},
};

struct SelectedConnection {
    provider: Arc<CodexProvider>,
    lease: Arc<CodexCredentialLease>,
    context: AttemptContext,
    model: UpstreamModelId,
    requested_service_tier: Option<String>,
}

impl CodexProvider {
    // 与原生 terminal 共用一次选号结果，不能为适配器重新获取账号或租约
    #[expect(clippy::too_many_arguments)]
    pub(super) fn execute_upstream_adapter(
        self: Arc<Self>,
        operation: Operation,
        headers: Vec<MiddlewareHeader>,
        model: UpstreamModelId,
        context: AttemptContext,
        lease: CodexCredentialLease,
        account_selection_wait_ms: u64,
        requirements: CapabilityRequirements,
        adapter: Arc<dyn UpstreamAdapter>,
    ) -> Result<ProviderStream, ProviderError> {
        if operation.capability_requirements() != requirements {
            return Err(provider_error(
                ProviderErrorKind::InvalidRequest,
                UpstreamSendState::NotSent,
            ));
        }
        let requested_service_tier = match &operation {
            Operation::Generate(generate)
                if generate.protocol_payload().protocol() == PROVIDER_NAME =>
            {
                let request =
                    CodexResponsesRequest::from_body(generate.protocol_payload().body().clone());
                normalize_service_tier(request.service_tier())
            }
            _ => None,
        };
        let lease = Arc::new(lease);
        let metadata = ProviderCallMetadata::new(
            ProviderKind::new(PROVIDER_NAME).map_err(|_| {
                provider_error(ProviderErrorKind::Protocol, UpstreamSendState::NotSent)
            })?,
            model.clone(),
            lease.account_id().clone(),
            UpstreamTransport::new(adapter.transport()).map_err(|_| {
                provider_error(ProviderErrorKind::Protocol, UpstreamSendState::NotSent)
            })?,
        )
        .with_account_snapshot(Some(
            ovload_core::account::AccountHistorySnapshot::from_account(lease.account()),
        ))
        .with_selection_observation(ProviderSelectionObservation::new(
            account_selection_wait_ms,
            lease.capacity_snapshot(),
        ));
        let account = Arc::new(SelectedConnection {
            provider: Arc::clone(&self),
            lease: Arc::clone(&lease),
            context: context.clone(),
            model,
            requested_service_tier,
        });
        let events = adapter.execute(UpstreamAdapterInvocation {
            operation,
            headers,
            context,
            metadata: metadata.clone(),
            account,
        });
        let mutation = lease.allows_account_state_mutation();
        let stream = ProviderStream::new(metadata, events, lease);
        Ok(if mutation {
            stream.with_filtered_account_feedback(
                Arc::clone(&self.account_feedback),
                openai_failure_affects_account_score,
            )
        } else {
            stream
        })
    }
}

impl UpstreamAccountConnection for SelectedConnection {
    fn account_id(&self) -> &ProviderAccountId {
        self.lease.account_id()
    }
    fn credential_revision(&self) -> CredentialRevision {
        self.lease.account().revision()
    }
    fn authentication_kind(&self) -> &str {
        self.lease.account().authentication_kind()
    }
    fn outbound_proxy(&self) -> Option<&OutboundProxy> {
        self.lease.account().outbound_proxy()
    }

    fn authorization(&self) -> Result<Vec<MiddlewareHeader>, ProviderError> {
        let authorization = self
            .lease
            .authentication()
            .authorization_header()
            .map_err(|_| {
                provider_error(ProviderErrorKind::Unauthorized, UpstreamSendState::NotSent)
            })?;
        let mut headers = vec![MiddlewareHeader::new(
            "authorization",
            bytes::Bytes::copy_from_slice(authorization.expose_secret().as_bytes()),
        )];
        if let Some(account_id) = self.lease.account().upstream_account_id() {
            headers.push(MiddlewareHeader::new(
                "chatgpt-account-id",
                bytes::Bytes::copy_from_slice(account_id.as_bytes()),
            ));
        }
        // 业务目标可能与原生 Responses 不同，不能把原域名的 Cookie 带到新目标
        Ok(headers)
    }

    fn calculate_cost(&self, _: Option<&str>, usage: &Usage) -> Option<CalculatedCost> {
        // 与原生路径一样按请求策略计价；响应回显只作观测，不能切换模型或档位
        let usage = ovload_protocol::openai::events::TokenUsage {
            input_tokens: usage.input_tokens?,
            output_tokens: usage.output_tokens?,
            cached_input_tokens: usage.cached_input_tokens.unwrap_or(0),
            cache_write_input_tokens: usage.cache_write_input_tokens.unwrap_or(0),
            image_input_tokens: usage.image_input_tokens.unwrap_or(0),
            image_output_tokens: usage.image_output_tokens.unwrap_or(0),
            ..Default::default()
        };
        openai_billing_breakdown_with_override(
            self.model.as_str(),
            OpenAiBillingUsage::from(usage),
            self.requested_service_tier.as_deref(),
            self.context
                .pricing()
                .get(PROVIDER_NAME)
                .and_then(|models| models.get(self.model.as_str())),
            ovload_core::metering::BillingSurchargePolicy::for_attempt(&self.context),
        )
        .map(|cost| cost.calculated_cost())
    }

    fn record_failure(&self, error: ProviderError) -> BoxFuture<'_, ProviderError> {
        Box::pin(async move {
            let error = apply_api_retry_intent(self.lease.account(), error);
            if !self.lease.allows_account_state_mutation()
                || error.send_state() == UpstreamSendState::NotSent
            {
                return error;
            }
            let default_failure = match error.kind() {
                ProviderErrorKind::Unauthorized => Some(CodexAccountFailure::CredentialExpired),
                ProviderErrorKind::PermissionDenied if is_account_permission_denial(&error) => {
                    Some(CodexAccountFailure::PermissionDenied)
                }
                ProviderErrorKind::RateLimited => Some(CodexAccountFailure::RateLimited {
                    retry_after: error.retry_after(),
                }),
                ProviderErrorKind::QuotaExhausted => Some(CodexAccountFailure::QuotaExhausted),
                _ => None,
            };
            let failure = if self.lease.account().authentication_kind()
                == crate::CODEX_AUTHENTICATION_KIND_API_KEY
            {
                let policy = self.lease.account().effective_api_retry_policy();
                if policy.is_default() {
                    default_failure
                } else {
                    let default_invalid = matches!(
                        default_failure,
                        Some(
                            CodexAccountFailure::CredentialExpired
                                | CodexAccountFailure::PermissionDenied
                        )
                    );
                    let default_cooldown = match default_failure {
                        Some(CodexAccountFailure::RateLimited { retry_after }) => {
                            Some(retry_after.unwrap_or(Duration::from_secs(60)))
                        }
                        Some(CodexAccountFailure::QuotaExhausted) => Some(Duration::from_secs(60)),
                        _ => error.relay_cooldown(),
                    };
                    match policy.classify_failure(&error, default_invalid, default_cooldown) {
                        ovload_core::account::ApiAccountFailureAction::Ignore => None,
                        ovload_core::account::ApiAccountFailureAction::MarkInvalid => Some(
                            default_failure.unwrap_or(CodexAccountFailure::CredentialExpired),
                        ),
                        ovload_core::account::ApiAccountFailureAction::Cooldown(delay) => {
                            Some(CodexAccountFailure::RateLimited {
                                retry_after: Some(delay),
                            })
                        }
                    }
                }
            } else {
                default_failure
            };
            if let Some(failure) = failure {
                if let Err(error) = self
                    .provider
                    .selector
                    .record_failure(self.lease.account(), failure, None)
                    .await
                {
                    tracing::warn!(
                        provider = PROVIDER_NAME,
                        account_id = %self.lease.account_id(),
                        credential_revision = self.lease.account().revision().get(),
                        failure = ?failure,
                        error = %error,
                        "Failed to persist OpenAI account failure state from upstream adapter"
                    );
                }
                if matches!(failure, CodexAccountFailure::QuotaExhausted) {
                    schedule_authoritative_quota_refresh_after_failure(
                        &self.provider.quota,
                        self.lease.account(),
                    );
                }
            }
            error
        })
    }
}
