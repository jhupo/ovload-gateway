//! Native Google Gemini Provider（双通道 Antigravity / GeminiCLI、TLS/H2 指纹与分布式思维签名）

mod admin;
pub mod config;
pub mod credential;
mod provider;
mod telemetry;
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

/// 构造 Gemini 数据面、管理面与受监督后台任务（Unleash 心跳 + 4-RPC Protobuf 遥测）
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
    let (telemetry_queue, telemetry_rx) = telemetry::queue::AntigravityTelemetryQueue::bounded(2048);
    let h2_transport = Arc::new(
        transport::h2_fingerprint::HyperH2AntigravityTransport::new(config.max_pooled_h2_sessions)
            .map_err(|_| GeminiInitializeError::Transport)?,
    );
    let gemini = Arc::new(provider::GeminiProvider::new(
        provider_kind,
        config.clone(),
        ports,
        Arc::clone(&h2_transport),
        telemetry_queue,
    ));
    let workers = provider::workers::build_worker_contributions(
        &config,
        Arc::clone(&gemini),
        telemetry_rx,
    )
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
    #[error("failed to initialize gemini fingerprint transport")]
    Transport,
    #[error("failed to register gemini worker contributions")]
    Workers,
    #[error(transparent)]
    Config(#[from] GeminiConfigError),
}
