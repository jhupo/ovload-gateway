// Modified for Ovload on 2026-10-27: workspace integration.

//! Live xAI OAuth model catalog and rebuildable TTL cache.

use std::collections::{BTreeMap, BTreeSet};
use std::fmt;
use std::sync::{Arc, RwLock};
use std::time::SystemTime;

use async_trait::async_trait;
use chrono::{DateTime, Utc};
use ovload_core::account::{
    CredentialState, OpaqueProviderData, ProviderAccount, ProviderAccountId,
};
use ovload_core::provider_ports::{
    ProviderCatalogCacheKey, ProviderCatalogCachePort, ProviderCatalogScope,
};
use ovload_core::routing::{ProviderCatalogGeneration, ProviderKind, UpstreamModelId};

use super::repository::{GrokCredentialRepository, LoadedGrokCredential};
use crate::XaiWireProfileState;
use crate::transport::catalog::{MAX_CATALOG_MODELS, valid_model_slug, validate_etag};
use crate::{
    GrokCatalogModel, GrokModelCatalogClient, GrokModelCatalogSession, GrokModelCatalogSnapshot,
    GrokModelCatalogTransport, SecretValue,
};

const CATALOG_CACHE_TTL: std::time::Duration = std::time::Duration::from_secs(5 * 60);
const MAX_CATALOG_FETCH_ATTEMPTS: usize = 3;
const CATALOG_CACHE_VERSION: u64 = 2;

/// A complete account model set from the official `/v1/models` endpoint.
#[derive(Clone, PartialEq, Eq)]
pub struct GrokCredentialCatalogSeed {
    etag: Option<String>,
    responses_by_model: BTreeMap<String, bool>,
}

impl GrokCredentialCatalogSeed {
    pub fn new<I, S>(models: I, etag: Option<String>) -> Result<Self, GrokCredentialCatalogError>
    where
        I: IntoIterator<Item = (S, bool)>,
        S: Into<String>,
    {
        let mut responses_by_model = BTreeMap::new();
        for (model, responses) in models {
            let model = model.into();
            if !valid_model_slug(&model) || responses_by_model.len() == MAX_CATALOG_MODELS {
                return Err(GrokCredentialCatalogError::InvalidCredentialData);
            }
            if responses_by_model.insert(model, responses).is_some() {
                return Err(GrokCredentialCatalogError::ConflictingModelFacts);
            }
        }
        if responses_by_model.is_empty() {
            return Err(GrokCredentialCatalogError::InvalidCredentialData);
        }
        let etag = etag
            .map(|value| validate_etag(&value))
            .transpose()
            .map_err(|_| GrokCredentialCatalogError::InvalidCredentialData)?;
        Ok(Self {
            etag,
            responses_by_model,
        })
    }

    fn from_snapshot(
        snapshot: &GrokModelCatalogSnapshot,
    ) -> Result<Self, GrokCredentialCatalogError> {
        Self::new(
            snapshot
                .models()
                .iter()
                .map(|model| (model.request_model().as_str(), model.supports_responses())),
            snapshot.etag().map(str::to_owned),
        )
    }

    #[must_use]
    pub fn supports_responses(&self, model: &str) -> bool {
        self.responses_by_model.get(model).copied().unwrap_or(false)
    }

    pub fn models(&self) -> impl Iterator<Item = &str> {
        self.responses_by_model.keys().map(String::as_str)
    }

    #[must_use]
    pub fn etag(&self) -> Option<&str> {
        self.etag.as_deref()
    }
}

impl fmt::Debug for GrokCredentialCatalogSeed {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter
            .debug_struct("GrokCredentialCatalogSeed")
            .field("model_count", &self.responses_by_model.len())
            .field("etag", &self.etag.as_ref().map(|_| "[PRESENT]"))
            .finish()
    }
}

/// A model catalog scope derived from an xAI subscription plan.
#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub struct GrokCatalogScope(ProviderCatalogScope);

impl GrokCatalogScope {
    /// Derives the scope from the verified account plan.
    pub fn for_account(account: &ProviderAccount) -> Result<Self, GrokCatalogCacheError> {
        let plan = account
            .plan_type()
            .map(str::trim)
            .filter(|plan| !plan.is_empty())
            .map(str::to_ascii_lowercase)
            .unwrap_or_else(|| "unknown".to_owned());
        ProviderCatalogScope::new(format!("plan:{plan}"))
            .map(Self)
            .map_err(|_| GrokCatalogCacheError::InvalidData)
    }

    /// Returns the stable provider-owned scope.
    #[must_use]
    pub fn as_str(&self) -> &str {
        self.0.as_str()
    }
}

/// A rebuildable plan catalog with a bounded cache lifetime.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct GrokPlanCatalog {
    scope: GrokCatalogScope,
    observed_at: DateTime<Utc>,
    seed: GrokCredentialCatalogSeed,
}

impl GrokPlanCatalog {
    #[must_use]
    pub const fn new(
        scope: GrokCatalogScope,
        observed_at: DateTime<Utc>,
        seed: GrokCredentialCatalogSeed,
    ) -> Self {
        Self {
            scope,
            observed_at,
            seed,
        }
    }

    #[must_use]
    pub const fn scope(&self) -> &GrokCatalogScope {
        &self.scope
    }

    #[must_use]
    pub const fn observed_at(&self) -> DateTime<Utc> {
        self.observed_at
    }

    #[must_use]
    pub const fn seed(&self) -> &GrokCredentialCatalogSeed {
        &self.seed
    }
}

/// Provider-owned cache that stores only rebuildable TTL data.
#[async_trait]
pub trait GrokCredentialCatalogCache: Send + Sync {
    async fn replace(&self, catalog: GrokPlanCatalog) -> Result<(), GrokCatalogCacheError>;

    async fn read(
        &self,
        scope: &GrokCatalogScope,
    ) -> Result<Option<GrokPlanCatalog>, GrokCatalogCacheError>;

    async fn observed_responses_support(
        &self,
        scope: &GrokCatalogScope,
        model: &str,
    ) -> Result<Option<bool>, GrokCatalogCacheError> {
        Ok(self
            .read(scope)
            .await?
            .map(|catalog| catalog.seed().supports_responses(model)))
    }
}

/// xAI interprets the catalog document. The store treats it as opaque JSON.
pub struct GrokCatalogCache {
    port: Arc<dyn ProviderCatalogCachePort>,
    provider_kind: ProviderKind,
}

impl GrokCatalogCache {
    pub fn new(port: Arc<dyn ProviderCatalogCachePort>) -> Result<Self, GrokCatalogCacheError> {
        Ok(Self {
            port,
            provider_kind: ProviderKind::new("xai")
                .map_err(|_| GrokCatalogCacheError::InvalidData)?,
        })
    }

    fn key(&self, scope: &GrokCatalogScope) -> ProviderCatalogCacheKey {
        ProviderCatalogCacheKey::new(self.provider_kind.clone(), scope.0.clone())
    }

    fn encode(catalog: &GrokPlanCatalog) -> OpaqueProviderData {
        let mut document = serde_json::Map::new();
        document.insert("version".to_owned(), serde_json::Value::from(CATALOG_CACHE_VERSION));
        document.insert(
            "scope".to_owned(),
            serde_json::Value::String(catalog.scope().as_str().to_owned()),
        );
        document.insert(
            "observedAt".to_owned(),
            serde_json::Value::String(catalog.observed_at().to_rfc3339()),
        );
        if let Some(etag) = catalog.seed().etag() {
            document.insert(
                "etag".to_owned(),
                serde_json::Value::String(etag.to_owned()),
            );
        }
        document.insert(
            "models".to_owned(),
            serde_json::Value::Object(
                catalog
                    .seed()
                    .responses_by_model
                    .iter()
                    .map(|(model, responses)| (model.clone(), serde_json::Value::Bool(*responses)))
                    .collect(),
            ),
        );
        OpaqueProviderData::new(document)
    }

    fn decode(
        scope: &GrokCatalogScope,
        document: OpaqueProviderData,
    ) -> Result<GrokPlanCatalog, GrokCatalogCacheError> {
        let mut fields = document.into_inner();
        if fields.remove("version").and_then(|value| value.as_u64()) != Some(CATALOG_CACHE_VERSION) {
            return Err(GrokCatalogCacheError::InvalidData);
        }
        if fields
            .remove("scope")
            .and_then(|value| value.as_str().map(ToOwned::to_owned))
            .as_deref()
            != Some(scope.as_str())
        {
            return Err(GrokCatalogCacheError::InvalidData);
        }
        let observed_at = fields
            .remove("observedAt")
            .and_then(|value| value.as_str().map(ToOwned::to_owned))
            .and_then(|value| DateTime::parse_from_rfc3339(&value).ok())
            .map(|value| value.with_timezone(&Utc))
            .ok_or(GrokCatalogCacheError::InvalidData)?;
        let etag = match fields.remove("etag") {
            None => None,
            Some(serde_json::Value::String(value)) => Some(value),
            Some(_) => return Err(GrokCatalogCacheError::InvalidData),
        };
        let models: BTreeMap<String, bool> = serde_json::from_value(
            fields.remove("models").ok_or(GrokCatalogCacheError::InvalidData)?,
        )
        .map_err(|_| GrokCatalogCacheError::InvalidData)?;
        if !fields.is_empty() {
            return Err(GrokCatalogCacheError::InvalidData);
        }
        let seed = GrokCredentialCatalogSeed::new(models, etag)
            .map_err(|_| GrokCatalogCacheError::InvalidData)?;
        Ok(GrokPlanCatalog::new(scope.clone(), observed_at, seed))
    }
}

#[async_trait]
impl GrokCredentialCatalogCache for GrokCatalogCache {
    async fn replace(&self, catalog: GrokPlanCatalog) -> Result<(), GrokCatalogCacheError> {
        self.port
            .replace(
                &self.key(catalog.scope()),
                &Self::encode(&catalog),
                CATALOG_CACHE_TTL,
            )
            .await
            .map_err(|_| GrokCatalogCacheError::Unavailable)
    }

    async fn read(
        &self,
        scope: &GrokCatalogScope,
    ) -> Result<Option<GrokPlanCatalog>, GrokCatalogCacheError> {
        let Some(document) = self
            .port
            .read(&self.key(scope))
            .await
            .map_err(|_| GrokCatalogCacheError::Unavailable)?
        else {
            return Ok(None);
        };
        // Treat corrupt cache entries as misses so callers can rebuild them.
        match Self::decode(scope, document) {
            Ok(catalog) => Ok(Some(catalog)),
            Err(_) => {
                tracing::warn!(
                    scope = scope.as_str(),
                    "discarding corrupt xAI model catalog cache entry"
                );
                Ok(None)
            }
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, thiserror::Error)]
pub enum GrokCatalogCacheError {
    #[error("xAI model catalog cache is unavailable")]
    Unavailable,
    #[error("xAI model catalog cache data is invalid")]
    InvalidData,
}

#[derive(Debug, thiserror::Error)]
pub enum GrokCredentialCatalogError {
    #[error("Grok model catalog has no eligible OAuth account")]
    NoEligibleCredential,
    #[error("Grok model catalog credential snapshot is stale")]
    StaleCredentialSnapshot,
    #[error("Grok model catalog credential data is invalid")]
    InvalidCredentialData,
    #[error("Grok model catalog upstream snapshot failed")]
    Upstream,
    #[error("Grok model catalog contains conflicting account-scoped model facts")]
    ConflictingModelFacts,
    #[error("Grok model catalog cache update failed")]
    Cache,
    #[error("Grok provider account store is unavailable")]
    Store,
}

#[derive(Clone)]
pub struct GrokCredentialCatalogService {
    repository: GrokCredentialRepository,
    client: Arc<GrokModelCatalogClient>,
    cache: Arc<dyn GrokCredentialCatalogCache>,
    published: Arc<RwLock<PublishedCatalogState>>,
    wire_profile: XaiWireProfileState,
}

#[derive(Default)]
struct PublishedCatalogState {
    generation: u64,
    scopes: BTreeMap<GrokCatalogScope, ScopedCatalogModels>,
    models: Vec<(GrokCatalogModel, BTreeSet<ProviderAccountId>)>,
}

struct ScopedCatalogModels {
    snapshot: GrokModelCatalogSnapshot,
    accounts: BTreeSet<ProviderAccountId>,
}

impl GrokCredentialCatalogService {
    #[must_use]
    pub fn new(
        repository: GrokCredentialRepository,
        transport: Arc<dyn GrokModelCatalogTransport>,
        cache: Arc<dyn GrokCredentialCatalogCache>,
        wire_profile: XaiWireProfileState,
    ) -> Self {
        Self {
            repository,
            client: Arc::new(GrokModelCatalogClient::new(transport)),
            cache,
            published: Arc::new(RwLock::new(PublishedCatalogState::default())),
            wire_profile,
        }
    }

    #[must_use]
    pub fn catalog_generation(&self) -> ProviderCatalogGeneration {
        let published = self
            .published
            .read()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        ProviderCatalogGeneration::new(published.generation)
    }

    /// Reads the plan cache or fills it using a bounded set of accounts on that plan.
    pub async fn cached_or_refresh_account_catalog(
        &self,
        account: &ProviderAccount,
    ) -> Result<GrokPlanCatalog, GrokCredentialCatalogError> {
        let scope = GrokCatalogScope::for_account(account)
            .map_err(|_| GrokCredentialCatalogError::InvalidCredentialData)?;
        if let Some(catalog) = self
            .cache
            .read(&scope)
            .await
            .map_err(|_| GrokCredentialCatalogError::Cache)?
        {
            return Ok(catalog);
        }
        self.refresh_account_catalog(account.id()).await
    }

    /// Refreshes the model set for the account plan and replaces the cached seed.
    pub async fn refresh_account_catalog(
        &self,
        account_id: &ProviderAccountId,
    ) -> Result<GrokPlanCatalog, GrokCredentialCatalogError> {
        let candidates = self
            .repository
            .list_loaded_for_provider()
            .await
            .map_err(|_| GrokCredentialCatalogError::Store)?;
        let mut groups = match catalog_candidates_by_scope(candidates) {
            Ok(groups) => groups,
            // Allow the explicit target below even when the scheduler filtered every candidate.
            Err(GrokCredentialCatalogError::NoEligibleCredential) => BTreeMap::new(),
            Err(error) => return Err(error),
        };
        let scope = groups.iter().find_map(|(scope, candidates)| {
            candidates
                .iter()
                .any(|candidate| candidate.account.id() == account_id)
                .then(|| scope.clone())
        });
        let mut pinned_candidate = None;
        let scope = match scope {
            Some(scope) => scope,
            None => {
                // The normal scheduler excludes disabled accounts.
                // An explicit admin lookup still queries the designated account upstream.
                // Load the account and credential at the same revision.
                // This prevents a concurrent plan change from writing new credentials into an old scope.
                let account = self
                    .repository
                    .account_by_id(account_id)
                    .await
                    .map_err(|_| GrokCredentialCatalogError::Store)?
                    .ok_or(GrokCredentialCatalogError::NoEligibleCredential)?;
                let loaded = self
                    .repository
                    .load(account_id, account.revision())
                    .await
                    .map_err(|_| GrokCredentialCatalogError::Store)?;
                let scope = GrokCatalogScope::for_account(&loaded.account)
                    .map_err(|_| GrokCredentialCatalogError::InvalidCredentialData)?;
                pinned_candidate = Some(loaded);
                scope
            }
        };
        let mut candidates = groups.remove(&scope).unwrap_or_default();
        if !candidates
            .iter()
            .any(|candidate| candidate.account.id() == account_id)
        {
            let loaded = match pinned_candidate {
                Some(loaded) => loaded,
                None => self
                    .repository
                    .load_current(account_id)
                    .await
                    .map_err(|_| GrokCredentialCatalogError::Store)?,
            };
            candidates.push(loaded);
        }
        candidates.sort_by(|left, right| {
            let left_preferred = left.account.id() == account_id;
            let right_preferred = right.account.id() == account_id;
            right_preferred
                .cmp(&left_preferred)
                .then_with(|| left.account.id().cmp(right.account.id()))
        });
        self.refresh_scope_catalog(scope, candidates).await
    }

    /// Reads the cached plan catalog without making an upstream request.
    pub async fn read_account_catalog(
        &self,
        account: &ProviderAccount,
    ) -> Result<Option<GrokPlanCatalog>, GrokCredentialCatalogError> {
        let scope = GrokCatalogScope::for_account(account)
            .map_err(|_| GrokCredentialCatalogError::InvalidCredentialData)?;
        self.cache
            .read(&scope)
            .await
            .map_err(|_| GrokCredentialCatalogError::Cache)
    }

    /// Loads merged models paired with the accounts whose plans support Responses.
    pub async fn query_models(
        &self,
    ) -> Result<Vec<(GrokCatalogModel, BTreeSet<ProviderAccountId>)>, GrokCredentialCatalogError> {
        let candidates = self
            .repository
            .list_loaded_for_provider()
            .await
            .map_err(|_| GrokCredentialCatalogError::Store)?
            .into_iter()
            .filter(eligible_catalog_candidate)
            .collect::<Vec<_>>();
        let groups = catalog_candidates_by_scope(candidates)?;
        let mut scopes = BTreeMap::new();
        let mut last_error = None;
        for (scope, candidates) in groups {
            let accounts = candidates
                .iter()
                .map(|candidate| candidate.account.id().clone())
                .collect();
            let fetched = match self.fetch_scope_catalog(candidates).await {
                Ok(catalog) => catalog,
                Err(error) => {
                    let previous = self
                        .published
                        .read()
                        .unwrap_or_else(std::sync::PoisonError::into_inner)
                        .scopes
                        .get(&scope)
                        .map(|catalog| catalog.snapshot.clone());
                    if let Some(snapshot) = previous {
                        tracing::warn!(
                            scope = scope.as_str(),
                            error = %error,
                            "retaining published xAI plan catalog after refresh failure"
                        );
                        scopes.insert(
                            scope,
                            ScopedCatalogModels { snapshot, accounts },
                        );
                        continue;
                    }
                    tracing::warn!(
                        scope = scope.as_str(),
                        error = %error,
                        "skipping failed xAI plan catalog scope"
                    );
                    last_error = Some(error);
                    continue;
                }
            };
            if !fetched.snapshot.models().is_empty() {
                scopes.insert(
                    scope.clone(),
                    ScopedCatalogModels { snapshot: fetched.snapshot, accounts },
                );
            }
            if self
                .cache
                .replace(GrokPlanCatalog {
                    scope: scope.clone(),
                    observed_at: Utc::now(),
                    seed: fetched.seed,
                })
                .await
                .is_err()
            {
                // Cache writes are best effort because plan catalogs are rebuildable.
                tracing::warn!(
                    scope = scope.as_str(),
                    "failed to cache xAI plan catalog scope"
                );
            }
        }
        if scopes.is_empty() {
            return Err(last_error.unwrap_or(GrokCredentialCatalogError::NoEligibleCredential));
        }
        Ok(self.publish_models(|published| *published = scopes))
    }

    async fn refresh_scope_catalog(
        &self,
        scope: GrokCatalogScope,
        candidates: Vec<LoadedGrokCredential>,
    ) -> Result<GrokPlanCatalog, GrokCredentialCatalogError> {
        let accounts: BTreeSet<_> = candidates
            .iter()
            .filter(|candidate| eligible_catalog_candidate(candidate))
            .map(|candidate| candidate.account.id().clone())
            .collect();
        let fetched = self.fetch_scope_catalog(candidates).await?;
        let catalog = GrokPlanCatalog::new(scope.clone(), Utc::now(), fetched.seed);
        self.cache
            .replace(catalog.clone())
            .await
            .map_err(|_| GrokCredentialCatalogError::Cache)?;
        if !accounts.is_empty() {
            self.publish_models(|scopes| {
                scopes.insert(
                    scope,
                    ScopedCatalogModels { snapshot: fetched.snapshot, accounts },
                );
            });
        }
        Ok(catalog)
    }

    async fn fetch_scope_catalog(
        &self,
        candidates: Vec<LoadedGrokCredential>,
    ) -> Result<FetchedCredentialCatalog, GrokCredentialCatalogError> {
        let profile = XaiWireProfileState::new(self.wire_profile.load_active().await
            .map_err(|_| GrokCredentialCatalogError::Store)?);
        let mut last_error = None;
        for candidate in candidates.into_iter().take(MAX_CATALOG_FETCH_ATTEMPTS) {
            match fetch_candidate_catalog(
                Arc::clone(&self.client),
                candidate,
                profile.clone(),
            )
            .await
            {
                Ok(catalog) => return Ok(catalog),
                Err(error) => last_error = Some(error),
            }
        }
        Err(last_error.unwrap_or(GrokCredentialCatalogError::NoEligibleCredential))
    }

    fn publish_models(
        &self,
        update: impl FnOnce(&mut BTreeMap<GrokCatalogScope, ScopedCatalogModels>),
    ) -> Vec<(GrokCatalogModel, BTreeSet<ProviderAccountId>)> {
        let mut published = self
            .published
            .write()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        update(&mut published.scopes);
        let mut union =
            BTreeMap::<UpstreamModelId, (GrokCatalogModel, BTreeSet<ProviderAccountId>)>::new();
        for scope in published.scopes.values() {
            for model in scope.snapshot.models() {
                let supports_responses = model.supports_responses();
                let (_, owners) = union
                    .entry(model.request_model().clone())
                    .and_modify(|(merged, _)| {
                        // Only eligible plans contribute facts for served Responses models.
                        match (merged.supports_responses(), supports_responses) {
                            (false, true) => *merged = model.clone(),
                            (true, false) => {}
                            _ => merged.merge_plan_facts(model),
                        }
                    })
                    .or_insert_with(|| (model.clone(), BTreeSet::new()));
                if supports_responses {
                    owners.extend(scope.accounts.iter().cloned());
                }
            }
        }
        let models: Vec<_> = union.into_values().collect();
        if published.models != models {
            published.models.clone_from(&models);
            published.generation = published.generation.saturating_add(1);
        }
        models
    }
}

impl fmt::Debug for GrokCredentialCatalogService {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter
            .debug_struct("GrokCredentialCatalogService")
            .field("repository", &self.repository)
            .field("client", &self.client)
            .field("cache", &"[TTL_CACHE]")
            .finish()
    }
}

struct FetchedCredentialCatalog {
    snapshot: GrokModelCatalogSnapshot,
    seed: GrokCredentialCatalogSeed,
}

fn catalog_candidates_by_scope(
    candidates: Vec<LoadedGrokCredential>,
) -> Result<BTreeMap<GrokCatalogScope, Vec<LoadedGrokCredential>>, GrokCredentialCatalogError> {
    let mut groups = BTreeMap::<GrokCatalogScope, Vec<LoadedGrokCredential>>::new();
    for candidate in candidates.into_iter().filter(eligible_catalog_candidate) {
        let scope = GrokCatalogScope::for_account(&candidate.account)
            .map_err(|_| GrokCredentialCatalogError::InvalidCredentialData)?;
        groups.entry(scope).or_default().push(candidate);
    }
    for candidates in groups.values_mut() {
        candidates.sort_by(|left, right| left.account.id().cmp(right.account.id()));
    }
    if groups.is_empty() {
        return Err(GrokCredentialCatalogError::NoEligibleCredential);
    }
    Ok(groups)
}

fn eligible_catalog_candidate(candidate: &LoadedGrokCredential) -> bool {
    let account = &candidate.account;
    let now = SystemTime::now();
    account.enabled()
        && account
            .access_token_expires_at()
            .is_some_and(|expires_at| expires_at > now)
        && candidate
            .refresh_token_expires_at
            .is_none_or(|expires_at| expires_at > Utc::now())
        && matches!(
            account.credential_state(),
            CredentialState::Unknown | CredentialState::Ready
        )
}

async fn fetch_candidate_catalog(
    client: Arc<GrokModelCatalogClient>,
    candidate: LoadedGrokCredential,
    wire_profile: XaiWireProfileState,
) -> Result<FetchedCredentialCatalog, GrokCredentialCatalogError> {
    let upstream_user_id = candidate
        .account
        .upstream_user_id()
        .ok_or(GrokCredentialCatalogError::InvalidCredentialData)?;
    let mut session = GrokModelCatalogSession::new(
        candidate.access_token,
        SecretValue::new(upstream_user_id),
        candidate
            .account
            .email()
            .map(|value| SecretValue::new(value.to_owned())),
        wire_profile,
    )
    .map_err(|_| GrokCredentialCatalogError::InvalidCredentialData)?
    .with_outbound_proxy(candidate.account.outbound_proxy().cloned());
    if candidate.account.enabled() {
        session.companion_account = Some(candidate.account.id().clone());
    }
    let snapshot = client
        .fetch(&session)
        .await
        .map_err(|_| GrokCredentialCatalogError::Upstream)?;
    let seed = GrokCredentialCatalogSeed::from_snapshot(&snapshot)?;
    Ok(FetchedCredentialCatalog {
        snapshot,
        seed,
    })
}
