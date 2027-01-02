//! Grok CLI wire identity used at runtime.

use std::{
    sync::{Arc, RwLock},
    time::Duration,
};

use chrono::{DateTime, Utc};
use futures::future::BoxFuture;
use ovload_core::{provider_ports::ProviderRuntimePolicyPort, routing::ProviderKind};
use reqwest::{Client, redirect::Policy};
use serde::{Deserialize, Serialize};
use url::Url;

use super::client_profile::{ClientProfileError, GrokClientProfileSelection};
use super::network::{BoundedBody, build_client_with_optional_custom_ca, collect_bounded};

/// Grok CLI identity with a built-in baseline for release checks.
#[derive(Debug, Clone, Deserialize, Serialize, PartialEq, Eq)]
pub struct XaiWireProfile {
    pub client_identifier: String,
    pub client_version: String,
    pub client_mode: String,
    pub target_os: String,
    pub target_arch: String,
    pub verified_at: DateTime<Utc>,
}

impl Default for XaiWireProfile {
    fn default() -> Self {
        Self {
            client_identifier: "grok-shell".to_owned(),
            client_version: "1.0.116".to_owned(),
            client_mode: "headless".to_owned(),
            target_os: "linux".to_owned(),
            target_arch: "x86_64".to_owned(),
            verified_at: DateTime::UNIX_EPOCH + chrono::Duration::seconds(1_798_243_200),
        }
    }
}

impl XaiWireProfile {
    #[must_use]
    pub fn user_agent(&self) -> String {
        // Keep the UA product name separate from `x-grok-client-identifier`.
        let arch = match self.target_arch.as_str() {
            "arm64" => "aarch64",
            arch => arch,
        };
        format!(
            "grok-shell/{} ({}; {arch})",
            self.client_version, self.target_os
        )
    }
}

#[test]
fn account_os_user_agents() {
    use ovload_core::account::ClientOsFamily::*;
    let mut profile = XaiWireProfile::default();
    for (os, expected) in [(Windows, "windows; x86_64"), (Macos, "macos; aarch64"), (Linux, "linux; x86_64")] {
        super::client_profile::GrokClientProfileSelection::apply_account_os(&mut profile, os);
        assert_eq!(profile.user_agent(), format!("grok-shell/{} ({expected})", profile.client_version));
    }
}

#[derive(Clone)]
pub struct XaiWireProfileState {
    baseline: Arc<XaiWireProfile>,
    runtime: Option<Arc<RuntimeWireProfile>>,
}

struct RuntimeWireProfile {
    provider: ProviderKind,
    policy: Arc<dyn ProviderRuntimePolicyPort>,
    active: RwLock<XaiWireProfile>,
}

impl std::fmt::Debug for XaiWireProfileState {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        self.snapshot().fmt(formatter)
    }
}

impl XaiWireProfileState {
    #[must_use]
    pub fn new(profile: XaiWireProfile) -> Self {
        Self { baseline: Arc::new(profile), runtime: None }
    }

    pub(crate) fn with_runtime_policy(
        mut self,
        provider: ProviderKind,
        policy: Arc<dyn ProviderRuntimePolicyPort>,
        initial: &GrokClientProfileSelection,
    ) -> Result<Self, ClientProfileError> {
        let active = initial.resolve(&self)?;
        self.runtime = Some(Arc::new(RuntimeWireProfile {
            provider, policy, active: RwLock::new(active),
        }));
        Ok(self)
    }

    pub(crate) fn baseline(&self) -> XaiWireProfile {
        self.baseline.as_ref().clone()
    }

    pub(crate) async fn load_active(&self) -> Result<XaiWireProfile, ClientProfileError> {
        let Some(runtime) = &self.runtime else {
            return Ok(self.baseline());
        };
        let configuration = runtime.policy.load_request_profile(&runtime.provider).await
            .map_err(|_| ClientProfileError)?;
        let profile = match configuration {
            Some(configuration) => GrokClientProfileSelection::parse(&configuration)?.resolve(self)?,
            None => self.baseline(),
        };
        *runtime.active.write().unwrap_or_else(std::sync::PoisonError::into_inner) = profile.clone();
        Ok(profile)
    }

    #[must_use]
    pub fn client_identifier(&self) -> String {
        self.snapshot().client_identifier
    }
    #[must_use]
    pub fn client_version(&self) -> String {
        self.snapshot().client_version
    }
    #[must_use]
    pub fn client_mode(&self) -> String {
        self.snapshot().client_mode
    }
    #[must_use]
    pub fn target_os(&self) -> String {
        self.snapshot().target_os
    }
    #[must_use]
    pub fn target_arch(&self) -> String {
        self.snapshot().target_arch
    }
    #[must_use]
    pub fn verified_at(&self) -> DateTime<Utc> {
        self.snapshot().verified_at
    }

    #[must_use]
    pub fn user_agent(&self) -> String {
        self.snapshot().user_agent()
    }

    #[must_use]
    pub fn snapshot(&self) -> XaiWireProfile {
        self.runtime.as_ref().map_or_else(|| self.baseline(), |runtime| {
            runtime.active.read().unwrap_or_else(std::sync::PoisonError::into_inner).clone()
        })
    }
}

pub const GROK_CLI_RELEASE_URL: &str = "https://registry.npmjs.org/@xai-official%2Fgrok/latest";
pub const GROK_CLI_RELEASE_POLL_INTERVAL: Duration = Duration::from_secs(24 * 60 * 60);

const RELEASE_TIMEOUT: Duration = Duration::from_secs(30);
const MAX_RELEASE_BYTES: usize = 64 * 1024;

pub trait GrokCliReleaseTransport: Send + Sync {
    fn fetch(&self) -> BoxFuture<'_, Result<String, GrokCliReleaseError>>;
}

#[derive(Clone)]
pub struct OfficialGrokCliReleaseTransport {
    client: Client,
    endpoint: Url,
}

impl OfficialGrokCliReleaseTransport {
    pub fn new() -> Result<Self, GrokCliReleaseError> {
        let endpoint =
            Url::parse(GROK_CLI_RELEASE_URL).map_err(|_| GrokCliReleaseError::InvalidEndpoint)?;
        let client = build_client_with_optional_custom_ca(Client::builder()
            .use_rustls_tls()
            .https_only(true)
            .no_proxy()
            .redirect(Policy::none())
            .connect_timeout(Duration::from_secs(10))
            .timeout(RELEASE_TIMEOUT)
            .user_agent(XaiWireProfile::default().user_agent()))
            .map_err(|_| GrokCliReleaseError::ClientInitialization)?;
        Ok(Self { client, endpoint })
    }
}

impl GrokCliReleaseTransport for OfficialGrokCliReleaseTransport {
    fn fetch(&self) -> BoxFuture<'_, Result<String, GrokCliReleaseError>> {
        Box::pin(async move {
            let response = self.client.get(self.endpoint.clone()).header(reqwest::header::ACCEPT, "application/json").send().await?;
            if !response.status().is_success() {
                return Err(GrokCliReleaseError::HttpStatus(response.status().as_u16()));
            }
            match collect_bounded(response, MAX_RELEASE_BYTES).await? {
                BoundedBody::Body(body) => parse_release(&body),
                BoundedBody::TooLarge => Err(GrokCliReleaseError::ResponseTooLarge),
            }
        })
    }
}

#[derive(Clone)]
pub struct GrokCliReleaseService {
    transport: Arc<dyn GrokCliReleaseTransport>,
    status: GrokCliReleaseStatus,
}

impl GrokCliReleaseService {
    #[must_use]
    pub fn new(transport: Arc<dyn GrokCliReleaseTransport>) -> Self {
        Self {
            transport,
            status: GrokCliReleaseStatus::default(),
        }
    }

    #[must_use]
    pub fn status(&self) -> GrokCliReleaseStatus {
        self.status.clone()
    }

    pub async fn refresh(&self) -> Result<String, GrokCliReleaseError> {
        let checked_at = Utc::now();
        let result = self.transport.fetch().await;
        match result {
            Ok(version) => {
                // Report the latest release without automatically changing the outbound identity.
                self.status.record_success(checked_at, version.clone());
                Ok(version)
            }
            Err(error) => {
                self.status.record_failure(checked_at, &error);
                Err(error)
            }
        }
    }
}

/// Result of the most recent official Grok CLI release check.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct GrokCliReleaseSnapshot {
    pub checked_at: Option<DateTime<Utc>>,
    pub latest_version: Option<String>,
    pub last_error: Option<String>,
}

/// Shared release-check status for the provider.
#[derive(Debug, Clone, Default)]
pub struct GrokCliReleaseStatus {
    snapshot: Arc<RwLock<GrokCliReleaseSnapshot>>,
}

impl GrokCliReleaseStatus {
    #[must_use]
    pub fn snapshot(&self) -> GrokCliReleaseSnapshot {
        self.snapshot
            .read()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .clone()
    }

    fn record_success(&self, checked_at: DateTime<Utc>, latest_version: String) {
        *self
            .snapshot
            .write()
            .unwrap_or_else(std::sync::PoisonError::into_inner) = GrokCliReleaseSnapshot {
            checked_at: Some(checked_at),
            latest_version: Some(latest_version),
            last_error: None,
        };
    }

    fn record_failure(&self, checked_at: DateTime<Utc>, error: &GrokCliReleaseError) {
        let mut snapshot = self
            .snapshot
            .write()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        snapshot.checked_at = Some(checked_at);
        snapshot.last_error = Some(error.to_string());
    }
}

#[derive(Deserialize)]
struct NpmRelease {
    version: String,
}

fn parse_release(body: &[u8]) -> Result<String, GrokCliReleaseError> {
    let release: NpmRelease =
        serde_json::from_slice(body).map_err(|_| GrokCliReleaseError::InvalidDocument)?;
    if semver::Version::parse(&release.version).is_err() {
        return Err(GrokCliReleaseError::InvalidVersion);
    }
    Ok(release.version)
}

#[derive(Debug, thiserror::Error)]
pub enum GrokCliReleaseError {
    #[error("Grok CLI release client initialization failed")]
    ClientInitialization,
    #[error("Grok CLI release endpoint is invalid")]
    InvalidEndpoint,
    #[error("Grok CLI release request failed")]
    Request(#[from] reqwest::Error),
    #[error("Grok CLI release endpoint returned HTTP {0}")]
    HttpStatus(u16),
    #[error("Grok CLI release response exceeded the size limit")]
    ResponseTooLarge,
    #[error("Grok CLI release document is invalid")]
    InvalidDocument,
    #[error("Grok CLI release version is invalid")]
    InvalidVersion,
}
