use std::collections::HashMap;
use std::future::Future;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex as SyncMutex, RwLock};
use std::time::Duration;

use chrono::{DateTime, Utc};
use ovload_admin::ports::provider::{ProviderAdminError, ProviderAdminErrorKind};
use ovload_core::account::{CredentialRevision, ProviderAccountId};
use tokio::sync::Mutex;
use tokio::time::Instant;

use crate::transport::catalog::GeminiCatalogSnapshot;

const CATALOG_TTL: Duration = Duration::from_secs(30 * 60);
const REFRESH_AFTER: Duration = Duration::from_secs(29 * 60);
const FAILURE_BACKOFF: Duration = Duration::from_secs(30);

#[derive(Clone)]
pub(crate) struct Observation {
    pub catalog: GeminiCatalogSnapshot,
    pub observed_at: DateTime<Utc>,
    fetched_at: Instant,
    revoked: bool,
    revision: CredentialRevision,
    version: u64,
}

pub(crate) struct CatalogWrite {
    id: ProviderAccountId,
    entry: Arc<Entry>,
    version: u64,
    revision: CredentialRevision,
    seen_version: u64,
}

#[derive(Default)]
struct Entry {
    sequence: AtomicU64,
    credential_revision: AtomicU64,
    value: RwLock<Option<Observation>>,
    refresh: Mutex<Option<(CredentialRevision, Instant, ProviderAdminError)>>,
}

pub(crate) struct AccountCatalogCache {
    entries: RwLock<HashMap<ProviderAccountId, Arc<Entry>>>,
    changed: AtomicU64,
    next_refresh: SyncMutex<Option<Instant>>,
}

impl Default for AccountCatalogCache {
    fn default() -> Self {
        Self {
            entries: RwLock::default(),
            changed: AtomicU64::new(1),
            next_refresh: SyncMutex::default(),
        }
    }
}

impl AccountCatalogCache {
    pub fn generation(&self) -> u64 {
        let mut deadline = self.next_refresh.lock().unwrap_or_else(|e| e.into_inner());
        if deadline.is_some_and(|at| at <= Instant::now()) {
            *deadline = None;
            self.changed.fetch_add(1, Ordering::Relaxed);
        }
        self.changed.load(Ordering::Relaxed)
    }

    fn reconcile_at(&self, at: Instant) {
        let mut deadline = self.next_refresh.lock().unwrap_or_else(|e| e.into_inner());
        if deadline.is_none_or(|current| at < current) {
            *deadline = Some(at);
        }
    }

    pub fn invalidate(&self, ids: &[ProviderAccountId]) {
        let mut entries = self.entries.write().unwrap_or_else(|e| e.into_inner());
        for id in ids {
            entries.remove(id);
        }
        self.changed.fetch_add(1, Ordering::Relaxed);
    }

    pub fn observe_revision(&self, id: &ProviderAccountId, revision: CredentialRevision) {
        if let Some(entry) = self
            .entries
            .read()
            .unwrap_or_else(|e| e.into_inner())
            .get(id)
            && entry
                .credential_revision
                .fetch_max(revision.get(), Ordering::AcqRel)
                < revision.get()
        {
            self.changed.fetch_add(1, Ordering::Relaxed);
        }
    }

    pub fn refresh_due(&self, id: &ProviderAccountId, revision: CredentialRevision) -> bool {
        self.published(id, revision)
            .is_none_or(|v| v.fetched_at.elapsed() >= REFRESH_AFTER)
    }

    pub fn published(
        &self,
        id: &ProviderAccountId,
        revision: CredentialRevision,
    ) -> Option<Observation> {
        let entries = self.entries.read().unwrap_or_else(|e| e.into_inner());
        let entry = entries.get(id)?;
        if entry.credential_revision.load(Ordering::Acquire) > revision.get() {
            return None;
        }
        let value = entry.value.read().unwrap_or_else(|e| e.into_inner());
        let observation = value.as_ref().filter(|v| {
            v.revision == revision && !v.revoked && v.fetched_at.elapsed() < CATALOG_TTL
        })?;
        self.reconcile_at(observation.fetched_at + CATALOG_TTL);
        Some(observation.clone())
    }

    pub fn begin(&self, id: &ProviderAccountId, revision: CredentialRevision) -> CatalogWrite {
        let entry = Arc::clone(
            self.entries
                .write()
                .unwrap_or_else(|e| e.into_inner())
                .entry(id.clone())
                .or_default(),
        );
        self.observe_revision(id, revision);
        let seen_version = entry
            .value
            .read()
            .unwrap_or_else(|e| e.into_inner())
            .as_ref()
            .map_or(0, |v| v.version);
        let version = entry.sequence.fetch_add(1, Ordering::Relaxed) + 1;
        CatalogWrite {
            seen_version,
            revision,
            id: id.clone(),
            entry,
            version,
        }
    }

    pub fn commit(
        &self,
        write: &CatalogWrite,
        revision: CredentialRevision,
        catalog: GeminiCatalogSnapshot,
    ) -> Result<Observation, ProviderAdminError> {
        let entries = self.entries.read().unwrap_or_else(|e| e.into_inner());
        if !entries
            .get(&write.id)
            .is_some_and(|current| Arc::ptr_eq(current, &write.entry))
        {
            return Err(ProviderAdminError::new(ProviderAdminErrorKind::Conflict));
        }
        let mut value = write.entry.value.write().unwrap_or_else(|e| e.into_inner());
        if write
            .entry
            .credential_revision
            .fetch_max(revision.get(), Ordering::AcqRel)
            > revision.get()
        {
            return Err(ProviderAdminError::new(ProviderAdminErrorKind::Conflict));
        }
        if let Some(cached) = value.as_ref()
            && (cached.revision > revision
                || (cached.revision == revision && cached.version > write.version))
        {
            return Err(ProviderAdminError::new(ProviderAdminErrorKind::Conflict));
        }
        let observation = Observation {
            catalog,
            observed_at: Utc::now(),
            fetched_at: Instant::now(),
            revoked: false,
            version: write.version,
            revision,
        };
        if value.as_ref().is_none_or(|v| {
            v.revoked
                || v.revision != revision
                || v.fetched_at.elapsed() >= CATALOG_TTL
                || v.catalog != observation.catalog
        }) {
            self.changed.fetch_add(1, Ordering::Relaxed);
        }
        *value = Some(observation.clone());
        self.reconcile_at(observation.fetched_at + CATALOG_TTL);
        Ok(observation)
    }

    pub(crate) fn retire(&self, write: &CatalogWrite) {
        let mut value = write.entry.value.write().unwrap_or_else(|e| e.into_inner());
        let cached = value.get_or_insert_with(|| Observation {
            catalog: GeminiCatalogSnapshot::default(),
            observed_at: Utc::now(),
            fetched_at: Instant::now(),
            revoked: false,
            revision: write.revision,
            version: 0,
        });
        if (cached.revision, cached.version) <= (write.revision, write.version) {
            cached.revision = write.revision;
            cached.revoked = true;
            cached.version = write.version;
            self.changed.fetch_add(1, Ordering::Relaxed);
        }
    }

    pub async fn load<F, Fut>(
        &self,
        id: &ProviderAccountId,
        revision: CredentialRevision,
        force: bool,
        fetch: F,
    ) -> Result<Observation, ProviderAdminError>
    where
        F: FnOnce() -> Fut,
        Fut: Future<
            Output = Result<(CredentialRevision, GeminiCatalogSnapshot), ProviderAdminError>,
        >,
    {
        let write = self.begin(id, revision);
        let mut failure = write.entry.refresh.lock().await;
        {
            let entries = self.entries.read().unwrap_or_else(|e| e.into_inner());
            if !entries
                .get(id)
                .is_some_and(|current| Arc::ptr_eq(current, &write.entry))
                || write.entry.credential_revision.load(Ordering::Acquire) > revision.get()
            {
                return Err(ProviderAdminError::new(ProviderAdminErrorKind::Conflict));
            }
            if let Some(cached) = write
                .entry
                .value
                .read()
                .unwrap_or_else(|e| e.into_inner())
                .as_ref()
                && !cached.revoked
                && cached.revision == revision
                && cached.fetched_at.elapsed() < CATALOG_TTL
                && (cached.version != write.seen_version
                    || (!force && cached.fetched_at.elapsed() < REFRESH_AFTER))
            {
                self.reconcile_at(cached.fetched_at + CATALOG_TTL);
                return Ok(cached.clone());
            }
        }
        if !force
            && let Some((failed_revision, at, error)) = failure.as_ref()
            && *failed_revision == revision
            && at.elapsed() < FAILURE_BACKOFF
        {
            self.reconcile_at(*at + FAILURE_BACKOFF);
            return Err(error.clone());
        }
        match fetch().await {
            Ok((observed_revision, catalog)) => {
                *failure = None;
                self.commit(&write, observed_revision, catalog)
            }
            Err(error) => {
                if matches!(
                    error.kind(),
                    ProviderAdminErrorKind::CredentialRefreshRequired
                        | ProviderAdminErrorKind::UpstreamPermissionDenied
                ) {
                    self.retire(&write);
                }
                let now = Instant::now();
                *failure = Some((revision, now, error.clone()));
                self.reconcile_at(now + FAILURE_BACKOFF);
                Err(error)
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn revision() -> CredentialRevision {
        CredentialRevision::new(1).unwrap()
    }

    #[test]
    fn completion_order_cannot_restore_an_older_catalog_or_authorization() {
        let cache = AccountCatalogCache::default();
        let id = ProviderAccountId::new("acct_fenced").unwrap();
        let old = cache.begin(&id, revision());
        let new = cache.begin(&id, revision());
        cache
            .commit(&new, revision(), GeminiCatalogSnapshot::default())
            .unwrap();
        assert!(
            cache
                .commit(&old, revision(), GeminiCatalogSnapshot::default())
                .is_err()
        );
        let next = revision().next().unwrap();
        cache.observe_revision(&id, next);
        assert!(cache.published(&id, revision()).is_none());
        assert!(
            cache
                .commit(&new, revision(), GeminiCatalogSnapshot::default())
                .is_err()
        );
        assert!(cache.published(&id, next).is_none());
    }

    #[tokio::test(start_paused = true)]
    async fn failed_refresh_does_not_extend_publication() {
        let cache = AccountCatalogCache::default();
        let id = ProviderAccountId::new("acct_expired").unwrap();
        let write = cache.begin(&id, revision());
        cache
            .commit(&write, revision(), GeminiCatalogSnapshot::default())
            .unwrap();
        tokio::time::advance(REFRESH_AFTER).await;
        assert!(
            cache
                .load(&id, revision(), false, || async {
                    Err(ProviderAdminError::new(ProviderAdminErrorKind::Unavailable))
                })
                .await
                .is_err()
        );
        assert!(cache.published(&id, revision()).is_some());
        tokio::time::advance(CATALOG_TTL - REFRESH_AFTER).await;
        assert!(cache.published(&id, revision()).is_none());
    }

    #[tokio::test]
    async fn concurrent_reads_share_a_fetch_and_invalidation_reloads() {
        let cache = AccountCatalogCache::default();
        let id = ProviderAccountId::new("acct_gemini_a").unwrap();
        let calls = AtomicU64::new(0);
        let fetch = || async {
            calls.fetch_add(1, Ordering::Relaxed);
            tokio::task::yield_now().await;
            Ok((revision(), GeminiCatalogSnapshot::default()))
        };
        let (a, b) = tokio::join!(
            cache.load(&id, revision(), false, fetch),
            cache.load(&id, revision(), false, fetch)
        );
        assert!(a.is_ok() && b.is_ok());
        assert_eq!(calls.load(Ordering::Relaxed), 1);
        cache.invalidate(std::slice::from_ref(&id));
        cache.load(&id, revision(), false, fetch).await.unwrap();
        assert_eq!(calls.load(Ordering::Relaxed), 2);
    }

    #[tokio::test]
    async fn invalidation_fences_a_pending_observation() {
        let cache = AccountCatalogCache::default();
        let id = ProviderAccountId::new("acct_gemini_a").unwrap();
        let result = cache
            .load(&id, revision(), false, || async {
                cache.invalidate(std::slice::from_ref(&id));
                Ok((revision(), GeminiCatalogSnapshot::default()))
            })
            .await;
        assert!(result.is_err());
        assert!(cache.published(&id, revision()).is_none());
    }

    #[tokio::test(start_paused = true)]
    async fn expiry_and_explicit_refresh_replace_the_account_catalog() {
        let cache = AccountCatalogCache::default();
        let id = ProviderAccountId::new("acct_gemini_a").unwrap();
        let fetch = |name: &str| {
            std::future::ready(Ok((
                revision(),
                GeminiCatalogSnapshot::from_selectable_models(vec![(name.to_owned(), None)]),
            )))
        };
        cache
            .load(&id, revision(), false, || fetch("first"))
            .await
            .unwrap();
        let fresh = cache
            .load(&id, revision(), false, || fetch("unused"))
            .await
            .unwrap();
        assert_eq!(fresh.catalog.models()[0].id, "first");
        let forced = cache
            .load(&id, revision(), true, || fetch("second"))
            .await
            .unwrap();
        assert_eq!(forced.catalog.models()[0].id, "second");
        let generation = cache.generation();
        tokio::time::advance(CATALOG_TTL).await;
        assert_ne!(generation, cache.generation());
        let renewed = cache
            .load(&id, revision(), false, || fetch("third"))
            .await
            .unwrap();
        assert_eq!(renewed.catalog.models()[0].id, "third");
    }

    #[tokio::test]
    async fn denied_refresh_immediately_retires_cached_entitlements() {
        let cache = AccountCatalogCache::default();
        let id = ProviderAccountId::new("acct_gemini_a").unwrap();
        let catalog =
            || GeminiCatalogSnapshot::from_selectable_models(vec![("alpha-low".into(), None)]);
        cache
            .load(&id, revision(), false, || async {
                Ok((revision(), catalog()))
            })
            .await
            .unwrap();
        let pending = cache.begin(&id, revision());
        let denied = || async {
            Err(ProviderAdminError::new(
                ProviderAdminErrorKind::UpstreamPermissionDenied,
            ))
        };
        assert!(cache.load(&id, revision(), true, denied).await.is_err());
        assert!(cache.published(&id, revision()).is_none());
        assert!(cache.commit(&pending, revision(), catalog()).is_err());
        assert!(
            cache
                .load(&id, revision(), false, || async {
                    Ok((revision(), catalog()))
                })
                .await
                .is_err()
        );
        cache
            .load(&id, revision(), true, || async {
                Ok((revision(), catalog()))
            })
            .await
            .unwrap();
        assert!(cache.published(&id, revision()).is_some());
    }

    #[tokio::test(start_paused = true)]
    async fn cold_failure_schedules_a_retry_without_refetching_for_each_reader() {
        let cache = AccountCatalogCache::default();
        let id = ProviderAccountId::new("acct_gemini_a").unwrap();
        let calls = AtomicU64::new(0);
        let fetch = || async {
            calls.fetch_add(1, Ordering::Relaxed);
            Err(ProviderAdminError::new(ProviderAdminErrorKind::Unavailable))
        };
        let generation = cache.generation();
        assert!(cache.load(&id, revision(), false, fetch).await.is_err());
        assert!(cache.load(&id, revision(), false, fetch).await.is_err());
        assert_eq!(calls.load(Ordering::Relaxed), 1);
        tokio::time::advance(FAILURE_BACKOFF).await;
        assert_ne!(generation, cache.generation());
        assert!(cache.load(&id, revision(), false, fetch).await.is_err());
        assert_eq!(calls.load(Ordering::Relaxed), 2);
    }
}
