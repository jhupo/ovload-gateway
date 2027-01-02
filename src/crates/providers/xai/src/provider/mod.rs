// Modified for Ovload on 2026-10-27: workspace integration.

//! Grok Build integration with the core provider interface.

use std::collections::{BTreeMap, BTreeSet};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant, SystemTime};

use async_trait::async_trait;
use futures::{StreamExt, future::BoxFuture};
use ovload_core::account::{
    AccountFeedbackStats, ProviderAccount, ProviderAccountId,
    ProviderAccountStore,
};
use ovload_core::engine::continuation::ContinuationBinding;
use ovload_core::engine::middleware::MiddlewareHeader;
use ovload_core::engine::provider::{
    AccountScheduler, EventStream, Provider, ProviderCallMetadata, ProviderRequest,
    ProviderRequestObservation, ProviderSelectionObservation, ProviderStream,
    ScheduledProviderAttempt,
};
use ovload_core::engine::upstream_adapter::UpstreamAdapterSelection;
use ovload_core::engine::{AttemptContext, ContinuationAttempt};
use ovload_core::error::{
    ClientVisibleUpstreamError, ContinuationFailure, ContinuationRecoveryDisposition,
    ProviderError, ProviderErrorKind,
};
use ovload_core::event::{
    GatewayEvent, ProviderEvent, ProviderResponseMetadata, ProviderResponseObservation,
    ProviderResponseTimings, ResponseMeta,
};
use ovload_core::operation::{
    CapabilityRequirements, Feature, GenerateRequest, Operation, OperationKind,
    ProviderSessionState,
};
use ovload_core::routing::{
    ModelCapabilities, ModelPresentation, ProviderCandidate, ProviderCatalogGeneration,
    ProviderKind, ProviderModelCapabilities, SupportLevel, UpstreamModelId,
};
use ovload_core::task::{
    ScheduledTask, WorkerContribution, WorkerCycleContext, WorkerDefinitionError, WorkerId,
    WorkerKind, WorkerLeaseRequest, WorkerRegistration, WorkerRunnable, WorkerSchedule,
    WorkerTaskError,
};
use ovload_core::upstream::{UpstreamSendState, UpstreamTransport};
use ovload_protocol::openai::codex_responses_request_semantics;
use serde::{Deserialize, Serialize};
use serde_json::{Map, Value};
use url::Url;

use crate::XaiWireProfileState;
use crate::credential::{
    GrokCredentialCatalogError, GrokCredentialCatalogService, GrokCredentialQuotaService,
    GrokCredentialRecovery, GrokCredentialRecoveryOutcome, GrokCredentialRefreshOutcome,
    GrokCredentialRefreshService, GrokQuotaError,
};
use crate::reasoning_replay::{
    GrokReasoningReplay, GrokReasoningReplayCapture, GrokReasoningReplayKey,
    valid_reasoning_ciphertext,
};
use crate::transport::canonical::{GrokCanonicalDecoder, GrokNativeResponseTranslator};
use crate::transport::config::XAI_PROVIDER_NAME;
use crate::transport::headers::build_grok_headers;
use crate::transport::profile::{GROK_CLI_RELEASE_POLL_INTERVAL, GrokCliReleaseService};
use crate::transport::{
    GROK_RESPONSES_URL, GrokCompactionDecodeError, GrokCompactionRequest,
    GrokCompactionSummaryDecoder, GrokCredentialFailure, GrokInferenceChunkStream,
    GrokInferenceRequest, GrokInferenceResponse, GrokInferenceTransport,
    GrokInferenceTransportError, GrokInferenceTransportErrorKind, GrokInferenceTransportMetrics,
    GrokProviderConfigError, GrokQuotaFailureKind, GrokRequestEncodeError, GrokResponsesRequest,
    GrokSessionAffinityKey, GrokSessionSelection, GrokSessionSelector, GrokSessionSelectorError,
    SelectedGrokSession, classify_grok_quota_failure,
};
use crate::{GrokCatalogCapabilityEvidence, GrokCatalogModel};

mod continuation;
mod failure;
pub(crate) use failure::is_account_permission_denial;
mod outbound;
mod scheduler;
mod stream;
mod upstream_adapter;
mod workers;

use continuation::*;
use failure::*;
use scheduler::GrokAccountScheduler;
use stream::*;
pub(crate) use stream::observe_output_timings;
pub(crate) use workers::worker_contributions;

pub(crate) fn observe_xai_request(operation: &Operation) -> ProviderRequestObservation {
    let Operation::Generate(request) = operation else {
        return ProviderRequestObservation::default();
    };
    let payload = request.protocol_payload();
    let observed_effort = ovload_protocol::reasoning::extract_reasoning_effort(
        payload.body(),
        true,
    );
    if payload.protocol() != "openai" {
        return ProviderRequestObservation {
            reasoning_effort: observed_effort,
            request_kind: Some("turn".to_owned()),
            ..Default::default()
        };
    }
    let semantics = codex_responses_request_semantics(payload.body(), payload.context());
    ProviderRequestObservation {
        requested_model: None,
        reasoning_effort: semantics.reasoning_effort.or(observed_effort),
        reasoning_preset: semantics.reasoning_preset.map(str::to_owned),
        request_kind: semantics.request_kind,
        subagent_kind: semantics.subagent_kind,
        compact: semantics.compact,
        continuation: Default::default(),
    }
}

const HTTP_SSE_TRANSPORT: &str = "http_sse";
const XAI_SESSION_STATE_MAX_BYTES: usize = 8 * 1024 * 1024;
const XAI_SESSION_OUTPUT_LIMIT: usize = 4_096;
const REASONING_DECODE_FAILED_CODE: &str = "reasoning_decode_failed";
const RESPONSE_NOT_FOUND_CODE: &str = "not_found";

/// Official Grok Build provider with injected session selection and HTTP SSE transport.
///
/// Each attempt selects one OAuth session.
/// An explicit rejection of encrypted reasoning allows a single retry
/// after stripping the ciphertext on the same account, credential, and session binding.
/// Credential recovery is handled separately.
/// This adapter does not fall back to another endpoint or the public API-key provider.
#[derive(Clone)]
pub struct GrokBuildProvider {
    selector: Arc<dyn GrokSessionSelector>,
    transport: Arc<dyn GrokInferenceTransport>,
    catalog: Arc<GrokCredentialCatalogService>,
    credential_recovery: Arc<dyn GrokCredentialRecovery>,
    account_feedback: Arc<AccountFeedbackStats>,
    reasoning_replay: GrokReasoningReplay,
    wire_profile: XaiWireProfileState,
    responses_url: Url,
}

struct PreparedGrokAttempt {
    generate: GenerateRequest,
    middleware_headers: Vec<MiddlewareHeader>,
    previous_session: Option<XaiSessionState>,
    upstream_model: UpstreamModelId,
    selected: SelectedGrokSession,
    account_selection_wait_ms: u64,
    default_reasoning_effort: Option<String>,
    context: AttemptContext,
}

struct SelectedGrokAttempt {
    upstream_model: UpstreamModelId,
    selected: SelectedGrokSession,
    account_selection_wait_ms: u64,
    context: AttemptContext,
    frozen_requirements: CapabilityRequirements,
    default_reasoning_effort: Option<String>,
}

impl GrokBuildProvider {
    /// Creates a provider with explicit session and transport boundaries.
    pub fn new(
        selector: Arc<dyn GrokSessionSelector>,
        transport: Arc<dyn GrokInferenceTransport>,
        catalog: Arc<GrokCredentialCatalogService>,
        credential_recovery: Arc<dyn GrokCredentialRecovery>,
        account_feedback: Arc<AccountFeedbackStats>,
        wire_profile: XaiWireProfileState,
    ) -> Result<Self, GrokProviderConfigError> {
        let responses_url = Url::parse(GROK_RESPONSES_URL)
            .map_err(|_| GrokProviderConfigError::InvalidResponsesUrl)?;
        Ok(Self {
            selector,
            transport,
            catalog,
            credential_recovery,
            account_feedback,
            reasoning_replay: GrokReasoningReplay::new(),
            wire_profile,
            responses_url,
        })
    }
}

#[async_trait]
impl Provider for GrokBuildProvider {
    fn resolve_request_profile(
        &self,
        configuration: &ovload_core::account::OpaqueProviderData,
    ) -> Result<ovload_core::account::OpaqueProviderData, ProviderError> {
        let profile = crate::transport::client_profile::GrokClientProfileSelection::parse(configuration)
            .and_then(|selection| selection.resolve(&self.wire_profile))
            .map_err(|_| {
                provider_error(
                    ProviderErrorKind::InvalidRequest,
                    UpstreamSendState::NotSent,
                )
            })?;
        crate::transport::client_profile::object(&profile)
            .map_err(|_| provider_error(ProviderErrorKind::Protocol, UpstreamSendState::NotSent))
    }

    fn default_request_profile(&self) -> Result<Option<ovload_core::account::OpaqueProviderData>, ProviderError> {
        crate::transport::client_profile::object(&self.wire_profile.baseline()).map(Some)
            .map_err(|_| provider_error(ProviderErrorKind::Protocol, UpstreamSendState::NotSent))
    }

    fn name(&self) -> &'static str {
        XAI_PROVIDER_NAME
    }

    fn catalog_generation(&self) -> ProviderCatalogGeneration {
        self.catalog.catalog_generation()
    }

    fn request_observation(
        &self,
        operation: &Operation,
        _client_api_key_id: &ovload_core::policy::ClientApiKeyId,
    ) -> ProviderRequestObservation {
        observe_xai_request(operation)
    }

    async fn query_model_capabilities(
        &self,
    ) -> Result<Vec<ProviderModelCapabilities>, ProviderError> {
        let models = self.catalog.query_models().await.map_err(|_| {
            provider_error(ProviderErrorKind::Unavailable, UpstreamSendState::NotSent)
        })?;
        Ok(models
            .into_iter()
            .map(|(model, accounts)| {
                compile_grok_model_capabilities(model).with_catalog_accounts(accounts)
            })
            .collect())
    }

    fn account_scheduler(self: Arc<Self>) -> Arc<dyn AccountScheduler> {
        Arc::new(GrokAccountScheduler::new(self))
    }
}

impl GrokBuildProvider {
    async fn request_wire_profile(
        &self,
        context: &AttemptContext,
        selected: &SelectedGrokSession,
    ) -> Result<XaiWireProfileState, ProviderError> {
        let mut profile = match context.request_profile() {
            Some(profile) => serde_json::from_value(serde_json::Value::Object(
                profile.expose_to_provider().clone(),
            ))
            .map_err(|_| {
                provider_error(
                    ProviderErrorKind::InvalidRequest,
                    UpstreamSendState::NotSent,
                )
            })?,
            None => self.wire_profile.load_active().await.map_err(|_| {
                provider_error(ProviderErrorKind::ProviderInfrastructureUnavailable, UpstreamSendState::NotSent)
            })?,
        };
        if let Some(os) = context.effective_oauth_os(selected.client_os) {
            crate::transport::client_profile::GrokClientProfileSelection::apply_account_os(&mut profile, os);
        }
        Ok(XaiWireProfileState::new(profile))
    }

    async fn execute_selected_grok(
        &self,
        operation: Operation,
        middleware_headers: Vec<MiddlewareHeader>,
        selected: SelectedGrokAttempt,
    ) -> Result<ProviderStream, ProviderError> {
        let SelectedGrokAttempt {
            upstream_model,
            selected,
            account_selection_wait_ms,
            context,
            frozen_requirements,
            default_reasoning_effort,
        } = selected;
        let Operation::Generate(generate) = operation else {
            return Err(protocol_not_sent());
        };
        let source = generate.protocol_payload();
        if !matches!(source.protocol(), "openai" | "claude")
            || native_request_requirements(&generate) != frozen_requirements
        {
            return Err(provider_error(
                ProviderErrorKind::InvalidRequest,
                UpstreamSendState::NotSent,
            ));
        }
        let claude_reply = if source.protocol() == "claude" {
            Some(ovload_protocol::claude::to_openai::responses_projector(
                source.body(),
            ))
        } else {
            None
        };
        let generate = if claude_reply.is_some() {
            translate_claude_generate(generate)?
        } else {
            generate
        };
        let previous_session = decode_xai_session_state(&generate)?;
        let operation_account =
            if crate::transport::compaction::has_terminal_compaction_trigger(&generate) {
                validate_compaction_context(&context)?;
                previous_session_account(previous_session.as_ref())?
            } else {
                continuation_account(&context, previous_session.as_ref())?
            };
        let operation_account = merge_frozen_account_owner(&context, operation_account)?;
        validate_selected_grok_account(&selected, &context, operation_account.as_ref())?;
        let prepared = PreparedGrokAttempt {
            generate,
            middleware_headers,
            previous_session,
            upstream_model,
            selected,
            account_selection_wait_ms,
            default_reasoning_effort,
            context,
        };
        if crate::transport::compaction::has_terminal_compaction_trigger(&prepared.generate) {
            return self.execute_prepared_compaction(prepared).await;
        }
        let stream = self.execute_prepared_generate(prepared).await?;
        Ok(if let Some(project) = claude_reply {
            stream.with_json_wire_projection("openai", "claude", project)
        } else {
            stream
        })
    }

    async fn execute_prepared_generate(
        &self,
        prepared: PreparedGrokAttempt,
    ) -> Result<ProviderStream, ProviderError> {
        let PreparedGrokAttempt {
            generate,
            middleware_headers,
            previous_session,
            upstream_model,
            selected,
            account_selection_wait_ms,
            default_reasoning_effort,
            context,
        } = prepared;
        let mut upstream_request = GrokResponsesRequest::encode_with_default_reasoning_effort(
            &generate,
            upstream_model.as_str(),
            context.client_api_key_ref(),
            default_reasoning_effort.as_deref(),
        )
        .map_err(map_request_error)?;
        let wire_upstream_model = UpstreamModelId::new(
            upstream_request
                .upstream_model()
                .ok_or_else(protocol_not_sent)?
                .to_owned(),
        )
        .map_err(|_| protocol_not_sent())?;
        let request_input = upstream_request.input_items();
        let instructions = upstream_request.instructions().cloned();
        if let Some(previous) = previous_session.as_ref() {
            upstream_request.inherit_session(previous.session_id.as_deref());
        }
        apply_continuation(
            &mut upstream_request,
            previous_session.as_ref(),
            &context,
            selected.account_id(),
            request_input.as_slice(),
        )?;
        let inherited_replay_session_id = context
            .continuation()
            .is_none()
            .then(|| {
                previous_session
                    .as_ref()
                    .and_then(|state| state.session_id.as_deref())
            })
            .flatten();
        let reasoning_replay_key = upstream_request
            .reasoning_replay_session_id()
            .or(inherited_replay_session_id)
            .and_then(|session_id| {
                self.reasoning_replay.key(
                    wire_upstream_model.as_str(),
                    session_id,
                    selected.account_id().as_str(),
                )
            });
        if !upstream_request.has_previous_response_id()
            && let (Some(key), Some(input)) = (
                reasoning_replay_key.as_ref(),
                upstream_request.replay_input_items(),
            )
            && let Some(input) = self.reasoning_replay.apply(key, &input)
        {
            upstream_request
                .set_replay_input(input)
                .map_err(map_request_error)?;
        }
        let native_response_translator =
            GrokNativeResponseTranslator::for_request(&upstream_request);
        let reasoning_replay_capture =
            reasoning_replay_key.map(|key| self.reasoning_replay.capture(key));
        let session_capture = (!matches!(
            context.continuation(),
            Some(ContinuationBinding::Pinned(_) | ContinuationBinding::External(_))
        ) || previous_session.is_some())
        .then(|| GrokSessionCapture {
            previous: previous_session,
            request_input,
            instructions,
            response_stored: upstream_request
                .body()
                .get("store")
                .and_then(Value::as_bool)
                == Some(true),
            account_id: selected.account_id().as_str().to_owned(),
            session_id: upstream_request.session_id().map(str::to_owned),
            output_items: BTreeMap::new(),
        });
        let selected = Arc::new(selected);
        let allows_account_state_mutation = selected.allows_account_state_mutation();
        let metadata =
            provider_call_metadata(&upstream_model, &selected, account_selection_wait_ms)?;
        let events = cold_http_sse_stream(
            Arc::clone(&self.selector),
            Arc::clone(&self.transport),
            GrokStreamAttempt {
                wire_profile: self.request_wire_profile(&context, &selected).await?,
                credential_recovery: Arc::clone(&self.credential_recovery),
                responses_url: self.responses_url.clone(),
                request: upstream_request,
                middleware_headers,
                upstream_model: wire_upstream_model,
                context,
                session: Arc::clone(&selected),
                session_capture,
                reasoning_replay_capture,
            },
        );
        let stream = ProviderStream::new(metadata, events, selected);
        let stream = if allows_account_state_mutation {
            stream.with_account_feedback(Arc::clone(&self.account_feedback))
        } else {
            stream
        };
        Ok(stream.with_native_response_translator(native_response_translator))
    }

    async fn execute_prepared_compaction(
        &self,
        prepared: PreparedGrokAttempt,
    ) -> Result<ProviderStream, ProviderError> {
        let PreparedGrokAttempt {
            generate,
            middleware_headers,
            previous_session,
            upstream_model,
            selected,
            account_selection_wait_ms,
            default_reasoning_effort: _,
            context,
        } = prepared;
        validate_compaction_context(&context)?;
        let inherited_session_id = previous_session
            .as_ref()
            .and_then(|previous| previous.session_id.clone());
        let upstream_request = GrokCompactionRequest::encode(
            &generate,
            upstream_model.as_str(),
            context.client_api_key_ref(),
        )
        .map_err(map_request_error)?;
        let wire_upstream_model = UpstreamModelId::new(
            upstream_request
                .upstream_model()
                .ok_or_else(protocol_not_sent)?
                .to_owned(),
        )
        .map_err(|_| protocol_not_sent())?;
        let explicit_replay_session_id = upstream_request
            .reasoning_replay_session_id()
            .map(str::to_owned);
        let upstream_session_id = inherited_session_id
            .clone()
            .or_else(|| explicit_replay_session_id.clone());
        let selected = Arc::new(selected);
        let reasoning_replay_key = explicit_replay_session_id
            .as_deref()
            .or(inherited_session_id.as_deref())
            .and_then(|session_id| {
                self.reasoning_replay.key(
                    wire_upstream_model.as_str(),
                    session_id,
                    selected.account_id().as_str(),
                )
            });
        let allows_account_state_mutation = selected.allows_account_state_mutation();
        let metadata =
            provider_call_metadata(&upstream_model, &selected, account_selection_wait_ms)?;
        let events = cold_compaction_http_sse_stream(
            Arc::clone(&self.selector),
            Arc::clone(&self.transport),
            GrokCompactionStreamAttempt {
                wire_profile: self.request_wire_profile(&context, &selected).await?,
                credential_recovery: Arc::clone(&self.credential_recovery),
                responses_url: self.responses_url.clone(),
                request: upstream_request,
                middleware_headers,
                upstream_model: wire_upstream_model,
                upstream_session_id,
                context,
                session: Arc::clone(&selected),
                reasoning_replay: self.reasoning_replay.clone(),
                reasoning_replay_key,
            },
        );
        let stream = ProviderStream::new(metadata, events, selected);
        Ok(if allows_account_state_mutation {
            stream.with_account_feedback(Arc::clone(&self.account_feedback))
        } else {
            stream
        })
    }
}

fn translate_claude_generate(generate: GenerateRequest) -> Result<GenerateRequest, ProviderError> {
    let invalid = || {
        provider_error(
            ProviderErrorKind::InvalidRequest,
            UpstreamSendState::NotSent,
        )
    };
    let body = ovload_protocol::claude::to_openai::messages_to_responses_request(
        generate.protocol_payload().body(),
    )
    .map_err(|_| invalid())?;
    let body = serde_json::to_vec(&body).map_err(|_| invalid())?;
    let Operation::Generate(generate) = Operation::Generate(generate)
        .translate_protocol_wire("openai", body.into())
        .map_err(|_| invalid())?
    else {
        return Err(invalid());
    };
    Ok(generate)
}

fn native_request_requirements(request: &GenerateRequest) -> CapabilityRequirements {
    // Read only supported Responses fields. Native tool aliases are validated separately.
    Operation::Generate(GenerateRequest::from_protocol_payload(
        request.protocol_payload().clone(),
    ))
    .capability_requirements()
}

fn provider_call_metadata(
    upstream_model: &UpstreamModelId,
    selected: &SelectedGrokSession,
    account_selection_wait_ms: u64,
) -> Result<ProviderCallMetadata, ProviderError> {
    Ok(ProviderCallMetadata::new(
        ProviderKind::new(XAI_PROVIDER_NAME).map_err(|_| protocol_not_sent())?,
        upstream_model.clone(),
        selected.account_id().clone(),
        UpstreamTransport::new(HTTP_SSE_TRANSPORT).map_err(|_| protocol_not_sent())?,
    )
    .with_account_snapshot(selected.account_snapshot().cloned())
    .with_selection_observation(ProviderSelectionObservation::new(
        account_selection_wait_ms,
        selected.capacity_snapshot(),
    )))
}

fn validate_compaction_context(context: &AttemptContext) -> Result<(), ProviderError> {
    if context.continuation().is_some()
        || context.continuation_attempt() != ContinuationAttempt::None
    {
        return Err(provider_error(
            ProviderErrorKind::InvalidRequest,
            UpstreamSendState::NotSent,
        ));
    }
    Ok(())
}

fn previous_session_account(
    previous_session: Option<&XaiSessionState>,
) -> Result<Option<ProviderAccountId>, ProviderError> {
    previous_session
        .map(|previous| ProviderAccountId::new(previous.account_id.clone()))
        .transpose()
        .map_err(|_| protocol_not_sent())
}

fn merge_frozen_account_owner(
    context: &AttemptContext,
    operation_account: Option<ProviderAccountId>,
) -> Result<Option<ProviderAccountId>, ProviderError> {
    if context.continuation_attempt() == ContinuationAttempt::ReplayAny {
        return Ok(operation_account);
    }
    let provider = ProviderKind::new(XAI_PROVIDER_NAME).map_err(|_| protocol_not_sent())?;
    let Some(owner) = context
        .account_state_owner()
        .filter(|owner| owner.provider() == &provider)
    else {
        return Ok(operation_account);
    };
    if operation_account
        .as_ref()
        .is_some_and(|account| account != owner.account())
    {
        return Err(invalid_continuation());
    }
    Ok(Some(owner.account().clone()))
}

fn validate_selected_grok_account(
    selected: &SelectedGrokSession,
    context: &AttemptContext,
    operation_account: Option<&ProviderAccountId>,
) -> Result<(), ProviderError> {
    if context.excluded_accounts().contains(selected.account_id())
        || context
            .required_account()
            .is_some_and(|required| required != selected.account_id())
        || operation_account.is_some_and(|required| required != selected.account_id())
    {
        return Err(protocol_not_sent());
    }
    Ok(())
}

fn candidate_upstream_model(
    candidate: &ProviderCandidate,
) -> Result<&UpstreamModelId, ProviderError> {
    candidate.upstream_model().ok_or_else(protocol_not_sent)
}

fn support(evidence: GrokCatalogCapabilityEvidence) -> SupportLevel {
    match evidence {
        GrokCatalogCapabilityEvidence::DeclaredNative => SupportLevel::Native,
        GrokCatalogCapabilityEvidence::DeclaredUnsupported => SupportLevel::Unsupported,
        GrokCatalogCapabilityEvidence::Unknown => SupportLevel::Unknown,
    }
}

fn tool_support(evidence: GrokCatalogCapabilityEvidence) -> SupportLevel {
    match evidence {
        GrokCatalogCapabilityEvidence::DeclaredNative => SupportLevel::Native,
        GrokCatalogCapabilityEvidence::DeclaredUnsupported => SupportLevel::Unsupported,
        // Omitted optional catalog evidence does not disable the native Responses tool protocol.
        // The adapter normalizes client-only tool fields before sending.
        GrokCatalogCapabilityEvidence::Unknown => SupportLevel::Emulated,
    }
}

fn compile_grok_model_capabilities(model: GrokCatalogModel) -> ProviderModelCapabilities {
    let mut operations = BTreeSet::new();
    if model.supports_responses() {
        operations.insert(OperationKind::Generate);
    }
    let capabilities = ModelCapabilities::new(
        operations,
        model
            .limits()
            .max_output_tokens()
            .map(std::num::NonZeroU64::get),
    )
    .with_upstream_feature_validation()
    .with_feature(
        Feature::Reasoning,
        support(model.capabilities().reasoning_effort()),
    )
    .with_feature(
        Feature::Tools,
        tool_support(model.capabilities().streaming_tool_calls()),
    )
    .with_feature(Feature::Vision, SupportLevel::Unknown)
    .with_feature(Feature::JsonSchema, SupportLevel::Unknown)
    .with_feature(Feature::NativeContinuation, SupportLevel::Native);
    ProviderModelCapabilities::new(model.request_model().clone(), capabilities)
        .with_presentation(grok_model_presentation(&model))
}

fn grok_model_presentation(model: &GrokCatalogModel) -> ModelPresentation {
    let reasoning_efforts = model
        .capabilities()
        .reasoning_efforts()
        .iter()
        .map(|effort| effort.as_str().to_owned())
        .collect::<Vec<_>>();
    let default_reasoning = model
        .capabilities()
        .default_reasoning_effort()
        .map(|effort| effort.as_str().to_owned());
    let context_window_tokens = model
        .limits()
        .context_window_tokens()
        .map(std::num::NonZeroU64::get);
    let tool_evidence = model.capabilities().streaming_tool_calls();

    ModelPresentation::new(
        model.display_name().map(str::to_owned),
        model.metadata().description().map(str::to_owned),
    )
    .with_reasoning(default_reasoning, reasoning_efforts)
    .with_context_window_tokens(context_window_tokens)
    .with_max_context_window_tokens(
        model
            .limits()
            .max_context_window_tokens()
            .map(std::num::NonZeroU64::get),
    )
    .with_agent_tools(
        tool_evidence != GrokCatalogCapabilityEvidence::DeclaredUnsupported,
        tool_evidence == GrokCatalogCapabilityEvidence::DeclaredNative,
    )
    .with_search_tool(
        model.capabilities().backend_search() == GrokCatalogCapabilityEvidence::DeclaredNative,
    )
    .with_hidden(model.metadata().hidden().unwrap_or(false))
}
