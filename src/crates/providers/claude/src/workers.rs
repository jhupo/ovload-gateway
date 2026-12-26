//! Background workers for OAuth refresh, quota recovery, and CLI release sync.

use std::sync::Arc;
use std::time::{Duration, SystemTime};

use futures::{StreamExt, future::BoxFuture};
use ovload_admin::model::provider_credentials::ProviderQuotaRequest;
use ovload_core::account::{CredentialState, ProviderAccountStore};
use ovload_core::routing::ProviderKind;
use ovload_core::task::{
    ScheduledTask, WorkerContribution, WorkerCycleContext, WorkerDefinitionError, WorkerId,
    WorkerKind, WorkerLeaseRequest, WorkerRegistration, WorkerRunnable, WorkerSchedule,
    WorkerTaskError,
};

use super::CLAUDE_PROVIDER_NAME;
use super::ClaudeProvider;
use super::profile::{CLAUDE_CODE_RELEASE_POLL_INTERVAL, ClaudeCliReleaseService};

const WORKER_INITIAL_BACKOFF: Duration = Duration::from_secs(1);
const WORKER_MAXIMUM_BACKOFF: Duration = Duration::from_secs(60);
const WORKER_LEASE_TTL: Duration = Duration::from_secs(15 * 60);
const WORKER_LEASE_RENEWAL: Duration = Duration::from_secs(5 * 60);
const OAUTH_REFRESH_INTERVAL: Duration = Duration::from_secs(30);
const QUOTA_RECOVERY_FALLBACK_INTERVAL: Duration = Duration::from_secs(5 * 60);
const CLI_RELEASE_WORKER_OWNER: &str = "claude-cli-release";

pub(crate) fn worker_contributions(
    provider: Arc<ClaudeProvider>,
    accounts: Arc<dyn ProviderAccountStore>,
    kind: ProviderKind,
    release_service: Arc<ClaudeCliReleaseService>,
) -> Result<Vec<WorkerContribution>, WorkerDefinitionError> {
    let refresh_id = WorkerId::try_new(WorkerKind::OAuthRefresh, CLAUDE_PROVIDER_NAME)?;
    let release_id = WorkerId::try_new(WorkerKind::QuotaCatalogHealth, CLI_RELEASE_WORKER_OWNER)?;
    Ok(vec![
        WorkerContribution::Registration(scheduled_registration(
            refresh_id,
            OAUTH_REFRESH_INTERVAL,
            true,
            Box::new(ClaudeOAuthRefreshTask {
                provider,
                accounts,
                kind,
            }),
        )?),
        WorkerContribution::Registration(scheduled_registration(
            release_id,
            CLAUDE_CODE_RELEASE_POLL_INTERVAL,
            false, // The active CLI profile is local to each process.
            Box::new(ClaudeCliReleaseTask {
                service: release_service,
            }),
        )?),
    ])
}

fn scheduled_registration(
    id: WorkerId,
    interval: Duration,
    requires_lease: bool,
    task: Box<dyn ScheduledTask>,
) -> Result<WorkerRegistration, WorkerDefinitionError> {
    let schedule = WorkerSchedule::try_new(
        interval,
        WORKER_INITIAL_BACKOFF,
        WORKER_MAXIMUM_BACKOFF,
        WORKER_LEASE_TTL,
        WORKER_LEASE_RENEWAL,
    )?;
    let lease = requires_lease
        .then(|| WorkerLeaseRequest::try_new(id.clone(), WORKER_LEASE_TTL))
        .transpose()?;
    WorkerRegistration::try_new(
        id,
        WorkerRunnable::Scheduled {
            schedule,
            lease,
            task,
        },
    )
}

struct ClaudeOAuthRefreshTask {
    provider: Arc<ClaudeProvider>,
    accounts: Arc<dyn ProviderAccountStore>,
    kind: ProviderKind,
}

impl ScheduledTask for ClaudeOAuthRefreshTask {
    fn run_cycle(&self, context: WorkerCycleContext) -> BoxFuture<'_, Result<(), WorkerTaskError>> {
        Box::pin(async move {
            let policy = self
                .provider
                .ports
                .runtime_policy()
                .load_refresh_policy()
                .await
                .map_err(|_| WorkerTaskError::safe("Claude refresh policy unavailable"))?;
            let accounts = self
                .accounts
                .list_for_provider(&self.kind, None)
                .await
                .map_err(|e| WorkerTaskError::safe("Claude accounts unavailable").with_source(e))?;
            let now = SystemTime::now();
            let threshold = now + policy.margin();
            let due = accounts.into_iter().filter_map(|account| {
                let quota_due = account.quota().exhaustion_refresh_due(now, QUOTA_RECOVERY_FALLBACK_INTERVAL);
                let refresh_due = account.access_token_expires_at().is_some_and(|exp| exp <= threshold);
                (account.enabled()
                    && account.authentication_kind() == "oauth"
                    && matches!(
                        account.credential_state(),
                        CredentialState::Unknown | CredentialState::Ready
                    )
                    && (quota_due || refresh_due))
                    .then_some((account, quota_due))
            });
            // Stop admitting work on shutdown; let in-flight credential rotations persist.
            futures::stream::iter(due)
                .take_while(|_| futures::future::ready(!context.cancellation().is_cancelled()))
                .for_each_concurrent(policy.concurrency().get() as usize, |(account, quota_due)| async move {
                    if quota_due {
                        let request = ProviderQuotaRequest {
                            account_id: account.id().clone(),
                            refresh: true,
                            rolling_usage: None,
                        };
                        if let Err(error) = self.provider.fetch_quota(request).await {
                            tracing::warn!(account_id = %account.id(), kind = ?error.kind(),
                                "Claude quota recovery check failed");
                        }
                    } else if let Err(error) = self.provider.fresh_account(account).await {
                        tracing::warn!(kind = ?error.kind(), "Claude background OAuth refresh skipped account");
                    }
                })
                .await;
            Ok(())
        })
    }
}

struct ClaudeCliReleaseTask {
    service: Arc<ClaudeCliReleaseService>,
}

impl ScheduledTask for ClaudeCliReleaseTask {
    fn run_cycle(&self, context: WorkerCycleContext) -> BoxFuture<'_, Result<(), WorkerTaskError>> {
        Box::pin(async move {
            let refresh = self.service.refresh();
            tokio::pin!(refresh);
            let result = tokio::select! {
                () = context.cancellation().cancelled() => return Ok(()),
                result = &mut refresh => result,
            };
            if let Err(err) = result {
                tracing::warn!(error = %err, "Claude CLI npm release check failed");
            }
            Ok(())
        })
    }
}
