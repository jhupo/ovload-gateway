//! Insert missing global model tariffs without changing manually managed pricing.

use std::{
    collections::{BTreeMap, BTreeSet},
    sync::{Arc, Mutex as SyncMutex},
    time::Duration,
};

use futures::{StreamExt, future::BoxFuture};
use ovload_core::{
    lifecycle::CancellationToken,
    routing::RuntimeSnapshot,
    runtime::{RuntimeSnapshotHandle, SnapshotControl},
    task::{ScheduledTask, WorkerCycleContext, WorkerTaskError},
};
use tokio::{sync::Mutex, time::Instant};

use crate::{
    model::{
        MutationActor, MutationContext,
        pricing::{PricingSyncChanges, PricingSyncMode, StoredPricing},
    },
    ports::{pricing::PricingSource, store::SettingsStore},
};

const MAX_ENTRIES: usize = 4096;
const MISSING_COOLDOWN: Duration = Duration::from_secs(3600);
const FETCH_TIMEOUT: Duration = Duration::from_secs(40);

pub(crate) struct PricingBackfill {
    source: Arc<dyn PricingSource>,
    store: Arc<dyn SettingsStore>,
    snapshot: Arc<dyn SnapshotControl>,
    published: RuntimeSnapshotHandle,
    publications: Mutex<futures::channel::mpsc::Receiver<()>>,
    in_flight: Mutex<()>,
    missing: SyncMutex<BTreeMap<(String, String), Instant>>,
}

impl PricingBackfill {
    pub(crate) fn new(
        source: Arc<dyn PricingSource>,
        store: Arc<dyn SettingsStore>,
        snapshot: Arc<dyn SnapshotControl>,
        published: RuntimeSnapshotHandle,
    ) -> Self {
        let publications = Mutex::new(published.subscribe_publications());
        Self {
            source,
            store,
            snapshot,
            published,
            publications,
            in_flight: Mutex::default(),
            missing: SyncMutex::default(),
        }
    }

    fn eligible_missing(
        &self,
        snapshot: &RuntimeSnapshot,
        now: Instant,
    ) -> BTreeMap<String, BTreeSet<String>> {
        let mut eligible = snapshot.unpriced_provider_models();
        let mut missing = self
            .missing
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        missing.retain(|_, until| *until > now);
        eligible.retain(|provider, models| {
            models.retain(|model| !missing.contains_key(&(provider.clone(), model.clone())));
            !models.is_empty()
        });
        eligible
    }

    fn record_missing(&self, key: (String, String), now: Instant) {
        let mut missing = self
            .missing
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        if missing.len() >= MAX_ENTRIES
            && let Some(oldest) = missing
                .iter()
                .min_by_key(|(_, until)| *until)
                .map(|(key, _)| key.clone())
        {
            missing.remove(&oldest);
        }
        missing.insert(key, now + MISSING_COOLDOWN);
    }

    async fn backfill(&self, cancellation: &CancellationToken) -> Result<(), WorkerTaskError> {
        if cancellation.is_cancelled() {
            return Ok(());
        }
        let Ok(_flight) = self.in_flight.try_lock() else {
            return Ok(());
        };
        let Ok(snapshot) = self.published.acquire() else {
            return Ok(());
        };
        let mut missing = self.eligible_missing(&snapshot, Instant::now());
        if missing.is_empty() || cancellation.is_cancelled() {
            return Ok(());
        }
        let stored = self
            .store
            .load_pricing()
            .await
            .map_err(|_| WorkerTaskError::safe("Could not load model pricing for automatic backfill"))?;
        missing.retain(|provider, models| {
            models.retain(|model| !already_stored(&stored, provider, model));
            !models.is_empty()
        });
        if missing.is_empty() {
            return Ok(());
        }
        let fetched = tokio::select! {
            biased;
            () = cancellation.cancelled() => return Ok(()),
            fetched = tokio::time::timeout(FETCH_TIMEOUT, self.source.fetch()) => fetched,
        };
        if cancellation.is_cancelled() {
            return Ok(());
        }
        let Ok(Ok(mut fetched)) = fetched else {
            tracing::warn!("Could not fetch models.dev pricing; automatic backfill will retry with backoff");
            return Err(WorkerTaskError::safe("Could not fetch models.dev pricing for automatic backfill"));
        };
        let Ok(current) = self.published.acquire() else {
            return Ok(());
        };
        let current_missing = current.unpriced_provider_models();
        let mut changes = PricingSyncChanges::new();
        let mut backfilled = Vec::new();
        let now = Instant::now();
        for (provider, models) in missing {
            for model in models {
                if !current_missing.get(&provider).is_some_and(|ids| ids.contains(&model)) {
                    continue;
                }
                let price = fetched
                    .prices
                    .get_mut(&provider)
                    .and_then(|prices| prices.remove(&model));
                if let Some(price) = price.filter(|price| !price.deleted && price.has_base_price()) {
                    backfilled.push(format!("{provider}/{model}"));
                    changes
                        .entry(provider.clone())
                        .or_default()
                        .insert(model, Some(price));
                } else {
                    self.record_missing((provider.clone(), model), now);
                }
            }
        }
        if changes.is_empty() {
            return Ok(());
        }
        let context = MutationContext {
            actor: MutationActor::System,
            request_id: format!("pricing-backfill-{}", uuid::Uuid::new_v4()),
        };
        if cancellation.is_cancelled() {
            return Ok(());
        }
        let revision = self
            .store
            .sync_pricing(changes, PricingSyncMode::InsertMissing, &context)
            .await
            .map_err(|_| WorkerTaskError::safe("Could not commit automatic pricing backfill"))?;
        if cancellation.is_cancelled() {
            return Ok(());
        }
        super::publish_committed(self.snapshot.as_ref(), revision)
            .await
            .map_err(|_| WorkerTaskError::safe("Could not publish automatic pricing backfill"))?;
        tracing::info!(
            count = backfilled.len(),
            models = ?backfilled,
            "Submitted missing model prices for insert-only backfill"
        );
        Ok(())
    }
}

fn already_stored(stored: &StoredPricing, provider: &str, model: &str) -> bool {
    stored.synced.get(provider).is_some_and(|models| models.contains_key(model))
        || stored.overrides
            .get(provider)
            .and_then(|models| models.get(model))
            .is_some_and(|entry| entry.deleted || entry.has_base_price())
}

impl ScheduledTask for PricingBackfill {
    fn run_cycle(&self, context: WorkerCycleContext) -> BoxFuture<'_, Result<(), WorkerTaskError>> {
        Box::pin(async move { self.backfill(context.cancellation()).await })
    }

    fn needs_cycle(&self) -> bool {
        self.published
            .acquire()
            .is_ok_and(|snapshot| !self.eligible_missing(&snapshot, Instant::now()).is_empty())
    }

    fn wait_for_wake(&self) -> Option<BoxFuture<'_, ()>> {
        Some(Box::pin(async {
            let _ = self.publications.lock().await.next().await;
        }))
    }
}
