//! 将 Unleash 心跳、4-RPC Protobuf 遥测与 OAuth 主动刷新注册为 `ovload-host` 托管的 `WorkerContribution`

use std::sync::Arc;
use std::time::{Duration, SystemTime};

use futures::future::BoxFuture;
use ovload_core::account::CredentialState;
use ovload_core::task::{
    DaemonRestartPolicy, DaemonTask, ScheduledTask, WorkerContribution, WorkerCycleContext,
    WorkerDaemonContext, WorkerDefinitionError, WorkerId, WorkerKind, WorkerLeaseRequest,
    WorkerRegistration, WorkerRunnable, WorkerSchedule, WorkerTaskError,
};
use tokio::sync::{Mutex, mpsc};

use crate::config::GeminiConfig;
use crate::telemetry::queue::TelemetrySample;
use crate::telemetry::{unleash, worker};

use super::GeminiProvider;

const OAUTH_REFRESH_INTERVAL: Duration = Duration::from_secs(30);
const WORKER_INITIAL_BACKOFF: Duration = Duration::from_secs(1);
const WORKER_MAXIMUM_BACKOFF: Duration = Duration::from_secs(60);
const WORKER_LEASE_TTL: Duration = Duration::from_secs(15 * 60);
const WORKER_LEASE_RENEWAL: Duration = Duration::from_secs(5 * 60);

struct GeminiOAuthRefreshTask {
    provider: Arc<GeminiProvider>,
}

impl ScheduledTask for GeminiOAuthRefreshTask {
    fn run_cycle(&self, context: WorkerCycleContext) -> BoxFuture<'_, Result<(), WorkerTaskError>> {
        Box::pin(async move {
            let policy = self
                .provider
                .ports()
                .runtime_policy()
                .load_refresh_policy()
                .await
                .map_err(|_| WorkerTaskError::safe("Gemini refresh policy unavailable"))?;
            let accounts = self
                .provider
                .repository()
                .list_accounts()
                .await
                .map_err(|e| WorkerTaskError::safe("Gemini accounts unavailable").with_source(e))?;
            let threshold = SystemTime::now() + policy.margin();
            for account in accounts {
                if context.cancellation().is_cancelled() {
                    return Ok(());
                }
                if !account.enabled()
                    || account.authentication_kind() != "oauth"
                    || !matches!(
                        account.credential_state(),
                        CredentialState::Unknown | CredentialState::Ready
                    )
                    || account
                        .access_token_expires_at()
                        .is_none_or(|exp| exp > threshold)
                {
                    continue;
                }
                if let Err(err) = self.provider.refresh_oauth_if_needed(account, false).await {
                    tracing::warn!(error = %err, "Gemini background OAuth refresh skipped account");
                }
            }
            Ok(())
        })
    }
}

struct TelemetryDaemonTask {
    provider: Arc<GeminiProvider>,
    receiver: Mutex<Option<mpsc::Receiver<TelemetrySample>>>,
}

impl DaemonTask for TelemetryDaemonTask {
    fn run(&self, context: WorkerDaemonContext) -> BoxFuture<'_, Result<(), WorkerTaskError>> {
        Box::pin(async move {
            let rx = self.receiver.lock().await.take();
            if let Some(rx) = rx {
                context.succeeded();
                worker::run_telemetry_dispatcher_loop(
                    Arc::clone(&self.provider),
                    rx,
                    context.cancellation().clone(),
                )
                .await;
            }
            Ok(())
        })
    }
}

struct UnleashHeartbeatDaemonTask {
    provider: Arc<GeminiProvider>,
    interval: Duration,
}

impl DaemonTask for UnleashHeartbeatDaemonTask {
    fn run(&self, context: WorkerDaemonContext) -> BoxFuture<'_, Result<(), WorkerTaskError>> {
        Box::pin(async move {
            context.succeeded();
            unleash::run_unleash_heartbeat_loop(
                Arc::clone(&self.provider),
                context.cancellation().clone(),
                self.interval,
            )
            .await;
            Ok(())
        })
    }
}

pub fn build_worker_contributions(
    config: &GeminiConfig,
    provider: Arc<GeminiProvider>,
    telemetry_rx: mpsc::Receiver<TelemetrySample>,
) -> Result<Vec<WorkerContribution>, WorkerDefinitionError> {
    let mut list = Vec::new();
    let restart = DaemonRestartPolicy::try_new(Duration::from_secs(2), Duration::from_secs(30))?;

    let refresh_id = WorkerId::try_new(WorkerKind::OAuthRefresh, "provider.gemini.oauth_refresh")?;
    let refresh_schedule = WorkerSchedule::try_new(
        OAUTH_REFRESH_INTERVAL,
        WORKER_INITIAL_BACKOFF,
        WORKER_MAXIMUM_BACKOFF,
        WORKER_LEASE_TTL,
        WORKER_LEASE_RENEWAL,
    )?;
    let refresh_lease = WorkerLeaseRequest::try_new(refresh_id.clone(), WORKER_LEASE_TTL)?;
    list.push(WorkerContribution::Registration(WorkerRegistration::try_new(
        refresh_id,
        WorkerRunnable::Scheduled {
            schedule: refresh_schedule,
            lease: Some(refresh_lease),
            task: Box::new(GeminiOAuthRefreshTask {
                provider: Arc::clone(&provider),
            }),
        },
    )?));

    if config.enable_telemetry {
        let id = WorkerId::try_new(WorkerKind::OpsFlush, "provider.gemini.telemetry")?;
        let reg = WorkerRegistration::try_new(
            id,
            WorkerRunnable::Daemon {
                restart,
                task: Box::new(TelemetryDaemonTask {
                    provider: Arc::clone(&provider),
                    receiver: Mutex::new(Some(telemetry_rx)),
                }),
            },
        )?;
        list.push(WorkerContribution::Registration(reg));
    }

    if config.enable_unleash_heartbeat {
        let id = WorkerId::try_new(WorkerKind::QuotaCatalogHealth, "provider.gemini.unleash")?;
        let reg = WorkerRegistration::try_new(
            id,
            WorkerRunnable::Daemon {
                restart,
                task: Box::new(UnleashHeartbeatDaemonTask {
                    provider,
                    interval: Duration::from_secs(300),
                }),
            },
        )?;
        list.push(WorkerContribution::Registration(reg));
    }

    Ok(list)
}
