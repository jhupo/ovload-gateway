// Modified for Ovload on 2026-10-27: workspace integration.

//! Official Grok CLI model catalog, billing requests, and validated snapshots.

use std::collections::BTreeSet;
use std::fmt;
use std::future::Future;
use std::num::NonZeroU64;
use std::pin::Pin;
use std::sync::Arc;

use ovload_core::routing::UpstreamModelId;
use serde::Deserialize;
use serde_json::{Map, Value};
use url::Url;
use zeroize::Zeroizing;

use crate::{GrokHeader, SecretValue, XaiWireProfileState};

/// Official Grok CLI proxy model catalog endpoint.
pub const GROK_MODEL_CATALOG_URL: &str = "https://cli-chat-proxy.grok.com/v1/models";
/// Official Grok Build credits endpoint.
pub const GROK_BILLING_URL: &str = "https://cli-chat-proxy.grok.com/v1/billing?format=credits";
/// Live subscription endpoint. Credits alone do not identify the plan.
pub const GROK_SUBSCRIPTION_URL: &str =
    "https://cli-chat-proxy.grok.com/v1/user?include=subscription";
/// Maximum size of a single Grok model catalog response.
pub const MAX_GROK_MODEL_CATALOG_BYTES: usize = 1024 * 1024;
/// Maximum size of a single Grok billing response.
pub const MAX_GROK_BILLING_BYTES: usize = 512 * 1024;

pub(crate) const MAX_CATALOG_MODELS: usize = 2_048;
const MAX_DISPLAY_NAME_BYTES: usize = 256;
const MAX_DESCRIPTION_BYTES: usize = 4 * 1024;
const MAX_ETAG_BYTES: usize = 256;
const SUBSCRIPTION_REQUEST_TIMEOUT: std::time::Duration = std::time::Duration::from_secs(10);

/// Could not construct a catalog OAuth session.
#[derive(Debug, Clone, Copy, PartialEq, Eq, thiserror::Error)]
pub enum GrokModelCatalogSessionError {
    /// OAuth, identity, or profile values cannot safely be used as headers.
    #[error("Grok model catalog OAuth session contains invalid header data")]
    InvalidHeaderData,
}

/// OAuth session for model catalog requests, not for API keys.
#[derive(Clone)]
pub struct GrokModelCatalogSession {
    access_token: SecretValue,
    user_id: SecretValue,
    email: Option<SecretValue>,
    wire_profile: XaiWireProfileState,
    outbound_proxy: Option<ovload_core::account::OutboundProxy>,
    pub(crate) companion_account: Option<ovload_core::account::ProviderAccountId>,
}

impl GrokModelCatalogSession {
    /// Creates an OAuth session for the official CLI proxy.
    ///
    /// # Errors
    ///
    /// Rejects empty, oversized, or non-visible ASCII header values.
    pub fn new(
        access_token: SecretValue,
        user_id: SecretValue,
        email: Option<SecretValue>,
        wire_profile: XaiWireProfileState,
    ) -> Result<Self, GrokModelCatalogSessionError> {
        if !valid_secret_header(&access_token, 64 * 1024)
            || !valid_secret_header(&user_id, 1_024)
            || email
                .as_ref()
                .is_some_and(|value| !valid_secret_header(value, 1_024))
        {
            return Err(GrokModelCatalogSessionError::InvalidHeaderData);
        }
        Ok(Self {
            access_token,
            user_id,
            email,
            wire_profile,
            outbound_proxy: None,
            companion_account: None,
        })
    }

    fn headers(&self) -> Vec<GrokHeader> {
        let mut headers = vec![
            GrokHeader::sensitive(
                "authorization",
                SecretValue::new(format!("Bearer {}", self.access_token.expose())),
            ),
            GrokHeader::public("X-XAI-Token-Auth", "xai-grok-cli"),
            GrokHeader::sensitive("x-userid", self.user_id.clone()),
            GrokHeader::public(
                "x-grok-client-version",
                self.wire_profile.client_version(),
            ),
            GrokHeader::public("x-grok-client-mode", self.wire_profile.client_mode()),
        ];
        if let Some(email) = &self.email {
            headers.push(GrokHeader::sensitive("x-email", email.clone()));
        }
        headers.push(GrokHeader::public("accept", "*/*"));
        headers.push(GrokHeader::public(
            "user-agent",
            self.wire_profile.user_agent(),
        ));
        headers
    }

    #[must_use]
    pub fn with_outbound_proxy(
        mut self,
        proxy: Option<ovload_core::account::OutboundProxy>,
    ) -> Self {
        self.outbound_proxy = proxy;
        self
    }
}

impl fmt::Debug for GrokModelCatalogSession {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter
            .debug_struct("GrokModelCatalogSession")
            .field("access_token", &"[REDACTED]")
            .field("user_id", &"[REDACTED]")
            .field("email", &self.email.as_ref().map(|_| "[REDACTED]"))
            .field("wire_profile", &self.wire_profile)
            .finish()
    }
}

/// Complete catalog request for one GET.
#[derive(Debug)]
pub struct GrokModelCatalogRequest {
    endpoint: Url,
    headers: Vec<GrokHeader>,
    pub(crate) outbound_proxy: Option<ovload_core::account::OutboundProxy>,
    companion_account: Option<ovload_core::account::ProviderAccountId>,
    client_identifier: String,
}

impl GrokModelCatalogRequest {
    fn from_session(session: &GrokModelCatalogSession) -> Result<Self, GrokModelCatalogError> {
        let endpoint = Url::parse(GROK_MODEL_CATALOG_URL)
            .map_err(|_| GrokModelCatalogError::InvalidRequest)?;
        let headers = session.headers();
        Ok(Self {
            endpoint,
            headers,
            outbound_proxy: session.outbound_proxy.clone(),
            companion_account: session.companion_account.clone(),
            client_identifier: session.wire_profile.snapshot().client_identifier,
        })
    }

    pub(crate) fn companion_request(&self) -> Option<crate::credential::companion::CompanionRequest> {
        Some(crate::credential::companion::CompanionRequest::from_headers(
            self.companion_account.clone()?,
            self.headers.clone(),
            self.client_identifier.clone(),
        ))
    }

    /// Returns the official `/v1/models` URL.
    #[must_use]
    pub const fn endpoint(&self) -> &Url {
        &self.endpoint
    }

    /// Returns the OAuth session headers without unmarking sensitive values.
    #[must_use]
    pub fn headers(&self) -> &[GrokHeader] {
        &self.headers
    }
}

/// Bounded raw response from one successful GET.
pub struct GrokModelCatalogTransportResponse {
    body: Zeroizing<Vec<u8>>,
    etag: Option<String>,
}

impl GrokModelCatalogTransportResponse {
    /// Creates a response. The caller still validates length and ETag.
    #[must_use]
    pub fn new(body: impl Into<Vec<u8>>, etag: Option<String>) -> Self {
        Self {
            body: Zeroizing::new(body.into()),
            etag,
        }
    }

    fn body(&self) -> &[u8] {
        &self.body
    }

    fn etag(&self) -> Option<&str> {
        self.etag.as_deref()
    }
}

impl fmt::Debug for GrokModelCatalogTransportResponse {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter
            .debug_struct("GrokModelCatalogTransportResponse")
            .field("body", &"[REDACTED]")
            .field("body_len", &self.body.len())
            .field("etag", &self.etag.as_ref().map(|_| "[UNVALIDATED]"))
            .finish()
    }
}

/// Model catalog transport failure categories.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum GrokModelCatalogTransportErrorKind {
    /// Invalid URL, header, or response protocol.
    Protocol,
    /// OAuth access token rejected.
    Unauthorized,
    /// The session does not have catalog permissions.
    PermissionDenied,
    /// Rate limited by the official proxy.
    RateLimited,
    /// Request timed out.
    Timeout,
    /// Network or TLS failure.
    Transport,
    /// The official proxy is unavailable.
    Unavailable,
}

/// Model catalog transport failure without upstream body contents.
#[derive(Debug, Clone, Copy, PartialEq, Eq, thiserror::Error)]
#[error("Grok model catalog transport failed: {kind:?}")]
pub struct GrokModelCatalogTransportError {
    kind: GrokModelCatalogTransportErrorKind,
    status: Option<u16>,
}

impl GrokModelCatalogTransportError {
    /// Creates a failure without an HTTP status.
    #[must_use]
    pub const fn new(kind: GrokModelCatalogTransportErrorKind) -> Self {
        Self { kind, status: None }
    }

    /// Attaches the HTTP status.
    #[must_use]
    pub fn with_status(mut self, status: u16) -> Self {
        if (100..=599).contains(&status) {
            self.status = Some(status);
        }
        self
    }

    /// Returns the stable failure category.
    #[must_use]
    pub const fn kind(&self) -> GrokModelCatalogTransportErrorKind {
        self.kind
    }

    /// Returns the public HTTP status.
    #[must_use]
    pub const fn status(&self) -> Option<u16> {
        self.status
    }
}

/// Future for a model catalog transport attempt.
pub type GrokModelCatalogTransportFuture<'a> = Pin<
    Box<
        dyn Future<
                Output = Result<GrokModelCatalogTransportResponse, GrokModelCatalogTransportError>,
            > + Send
            + 'a,
    >,
>;

/// Transport interface for one official catalog GET.
pub trait GrokModelCatalogTransport: Send + Sync {
    /// Implementations must not retry, use an API key, or follow redirects.
    fn execute(&self, request: GrokModelCatalogRequest) -> GrokModelCatalogTransportFuture<'_>;
}

/// Complete request for one official billing or subscription GET.
#[derive(Debug)]
pub struct GrokBillingRequest {
    endpoint: Url,
    headers: Vec<GrokHeader>,
    pub(crate) outbound_proxy: Option<ovload_core::account::OutboundProxy>,
}

impl GrokBillingRequest {
    fn from_session(session: &GrokModelCatalogSession) -> Result<Self, GrokBillingError> {
        Self::for_endpoint(session, GROK_BILLING_URL)
    }

    fn for_endpoint(
        session: &GrokModelCatalogSession,
        endpoint: &str,
    ) -> Result<Self, GrokBillingError> {
        let endpoint = Url::parse(endpoint).map_err(|_| GrokBillingError::InvalidRequest)?;
        let headers = session.headers();
        Ok(Self {
            endpoint,
            headers,
            outbound_proxy: session.outbound_proxy.clone(),
        })
    }

    /// Returns the official billing or subscription endpoint.
    #[must_use]
    pub const fn endpoint(&self) -> &Url {
        &self.endpoint
    }

    /// Returns OAuth session headers with sensitivity preserved.
    #[must_use]
    pub fn headers(&self) -> &[GrokHeader] {
        &self.headers
    }
}

/// Bounded raw response from one successful billing GET.
pub struct GrokBillingTransportResponse {
    body: Zeroizing<Vec<u8>>,
}

impl GrokBillingTransportResponse {
    #[must_use]
    pub fn new(body: impl Into<Vec<u8>>) -> Self {
        Self {
            body: Zeroizing::new(body.into()),
        }
    }

    fn body(&self) -> &[u8] {
        &self.body
    }
}

impl fmt::Debug for GrokBillingTransportResponse {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter
            .debug_struct("GrokBillingTransportResponse")
            .field("body", &"[REDACTED]")
            .field("body_len", &self.body.len())
            .finish()
    }
}

/// Stable billing transport failure categories.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum GrokBillingTransportErrorKind {
    Protocol,
    Unauthorized,
    PermissionDenied,
    RateLimited,
    Timeout,
    Transport,
    Unavailable,
}

/// Billing transport failure without upstream body contents.
#[derive(Debug, Clone, Copy, PartialEq, Eq, thiserror::Error)]
#[error("Grok billing transport failed: {kind:?}")]
pub struct GrokBillingTransportError {
    kind: GrokBillingTransportErrorKind,
    status: Option<u16>,
}

impl GrokBillingTransportError {
    #[must_use]
    pub const fn new(kind: GrokBillingTransportErrorKind) -> Self {
        Self { kind, status: None }
    }

    #[must_use]
    pub fn with_status(mut self, status: u16) -> Self {
        if (100..=599).contains(&status) {
            self.status = Some(status);
        }
        self
    }

    #[must_use]
    pub const fn kind(&self) -> GrokBillingTransportErrorKind {
        self.kind
    }

    #[must_use]
    pub const fn status(&self) -> Option<u16> {
        self.status
    }
}

/// Future for a billing transport attempt.
pub type GrokBillingTransportFuture<'a> = Pin<
    Box<
        dyn Future<Output = Result<GrokBillingTransportResponse, GrokBillingTransportError>>
            + Send
            + 'a,
    >,
>;

/// Transport interface for one official billing GET.
pub trait GrokBillingTransport: Send + Sync {
    /// Implementations must not retry, use an API key, or follow redirects.
    fn execute(&self, request: GrokBillingRequest) -> GrokBillingTransportFuture<'_>;
}

/// Validated billing JSON interpreted only by the xAI provider.
#[derive(Clone, PartialEq)]
pub struct GrokBillingSnapshot {
    document: Map<String, Value>,
}

impl GrokBillingSnapshot {
    #[must_use]
    pub const fn document(&self) -> &Map<String, Value> {
        &self.document
    }

    #[must_use]
    pub fn into_document(self) -> Map<String, Value> {
        self.document
    }
}

impl fmt::Debug for GrokBillingSnapshot {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter
            .debug_struct("GrokBillingSnapshot")
            .field("keys", &self.document.keys().collect::<Vec<_>>())
            .field("values", &"<provider-owned>")
            .finish()
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, thiserror::Error)]
pub enum GrokBillingError {
    #[error("Grok billing request is invalid")]
    InvalidRequest,
    #[error("Grok billing transport failed")]
    Transport,
    #[error("Grok billing response exceeds the byte limit")]
    ResponseTooLarge,
    #[error("Grok billing response is invalid")]
    InvalidWire,
}

/// Client for bounded official billing requests.
#[derive(Clone)]
pub struct GrokBillingClient {
    transport: Arc<dyn GrokBillingTransport>,
}

impl GrokBillingClient {
    #[must_use]
    pub fn new(transport: Arc<dyn GrokBillingTransport>) -> Self {
        Self { transport }
    }

    pub async fn fetch(
        &self,
        session: &GrokModelCatalogSession,
    ) -> Result<GrokBillingSnapshot, GrokBillingError> {
        let request = GrokBillingRequest::from_session(session)?;
        let response = self
            .transport
            .execute(request)
            .await
            .map_err(|_| GrokBillingError::Transport)?;
        parse_grok_billing(response.body())
    }

    /// Reads live subscription facts without retaining profile information.
    pub async fn fetch_subscription(
        &self,
        session: &GrokModelCatalogSession,
    ) -> Result<Option<String>, GrokBillingError> {
        let request = GrokBillingRequest::for_endpoint(session, GROK_SUBSCRIPTION_URL)?;
        let response = tokio::time::timeout(
            SUBSCRIPTION_REQUEST_TIMEOUT,
            self.transport.execute(request),
        )
        .await
        .map_err(|_| GrokBillingError::Transport)?
        .map_err(|_| GrokBillingError::Transport)?;
        parse_subscription_tier(response.body())
    }
}

fn parse_subscription_tier(body: &[u8]) -> Result<Option<String>, GrokBillingError> {
    if body.len() > MAX_GROK_BILLING_BYTES {
        return Err(GrokBillingError::ResponseTooLarge);
    }
    let document: Map<String, Value> =
        serde_json::from_slice(body).map_err(|_| GrokBillingError::InvalidWire)?;
    let user_id = document
        .get("userId")
        .ok_or(GrokBillingError::InvalidWire)?;
    validate_dynamic_text(user_id, 1_024)?;
    if user_id.as_str().is_none_or(|value| value.trim().is_empty()) {
        return Err(GrokBillingError::InvalidWire);
    }
    match document.get("subscriptionTier") {
        Some(value @ Value::String(tier)) => {
            validate_dynamic_text(value, 512)?;
            let tier = tier.trim();
            Ok((!tier.is_empty()).then(|| tier.to_owned()))
        }
        // Only an active paid subscription supplies a plan name. Missing facts do not imply Free.
        Some(Value::Null)
            if document.get("principalType").and_then(Value::as_str) == Some("User")
                && document.get("teamId") == Some(&Value::Null)
                && document.get("organizationId") == Some(&Value::Null) =>
        {
            Ok(Some("Free".to_owned()))
        }
        None | Some(Value::Null) => Ok(None),
        _ => Err(GrokBillingError::InvalidWire),
    }
}

impl fmt::Debug for GrokBillingClient {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter
            .debug_struct("GrokBillingClient")
            .field("transport", &"[BILLING_TRANSPORT]")
            .finish()
    }
}

/// Validates the bounded billing document while preserving unknown fields.
pub fn parse_grok_billing(body: &[u8]) -> Result<GrokBillingSnapshot, GrokBillingError> {
    if body.len() > MAX_GROK_BILLING_BYTES {
        return Err(GrokBillingError::ResponseTooLarge);
    }
    let Value::Object(document) =
        serde_json::from_slice::<Value>(body).map_err(|_| GrokBillingError::InvalidWire)?
    else {
        return Err(GrokBillingError::InvalidWire);
    };
    validate_optional_billing_fields(&document)?;
    Ok(GrokBillingSnapshot { document })
}

fn validate_optional_billing_fields(document: &Map<String, Value>) -> Result<(), GrokBillingError> {
    if let Some(value) = document.get("config") {
        match value {
            Value::Null => {}
            Value::Object(config) => validate_billing_config(config)?,
            _ => return Err(GrokBillingError::InvalidWire),
        }
    }
    if document
        .get("onDemandEnabled")
        .is_some_and(|value| !value.is_null() && !value.is_boolean())
    {
        return Err(GrokBillingError::InvalidWire);
    }
    if let Some(value) = document.get("subscriptionTier")
        && !value.is_null()
    {
        validate_dynamic_text(value, 512)?;
    }
    Ok(())
}

fn validate_billing_config(config: &Map<String, Value>) -> Result<(), GrokBillingError> {
    if let Some(percent) = config.get("creditUsagePercent")
        && !percent.is_null()
    {
        let percent = percent.as_f64().filter(|value| value.is_finite());
        if !matches!(percent, Some(value) if (0.0..=100.0).contains(&value)) {
            return Err(GrokBillingError::InvalidWire);
        }
    }
    for field in ["onDemandCap", "onDemandUsed", "prepaidBalance"] {
        if let Some(value) = config.get(field)
            && !value.is_null()
        {
            // Prepaid balance is signed; the spending cap and usage are nonnegative.
            validate_cent(value, field == "prepaidBalance")?;
        }
    }
    if let Some(period) = config.get("currentPeriod")
        && !period.is_null()
    {
        let Value::Object(period) = period else {
            return Err(GrokBillingError::InvalidWire);
        };
        for field in ["type", "start", "end"] {
            if let Some(value) = period.get(field)
                && !value.is_null()
            {
                validate_dynamic_text(value, 256)?;
            }
        }
    }
    if let Some(history) = config.get("history")
        && !history.is_null()
    {
        let Value::Array(history) = history else {
            return Err(GrokBillingError::InvalidWire);
        };
        if history.len() > 120 || history.iter().any(|value| !value.is_object()) {
            return Err(GrokBillingError::InvalidWire);
        }
    }
    Ok(())
}

fn validate_cent(value: &Value, allow_negative: bool) -> Result<(), GrokBillingError> {
    let Value::Object(cent) = value else {
        return Err(GrokBillingError::InvalidWire);
    };
    if let Some(value) = cent.get("val")
        && value
            .as_i64()
            .is_none_or(|value| !allow_negative && value < 0)
    {
        return Err(GrokBillingError::InvalidWire);
    }
    Ok(())
}

fn validate_dynamic_text(value: &Value, max_bytes: usize) -> Result<(), GrokBillingError> {
    let Some(value) = value.as_str() else {
        return Err(GrokBillingError::InvalidWire);
    };
    if value.len() > max_bytes || value.chars().any(char::is_control) {
        return Err(GrokBillingError::InvalidWire);
    }
    Ok(())
}

/// Explicit upstream capability evidence.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum GrokCatalogCapabilityEvidence {
    /// The catalog declares native support.
    DeclaredNative,
    /// The catalog declares lack of support.
    DeclaredUnsupported,
    /// The catalog supplies no definitive evidence.
    Unknown,
}

impl GrokCatalogCapabilityEvidence {
    fn from_wire(value: Option<bool>) -> Self {
        match value {
            Some(true) => Self::DeclaredNative,
            Some(false) => Self::DeclaredUnsupported,
            None => Self::Unknown,
        }
    }
}

/// API backend declared by the Grok catalog.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum GrokCatalogApiBackend {
    /// OpenAI Responses wire
    Responses,
    /// OpenAI Chat Completions wire
    ChatCompletions,
    /// Anthropic Messages wire
    Messages,
    /// Backend not recognized by this adapter.
    #[serde(other)]
    Unknown,
}

/// Reasoning efforts declared by the Grok catalog.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum GrokCatalogReasoningEffort {
    None,
    Minimal,
    Low,
    Medium,
    High,
    Xhigh,
    Max,
    /// An unknown effort is not included in capability projections.
    #[serde(other)]
    Unknown,
}

impl GrokCatalogReasoningEffort {
    /// Returns the canonical Responses API value.
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::None => "none",
            Self::Minimal => "minimal",
            Self::Low => "low",
            Self::Medium => "medium",
            Self::High => "high",
            Self::Xhigh => "xhigh",
            Self::Max => "max",
            Self::Unknown => "unknown",
        }
    }
}

/// Grok catalog capability evidence exposed to the control plane.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct GrokCatalogCapabilities {
    responses_api: GrokCatalogCapabilityEvidence,
    reasoning_effort: GrokCatalogCapabilityEvidence,
    reasoning_efforts: Vec<GrokCatalogReasoningEffort>,
    default_reasoning_effort: Option<GrokCatalogReasoningEffort>,
    backend_search: GrokCatalogCapabilityEvidence,
    streaming_tool_calls: GrokCatalogCapabilityEvidence,
    api_backend: Option<GrokCatalogApiBackend>,
}

impl GrokCatalogCapabilities {
    /// Returns Responses API support evidence.
    #[must_use]
    pub const fn responses_api(&self) -> GrokCatalogCapabilityEvidence {
        self.responses_api
    }

    /// Returns reasoning effort support evidence.
    #[must_use]
    pub const fn reasoning_effort(&self) -> GrokCatalogCapabilityEvidence {
        self.reasoning_effort
    }

    /// Returns the advertised reasoning efforts.
    #[must_use]
    pub fn reasoning_efforts(&self) -> &[GrokCatalogReasoningEffort] {
        &self.reasoning_efforts
    }

    /// Returns the declared or inferred default reasoning effort.
    #[must_use]
    pub const fn default_reasoning_effort(&self) -> Option<GrokCatalogReasoningEffort> {
        self.default_reasoning_effort
    }

    /// Returns backend search support evidence.
    #[must_use]
    pub const fn backend_search(&self) -> GrokCatalogCapabilityEvidence {
        self.backend_search
    }

    /// Returns streaming tool-call support evidence.
    #[must_use]
    pub const fn streaming_tool_calls(&self) -> GrokCatalogCapabilityEvidence {
        self.streaming_tool_calls
    }

    /// Returns the explicitly advertised API backend.
    #[must_use]
    pub const fn api_backend(&self) -> Option<GrokCatalogApiBackend> {
        self.api_backend
    }
}

/// Model limits declared by the Grok catalog.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct GrokCatalogLimits {
    context_window_tokens: Option<NonZeroU64>,
    max_context_window_tokens: Option<NonZeroU64>,
    max_output_tokens: Option<NonZeroU64>,
}

impl GrokCatalogLimits {
    /// Returns the declared context window, if known.
    #[must_use]
    pub const fn context_window_tokens(&self) -> Option<NonZeroU64> {
        self.context_window_tokens
    }

    /// Returns the maximum of the default and optional context windows, if known.
    #[must_use]
    pub const fn max_context_window_tokens(&self) -> Option<NonZeroU64> {
        self.max_context_window_tokens
    }

    /// Returns the maximum output tokens, if known.
    #[must_use]
    pub const fn max_output_tokens(&self) -> Option<NonZeroU64> {
        self.max_output_tokens
    }
}

/// Allowlisted upstream catalog metadata.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct GrokCatalogMetadata {
    catalog_entry_id: Option<String>,
    description: Option<String>,
    hidden: Option<bool>,
}

impl GrokCatalogMetadata {
    /// Returns the stable catalog entry ID, not the request model.
    #[must_use]
    pub fn catalog_entry_id(&self) -> Option<&str> {
        self.catalog_entry_id.as_deref()
    }

    /// Returns the validated description.
    #[must_use]
    pub fn description(&self) -> Option<&str> {
        self.description.as_deref()
    }

    /// Returns the explicit hidden flag.
    #[must_use]
    pub const fn hidden(&self) -> Option<bool> {
        self.hidden
    }
}

/// Validated Grok model catalog entry.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct GrokCatalogModel {
    request_model: UpstreamModelId,
    display_name: Option<String>,
    capabilities: GrokCatalogCapabilities,
    limits: GrokCatalogLimits,
    metadata: GrokCatalogMetadata,
}

impl GrokCatalogModel {
    pub(crate) fn supports_responses(&self) -> bool {
        self.capabilities.responses_api == GrokCatalogCapabilityEvidence::DeclaredNative
    }

    pub(crate) fn merge_plan_facts(&mut self, other: &Self) {
        use GrokCatalogCapabilityEvidence::{DeclaredNative, DeclaredUnsupported, Unknown};
        let union = |left, right| match (left, right) {
            (DeclaredNative, _) | (_, DeclaredNative) => DeclaredNative,
            (DeclaredUnsupported, DeclaredUnsupported) => DeclaredUnsupported,
            _ => Unknown,
        };
        let own = &mut self.capabilities;
        let other_caps = &other.capabilities;
        own.responses_api = union(own.responses_api, other_caps.responses_api);
        own.reasoning_effort = union(own.reasoning_effort, other_caps.reasoning_effort);
        own.backend_search = union(own.backend_search, other_caps.backend_search);
        own.streaming_tool_calls = union(own.streaming_tool_calls, other_caps.streaming_tool_calls);
        own.reasoning_efforts.extend(other_caps.reasoning_efforts.iter().copied());
        own.reasoning_efforts.sort_by_key(|effort| effort.as_str());
        own.reasoning_efforts.dedup();
        if own.default_reasoning_effort != other_caps.default_reasoning_effort {
            own.default_reasoning_effort = None;
        }
        if own.api_backend != other_caps.api_backend {
            own.api_backend = None;
        }
        let minimum = |left, right| match (left, right) {
            (Some(a), Some(b)) => Some(std::cmp::min(a, b)),
            (left, right) => left.or(right),
        };
        self.limits.context_window_tokens = minimum(self.limits.context_window_tokens, other.limits.context_window_tokens);
        self.limits.max_context_window_tokens = minimum(self.limits.max_context_window_tokens, other.limits.max_context_window_tokens);
        self.limits.max_output_tokens = minimum(self.limits.max_output_tokens, other.limits.max_output_tokens);
        if let (Some(context), Some(max)) = (self.limits.context_window_tokens, self.limits.max_context_window_tokens) {
            self.limits.context_window_tokens = Some(context.min(max));
        }
    }

    /// Returns the slug used in upstream requests.
    #[must_use]
    pub const fn request_model(&self) -> &UpstreamModelId {
        &self.request_model
    }

    /// Returns the upstream display name without inferring one from the slug.
    #[must_use]
    pub fn display_name(&self) -> Option<&str> {
        self.display_name.as_deref()
    }

    /// Returns capability evidence.
    #[must_use]
    pub const fn capabilities(&self) -> &GrokCatalogCapabilities {
        &self.capabilities
    }

    /// Returns explicit model limits.
    #[must_use]
    pub const fn limits(&self) -> &GrokCatalogLimits {
        &self.limits
    }

    /// Returns allowlisted metadata.
    #[must_use]
    pub const fn metadata(&self) -> &GrokCatalogMetadata {
        &self.metadata
    }
}

/// Complete and successful snapshot of the remote Grok catalog.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct GrokModelCatalogSnapshot {
    models: Vec<GrokCatalogModel>,
    etag: Option<String>,
}

impl GrokModelCatalogSnapshot {
    /// Returns all models from this snapshot.
    #[must_use]
    pub fn models(&self) -> &[GrokCatalogModel] {
        &self.models
    }

    /// Returns the validated HTTP ETag.
    #[must_use]
    pub fn etag(&self) -> Option<&str> {
        self.etag.as_deref()
    }
}

/// Failure from requesting or validating a catalog snapshot.
#[derive(Debug, thiserror::Error)]
pub enum GrokModelCatalogError {
    /// The fixed official request could not be constructed.
    #[error("Grok model catalog request is invalid")]
    InvalidRequest,
    /// A single transport attempt failed.
    #[error(transparent)]
    Transport(#[from] GrokModelCatalogTransportError),
    /// The response exceeded the hard size limit.
    #[error("Grok model catalog response exceeds the byte limit")]
    ResponseTooLarge,
    /// The response is not the supported `{data: [...]}` shape.
    #[error("Grok model catalog response violates the official wire contract")]
    InvalidWire,
    /// The catalog contained no models.
    #[error("Grok model catalog snapshot is empty")]
    EmptySnapshot,
    /// The catalog exceeded the model count limit.
    #[error("Grok model catalog contains too many models")]
    TooManyModels,
    /// An upstream request slug was invalid.
    #[error("Grok model catalog contains an invalid request model slug")]
    InvalidModelSlug,
    /// The same request slug occurred more than once.
    #[error("Grok model catalog contains a duplicate request model slug")]
    DuplicateModelSlug,
    /// Display or allowlisted metadata was invalid.
    #[error("Grok model catalog contains invalid public metadata")]
    InvalidMetadata,
    /// Model limits must be positive integers.
    #[error("Grok model catalog contains invalid model limits")]
    InvalidLimits,
    /// The ETag is not safe to persist.
    #[error("Grok model catalog ETag is invalid")]
    InvalidEtag,
}

/// Client for one catalog request and snapshot validation.
pub struct GrokModelCatalogClient {
    transport: Arc<dyn GrokModelCatalogTransport>,
}

impl GrokModelCatalogClient {
    /// Injects a single-attempt GET transport.
    #[must_use]
    pub fn new(transport: Arc<dyn GrokModelCatalogTransport>) -> Self {
        Self { transport }
    }

    /// Fetches and validates one complete snapshot.
    ///
    /// # Errors
    ///
    /// Rejects transport failures, size limit violations, invalid wire data, models, or ETag.
    pub async fn fetch(
        &self,
        session: &GrokModelCatalogSession,
    ) -> Result<GrokModelCatalogSnapshot, GrokModelCatalogError> {
        let request = GrokModelCatalogRequest::from_session(session)?;
        let response = self.transport.execute(request).await?;
        parse_grok_model_catalog(response.body(), response.etag())
    }
}

impl fmt::Debug for GrokModelCatalogClient {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter
            .debug_struct("GrokModelCatalogClient")
            .field("transport", &"dyn GrokModelCatalogTransport")
            .finish()
    }
}

#[derive(Debug, Deserialize)]
struct GrokModelsWire {
    object: GrokModelsObject,
    data: Vec<GrokModelWire>,
}

#[derive(Debug, Deserialize)]
enum GrokModelsObject {
    #[serde(rename = "list")]
    List,
}

#[derive(Debug, Deserialize)]
struct GrokModelWire {
    id: Option<String>,
    model: String,
    name: Option<String>,
    description: Option<String>,
    context_window: Option<u64>,
    #[serde(default)]
    context_windows: Vec<NonZeroU64>,
    max_completion_tokens: Option<u64>,
    api_backend: Option<GrokCatalogApiBackend>,
    supported_in_api: Option<bool>,
    #[serde(default)]
    reasoning_efforts: Vec<GrokReasoningEffortOptionWire>,
    supports_backend_search: Option<bool>,
    stream_tool_calls: Option<bool>,
    hidden: Option<bool>,
}

#[derive(Debug, Deserialize)]
struct GrokReasoningEffortOptionWire {
    value: GrokCatalogReasoningEffort,
    #[serde(default)]
    default: bool,
}

/// Parses the supported official Grok catalog snapshot.
///
/// # Errors
///
/// Rejects invalid entries, duplicate slugs, or invalid ETags. Ignores unknown upstream fields.
pub fn parse_grok_model_catalog(
    body: &[u8],
    etag: Option<&str>,
) -> Result<GrokModelCatalogSnapshot, GrokModelCatalogError> {
    if body.len() > MAX_GROK_MODEL_CATALOG_BYTES {
        return Err(GrokModelCatalogError::ResponseTooLarge);
    }
    let wire: GrokModelsWire =
        serde_json::from_slice(body).map_err(|_| GrokModelCatalogError::InvalidWire)?;
    let GrokModelsWire {
        object: GrokModelsObject::List,
        data,
    } = wire;
    if data.is_empty() {
        return Err(GrokModelCatalogError::EmptySnapshot);
    }
    if data.len() > MAX_CATALOG_MODELS {
        return Err(GrokModelCatalogError::TooManyModels);
    }
    let etag = etag.map(validate_etag).transpose()?;

    let mut seen = BTreeSet::new();
    let mut models = Vec::with_capacity(data.len());
    for model in data {
        let model = normalize_model(model)?;
        if !seen.insert(model.request_model.as_str().to_owned()) {
            return Err(GrokModelCatalogError::DuplicateModelSlug);
        }
        models.push(model);
    }
    Ok(GrokModelCatalogSnapshot { models, etag })
}

fn normalize_model(wire: GrokModelWire) -> Result<GrokCatalogModel, GrokModelCatalogError> {
    let (context_window_tokens, max_context_window_tokens) = context_window_limits(&wire)?;
    let actual_model = wire.model;
    if !valid_model_slug(&actual_model) {
        return Err(GrokModelCatalogError::InvalidModelSlug);
    }
    let request_model =
        UpstreamModelId::new(actual_model).map_err(|_| GrokModelCatalogError::InvalidModelSlug)?;

    if let Some(id) = wire.id.as_deref()
        && !valid_model_slug(id)
    {
        return Err(GrokModelCatalogError::InvalidMetadata);
    }
    if let Some(name) = wire.name.as_deref() {
        validate_public_text(name, MAX_DISPLAY_NAME_BYTES, false)?;
    }
    if let Some(description) = wire.description.as_deref() {
        validate_public_text(description, MAX_DESCRIPTION_BYTES, true)?;
    }

    let max_output_tokens = optional_positive(wire.max_completion_tokens)?;
    let api_backend = wire
        .api_backend
        .filter(|backend| *backend != GrokCatalogApiBackend::Unknown);
    let responses_api = responses_evidence(wire.supported_in_api, api_backend);
    // The CLI proxy menu does not imply that the first effort is the default.
    let mut default_reasoning_effort = None;
    let reasoning_efforts = wire
        .reasoning_efforts
        .into_iter()
        .filter_map(|option| {
            if option.value == GrokCatalogReasoningEffort::Unknown {
                return None;
            }
            if option.default && default_reasoning_effort.is_none() {
                default_reasoning_effort = Some(option.value);
            }
            Some(option.value)
        })
        .collect::<Vec<_>>();
    let reasoning_effort = if reasoning_efforts.is_empty() {
        GrokCatalogCapabilityEvidence::Unknown
    } else {
        GrokCatalogCapabilityEvidence::DeclaredNative
    };

    Ok(GrokCatalogModel {
        request_model,
        display_name: wire.name,
        capabilities: GrokCatalogCapabilities {
            responses_api,
            reasoning_effort,
            reasoning_efforts,
            default_reasoning_effort,
            backend_search: GrokCatalogCapabilityEvidence::from_wire(wire.supports_backend_search),
            streaming_tool_calls: GrokCatalogCapabilityEvidence::from_wire(wire.stream_tool_calls),
            api_backend,
        },
        limits: GrokCatalogLimits {
            context_window_tokens,
            max_context_window_tokens,
            max_output_tokens,
        },
        metadata: GrokCatalogMetadata {
            catalog_entry_id: wire.id,
            description: wire.description,
            hidden: wire.hidden,
        },
    })
}

fn context_window_limits(
    wire: &GrokModelWire,
) -> Result<(Option<NonZeroU64>, Option<NonZeroU64>), GrokModelCatalogError> {
    let default =
        optional_positive(wire.context_window)?.or_else(|| wire.context_windows.first().copied());
    let maximum = default
        .into_iter()
        .chain(wire.context_windows.iter().copied())
        .max();
    Ok((default, maximum))
}

fn responses_evidence(
    supported_in_api: Option<bool>,
    api_backend: Option<GrokCatalogApiBackend>,
) -> GrokCatalogCapabilityEvidence {
    match (supported_in_api, api_backend) {
        (Some(false), _)
        | (_, Some(GrokCatalogApiBackend::ChatCompletions | GrokCatalogApiBackend::Messages)) => {
            GrokCatalogCapabilityEvidence::DeclaredUnsupported
        }
        (None | Some(true), Some(GrokCatalogApiBackend::Responses)) => {
            GrokCatalogCapabilityEvidence::DeclaredNative
        }
        _ => GrokCatalogCapabilityEvidence::Unknown,
    }
}

fn optional_positive(value: Option<u64>) -> Result<Option<NonZeroU64>, GrokModelCatalogError> {
    value
        .map(|value| NonZeroU64::new(value).ok_or(GrokModelCatalogError::InvalidLimits))
        .transpose()
}

pub(crate) fn valid_model_slug(value: &str) -> bool {
    let mut bytes = value.bytes();
    matches!(bytes.next(), Some(byte) if byte.is_ascii_alphanumeric())
        && value.len() <= 256
        && bytes.all(|byte| byte.is_ascii_alphanumeric() || matches!(byte, b'.' | b'_' | b'-'))
        && !value.starts_with("__")
}

fn validate_public_text(
    value: &str,
    max_bytes: usize,
    allow_empty: bool,
) -> Result<(), GrokModelCatalogError> {
    if (!allow_empty && value.trim().is_empty())
        || value.len() > max_bytes
        || value.chars().any(char::is_control)
    {
        return Err(GrokModelCatalogError::InvalidMetadata);
    }
    Ok(())
}

pub(crate) fn validate_etag(value: &str) -> Result<String, GrokModelCatalogError> {
    let tag = value.strip_prefix("W/").unwrap_or(value);
    let bytes = tag.as_bytes();
    if value.len() > MAX_ETAG_BYTES
        || bytes.len() < 2
        || bytes.first() != Some(&b'"')
        || bytes.last() != Some(&b'"')
        || !bytes[1..bytes.len() - 1]
            .iter()
            .all(|byte| *byte == 0x21 || (0x23..=0x7e).contains(byte))
    {
        return Err(GrokModelCatalogError::InvalidEtag);
    }
    Ok(value.to_owned())
}

fn valid_secret_header(value: &SecretValue, max_bytes: usize) -> bool {
    !value.is_empty()
        && value.len() <= max_bytes
        && value
            .expose()
            .bytes()
            .all(|byte| (0x20..=0x7e).contains(&byte))
}
