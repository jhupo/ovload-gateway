//! Native `xai_api` (API Key) provider inside `provider-xai`.
//!
//! Supports `https://api.x.ai/v1/responses` and custom public HTTPS endpoints,
//! including multi-turn `reasoning` items, `include`, and xAI built-in tools
//! (`web_search`, `x_search`, `code_execution`, `function`).

use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::net::{IpAddr, Ipv4Addr, SocketAddr};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex as StdMutex, OnceLock};
use std::time::{Duration, Instant, SystemTime};

use async_trait::async_trait;
use bytes::Bytes;
use chrono::{DateTime, Utc};
use futures::future::BoxFuture;
use futures::{StreamExt, TryStreamExt};
use ovload_admin::model::accounts::{CredentialState as AdminCredentialState, ProviderAccountCapabilities};
use ovload_admin::model::observability::{
    CalculatedBillingBreakdown, CurrencyCost, DashboardWireProfile, DecimalAmount,
    ProviderBillingInput,
};
use ovload_admin::model::provider_credentials::{
    AuthorizationStarted, CompleteAuthorization, CredentialCommitGuard,
    PendingAuthorizationMutation, PrepareCredentialImport, PrepareCredentialRefresh,
    PrepareCredentialRotation, PreparedAuthorizationCommit, PreparedCredentialCreate,
    PreparedCredentialImport, PreparedCredentialRotation, PreparedCredentialRotationFacts,
    ProviderDocument, ProviderExport, ProviderExportCredentialInput, ProviderModel,
    ProviderModels, ProviderQuota, ProviderQuotaRequest,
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
use ovload_core::engine::middleware::MiddlewareHeader;
use ovload_core::engine::middleware::outbound::{Request as OutboundRequest, Target as OutboundTarget};
use ovload_core::engine::provider::{
    AccountScheduler, Provider, ProviderCallMetadata, ProviderRequest, ProviderStream,
    ScheduledProviderAttempt,
};
use ovload_core::engine::upstream_adapter::{
    UpstreamAccountConnection, UpstreamAdapter, UpstreamAdapterInvocation,
    UpstreamAdapterSelection,
};
use ovload_core::engine::AttemptContext;
use ovload_core::error::{ProviderError, ProviderErrorKind};
use ovload_core::event::{
    ContentItem, ContentKind, FinishReason, GatewayEvent, ProtocolWireEvent, ProviderEvent,
    ProviderResponseObservation, ProviderResponseTimings, ReasoningDelta, ResponseMeta, TextDelta,
    ToolCallDelta, UpstreamHttpVersion,
};
use ovload_core::metering::{CalculatedCost, CalculatedCostBreakdown, ModelPriceOverride, Money, Usage};
use ovload_core::operation::{GenerateRequest, Operation, OperationKind, ProtocolPayload};
use ovload_core::provider_ports::{
    ProviderConcurrencyPool, ProviderCooldown, ProviderLeaseAcquisition, ProviderLeaseGuard,
    ProviderLeaseRequest, ProviderSchedulingLeaseRequest, ProviderStorePorts,
};
use ovload_core::routing::{
    ModelCapabilities, ProviderCatalogGeneration, ProviderKind, ProviderModelCapabilities,
    UpstreamModelId,
};
use ovload_core::upstream::{OpaqueUpstreamValue, UpstreamSendState, UpstreamTransport};
use ovload_protocol::openai::sse::{SseEvent, SseEventDecoder};
use reqwest::header::{HeaderMap, HeaderName, HeaderValue};
use reqwest::{Client, Url};
use serde::{Deserialize, Serialize};
use serde_json::{Map, Value};
use sha2::{Digest, Sha256};
use tokio::sync::{Mutex, Semaphore};

use crate::XaiInitializeError;
use crate::transport::canonical::{
    grok_billing_breakdown_with_override, grok_billing_breakdown_with_tier,
};
use crate::transport::network::{build_client_with_optional_custom_ca, normalize_remote_dns_proxy};

const XAI_API_PROVIDER_NAME: &str = "xai_api";
const MAX_CACHED_CATALOGS: usize = 2_048;
const MAX_MODELS: usize = 2_048;
const MAX_CACHED_CLIENTS: usize = 1_024;
const CLIENT_CACHE_TTL: Duration = Duration::from_secs(300);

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
    let kind = ProviderKind::new(XAI_API_PROVIDER_NAME).map_err(|_| XaiInitializeError::ProviderKind)?;
    Ok(XaiApiBundle {
        provider: Arc::new(XaiApiProvider {
            kind,
            ports,
            generation: AtomicU64::new(1),
            catalogs: Mutex::new(BTreeMap::new()),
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
}

impl ApiKeyCredential {
    fn decode(fields: &Map<String, Value>) -> Result<Self, ProviderError> {
        let material: Self = serde_json::from_value(Value::Object(fields.clone()))
            .map_err(|_| infra_error())?;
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
    err(ProviderErrorKind::InvalidRequest, UpstreamSendState::NotSent).with_retry_prohibited()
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
    let url = Url::parse(raw).map_err(|_| ())?;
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
    Ok(url)
}

fn endpoint_url(credential: &ApiKeyCredential, suffix: &str) -> Result<Url, ProviderError> {
    let base = parse_base_url(&credential.base_url).map_err(|_| invalid_req())?;
    let trimmed = base.as_str().trim_end_matches('/');
    Url::parse(&format!("{trimmed}/{suffix}")).map_err(|_| invalid_req())
}

fn is_public_ip(ip: IpAddr) -> bool {
    match ip {
        IpAddr::V4(v4) => is_public_v4(v4),
        IpAddr::V6(v6) => {
            if let Some(mapped) = v6.to_ipv4_mapped() {
                return is_public_v4(mapped);
            }
            !v6.is_loopback()
                && !v6.is_unspecified()
                && !v6.is_multicast()
                && !v6.is_unique_local()
                && !v6.is_unicast_link_local()
                && (v6.segments()[0] & 0xffc0) != 0xfe80
                && !matches!(v6.segments(), [0x2001, 0x0db8, ..])
        }
    }
}

const fn is_public_v4(v4: Ipv4Addr) -> bool {
    let o = v4.octets();
    !v4.is_private()
        && !v4.is_loopback()
        && !v4.is_link_local()
        && !v4.is_broadcast()
        && !v4.is_documentation()
        && !v4.is_unspecified()
        && !v4.is_multicast()
        && !(o[0] == 100 && (o[1] & 0xc0) == 64)
        && !(o[0] == 198 && (o[1] == 18 || o[1] == 19))
        && o[0] < 224
}

fn egress_fingerprint(account: &ProviderAccount) -> String {
    let raw = account
        .outbound_proxy()
        .map_or("", |proxy| proxy.expose_url());
    sha256_hex(raw.as_bytes())
}

async fn build_account_client(
    account: &ProviderAccount,
    url: &Url,
) -> Result<Client, ProviderError> {
    let host = url.host_str().ok_or_else(invalid_req)?;
    let port = url.port_or_known_default().ok_or_else(invalid_req)?;
    let mut key_hasher = Sha256::new();
    key_hasher.update(account.id().as_str().as_bytes());
    key_hasher.update(b"|");
    key_hasher.update(host.as_bytes());
    key_hasher.update(b":");
    key_hasher.update(port.to_string().as_bytes());

    let mut builder = Client::builder()
        .use_rustls_tls()
        .no_proxy()
        .https_only(true)
        .redirect(reqwest::redirect::Policy::none())
        .connect_timeout(Duration::from_secs(10))
        .pool_max_idle_per_host(4)
        .pool_idle_timeout(Duration::from_secs(90))
        .http2_adaptive_window(true)
        .http2_keep_alive_interval(Duration::from_secs(15))
        .http2_keep_alive_timeout(Duration::from_secs(5))
        .http2_keep_alive_while_idle(true)
        .tcp_nodelay(true);

    let official = host == "api.x.ai" && port == 443;
    if account.outbound_proxy().is_none() || !official {
        let mut addresses: Vec<SocketAddr> =
            if let Ok(ip) = host.trim_matches(['[', ']']).parse::<IpAddr>() {
                vec![SocketAddr::new(ip, port)]
            } else {
                tokio::time::timeout(
                    Duration::from_secs(10),
                    tokio::net::lookup_host((host, port)),
                )
                .await
                .map_err(|_| err(ProviderErrorKind::Timeout, UpstreamSendState::NotSent))?
                .map_err(|_| err(ProviderErrorKind::Transport, UpstreamSendState::NotSent))?
                .take(65)
                .collect()
            };
        if addresses.is_empty()
            || addresses.len() > 64
            || addresses.iter().any(|addr| !is_public_ip(addr.ip()))
        {
            return Err(denied_req());
        }
        addresses.sort_unstable();
        addresses.dedup();
        for addr in &addresses {
            key_hasher.update(addr.to_string().as_bytes());
        }
        builder = builder.resolve_to_addrs(host, &addresses);
    }

    if let Some(proxy) = account.outbound_proxy() {
        let normalized = normalize_remote_dns_proxy(proxy.expose_url());
        builder = builder.proxy(reqwest::Proxy::all(normalized.as_ref()).map_err(|_| infra_error())?);
        key_hasher.update(normalized.as_bytes());
    }

    type ClientPool = StdMutex<HashMap<String, (Instant, Instant, Client)>>;
    static CLIENTS: OnceLock<ClientPool> = OnceLock::new();
    let pool = CLIENTS.get_or_init(|| StdMutex::new(HashMap::new()));
    let key = sha256_hex(&key_hasher.finalize());
    let now = Instant::now();
    {
        let mut guard = pool.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
        if let Some((expires_at, last_used, client)) = guard.get_mut(&key)
            && *expires_at > now
        {
            *last_used = now;
            return Ok(client.clone());
        }
    }

    let client = build_client_with_optional_custom_ca(builder).map_err(|_| infra_error())?;
    let mut guard = pool.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
    guard.retain(|_, (expires_at, _, _)| *expires_at > now);
    if guard.len() >= MAX_CACHED_CLIENTS
        && let Some(oldest) = guard
            .iter()
            .min_by_key(|(_, (_, last_used, _))| *last_used)
            .map(|(k, _)| k.clone())
    {
        guard.remove(&oldest);
    }
    guard.insert(key, (now + CLIENT_CACHE_TTL, now, client.clone()));
    Ok(client)
}

fn status_error(status: reqwest::StatusCode) -> ProviderError {
    let kind = match status.as_u16() {
        400 | 404 | 409 | 422 => ProviderErrorKind::InvalidRequest,
        401 => ProviderErrorKind::Unauthorized,
        403 => ProviderErrorKind::PermissionDenied,
        413 => ProviderErrorKind::MessageTooBig,
        429 => ProviderErrorKind::RateLimited,
        500..=599 => ProviderErrorKind::Unavailable,
        _ => ProviderErrorKind::Protocol,
    };
    err(kind, UpstreamSendState::Sent).with_status(status.as_u16())
}

fn retry_after(headers: &HeaderMap) -> Option<Duration> {
    let value = headers.get(reqwest::header::RETRY_AFTER)?.to_str().ok()?.trim();
    value
        .parse::<u64>()
        .ok()
        .map(|secs| Duration::from_secs(secs.clamp(1, 3_600)))
}

async fn bounded_body(response: reqwest::Response, limit: usize) -> Result<Vec<u8>, ProviderError> {
    if response
        .content_length()
        .is_some_and(|len| len > limit as u64)
    {
        return Err(err(ProviderErrorKind::Protocol, UpstreamSendState::Sent));
    }
    let mut stream = response.bytes_stream();
    let mut out = Vec::new();
    while let Some(chunk) = stream.next().await {
        let chunk = chunk.map_err(|_| err(ProviderErrorKind::Transport, UpstreamSendState::Sent))?;
        if chunk.len() > limit.saturating_sub(out.len()) {
            return Err(err(ProviderErrorKind::Protocol, UpstreamSendState::Sent));
        }
        out.extend_from_slice(&chunk);
    }
    Ok(out)
}

async fn fetch_models(
    account: &ProviderAccount,
    credential: &ApiKeyCredential,
) -> Result<Vec<UpstreamModelId>, ProviderError> {
    let url = endpoint_url(credential, "models")?;
    let response = build_account_client(account, &url)
        .await?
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
        let mut failure = status_error(response.status());
        if let Some(delay) = retry_after(response.headers()) {
            failure = failure.with_retry_after(delay);
        }
        return Err(failure);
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
    if payload.protocol() != "openai" {
        return Err(unsupported_req());
    }
    let body = payload.body();
    validate_xai_api_body(body)?;
    let mut body = body.clone();
    let model = request
        .candidate()
        .upstream_model()
        .ok_or_else(unsupported_req)?;
    body.insert("model".into(), Value::String(model.as_str().to_owned()));
    body.insert("stream".into(), Value::Bool(true));
    Ok(body)
}

fn validate_xai_api_body(body: &Map<String, Value>) -> Result<(), ProviderError> {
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
            if !matches!(
                kind,
                "function" | "web_search" | "web_search_preview" | "x_search" | "code_execution" | "mcp"
            ) {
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
    Ok(())
}

fn evaluate_pricing(
    model: &str,
    usage: &Usage,
    service_tier: Option<&str>,
    pricing: Option<&ModelPriceOverride>,
) -> Option<CalculatedCostBreakdown> {
    if usage.image_input_tokens.is_some_and(|v| v > 0)
        || usage.image_output_tokens.is_some_and(|v| v > 0)
    {
        return None;
    }
    let input = usage.input_tokens?;
    let output = usage.output_tokens?;
    let cached = usage.cached_input_tokens.unwrap_or(0);
    let written = usage.cache_write_input_tokens.unwrap_or(0);
    grok_billing_breakdown_with_override(model, input, output, cached, written, service_tier, pricing)
}

struct ResponsesSseProjector {
    sse: SseEventDecoder,
    model: String,
    response_id: String,
    added_content: BTreeMap<u32, ContentKind>,
    started: bool,
    completed: bool,
}

impl ResponsesSseProjector {
    fn new(model: &str) -> Self {
        Self {
            sse: SseEventDecoder::default(),
            model: model.to_owned(),
            response_id: format!("resp_{}", uuid::Uuid::new_v4().simple()),
            added_content: BTreeMap::new(),
            started: false,
            completed: false,
        }
    }

    fn ensure_started(&mut self, id: Option<&str>, facts: &mut Vec<GatewayEvent>) {
        if let Some(id) = id.filter(|s| !s.is_empty()) {
            self.response_id = id.to_owned();
        }
        if !self.started {
            self.started = true;
            facts.push(GatewayEvent::Started(ResponseMeta::new(
                &self.response_id,
                &self.model,
            )));
        }
    }

    fn ensure_content(&mut self, index: u32, kind: ContentKind, facts: &mut Vec<GatewayEvent>) {
        if self.added_content.insert(index, kind).is_none() {
            facts.push(GatewayEvent::ContentAdded(ContentItem::new(index, kind)));
        }
    }

    fn push(
        &mut self,
        chunk: &[u8],
        requested_tier: Option<&str>,
        explicit_pricing: Option<&ModelPriceOverride>,
    ) -> Result<Vec<ProviderEvent>, ProviderError> {
        let frames = self
            .sse
            .push(chunk)
            .map_err(|_| err(ProviderErrorKind::Protocol, UpstreamSendState::Sent))?;
        self.project_frames(frames, requested_tier, explicit_pricing)
    }

    fn finish(
        &mut self,
        requested_tier: Option<&str>,
        explicit_pricing: Option<&ModelPriceOverride>,
    ) -> Result<Vec<ProviderEvent>, ProviderError> {
        let frames = self
            .sse
            .finish()
            .map_err(|_| err(ProviderErrorKind::Protocol, UpstreamSendState::Sent))?;
        self.project_frames(frames, requested_tier, explicit_pricing)
    }

    fn project_frames(
        &mut self,
        frames: Vec<SseEvent>,
        requested_tier: Option<&str>,
        explicit_pricing: Option<&ModelPriceOverride>,
    ) -> Result<Vec<ProviderEvent>, ProviderError> {
        let mut out = Vec::with_capacity(frames.len());
        for frame in frames {
            let trimmed = frame.data.trim();
            if trimmed.is_empty() || trimmed == "[DONE]" {
                continue;
            }
            let data: Value = serde_json::from_str(trimmed)
                .map_err(|_| err(ProviderErrorKind::Protocol, UpstreamSendState::Sent))?;
            let event_type = frame
                .event
                .as_deref()
                .or_else(|| data.get("type").and_then(Value::as_str))
                .unwrap_or("");
            let wire = ProtocolWireEvent::json("openai", frame.event.clone(), data.clone())
                .map_err(|_| err(ProviderErrorKind::Protocol, UpstreamSendState::Sent))?;
            let mut facts = Vec::new();
            match event_type {
                "response.created" => {
                    let id = data.pointer("/response/id").and_then(Value::as_str);
                    self.ensure_started(id, &mut facts);
                }
                "response.output_text.delta" => {
                    self.ensure_started(None, &mut facts);
                    if let Some(delta) = data.get("delta").and_then(Value::as_str) {
                        let idx = data
                            .get("output_index")
                            .and_then(Value::as_u64)
                            .and_then(|v| u32::try_from(v).ok())
                            .unwrap_or(0);
                        self.ensure_content(idx, ContentKind::Text, &mut facts);
                        facts.push(GatewayEvent::TextDelta(TextDelta {
                            content_index: idx,
                            text: delta.to_owned(),
                        }));
                    }
                }
                "response.reasoning_summary_text.delta" | "response.reasoning_text.delta" => {
                    self.ensure_started(None, &mut facts);
                    if let Some(delta) = data.get("delta").and_then(Value::as_str) {
                        let idx = data
                            .get("output_index")
                            .and_then(Value::as_u64)
                            .and_then(|v| u32::try_from(v).ok())
                            .unwrap_or(0);
                        self.ensure_content(idx, ContentKind::Reasoning, &mut facts);
                        facts.push(GatewayEvent::ReasoningDelta(ReasoningDelta {
                            content_index: idx,
                            text: delta.to_owned(),
                        }));
                    }
                }
                "response.function_call_arguments.delta" => {
                    self.ensure_started(None, &mut facts);
                    if let Some(delta) = data.get("delta").and_then(Value::as_str) {
                        let idx = data
                            .get("output_index")
                            .and_then(Value::as_u64)
                            .and_then(|v| u32::try_from(v).ok())
                            .unwrap_or(0);
                        let call_id = data
                            .get("item_id")
                            .and_then(Value::as_str)
                            .unwrap_or("fc");
                        self.ensure_content(idx, ContentKind::ToolCall, &mut facts);
                        facts.push(GatewayEvent::ToolCallDelta(ToolCallDelta {
                            content_index: idx,
                            call_id: call_id.to_owned(),
                            name: None,
                            arguments_delta: delta.to_owned(),
                        }));
                    }
                }
                "response.completed" | "response.incomplete" => {
                    let id = data.pointer("/response/id").and_then(Value::as_str);
                    self.ensure_started(id, &mut facts);
                    if let Some(response) = data.get("response")
                        && let Some(usage) = parse_xai_usage(response)
                    {
                        let tier = response
                            .get("service_tier")
                            .and_then(Value::as_str)
                            .or(requested_tier);
                        if let Some(cost) =
                            evaluate_pricing(&self.model, &usage, tier, explicit_pricing)
                        {
                            facts.push(GatewayEvent::CalculatedCost(cost.calculated_cost()));
                        }
                        facts.push(GatewayEvent::Usage(usage));
                    }
                    let reason = if event_type == "response.incomplete" {
                        FinishReason::Length
                    } else {
                        FinishReason::Stop
                    };
                    self.completed = true;
                    facts.push(GatewayEvent::Completed(
                        ResponseMeta::new(&self.response_id, &self.model).with_finish_reason(reason),
                    ));
                }
                "response.failed" | "error" => {
                    return Err(err(
                        ProviderErrorKind::Unavailable,
                        UpstreamSendState::Sent,
                    ));
                }
                _ => {}
            }
            out.push(ProviderEvent::canonical_with_wire(facts, wire));
        }
        Ok(out)
    }
}

fn parse_xai_usage(response: &Value) -> Option<Usage> {
    let raw = response.get("usage")?.as_object()?;
    let input = raw.get("input_tokens").and_then(Value::as_u64);
    let output = raw.get("output_tokens").and_then(Value::as_u64);
    let total = raw
        .get("total_tokens")
        .and_then(Value::as_u64)
        .or_else(|| input.zip(output).and_then(|(i, o)| i.checked_add(o)));
    let cached = raw
        .get("input_tokens_details")
        .and_then(|v| v.get("cached_tokens"))
        .and_then(Value::as_u64)
        .or(Some(0));
    let reasoning = raw
        .get("output_tokens_details")
        .and_then(|v| v.get("reasoning_tokens"))
        .and_then(Value::as_u64);
    Some(Usage {
        input_tokens: input,
        output_tokens: output,
        total_tokens: total,
        cached_input_tokens: cached,
        cache_write_input_tokens: Some(0),
        reasoning_output_tokens: reasoning,
        image_input_tokens: Some(0),
        image_output_tokens: Some(0),
    })
}

impl XaiApiProvider {
    async fn account(&self, id: &ProviderAccountId) -> Result<ProviderAccount, ProviderError> {
        self.ports
            .accounts()
            .get_account(id)
            .await
            .map_err(|_| infra_error())?
            .filter(|account| account.provider() == &self.kind)
            .ok_or_else(|| err(ProviderErrorKind::NoEligibleAccount, UpstreamSendState::NotSent))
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
            .map_err(|_| infra_error())?;
        let credential = ApiKeyCredential::decode(loaded.credential.expose_to_provider())?;
        let models = tokio::time::timeout(
            Duration::from_secs(30),
            fetch_models(account, &credential),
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

    async fn record_failure(&self, account: &ProviderAccount, failure: &ProviderError) {
        if failure.send_state() == UpstreamSendState::NotSent {
            return;
        }
        let update = async {
            match failure.kind() {
                ProviderErrorKind::Unauthorized => self
                    .write_state(account, CredentialState::Invalid, false)
                    .await
                    .map(|_| ()),
                ProviderErrorKind::RateLimited => {
                    let delay = failure
                        .retry_after()
                        .unwrap_or(Duration::from_secs(1))
                        .clamp(Duration::from_secs(1), Duration::from_secs(3_600));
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
                _ => Ok(()),
            }
        };
        let _ = tokio::time::timeout(Duration::from_secs(2), update).await;
    }

    async fn record_success(&self, account: &ProviderAccount, diagnostic: bool) {
        let update = async {
            if !self
                .write_state(account, CredentialState::Ready, diagnostic)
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
        let _ = tokio::time::timeout(Duration::from_secs(2), update).await;
    }

    async fn write_state(
        &self,
        account: &ProviderAccount,
        state: CredentialState,
        diagnostic: bool,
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
        if current.credential_state() != state {
            self.ports
                .accounts()
                .apply_state_change(AccountStateChange {
                    account_id: current.id().clone(),
                    expected_revision: current.revision(),
                    expected_state: (state == CredentialState::Ready && !diagnostic)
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

struct SelectedAccount {
    account: ProviderAccount,
    credential: ApiKeyCredential,
    _guard: Box<dyn ProviderLeaseGuard>,
}

struct XaiApiScheduler {
    provider: Arc<XaiApiProvider>,
}

#[async_trait]
impl AccountScheduler for XaiApiScheduler {
    async fn schedule(
        self: Arc<Self>,
        request: ProviderRequest,
        context: AttemptContext,
    ) -> Result<ScheduledProviderAttempt, ProviderError> {
        if request.candidate().provider() != &self.provider.kind
            || !matches!(request.operation(), Operation::Generate(_))
        {
            return Err(denied_req());
        }
        let model = request
            .candidate()
            .upstream_model()
            .cloned()
            .ok_or_else(denied_req)?;
        if matches!(
            context.upstream_adapter(&self.provider.kind, &model)?,
            UpstreamAdapterSelection::Native
        ) {
            encode_xai_api_request(&request)?;
        }
        let selected = tokio::select! {
            biased;
            _ = context.cancellation().cancelled() => return Err(err(ProviderErrorKind::Cancelled, UpstreamSendState::NotSent)),
            _ = context.deadline().wait() => return Err(err(ProviderErrorKind::Timeout, UpstreamSendState::NotSent)),
            selected = self.select(&request, &context, &model) => selected?,
        };
        let account_id = selected.account.id().clone();
        let adapter =
            context.upstream_adapter_for_account(&self.provider.kind, &model, &account_id)?;
        let selected = Arc::new(selected);
        let provider = Arc::clone(&self.provider);
        let kind = provider.kind.clone();
        let operation = request.operation().clone();
        let candidate = request.candidate().clone();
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
                                    return Err(denied_req());
                                }
                                if let Some(adapter) = adapter {
                                    return run_managed_adapter(
                                        provider,
                                        selected,
                                        model,
                                        terminal_context,
                                        operation,
                                        headers,
                                        adapter,
                                    );
                                }
                                let body = encode_xai_api_request(&ProviderRequest::new(
                                    operation, candidate,
                                ))?;
                                run_native_stream(
                                    provider,
                                    selected,
                                    model,
                                    terminal_context,
                                    body,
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

impl XaiApiScheduler {
    async fn select(
        &self,
        request: &ProviderRequest,
        context: &AttemptContext,
        model: &UpstreamModelId,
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
            None => request
                .candidate()
                .account_scope()
                .account_ids_for_model(&self.provider.kind, model.as_str())
                .cloned()
                .collect(),
        };
        'refresh: loop {
            let mut accounts = Vec::new();
            for account in self.provider.accounts(Some(&account_ids)).await? {
                if context
                    .required_account()
                    .is_some_and(|req_id| req_id != account.id())
                    || (!context.is_diagnostic_required_account()
                        && !request
                            .candidate()
                            .account_scope()
                            .allows_model(account.id(), model.as_str()))
                    || !account.model_access().allows(model.as_str())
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
                policy: context.account_selection_policy(),
                now: SystemTime::now(),
                excluded_accounts: context.excluded_accounts().clone(),
                busy_accounts: BTreeSet::new(),
                preferred_account: None,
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
                        return Err(infra_error());
                    }
                    Err(_) => return Err(denied_req()),
                };
                let Some(selection) = selection else {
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

fn run_native_stream(
    provider: Arc<XaiApiProvider>,
    selected: Arc<SelectedAccount>,
    model: UpstreamModelId,
    context: AttemptContext,
    body: Map<String, Value>,
    headers: Vec<MiddlewareHeader>,
) -> Result<ProviderStream, ProviderError> {
    let metadata = ProviderCallMetadata::new(
        provider.kind.clone(),
        model.clone(),
        selected.account.id().clone(),
        UpstreamTransport::new("http")
            .map_err(|_| err(ProviderErrorKind::Protocol, UpstreamSendState::NotSent))?,
    )
    .with_account_snapshot(Some(AccountHistorySnapshot::from_account(
        &selected.account,
    )));
    let lease = Arc::clone(&selected);
    let feedback = provider.ports.account_feedback();
    let events = async_stream::try_stream! {
        let _capacity = provider.network_capacity.clone().try_acquire_owned().map_err(|_| {
            err(ProviderErrorKind::AccountCapacityUnavailable, UpstreamSendState::NotSent)
        })?;
        let endpoint = endpoint_url(&selected.credential, "responses")?;
        let mut outgoing_headers = HeaderMap::new();
        outgoing_headers.insert(reqwest::header::ACCEPT, HeaderValue::from_static("text/event-stream"));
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
        let requested_service_tier = body
            .get("service_tier")
            .and_then(Value::as_str)
            .map(str::to_owned);
        let bytes = serde_json::to_vec(&body).map(Bytes::from).map_err(|_| invalid_req())?;
        let mut prepared = OutboundRequest {
            target: OutboundTarget::Http {
                method: reqwest::Method::POST,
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
            Some(model.as_str().to_owned()),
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
        let client = build_account_client(&selected.account, &url).await?;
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
            elapsed_ms(context.timing_started_at()),
            requested_service_tier.as_deref(),
        )?;
        yield ProviderEvent::observation(observation.clone());
        if !response.status().is_success() {
            let mut failure = status_error(response.status());
            if let Some(delay) = retry_after(response.headers()) {
                failure = failure.with_retry_after(delay);
            }
            provider.record_failure(&selected.account, &failure).await;
            Err(failure)?;
        }
        let mut projector = ResponsesSseProjector::new(model.as_str());
        let mut stream = response.bytes_stream();
        let explicit_pricing = context
            .pricing()
            .get(provider.kind.as_str())
            .and_then(|models| models.get(model.as_str()));
        loop {
            let next = tokio::select! {
                biased;
                _ = context.cancellation().cancelled() => Err(err(ProviderErrorKind::Cancelled, UpstreamSendState::Sent)),
                _ = context.deadline().wait() => Err(err(ProviderErrorKind::Timeout, UpstreamSendState::Sent)),
                next = tokio::time::timeout(Duration::from_secs(300), stream.next()) => {
                    next.map_err(|_| err(ProviderErrorKind::Timeout, UpstreamSendState::Sent))
                }
            }?;
            let eof = next.is_none();
            let projected = match next {
                Some(chunk) => {
                    let chunk = chunk.map_err(|_| err(ProviderErrorKind::Transport, UpstreamSendState::Sent))?;
                    projector.push(&chunk, requested_service_tier.as_deref(), explicit_pricing)?
                }
                None => projector.finish(requested_service_tier.as_deref(), explicit_pricing)?,
            };
            if observe_xai_api_timings(&mut observation, &projected, context.timing_started_at()) {
                yield ProviderEvent::observation(observation.clone());
            }
            for event in projected {
                yield event;
            }
            if projector.completed {
                provider
                    .record_success(&selected.account, context.is_diagnostic_required_account())
                    .await;
                break;
            }
            if eof {
                Err(err(ProviderErrorKind::Protocol, UpstreamSendState::Sent))?;
            }
        }
    };
    Ok(ProviderStream::new(metadata, events, lease).with_account_feedback(feedback))
}

fn elapsed_ms(started_at: Instant) -> u64 {
    u64::try_from(started_at.elapsed().as_millis()).unwrap_or(u64::MAX)
}

fn build_xai_api_observation(
    response: &reqwest::Response,
    headers_ms: u64,
    service_tier: Option<&str>,
) -> Result<ProviderResponseObservation, ProviderError> {
    let transport = UpstreamTransport::new("http")
        .map_err(|_| err(ProviderErrorKind::Protocol, UpstreamSendState::Sent))?;
    let version = match response.version() {
        reqwest::Version::HTTP_09 => UpstreamHttpVersion::Http09,
        reqwest::Version::HTTP_10 => UpstreamHttpVersion::Http10,
        reqwest::Version::HTTP_11 => UpstreamHttpVersion::Http11,
        reqwest::Version::HTTP_2 => UpstreamHttpVersion::Http2,
        reqwest::Version::HTTP_3 => UpstreamHttpVersion::Http3,
        _ => UpstreamHttpVersion::Unknown,
    };
    let mut observation = ProviderResponseObservation::new(transport)
        .with_status_code(response.status().as_u16())
        .with_http_version(version)
        .with_timings(ProviderResponseTimings {
            headers_ms: Some(headers_ms),
            ..ProviderResponseTimings::default()
        });
    if let Some(request_id) = ["x-request-id", "request-id"].into_iter().find_map(|name| {
        response
            .headers()
            .get(name)
            .and_then(|v| v.to_str().ok())
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(str::to_owned)
    }) {
        observation = observation.with_request_id(OpaqueUpstreamValue::new(request_id));
    }
    if let Some(tier) = service_tier {
        observation = observation.with_service_tier_if_valid(tier.to_owned());
    }
    Ok(observation)
}

fn observe_xai_api_timings(
    observation: &mut ProviderResponseObservation,
    events: &[ProviderEvent],
    started_at: Instant,
) -> bool {
    if events.is_empty() {
        return false;
    }
    let previous = observation.timings();
    let mut timings = previous;
    let ms = elapsed_ms(started_at);
    timings.first_event_ms.get_or_insert(ms);
    for fact in events.iter().flat_map(ProviderEvent::canonical_facts) {
        match fact {
            GatewayEvent::ReasoningDelta(delta) if !delta.text.is_empty() => {
                timings.first_reasoning_ms.get_or_insert(ms);
                timings.first_token_ms.get_or_insert(ms);
            }
            GatewayEvent::TextDelta(delta) if !delta.text.is_empty() => {
                timings.first_text_ms.get_or_insert(ms);
                timings.first_token_ms.get_or_insert(ms);
            }
            GatewayEvent::ToolCallDelta(delta) if !delta.arguments_delta.is_empty() => {
                timings.first_token_ms.get_or_insert(ms);
            }
            _ => {}
        }
    }
    if timings == previous {
        return false;
    }
    *observation = observation.clone().with_timings(timings);
    true
}

fn api_currency_cost(money: Money) -> Result<CurrencyCost, ProviderAdminError> {
    Ok(CurrencyCost {
        currency: money.currency().as_str().to_owned(),
        amount: money
            .amount()
            .canonical()
            .parse::<DecimalAmount>()
            .map_err(|_| ProviderAdminError::new(ProviderAdminErrorKind::Unavailable))?,
    })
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
                .pricing()
                .get(self.provider.kind.as_str())
                .and_then(|models| models.get(self.model.as_str())),
        )
        .map(|b| b.calculated_cost())
    }
    fn record_failure(&self, failure: ProviderError) -> BoxFuture<'_, ProviderError> {
        Box::pin(async move {
            self.provider
                .record_failure(&self.selected.account, &failure)
                .await;
            failure
        })
    }
}

fn run_managed_adapter(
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
    let mut upstream = adapter.execute(UpstreamAdapterInvocation {
        operation,
        headers,
        context: context.clone(),
        metadata: metadata.clone(),
        account: connection,
    });
    let feedback = provider.ports.account_feedback();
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
                    .record_success(&selected.account, context.is_diagnostic_required_account())
                    .await;
            }
            yield event;
            if completed {
                break;
            }
        }
    };
    Ok(ProviderStream::new(metadata, events, lease).with_account_feedback(feedback))
}

#[async_trait]
impl Provider for XaiApiProvider {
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
        let mut models = BTreeMap::<UpstreamModelId, BTreeSet<ProviderAccountId>>::new();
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
        let catalogs = futures::stream::iter(accounts)
            .map(|account| async move {
                self.catalog(&account, false)
                    .await
                    .map(|c| (account.id().clone(), c))
            })
            .buffer_unordered(4)
            .try_collect::<Vec<_>>()
            .await?;
        for (account, catalog) in catalogs {
            for model in catalog.models {
                models.entry(model).or_default().insert(account.clone());
            }
        }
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
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct RotationDoc {
    base_url: String,
    transport: String,
    api_key: Option<String>,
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
        self.catalogs.lock().await.remove(account_id);
        self.generation.fetch_add(1, Ordering::Relaxed);
    }
    async fn account_facts_changed(&self, account_ids: &[ProviderAccountId]) {
        let mut catalogs = self.catalogs.lock().await;
        for id in account_ids {
            catalogs.remove(id);
        }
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
        let (Some(input_tokens), Some(output_tokens)) = (input.input_tokens, input.output_tokens)
        else {
            return Ok(None);
        };
        let Some(breakdown) = grok_billing_breakdown_with_tier(
            &input.upstream_model_id,
            input_tokens,
            output_tokens,
            input.cached_input_tokens.unwrap_or_default(),
            input.service_tier.as_deref(),
        ) else {
            return Ok(None);
        };
        let total_amount = api_currency_cost(breakdown.total_amount())?;
        if total_amount != input.total {
            return Ok(None);
        }
        Ok(Some(CalculatedBillingBreakdown {
            long_context_billing_applied: false,
            image: None,
            custom_multiplier_bps: breakdown.custom_multiplier_bps(),
            input_amount: api_currency_cost(breakdown.input_amount())?,
            output_amount: api_currency_cost(breakdown.output_amount())?,
            cache_read_amount: api_currency_cost(breakdown.cache_read_amount())?,
            cache_write_amount: api_currency_cost(breakdown.cache_write_amount())?,
            standard_amount: api_currency_cost(breakdown.standard_amount())?,
            total_amount,
            input_price_per_million: api_currency_cost(breakdown.input_price_per_million())?,
            output_price_per_million: api_currency_cost(breakdown.output_price_per_million())?,
            cache_read_price_per_million: api_currency_cost(
                breakdown.cache_read_price_per_million(),
            )?,
            cache_write_price_per_million: api_currency_cost(
                breakdown.cache_write_price_per_million(),
            )?,
            service_tier: breakdown.service_tier().map(str::to_owned),
            multiplier_percent: breakdown.multiplier_percent(),
        }))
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
        ))
    }
    async fn preview_import_models(
        &self,
        command: PrepareCredentialImport,
    ) -> Result<ProviderModels, ProviderAdminError> {
        let _slot = self
            .catalog_capacity
            .try_acquire()
            .map_err(|_| ProviderAdminError::new(ProviderAdminErrorKind::Unavailable))?;
        let prepared = self.prepare_import(command).await?;
        let entry = prepared.credentials.into_iter().next().ok_or_else(admin_invalid)?;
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
        let models = tokio::time::timeout(
            Duration::from_secs(30),
            fetch_models(&account, &credential),
        )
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
            base_url: imported.base_url,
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
        if rotation.transport != "http" {
            return Err(admin_unsupported());
        }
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
        let credential = ApiKeyCredential {
            schema_version: 1,
            api_key: rotation.api_key.unwrap_or(current.api_key),
            base_url: rotation.base_url,
        };
        credential.validate().map_err(|_| admin_invalid())?;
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
                preserve_credential_state: true,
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
