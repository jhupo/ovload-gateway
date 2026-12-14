//! Scheduled maintenance for Gemini OAuth credentials and account catalogs.

use std::sync::Arc;
use std::time::{Duration, SystemTime};

use super::GeminiProvider;
use futures::{StreamExt, future::BoxFuture};
use ovload_core::account::CredentialState;
use ovload_core::task::{
    ScheduledTask, WorkerContribution, WorkerCycleContext, WorkerDefinitionError, WorkerId,
    WorkerKind, WorkerLeaseRequest, WorkerRegistration, WorkerRunnable, WorkerSchedule,
    WorkerTaskError,
};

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
            let due = accounts.into_iter().filter(|account| {
                account.enabled()
                    && account.authentication_kind() == "oauth"
                    && matches!(
                        account.credential_state(),
                        CredentialState::Unknown | CredentialState::Ready
                    )
                    && account
                        .access_token_expires_at()
                        .is_some_and(|exp| exp <= threshold)
            });
            // Stop admitting work on shutdown; let in-flight credential rotations persist.
            futures::stream::iter(due)
                .take_while(|_| futures::future::ready(!context.cancellation().is_cancelled()))
                .for_each_concurrent(policy.concurrency().get() as usize, |account| async move {
                    let account_id = account.id().clone();
                    if let Err(err) = self.provider.refresh_oauth_if_needed(account, false).await {
                        tracing::warn!(provider = "gemini", account_id = %account_id,
                            operation = "gemini_oauth_worker", error_kind = ?err.kind(),
                            "Gemini background OAuth refresh skipped account");
                    }
                })
                .await;
            Ok(())
        })
    }
}

struct GeminiCatalogRefreshTask {
    provider: Arc<GeminiProvider>,
}

impl ScheduledTask for GeminiCatalogRefreshTask {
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
            let eligible = accounts.into_iter().filter(|account| {
                account.enabled()
                    && matches!(
                        account.credential_state(),
                        CredentialState::Ready | CredentialState::Unknown
                    )
            });
            futures::stream::iter(eligible)
                .take_while(|_| futures::future::ready(!context.cancellation().is_cancelled()))
                .for_each_concurrent(policy.concurrency().get() as usize, |account| async move {
                    if self
                        .provider
                        .account_catalogs
                        .refresh_due(account.id(), account.revision())
                        && let Err(error) = self.provider.account_catalog(account.id(), false).await
                    {
                        tracing::warn!(provider = "gemini", account_id = %account.id(),
                            operation = "gemini_catalog_worker", error_kind = ?error.kind(),
                            "Gemini catalog sync unavailable");
                    }
                })
                .await;
            Ok(())
        })
    }
}

struct GeminiCliReleaseTask {
    provider: Arc<GeminiProvider>,
    client: reqwest::Client,
}

impl ScheduledTask for GeminiCliReleaseTask {
    fn run_cycle(&self, context: WorkerCycleContext) -> BoxFuture<'_, Result<(), WorkerTaskError>> {
        Box::pin(async move {
            tokio::select! {
                () = context.cancellation().cancelled() => {}
                () = self.provider.cli_release.refresh(&self.client) => {}
            }
            Ok(())
        })
    }
}

pub fn build_worker_contributions(
    provider: Arc<GeminiProvider>,
    release_client: reqwest::Client,
) -> Result<Vec<WorkerContribution>, WorkerDefinitionError> {
    let mut list = Vec::new();

    list.push(WorkerContribution::Registration(
        WorkerRegistration::try_new(
            WorkerId::try_new(WorkerKind::QuotaCatalogHealth, "gemini-cli-release")?,
            WorkerRunnable::Scheduled {
                schedule: WorkerSchedule::try_new(
                    crate::profile::CLI_RELEASE_POLL_INTERVAL,
                    WORKER_INITIAL_BACKOFF,
                    WORKER_MAXIMUM_BACKOFF,
                    WORKER_LEASE_TTL,
                    WORKER_LEASE_RENEWAL,
                )?,
                lease: None,
                task: Box::new(GeminiCliReleaseTask {
                    provider: Arc::clone(&provider),
                    client: release_client,
                }),
            },
        )?,
    ));

    let refresh_id = WorkerId::try_new(WorkerKind::OAuthRefresh, "provider.gemini.oauth_refresh")?;
    let refresh_schedule = WorkerSchedule::try_new(
        OAUTH_REFRESH_INTERVAL,
        WORKER_INITIAL_BACKOFF,
        WORKER_MAXIMUM_BACKOFF,
        WORKER_LEASE_TTL,
        WORKER_LEASE_RENEWAL,
    )?;
    let catalog_id = WorkerId::try_new(WorkerKind::QuotaCatalogHealth, "provider.gemini.catalog")?;
    list.push(WorkerContribution::Registration(
        WorkerRegistration::try_new(
            catalog_id,
            WorkerRunnable::Scheduled {
                schedule: refresh_schedule,
                // Each process publishes its own in-memory catalog.
                lease: None,
                task: Box::new(GeminiCatalogRefreshTask {
                    provider: Arc::clone(&provider),
                }),
            },
        )?,
    ));
    let refresh_lease = WorkerLeaseRequest::try_new(refresh_id.clone(), WORKER_LEASE_TTL)?;
    list.push(WorkerContribution::Registration(
        WorkerRegistration::try_new(
            refresh_id,
            WorkerRunnable::Scheduled {
                schedule: refresh_schedule,
                lease: Some(refresh_lease),
                task: Box::new(GeminiOAuthRefreshTask { provider }),
            },
        )?,
    ));

    Ok(list)
}
