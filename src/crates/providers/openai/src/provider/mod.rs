// Modified for Ovload on 2026-10-27: workspace integration.

//! Codex 的 `ovload-core` Provider adapter

use std::collections::BTreeSet;
use std::fmt;
use std::num::NonZeroU32;
use std::sync::Arc;
use std::time::{Duration, Instant, SystemTime};

use async_trait::async_trait;
use bytes::Bytes;
use futures::{StreamExt, future::BoxFuture};
use ovload_core::account::{AccountFeedbackStats, ProviderAccount};
use ovload_core::engine::continuation::{ContinuationBinding, NativeContinuationScope};
use ovload_core::engine::middleware::MiddlewareHeader;
use ovload_core::engine::provider::{
    AccountScheduler, ContinuationRequestObservation, EventStream, Provider, ProviderCallMetadata,
    ProviderRequest, ProviderRequestObservation, ProviderSelectionObservation, ProviderStream,
    ScheduledProviderAttempt,
};
use ovload_core::engine::upstream_adapter::UpstreamAdapterSelection;
use ovload_core::engine::{AttemptContext, AttemptTransport, ContinuationAttempt};
use ovload_core::error::{
    ClientVisibleUpstreamError, ClientVisibleUpstreamResponse, ContinuationFailure,
    ContinuationRecoveryDisposition, OpaqueUpstreamValue, ProviderConnectionObservation,
    ProviderDiagnostic, ProviderError, ProviderErrorKind, RawUpstreamError,
};
use ovload_core::event::{
    FinishReason, GatewayEvent, ProtocolWireEvent, ProviderEvent, ProviderResponseHeader,
    ProviderResponseMetadata, ProviderResponseObservation, ProviderResponseTimings, ResponseMeta,
    UpstreamHttpVersion, WebSocketPoolKind,
};
use ovload_core::lifecycle::CancellationToken;
use ovload_core::operation::{
    CapabilityRequirements, GenerateRequest, ImageRequest, ImageRequestKind, Operation,
    OperationKind, ProviderSessionState, StandaloneSearchRequest,
};
use ovload_core::provider_ports::ProviderSessionAffinityKey;
use ovload_core::routing::{
    ModelCapabilities, ModelPresentation, ProviderCandidate, ProviderCatalogGeneration,
    ProviderKind, ProviderModelCapabilities, UpstreamModelId,
};
use ovload_core::task::{
    DaemonRestartPolicy, DaemonTask, ScheduledTask, WorkerContribution, WorkerCycleContext,
    WorkerDefinitionError, WorkerId, WorkerKind, WorkerLeaseRequest, WorkerRegistration,
    WorkerRunnable, WorkerSchedule, WorkerTaskError,
};
use ovload_core::upstream::{UpstreamSendState, UpstreamTransport};
use ovload_protocol::openai::events::{
    ParsedRateLimits, parse_rate_limit_headers, rate_limits_to_header_pairs,
};
use reqwest::{Client, header::HeaderValue};
use secrecy::{ExposeSecret, SecretString};
use serde::{Deserialize, Serialize};
use serde_json::{Map, Value, json};
use url::Url;
use uuid::Uuid;

use crate::credential::{
    CodexAccountFailure, CodexCredentialCatalogError, CodexCredentialCatalogService,
    CodexCredentialLease, CodexCredentialQuotaService, CodexCredentialRefreshOutcome,
    CodexCredentialRefreshService, CodexCredentialRepository, CodexCredentialSelector,
    CodexCyberPolicyScope, CodexQuotaRefreshPolicy, CodexSessionAffinity, CredentialSelectionError,
    RuntimeCodexCookie, SelectCodexCredential, SelectCodexProviderEndpointCredential,
    derive_codex_cyber_policy_session_key, derive_codex_endpoint_session_affinity,
    derive_codex_session_affinity, derive_codex_transport_key,
    derive_endpoint_affinity_with_headers, derive_live_session_affinity,
    derive_previous_response_id_hash, derive_turn_alias,
};
use crate::request_identity::{account_session_with_headers, turn_id_with_headers};
use crate::session_transport::CodexSessionTransportRecovery;
use crate::transport::canonical::{
    CodexCanonicalDecoder, CodexCanonicalError, CodexCanonicalOutcome,
};
use crate::transport::catalog::{
    CodexCatalogCapabilityEvidence, CodexCatalogModel, CodexCatalogVisibility,
};
use crate::transport::diagnostics::{
    CodexFailureCategory, CodexUpstreamFailure, CodexUpstreamSendPhase,
};
use crate::transport::profile::CodexWireProfileState;
use crate::transport::protocol::responses::{
    CodexResponsesRequest, PREVIOUS_RESPONSE_NOT_FOUND_CODE, PREVIOUS_RESPONSE_NOT_FOUND_MESSAGE,
    PreviousResponseScope, ResponseEventSignals, TransportRequirement, transport_requirement,
};
use crate::transport::protocol::websocket::websocket_response_create_payload_len;
use crate::transport::request::{
    CodexRequestEncodeError, RequestAccountScope, align_structured_location_fields,
    clear_request_turn_state, encode_generate_request, normalize_client_metadata_profile,
    scope_request_to_account,
};
use crate::transport::session::CodexSessionIdentity;
use crate::transport::usage::normalize_service_tier;
use crate::transport::websocket::{
    CodexWebSocketExchangeError, PreviousResponseUnavailableReason, WEBSOCKET_CLOSE_MESSAGE_TOO_BIG,
};
use crate::transport::{
    CODEX_ALPHA_SEARCH_PATH, CODEX_IMAGE_EDITS_PATH, CODEX_IMAGE_GENERATIONS_PATH,
    CODEX_REALTIME_CALLS_PATH, CODEX_RESPONSES_PATH, CodexAccountSelectionTelemetry,
    CodexBackendClient, CodexBackendJsonResponse, CodexBackendStreamingResponse,
    CodexBackendTransport, CodexClientError, CodexRateLimitUpdates, CodexRequestContext,
    CodexResponseMetadata, CodexResponseMetadataUpdates, CodexTransportMetrics,
    CodexUpstreamDiagnostics, CodexWebSocketPool, endpoint_url,
    normalize_selected_codex_downstream_body,
};

mod execution;
mod failure;
mod live;
mod observation;
mod scheduler;
mod upstream_adapter;
mod workers;
pub(crate) use live::{CodexLiveGateway, CodexLiveRegistry};

use execution::*;
#[doc(hidden)]
pub use failure::openai_failure_affects_account_score;
pub(crate) use failure::{is_account_permission_denial, is_cyber_policy_code};
use failure::*;
use observation::*;
use scheduler::CodexAccountScheduler;
pub(crate) use workers::worker_contributions;

const PROVIDER_NAME: &str = "openai";
const HTTP_SSE_TRANSPORT: &str = "http_sse";
const HTTP_JSON_TRANSPORT: &str = "http_json";
const WEBSOCKET_TRANSPORT: &str = "websocket";
// 在已观测到的 Codex OAuth 上游 16 MiB 附近消息边界前留出传输 metadata 余量
const WEBSOCKET_HTTP_FALLBACK_THRESHOLD_BYTES: usize = 15 * 1024 * 1024;
const MAX_COOKIE_HEADER_BYTES: usize = 16 * 1024;
// 额度拒绝后的 usage 补查自身执行时长上限；结算等待的随机延迟见 jitter 模块
const QUOTA_FAILURE_REFRESH_TIMEOUT: Duration = Duration::from_secs(5);
pub const OFFICIAL_CODEX_BASE_PATH: &str = "/backend-api";
pub const OFFICIAL_CODEX_BASE_URL: &str = "https://chatgpt.com/backend-api";

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CodexProviderTransport {
    HttpOnly,
    PreferWebSocket,
}

#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum CodexProviderConfigError {
    #[error("Codex provider URL is invalid")]
    InvalidBaseUrl,
}

#[derive(Clone)]
pub struct CodexProvider {
    proxy_probe: Option<Arc<dyn ovload_admin::ports::proxy::ProxyProbe>>,
    selector: Arc<CodexCredentialSelector>,
    catalog: Arc<CodexCredentialCatalogService>,
    quota: Arc<CodexCredentialQuotaService>,
    account_feedback: Arc<AccountFeedbackStats>,
    client: CodexBackendClient,
    responses_url: Url,
    image_generations_url: Url,
    image_edits_url: Url,
    search_url: Url,
    live_calls_url: Url,
    session_identity: Option<CodexSessionIdentity>,
    session_transport_recovery: CodexSessionTransportRecovery,
    stream_max_retries: u32,
    live_registry: Arc<CodexLiveRegistry>,
    live_gateway: Option<Arc<CodexLiveGateway>>,
}

struct PreparedGenerateRequest {
    upstream: CodexResponsesRequest,
    previous_session: Option<OpenAiSessionState>,
    continuation_requested: bool,
    session_affinity: Option<CodexSessionAffinity>,
    cyber_policy_session_key: Option<ProviderSessionAffinityKey>,
}

impl PreparedGenerateRequest {
    fn checked_native_continuation_scope(
        &self,
        context: &AttemptContext,
    ) -> Result<PreviousResponseScope, ProviderError> {
        let pin = context.continuation().and_then(ContinuationBinding::pinned);
        let scope = match self
            .previous_session
            .as_ref()
            .map(|state| state.continuation_scope)
        {
            Some(OpenAiContinuationScope::Persisted) => PreviousResponseScope::Persisted,
            Some(OpenAiContinuationScope::ConnectionLocal) => {
                PreviousResponseScope::ConnectionLocal
            }
            Some(OpenAiContinuationScope::ReplayRequired) => PreviousResponseScope::ExternalUnknown,
            None => match pin.map(|pin| pin.scope()) {
                Some(NativeContinuationScope::Persisted) => PreviousResponseScope::Persisted,
                Some(NativeContinuationScope::ConnectionLocal) => {
                    PreviousResponseScope::ConnectionLocal
                }
                None => PreviousResponseScope::ExternalUnknown,
            },
        };
        // 已知不能脱离原连接的重放必须在选号前拒绝，避免失败请求先改写共享绑定
        // Native 仍交给连接池核对原连接；此处不推测连接是否存活或上游状态是否可用
        if pin.is_some()
            && matches!(
                context.continuation_attempt(),
                ContinuationAttempt::ReplayOwner | ContinuationAttempt::ReplayAny
            )
            && scope == PreviousResponseScope::ConnectionLocal
        {
            tracing::warn!(
                request_id = context.request_id().as_str(),
                attempt_index = context.attempt_index().get(),
                continuation_scope = "connection_local",
                continuation_attempt = context.continuation_attempt().as_str(),
                continuation_recovery_disposition = "client_replay_required",
                continuation_recovery_action = "stop_proxy_recovery",
                "OpenAI connection-local continuation replay was rejected before send"
            );
            return Err(continuation_replay_required_error("scope_unavailable"));
        }
        Ok(scope)
    }
}

struct SelectedGenerate {
    model_presentation: Option<ovload_core::routing::ModelPresentation>,
    tier_presentation: Option<ovload_core::routing::ModelPresentation>,
    lease: CodexCredentialLease,
    account_selection_wait_ms: u64,
    frozen_requirements: CapabilityRequirements,
}

impl CodexProvider {
    fn prepare_generate_request(
        &self,
        generate: &GenerateRequest,
        mut upstream: CodexResponsesRequest,
        context: &AttemptContext,
    ) -> PreparedGenerateRequest {
        let previous_session = decode_openai_session_state(generate);
        let continuation_requested = generate.native_continuation_requested();
        if let Some(conversation_id) = previous_session
            .as_ref()
            .and_then(|state| state.conversation_id.as_ref())
        {
            upstream.local_conversation_id = Some(conversation_id.clone());
        }
        if let Some(identity) = &self.session_identity {
            identity.prepare_local_conversation(&mut upstream);
        }
        if let Some(previous_session) = previous_session.as_ref() {
            if same_client_turn(
                previous_session.client_turn_id.as_deref(),
                upstream.client_turn_id.as_deref(),
            ) {
                upstream.turn_state = upstream
                    .turn_state
                    .take()
                    .or_else(|| previous_session.turn_state.clone());
            } else {
                clear_request_turn_state(&mut upstream);
            }
        }
        let session_affinity =
            derive_codex_session_affinity(&upstream, context.client_api_key_ref());
        let cyber_policy_session_key =
            derive_codex_cyber_policy_session_key(&upstream, context.client_api_key_ref());
        PreparedGenerateRequest {
            upstream,
            previous_session,
            continuation_requested,
            session_affinity,
            cyber_policy_session_key,
        }
    }

    async fn remember_generate_turn(
        &self,
        generate: &GenerateRequest,
        headers: &[MiddlewareHeader],
        context: &AttemptContext,
        affinity: Option<&CodexSessionAffinity>,
    ) -> Result<(), ProviderError> {
        if context.is_diagnostic_required_account() {
            return Ok(());
        }
        if let Some(affinity) = affinity
            && let Some(turn) = turn_id_with_headers(
                generate.protocol_payload().body(),
                generate.protocol_payload().context(),
                headers,
            )
            .and_then(|turn| derive_turn_alias(&turn, context.client_api_key_ref()))
        {
            self.selector
                .remember_turn(
                    &turn,
                    affinity,
                    context
                        .account_selection_policy()
                        .openai_session_affinity_ttl(),
                )
                .await
                .map_err(map_selection_error)?;
        }
        Ok(())
    }

    fn client_for_request(
        &self,
        context: &AttemptContext,
    ) -> Result<CodexBackendClient, ProviderError> {
        let client = self.client.clone().with_model_attempt(context.clone());
        let Some(profile) = context.request_profile() else {
            return Ok(client);
        };
        let profile = serde_json::from_value(Value::Object(profile.expose_to_provider().clone()))
            .map_err(|error: serde_json::Error| {
            let diagnostic = ProviderDiagnostic::new(format!(
                "OpenAI request profile decoding failed: {:?}, line={}, column={}",
                error.classify(),
                error.line(),
                error.column(),
            ))
            .with_classification("prepare", "request_profile_decode_failed");
            provider_error(ProviderErrorKind::Protocol, UpstreamSendState::NotSent)
                .with_diagnostic(diagnostic)
        })?;
        Ok(client.with_request_profile(profile))
    }

    // Provider 构造集中装配独立领域服务和透明传输依赖，拆分参数会模糊所有权
    #[expect(clippy::too_many_arguments)]
    pub fn new(
        selector: Arc<CodexCredentialSelector>,
        catalog: Arc<CodexCredentialCatalogService>,
        quota: Arc<CodexCredentialQuotaService>,
        account_feedback: Arc<AccountFeedbackStats>,
        http: Client,
        profile: CodexWireProfileState,
        base_url: String,
        websocket_pool: Arc<CodexWebSocketPool>,
        stream_max_retries: u32,
    ) -> Result<Self, CodexProviderConfigError> {
        let responses_url = Url::parse(&endpoint_url(&base_url, CODEX_RESPONSES_PATH))
            .map_err(|_| CodexProviderConfigError::InvalidBaseUrl)?;
        let image_generations_url =
            Url::parse(&endpoint_url(&base_url, CODEX_IMAGE_GENERATIONS_PATH))
                .map_err(|_| CodexProviderConfigError::InvalidBaseUrl)?;
        let image_edits_url = Url::parse(&endpoint_url(&base_url, CODEX_IMAGE_EDITS_PATH))
            .map_err(|_| CodexProviderConfigError::InvalidBaseUrl)?;
        let search_url = Url::parse(&endpoint_url(&base_url, CODEX_ALPHA_SEARCH_PATH))
            .map_err(|_| CodexProviderConfigError::InvalidBaseUrl)?;
        let live_calls_url = Url::parse(&endpoint_url(&base_url, CODEX_REALTIME_CALLS_PATH))
            .map_err(|_| CodexProviderConfigError::InvalidBaseUrl)?;
        let client =
            CodexBackendClient::new(http, base_url, profile).with_websocket_pool(websocket_pool);
        Ok(Self {
            proxy_probe: None,
            selector,
            catalog,
            quota,
            account_feedback,
            client,
            responses_url,
            image_generations_url,
            image_edits_url,
            search_url,
            live_calls_url,
            session_identity: None,
            session_transport_recovery: CodexSessionTransportRecovery::default(),
            stream_max_retries,
            live_registry: Arc::new(CodexLiveRegistry::default()),
            live_gateway: None,
        })
    }

    #[must_use]
    pub(crate) fn with_timezone(mut self, timezone: ovload_core::time::DeploymentTimeZone) -> Self {
        self.client = self.client.with_timezone(timezone);
        self
    }

    pub fn with_proxy_probe(
        mut self,
        probe: Option<Arc<dyn ovload_admin::ports::proxy::ProxyProbe>>,
    ) -> Self {
        self.proxy_probe = probe;
        self
    }

    pub(crate) fn with_session_identity(mut self, identity: CodexSessionIdentity) -> Self {
        self.session_identity = Some(identity);
        self
    }

    /// 绑定 Live 语音支持：call 注册表 + 账号级 sideband 网关。
    /// 需要凭据仓库句柄；未绑定时不暴露 sideband 与 hangup 能力。
    pub(crate) fn with_live_support(mut self, repository: CodexCredentialRepository) -> Self {
        let gateway = Arc::new(CodexLiveGateway::new(
            Arc::clone(&self.live_registry),
            repository,
            self.client.clone(),
        ));
        self.live_gateway = Some(gateway);
        self
    }
}

impl fmt::Debug for CodexProvider {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter
            .debug_struct("CodexProvider")
            .field("selector", &"<account-selector>")
            .field("catalog", &"<ttl-catalog>")
            .finish()
    }
}

#[async_trait]
impl Provider for CodexProvider {
    fn compile_privacy_policy(
        &self,
        policy: &ovload_core::settings::privacy::CodexPrivacyPolicy,
    ) -> Result<
        Arc<dyn ovload_core::settings::privacy::CompiledPrivacyPolicy>,
        ovload_core::settings::privacy::PrivacyError,
    > {
        crate::transport::privacy::compile(policy)
    }

    fn resolve_request_profile(
        &self,
        configuration: &ovload_core::account::OpaqueProviderData,
    ) -> Result<ovload_core::account::OpaqueProviderData, ProviderError> {
        crate::transport::profile::identity::RequestProfileSelection::parse(configuration)
            .map_err(|error| {
                provider_error(
                    ProviderErrorKind::InvalidRequest,
                    UpstreamSendState::NotSent,
                )
                .with_diagnostic(profile_diagnostic(&error))
            })?;
        let profile = self.client.profile_state().snapshot();
        crate::transport::profile::selection::object(&profile).map_err(|error| {
            provider_error(ProviderErrorKind::Protocol, UpstreamSendState::NotSent)
                .with_diagnostic(profile_diagnostic(&error))
        })
    }

    fn name(&self) -> &'static str {
        PROVIDER_NAME
    }

    fn live_gateway(&self) -> Option<Arc<dyn ovload_core::live::LiveGateway>> {
        self.live_gateway
            .clone()
            .map(|gateway| gateway as Arc<dyn ovload_core::live::LiveGateway>)
    }

    fn catalog_generation(&self) -> ProviderCatalogGeneration {
        self.catalog.catalog_generation()
    }

    fn request_observation(
        &self,
        operation: &Operation,
        client_api_key_id: &ovload_core::policy::ClientApiKeyId,
    ) -> ProviderRequestObservation {
        let Operation::Generate(request) = operation else {
            let affinity = match operation {
                Operation::Search(request) => derive_codex_endpoint_session_affinity(
                    request.payload(),
                    client_api_key_id,
                    "id",
                ),
                Operation::GenerateImage(request) => derive_codex_endpoint_session_affinity(
                    request.payload(),
                    client_api_key_id,
                    "session_id",
                ),
                _ => None,
            };
            return ProviderRequestObservation {
                requested_model: match operation {
                    Operation::Search(request) => {
                        observation::endpoint_requested_model(request.payload())
                    }
                    Operation::GenerateImage(request) => {
                        observation::endpoint_requested_model(request.payload())
                    }
                    _ => None,
                },
                continuation: ContinuationRequestObservation {
                    affinity_hash: affinity.map(|affinity| affinity.persistence_hash().to_owned()),
                    ..Default::default()
                },
                ..Default::default()
            };
        };
        let payload = request.protocol_payload();
        if payload.protocol() != "openai" {
            return ProviderRequestObservation {
                reasoning_effort: ovload_protocol::reasoning::extract_reasoning_effort(
                    payload.body(),
                    true,
                ),
                ..Default::default()
            };
        }
        let Ok(encoded) = encode_generate_request(request, "observability", None) else {
            return ProviderRequestObservation::default();
        };
        let semantics = encoded.semantics();
        let reasoning_effort = semantics.reasoning_effort.clone().or_else(|| {
            ovload_protocol::reasoning::extract_reasoning_effort(payload.body(), true)
        });
        let previous_response_id = encoded.previous_response_id();
        let continuation = ContinuationRequestObservation {
            affinity_hash: derive_codex_session_affinity(&encoded, client_api_key_id)
                .map(|affinity| affinity.persistence_hash().to_owned()),
            previous_response_id_hash: previous_response_id.map(|response_id| {
                derive_previous_response_id_hash(response_id, client_api_key_id)
            }),
            requested: previous_response_id.is_some(),
        };
        ProviderRequestObservation {
            requested_model: None,
            reasoning_effort,
            reasoning_preset: semantics.reasoning_preset.map(str::to_owned),
            request_kind: semantics.request_kind,
            subagent_kind: semantics.subagent_kind,
            compact: semantics.compact,
            continuation,
        }
    }

    fn model_catalog_is_exhaustive(&self) -> bool {
        false
    }

    async fn query_model_capabilities(
        &self,
    ) -> Result<Vec<ProviderModelCapabilities>, ProviderError> {
        let snapshot = self.catalog.synchronize().await.map_err(|_| {
            provider_error(ProviderErrorKind::Unavailable, UpstreamSendState::NotSent)
        })?;
        let mut accounts = snapshot.model_catalog_accounts();
        let mut models: Vec<_> = snapshot
            .models()
            .iter()
            .filter(|model| !crate::credential::is_image_model(model.request_model().as_str()))
            .map(|model| {
                compile_model_capabilities(model).with_catalog_accounts(
                    accounts
                        .remove(model.request_model().as_str())
                        .unwrap_or_default(),
                )
            })
            .collect();
        models.extend(snapshot.image_catalog_accounts().into_iter().filter_map(
            |(model, accounts)| {
                let id = UpstreamModelId::new(model.to_owned()).ok()?;
                let capabilities =
                    ModelCapabilities::new([OperationKind::GenerateImage].into(), None);
                Some(
                    ProviderModelCapabilities::new(id, capabilities)
                        .with_catalog_accounts(accounts),
                )
            },
        ));
        Ok(models)
    }

    async fn query_client_model_catalog(
        &self,
        scope: &ovload_core::account::scope::FrozenAccountScope,
        protocol: &str,
        client_version: &str,
    ) -> Result<
        Option<Vec<ovload_core::routing::ProviderModelDescriptor>>,
        ovload_core::routing::ProviderCatalogUnavailable,
    > {
        if protocol != "codex" {
            return Ok(None);
        }
        self.catalog
            .client_model_catalog(scope, client_version)
            .await
            .map(Some)
            .map_err(|_| ovload_core::routing::ProviderCatalogUnavailable)
    }

    fn account_scheduler(self: Arc<Self>) -> Arc<dyn AccountScheduler> {
        Arc::new(CodexAccountScheduler::new(self))
    }
}

impl CodexProvider {
    async fn execute_selected_generate(
        self: Arc<Self>,
        operation: Operation,
        middleware_headers: Vec<MiddlewareHeader>,
        upstream_model: UpstreamModelId,
        context: AttemptContext,
        selected: SelectedGenerate,
    ) -> Result<ProviderStream, ProviderError> {
        let SelectedGenerate {
            model_presentation,
            tier_presentation,
            mut lease,
            account_selection_wait_ms,
            frozen_requirements,
        } = selected;
        let Operation::Generate(generate) = operation else {
            return Err(provider_error(
                ProviderErrorKind::Protocol,
                UpstreamSendState::NotSent,
            ));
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
            let invalid = || {
                provider_error(
                    ProviderErrorKind::InvalidRequest,
                    UpstreamSendState::NotSent,
                )
            };
            let body =
                ovload_protocol::claude::to_openai::messages_to_responses_request(source.body())
                    .map_err(|_| invalid())?;
            let body = serde_json::to_vec(&body).map_err(|_| invalid())?;
            let Operation::Generate(translated) = Operation::Generate(generate)
                .translate_protocol_wire("openai", body.into())
                .map_err(|_| invalid())?
            else {
                return Err(invalid());
            };
            translated
        } else {
            generate
        };
        crate::transport::diagnostics::evidence::record_request(
            &context.trace(),
            "provider.request.input",
            generate.protocol_payload().body(),
            "provider_input",
            None,
        );
        let mut upstream = encode_generate_request(&generate, upstream_model.as_str(), None)
            .map_err(map_request_error)?;
        if matches!(lease.authentication(), crate::credential::CodexRuntimeAuthentication::OAuth(_)) {
            scheduler::apply_codex_fast_policy(
                &mut upstream,
                lease.allows_fast_mode(),
                context.fast_mode(),
                tier_presentation.as_ref(),
            );
        }
        upstream.client_account_follow_only = crate::request_identity::follows_session_with_headers(
            generate.protocol_payload().body(),
            generate.protocol_payload().context(),
            &middleware_headers,
        );
        upstream.client_account_session_id = account_session_with_headers(
            generate.protocol_payload().body(),
            generate.protocol_payload().context(),
            &middleware_headers,
        );
        let processed = self.prepare_generate_request(&generate, upstream, &context);
        let native_scope = processed.checked_native_continuation_scope(&context)?;
        let mut upstream_request = processed.upstream;
        let session_transport_key =
            derive_codex_transport_key(&upstream_request, context.client_api_key_ref());
        let previous_session = processed.previous_session;
        let continuation_requested = processed.continuation_requested;
        if !context.is_diagnostic_required_account() {
            self.selector
                .validate_translated_selection(
                    &mut lease,
                    processed.session_affinity.as_ref(),
                    processed.cyber_policy_session_key.as_ref(),
                    context.account_selection_policy(),
                )
                .await
                .map_err(map_selection_error)?;
        }
        self.remember_generate_turn(
            &generate,
            &middleware_headers,
            &context,
            processed.session_affinity.as_ref(),
        )
        .await?;
        let lease = Arc::new(lease);
        if previous_session.as_ref().is_some_and(|state| {
            state
                .credential_revision
                .is_some_and(|revision| revision != lease.account().revision().get())
        }) {
            return Err(continuation_replay_required_error("scope_unavailable"));
        }
        let provider_kind = ProviderKind::new(PROVIDER_NAME)
            .map_err(|_| provider_error(ProviderErrorKind::Protocol, UpstreamSendState::NotSent))?;
        let native_owner = context.continuation().and_then(ContinuationBinding::pinned);
        let state_owner_cross_account = native_owner
            .is_some_and(|owner| !owner.matches(&provider_kind, lease.account_id()))
            || context
                .account_state_owner()
                .is_some_and(|owner| !owner.matches(&provider_kind, lease.account_id()))
            || previous_session
                .as_ref()
                .is_some_and(|state| state.account_id != lease.account_id().as_str());
        let has_explicit_state_owner = context.account_state_owner().is_some()
            || previous_session.is_some()
            || native_owner.is_some();
        let account_scope =
            if state_owner_cross_account || (!has_explicit_state_owner && lease.account_switch()) {
                RequestAccountScope::Different
            } else if has_explicit_state_owner {
                RequestAccountScope::Same
            } else {
                RequestAccountScope::Unknown
            };
        if context.continuation_attempt() != ContinuationAttempt::None
            && let Some(continuation) = context.continuation()
        {
            match continuation {
                ContinuationBinding::Pinned(continuation) => {
                    let previous_response_scope = match context.continuation_attempt() {
                        ContinuationAttempt::Native => native_scope,
                        ContinuationAttempt::ReplayOwner | ContinuationAttempt::ReplayAny => {
                            PreviousResponseScope::ExternalUnknown
                        }
                        ContinuationAttempt::None => PreviousResponseScope::ExternalUnknown,
                    };
                    upstream_request.set_previous_response_id(Some(
                        continuation.upstream_response_id().as_str().to_owned(),
                    ));
                    upstream_request.previous_response_scope = Some(previous_response_scope);
                }
                ContinuationBinding::External(previous_response_id) => {
                    upstream_request
                        .set_previous_response_id(Some(previous_response_id.as_str().to_owned()));
                    upstream_request.previous_response_scope =
                        Some(PreviousResponseScope::ExternalUnknown);
                }
            }
        }
        if upstream_request.previous_response_id().is_some()
            && !account_scope.can_reuse_account_state()
        {
            return Err(continuation_replay_required_error("scope_unavailable"));
        }
        if upstream_request
            .downstream_websocket_connection_id
            .is_some()
            && upstream_request.previous_response_id().is_some()
            && upstream_request.generate()
            && previous_session.as_ref().is_some_and(|state| {
                state.continuation_scope == OpenAiContinuationScope::ReplayRequired
            })
        {
            // HTTP store=false 没有原生续链，完整历史仍由客户端持有；不能把 delta
            // 当作独立新请求发送，也不能用 previous_response_id 猜测上游存储状态
            return Err(continuation_replay_required_error("scope_unavailable"));
        }
        let trace = context.trace();
        let state_before = trace
            .is_enabled()
            .then(|| crate::transport::diagnostics::evidence::request_state(&upstream_request));
        scope_request_to_account(
            &mut upstream_request,
            lease.installation_id(),
            account_scope,
        );
        if let Some(before) = state_before {
            trace.record_evidence("provider.request.account_scope", serde_json::json!({
                "scope": match account_scope {
                    RequestAccountScope::Same => "same",
                    RequestAccountScope::Different => "different",
                    RequestAccountScope::Unknown => "unknown",
                },
                "explicitStateOwner": has_explicit_state_owner,
                "ownerCrossAccount": state_owner_cross_account,
                "accountSwitch": lease.account_switch(),
                "accountStateReusable": account_scope.can_reuse_account_state(),
                "before": before,
                "after": crate::transport::diagnostics::evidence::request_state(&upstream_request),
            }));
        }
        let codex_oauth = matches!(
            lease.authentication(),
            crate::credential::CodexRuntimeAuthentication::OAuth(_)
        );
        if codex_oauth {
            if upstream_request.responses_lite.is_none()
                && model_presentation
                    .as_ref()
                    .is_some_and(ovload_core::routing::ModelPresentation::use_responses_lite)
                && tools_support_responses_lite(upstream_request.body().get("tools"))
            {
                upstream_request.responses_lite = Some("true".to_owned());
            }
            upstream_request.model_presentation = model_presentation;
            if upstream_request.previous_response_id().is_some() {
                upstream_request.previous_wire_session = previous_session
                    .as_ref()
                    .and_then(|session| session.wire_session.clone());
            }
            upstream_request.previous_instructions = previous_session
                .as_ref()
                .and_then(|session| session.folded_instructions.clone());
            normalize_selected_codex_downstream_body(
                &mut upstream_request,
                generate.protocol_payload().context(),
                &middleware_headers,
                context.request_id().as_str(),
            );
        }
        let resolved_location = if !codex_oauth {
            None
        } else if let Some(location) = lease.account().request_location() {
            Some(location.clone())
        } else if let Some(configured) = context.request_location() {
            let location = if let Some(probe) = &self.proxy_probe {
                let result = tokio::select! {
                    _ = context.cancellation().cancelled() => return Err(provider_error(
                        ProviderErrorKind::Cancelled, UpstreamSendState::NotSent,
                    )),
                    result = probe.test(lease.account().outbound_proxy(), true) => result,
                };
                match result.location {
                    ovload_admin::model::proxies::ProxyLocationDetection::Detected { location } => {
                        location
                    }
                    _ => configured.clone(),
                }
            } else {
                configured.clone()
            };
            Some(location)
        } else {
            None
        };
        if let Some(location) = &resolved_location {
            align_structured_location_fields(upstream_request.body_mut(), location);
        }
        let requirement = transport_requirement(&upstream_request);
        let http_only = lease.transport() == crate::credential::ResponsesTransport::Http;
        if http_only && requirement.requires_websocket() {
            return Err(provider_error(
                ProviderErrorKind::Unsupported,
                UpstreamSendState::NotSent,
            ));
        }
        let requested_transport = if http_only {
            CodexProviderTransport::HttpOnly
        } else {
            selected_transport(&upstream_request)
        };
        let session_http_fallback = requirement.allows_pre_send_http_fallback()
            && session_transport_key
                .as_ref()
                .is_some_and(|key| self.session_transport_recovery.uses_http(key));
        let mut transport = if requirement.requires_websocket() {
            CodexProviderTransport::PreferWebSocket
        } else if context.transport() == AttemptTransport::Fallback || session_http_fallback {
            CodexProviderTransport::HttpOnly
        } else {
            requested_transport
        };
        if codex_oauth
            && transport == CodexProviderTransport::PreferWebSocket
            && (matches!(
                requirement,
                TransportRequirement::NewChain | TransportRequirement::WebSocketNewChain
            ) || (requirement == TransportRequirement::ExactWebSocketContinuation
                && upstream_request
                    .downstream_websocket_connection_id
                    .is_some()))
        {
            let payload_bytes =
                websocket_response_create_payload_len(&upstream_request).map_err(|_| {
                    provider_error(ProviderErrorKind::Protocol, UpstreamSendState::NotSent)
                })?;
            if payload_bytes >= WEBSOCKET_HTTP_FALLBACK_THRESHOLD_BYTES {
                if requirement == TransportRequirement::ExactWebSocketContinuation {
                    tracing::info!(
                        request_id = context.request_id().as_str(),
                        payload_bytes,
                        threshold_bytes = WEBSOCKET_HTTP_FALLBACK_THRESHOLD_BYTES,
                        continuation_recovery_action = "client_replay_required",
                        "OpenAI oversized WebSocket continuation requires full client input before send"
                    );
                    return Err(continuation_replay_required_error(
                        "transport_payload_too_large",
                    ));
                }
                transport = CodexProviderTransport::HttpOnly;
                tracing::info!(
                    request_id = context.request_id().as_str(),
                    payload_bytes,
                    threshold_bytes = WEBSOCKET_HTTP_FALLBACK_THRESHOLD_BYTES,
                    "OpenAI oversized new-chain request selected HTTP before WebSocket send"
                );
            }
        }
        if transport == CodexProviderTransport::PreferWebSocket
            && middleware_headers.iter().any(|header| {
                match HeaderValue::from_bytes(header.value()) {
                    Ok(value) => value.to_str().is_err(),
                    Err(_) => true,
                }
            })
        {
            return Err(provider_error(
                ProviderErrorKind::Protocol,
                UpstreamSendState::NotSent,
            ));
        }
        apply_transport(&mut upstream_request, transport);
        let outbound_middleware = context.outbound_middleware(
            provider_kind.clone(),
            Some(upstream_model.as_str().to_owned()),
            lease.account_id().clone(),
        );
        let metadata = ProviderCallMetadata::new(
            provider_kind,
            upstream_model.clone(),
            lease.account_id().clone(),
            UpstreamTransport::new(transport_name(transport)).map_err(|_| {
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
        let response_store = upstream_request.store();
        let session_capture =
            (!continuation_requested || previous_session.is_some()).then(|| OpenAiSessionCapture {
                account_id: lease.account_id().as_str().to_owned(),
                credential_revision: matches!(
                    lease.authentication(),
                    crate::credential::CodexRuntimeAuthentication::ApiKey(_)
                )
                .then_some(lease.account().revision().get()),
                conversation_id: upstream_request.local_conversation_id.clone(),
                turn_state: upstream_request.turn_state.clone(),
                client_turn_id: upstream_request.client_turn_id.clone(),
                response_store,
                continuation_scope: None,
                folded_instructions_digest: None,
                wire_session: None,
            });
        let allows_account_state_mutation = lease.allows_account_state_mutation();
        let session_transport_key_hash = session_transport_key
            .as_ref()
            .map(|key| key.expose_to_store().chars().take(12).collect());
        let websocket_retry_count = match context.transport() {
            AttemptTransport::Retry(retry_index) => retry_index.get(),
            AttemptTransport::Default | AttemptTransport::Fallback => 0,
        };
        let backend_client = self
            .client_for_request(&context)?
            .for_account(lease.account())
            .map_err(|error| map_client_error(error, UpstreamSendState::NotSent, false).error)?
            .with_responses_api_base_url(lease.authentication().responses_api_base_url())
            .with_connection_budget(context.connection_budget().clone())
            .with_response_control(context.response_control().cloned())
            .with_middleware_headers(middleware_headers)
            .with_outbound_middleware(outbound_middleware)
            .with_privacy(context.privacy(), context.cancellation().clone());
        let wire_profile = backend_client.profile_state().snapshot();
        normalize_client_metadata_profile(&mut upstream_request, &wire_profile);
        if codex_oauth {
            self.quota.spawn_companion_sync_if_due(
                &backend_client,
                lease.account(),
                lease.authentication(),
                lease.installation_id(),
                resolved_location.as_ref(),
            );
        }
        let events = cold_response_stream(ColdResponse {
            client: backend_client,
            response_origin: self.responses_url.clone(),
            request: upstream_request,
            upstream_model,
            transport_policy: transport,
            context,
            selector: Arc::clone(&self.selector),
            quota: Arc::clone(&self.quota),
            catalog: Arc::clone(&self.catalog),
            lease: Arc::clone(&lease),
            session_transport_key,
            session_transport_key_hash,
            session_transport_recovery: self.session_transport_recovery.clone(),
            websocket_retry_count,
            stream_max_retries: self.stream_max_retries,
            session_capture,
        });
        let stream = ProviderStream::new(metadata, events, lease);
        let stream = if let Some(project) = claude_reply {
            stream.with_json_wire_projection("openai", "claude", project)
        } else {
            stream
        };
        Ok(if allows_account_state_mutation {
            stream.with_filtered_account_feedback(
                Arc::clone(&self.account_feedback),
                openai_failure_affects_account_score,
            )
        } else {
            stream
        })
    }
}

fn tools_support_responses_lite(tools: Option<&Value>) -> bool {
    match tools {
        None | Some(Value::Null) => true,
        Some(Value::Array(tools)) => tools.iter().all(|tool| {
            match tool.get("type").and_then(Value::as_str) {
                Some("function" | "custom") => true,
                Some("tool_search") => {
                    tool.get("execution").and_then(Value::as_str) == Some("client")
                }
                _ => false,
            }
        }),
        Some(_) => false,
    }
}

#[cfg(test)]
#[test]
fn responses_lite_requires_supported_tools_only() {
    assert!(tools_support_responses_lite(None));
    assert!(tools_support_responses_lite(Some(&Value::Null)));
    assert!(tools_support_responses_lite(Some(&json!([]))));
    assert!(tools_support_responses_lite(Some(&json!([
        {"type":"function"}, {"type":"custom"}, {"type":"tool_search", "execution":"client"}
    ]))));
    for tools in [
        json!([{"type":"function"}, {"type":"web_search"}]),
        json!([{"type":"tool_search"}]),
        json!([{"type":"tool_search", "execution":"server"}]),
        json!([{}]),
        json!([null]),
        json!({"type":"function"}),
    ] {
        assert!(!tools_support_responses_lite(Some(&tools)));
    }
}

fn native_request_requirements(request: &GenerateRequest) -> CapabilityRequirements {
    // 此处只解释已知 OpenAI wire；不在 Core 的通用转换路径推断任意目标协议
    Operation::Generate(GenerateRequest::from_protocol_payload(
        request.protocol_payload().clone(),
    ))
    .capability_requirements()
}
