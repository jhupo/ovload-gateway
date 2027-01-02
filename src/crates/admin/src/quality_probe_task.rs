use std::{sync::Arc, time::Duration};

use chrono::Utc;
use ovload_core::{
    account::{CredentialState, ProviderAccountId},
    task::{ScheduledTask, WorkerCycleContext, WorkerTaskError},
};

use crate::{
    model::{MutationActor, MutationContext},
    ports::store::{AccountRuntimeStore, AccountStore},
    use_case::accounts::AccountsService,
};

pub(crate) const INTERVAL: Duration = Duration::from_secs(60);
pub(crate) const WORKER_LEASE_TTL: Duration = Duration::from_secs(15 * 60);

pub(crate) struct QualityProbeTask {
    pub(crate) accounts: Arc<dyn AccountsService>,
    pub(crate) store: Arc<dyn AccountStore>,
    pub(crate) runtime: Arc<dyn AccountRuntimeStore>,
}

impl ScheduledTask for QualityProbeTask {
    fn run_cycle(
        &self,
        context: WorkerCycleContext,
    ) -> futures::future::BoxFuture<'_, Result<(), WorkerTaskError>> {
        Box::pin(async move {
            let schedule = self
                .store
                .load_channel_quality_probe_schedule()
                .await
                .map_err(|_| WorkerTaskError::safe("Cannot read channel quality probe schedule"))?;
            if !schedule.enabled || schedule.group_ids.is_empty() {
                return Ok(());
            }
            let due = self
                .store
                .due_quality_probe_accounts(Utc::now(), &schedule, 3)
                .await
                .map_err(|_| WorkerTaskError::safe("Cannot list due quality probes"))?;
            for id in due {
                if context.cancellation().is_cancelled() {
                    break;
                }
                let runtime = self
                    .runtime
                    .account_runtime(std::slice::from_ref(&id))
                    .await
                    .map_err(|_| WorkerTaskError::safe("Cannot read account activity"))?;
                let busy = runtime
                    .in_flight
                    .as_ref()
                    .ok_or_else(|| WorkerTaskError::safe("Account activity unavailable"))?
                    .get(&id)
                    .is_some_and(|count| *count > 0);
                let schedule = self
                    .store
                    .load_channel_quality_probe_schedule()
                    .await
                    .map_err(|_| {
                        WorkerTaskError::safe("Cannot read channel quality probe schedule")
                    })?;
                if !schedule.enabled || schedule.group_ids.is_empty() {
                    break;
                }
                let Some(item) = self
                    .store
                    .load_account(&id, runtime)
                    .await
                    .map_err(|_| WorkerTaskError::safe("Cannot read account quality"))?
                else {
                    continue;
                };
                let in_monitored_group = item
                    .account
                    .groups
                    .iter()
                    .any(|group| group.enabled && schedule.group_ids.iter().any(|gid| gid == group.id.as_str()));
                let mut snapshot = item.account.quality.unwrap_or_default();
                let now = Utc::now();
                let cutoff = now - chrono::Duration::hours(i64::from(schedule.interval_hours));
                if !item.account.enabled
                    || !in_monitored_group
                    || !matches!(
                        item.account.credential_state,
                        CredentialState::Ready | CredentialState::Unknown
                    )
                    || snapshot.checked_at.is_some_and(|checked| checked > cutoff)
                    || snapshot.deferred_until.is_some_and(|until| until > now)
                {
                    continue;
                }
                if busy {
                    snapshot.deferred_until = Some(now + chrono::Duration::minutes(5));
                    if let Err(error) = self.store.save_quality_status(&id, &snapshot, None).await {
                        tracing::warn!(account_id = %id, kind = ?error.kind(), "Could not defer quality probe");
                    }
                    continue;
                }
                let account_id = ProviderAccountId::new(id)
                    .map_err(|_| WorkerTaskError::safe("Invalid quality probe account ID"))?;
                let system = MutationContext {
                    actor: MutationActor::System,
                    request_id: format!("quality-{}", uuid::Uuid::new_v4()),
                };
                if let Err(error) = self
                    .accounts
                    .run_quality_probe(&system, account_id, None, None)
                    .await
                {
                    tracing::warn!(request_id = %system.request_id, kind = ?error.kind(), "Quality probe failed");
                }
            }
            Ok(())
        })
    }
}
