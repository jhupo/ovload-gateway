//! Gemini gateway provider and account maintenance workers.

mod admin;
pub mod config;
pub mod credential;
pub(crate) mod profile;
mod provider;
pub mod transport;

use std::sync::Arc;

use ovload_admin::ports::provider::ProviderAdmin;
use ovload_core::engine::provider::Provider;
use ovload_core::provider_ports::ProviderStorePorts;
use ovload_core::routing::ProviderKind;
use ovload_core::task::WorkerContribution;

pub use config::{GeminiConfig, GeminiConfigError};
pub use provider::GeminiProvider;

/// Gemini Provider 初始化后交给组装根的最小能力集
pub struct ProviderBundle {
    core_provider: Arc<dyn Provider>,
    admin_provider: Arc<dyn ProviderAdmin>,
    worker_contributions: Vec<WorkerContribution>,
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

    pub fn take_worker_contributions(&mut self) -> Vec<WorkerContribution> {
        std::mem::take(&mut self.worker_contributions)
    }
}

/// Build the provider and its catalog and OAuth maintenance workers.
pub async fn initialize(
    config: GeminiConfig,
    ports: ProviderStorePorts,
) -> Result<ProviderBundle, GeminiInitializeError> {
    initialize_with_proxy_probe(config, ports, None).await
}

pub async fn initialize_with_proxy_probe(
    config: GeminiConfig,
    ports: ProviderStorePorts,
    _proxy_probe: Option<Arc<dyn ovload_admin::ports::proxy::ProxyProbe>>,
) -> Result<ProviderBundle, GeminiInitializeError> {
    let provider_kind =
        ProviderKind::new("gemini").map_err(|_| GeminiInitializeError::InvalidProviderKind)?;
    let h2_transport = Arc::new(
        transport::http2::GatewayHttp2Transport::new(config.max_pooled_h2_sessions)
            .map_err(|_| GeminiInitializeError::Transport)?,
    );
    let gemini = Arc::new(provider::GeminiProvider::new(
        provider_kind,
        config,
        ports,
        h2_transport,
    ));
    let release_client = gemini
        .transport()
        .rest_client_builder(None)
        .and_then(reqwest::ClientBuilder::build)
        .map_err(|_| GeminiInitializeError::Transport)?;
    let workers =
        provider::workers::build_worker_contributions(Arc::clone(&gemini), release_client)
            .map_err(|_| GeminiInitializeError::Workers)?;
    let core_provider: Arc<dyn Provider> = Arc::clone(&gemini) as Arc<dyn Provider>;
    let admin_provider: Arc<dyn ProviderAdmin> = Arc::new(admin::GeminiAdminProvider::new(gemini));
    Ok(ProviderBundle {
        core_provider,
        admin_provider,
        worker_contributions: workers,
    })
}

#[derive(Debug, thiserror::Error)]
pub enum GeminiInitializeError {
    #[error("invalid gemini provider kind")]
    InvalidProviderKind,
    #[error("failed to initialize Gemini HTTP/2 transport")]
    Transport,
    #[error("failed to register gemini worker contributions")]
    Workers,
    #[error(transparent)]
    Config(#[from] GeminiConfigError),
}
