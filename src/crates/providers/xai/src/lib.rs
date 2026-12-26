// Modified for Ovload on 2026-10-27: workspace integration.

//! Official Grok Build OAuth provider.

mod admin;
mod api_key;
mod credential;
mod provider;
mod reasoning_replay;
mod tool_choice;
pub mod transport;

pub use api_key::{XaiApiBundle, initialize_xai_api};

use std::sync::Arc;
use std::time::Duration;

use ovload_admin::ports::provider::ProviderAdmin;
use ovload_core::account::ProviderAccountStore;
use ovload_core::engine::provider::Provider;
use ovload_core::provider_ports::ProviderStorePorts;
use ovload_core::routing::ProviderKind;
use ovload_core::task::WorkerContribution;

use crate::admin::{XaiAdminProvider, XaiAdminServices};
use crate::transport::profile::OfficialGrokCliReleaseTransport;

pub use transport::{XaiWireProfile, XaiWireProfileState};

pub use credential::{
    AllowedRedirectUri, AuthorizationCallback, AuthorizationCodeGrant, CallbackRejection,
    ConfigError, CreateGrokCredential, DiscoveryDocument, DueGrokCredential,
    FailureClass, FormField, FormValue, GROK_FREE_ROLLING_WINDOW_SECONDS,
    GrokAccountExport, GrokAccountProfile, GrokAccountSessionSelector, GrokBillingPresentation,
    GrokCatalogCache, GrokCatalogCacheError, GrokCatalogScope, GrokCredentialAdmin,
    GrokCredentialCatalogCache, GrokCredentialCatalogError, GrokCredentialCatalogSeed,
    GrokCredentialCatalogService, GrokCredentialLifecycle, GrokCredentialQuotaService,
    GrokCredentialRecord, GrokCredentialRecovery, GrokCredentialRecoveryOutcome,
    GrokCredentialRefreshError, GrokCredentialRefreshOutcome, GrokCredentialRefreshService,
    GrokCredentialRefresher, GrokCredentialRepository, GrokCredentialRepositoryError,
    GrokOAuthClient, GrokOAuthConfig, GrokOAuthImportCandidate, GrokOAuthImportDocument,
    GrokOAuthImportEntry, GrokOAuthImportError, GrokOAuthImportMetadata, GrokOAuthImportTokens,
    GrokOAuthRefreshClient, GrokOAuthSecret, GrokPlanCatalog, GrokQuotaError, GrokQuotaPeriodKind,
    GrokQuotaSnapshot, GrokRefreshFailure, GrokRefreshTokens, HttpHeader, HttpMethod, OAuthError,
    OAuthErrorCode, OAuthHttpRequest, OAuthHttpResponse, OAuthHttpTransport, OAuthOperation,
    OAuthPrincipal, OFFICIAL_CLIENT_ID, OFFICIAL_ISSUER, OFFICIAL_REDIRECT_URI, OFFICIAL_SCOPES,
    PendingAuthorization, Pkce, PreparedGrokCredentialRotation,
    PreparedGrokCredentialRotationGuard, ProtocolViolation, RedirectUriAllowlist,
    RefreshTokenGrant, RefreshedTokenSet, ReqwestOidcTokenVerifier, RotateGrokCredential,
    RotateManagedGrokCredential, SecretValue, TokenCandidate, TokenVerificationContext,
    TokenVerifier, TransportFailure, TransportFailureKind, TransportFuture,
    UpdateGrokCredentialState, VerificationEvidence, VerificationFailure, VerificationFlow,
    VerificationFuture, VerificationMethod, VerifiedGrokAccount, VerifiedTokenSet,
    parse_oauth_error, parse_refresh_success,
};
pub use provider::GrokBuildProvider;
pub use transport::profile::{
    GROK_CLI_RELEASE_URL, GrokCliReleaseError, GrokCliReleaseService, GrokCliReleaseSnapshot,
    GrokCliReleaseStatus, GrokCliReleaseTransport,
};
pub use transport::{
    GROK_BILLING_URL, GROK_CLI_BASE_URL, GROK_MODEL_CATALOG_URL, GROK_SUBSCRIPTION_URL,
    GrokBillingClient, GrokBillingError, GrokBillingRequest, GrokBillingSnapshot,
    GrokBillingTransport, GrokBillingTransportError, GrokBillingTransportErrorKind,
    GrokBillingTransportFuture, GrokBillingTransportResponse, GrokCanonicalDecoder,
    GrokCatalogApiBackend, GrokCatalogCapabilities, GrokCatalogCapabilityEvidence,
    GrokCatalogLimits, GrokCatalogMetadata, GrokCatalogModel, GrokCatalogReasoningEffort,
    GrokCompactionDecodeError, GrokCompactionRequest,
    GrokCompactionSummaryDecoder, GrokCredentialFailure, GrokCredentialFeedbackFuture,
    GrokDnsResolutionError, GrokDnsResolutionPlan, GrokDnsResolutionPolicy, GrokEndpointPolicy,
    GrokHeader, GrokHeaderValue, GrokInferenceChunkStream, GrokInferenceClientCacheStatus,
    GrokInferenceDnsObservation, GrokInferenceDnsSource, GrokInferenceRequest,
    GrokInferenceResponse, GrokInferenceTransport, GrokInferenceTransportError,
    GrokInferenceTransportErrorKind, GrokInferenceTransportFuture, GrokInferenceTransportMetrics,
    GrokModelCatalogClient, GrokModelCatalogError, GrokModelCatalogRequest,
    GrokModelCatalogSession, GrokModelCatalogSessionError, GrokModelCatalogSnapshot,
    GrokModelCatalogTransport, GrokModelCatalogTransportError, GrokModelCatalogTransportErrorKind,
    GrokModelCatalogTransportFuture, GrokModelCatalogTransportResponse, GrokProviderConfigError,
    GrokRequestEncodeError, GrokReqwestTransportBuildError,
    GrokResponsesRequest, GrokSessionAffinityKey, GrokSessionBinding, GrokSessionDataError,
    GrokSessionLeaseGuard, GrokSessionSelection, GrokSessionSelector, GrokSessionSelectorError,
    GrokSessionSelectorFuture, MAX_GROK_BILLING_BYTES, MAX_GROK_MODEL_CATALOG_BYTES,
    OfficialGrokEndpointPolicy, ReqwestGrokInferenceTransport, ReqwestGrokModelCatalogTransport,
    ReqwestOAuthTransport, SelectedGrokSession, XAI_PROVIDER_NAME, build_grok_headers,
    grok_billing_breakdown_with_tier, parse_grok_billing,
    parse_grok_model_catalog,
};

/// Capabilities exposed to the application after xAI initialization.
pub struct ProviderBundle {
    core_provider: Arc<dyn Provider>,
    admin_provider: Arc<dyn ProviderAdmin>,
    worker_contributions: Vec<WorkerContribution>,
}

/// Constructs the xAI provider, admin interface, and background tasks.
pub async fn initialize(ports: ProviderStorePorts) -> Result<ProviderBundle, XaiInitializeError> {
    let profile = XaiWireProfileState::new(XaiWireProfile::default());
    let oauth_config = GrokOAuthConfig::official().map_err(XaiInitializeError::Config)?;
    let cli_release = Arc::new(GrokCliReleaseService::new(Arc::new(
        OfficialGrokCliReleaseTransport::new().map_err(|_| XaiInitializeError::Transport)?,
    )));
    let cli_release_status = cli_release.status();
    let provider_kind =
        ProviderKind::new(XAI_PROVIDER_NAME).map_err(|_| XaiInitializeError::ProviderKind)?;
    let accounts: Arc<dyn ProviderAccountStore> = ports.accounts();
    let leases = ports.leases();
    let cooldowns = ports.cooldowns();
    let account_feedback = ports.account_feedback();
    let runtime_policy = ports.runtime_policy();
    let initial_profile = transport::client_profile::GrokClientProfileSelection::default()
        .document()
        .map_err(|_| XaiInitializeError::RuntimePolicy)?;
    let configured_profile = runtime_policy
        .initialize_request_profile(&provider_kind, initial_profile)
        .await
        .map_err(|_| XaiInitializeError::RuntimePolicy)?;
    let selection = transport::client_profile::GrokClientProfileSelection::parse(&configured_profile)
        .map_err(|_| XaiInitializeError::RuntimePolicy)?;
    let profile = profile.with_runtime_policy(provider_kind.clone(), Arc::clone(&runtime_policy), &selection)
        .map_err(|_| XaiInitializeError::RuntimePolicy)?;
    let repository = GrokCredentialRepository::new(Arc::clone(&accounts));
    let endpoint_policy: Arc<dyn GrokEndpointPolicy> = Arc::new(OfficialGrokEndpointPolicy);

    let catalog_cache = Arc::new(
        GrokCatalogCache::new(ports.catalog_cache()).map_err(|_| XaiInitializeError::Catalog)?,
    );
    let catalog_cache_port: Arc<dyn GrokCredentialCatalogCache> = catalog_cache.clone();
    let inference = ReqwestGrokInferenceTransport::new(Arc::clone(&endpoint_policy))
        .map_err(|_| XaiInitializeError::Transport)?;
    let upstream_catalog = Arc::new(
        ReqwestGrokModelCatalogTransport::new(Arc::clone(&endpoint_policy))
            .map_err(|_| XaiInitializeError::Transport)?
            .with_inference_companion(&inference),
    );
    let catalog_transport: Arc<dyn GrokModelCatalogTransport> = upstream_catalog.clone();
    let billing_transport: Arc<dyn GrokBillingTransport> = upstream_catalog;
    let catalog = Arc::new(GrokCredentialCatalogService::new(
        repository.clone(),
        catalog_transport,
        catalog_cache_port,
        profile.clone(),
    ));
    let quota = Arc::new(GrokCredentialQuotaService::new(
        repository.clone(),
        billing_transport,
        profile.clone(),
    ));
    let selector: Arc<dyn GrokSessionSelector> = Arc::new(GrokAccountSessionSelector::new(
        provider_kind.clone(),
        repository.clone(),
        catalog_cache,
        Arc::clone(&quota),
        Arc::clone(&leases),
        Arc::clone(&cooldowns),
        Arc::clone(&account_feedback),
    ));
    let inference: Arc<dyn GrokInferenceTransport> = Arc::new(inference);
    let oauth_transport: Arc<dyn OAuthHttpTransport> = Arc::new(
        ReqwestOAuthTransport::new(Arc::clone(&endpoint_policy))
            .map_err(|_| XaiInitializeError::Transport)?,
    );
    let token_verifier: Arc<dyn TokenVerifier> = Arc::new(
        ReqwestOidcTokenVerifier::new(endpoint_policy, Duration::from_secs(60 * 60))
            .map_err(|_| XaiInitializeError::Transport)?
            .with_wire_profile(profile.clone()),
    );
    let oauth = Arc::new(GrokOAuthClient::new(
        oauth_config.clone(),
        profile.clone(),
        oauth_transport,
        token_verifier,
    ));
    let refresher: Arc<dyn GrokCredentialRefresher> =
        Arc::new(GrokOAuthRefreshClient::new(Arc::clone(&oauth)));
    let refresh = Arc::new(GrokCredentialRefreshService::new(
        repository.clone(),
        refresher,
        Arc::clone(&catalog),
        Arc::clone(&leases),
        ports.credential_state(),
        Arc::clone(&runtime_policy),
    ));
    let credential_recovery: Arc<dyn GrokCredentialRecovery> = refresh.clone();
    let core_provider: Arc<dyn Provider> = Arc::new(
        GrokBuildProvider::new(
            selector,
            inference,
            Arc::clone(&catalog),
            credential_recovery,
            account_feedback,
            profile.clone(),
        )
        .map_err(|_| XaiInitializeError::Transport)?,
    );
    let admin_provider: Arc<dyn ProviderAdmin> = Arc::new(XaiAdminProvider::new(
        provider_kind.clone(),
        profile,
        Arc::clone(&accounts),
        XaiAdminServices {
            repository,
            oauth_config,
            oauth,
            pending: ports.oauth_pending(),
            refresh: Arc::clone(&refresh),
            quota: Arc::clone(&quota),
            catalog: Arc::clone(&catalog),
            cooldowns: Arc::clone(&cooldowns),
        },
        cli_release_status,
    ));
    let worker_contributions = provider::worker_contributions(
        refresh,
        quota,
        catalog,
        accounts,
        provider_kind,
        cli_release,
    )
    .map_err(|_| XaiInitializeError::Worker)?;

    Ok(ProviderBundle {
        core_provider,
        admin_provider,
        worker_contributions,
    })
}

impl ProviderBundle {
    #[must_use]
    pub fn core_provider(&self) -> Arc<dyn Provider> {
        Arc::clone(&self.core_provider)
    }

    #[must_use]
    pub fn admin_provider(&self) -> Arc<dyn ProviderAdmin> {
        Arc::clone(&self.admin_provider)
    }

    /// Transfers worker contributions once to prevent duplicate registration.
    pub fn take_worker_contributions(&mut self) -> Vec<WorkerContribution> {
        std::mem::take(&mut self.worker_contributions)
    }
}

/// Redacted xAI initialization failures.
#[derive(Debug, thiserror::Error)]
pub enum XaiInitializeError {
    #[error(transparent)]
    Config(ConfigError),
    #[error("xAI runtime policy is unavailable")]
    RuntimePolicy,
    #[error("xAI Provider kind is invalid")]
    ProviderKind,
    #[error("xAI transport could not initialize")]
    Transport,
    #[error("xAI model catalog could not initialize")]
    Catalog,
    #[error("xAI worker plan is invalid")]
    Worker,
}
