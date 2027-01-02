//! Native `xai_api` (API Key) provider inside `provider-xai`.
//!
//! Supports `https://api.x.ai/v1/responses` and custom public HTTPS endpoints,
//! including multi-turn `reasoning` items, `include`, and xAI built-in tools
//! (`web_search`, `x_search`, `code_execution`, `function`).

use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::net::IpAddr;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex as StdMutex};
use std::time::{Duration, Instant, SystemTime};

use async_trait::async_trait;
use bytes::Bytes;
use chrono::{DateTime, Utc};
use futures::future::BoxFuture;
use futures::StreamExt;
use ovload_admin::model::accounts::{
    CredentialState as AdminCredentialState, ProviderAccountCapabilities,
};
use ovload_admin::model::observability::{
    CalculatedBillingBreakdown, DashboardWireProfile, ProviderBillingInput,
};
use ovload_admin::model::provider_credentials::{
    AuthorizationStarted, CompleteAuthorization, CredentialCommitGuard,
    PendingAuthorizationMutation, PrepareCredentialImport, PrepareCredentialRefresh,
    PrepareCredentialRotation, PreparedAuthorizationCommit, PreparedCredentialCreate,
    PreparedCredentialImport, PreparedCredentialRotation, PreparedCredentialRotationFacts,
    ProviderDocument, ProviderExport, ProviderExportCredentialInput, ProviderModel, ProviderModels,
    ProviderQuota, ProviderQuotaRequest,
};
use ovload_admin::ports::provider::{
    ProviderAdmin, ProviderAdminError, ProviderAdminErrorKind, ProviderUsagePricingInput,
};
use ovload_core::account::{
    AccountCandidate, AccountEligibilityPolicy, AccountErrorReason, AccountHistorySnapshot,
    AccountRuntimeSignals, AccountSelectionContext, AccountSelector, AccountStateChange,
    CredentialRevision, CredentialState, OpaqueProviderData, OutboundProxy, ProviderAccount,
    ProviderAccountId,
};
use ovload_core::concurrency::{CapacityWait, ConcurrencyWaitQueue};
use ovload_core::engine::AttemptContext;
use ovload_core::engine::middleware::MiddlewareHeader;
use ovload_core::engine::middleware::outbound::{
    Request as OutboundRequest, Target as OutboundTarget,
};
use ovload_core::engine::provider::{
    AccountScheduler, Provider, ProviderCallMetadata, ProviderRequest, ProviderStream,
    ScheduledProviderAttempt,
};
use ovload_core::engine::upstream_adapter::{
    UpstreamAccountConnection, UpstreamAdapter, UpstreamAdapterInvocation, UpstreamAdapterSelection,
};
use ovload_core::error::{ProviderError, ProviderErrorKind, RawUpstreamError};
use ovload_core::event::{
    GatewayEvent, ProtocolWireEvent, ProviderEvent, ProviderResponseHeader,
    ProviderResponseObservation, ProviderResponseTimings, ResponseMeta,
};
use ovload_core::live::{DirectRealtimeRequest, LiveGateway, LiveGatewayError, LiveRelay};
use ovload_core::metering::{CalculatedCost, CalculatedCostBreakdown, ModelPriceOverride, Usage};
use ovload_core::operation::{
    GenerateRequest, Operation, OperationKind, ProtocolPayload, ProviderHttpMethod,
    ProviderHttpRequest,
};
use ovload_core::provider_ports::{
    ProviderConcurrencyPool, ProviderCooldown, ProviderLeaseAcquisition, ProviderLeaseGuard,
    ProviderLeaseRequest, ProviderSchedulingLeaseRequest, ProviderStorePorts,
};
use ovload_core::routing::{
    ModelCapabilities, ProviderCatalogGeneration, ProviderKind, ProviderModelCapabilities,
    UpstreamModelId,
};
use ovload_core::upstream::{OpaqueUpstreamValue, UpstreamSendState, UpstreamTransport};
use ovload_protocol::openai::chat::{ChatResponsesStream, NativeGeneration, UpstreamProtocol};
use reqwest::header::{HeaderMap, HeaderName, HeaderValue};
use reqwest::{Client, Url};
use serde::{Deserialize, Serialize};
use serde_json::{Map, Value};
use sha2::{Digest, Sha256};
use tokio::sync::{Mutex, Semaphore, SemaphorePermit};

use crate::XaiInitializeError;
use crate::transport::canonical::{GrokCanonicalDecoder, grok_billing_breakdown_with_override};
use crate::provider::observe_output_timings;
use crate::transport::network::{
    BoundedBody, PublicDnsResolver, build_client_with_optional_custom_ca, collect_bounded,
    elapsed_millis, inference_error_metadata, is_public_ip, normalize_remote_dns_proxy,
    upstream_http_version, upstream_request_id,
};

const XAI_API_PROVIDER_NAME: &str = "xai_api";
const XAI_API_USER_AGENT: &str = "xai-sdk/1.0.0";
const MAX_CACHED_CATALOGS: usize = 2_048;
const MAX_MODELS: usize = 2_048;
const MAX_CACHED_CLIENTS: usize = 1_024;
const CLIENT_CACHE_TTL: Duration = Duration::from_secs(300);
const CATALOG_SLOT_TIMEOUT: Duration = Duration::from_secs(60);

async fn acquire_catalog_slot(capacity: &Semaphore) -> Option<SemaphorePermit<'_>> {
    tokio::time::timeout(CATALOG_SLOT_TIMEOUT, capacity.acquire())
        .await
        .ok()?
        .ok()
}

/// Initialized `xai_api` (API Key) provider bundle.
pub struct XaiApiBundle {
    provider: Arc<XaiApiProvider>,
}

impl XaiApiBundle {
    #[must_use]
    pub fn core_provider(&self) -> Arc<dyn Provider> {
        Arc::clone(&self.provider) as Arc<dyn Provider>
    }

    #[must_use]
    pub fn admin_provider(&self) -> Arc<dyn ProviderAdmin> {
        Arc::clone(&self.provider) as Arc<dyn ProviderAdmin>
    }
}

/// Construct the native `xai_api` provider inside `provider-xai`.
pub fn initialize_xai_api(ports: ProviderStorePorts) -> Result<XaiApiBundle, XaiInitializeError> {
    let kind =
        ProviderKind::new(XAI_API_PROVIDER_NAME).map_err(|_| XaiInitializeError::ProviderKind)?;
    Ok(XaiApiBundle {
        provider: Arc::new(XaiApiProvider {
            kind,
            ports,
            generation: AtomicU64::new(1),
            catalogs: Mutex::new(BTreeMap::new()),
            clients: AccountClients::default(),
            network_capacity: Arc::new(Semaphore::new(128)),
            catalog_capacity: Semaphore::new(4),
            waiting: ConcurrencyWaitQueue::default(),
        }),
    })
}

struct XaiApiProvider {
    kind: ProviderKind,
    ports: ProviderStorePorts,
    generation: AtomicU64,
    catalogs: Mutex<BTreeMap<ProviderAccountId, Catalog>>,
    clients: AccountClients,
    network_capacity: Arc<Semaphore>,
    catalog_capacity: Semaphore,
    waiting: ConcurrencyWaitQueue<ProviderAccountId>,
}

#[derive(Clone)]
struct Catalog {
    revision: CredentialRevision,
    egress: String,
    models: Vec<UpstreamModelId>,
    observed_at: DateTime<Utc>,
    expires_at: Instant,
}

#[derive(Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
struct ApiKeyCredential {
    schema_version: u32,
    api_key: String,
    base_url: String,
    #[serde(default)]
    upstream_protocol: UpstreamProtocol,
}

impl ApiKeyCredential {
    fn decode(fields: &Map<String, Value>) -> Result<Self, ProviderError> {
        let material: Self =
            serde_json::from_value(Value::Object(fields.clone())).map_err(|_| infra_error())?;
        material.validate().map_err(|_| infra_error())?;
        Ok(material)
    }

    fn validate(&self) -> Result<(), ()> {
        if self.schema_version != 1
            || self.api_key.is_empty()
            || self.api_key.len() > 16_384
            || self.api_key.trim() != self.api_key
            || !self.api_key.is_ascii()
            || self.api_key.chars().any(char::is_control)
            || HeaderValue::from_str(&format!("Bearer {}", self.api_key)).is_err()
        {
            return Err(());
        }
        parse_base_url(&self.base_url).map(|_| ())
    }

    fn document(&self) -> Result<ProviderDocument, ProviderAdminError> {
        let fields = serde_json::to_value(self)
            .ok()
            .and_then(|v| v.as_object().cloned())
            .ok_or_else(|| ProviderAdminError::new(ProviderAdminErrorKind::Internal))?;
        Ok(ProviderDocument::new(OpaqueProviderData::new(fields)))
    }
}

fn err(kind: ProviderErrorKind, state: UpstreamSendState) -> ProviderError {
    ProviderError::new(kind, state)
}

fn infra_error() -> ProviderError {
    err(
        ProviderErrorKind::ProviderInfrastructureUnavailable,
        UpstreamSendState::NotSent,
    )
}

fn invalid_req() -> ProviderError {
    err(
        ProviderErrorKind::InvalidRequest,
        UpstreamSendState::NotSent,
    )
    .with_retry_prohibited()
}

fn unsupported_req() -> ProviderError {
    err(ProviderErrorKind::Unsupported, UpstreamSendState::NotSent).with_retry_prohibited()
}

fn denied_req() -> ProviderError {
    err(
        ProviderErrorKind::RequestPolicyDenied,
        UpstreamSendState::NotSent,
    )
    .with_retry_prohibited()
}

fn sha256_hex(bytes: &[u8]) -> String {
    let digest = Sha256::digest(bytes);
    let mut out = String::with_capacity(digest.len() * 2);
    for byte in digest {
        use std::fmt::Write as _;
        let _ = write!(&mut out, "{byte:02x}");
    }
    out
}

fn parse_base_url(raw: &str) -> Result<Url, ()> {
    if raw.len() > 2_048 || raw.trim() != raw || raw.chars().any(char::is_control) {
        return Err(());
    }
    let mut url = Url::parse(raw).map_err(|_| ())?;
    if url.scheme() != "https"
        || !url.username().is_empty()
        || url.password().is_some()
        || url.query().is_some()
        || url.fragment().is_some()
    {
        return Err(());
    }
    let host = url.host_str().ok_or(())?;
    if host.is_empty() || host.eq_ignore_ascii_case("localhost") || host.ends_with(".localhost") {
        return Err(());
    }
    if let Ok(ip) = host.trim_matches(['[', ']']).parse::<IpAddr>()
        && !is_public_ip(ip)
    {
        return Err(());
    }
    ovload_core::upstream::normalize_api_base_path(
        &mut url,
        "/v1",
        &["/responses", "/chat/completions", "/models"],
    );
    Ok(url)
}

fn endpoint_url(credential: &ApiKeyCredential, suffix: &str) -> Result<Url, ProviderError> {
    let base = parse_base_url(&credential.base_url).map_err(|_| invalid_req())?;
    let trimmed = base.as_str().trim_end_matches('/');
    Url::parse(&format!("{trimmed}/{suffix}")).map_err(|_| invalid_req())
}

fn egress_fingerprint(account: &ProviderAccount) -> String {
    account.outbound_proxy().map_or_else(String::new, |proxy| {
        sha256_hex(format!("{}|{}", proxy.ip_family().as_str(), proxy.expose_url()).as_bytes())
    })
}

type ClientKey = (bool, ProviderAccountId, String, u16, String);
type AccountClients = StdMutex<HashMap<ClientKey, (Instant, Instant, Client)>>;

fn build_account_transport(
    pool: &AccountClients,
    account: &ProviderAccount,
    url: &Url,
    websocket: bool,
) -> Result<Client, ProviderError> {
    let host = url.host_str().ok_or_else(invalid_req)?;
    let port = url.port_or_known_default().ok_or_else(invalid_req)?;
    let key = (websocket, account.id().clone(), host.to_owned(), port, egress_fingerprint(account));
    let now = Instant::now();
    let mut clients = pool.lock().map_err(|_| infra_error())?;
    if let Some((expires_at, last_used, client)) = clients.get_mut(&key)
        && *expires_at > now
    {
        *last_used = now;
        return Ok(client.clone());
    }

    let mut builder = Client::builder()
        .use_rustls_tls()
        .no_proxy()
        .https_only(true)
        .redirect(reqwest::redirect::Policy::none())
        .user_agent(XAI_API_USER_AGENT)
        .connect_timeout(Duration::from_secs(10))
        .pool_max_idle_per_host(4)
        .pool_idle_timeout(Duration::from_secs(90))
        .http2_adaptive_window(true)
        .http2_keep_alive_interval(Duration::from_secs(15))
        .http2_keep_alive_timeout(Duration::from_secs(5))
        .http2_keep_alive_while_idle(true)
        .tcp_nodelay(true);
    if let Some(proxy) = account.outbound_proxy() {
        let normalized = normalize_remote_dns_proxy(proxy.expose_url());
        builder = builder.local_address(proxy.ip_family().local_address())
            .proxy(reqwest::Proxy::all(normalized.as_ref()).map_err(|_| infra_error())?);
    } else {
        builder = builder.dns_resolver(Arc::new(PublicDnsResolver));
    }
    if websocket {
        builder = builder.http1_only();
    }

    let client = build_client_with_optional_custom_ca(builder).map_err(|_| infra_error())?;
    clients.retain(|_, (expires_at, _, _)| *expires_at > now);
    if clients.len() >= MAX_CACHED_CLIENTS
        && let Some(oldest) = clients.iter()
            .min_by_key(|(_, (_, last_used, _))| *last_used)
            .map(|(key, _)| key.clone())
    {
        clients.remove(&oldest);
    }
    clients.insert(key, (now + CLIENT_CACHE_TTL, now, client.clone()));
    Ok(client)
}

async fn status_error(response: reqwest::Response, api_key: &str) -> ProviderError {
    use ovload_protocol::http::{
        MAX_RELAY_ERROR_BODY_BYTES, relay_has_hard_quota, relay_retry_after,
        relay_status_may_report_hard_quota,
    };

    let status = response.status();
    let retry_after = relay_retry_after(response.headers());
    let request_id = redacted_request_id(&response, api_key);
    let body = tokio::time::timeout(
        Duration::from_secs(2),
        bounded_body(response, MAX_RELAY_ERROR_BODY_BYTES),
    ).await.ok().and_then(Result::ok);
    let hard_quota = relay_status_may_report_hard_quota(status)
        && body.as_deref().is_some_and(relay_has_hard_quota);
    let mut error = ProviderError::from_relay_http_status(status, hard_quota, retry_after);
    if let Some(request_id) = request_id {
        error = error.with_upstream_request_id(request_id);
    }
    if let Some(body) = body.filter(|body| !body.is_empty()) {
        let raw = redact_error_body(&body, api_key);
        let metadata = inference_error_metadata(raw.as_bytes());
        error = error.with_raw_upstream_error(RawUpstreamError::new(raw));
        if let Some(detail) = metadata.client_visible() {
            error = error.with_client_visible_upstream_error(detail);
        }
        if let Some(code) = metadata.code {
            error = error.with_upstream_code(OpaqueUpstreamValue::new(code));
        }
    }
    error
}

fn redacted_request_id(response: &reqwest::Response, api_key: &str) -> Option<OpaqueUpstreamValue> {
    upstream_request_id(response)
        .map(|id| OpaqueUpstreamValue::new(id.as_str().replace(api_key, "[REDACTED]")))
}

fn redact_error_body(body: &[u8], api_key: &str) -> String {
    fn redact(value: &mut Value, api_key: &str) -> bool {
        match value {
            Value::String(text) if text.contains(api_key) => {
                *text = text.replace(api_key, "[REDACTED]");
                true
            }
            Value::Array(items) => {
                let mut changed = false;
                for item in items {
                    changed |= redact(item, api_key);
                }
                changed
            }
            Value::Object(fields) => {
                let mut changed = false;
                for value in fields.values_mut() {
                    changed |= redact(value, api_key);
                }
                if fields.keys().any(|key| key.contains(api_key)) {
                    *fields = std::mem::take(fields).into_iter().map(|(key, value)| {
                        (key.replace(api_key, "[REDACTED]"), value)
                    }).collect();
                    changed = true;
                }
                changed
            }
            _ => false,
        }
    }

    // Parse first so JSON escape sequences cannot hide an echoed API key.
    if let Ok(mut value) = serde_json::from_slice::<Value>(body)
        && redact(&mut value, api_key)
    {
        return value.to_string();
    }
    String::from_utf8_lossy(body).replace(api_key, "[REDACTED]")
}

async fn bounded_body(response: reqwest::Response, limit: usize) -> Result<Vec<u8>, ProviderError> {
    match collect_bounded(response, limit).await {
        Ok(BoundedBody::Body(body)) => Ok(body),
        Ok(BoundedBody::TooLarge) => Err(protocol_sent()),
        Err(_) => Err(err(ProviderErrorKind::Transport, UpstreamSendState::Sent)),
    }
}

async fn fetch_models(
    clients: &AccountClients,
    account: &ProviderAccount,
    credential: &ApiKeyCredential,
) -> Result<Vec<UpstreamModelId>, ProviderError> {
    let url = endpoint_url(credential, "models")?;
    let response = build_account_transport(clients, account, &url, false)?
        .get(url)
        .bearer_auth(&credential.api_key)
        .header(reqwest::header::ACCEPT, "application/json")
        .send()
        .await
        .map_err(|failure| {
            err(
                ProviderErrorKind::Transport,
                if failure.is_connect() {
                    UpstreamSendState::NotSent
                } else {
                    UpstreamSendState::Ambiguous
                },
            )
        })?;
    if !response.status().is_success() {
        return Err(status_error(response, &credential.api_key).await);
    }
    let body = bounded_body(response, 2 * 1024 * 1024).await?;
    let document: Value = serde_json::from_slice(&body)
        .map_err(|_| err(ProviderErrorKind::Protocol, UpstreamSendState::Sent))?;
    let models = document
        .get("data")
        .and_then(Value::as_array)
        .filter(|list| list.len() <= MAX_MODELS)
        .ok_or_else(|| err(ProviderErrorKind::Protocol, UpstreamSendState::Sent))?;
    let mut ids = BTreeSet::new();
    for item in models {
        let id = item
            .get("id")
            .and_then(Value::as_str)
            .ok_or_else(|| err(ProviderErrorKind::Protocol, UpstreamSendState::Sent))?;
        ids.insert(
            UpstreamModelId::new(id)
                .map_err(|_| err(ProviderErrorKind::Protocol, UpstreamSendState::Sent))?,
        );
    }
    Ok(ids.into_iter().collect())
}

/// Validates and encodes a Responses request for `xai_api`.
/// Explicitly permits `reasoning` history items, `include`, and xAI built-in tools
/// (`web_search`, `x_search`, `code_execution`, `mcp`, `function`).
fn encode_xai_api_request(request: &ProviderRequest) -> Result<Map<String, Value>, ProviderError> {
    let Operation::Generate(generate) = request.operation() else {
        return Err(unsupported_req());
    };
    let payload = generate.protocol_payload();
    let mut body = match payload.protocol() {
        "openai" => payload.body().clone(),
        "claude" => {
            ovload_protocol::claude::to_openai::messages_to_responses_request(payload.body())
                .map_err(|_| invalid_req())?
        }
        _ => return Err(unsupported_req()),
    };
    prepare_xai_responses_body(&mut body, false)?;
    let model = request
        .candidate()
        .upstream_model()
        .ok_or_else(unsupported_req)?;
    body.insert("model".into(), Value::String(model.as_str().to_owned()));
    Ok(body)
}

fn prepare_xai_responses_body(
    body: &mut Map<String, Value>,
    allow_extensions: bool,
) -> Result<(), ProviderError> {
    if body
        .get("model")
        .and_then(Value::as_str)
        .is_none_or(str::is_empty)
    {
        return Err(invalid_req());
    }
    match body.get("input") {
        Some(Value::String(_)) => {}
        Some(Value::Array(items)) if !items.is_empty() && items.len() <= 4_096 => {}
        _ => return Err(invalid_req()),
    }
    if let Some(tools) = body.get("tools") {
        let tools = tools
            .as_array()
            .filter(|list| list.len() <= 256)
            .ok_or_else(invalid_req)?;
        for tool in tools {
            let obj = tool.as_object().ok_or_else(invalid_req)?;
            let kind = obj
                .get("type")
                .and_then(Value::as_str)
                .ok_or_else(invalid_req)?;
            if !allow_extensions
                && !matches!(
                    kind,
                    "function"
                        | "web_search"
                        | "web_search_preview"
                        | "x_search"
                        | "code_execution"
                        | "mcp"
                )
            {
                return Err(unsupported_req());
            }
        }
    }
    let encoded = serde_json::to_vec(body).map_err(|_| invalid_req())?;
    if encoded.len() > 8 * 1024 * 1024 {
        return Err(err(
            ProviderErrorKind::MessageTooBig,
            UpstreamSendState::NotSent,
        ));
    }
    crate::tool_choice::restrict_allowed_tools(body, |ns, name| {
        ns.is_empty().then(|| name.to_owned())
    })
    .map_err(|_| invalid_req())
}

fn evaluate_pricing(
    model: &str,
    usage: &Usage,
    service_tier: Option<&str>,
    pricing: Option<&ModelPriceOverride>,
    policy: ovload_core::metering::BillingSurchargePolicy,
) -> Option<CalculatedCostBreakdown> {
    if usage.image_input_tokens.is_some_and(|v| v > 0)
        || usage.image_output_tokens.is_some_and(|v| v > 0)
    {
        return None;
    }
    grok_billing_breakdown_with_override(
        model,
        usage,
        service_tier,
        pricing,
        policy,
    )
}

impl XaiApiProvider {
    async fn account(&self, id: &ProviderAccountId) -> Result<ProviderAccount, ProviderError> {
        self.ports
            .accounts()
            .get_account(id)
            .await
            .map_err(|_| infra_error())?
            .filter(|account| account.provider() == &self.kind)
            .ok_or_else(|| {
                err(
                    ProviderErrorKind::NoEligibleAccount,
                    UpstreamSendState::NotSent,
                )
            })
    }

    async fn accounts(
        &self,
        account_ids: Option<&[ProviderAccountId]>,
    ) -> Result<Vec<ProviderAccount>, ProviderError> {
        self.ports
            .accounts()
            .list_for_provider(&self.kind, account_ids)
            .await
            .map_err(|_| infra_error())
    }

    async fn catalog(
        &self,
        account: &ProviderAccount,
        refresh: bool,
    ) -> Result<Catalog, ProviderError> {
        if !refresh {
            let cached = self.catalogs.lock().await.get(account.id()).cloned();
            if let Some(cached) = cached.filter(|entry| {
                entry.revision == account.revision()
                    && entry.egress == egress_fingerprint(account)
                    && entry.expires_at > Instant::now()
            }) {
                return Ok(cached);
            }
        }
        let _slot = acquire_catalog_slot(&self.catalog_capacity).await.ok_or_else(|| {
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
            .map_err(|_| infra_error())?;
        let credential = ApiKeyCredential::decode(loaded.credential.expose_to_provider())?;
        let models =
            tokio::time::timeout(Duration::from_secs(30), fetch_models(&self.clients, account, &credential))
                .await
                .map_err(|_| err(ProviderErrorKind::Timeout, UpstreamSendState::NotSent))?;
        let models = match models {
            Ok(models) => models,
            Err(failure) => {
                self.record_failure(account, &failure, false).await;
                return Err(failure);
            }
        };
        let catalog = Catalog {
            revision: account.revision(),
            egress: egress_fingerprint(account),
            models,
            observed_at: Utc::now(),
            expires_at: Instant::now() + Duration::from_secs(300),
        };
        let mut catalogs = self.catalogs.lock().await;
        if catalogs.len() >= MAX_CACHED_CATALOGS && !catalogs.contains_key(account.id()) {
            let now = Instant::now();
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
            .is_none_or(|prev| prev.models != catalog.models);
        catalogs.insert(account.id().clone(), catalog.clone());
        if changed {
            self.generation.fetch_add(1, Ordering::Relaxed);
        }
        Ok(catalog)
    }

    async fn record_failure(
        &self,
        account: &ProviderAccount,
        failure: &ProviderError,
        diagnostic: bool,
    ) {
        if !account.enabled() || failure.send_state() == UpstreamSendState::NotSent {
            return;
        }
        let update = async {
            let default_invalid = is_api_key_rejection(failure);
            let default_cooldown = (!diagnostic).then(|| failure.relay_cooldown()).flatten();
            match account.effective_api_retry_policy().classify_failure(
                failure,
                default_invalid,
                default_cooldown,
            ) {
                ovload_core::account::ApiAccountFailureAction::Ignore => Ok(()),
                ovload_core::account::ApiAccountFailureAction::MarkInvalid => self
                    .write_state(account, CredentialState::Invalid)
                    .await
                    .map(|_| ()),
                ovload_core::account::ApiAccountFailureAction::Cooldown(delay) => {
                    if diagnostic {
                        return Ok(());
                    }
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
                }
            }
        };
        let reason = match tokio::time::timeout(Duration::from_secs(2), update).await {
            Ok(Ok(())) => return,
            Ok(Err(())) => "write_failed",
            Err(_) => "timeout",
        };
        tracing::warn!(
            provider = XAI_API_PROVIDER_NAME,
            account_id = %account.id(),
            credential_revision = account.revision().get(),
            operation = "record_provider_failure_state",
            reason,
            "Provider credential state update failed"
        );
    }

    async fn record_success(&self, account: &ProviderAccount, diagnostic: bool) {
        if diagnostic {
            return;
        }
        let update = async {
            if !self
                .write_state(account, CredentialState::Ready)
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
            provider = XAI_API_PROVIDER_NAME,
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
    ) -> Result<bool, ()> {
        let current = self.account(account.id()).await.map_err(|_| ())?;
        if current.revision() != account.revision() || !current.enabled() {
            return Ok(false);
        }
        if state == CredentialState::Ready
            && !matches!(
                current.credential_state(),
                CredentialState::Unknown | CredentialState::Ready
            )
        {
            return Ok(false);
        }
        if current.credential_state() != state {
            self.ports
                .accounts()
                .apply_state_change(AccountStateChange {
                    account_id: current.id().clone(),
                    expected_revision: current.revision(),
                    expected_state: (state == CredentialState::Ready)
                        .then_some(current.credential_state()),
                    credential_state: state,
                    observed_at: SystemTime::now(),
                    error_reason: (state == CredentialState::Invalid)
                        .then_some(AccountErrorReason::CredentialInvalid),
                    message: None,
                })
                .await
                .map_err(|_| ())?;
        }
        Ok(true)
    }
}

fn is_api_key_rejection(failure: &ProviderError) -> bool {
    failure.kind() == ProviderErrorKind::Unauthorized
        || crate::provider::is_account_permission_denial(failure)
}

struct SelectedAccount {
    account: ProviderAccount,
    credential: ApiKeyCredential,
    _guard: Box<dyn ProviderLeaseGuard>,
}

struct XaiApiScheduler {
    provider: Arc<XaiApiProvider>,
}

enum NativeApiRequest {
    Generate(Map<String, Value>, Option<bool>),
    Audio(ProviderHttpRequest),
}

fn xai_audio_path(request: &ProviderHttpRequest) -> Result<String, ProviderError> {
    use ProviderHttpMethod::{Delete, Get, Patch, Post};
    if !request.is_audio() {
        return Err(unsupported_req());
    }
    let method = request.method();
    match (request.endpoint(), method) {
        ("xai-tts" | "audio-speech", Post) => Ok("tts".to_owned()),
        ("xai-stt" | "audio-transcriptions", Post) => Ok("stt".to_owned()),
        ("xai-custom-voices", _) => {
            let context = request.payload().context();
            let voice = context.get("voice_id").and_then(Value::as_str);
            let reference_audio = context
                .get("reference_audio")
                .and_then(Value::as_bool)
                .unwrap_or(false);
            match (voice, reference_audio, method) {
                (None, false, Get | Post) => Ok("custom-voices".to_owned()),
                (Some(id), false, Get | Patch | Delete) if valid_voice_id(id) => {
                    Ok(format!("custom-voices/{id}"))
                }
                (Some(id), true, Get) if valid_voice_id(id) => {
                    Ok(format!("custom-voices/{id}/audio"))
                }
                _ => Err(invalid_req()),
            }
        }
        _ => Err(unsupported_req()),
    }
}

fn valid_voice_id(id: &str) -> bool {
    !id.is_empty()
        && id.len() <= 128
        && id
            .bytes()
            .all(|byte| byte.is_ascii_alphanumeric() || b"_-".contains(&byte))
}

fn uses_custom_voice(operation: &Operation) -> bool {
    let Operation::ProviderHttp(request) = operation else {
        return false;
    };
    match request.endpoint() {
        "xai-custom-voices" => true,
        "xai-tts" | "audio-speech" => {
            #[derive(Deserialize)]
            struct Voice {
                voice_id: String,
            }
            serde_json::from_slice::<Voice>(request.payload().body()).is_ok_and(|voice| {
                !matches!(
                    voice.voice_id.to_ascii_lowercase().as_str(),
                    "ara" | "eve" | "leo" | "rex" | "sal"
                )
            })
        }
        _ => false,
    }
}

#[async_trait]
impl AccountScheduler for XaiApiScheduler {
    async fn schedule(
        self: Arc<Self>,
        request: ProviderRequest,
        context: AttemptContext,
    ) -> Result<ScheduledProviderAttempt, ProviderError> {
        if request.candidate().provider() != &self.provider.kind {
            return Err(denied_req());
        }
        let model = request.candidate().upstream_model().cloned();
        let generate = matches!(request.operation(), Operation::Generate(_));
        match request.operation() {
            Operation::Generate(generate) => {
                let model = model.as_ref().ok_or_else(denied_req)?;
                let payload = generate.protocol_payload();
                if payload.http_source("openai").is_none()
                    && payload.http_source("chat_completions").is_none()
                    && matches!(
                        context.upstream_adapter(&self.provider.kind, model)?,
                        UpstreamAdapterSelection::Native
                    )
                {
                    encode_xai_api_request(&request)?;
                }
            }
            Operation::ProviderHttp(http) => {
                xai_audio_path(http)?;
            }
            _ => return Err(unsupported_req()),
        }
        let selected = tokio::select! {
            biased;
            _ = context.cancellation().cancelled() => return Err(err(ProviderErrorKind::Cancelled, UpstreamSendState::NotSent)),
            _ = context.deadline().wait() => return Err(err(ProviderErrorKind::Timeout, UpstreamSendState::NotSent)),
            selected = self.select(&request, &context, model.as_ref()) => selected?,
        };
        let account_id = selected.account.id().clone();
        let adapter = if generate {
            context.upstream_adapter_for_account(
                &self.provider.kind,
                model.as_ref().ok_or_else(denied_req)?,
                &account_id,
            )?
        } else {
            None
        };
        let selected = Arc::new(selected);
        let provider = Arc::clone(&self.provider);
        let kind = provider.kind.clone();
        let operation = request.operation().clone();
        let candidate = request.candidate().clone();
        let requirements = operation.capability_requirements();
        let terminal_context = context.clone();
        let middleware_model = model.as_ref().map(|model| model.as_str().to_owned());
        Ok(ScheduledProviderAttempt::new(
            kind.clone(),
            account_id.clone(),
            Box::pin(async move {
                context
                    .execute_middleware(
                        operation,
                        kind,
                        middleware_model,
                        account_id,
                        Box::new(move |operation, headers| {
                            Box::pin(async move {
                                if operation.capability_requirements() != requirements {
                                    return Err(denied_req());
                                }
                                if let Some(adapter) = adapter {
                                    return run_managed_adapter(
                                        provider,
                                        selected,
                                        model.ok_or_else(denied_req)?,
                                        terminal_context,
                                        operation,
                                        headers,
                                        adapter,
                                    ).await;
                                }
                                let request = ProviderRequest::new(operation, candidate);
                                let native = match request.operation() {
                                    Operation::Generate(generate) => {
                                        let protocol = selected.credential.upstream_protocol;
                                        let source = match protocol {
                                            UpstreamProtocol::Responses => "openai",
                                            UpstreamProtocol::ChatCompletions => "chat_completions",
                                        };
                                        if let Some(body) =
                                            generate.protocol_payload().http_source(source)
                                        {
                                            let mut body = body.clone();
                                            let model = model.as_ref().ok_or_else(denied_req)?;
                                            if protocol == UpstreamProtocol::Responses {
                                                prepare_xai_responses_body(&mut body, true)?;
                                            }
                                            let streaming =
                                                protocol.prepare_native(&mut body, model.as_str());
                                            NativeApiRequest::Generate(body, Some(streaming))
                                        } else {
                                            NativeApiRequest::Generate(
                                                encode_xai_api_request(&request)?,
                                                None,
                                            )
                                        }
                                    }
                                    Operation::ProviderHttp(http) if !generate => {
                                        NativeApiRequest::Audio(http.clone())
                                    }
                                    _ => return Err(denied_req()),
                                };
                                let stream = run_native_stream(
                                    provider,
                                    selected,
                                    model,
                                    terminal_context,
                                    native,
                                    headers,
                                )?;
                                let Operation::Generate(generate) = request.operation() else {
                                    return Ok(stream);
                                };
                                let payload = generate.protocol_payload();
                                Ok(if payload.protocol() == "claude" {
                                    stream.with_json_wire_projection(
                                        "openai",
                                        "claude",
                                        ovload_protocol::claude::to_openai::responses_projector(
                                            payload.body(),
                                        ),
                                    )
                                } else {
                                    stream
                                })
                            })
                        }),
                    )
                    .await
            }),
        ))
    }
}

impl XaiApiScheduler {
    async fn select(
        &self,
        request: &ProviderRequest,
        context: &AttemptContext,
        model: Option<&UpstreamModelId>,
    ) -> Result<SelectedAccount, ProviderError> {
        let policy = context.account_selection_policy().queue_policy();
        let mut waiting = CapacityWait::new(
            &self.provider.waiting,
            policy,
            context.deadline().at(),
            context.concurrency_wait_budget(),
        );
        let account_ids = match context.required_account() {
            Some(account) => vec![account.clone()],
            None => {
                let scope = request.candidate().account_scope();
                scope.account_ids_for_provider(&self.provider.kind)
                    .filter(|id| model.is_none_or(|model| scope.allows_model(id, model.as_str())))
                    .cloned()
                    .collect()
            }
        };
        let pin_custom_voice = context.required_account().is_none()
            && uses_custom_voice(request.operation());
        let preferred = if pin_custom_voice {
            None
        } else {
            context.preferred_cache_account(request.operation(), account_ids.iter())
        };
        let mut affinity_wait = context
            .account_selection_policy()
            .preferred_account_wait(context.deadline());
        let mut voice_owner = None;
        'refresh: loop {
            let mut accounts = Vec::new();
            for account in self.provider.accounts(Some(&account_ids)).await? {
                if context
                    .required_account()
                    .is_some_and(|req_id| req_id != account.id())
                    || (!context.is_diagnostic_required_account()
                        && !request.candidate().account_scope().allows(account.id()))
                    || model.is_some_and(|model| {
                        (!context.is_diagnostic_required_account()
                            && !request
                                .candidate()
                                .account_scope()
                                .allows_model(account.id(), model.as_str()))
                            || !account.model_access().allows(model.as_str())
                    })
                {
                    continue;
                }
                accounts.push(account);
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
                .map_err(|_| infra_error())?;
            let mut candidates = Vec::with_capacity(accounts.len());
            for account in accounts {
                let cooldown = self
                    .provider
                    .ports
                    .cooldowns()
                    .read(account.id())
                    .await
                    .map_err(|_| infra_error())?
                    .filter(|c| c.credential_revision() == account.revision())
                    .map(|c| c.scheduling_state());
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
            if let Some(owner) = &voice_owner {
                candidates.retain(|candidate| candidate.account.id() == owner);
            }
            loop {
                let mut selection = match context
                    .select_account(
                        &self.provider.kind,
                        model.map(UpstreamModelId::as_str),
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
                        return Err(infra_error());
                    }
                    Err(_) => return Err(denied_req()),
                };
                if pin_custom_voice && voice_owner.is_none() {
                    let policy_choice = selection.filter(|choice| choice.is_policy_choice());
                    voice_owner = policy_choice
                        .map(|choice| choice.candidate().account.id().clone())
                        .or_else(|| first_custom_voice_account(&candidates, &selection_context));
                    if let Some(owner) = &voice_owner {
                        // Keep the chosen team across lease waits and retries.
                        selection_context.excluded_accounts.extend(
                            candidates
                                .iter()
                                .map(|candidate| candidate.account.id())
                                .filter(|id| *id != owner)
                                .cloned(),
                        );
                        selection = policy_choice
                            .or_else(|| AccountSelector.select(&candidates, &selection_context));
                    }
                }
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
                    .map_err(|_| infra_error())?
                {
                    ProviderLeaseAcquisition::Busy { .. } => {
                        selection_context.busy_accounts.insert(account.id().clone());
                    }
                    ProviderLeaseAcquisition::Acquired(guard) => {
                        let loaded = self
                            .provider
                            .ports
                            .accounts()
                            .load_credential(account.id(), account.revision())
                            .await
                            .map_err(|_| infra_error())?;
                        let credential =
                            ApiKeyCredential::decode(loaded.credential.expose_to_provider())?;
                        return Ok(SelectedAccount {
                            account: loaded.account,
                            credential,
                            _guard: guard,
                        });
                    }
                }
            }
        }
    }
}

fn first_custom_voice_account(
    candidates: &[AccountCandidate],
    context: &AccountSelectionContext,
) -> Option<ProviderAccountId> {
    candidates
        .iter()
        .filter(|candidate| {
            AccountSelector
                .select(std::slice::from_ref(*candidate), context)
                .is_some()
        })
        .map(|candidate| candidate.account.id())
        .min()
        .cloned()
        .or_else(|| AccountSelector.wait_candidates(candidates, context).into_iter().min())
}

fn run_native_stream(
    provider: Arc<XaiApiProvider>,
    selected: Arc<SelectedAccount>,
    model: Option<UpstreamModelId>,
    context: AttemptContext,
    request: NativeApiRequest,
    headers: Vec<MiddlewareHeader>,
) -> Result<ProviderStream, ProviderError> {
    let transport = UpstreamTransport::new("http")
        .map_err(|_| err(ProviderErrorKind::Protocol, UpstreamSendState::NotSent))?;
    let metadata = match model.clone() {
        Some(model) => ProviderCallMetadata::new(
            provider.kind.clone(),
            model,
            selected.account.id().clone(),
            transport,
        ),
        None => ProviderCallMetadata::for_provider_endpoint(
            provider.kind.clone(),
            selected.account.id().clone(),
            transport,
        ),
    }
    .with_account_snapshot(Some(AccountHistorySnapshot::from_account(
        &selected.account,
    )));
    let lease = Arc::clone(&selected);
    let diagnostic = context.is_diagnostic_required_account();
    let feedback = (!diagnostic).then(|| provider.ports.account_feedback());
    let protocol = selected.credential.upstream_protocol;
    let native_stream = match &request {
        NativeApiRequest::Generate(_, stream) => *stream,
        NativeApiRequest::Audio(_) => None,
    };
    let events = async_stream::try_stream! {
        let _capacity = provider.network_capacity.clone().try_acquire_owned().map_err(|_| {
            err(ProviderErrorKind::AccountCapacityUnavailable, UpstreamSendState::NotSent)
        })?;
        let audio = matches!(&request, NativeApiRequest::Audio(_));
        let mut native_generation = native_stream.map(|_| NativeGeneration::new(protocol));
        let mut chat_stream = (!audio && native_stream.is_none() && protocol == UpstreamProtocol::ChatCompletions)
            .then(ChatResponsesStream::default);
        let mut outgoing_headers = HeaderMap::new();
        outgoing_headers.insert(reqwest::header::USER_AGENT, HeaderValue::from_static(XAI_API_USER_AGENT));
        outgoing_headers.insert(reqwest::header::ACCEPT, HeaderValue::from_static(if native_stream == Some(false) {
            "application/json"
        } else {
            "text/event-stream"
        }));
        outgoing_headers.insert(reqwest::header::CONTENT_TYPE, HeaderValue::from_static("application/json"));
        let mut auth = HeaderValue::from_str(&format!("Bearer {}", selected.credential.api_key))
            .map_err(|_| invalid_req())?;
        auth.set_sensitive(true);
        outgoing_headers.insert(reqwest::header::AUTHORIZATION, auth);
        for header in &headers {
            let name = HeaderName::from_bytes(header.name().as_bytes()).map_err(|_| invalid_req())?;
            let value = HeaderValue::from_bytes(header.value()).map_err(|_| invalid_req())?;
            outgoing_headers.insert(name, value);
        }
        let (endpoint, method, bytes, requested_service_tier, decoder) = match request {
            NativeApiRequest::Generate(body, _) => {
                let model = model.as_ref().ok_or_else(denied_req)?.as_str();
                let decoder = GrokCanonicalDecoder::for_responses_body(model, &body)
                    .with_pricing(context.model_pricing(&provider.kind, model).cloned())
                    .with_billing_policy(&context);
                let tier = body.get("service_tier").and_then(Value::as_str).map(str::to_owned);
                let body = if native_stream.is_some() {
                    Value::Object(body)
                } else {
                    protocol.encode_generation(body).map_err(|_| invalid_req())?
                };
                let bytes = serde_json::to_vec(&body).map(Bytes::from).map_err(|_| invalid_req())?;
                if native_stream.is_some() && bytes.len() > 8 * 1024 * 1024 {
                    Err(err(ProviderErrorKind::MessageTooBig, UpstreamSendState::NotSent))?;
                }
                (endpoint_url(&selected.credential, protocol.endpoint())?, reqwest::Method::POST, bytes, tier, Some(decoder))
            }
            NativeApiRequest::Audio(http) => {
                let mut endpoint = endpoint_url(&selected.credential, &xai_audio_path(&http)?)?;
                endpoint.set_query(http.query());
                outgoing_headers.insert(reqwest::header::ACCEPT, HeaderValue::from_static("*/*"));
                outgoing_headers.remove(reqwest::header::CONTENT_TYPE);
                if let Some(content_type) = http.headers().iter().find(|header| header.name() == "content-type") {
                    outgoing_headers.insert(reqwest::header::CONTENT_TYPE,
                        HeaderValue::from_bytes(content_type.value()).map_err(|_| invalid_req())?);
                }
                let method = reqwest::Method::from_bytes(http.method().as_str().as_bytes()).map_err(|_| invalid_req())?;
                (endpoint, method, http.payload().body().clone(), None, None)
            }
        };
        let mut prepared = OutboundRequest {
            target: OutboundTarget::Http {
                method,
                uri: endpoint.as_str().parse().map_err(|_| invalid_req())?,
            },
            headers: outgoing_headers
                .iter()
                .map(|(n, v)| MiddlewareHeader::new(n.as_str(), Bytes::copy_from_slice(v.as_bytes())))
                .collect(),
            body: bytes,
        };
        if let Some(pipeline) = context.outbound_middleware(
            provider.kind.clone(),
            model.as_ref().map(|model| model.as_str().to_owned()),
            selected.account.id().clone(),
        ) {
            prepared = pipeline.prepare(prepared).await?;
        }
        let final_headers = prepared.header_map()?;
        let OutboundTarget::Http { method, uri } = prepared.target else {
            Err(invalid_req())?;
            unreachable!();
        };
        let url = Url::parse(&uri.to_string()).map_err(|_| invalid_req())?;
        if url.origin() != endpoint.origin() {
            Err(denied_req())?;
        }
        let client = build_account_transport(&provider.clients, &selected.account, &url, false)?;
        let mut req = reqwest::Request::new(method, url);
        *req.headers_mut() = final_headers;
        *req.body_mut() = Some(prepared.body.into());
        context.revalidate_model_key().await?;
        if context.cancellation().is_cancelled() {
            Err(err(ProviderErrorKind::Cancelled, UpstreamSendState::NotSent))?;
        }
        let response = tokio::select! {
            biased;
            _ = context.cancellation().cancelled() => Err(err(ProviderErrorKind::Cancelled, UpstreamSendState::Ambiguous)),
            _ = context.deadline().wait() => Err(err(ProviderErrorKind::Timeout, UpstreamSendState::Ambiguous)),
            resp = client.execute(req) => resp.map_err(|f| err(
                if f.is_timeout() { ProviderErrorKind::Timeout } else { ProviderErrorKind::Transport },
                if f.is_connect() { UpstreamSendState::NotSent } else { UpstreamSendState::Ambiguous },
            )),
        }?;
        let mut observation = build_xai_api_observation(
            &response,
            &selected.credential.api_key,
            elapsed_millis(context.timing_started_at().elapsed()),
            requested_service_tier.as_deref(),
        )?;
        if audio {
            observation = observation.with_client_headers(
                [reqwest::header::CONTENT_TYPE, reqwest::header::CONTENT_DISPOSITION]
                    .into_iter()
                    .filter_map(|name| {
                        let value = response.headers().get(&name)?;
                        Some(ProviderResponseHeader::new(
                            name.as_str(), Bytes::copy_from_slice(value.as_bytes()),
                        ))
                    })
                    .collect(),
            );
        }
        yield ProviderEvent::observation(observation.clone());
        if !response.status().is_success() {
            let failure = selected
                .account
                .effective_api_retry_policy()
                .apply_retry_intent(status_error(response, &selected.credential.api_key).await);
            provider.record_failure(&selected.account, &failure, diagnostic).await;
            Err(failure)?;
            return;
        }
        if audio {
            let bytes = Bytes::from(tokio::select! {
                biased;
                _ = context.cancellation().cancelled() => Err(err(ProviderErrorKind::Cancelled, UpstreamSendState::Sent)),
                _ = context.deadline().wait() => Err(err(ProviderErrorKind::Timeout, UpstreamSendState::Sent)),
                bytes = bounded_body(response, 32 * 1024 * 1024) => bytes,
            }?);
            let meta = ResponseMeta::for_provider_endpoint(context.request_id().as_str());
            yield ProviderEvent::canonical(GatewayEvent::Started(meta.clone()));
            if bytes.is_empty() {
                yield ProviderEvent::wire(ProtocolWireEvent::raw_http_body("audio", bytes)
                    .map_err(|_| err(ProviderErrorKind::Protocol, UpstreamSendState::Sent))?);
            } else {
                for start in (0..bytes.len()).step_by(64 * 1024) {
                    let chunk = bytes.slice(start..(start + 64 * 1024).min(bytes.len()));
                    yield ProviderEvent::wire(ProtocolWireEvent::raw_http_body("audio", chunk)
                        .map_err(|_| err(ProviderErrorKind::Protocol, UpstreamSendState::Sent))?);
                }
            }
            provider.record_success(&selected.account, diagnostic).await;
            yield ProviderEvent::canonical(GatewayEvent::Completed(meta));
            return;
        }
        let mut decoder = decoder.ok_or_else(denied_req)?;
        if native_stream == Some(false) && let Some(mut native) = native_generation {
            let bytes = tokio::select! {
                biased;
                _ = context.cancellation().cancelled() => Err(err(ProviderErrorKind::Cancelled, UpstreamSendState::Sent)),
                _ = context.deadline().wait() => Err(err(ProviderErrorKind::Timeout, UpstreamSendState::Sent)),
                bytes = bounded_body(response, 64 * 1024 * 1024) => bytes,
            }?;
            let body = Bytes::from(bytes);
            let facts = decoder.observe_native(native.observe_json(&body).map_err(|_| protocol_sent())?)?;
            let wire = ProtocolWireEvent::raw_json(protocol.wire_protocol(), body).map_err(|_| protocol_sent())?;
            let event = ProviderEvent::canonical_with_wire(facts, wire);
            if observe_xai_api_response(&mut observation, std::slice::from_ref(&event), decoder.response_service_tier(), context.timing_started_at()) {
                yield ProviderEvent::observation(observation.clone());
            }
            provider.record_success(&selected.account, diagnostic).await;
            yield event;
            return;
        }
        let mut native_completed = false;
        let mut stream = response.bytes_stream();
        loop {
            let next = tokio::select! {
                biased;
                _ = context.cancellation().cancelled() => Err(err(ProviderErrorKind::Cancelled, UpstreamSendState::Sent)),
                _ = context.deadline().wait() => Err(err(ProviderErrorKind::Timeout, UpstreamSendState::Sent)),
                next = tokio::time::timeout(Duration::from_secs(300), stream.next()) => {
                    next.map_err(|_| err(ProviderErrorKind::Timeout, UpstreamSendState::Sent))
                }
            }?;
            let chunk = next.transpose().map_err(|_| err(ProviderErrorKind::Transport, UpstreamSendState::Sent))?;
            if let Some(native) = native_generation.as_mut() {
                let mut native_failure = None;
                for frame in native.frames(chunk.as_deref()).map_err(|_| protocol_sent())? {
                    let observed = native.observe_sse(&frame);
                    let wire_failure = observed.iter().any(|(kind, _)| matches!(kind.as_str(), "response.failed" | "error"));
                    let (raw, _) = frame.into_parts();
                    let wire = ProtocolWireEvent::raw_sse(protocol.wire_protocol(), Bytes::from(raw))
                        .map_err(|_| protocol_sent())?;
                    if native_failure.is_some() {
                        yield ProviderEvent::wire(wire);
                        continue;
                    }
                    let facts = match decoder.observe_native(observed) {
                        Ok(facts) => facts,
                        Err(failure) if wire_failure => {
                            native_failure = Some(failure);
                            yield ProviderEvent::wire(wire);
                            continue;
                        }
                        Err(failure) => Err(failure)?,
                    };
                    native_completed |= facts.iter().any(|fact| matches!(fact, GatewayEvent::Completed(_)));
                    let event = ProviderEvent::canonical_with_wire(facts, wire);
                    if observe_xai_api_response(&mut observation, std::slice::from_ref(&event), decoder.response_service_tier(), context.timing_started_at()) {
                        yield ProviderEvent::observation(observation.clone());
                    }
                    yield event;
                }
                if let Some(failure) = native_failure {
                    provider.record_failure(&selected.account, &failure, diagnostic).await;
                    Err(failure)?;
                }
                if chunk.is_none() {
                    if let Some(terminal) = native.finish() {
                        let facts = decoder.observe_native([terminal])?;
                        native_completed |= facts.iter().any(|fact| matches!(fact, GatewayEvent::Completed(_)));
                        let mut facts = facts.into_iter();
                        if let Some(first) = facts.next() {
                            let event = facts.fold(ProviderEvent::canonical(first), ProviderEvent::with_fact);
                            if observe_xai_api_response(&mut observation, std::slice::from_ref(&event), decoder.response_service_tier(), context.timing_started_at()) {
                                yield ProviderEvent::observation(observation.clone());
                            }
                            yield event;
                        }
                    }
                    if !native_completed {
                        Err(protocol_sent())?;
                    }
                    provider.record_success(&selected.account, diagnostic).await;
                    break;
                }
                continue;
            }
            let projected = if let Some(chat_stream) = &mut chat_stream {
                let frames = chat_stream.convert(chunk.as_deref())
                    .map_err(|_| err(ProviderErrorKind::Protocol, UpstreamSendState::Sent))?;
                decoder.push(&frames)
            } else if let Some(chunk) = chunk {
                decoder.push(&chunk)
            } else {
                decoder.finish()
            };
            let projected = match projected {
                Ok(events) => events,
                Err(failure) => {
                    provider.record_failure(&selected.account, &failure, diagnostic).await;
                    Err(failure)?
                }
            };
            if observe_xai_api_response(&mut observation, &projected, decoder.response_service_tier(), context.timing_started_at()) {
                yield ProviderEvent::observation(observation.clone());
            }
            for event in projected {
                yield event;
            }
            if decoder.is_completed() {
                provider
                    .record_success(&selected.account, diagnostic)
                    .await;
                break;
            }
        }
    };
    let stream = ProviderStream::new(metadata, events, lease);
    let stream = match feedback {
        Some(feedback) => stream.with_account_feedback(feedback),
        None => stream,
    };
    Ok(if native_stream.is_some() {
        stream.with_native_wire_protocol(protocol.wire_protocol())
    } else {
        stream
    })
}

fn protocol_sent() -> ProviderError {
    err(ProviderErrorKind::Protocol, UpstreamSendState::Sent)
}

fn build_xai_api_observation(
    response: &reqwest::Response,
    api_key: &str,
    headers_ms: u64,
    service_tier: Option<&str>,
) -> Result<ProviderResponseObservation, ProviderError> {
    let transport = UpstreamTransport::new("http")
        .map_err(|_| err(ProviderErrorKind::Protocol, UpstreamSendState::Sent))?;
    let version = upstream_http_version(response.version());
    let mut observation = ProviderResponseObservation::new(transport)
        .with_status_code(response.status().as_u16())
        .with_http_version(version)
        .with_timings(ProviderResponseTimings {
            headers_ms: Some(headers_ms),
            ..ProviderResponseTimings::default()
        });
    if let Some(request_id) = redacted_request_id(response, api_key) {
        observation = observation.with_request_id(request_id);
    }
    if let Some(tier) = service_tier {
        observation = observation.with_service_tier_if_valid(tier.to_owned());
    }
    Ok(observation)
}

fn observe_xai_api_response(
    observation: &mut ProviderResponseObservation,
    events: &[ProviderEvent],
    service_tier: Option<&str>,
    started_at: Instant,
) -> bool {
    let tier_changed = service_tier.is_some() && service_tier != observation.service_tier();
    if let Some(tier) = service_tier.filter(|_| tier_changed) {
        *observation = observation.clone().with_service_tier_if_valid(tier);
    }
    observe_output_timings(observation, events, started_at) || tier_changed
}

struct ManagedConnection {
    provider: Arc<XaiApiProvider>,
    selected: Arc<SelectedAccount>,
    context: AttemptContext,
    model: UpstreamModelId,
    requested_service_tier: Option<String>,
}

impl UpstreamAccountConnection for ManagedConnection {
    fn account_id(&self) -> &ProviderAccountId {
        self.selected.account.id()
    }
    fn credential_revision(&self) -> CredentialRevision {
        self.selected.account.revision()
    }
    fn authentication_kind(&self) -> &str {
        self.selected.account.authentication_kind()
    }
    fn outbound_proxy(&self) -> Option<&OutboundProxy> {
        self.selected.account.outbound_proxy()
    }
    fn authorization(&self) -> Result<Vec<MiddlewareHeader>, ProviderError> {
        Ok(vec![MiddlewareHeader::new(
            "authorization",
            Bytes::from(format!("Bearer {}", self.selected.credential.api_key)),
        )])
    }
    fn calculate_cost(&self, service_tier: Option<&str>, usage: &Usage) -> Option<CalculatedCost> {
        evaluate_pricing(
            self.model.as_str(),
            usage,
            service_tier.or(self.requested_service_tier.as_deref()),
            self.context
                .model_pricing(&self.provider.kind, self.model.as_str()),
            ovload_core::metering::BillingSurchargePolicy::for_attempt(&self.context),
        )
        .map(|b| b.calculated_cost())
    }
    fn record_failure(&self, failure: ProviderError) -> BoxFuture<'_, ProviderError> {
        Box::pin(async move {
            let failure = self
                .selected
                .account
                .effective_api_retry_policy()
                .apply_retry_intent(failure);
            self.provider
                .record_failure(
                    &self.selected.account,
                    &failure,
                    self.context.is_diagnostic_required_account(),
                )
                .await;
            failure
        })
    }
}

async fn run_managed_adapter(
    provider: Arc<XaiApiProvider>,
    selected: Arc<SelectedAccount>,
    model: UpstreamModelId,
    context: AttemptContext,
    operation: Operation,
    headers: Vec<MiddlewareHeader>,
    adapter: Arc<dyn UpstreamAdapter>,
) -> Result<ProviderStream, ProviderError> {
    if !adapter.supports_authentication(selected.account.authentication_kind()) {
        return Err(unsupported_req());
    }
    let metadata = ProviderCallMetadata::new(
        provider.kind.clone(),
        model.clone(),
        selected.account.id().clone(),
        UpstreamTransport::new(adapter.transport())
            .map_err(|_| err(ProviderErrorKind::Protocol, UpstreamSendState::NotSent))?,
    )
    .with_account_snapshot(Some(AccountHistorySnapshot::from_account(
        &selected.account,
    )));
    let requested_service_tier = match &operation {
        Operation::Generate(generate) => generate
            .protocol_payload()
            .body()
            .get("service_tier")
            .and_then(Value::as_str)
            .map(str::to_owned),
        _ => None,
    };
    let connection = Arc::new(ManagedConnection {
        provider: Arc::clone(&provider),
        selected: Arc::clone(&selected),
        context: context.clone(),
        model,
        requested_service_tier,
    });
    context.revalidate_model_key().await?;
    let mut upstream = adapter.execute(UpstreamAdapterInvocation {
        operation,
        headers,
        context: context.clone(),
        metadata: metadata.clone(),
        account: connection,
    });
    let diagnostic = context.is_diagnostic_required_account();
    let feedback = (!diagnostic).then(|| provider.ports.account_feedback());
    let lease = Arc::clone(&selected);
    let events = async_stream::try_stream! {
        loop {
            let next = tokio::select! {
                biased;
                _ = context.cancellation().cancelled() => Err(err(ProviderErrorKind::Cancelled, UpstreamSendState::Ambiguous)),
                _ = context.deadline().wait() => Err(err(ProviderErrorKind::Timeout, UpstreamSendState::Ambiguous)),
                next = upstream.next() => Ok(next),
            }?;
            let Some(event) = next else { break; };
            let event = event?;
            let completed = event
                .canonical_facts()
                .iter()
                .any(|f| matches!(f, GatewayEvent::Completed(_)));
            if completed {
                provider
                    .record_success(&selected.account, diagnostic)
                    .await;
            }
            yield event;
            if completed {
                break;
            }
        }
    };
    let stream = ProviderStream::new(metadata, events, lease);
    Ok(match feedback {
        Some(feedback) => stream.with_account_feedback(feedback),
        None => stream,
    })
}

impl LiveGateway for XaiApiProvider {
    fn direct_realtime_models(&self) -> &'static [&'static str] {
        &["grok-voice"]
    }

    fn open_realtime<'a>(
        &'a self,
        request: DirectRealtimeRequest<'a>,
    ) -> BoxFuture<'a, Result<LiveRelay, LiveGatewayError>> {
        Box::pin(async move {
            let (loaded, lease) =
                ovload_realtime::select_account(&self.ports, &self.kind, &request, "grok-voice")
                    .await?;
            let credential = ApiKeyCredential::decode(loaded.credential.expose_to_provider())
                .map_err(|_| ovload_realtime::credential_unavailable())?;
            let base = parse_base_url(&credential.base_url)
                .map_err(|_| ovload_realtime::credential_unavailable())?;
            let url = ovload_realtime::websocket_url(base.clone(), None, &request.query)?;
            let client = build_account_transport(&self.clients, &loaded.account, &base, true)
                .map_err(|_| ovload_realtime::credential_unavailable())?;

            ovload_realtime::connect(client, url, &credential.api_key, None, request, lease).await
        })
    }
}

async fn collect_available_catalogs(
    catalogs: impl futures::Stream<Item = (ProviderAccountId, Result<Catalog, ProviderError>)>,
    realtime_models: &[&str],
) -> Result<BTreeMap<UpstreamModelId, BTreeSet<ProviderAccountId>>, ProviderError> {
    let mut models = BTreeMap::<_, BTreeSet<_>>::new();
    let mut had_success = false;
    let mut first_error = None;
    futures::pin_mut!(catalogs);
    while let Some((account, result)) = catalogs.next().await {
        match result {
            Ok(catalog) => {
                had_success = true;
                for model in catalog.models {
                    if !realtime_models.contains(&model.as_str()) {
                        models.entry(model).or_default().insert(account.clone());
                    }
                }
            }
            Err(error) => {
                tracing::warn!(provider = XAI_API_PROVIDER_NAME, account_id = %account,
                    kind = ?error.kind(), "Skipping failed xAI API account catalog");
                first_error.get_or_insert(error);
            }
        }
    }
    if !had_success && let Some(error) = first_error {
        return Err(error);
    }
    Ok(models)
}

#[async_trait]
impl Provider for XaiApiProvider {
    fn realtime_gateway(self: Arc<Self>) -> Option<Arc<dyn LiveGateway>> {
        Some(self)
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
    fn request_observation(
        &self,
        operation: &Operation,
        _client_api_key_id: &ovload_core::policy::ClientApiKeyId,
    ) -> ovload_core::engine::provider::ProviderRequestObservation {
        crate::provider::observe_xai_request(operation)
    }
    async fn query_model_capabilities(
        &self,
    ) -> Result<Vec<ProviderModelCapabilities>, ProviderError> {
        let accounts = self
            .accounts(None)
            .await?
            .into_iter()
            .filter(|account| {
                account.enabled()
                    && matches!(
                        account.credential_state(),
                        CredentialState::Unknown | CredentialState::Ready
                    )
            })
            .collect::<Vec<_>>();
        let catalogs = futures::stream::iter(accounts).map(|account| async move {
            let result = self.catalog(&account, false).await;
            (account.id().clone(), result)
        }).buffer_unordered(4);
        let models = collect_available_catalogs(catalogs, self.direct_realtime_models()).await?;
        Ok(models
            .into_iter()
            .map(|(model, accounts)| {
                ProviderModelCapabilities::new(
                    model,
                    ModelCapabilities::new([OperationKind::Generate].into(), None)
                        .with_upstream_feature_validation(),
                )
                .with_catalog_accounts(accounts)
            })
            .collect())
    }
    fn account_scheduler(self: Arc<Self>) -> Arc<dyn AccountScheduler> {
        Arc::new(XaiApiScheduler { provider: self })
    }
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct ImportDoc {
    schema_version: u32,
    name: String,
    api_key: String,
    base_url: String,
    #[serde(default)]
    upstream_protocol: UpstreamProtocol,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct RotationDoc {
    base_url: String,
    transport: String,
    api_key: Option<String>,
    upstream_protocol: Option<UpstreamProtocol>,
}

impl RotationDoc {
    fn apply(
        self,
        current: ApiKeyCredential,
    ) -> Result<(ApiKeyCredential, bool), ProviderAdminError> {
        if self.transport != "http" {
            return Err(admin_unsupported());
        }
        let current_base = parse_base_url(&current.base_url).map_err(|_| admin_invalid())?;
        let base = parse_base_url(&self.base_url).map_err(|_| admin_invalid())?;
        let preserve_credential_state = current_base == base
            && self
                .api_key
                .as_ref()
                .is_none_or(|key| key == &current.api_key);
        if self.api_key.is_none() && current_base.origin() != base.origin() {
            return Err(admin_invalid());
        }
        let credential = ApiKeyCredential {
            schema_version: 1,
            api_key: self.api_key.unwrap_or(current.api_key),
            base_url: base.into(),
            upstream_protocol: self.upstream_protocol.unwrap_or(current.upstream_protocol),
        };
        credential.validate().map_err(|_| admin_invalid())?;
        Ok((credential, preserve_credential_state))
    }
}

struct NoopCommitGuard;
impl CredentialCommitGuard for NoopCommitGuard {
    fn finish(self: Box<Self>) {}
}

fn admin_invalid() -> ProviderAdminError {
    ProviderAdminError::new(ProviderAdminErrorKind::Invalid)
}
fn admin_unsupported() -> ProviderAdminError {
    ProviderAdminError::new(ProviderAdminErrorKind::Unsupported)
}
fn admin_request_error(error: ProviderError) -> ProviderAdminError {
    let msg = match error.kind() {
        ProviderErrorKind::Unauthorized => {
            "Upstream rejected xAI API credentials (401); check that the key is valid"
        }
        ProviderErrorKind::PermissionDenied => {
            "Upstream denied access (403); check account permissions"
        }
        ProviderErrorKind::RateLimited => "Upstream rate limited (429); retry later",
        ProviderErrorKind::Timeout => {
            "Timed out connecting to upstream; check network and account outbound proxy"
        }
        ProviderErrorKind::Transport => {
            "Failed to connect to upstream; check endpoint URL and network"
        }
        _ => "Upstream service is temporarily unavailable; retry later",
    };
    ProviderAdminError::new(ProviderAdminErrorKind::BadGateway)
        .with_public_message(msg)
        .with_source(error)
}

#[async_trait]
impl ProviderAdmin for XaiApiProvider {
    fn pricing_catalog(&self) -> ovload_admin::model::pricing::ProviderPricingCatalog {
        crate::transport::canonical::pricing_catalog()
    }

    fn account_capabilities(
        &self,
        _account_id: &ProviderAccountId,
        _authentication_kind: &str,
    ) -> ProviderAccountCapabilities {
        ProviderAccountCapabilities::default()
    }
    fn provider_kind(&self) -> &ProviderKind {
        &self.kind
    }
    async fn account_unavailable(&self, account_id: &ProviderAccountId) {
        self.account_facts_changed(std::slice::from_ref(account_id)).await;
    }
    async fn account_facts_changed(&self, account_ids: &[ProviderAccountId]) {
        let mut catalogs = self.catalogs.lock().await;
        for id in account_ids {
            catalogs.remove(id);
        }
        self.clients.lock().unwrap_or_else(std::sync::PoisonError::into_inner)
            .retain(|(_, id, _, _, _), _| !account_ids.contains(id));
        self.generation.fetch_add(1, Ordering::Relaxed);
    }
    async fn connection_test_operation(
        &self,
        model: &UpstreamModelId,
        input_text: &str,
    ) -> Result<Operation, ProviderAdminError> {
        self.connection_test_operation_with_reasoning(model, input_text, None)
            .await
    }
    async fn connection_test_operation_with_reasoning(
        &self,
        model: &UpstreamModelId,
        input_text: &str,
        reasoning_effort: Option<&str>,
    ) -> Result<Operation, ProviderAdminError> {
        let mut body = Map::new();
        body.insert("model".into(), Value::String(model.as_str().to_owned()));
        body.insert("input".into(), Value::String(input_text.to_owned()));
        body.insert("stream".into(), Value::Bool(true));
        body.insert("store".into(), Value::Bool(false));
        body.insert("max_output_tokens".into(), Value::from(64));
        if let Some(effort) = reasoning_effort
            .map(str::trim)
            .filter(|e| !e.is_empty() && !e.eq_ignore_ascii_case("default"))
        {
            body.insert(
                "reasoning".into(),
                serde_json::json!({ "effort": effort.to_ascii_lowercase() }),
            );
        }
        let payload = ProtocolPayload::json_object("openai", body).map_err(|_| admin_invalid())?;
        Ok(Operation::Generate(GenerateRequest::from_protocol_payload(
            payload,
        )))
    }
    fn dashboard_wire_profile(&self) -> Option<DashboardWireProfile> {
        None
    }
    fn calculated_billing(
        &self,
        input: &ProviderBillingInput,
    ) -> Result<Option<CalculatedBillingBreakdown>, ProviderAdminError> {
        crate::admin::reconstruct_calculated_billing(input)
    }
    fn evaluate_usage_pricing(
        &self,
        input: &ProviderUsagePricingInput,
        explicit_pricing: Option<&ModelPriceOverride>,
    ) -> Result<Option<CalculatedCostBreakdown>, ProviderAdminError> {
        Ok(evaluate_pricing(
            &input.upstream_model_id,
            &input.usage,
            input.service_tier.as_deref(),
            explicit_pricing,
            Default::default(),
        ))
    }
    async fn preview_import_models(
        &self,
        command: PrepareCredentialImport,
    ) -> Result<ProviderModels, ProviderAdminError> {
        let _slot = acquire_catalog_slot(&self.catalog_capacity)
            .await
            .ok_or_else(|| ProviderAdminError::new(ProviderAdminErrorKind::Unavailable))?;
        let prepared = self.prepare_import(command).await?;
        let entry = prepared
            .credentials
            .into_iter()
            .next()
            .ok_or_else(admin_invalid)?;
        let credential = ApiKeyCredential::decode(
            entry
                .provider_material
                .expose_to_provider()
                .expose_to_provider(),
        )
        .map_err(|_| admin_invalid())?;
        let account = ProviderAccount::new(
            entry.account_id,
            self.kind.clone(),
            entry.name,
            None,
            "api_key".to_owned(),
            CredentialRevision::new(1).map_err(|_| admin_invalid())?,
            None,
        )
        .with_outbound_proxy(entry.outbound_proxy);
        let models =
            tokio::time::timeout(Duration::from_secs(30), fetch_models(&self.clients, &account, &credential))
                .await
                .map_err(|_| ProviderAdminError::new(ProviderAdminErrorKind::BadGateway))?
                .map_err(admin_request_error)?;
        Ok(ProviderModels {
            models: models
                .into_iter()
                .map(|id| ProviderModel {
                    name: id.as_str().to_owned(),
                    id,
                })
                .collect(),
            observed_at: Some(Utc::now()),
        })
    }
    async fn prepare_import(
        &self,
        command: PrepareCredentialImport,
    ) -> Result<PreparedCredentialImport, ProviderAdminError> {
        let imported: ImportDoc = serde_json::from_value(Value::Object(
            command
                .document
                .expose_to_provider()
                .expose_to_provider()
                .clone(),
        ))
        .map_err(|_| admin_invalid())?;
        if imported.name.trim().is_empty()
            || imported.name.len() > 512
            || imported.name.chars().any(char::is_control)
        {
            return Err(admin_invalid());
        }
        let credential = ApiKeyCredential {
            schema_version: imported.schema_version,
            api_key: imported.api_key,
            base_url: parse_base_url(&imported.base_url)
                .map_err(|_| admin_invalid())?
                .into(),
            upstream_protocol: imported.upstream_protocol,
        };
        credential.validate().map_err(|_| admin_invalid())?;
        let id = ProviderAccountId::new(format!("acct_{}", uuid::Uuid::now_v7().simple()))
            .map_err(|_| admin_invalid())?;
        Ok(PreparedCredentialImport {
            provider_kind: self.kind.clone(),
            credentials: vec![PreparedCredentialCreate {
                model_access: None,
                outbound_proxy: command.default_outbound_proxy,
                account_id: id,
                provider_kind: self.kind.clone(),
                name: imported.name.trim().to_owned(),
                email: None,
                upstream_user_id: None,
                upstream_account_id: None,
                plan_type: None,
                authentication_kind: "api_key".to_owned(),
                provider_material: credential.document()?,
                has_refresh_token: false,
                access_token_expires_at: None,
                next_refresh_at: None,
                enabled: true,
                credential_state: AdminCredentialState::Unknown,
                credential_observed_at: Utc::now(),
            }],
        })
    }
    async fn prepare_rotation(
        &self,
        command: PrepareCredentialRotation,
    ) -> Result<PreparedCredentialRotation, ProviderAdminError> {
        if command.account.provider_kind != self.kind
            || command.account.authentication_kind != "api_key"
        {
            return Err(admin_invalid());
        }
        let rotation: RotationDoc = serde_json::from_value(Value::Object(
            command
                .provider_material
                .expose_to_provider()
                .expose_to_provider()
                .clone(),
        ))
        .map_err(|_| admin_invalid())?;
        let id = ProviderAccountId::new(command.account.id.clone()).map_err(|_| admin_invalid())?;
        let revision = CredentialRevision::new(command.account.credential_revision.get())
            .map_err(|_| admin_invalid())?;
        let loaded = self
            .ports
            .accounts()
            .load_credential(&id, revision)
            .await
            .map_err(|_| ProviderAdminError::new(ProviderAdminErrorKind::Conflict))?;
        let current = ApiKeyCredential::decode(loaded.credential.expose_to_provider())
            .map_err(|_| ProviderAdminError::new(ProviderAdminErrorKind::Internal))?;
        let (credential, preserve_credential_state) = rotation.apply(current)?;
        Ok(PreparedCredentialRotation::new(
            PreparedCredentialRotationFacts {
                account_id: id,
                provider_kind: self.kind.clone(),
                expected_credential_revision: command.account.credential_revision,
                replacement_identity: None,
                name: command.account.name,
                email: command.account.email,
                plan_type: command.account.plan_type,
                preserve_profile: true,
                preserve_credential_state,
                provider_material: credential.document()?,
                has_refresh_token: false,
                access_token_expires_at: None,
                next_refresh_at: None,
            },
            Box::new(NoopCommitGuard),
        ))
    }
    async fn account_configuration(
        &self,
        account_id: &ProviderAccountId,
    ) -> Result<Option<ProviderDocument>, ProviderAdminError> {
        let account = self
            .account(account_id)
            .await
            .map_err(|_| ProviderAdminError::new(ProviderAdminErrorKind::NotFound))?;
        let loaded = self
            .ports
            .accounts()
            .load_credential(account_id, account.revision())
            .await
            .map_err(|_| ProviderAdminError::new(ProviderAdminErrorKind::Unavailable))?;
        let credential = ApiKeyCredential::decode(loaded.credential.expose_to_provider())
            .map_err(|_| ProviderAdminError::new(ProviderAdminErrorKind::Internal))?;
        let fields = Map::from_iter([
            ("base_url".into(), Value::String(credential.base_url)),
            ("transport".into(), Value::String("http".into())),
            (
                "upstream_protocol".into(),
                serde_json::json!(credential.upstream_protocol),
            ),
        ]);
        Ok(Some(ProviderDocument::new(OpaqueProviderData::new(fields))))
    }
    async fn models(
        &self,
        account_id: &ProviderAccountId,
        refresh: bool,
    ) -> Result<ProviderModels, ProviderAdminError> {
        let account = self
            .account(account_id)
            .await
            .map_err(|_| ProviderAdminError::new(ProviderAdminErrorKind::NotFound))?;
        let catalog = self
            .catalog(&account, refresh)
            .await
            .map_err(admin_request_error)?;
        Ok(ProviderModels {
            models: catalog
                .models
                .into_iter()
                .map(|id| ProviderModel {
                    name: id.as_str().to_owned(),
                    id,
                })
                .collect(),
            observed_at: Some(catalog.observed_at),
        })
    }
    async fn quota(
        &self,
        request: ProviderQuotaRequest,
    ) -> Result<ProviderQuota, ProviderAdminError> {
        self.account(&request.account_id)
            .await
            .map_err(|_| ProviderAdminError::new(ProviderAdminErrorKind::NotFound))?;
        if request.refresh {
            return Err(admin_unsupported());
        }
        Ok(ProviderQuota {
            plan_type: None,
            observed_at: None,
            refresh_token_expires_at: None,
            windows: Vec::new(),
            credits: None,
            limit_reached: false,
            provider_data: None,
        })
    }
    async fn start_authorization(
        &self,
        _pending: PendingAuthorizationMutation,
    ) -> Result<AuthorizationStarted, ProviderAdminError> {
        Err(admin_unsupported())
    }
    async fn complete_authorization(
        &self,
        _command: CompleteAuthorization,
    ) -> Result<PreparedAuthorizationCommit, ProviderAdminError> {
        Err(admin_unsupported())
    }
    async fn prepare_refresh(
        &self,
        _command: PrepareCredentialRefresh,
    ) -> Result<PreparedCredentialRotation, ProviderAdminError> {
        Err(admin_unsupported())
    }
    async fn export_credentials(
        &self,
        _credentials: Vec<ProviderExportCredentialInput>,
    ) -> Result<ProviderExport, ProviderAdminError> {
        Err(admin_unsupported())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use ovload_core::event::FinishReason;
    use serde_json::json;

    #[tokio::test]
    async fn catalog_slot_waits_when_all_permits_are_busy() {
        let capacity = Semaphore::new(4);
        let occupied = capacity.acquire_many(4).await.unwrap();
        let waiting = acquire_catalog_slot(&capacity);
        tokio::pin!(waiting);
        assert!(futures::poll!(&mut waiting).is_pending());
        drop(occupied);
        assert!(waiting.await.is_some());
    }

    #[test]
    fn custom_voice_chooses_the_first_schedulable_account() {
        use ovload_core::account::AccountSelectionPolicy;
        let now = SystemTime::now();
        let revision = CredentialRevision::new(1).unwrap();
        let candidates = ["cooled", "excluded", "busy", "voice_b", "voice_a"].map(|name| {
            let id = ProviderAccountId::new(format!("acct_{name}")).unwrap();
            let cooldown = (name == "cooled").then(|| {
                ProviderCooldown::new(id.clone(), revision, now + Duration::from_secs(60))
                    .scheduling_state()
            });
            AccountCandidate {
                account: ProviderAccount::new(
                    id,
                    ProviderKind::new(XAI_API_PROVIDER_NAME).unwrap(),
                    name.to_owned(),
                    None,
                    "api_key".to_owned(),
                    revision,
                    None,
                )
                .with_account_facts(
                    true,
                    CredentialState::Ready,
                    ovload_core::account::QuotaState::allowed(now),
                    None,
                    None,
                ),
                signals: AccountRuntimeSignals {
                    in_flight: u32::from(name == "busy"),
                    last_started_at: None,
                    quota_reset_at: None,
                    quota_remaining_rank: None,
                    cooldown,
                    failure_rate_basis_points: None,
                    first_output_latency_ms: None,
                },
            }
        });
        let mut context = AccountSelectionContext {
            client_os: None,
            tenant_tracker: None,
            caller_key: None,
            policy: AccountSelectionPolicy::new(std::num::NonZeroU32::MIN),
            now,
            excluded_accounts: [ProviderAccountId::new("acct_excluded").unwrap()].into(),
            busy_accounts: BTreeSet::new(),
            preferred_account: Some(ProviderAccountId::new("acct_voice_b").unwrap()),
            preferred_account_overrides_weight: false,
            round_robin_cursor: 0,
            eligibility: AccountEligibilityPolicy::Enforce,
            account_scope: None,
            reserved_concurrency: 0,
        };
        assert_eq!(
            first_custom_voice_account(&candidates, &context),
            Some(ProviderAccountId::new("acct_voice_a").unwrap()),
        );
        context
            .excluded_accounts
            .insert(ProviderAccountId::new("acct_voice_a").unwrap());
        assert_eq!(
            first_custom_voice_account(&candidates, &context),
            Some(ProviderAccountId::new("acct_voice_b").unwrap()),
        );
    }

    #[test]
    fn native_responses_restricts_tools_and_enforces_request_limits() {
        let body = json!({"model":"public","input":"Hi","custom_relay_opt":123,
            "tools":[{"type":"function","name":"allowed","future_option":true},
                     {"type":"function","name":"excluded"}],
            "tool_choice":{"type":"allowed_tools","mode":"required",
                "tools":[{"type":"function","name":"allowed"}]}});
        let mut body = body.as_object().unwrap().clone();
        prepare_xai_responses_body(&mut body, true).unwrap();
        assert_eq!(
            body["tools"],
            json!([{"type":"function","name":"allowed","future_option":true}])
        );
        assert_eq!(body["tool_choice"], "required");
        assert_eq!(body["custom_relay_opt"], 123);

        let mut too_many_tools = body.clone();
        too_many_tools.insert("tools".into(), json!(vec![json!({"type":"function"}); 257]));
        assert!(prepare_xai_responses_body(&mut too_many_tools, true).is_err());
        body.insert("input".into(), json!(vec![Value::Null; 4097]));
        assert!(prepare_xai_responses_body(&mut body, true).is_err());
    }

    #[test]
    fn native_generation_preserves_json_with_validated_usage() {
        for (protocol, usage_fields) in [
            (
                UpstreamProtocol::ChatCompletions,
                (
                    "prompt_tokens",
                    "completion_tokens",
                    "prompt_tokens_details",
                ),
            ),
            (
                UpstreamProtocol::Responses,
                ("input_tokens", "output_tokens", "input_tokens_details"),
            ),
        ] {
            let mut body =
                json!({"model":"public", "stream":false, "future_config":{"enabled":true}});
            assert!(!protocol.prepare_native(body.as_object_mut().unwrap(), "grok-4.5"));
            assert_eq!(body["model"], "grok-4.5");
            assert_eq!(body["stream"], false);
            assert_eq!(body["future_config"]["enabled"], true);
            assert!(body.get("stream_options").is_none());
            for (input, total) in [(Some(100), 110), (Some(100), 999), (None, 110)] {
                let mut usage = json!({"total_tokens":total});
                if let Some(input) = input {
                    usage[usage_fields.0] = json!(input);
                }
                usage[usage_fields.1] = json!(10);
                usage[usage_fields.2] = json!({"cached_tokens":20});
                let mut response = json!({"id":"resp_test", "model":"grok-4.5", "relay_extension":[1,2], "usage":usage});
                match protocol {
                    UpstreamProtocol::Responses => {
                        response["status"] = json!("completed");
                        response["output"] = json!([{"type":"message","content":[{"type":"output_text","text":"Hi"}]}]);
                    }
                    UpstreamProtocol::ChatCompletions => {
                        response["choices"] =
                            json!([{"message":{"content":"Hi"},"finish_reason":"stop"}]);
                    }
                }
                let raw = Bytes::from(format!(
                    " {} ",
                    serde_json::to_string_pretty(&response).unwrap()
                ));
                let mut decoder =
                    GrokCanonicalDecoder::for_responses_body("grok-4.5", body.as_object().unwrap());
                let mut native = NativeGeneration::new(protocol);
                let facts = decoder
                    .observe_native(native.observe_json(&raw).unwrap())
                    .unwrap();
                let wire =
                    ProtocolWireEvent::raw_json(protocol.wire_protocol(), raw.clone()).unwrap();
                let event = ProviderEvent::canonical_with_wire(facts, wire);
                assert_eq!(event.wire_event().unwrap().raw_json_body(), Some(&raw));
                let facts = event.canonical_facts();
                assert!(
                    facts
                        .iter()
                        .any(|fact| matches!(fact, GatewayEvent::Usage(usage)
                    if usage.output_tokens == Some(10) && usage.cached_input_tokens == Some(20)))
                );
                assert!(facts.iter().any(
                    |fact| matches!(fact, GatewayEvent::TextDelta(delta) if delta.text == "Hi")
                ));
                assert!(
                    facts
                        .iter()
                        .any(|fact| matches!(fact, GatewayEvent::Completed(_)))
                );
                assert_eq!(
                    facts
                        .iter()
                        .any(|fact| matches!(fact, GatewayEvent::CalculatedCost(_))),
                    input.is_some() && total == 110
                );
            }
        }
    }

    #[test]
    fn native_chat_preserves_stream_options_and_raw_sse() {
        let protocol = UpstreamProtocol::ChatCompletions;
        let mut body = json!({"model":"public", "stream":true, "seed":42, "logprobs":true,
            "logit_bias":{"123":-4}, "extra_body":{"custom":true},
            "stream_options":{"include_usage":false,"future_option":true}});
        let mut expected = body.clone();
        expected["model"] = json!("grok-4.5");
        expected["stream_options"]["include_usage"] = json!(true);
        assert!(protocol.prepare_native(body.as_object_mut().unwrap(), "grok-4.5"));
        assert_eq!(body, expected);

        let raw = concat!(
            "id: relay-1\r\nretry: 1200\r\n",
            "event: relay.future\r\ndata: { \"future\": true }\r\n\r\n",
            "data: {\"id\":\"chatcmpl-test\",\"choices\":[{\"delta\":{\"content\":\"Hi\"},\"finish_reason\":\"stop\"}]}\n\n",
            "data: {\"id\":\"chatcmpl-test\",\"choices\":[],\"usage\":{\"prompt_tokens\":100,\"completion_tokens\":10,\"total_tokens\":110,\"prompt_tokens_details\":{\"cached_tokens\":20,\"cache_write_tokens\":30},\"cost_in_usd_ticks\":123}}\n\n",
            "data: [DONE]\n\n",
        ).as_bytes();
        let mut native = NativeGeneration::new(protocol);
        let mut decoder =
            GrokCanonicalDecoder::for_responses_body("grok-4.5", body.as_object().unwrap());
        let mut forwarded = Vec::new();
        let mut facts = Vec::new();
        for chunk in raw.chunks(17).map(Some).chain([None]) {
            for frame in native.frames(chunk).unwrap() {
                let observed = native.observe_sse(&frame);
                let (bytes, _) = frame.into_parts();
                let wire = ProtocolWireEvent::raw_sse(protocol.wire_protocol(), Bytes::from(bytes))
                    .unwrap();
                forwarded.extend_from_slice(wire.raw_sse_frame().unwrap());
                facts.extend(decoder.observe_native(observed).unwrap());
            }
        }
        assert_eq!(forwarded, raw);
        assert!(
            facts
                .iter()
                .any(|fact| matches!(fact, GatewayEvent::TextDelta(delta) if delta.text == "Hi"))
        );
        assert!(facts.iter().any(|fact| matches!(fact, GatewayEvent::Usage(usage)
            if usage.input_tokens == Some(100) && usage.cached_input_tokens == Some(20) && usage.cache_write_input_tokens == Some(30))));
        assert!(
            facts
                .iter()
                .any(|fact| matches!(fact, GatewayEvent::ProviderCost(_)))
        );
        assert!(matches!(facts.last(), Some(GatewayEvent::Completed(_))));
        assert!(native.finish().is_none());
    }

    #[test]
    fn explicit_chat_protocol_uses_chat_payload_and_canonical_billing() {
        let mut credential = ApiKeyCredential::decode(
            json!({"schema_version":1, "api_key":"test-key", "base_url":"https://relay.example/v1"})
                .as_object().unwrap(),
        ).unwrap();
        let body = json!({"model":"grok-4.5", "input":"Hello"});
        let body = body.as_object().unwrap();
        for (protocol, path) in [
            (credential.upstream_protocol, "/v1/responses"),
            (UpstreamProtocol::ChatCompletions, "/v1/chat/completions"),
        ] {
            credential.upstream_protocol = protocol;
            assert_eq!(
                endpoint_url(&credential, protocol.endpoint())
                    .unwrap()
                    .path(),
                path
            );
            let payload = protocol.encode_generation(body.clone()).unwrap();
            assert_eq!(payload["stream"], true);
            if protocol == UpstreamProtocol::ChatCompletions {
                assert_eq!(payload["messages"][0]["content"], "Hello");
                assert_eq!(payload["stream_options"]["include_usage"], true);
            } else {
                assert_eq!(payload["input"], "Hello");
                assert!(payload.get("stream_options").is_none());
            }
        }

        for (total, reported, calculated) in [
            (999, None, false),
            (110, None, true),
            (110, Some(123), false),
        ] {
            let mut chat = ChatResponsesStream::default();
            let mut decoder = GrokCanonicalDecoder::for_responses_body("grok-4.5", body);
            let mut usage = json!({"prompt_tokens":100,"completion_tokens":10,"total_tokens":total,
                "prompt_tokens_details":{"cached_tokens":20,"cache_write_tokens":30}});
            if let Some(ticks) = reported {
                usage["cost_in_usd_ticks"] = json!(ticks);
            }
            let tool = json!({"id":"chatcmpl-test", "created":1, "model":"grok-4.5", "choices":[{
                "index":0, "delta":{"tool_calls":[{"index":0, "id":"call_lookup", "type":"function",
                    "function":{"name":"lookup", "arguments":"{}"}}]}, "finish_reason":"tool_calls"
            }]});
            let final_usage = json!({"id":"chatcmpl-test", "choices":[], "usage":usage});
            let frames = format!("data: {tool}\n\ndata: {final_usage}\n\ndata: [DONE]\n\n");
            let events = decoder
                .push(&chat.convert(Some(frames.as_bytes())).unwrap())
                .unwrap();
            let facts = || events.iter().flat_map(ProviderEvent::canonical_facts);
            assert!(facts().any(|fact| matches!(fact, GatewayEvent::Usage(usage)
                if usage.input_tokens == Some(100) && usage.output_tokens == Some(10)
                    && usage.cached_input_tokens == Some(20) && usage.cache_write_input_tokens == Some(30))));
            assert!(
                facts().any(|fact| matches!(fact, GatewayEvent::ToolCallDelta(delta)
                if delta.call_id == "call_lookup" && delta.name.as_deref() == Some("lookup")))
            );
            assert!(
                facts().any(|fact| matches!(fact, GatewayEvent::Completed(meta)
                if meta.finish_reason() == Some(FinishReason::ToolCall)))
            );
            assert_eq!(
                facts().any(|fact| matches!(fact, GatewayEvent::CalculatedCost(_))),
                calculated
            );
            assert_eq!(
                facts().any(|fact| matches!(fact, GatewayEvent::ProviderCost(_))),
                reported.is_some()
            );
        }
    }

    #[tokio::test]
    async fn relay_http_errors_classify_replay_quota_and_retry_after() {
        use wiremock::{Mock, MockServer, ResponseTemplate, matchers::path};

        let server = MockServer::start().await;
        let client = reqwest::Client::builder().no_proxy().build().unwrap();
        for (index, (status, body, retry_after, kind, delay, cooldown)) in [
            (401, "", "", ProviderErrorKind::Unauthorized, None, None),
            (403, "", "", ProviderErrorKind::PermissionDenied, None, None),
            (403, r#"{"error":{"code":"cyber_policy"}}"#, "", ProviderErrorKind::PermissionDenied, None, None),
            (
                429,
                r#"{"error":{"code":"insufficient_quota"}}"#,
                "7",
                ProviderErrorKind::QuotaExhausted,
                Some(7),
                Some(3_600),
            ),
            (
                429,
                r#"{"error":{"type":"rate_limit_exceeded"}}"#,
                "Sun, 06 Nov 1994 08:49:37 GMT",
                ProviderErrorKind::RateLimited,
                Some(0),
                Some(1),
            ),
            (500, "", "", ProviderErrorKind::Unavailable, None, None),
            (502, "", "", ProviderErrorKind::Unavailable, None, None),
            (503, "", "", ProviderErrorKind::Unavailable, None, None),
            (504, "", "", ProviderErrorKind::Unavailable, None, None),
        ]
        .into_iter()
        .enumerate()
        {
            let route = format!("/{index}");
            let mut template = ResponseTemplate::new(status).set_body_string(body);
            if !retry_after.is_empty() {
                template = template.insert_header("retry-after", retry_after);
            }
            Mock::given(path(route.as_str()))
                .respond_with(template)
                .mount(&server)
                .await;
            let response = client
                .get(format!("{}{route}", server.uri()))
                .send()
                .await
                .unwrap();
            assert_eq!(response.status().as_u16(), status);
            let error = status_error(response, "test-key").await;
            assert_eq!(error.send_state(), UpstreamSendState::Sent);
            assert_eq!(error.replay_is_safe(), matches!(status, 401 | 403 | 429));
            assert_eq!(error.kind(), kind);
            assert_eq!(is_api_key_rejection(&error), status == 401 || (status == 403 && body.is_empty()));
            assert_eq!(error.retry_after(), delay.map(Duration::from_secs));
            assert_eq!(error.relay_cooldown(), cooldown.map(Duration::from_secs));
        }
    }

    #[test]
    fn relay_urls_normalize_roots_versions_custom_paths_and_pasted_endpoints() {
        for (path, expected) in [
            ("", "/v1"),
            ("/", "/v1"),
            ("/v1", "/v1"),
            ("/v1beta/", "/v1beta"),
            ("/openai/v1/", "/openai/v1"),
            ("/custom/proxy///", "/custom/proxy"),
            ("/responses", "/v1"),
            ("/v1/responses/", "/v1"),
            ("/custom/proxy/chat/completions/", "/custom/proxy"),
            ("/v1beta/models", "/v1beta"),
        ] {
            let credential = ApiKeyCredential {
                schema_version: 1,
                api_key: "test-key".into(),
                base_url: format!("https://relay.example{path}"),
                upstream_protocol: UpstreamProtocol::Responses,
            };
            assert_eq!(
                endpoint_url(&credential, "responses").unwrap().path(),
                format!("{expected}/responses")
            );
        }
    }

    #[test]
    fn rotation_requires_a_key_for_new_origins_and_resets_changed_credentials() {
        let rotate = |base: &str, key: Option<&str>| {
            RotationDoc {
                base_url: base.into(),
                api_key: key.map(str::to_owned),
                transport: "http".into(),
                upstream_protocol: None,
            }
            .apply(ApiKeyCredential {
                schema_version: 1,
                api_key: "test-key".into(),
                base_url: "https://relay.example/v1".into(),
                upstream_protocol: UpstreamProtocol::Responses,
            })
        };
        assert!(
            rotate("https://RELAY.example:443/v1/responses/", None)
                .unwrap()
                .1
        );
        assert!(!rotate("https://relay.example/proxy", None).unwrap().1);
        assert!(
            !rotate("https://relay.example/v1", Some("new-key"))
                .unwrap()
                .1
        );
        for base in ["https://other.example/v1", "https://relay.example:8443/v1"] {
            assert!(
                matches!(rotate(base, None), Err(error) if error.kind() == ProviderAdminErrorKind::Invalid)
            );
            assert!(!rotate(base, Some("new-key")).unwrap().1);
        }
    }

    #[test]
    fn api_key_stream_only_calculates_cost_from_consistent_usage() {
        for (total, reported, calculated) in [
            (999, None, false),
            (110, None, true),
            (110, Some(123), false),
        ] {
            let mut decoder = GrokCanonicalDecoder::for_responses_body("grok-4.5", &Map::new());
            let mut usage = json!({"input_tokens":100,"output_tokens":10,"total_tokens":total});
            if let Some(ticks) = reported {
                usage["cost_in_usd_ticks"] = json!(ticks);
            }
            let completed = json!({"type":"response.completed","response":{
                "id":"resp_test","status":"completed","output":[],"usage":usage
            }});
            let frames = format!(
                "data: {}\n\ndata: {completed}\n\n",
                json!({"type":"response.created","response":{"id":"resp_test"}})
            );
            let events = decoder.push(frames.as_bytes()).unwrap();
            assert!(decoder.is_completed());
            let mut facts = events.iter().flat_map(ProviderEvent::canonical_facts);
            assert_eq!(
                facts
                    .clone()
                    .any(|fact| matches!(fact, GatewayEvent::CalculatedCost(_))),
                calculated
            );
            assert_eq!(
                facts.any(|fact| matches!(fact, GatewayEvent::ProviderCost(_))),
                reported.is_some()
            );
        }
    }

    #[test]
    fn api_key_stream_projects_tool_calls_and_sse_metadata() {
        let mut decoder = GrokCanonicalDecoder::for_responses_body("grok-4.5", &Map::new());
        let frames = concat!(
            "data: {\"type\":\"response.created\",\"response\":{\"id\":\"resp_test\"}}\n\n",
            "event: response.output_item.added\nid: item-start\nretry: 2500\n",
            "data: {\"type\":\"response.output_item.added\",\"output_index\":0,\"item\":{\"type\":\"function_call\",\"id\":\"item_test\",\"call_id\":\"call_test\",\"name\":\"lookup\"}}\n\n",
            "data: {\"type\":\"response.function_call_arguments.delta\",\"output_index\":0,\"item_id\":\"item_test\",\"delta\":\"{}\"}\n\n",
            "data: {\"type\":\"response.output_item.done\",\"output_index\":0,\"item\":{\"type\":\"function_call\",\"id\":\"item_test\",\"call_id\":\"call_test\",\"name\":\"lookup\",\"arguments\":\"{}\"}}\n\n",
            "data: {\"type\":\"response.completed\",\"response\":{\"id\":\"resp_test\",\"status\":\"completed\"}}\n\n",
        );
        let events = decoder.push(frames.as_bytes()).unwrap();
        let wire = events
            .iter()
            .filter_map(ProviderEvent::wire_event)
            .find(|wire| wire.event_type() == Some("response.output_item.added"))
            .unwrap();
        assert_eq!(wire.sse_id(), Some("item-start"));
        assert_eq!(wire.sse_retry(), Some(2500));

        let mut deltas = events
            .iter()
            .flat_map(ProviderEvent::canonical_facts)
            .filter_map(|fact| match fact {
                GatewayEvent::ToolCallDelta(delta) => Some(delta),
                _ => None,
            });
        let added = deltas.next().unwrap();
        assert_eq!(added.call_id, "call_test");
        assert_eq!(added.name.as_deref(), Some("lookup"));
        let arguments = deltas.next().unwrap();
        assert_eq!(arguments.call_id, "call_test");
        assert_eq!(arguments.arguments_delta, "{}");
        assert!(deltas.next().is_none());
        assert!(events.iter().flat_map(ProviderEvent::canonical_facts).any(|fact| {
            matches!(fact, GatewayEvent::Completed(meta) if meta.finish_reason() == Some(FinishReason::ToolCall))
        }));
    }

    #[tokio::test]
    async fn custom_endpoint_dns_is_left_to_the_account_proxy() {
        use tokio::io::{AsyncReadExt, AsyncWriteExt};

        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let proxy = OutboundProxy::parse(&format!("http://{}", listener.local_addr().unwrap())).unwrap();
        let account = ProviderAccount::new(
            ProviderAccountId::new("acct_proxy_fixture").unwrap(),
            ProviderKind::new(XAI_API_PROVIDER_NAME).unwrap(),
            "Proxy fixture".to_owned(), None, "api_key".to_owned(),
            CredentialRevision::new(1).unwrap(), None,
        ).with_outbound_proxy(Some(proxy));
        let url = Url::parse("https://custom-gateway.invalid/v1/models").unwrap();
        let pool = AccountClients::default();
        let client = build_account_transport(&pool, &account, &url, false).unwrap();
        build_account_transport(&pool, &account, &url, false).unwrap();
        assert_eq!(pool.lock().unwrap().len(), 1);
        let request = tokio::spawn(async move { client.get(url).send().await });
        let (mut proxy_socket, _) = tokio::time::timeout(Duration::from_secs(3), listener.accept()).await.unwrap().unwrap();
        let mut header = Vec::new();
        tokio::time::timeout(Duration::from_secs(3), async {
            while !header.ends_with(b"\r\n\r\n") && header.len() < 4096 {
                header.push(proxy_socket.read_u8().await.unwrap());
            }
        }).await.unwrap();
        assert!(header.starts_with(b"CONNECT custom-gateway.invalid:443 HTTP/1.1\r\n"));
        proxy_socket.write_all(b"HTTP/1.1 502 Bad Gateway\r\nContent-Length: 0\r\n\r\n").await.unwrap();
        assert!(request.await.unwrap().is_err());
        assert_eq!(normalize_remote_dns_proxy("SoCkS5://proxy.example:1080"), "socks5h://proxy.example:1080");
    }

    #[tokio::test]
    async fn upstream_error_preserves_bounded_body_code_and_request_id() {
        use wiremock::{Mock, MockServer, ResponseTemplate, matchers::path};

        let server = MockServer::start().await;
        let body = json!({"error": {
            "message": "Request rejected for 01234567-89ab-cdef-0123-456789abcdef",
            "code": "invalid_model", "type": "invalid_request_error"
        }});
        Mock::given(path("/models")).respond_with(ResponseTemplate::new(400)
            .insert_header("x-request-id", "upstream-test-request").set_body_json(&body))
            .mount(&server).await;
        let response = Client::builder().no_proxy().build().unwrap()
            .get(format!("{}/models", server.uri())).send().await.unwrap();
        let error = status_error(response, "fixture-key").await;
        let raw = error.raw_upstream_error().unwrap().as_str();
        assert_eq!(serde_json::from_str::<Value>(raw).unwrap(), body);
        assert_eq!(error.upstream_request_id().unwrap().as_str(), "upstream-test-request");
        assert_eq!(error.upstream_code().unwrap().as_str(), "invalid_model");
        let visible = error.client_visible_upstream_error().unwrap();
        assert_eq!(visible.message(), "Request rejected for [redacted]");
        assert_eq!(visible.error_type(), Some("invalid_request_error"));
    }

    #[test]
    fn error_body_redacts_api_keys_after_json_decoding() {
        let body = br#"{"error":{"message":"Rejected fixture\u002dkey","fixture\u002dkey":["fixture-key"]}}"#;
        let redacted = redact_error_body(body, "fixture-key");
        assert_eq!(serde_json::from_str::<Value>(&redacted).unwrap(), json!({
            "error": {"message": "Rejected [REDACTED]", "[REDACTED]": ["[REDACTED]"]}
        }));
    }

    #[tokio::test]
    async fn model_discovery_uses_successful_accounts_and_reports_all_failed() {
        let failed = ProviderAccountId::new("acct_failed").unwrap();
        let healthy = ProviderAccountId::new("acct_healthy").unwrap();
        let model = UpstreamModelId::new("grok-4").unwrap();
        let catalog = Catalog {
            revision: CredentialRevision::new(1).unwrap(),
            egress: String::new(), models: vec![model.clone()],
            observed_at: Utc::now(), expires_at: Instant::now(),
        };
        let unavailable = || err(ProviderErrorKind::Unavailable, UpstreamSendState::Sent);
        let results = futures::stream::iter([(failed.clone(), Err(unavailable())), (healthy.clone(), Ok(catalog))]);
        let models = collect_available_catalogs(results, &[]).await.unwrap();
        assert_eq!(models.get(&model), Some(&BTreeSet::from([healthy])));
        let results = futures::stream::iter([(failed, Err(unavailable()))]);
        assert_eq!(collect_available_catalogs(results, &[]).await.unwrap_err().kind(), ProviderErrorKind::Unavailable);
    }
}
