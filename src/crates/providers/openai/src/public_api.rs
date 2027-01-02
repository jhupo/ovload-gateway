//! Native `openai_api` (standard & OpenAI-compatible API Key) provider inside `provider-openai`.
//!
//! Directly reuses `provider-openai`'s Rustls custom-CA builder, `CodexCanonicalDecoder`,
//! and privacy policy engine without cross-provider crate coupling.

use std::borrow::Cow;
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
    AccountScheduler, Provider, ProviderCallMetadata, ProviderRequest,
    ProviderRequestObservation, ProviderStream, ScheduledProviderAttempt,
};
use ovload_core::engine::upstream_adapter::{
    UpstreamAccountConnection, UpstreamAdapter, UpstreamAdapterInvocation, UpstreamAdapterSelection,
};
use ovload_core::error::{ProviderError, ProviderErrorKind};
use ovload_core::event::{
    GatewayEvent, ProtocolWireEvent, ProviderEvent, ProviderResponseHeader,
    ProviderResponseObservation, ProviderResponseTimings, ResponseMeta, UpstreamHttpVersion,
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
use ovload_core::settings::privacy::{
    CodexPrivacyPolicy, CompiledPrivacyPolicy, PrivacyError, PrivacyPreviewRequest,
    PrivacyPreviewResult,
};
use ovload_core::upstream::{OpaqueUpstreamValue, UpstreamSendState, UpstreamTransport};
use ovload_protocol::openai::chat::{ChatResponsesStream, NativeGeneration, UpstreamProtocol};
use reqwest::header::{HeaderMap, HeaderName, HeaderValue};
use reqwest::{Client, Url};
use serde::{Deserialize, Serialize};
use serde_json::{Map, Value};
use sha2::{Digest, Sha256};
use tokio::sync::{Mutex, Semaphore};

use crate::OpenAiInitializeError;
use crate::transport::canonical::{
    CodexCanonicalDecoder, CodexCanonicalError, CodexCanonicalOutcome,
};
use crate::transport::privacy;
use crate::transport::tls::build_reqwest_client_with_custom_ca;
use crate::transport::usage::{OpenAiBillingUsage, openai_billing_breakdown_with_override};

const OPENAI_API_PROVIDER_NAME: &str = "openai_api";
const MAX_CACHED_CATALOGS: usize = 2_048;
const MAX_MODELS: usize = 2_048;
const MAX_CACHED_CLIENTS: usize = 1_024;
const CLIENT_CACHE_TTL: Duration = Duration::from_secs(300);

/// Initialized `openai_api` (standard API Key) provider bundle.
pub struct OpenAiApiBundle {
    provider: Arc<OpenAiApiProvider>,
}

impl OpenAiApiBundle {
    #[must_use]
    pub fn core_provider(&self) -> Arc<dyn Provider> {
        Arc::clone(&self.provider) as Arc<dyn Provider>
    }

    #[must_use]
    pub fn admin_provider(&self) -> Arc<dyn ProviderAdmin> {
        Arc::clone(&self.provider) as Arc<dyn ProviderAdmin>
    }
}

/// Construct the native `openai_api` provider inside `provider-openai`.
pub fn initialize_openai_api(
    ports: ProviderStorePorts,
) -> Result<OpenAiApiBundle, OpenAiInitializeError> {
    let kind = ProviderKind::new(OPENAI_API_PROVIDER_NAME)
        .map_err(|_| OpenAiInitializeError::InvalidProviderKind)?;
    Ok(OpenAiApiBundle {
        provider: Arc::new(OpenAiApiProvider {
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

struct OpenAiApiProvider {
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
struct OpenAiApiCredential {
    schema_version: u32,
    api_key: String,
    base_url: String,
    #[serde(default)]
    upstream_protocol: UpstreamProtocol,
}

impl OpenAiApiCredential {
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

fn normalize_remote_dns_proxy(raw: &str) -> Cow<'_, str> {
    if let Some(rest) = raw
        .strip_prefix("socks5://")
        .or_else(|| raw.strip_prefix("SOCKS5://"))
    {
        Cow::Owned(format!("socks5h://{rest}"))
    } else {
        Cow::Borrowed(raw)
    }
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
    crate::transport::endpoints::normalize_responses_api_base_path(&mut url);
    Ok(url)
}

fn endpoint_url(credential: &OpenAiApiCredential, suffix: &str) -> Result<Url, ProviderError> {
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
    build_account_transport(account, url, false).await
}

async fn build_account_transport(
    account: &ProviderAccount,
    url: &Url,
    websocket: bool,
) -> Result<Client, ProviderError> {
    let host = url.host_str().ok_or_else(invalid_req)?;
    let port = url.port_or_known_default().ok_or_else(invalid_req)?;
    let mut key_hasher = Sha256::new();
    key_hasher.update([u8::from(websocket)]);
    key_hasher.update(account.id().as_str().as_bytes());
    key_hasher.update(b"|");
    key_hasher.update(host.as_bytes());
    key_hasher.update(b":");
    key_hasher.update(port.to_string().as_bytes());

    let mut builder = Client::builder()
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

    let official = host == "api.openai.com" && port == 443;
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
        builder = builder.local_address(proxy.ip_family().local_address());
        builder =
            builder.proxy(reqwest::Proxy::all(normalized.as_ref()).map_err(|_| infra_error())?);
        key_hasher.update(normalized.as_bytes());
        key_hasher.update(proxy.ip_family().as_str().as_bytes());
    }

    type ClientPool = StdMutex<HashMap<String, (Instant, Instant, Client)>>;
    static CLIENTS: OnceLock<ClientPool> = OnceLock::new();
    let pool = CLIENTS.get_or_init(|| StdMutex::new(HashMap::new()));
    if websocket {
        builder = builder.http1_only();
    }
    let key = sha256_hex(&key_hasher.finalize());
    let now = Instant::now();
    {
        let mut guard = pool
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        if let Some((expires_at, last_used, client)) = guard.get_mut(&key)
            && *expires_at > now
        {
            *last_used = now;
            return Ok(client.clone());
        }
    }

    let client = build_reqwest_client_with_custom_ca(builder).map_err(|_| infra_error())?;
    let mut guard = pool
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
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

async fn status_error(response: reqwest::Response) -> ProviderError {
    use ovload_protocol::http::{
        MAX_RELAY_ERROR_BODY_BYTES, relay_has_hard_quota, relay_retry_after,
        relay_status_may_report_hard_quota,
    };

    let status = response.status();
    let retry_after = relay_retry_after(response.headers());
    let body = if relay_status_may_report_hard_quota(status) {
        tokio::time::timeout(
            Duration::from_secs(2),
            bounded_body(response, MAX_RELAY_ERROR_BODY_BYTES),
        )
        .await
        .ok()
        .and_then(Result::ok)
    } else {
        None
    };
    let hard_quota = body.as_deref().is_some_and(relay_has_hard_quota);
    let error = ProviderError::from_relay_http_status(status, hard_quota, retry_after);
    if error.kind() == ProviderErrorKind::PermissionDenied
        && body.and_then(|body| serde_json::from_slice::<Value>(&body).ok()).is_some_and(|body| {
            let detail = body.get("error").filter(|error| error.is_object()).unwrap_or(&body);
            crate::provider::is_cyber_policy_code(detail.get("code").and_then(Value::as_str))
        })
    {
        return error.with_upstream_code(OpaqueUpstreamValue::new("cyber_policy"));
    }
    error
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
        let chunk =
            chunk.map_err(|_| err(ProviderErrorKind::Transport, UpstreamSendState::Sent))?;
        if chunk.len() > limit.saturating_sub(out.len()) {
            return Err(err(ProviderErrorKind::Protocol, UpstreamSendState::Sent));
        }
        out.extend_from_slice(&chunk);
    }
    Ok(out)
}

async fn fetch_models(
    account: &ProviderAccount,
    credential: &OpenAiApiCredential,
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
        return Err(status_error(response).await);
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

struct NativeApiRequest {
    path: &'static str,
    body: NativeApiBody,
    native_stream: Option<bool>,
}

enum NativeApiBody {
    Json(Map<String, Value>),
    Audio(ProviderHttpRequest),
    RealtimeCredential(ProviderHttpRequest),
}

fn realtime_credential_path(endpoint: &str) -> Option<&'static str> {
    match endpoint {
        "realtime-sessions" => Some("realtime/sessions"),
        "realtime-client-secrets" => Some("realtime/client_secrets"),
        _ => None,
    }
}

#[cfg(test)]
#[test]
fn realtime_credentials_use_public_api_paths() {
    assert_eq!(
        realtime_credential_path("realtime-sessions"),
        Some("realtime/sessions")
    );
    assert_eq!(
        realtime_credential_path("realtime-client-secrets"),
        Some("realtime/client_secrets")
    );
    assert_eq!(realtime_credential_path("realtime-calls"), None);
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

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
            assert!(!protocol.prepare_native(body.as_object_mut().unwrap(), "gpt-4o"));
            assert_eq!(body["model"], "gpt-4o");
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
                let mut response = json!({"id":"resp_test", "model":"gpt-4o", "relay_extension":[1,2], "usage":usage});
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
                let mut decoder = generation_decoder("gpt-4o", &body, None, None);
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
    fn native_chat_observes_tool_calls_without_reencoding_wire() {
        use ovload_core::event::ContentKind;

        let protocol = UpstreamProtocol::ChatCompletions;
        let request = json!({"model":"gpt-4o"});
        let raw_json = Bytes::from_static(
            br#"{ "id":"chatcmpl-test", "choices":[{"message":{
            "tool_calls":[{"id":"call_test","function":{"name":"lookup","arguments":"{}"}}]},
            "finish_reason":"tool_calls"}], "relay_extension":true }"#,
        );
        let raw_sse = concat!(
            "data: {\"id\":\"chatcmpl-test\",\"choices\":[{\"index\":0,\"delta\":{\"tool_calls\":[{\"index\":0,\"id\":\"call_test\",\"function\":{\"name\":\"lookup\",\"arguments\":\"{\"}}]}}]}\r\n\r\n",
            "data: {\"id\":\"chatcmpl-test\",\"choices\":[{\"index\":0,\"delta\":{\"tool_calls\":[{\"index\":0,\"function\":{\"arguments\":\"}\"}}]},\"finish_reason\":\"tool_calls\"}]}\n\n",
            "data: [DONE]\n\n",
        ).as_bytes();
        for streaming in [false, true] {
            let mut native = NativeGeneration::new(protocol);
            let mut decoder = generation_decoder("gpt-4o", &request, None, None);
            let mut facts = Vec::new();
            if streaming {
                let mut forwarded = Vec::new();
                for chunk in raw_sse.chunks(21).map(Some).chain([None]) {
                    for frame in native.frames(chunk).unwrap() {
                        facts.extend(decoder.observe_native(native.observe_sse(&frame)).unwrap());
                        let (raw, _) = frame.into_parts();
                        let wire =
                            ProtocolWireEvent::raw_sse(protocol.wire_protocol(), Bytes::from(raw))
                                .unwrap();
                        forwarded.extend_from_slice(wire.raw_sse_frame().unwrap());
                    }
                }
                assert_eq!(forwarded, raw_sse);
            } else {
                let wire = ProtocolWireEvent::raw_json(protocol.wire_protocol(), raw_json.clone())
                    .unwrap();
                assert_eq!(wire.raw_json_body(), Some(&raw_json));
                facts.extend(
                    decoder
                        .observe_native(native.observe_json(&raw_json).unwrap())
                        .unwrap(),
                );
            }
            assert!(facts.iter().any(|fact| matches!(fact, GatewayEvent::ContentAdded(item) if item.kind() == ContentKind::ToolCall)));
            assert!(
                facts
                    .iter()
                    .any(|fact| matches!(fact, GatewayEvent::ToolCallDelta(delta)
                if delta.call_id == "call_test" && delta.name.as_deref() == Some("lookup")))
            );
            let arguments: String = facts
                .iter()
                .filter_map(|fact| match fact {
                    GatewayEvent::ToolCallDelta(delta) if delta.call_id == "call_test" => {
                        Some(delta.arguments_delta.as_str())
                    }
                    _ => None,
                })
                .collect();
            assert_eq!(arguments, "{}");
        }
    }

    #[test]
    fn native_chat_preserves_stream_options_and_raw_sse() {
        let protocol = UpstreamProtocol::ChatCompletions;
        let mut body = json!({"model":"public", "stream":true, "seed":42, "logprobs":true,
            "logit_bias":{"123":-4}, "extra_body":{"custom":true},
            "stream_options":{"include_usage":false,"future_option":true}});
        let mut expected = body.clone();
        expected["model"] = json!("gpt-4o");
        expected["stream_options"]["include_usage"] = json!(true);
        assert!(protocol.prepare_native(body.as_object_mut().unwrap(), "gpt-4o"));
        assert_eq!(body, expected);

        let raw = concat!(
            "id: relay-1\r\nretry: 1200\r\n",
            "event: relay.future\r\ndata: { \"future\": true }\r\n\r\n",
            "data: {\"id\":\"chatcmpl-test\",\"choices\":[{\"delta\":{\"content\":\"Hi\"},\"finish_reason\":\"stop\"}]}\n\n",
            "data: {\"id\":\"chatcmpl-test\",\"choices\":[],\"usage\":{\"prompt_tokens\":100,\"completion_tokens\":10,\"total_tokens\":110,\"prompt_tokens_details\":{\"cached_tokens\":20}}}\n\n",
            "data: [DONE]\n\n",
        ).as_bytes();
        let mut native = NativeGeneration::new(protocol);
        let mut decoder = generation_decoder("gpt-4o", &body, None, None);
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
        assert!(
            facts
                .iter()
                .any(|fact| matches!(fact, GatewayEvent::Usage(usage)
            if usage.input_tokens == Some(100) && usage.cached_input_tokens == Some(20)))
        );
        assert!(
            facts
                .iter()
                .any(|fact| matches!(fact, GatewayEvent::CalculatedCost(_)))
        );
        assert!(matches!(facts.last(), Some(GatewayEvent::Completed(_))));
        assert!(native.finish().is_none());
    }

    #[test]
    fn explicit_chat_protocol_uses_chat_payload_and_canonical_billing() {
        let mut credential = OpenAiApiCredential::decode(
            json!({"schema_version":1, "api_key":"test-key", "base_url":"https://relay.example/proxy/"})
                .as_object().unwrap(),
        ).unwrap();
        let body = json!({"model":"gpt-4o", "input":"Hello", "stream":false});
        for (protocol, path) in [
            (credential.upstream_protocol, "/proxy/responses"),
            (UpstreamProtocol::ChatCompletions, "/proxy/chat/completions"),
        ] {
            credential.upstream_protocol = protocol;
            assert_eq!(
                endpoint_url(&credential, protocol.endpoint())
                    .unwrap()
                    .path(),
                path
            );
            let payload = protocol
                .encode_generation(body.as_object().unwrap().clone())
                .unwrap();
            assert_eq!(payload["stream"], true);
            if protocol == UpstreamProtocol::ChatCompletions {
                assert_eq!(payload["messages"][0]["content"], "Hello");
                assert_eq!(payload["stream_options"]["include_usage"], true);
                assert!(payload.get("input").is_none());
            } else {
                assert_eq!(payload["input"], "Hello");
                assert!(payload.get("stream_options").is_none());
            }
        }

        for total in [110, 999] {
            let mut chat = ChatResponsesStream::default();
            let mut decoder = generation_decoder("gpt-4o", &body, None, None);
            let first = concat!(
                "data: {\"id\":\"chatcmpl-test\",\"model\":\"gpt-4o\",\"created\":1,",
                "\"choices\":[{\"index\":0,\"delta\":{\"content\":\"Hi\"},\"finish_reason\":\"stop\"}]}\n\n",
            );
            let (events, error) =
                map_decoder_outcome(decoder.push(&chat.convert(Some(first.as_bytes())).unwrap()));
            assert!(error.is_none());
            assert!(
                events.iter().flat_map(ProviderEvent::canonical_facts).any(
                    |fact| matches!(fact, GatewayEvent::TextDelta(delta) if delta.text == "Hi")
                )
            );
            let usage = json!({"id":"chatcmpl-test", "choices":[], "usage":{
                "prompt_tokens":100, "completion_tokens":10, "total_tokens":total,
                "prompt_tokens_details":{"cached_tokens":20}
            }});
            let terminal = format!("data: {usage}\n\ndata: [DONE]\n\n");
            let (events, error) = map_decoder_outcome(
                decoder.push(&chat.convert(Some(terminal.as_bytes())).unwrap()),
            );
            assert!(error.is_none());
            let facts = || events.iter().flat_map(ProviderEvent::canonical_facts);
            assert!(facts().any(|fact| matches!(fact, GatewayEvent::Completed(_))));
            assert!(facts().any(|fact| matches!(fact, GatewayEvent::Usage(usage)
                if usage.input_tokens == Some(100) && usage.output_tokens == Some(10)
                    && usage.cached_input_tokens == Some(20))));
            assert_eq!(
                facts().any(|fact| matches!(fact, GatewayEvent::CalculatedCost(_))),
                total == 110
            );
        }
    }

    #[tokio::test]
    async fn relay_http_errors_classify_replay_quota_and_retry_after() {
        use wiremock::{Mock, MockServer, ResponseTemplate, matchers::path};

        let server = MockServer::start().await;
        let client = reqwest::Client::new();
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
            let error = status_error(response).await;
            assert_eq!(error.send_state(), UpstreamSendState::Sent);
            assert_eq!(error.replay_is_safe(), matches!(status, 401 | 403 | 429));
            assert_eq!(error.kind(), kind);
            assert_eq!(crate::provider::is_account_permission_denial(&error), status == 403 && body.is_empty());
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
            let credential = OpenAiApiCredential {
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
            .apply(OpenAiApiCredential {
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
    fn in_band_rate_limit_is_not_replay_safe() {
        let mut decoder = generation_decoder("gpt-4o", &Value::Null, None, None);
        let frames = concat!(
            "data: {\"type\":\"response.created\",\"response\":{\"id\":\"resp_test\"}}\n\n",
            "data: {\"type\":\"error\",\"status_code\":429,\"error\":{\"code\":\"rate_limit_exceeded\"}}\n\n",
        );
        let (events, error) = map_decoder_outcome(decoder.push(frames.as_bytes()));
        assert!(!events.is_empty());
        let error = error.unwrap();
        assert_eq!(error.kind(), ProviderErrorKind::RateLimited);
        assert_eq!(error.send_state(), UpstreamSendState::Sent);
        assert!(!error.replay_is_safe());
    }

    #[test]
    fn api_key_generation_only_prices_valid_usage_and_keeps_tool_fees() {
        let body = json!({"tools":[{"type":"web_search_preview"}]});
        let mut pricing = ModelPriceOverride::deleted();
        pricing.deleted = false;
        pricing.multiplier_bps = 20_000;
        for (usage, cost_ticks) in [
            (
                json!({"input_tokens":100,"output_tokens":10,"total_tokens":999}),
                None,
            ),
            (json!({"input_tokens":100,"total_tokens":100}), None),
            (json!({"output_tokens":10,"total_tokens":10}), None),
            (
                json!({"input_tokens":0,"output_tokens":0,"total_tokens":0}),
                Some(500_000_000),
            ),
        ] {
            let created = json!({"type":"response.created","response":{"id":"resp_test"}});
            let completed = json!({"type":"response.completed","response":{
                "id":"resp_test","status":"completed","usage":usage,
                "output":[{"type":"web_search_call","id":"ws_1","status":"completed","action":{"type":"search"}}]
            }});
            let frames = format!("data: {created}\n\ndata: {completed}\n\n");
            let mut decoder = generation_decoder("gpt-4o", &body, None, Some(&pricing));
            let (events, error) = map_decoder_outcome(decoder.push(frames.as_bytes()));
            assert!(error.is_none());
            let facts = || events.iter().flat_map(ProviderEvent::canonical_facts);
            assert!(facts().any(|fact| matches!(fact, GatewayEvent::Completed(_))));
            let cost = facts().find_map(|fact| match fact {
                GatewayEvent::CalculatedCost(cost) => Some(cost.total().amount().scaled()),
                _ => None,
            });
            assert_eq!(cost, cost_ticks);
        }
    }
}

fn encode_openai_api_request(
    request: &ProviderRequest,
    protocol: Option<UpstreamProtocol>,
) -> Result<NativeApiRequest, ProviderError> {
    if let Operation::Generate(generate) = request.operation()
        && let Some(protocol) = protocol
        && let Some(original) = generate.protocol_payload().http_source(match protocol {
            UpstreamProtocol::Responses => "openai",
            UpstreamProtocol::ChatCompletions => "chat_completions",
        })
    {
        let model = request
            .candidate()
            .upstream_model()
            .ok_or_else(unsupported_req)?;
        let mut body = original.clone();
        let streaming = protocol.prepare_native(&mut body, model.as_str());
        return Ok(NativeApiRequest {
            path: protocol.endpoint(),
            body: NativeApiBody::Json(body),
            native_stream: Some(streaming),
        });
    }
    let (path, mut body) = match request.operation() {
        Operation::ProviderHttp(http)
            if http.is_audio() && http.method() == ProviderHttpMethod::Post =>
        {
            let path = match http.endpoint() {
                "audio-transcriptions" => "audio/transcriptions",
                "audio-translations" => "audio/translations",
                "audio-speech" => "audio/speech",
                _ => return Err(unsupported_req()),
            };
            return Ok(NativeApiRequest {
                path,
                body: NativeApiBody::Audio(http.clone()),
                native_stream: None,
            });
        }
        Operation::ProviderHttp(http)
            if http.is_realtime_credential()
                && http.method() == ProviderHttpMethod::Post
                && http.query().is_none() =>
        {
            return Ok(NativeApiRequest {
                path: realtime_credential_path(http.endpoint()).ok_or_else(unsupported_req)?,
                body: NativeApiBody::RealtimeCredential(http.clone()),
                native_stream: None,
            });
        }
        Operation::Generate(generate) => {
            let payload = generate.protocol_payload();
            let body = match payload.protocol() {
                "openai" => payload.body().clone(),
                "claude" => ovload_protocol::claude::to_openai::messages_to_responses_request(
                    payload.body(),
                )
                .map_err(|_| invalid_req())?,
                _ => return Err(unsupported_req()),
            };
            validate_openai_api_body(&body)?;
            ("responses", body)
        }
        Operation::CountTokens(count) if count.payload().protocol() == "openai" => {
            let body = serde_json::from_slice(count.payload().body()).map_err(|_| invalid_req())?;
            ("responses/input_tokens", body)
        }
        Operation::ProviderHttp(http)
            if http.payload().protocol() == "openai"
                && http.method() == ProviderHttpMethod::Post
                && http.query().is_none() =>
        {
            let path = match http.endpoint() {
                "responses-compact" => "responses/compact",
                "embeddings" => "embeddings",
                _ => return Err(unsupported_req()),
            };
            let body = serde_json::from_slice(http.payload().body()).map_err(|_| invalid_req())?;
            (path, body)
        }
        _ => return Err(unsupported_req()),
    };
    let model = request
        .candidate()
        .upstream_model()
        .ok_or_else(unsupported_req)?;
    body.insert("model".into(), Value::String(model.as_str().to_owned()));
    if path != "responses" {
        body.remove("stream");
    }
    Ok(NativeApiRequest {
        path,
        body: NativeApiBody::Json(body),
        native_stream: None,
    })
}

fn validate_openai_api_body(body: &Map<String, Value>) -> Result<(), ProviderError> {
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
    policy: ovload_core::metering::BillingSurchargePolicy,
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
    openai_billing_breakdown_with_override(
        model,
        OpenAiBillingUsage::new(input, output, cached, written),
        service_tier,
        pricing,
        policy,
    )
}

pub(crate) fn auxiliary_usage_event(
    usage: Usage,
    model: &str,
    explicit_pricing: Option<&ModelPriceOverride>,
) -> ProviderEvent {
    let cost = evaluate_pricing(model, &usage, None, explicit_pricing, Default::default());
    let event = ProviderEvent::canonical(GatewayEvent::Usage(usage));
    match cost {
        Some(cost) => event.with_fact(GatewayEvent::CalculatedCost(cost.calculated_cost())),
        None => event,
    }
}

fn map_decoder_outcome(
    outcome: CodexCanonicalOutcome,
) -> (Vec<ProviderEvent>, Option<ProviderError>) {
    match outcome {
        CodexCanonicalOutcome::Events(events) => (events, None),
        CodexCanonicalOutcome::Failed(failure) => {
            let (events, failure, _) = failure.into_parts();
            let failure = match failure {
                CodexCanonicalError::Protocol(err) => err,
                CodexCanonicalError::Upstream(up) => {
                    let mut mapped = up
                        .explicit_status_code
                        .filter(|status| reqwest::StatusCode::from_u16(*status).is_ok())
                        .map_or_else(
                            || err(ProviderErrorKind::Unavailable, UpstreamSendState::Sent),
                            ProviderError::from_relay_status,
                        );
                    if let Some(seconds) = up.retry_after_seconds {
                        mapped = mapped.with_retry_after(Duration::from_secs(seconds.min(3_600)));
                    }
                    mapped
                }
            };
            (events, Some(failure))
        }
    }
}

impl OpenAiApiProvider {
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
        let credential = OpenAiApiCredential::decode(loaded.credential.expose_to_provider())?;
        let models =
            tokio::time::timeout(Duration::from_secs(30), fetch_models(account, &credential))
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
            let default_invalid = failure.kind() == ProviderErrorKind::Unauthorized
                || crate::provider::is_account_permission_denial(failure);
            match account.effective_api_retry_policy().classify_failure(
                failure,
                default_invalid,
                failure.relay_cooldown(),
            ) {
                ovload_core::account::ApiAccountFailureAction::Ignore => Ok(()),
                ovload_core::account::ApiAccountFailureAction::MarkInvalid => self
                    .write_state(account, CredentialState::Invalid, false)
                    .await
                    .map(|_| ()),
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
            provider = "openai",
            account_id = %account.id(),
            credential_revision = account.revision().get(),
            operation = "record_provider_failure_state",
            reason,
            "Provider credential state update failed"
        );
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
        let reason = match tokio::time::timeout(Duration::from_secs(2), update).await {
            Ok(Ok(())) => return,
            Ok(Err(())) => "write_failed",
            Err(_) => "timeout",
        };
        tracing::warn!(
            provider = "openai",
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
    credential: OpenAiApiCredential,
    _guard: Box<dyn ProviderLeaseGuard>,
}

struct OpenAiApiScheduler {
    provider: Arc<OpenAiApiProvider>,
}

#[async_trait]
impl AccountScheduler for OpenAiApiScheduler {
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
        let realtime_credential = matches!(request.operation(),
            Operation::ProviderHttp(http) if http.is_realtime_credential());
        if model.is_none() && !realtime_credential {
            return Err(denied_req());
        }
        if !generate
            || matches!(
                context.upstream_adapter(
                    &self.provider.kind,
                    model.as_ref().ok_or_else(denied_req)?
                )?,
                UpstreamAdapterSelection::Native
            )
        {
            encode_openai_api_request(&request, None)?;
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
        let middleware_model = model.as_ref().map(|value| value.as_str().to_owned());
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
                                    );
                                }
                                let request = ProviderRequest::new(operation, candidate);
                                let native = encode_openai_api_request(
                                    &request,
                                    Some(selected.credential.upstream_protocol),
                                )?;
                                let stream = run_native_stream(
                                    provider,
                                    selected,
                                    model,
                                    terminal_context,
                                    native,
                                    headers,
                                )?;
                                Ok(
                                    if let Operation::Generate(generate) = request.operation()
                                        && generate.protocol_payload().protocol() == "claude"
                                    {
                                        stream.with_json_wire_projection(
                                            "openai",
                                            "claude",
                                            ovload_protocol::claude::to_openai::responses_projector(
                                                generate.protocol_payload().body(),
                                            ),
                                        )
                                    } else {
                                        stream
                                    },
                                )
                            })
                        }),
                    )
                    .await
            }),
        ))
    }
}

impl OpenAiApiScheduler {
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
                scope
                    .account_ids_for_provider(&self.provider.kind)
                    .filter(|id| model.is_none_or(|model| scope.allows_model(id, model.as_str())))
                    .cloned()
                    .collect()
            }
        };
        let preferred = context.preferred_cache_account(request.operation(), account_ids.iter());
        let mut affinity_wait = context
            .account_selection_policy()
            .preferred_account_wait(context.deadline());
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
                    || (model.is_none()
                        && (!request
                            .candidate()
                            .account_scope()
                            .allows_model(account.id(), "gpt-realtime")
                            || !account.model_access().allows("gpt-realtime")))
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
            loop {
                let selection = match context
                    .select_account(
                        &self.provider.kind,
                        model.map(|value| value.as_str()),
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
                            OpenAiApiCredential::decode(loaded.credential.expose_to_provider())?;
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
    provider: Arc<OpenAiApiProvider>,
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
    let feedback = provider.ports.account_feedback();
    let protocol = selected.credential.upstream_protocol;
    let native = request.native_stream.is_some();
    let events = async_stream::try_stream! {
        let _capacity = provider.network_capacity.clone().try_acquire_owned().map_err(|_| {
            err(ProviderErrorKind::AccountCapacityUnavailable, UpstreamSendState::NotSent)
        })?;
        let generation = native || request.path == "responses";
        let streaming = request.native_stream.unwrap_or(generation);
        let mut endpoint = endpoint_url(&selected.credential, if generation { protocol.endpoint() } else { request.path })?;
        let mut native_generation = native.then(|| NativeGeneration::new(protocol));
        let mut chat_stream = (!native && streaming && protocol == UpstreamProtocol::ChatCompletions)
            .then(ChatResponsesStream::default);
        let audio = matches!(&request.body, NativeApiBody::Audio(_));
        let realtime_credential = matches!(&request.body, NativeApiBody::RealtimeCredential(_));
        let mut outgoing_headers = HeaderMap::new();
        outgoing_headers.insert(reqwest::header::ACCEPT, if streaming {
            HeaderValue::from_static("text/event-stream")
        } else {
            HeaderValue::from_static("application/json")
        });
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
        let (bytes, requested_service_tier, decoder) = match request.body {
            NativeApiBody::Json(body) => {
                let mut body = Value::Object(body);
                if let Some(privacy_policy) = context.privacy() {
                    privacy_policy
                        .apply(&mut body, &mut outgoing_headers, &mut None, &|| {
                            context.cancellation().is_cancelled() || context.deadline().is_elapsed()
                        })
                        .map_err(|_| invalid_req())?;
                }
                let tier = body.get("service_tier").and_then(Value::as_str).map(str::to_owned);
                let decoder = if generation {
                    let model = model.as_ref().ok_or_else(denied_req)?.as_str();
                    Some(generation_decoder(
                        model,
                        &body,
                        tier.as_deref(),
                        context.model_pricing(&provider.kind, model),
                    )
                    .with_billing_policy(ovload_core::metering::BillingSurchargePolicy::for_attempt(
                        &context,
                    )))
                } else {
                    None
                };
                if streaming && !native {
                    body = match body {
                        Value::Object(prompt) => protocol.encode_generation(prompt).map_err(|_| invalid_req()),
                        _ => Err(invalid_req()),
                    }?;
                }
                let bytes = serde_json::to_vec(&body).map(Bytes::from).map_err(|_| invalid_req())?;
                if native && bytes.len() > 8 * 1024 * 1024 {
                    Err(err(ProviderErrorKind::MessageTooBig, UpstreamSendState::NotSent))?;
                }
                (bytes, tier, decoder)
            }
            NativeApiBody::RealtimeCredential(http) => {
                let beta = http.headers().iter().find(|header| header.name() == "openai-beta");
                if let Some(beta) = beta {
                    outgoing_headers.insert("openai-beta",
                        HeaderValue::from_bytes(beta.value()).map_err(|_| invalid_req())?);
                } else if request.path == "realtime/sessions" {
                    outgoing_headers.insert("openai-beta", HeaderValue::from_static("realtime=v1"));
                }
                (http.payload().body().clone(), None, None)
            }
            NativeApiBody::Audio(http) => {
                endpoint.set_query(http.query());
                let content_type = http.headers().iter()
                    .find(|header| header.name() == "content-type")
                    .ok_or_else(invalid_req)?;
                outgoing_headers.insert(reqwest::header::CONTENT_TYPE,
                    HeaderValue::from_bytes(content_type.value()).map_err(|_| invalid_req())?);
                outgoing_headers.insert(reqwest::header::ACCEPT, HeaderValue::from_static("*/*"));
                (http.payload().body().clone(), None, None)
            }
        };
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
            model.as_ref().map(|model| model.as_str().to_owned()),
            selected.account.id().clone(),
        ) {
            prepared = pipeline.prepare(prepared).await?;
        }
        let mut final_headers = prepared.header_map()?;
        if let Some(authorization) = final_headers.get_mut(reqwest::header::AUTHORIZATION) {
            authorization.set_sensitive(true);
        }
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
        let mut observation = build_openai_api_observation(
            &response,
            elapsed_ms(context.timing_started_at()),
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
                .apply_retry_intent(status_error(response).await);
            provider.record_failure(&selected.account, &failure).await;
            Err(failure)?;
            return;
        }
        if !streaming {
            let limit = if realtime_credential {
                16 * 1024 * 1024
            } else if audio {
                32 * 1024 * 1024
            } else {
                64 * 1024 * 1024
            };
            let bytes = tokio::select! {
                biased;
                _ = context.cancellation().cancelled() => Err(err(ProviderErrorKind::Cancelled, UpstreamSendState::Sent)),
                _ = context.deadline().wait() => Err(err(ProviderErrorKind::Timeout, UpstreamSendState::Sent)),
                bytes = bounded_body(response, limit) => bytes,
            }?;
            if let Some(mut native) = native_generation {
                let mut decoder = decoder.ok_or_else(denied_req)?;
                let body = Bytes::from(bytes);
                let facts = decoder.observe_native(native.observe_json(&body).map_err(|_| protocol_sent())?)?;
                let wire = ProtocolWireEvent::raw_json(protocol.wire_protocol(), body).map_err(|_| protocol_sent())?;
                let event = ProviderEvent::canonical_with_wire(facts, wire);
                if observe_openai_api_timings(&mut observation, std::slice::from_ref(&event), context.timing_started_at()) {
                    yield ProviderEvent::observation(observation.clone());
                }
                provider.record_success(&selected.account, context.is_diagnostic_required_account()).await;
                yield event;
                return;
            }
            if realtime_credential {
                if !serde_json::from_slice::<Value>(&bytes).is_ok_and(|body| body.is_object()) {
                    Err(err(ProviderErrorKind::Protocol, UpstreamSendState::Sent))?;
                }
                provider.record_success(&selected.account, context.is_diagnostic_required_account()).await;
                let meta = ResponseMeta::for_provider_endpoint(context.request_id().as_str());
                yield ProviderEvent::canonical(GatewayEvent::Started(meta.clone()));
                let wire = ProtocolWireEvent::raw_http_body("openai", Bytes::from(bytes))
                    .map_err(|_| err(ProviderErrorKind::Protocol, UpstreamSendState::Sent))?;
                yield ProviderEvent::wire(wire);
                yield ProviderEvent::canonical(GatewayEvent::Completed(meta));
                return;
            }
            let model = model.ok_or_else(denied_req)?;
            if audio {
            let bytes = Bytes::from(bytes);
            let meta = ResponseMeta::for_provider_endpoint(context.request_id().as_str());
            yield ProviderEvent::canonical(GatewayEvent::Started(meta.clone()));
            if request.path != "audio/speech"
                && let Some(usage) = serde_json::from_slice::<Value>(&bytes)
                .ok().as_ref().and_then(auxiliary_usage)
            {
                yield auxiliary_usage_event(
                    usage, model.as_str(), context.model_pricing(&provider.kind, model.as_str()),
                );
            }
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
            provider.record_success(&selected.account, context.is_diagnostic_required_account()).await;
            yield ProviderEvent::canonical(GatewayEvent::Completed(meta));
            return;
            }
            let response: Value = serde_json::from_slice(&bytes)
                .map_err(|_| err(ProviderErrorKind::Protocol, UpstreamSendState::Sent))?;
            let valid = match request.path {
                "responses/input_tokens" => response["input_tokens"].is_u64(),
                "responses/compact" => response["output"].is_array(),
                "embeddings" => response["data"].is_array(),
                _ => false,
            };
            if !valid {
                Err(err(ProviderErrorKind::Protocol, UpstreamSendState::Sent))?;
            }
            provider
                .record_success(&selected.account, context.is_diagnostic_required_account())
                .await;
            let meta = ResponseMeta::for_provider_endpoint(context.request_id().as_str());
            yield ProviderEvent::canonical(GatewayEvent::Started(meta.clone()));
            if request.path != "responses/input_tokens"
                && let Some(usage) = auxiliary_usage(&response)
            {
                yield auxiliary_usage_event(
                    usage, model.as_str(), context.model_pricing(&provider.kind, model.as_str()),
                );
            }
            let wire = ProtocolWireEvent::raw_json("openai", Bytes::from(bytes))
                .map_err(|_| err(ProviderErrorKind::Protocol, UpstreamSendState::Sent))?;
            yield ProviderEvent::wire(wire);
            yield ProviderEvent::canonical(GatewayEvent::Completed(meta));
            return;
        }
        let mut decoder = decoder.ok_or_else(denied_req)?;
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
            let eof = chunk.is_none();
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
                    if observe_openai_api_timings(&mut observation, std::slice::from_ref(&event), context.timing_started_at()) {
                        yield ProviderEvent::observation(observation.clone());
                    }
                    yield event;
                }
                if let Some(failure) = native_failure {
                    provider.record_failure(&selected.account, &failure).await;
                    Err(failure)?;
                }
                if eof {
                    if let Some(terminal) = native.finish() {
                        let facts = decoder.observe_native([terminal])?;
                        native_completed |= facts.iter().any(|fact| matches!(fact, GatewayEvent::Completed(_)));
                        let mut facts = facts.into_iter();
                        if let Some(first) = facts.next() {
                            let event = facts.fold(ProviderEvent::canonical(first), ProviderEvent::with_fact);
                            if observe_openai_api_timings(&mut observation, std::slice::from_ref(&event), context.timing_started_at()) {
                                yield ProviderEvent::observation(observation.clone());
                            }
                            yield event;
                        }
                    }
                    if !native_completed {
                        Err(protocol_sent())?;
                    }
                    provider.record_success(&selected.account, context.is_diagnostic_required_account()).await;
                    break;
                }
                continue;
            }
            let (events, failure) = map_decoder_outcome(if let Some(chat_stream) = &mut chat_stream {
                let frames = chat_stream.convert(chunk.as_deref())
                    .map_err(|_| err(ProviderErrorKind::Protocol, UpstreamSendState::Sent))?;
                decoder.push(&frames)
            } else if let Some(chunk) = chunk {
                decoder.push(&chunk)
            } else {
                decoder.finish()
            });
            if observe_openai_api_timings(&mut observation, &events, context.timing_started_at()) {
                yield ProviderEvent::observation(observation.clone());
            }
            let completed = events
                .iter()
                .any(|e| e.canonical_facts().iter().any(|f| matches!(f, GatewayEvent::Completed(_))));
            if completed {
                provider
                    .record_success(&selected.account, context.is_diagnostic_required_account())
                    .await;
            }
            if let Some(failure) = failure.as_ref() {
                provider.record_failure(&selected.account, failure).await;
            }
            for event in events {
                yield event;
            }
            if let Some(failure) = failure {
                Err(failure)?;
            }
            if eof && !completed {
                Err(err(ProviderErrorKind::Protocol, UpstreamSendState::Sent))?;
            }
            if eof || completed {
                break;
            }
        }
    };
    let stream = ProviderStream::new(metadata, events, lease).with_account_feedback(feedback);
    Ok(if native {
        stream.with_native_wire_protocol(protocol.wire_protocol())
    } else {
        stream
    })
}

fn protocol_sent() -> ProviderError {
    err(ProviderErrorKind::Protocol, UpstreamSendState::Sent)
}

fn generation_decoder(
    model: &str,
    body: &Value,
    service_tier: Option<&str>,
    pricing: Option<&ModelPriceOverride>,
) -> CodexCanonicalDecoder {
    CodexCanonicalDecoder::new(model)
        .with_raw_sse_passthrough()
        .with_pricing(pricing.cloned())
        .with_requested_service_tier(service_tier)
        .with_request_tool_pricing(
            model,
            body.get("tools")
                .and_then(Value::as_array)
                .map(Vec::as_slice),
        )
}

pub(crate) fn auxiliary_usage(response: &Value) -> Option<Usage> {
    let usage = response.get("usage")?;
    let input = usage
        .get("input_tokens")
        .or_else(|| usage.get("prompt_tokens"))?
        .as_u64()?;
    let output = usage.get("output_tokens").map_or(Some(0), Value::as_u64)?;
    Some(Usage {
        input_tokens: Some(input),
        output_tokens: Some(output),
        total_tokens: usage.get("total_tokens").and_then(Value::as_u64),
        cached_input_tokens: usage
            .pointer("/input_tokens_details/cached_tokens")
            .and_then(Value::as_u64),
        cache_write_input_tokens: usage
            .pointer("/input_tokens_details/cache_write_tokens")
            .and_then(Value::as_u64),
        reasoning_output_tokens: usage
            .pointer("/output_tokens_details/reasoning_tokens")
            .and_then(Value::as_u64),
        ..Usage::default()
    })
}

fn elapsed_ms(started_at: Instant) -> u64 {
    u64::try_from(started_at.elapsed().as_millis()).unwrap_or(u64::MAX)
}

fn build_openai_api_observation(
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
    let processing_ms = response
        .headers()
        .get("openai-processing-ms")
        .and_then(|v| v.to_str().ok())
        .and_then(|s| s.trim().parse::<u64>().ok());
    let mut observation = ProviderResponseObservation::new(transport)
        .with_status_code(response.status().as_u16())
        .with_http_version(version)
        .with_timings(ProviderResponseTimings {
            headers_ms: Some(headers_ms),
            provider_processing_ms: processing_ms,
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

fn observe_openai_api_timings(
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

struct ManagedConnection {
    provider: Arc<OpenAiApiProvider>,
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
                .record_failure(&self.selected.account, &failure)
                .await;
            failure
        })
    }
}

fn run_managed_adapter(
    provider: Arc<OpenAiApiProvider>,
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

impl LiveGateway for OpenAiApiProvider {
    fn direct_realtime_models(&self) -> &'static [&'static str] {
        &["gpt-realtime"]
    }

    fn open_realtime<'a>(
        &'a self,
        request: DirectRealtimeRequest<'a>,
    ) -> BoxFuture<'a, Result<LiveRelay, LiveGatewayError>> {
        Box::pin(async move {
            let (loaded, lease) = ovload_realtime::select_account(
                &self.ports,
                &self.kind,
                &request,
                request.model.as_str(),
            )
            .await?;
            let credential = OpenAiApiCredential::decode(loaded.credential.expose_to_provider())
                .map_err(|_| ovload_realtime::credential_unavailable())?;
            let base = parse_base_url(&credential.base_url)
                .map_err(|_| ovload_realtime::credential_unavailable())?;
            let url =
                ovload_realtime::websocket_url(base.clone(), Some(request.model.as_str()), &[])?;
            let client = build_account_transport(&loaded.account, &base, true)
                .await
                .map_err(|_| ovload_realtime::credential_unavailable())?;
            let beta = request.openai_beta.clone().or_else(|| {
                request
                    .model
                    .as_str()
                    .starts_with("gpt-4o-realtime-preview")
                    .then(|| Bytes::from_static(b"realtime=v1"))
            });
            ovload_realtime::connect(
                client,
                url,
                &credential.api_key,
                beta.as_deref(),
                request,
                lease,
            )
            .await
        })
    }
}

#[async_trait]
impl Provider for OpenAiApiProvider {
    fn realtime_gateway(self: Arc<Self>) -> Option<Arc<dyn LiveGateway>> {
        Some(self)
    }

    fn compile_privacy_policy(
        &self,
        policy: &CodexPrivacyPolicy,
    ) -> Result<Arc<dyn CompiledPrivacyPolicy>, PrivacyError> {
        privacy::compile(policy)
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
    ) -> ProviderRequestObservation {
        observe_openai_api_request(operation)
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
                let operations = if self.direct_realtime_models().contains(&model.as_str()) {
                    [OperationKind::ProviderHttp].into()
                } else {
                    [
                        OperationKind::Generate,
                        OperationKind::ProviderHttp,
                        OperationKind::CountTokens,
                    ]
                    .into()
                };
                ProviderModelCapabilities::new(
                    model,
                    ModelCapabilities::new(operations, None).with_upstream_feature_validation(),
                )
                .with_catalog_accounts(accounts)
            })
            .collect())
    }
    fn account_scheduler(self: Arc<Self>) -> Arc<dyn AccountScheduler> {
        Arc::new(OpenAiApiScheduler { provider: self })
    }
}

fn observe_openai_api_request(operation: &Operation) -> ProviderRequestObservation {
    let Operation::Generate(request) = operation else {
        return ProviderRequestObservation::default();
    };
    let payload = request.protocol_payload();
    let observed_effort =
        ovload_protocol::reasoning::extract_reasoning_effort(payload.body(), true);
    if payload.protocol() != "openai" {
        return ProviderRequestObservation {
            reasoning_effort: observed_effort,
            ..Default::default()
        };
    }
    let semantics = ovload_protocol::openai::codex_responses_request_semantics(
        payload.body(),
        payload.context(),
    );
    ProviderRequestObservation {
        reasoning_effort: semantics.reasoning_effort.or(observed_effort),
        reasoning_preset: semantics.reasoning_preset.map(str::to_owned),
        request_kind: semantics.request_kind,
        subagent_kind: semantics.subagent_kind,
        compact: semantics.compact,
        ..Default::default()
    }
}

#[cfg(test)]
#[test]
fn openai_api_observes_effort_across_responses_chat_and_claude_payloads() {
    use ovload_core::operation::{GenerateRequest, ProtocolPayload};
    use serde_json::json;

    for (protocol, body, expected) in [
        (
            "openai",
            json!({"reasoning":{"effort":"xhigh"}}),
            "xhigh",
        ),
        ("openai", json!({"reasoning_effort":"medium"}), "medium"),
        (
            "claude",
            json!({"output_config":{"effort":"high"}}),
            "high",
        ),
    ] {
        let payload = ProtocolPayload::json_object(
            protocol,
            body.as_object().expect("request body").clone(),
        )
        .expect("protocol payload");
        let operation = Operation::Generate(GenerateRequest::from_protocol_payload(payload));
        assert_eq!(
            observe_openai_api_request(&operation)
                .reasoning_effort
                .as_deref(),
            Some(expected)
        );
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
        current: OpenAiApiCredential,
    ) -> Result<(OpenAiApiCredential, bool), ProviderAdminError> {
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
        let credential = OpenAiApiCredential {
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
            "Upstream rejected API credentials (401); check that the key is valid"
        }
        ProviderErrorKind::PermissionDenied => {
            "Upstream denied access (403); check account permissions or upstream access rules"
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
impl ProviderAdmin for OpenAiApiProvider {
    fn pricing_catalog(&self) -> ovload_admin::model::pricing::ProviderPricingCatalog {
        crate::transport::usage::pricing_catalog()
    }

    fn account_capabilities(
        &self,
        _account_id: &ProviderAccountId,
        _authentication_kind: &str,
    ) -> ProviderAccountCapabilities {
        ProviderAccountCapabilities::default()
    }
    fn compile_privacy_policy(
        &self,
        policy: &CodexPrivacyPolicy,
    ) -> Result<Arc<dyn CompiledPrivacyPolicy>, PrivacyError> {
        privacy::compile(policy)
    }
    fn preview_privacy_policy(
        &self,
        request: PrivacyPreviewRequest,
    ) -> Result<PrivacyPreviewResult, PrivacyError> {
        privacy::preview(request)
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
    fn supports_compact_test(&self) -> bool {
        true
    }
    async fn test_compact(
        &self,
        id: &ProviderAccountId,
        model: &UpstreamModelId,
        input: &str,
    ) -> Result<(), ProviderAdminError> {
        let _slot = self
            .catalog_capacity
            .try_acquire()
            .map_err(|_| ProviderAdminError::new(ProviderAdminErrorKind::Unavailable))?;
        let account = self.account(id).await.map_err(admin_request_error)?;
        let loaded = self
            .ports
            .accounts()
            .load_credential(id, account.revision())
            .await
            .map_err(|_| ProviderAdminError::new(ProviderAdminErrorKind::Unavailable))?;
        let credential = OpenAiApiCredential::decode(loaded.credential.expose_to_provider())
            .map_err(admin_request_error)?;
        tokio::time::timeout(Duration::from_secs(60), async {
            let url = endpoint_url(&credential, "responses/compact").map_err(admin_request_error)?;
            let response = build_account_client(&account, &url)
                .await
                .map_err(admin_request_error)?
                .post(url)
                .bearer_auth(&credential.api_key)
                .json(&serde_json::json!({"model": model.as_str(), "input": [{"role": "user", "content": input}]}))
                .send()
                .await
                .map_err(|_| {
                    ProviderAdminError::new(ProviderAdminErrorKind::BadGateway)
                        .with_public_message("Failed to connect to compact endpoint")
                })?;
            if !response.status().is_success() {
                return Err(admin_request_error(status_error(response).await));
            }
            let body = bounded_body(response, 2 * 1024 * 1024)
                .await
                .map_err(admin_request_error)?;
            let value: Value = serde_json::from_slice(&body).map_err(|_| admin_invalid())?;
            if value.get("object").and_then(Value::as_str) != Some("response.compaction")
                || !value
                    .get("output")
                    .and_then(Value::as_array)
                    .is_some_and(|items| {
                        items.iter().any(|item| {
                            item.get("type").and_then(Value::as_str) == Some("compaction")
                                && item
                                    .get("encrypted_content")
                                    .and_then(Value::as_str)
                                    .is_some_and(|v| !v.is_empty())
                        })
                    })
            {
                return Err(
                    ProviderAdminError::new(ProviderAdminErrorKind::BadGateway)
                        .with_public_message("Upstream did not return a valid compact result"),
                );
            }
            Ok(())
        })
        .await
        .map_err(|_| {
            ProviderAdminError::new(ProviderAdminErrorKind::BadGateway)
                .with_public_message("Compact request timed out")
        })?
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
        let _slot = self
            .catalog_capacity
            .try_acquire()
            .map_err(|_| ProviderAdminError::new(ProviderAdminErrorKind::Unavailable))?;
        let prepared = self.prepare_import(command).await?;
        let entry = prepared
            .credentials
            .into_iter()
            .next()
            .ok_or_else(admin_invalid)?;
        let credential = OpenAiApiCredential::decode(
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
            tokio::time::timeout(Duration::from_secs(30), fetch_models(&account, &credential))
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
        let credential = OpenAiApiCredential {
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
        let current = OpenAiApiCredential::decode(loaded.credential.expose_to_provider())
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
        let credential = OpenAiApiCredential::decode(loaded.credential.expose_to_provider())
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
