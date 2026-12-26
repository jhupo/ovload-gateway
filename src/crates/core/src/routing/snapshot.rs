//! RuntimeSnapshot 事实、编译、原子发布与版本收敛规则

use std::collections::{BTreeMap, BTreeSet};
use std::num::NonZeroU32;
use std::sync::Arc;

use futures::future::BoxFuture;

use crate::account::{FastMode, ProviderAccountId};
use crate::concurrency::ConcurrencyQueuePolicy;
use crate::metering::canonical_pricing_provider;
use crate::operation::{Operation, OperationKind};
use crate::policy::{ClientApiKeyId, ClientPolicy, CodexClientMinVersions, RateLimits};
use crate::settings::{SettingsValues, compiled::CompiledSettings};
use crate::validation::RoutingError;

use super::{
    AccountGroupId, ClientRoutingScope, ConfigRevision, FrozenAccountScope, ModelCapabilities,
    ProviderCandidate, ProviderCatalogGeneration, ProviderCatalogPort, ProviderKind, ProviderModel,
    PublicModelId, RoutingContext, RoutingGroupSnapshot, RoutingPlan, RuntimeAccount,
    RuntimeAccountDirectory, UpstreamModelId,
};

const MAXIMUM_CATALOG_STABILITY_ATTEMPTS: usize = 4;

type ModelCatalogAccounts = BTreeMap<ProviderKind, BTreeMap<String, BTreeSet<ProviderAccountId>>>;
type ModelOperationAccounts =
    BTreeMap<ProviderKind, BTreeMap<String, BTreeMap<OperationKind, BTreeSet<ProviderAccountId>>>>;

/// Current stages of generation admission for one account and group.
#[derive(Debug, serde::Serialize)]
#[serde(rename_all = "camelCase")]
pub struct GroupCatalogDiagnostics {
    pub group_enabled: bool,
    pub account_in_scope: bool,
    pub config_revision: u64,
    pub rows: Vec<GroupCatalogRow>,
}

#[derive(Debug, serde::Serialize)]
#[serde(rename_all = "camelCase")]
pub struct GroupCatalogRow {
    pub model_id: String,
    pub public_model_id: String,
    pub group_authorized: bool,
    pub priced: bool,
    pub published: bool,
    pub reason: &'static str,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum CatalogAdmission {
    AliasOnly,
    Excluded,
    Unpriced,
    Published,
}

/// Store 读取到的一个启用 Client API Key 策略事实
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SnapshotClientPolicyFacts {
    name_snapshot: Option<String>,
    request_profiles: BTreeMap<ProviderKind, crate::account::OpaqueProviderData>,
    key_id: ClientApiKeyId,
    key_generation: u64,
    group_ids: Vec<AccountGroupId>,
    limits: RateLimits,
}

impl SnapshotClientPolicyFacts {
    #[must_use]
    pub fn with_name_snapshot(mut self, name: Option<String>) -> Self {
        self.name_snapshot = name;
        self
    }

    #[must_use]
    pub fn with_request_profiles(
        mut self,
        profiles: BTreeMap<ProviderKind, crate::account::OpaqueProviderData>,
    ) -> Self {
        self.request_profiles = profiles;
        self
    }

    #[must_use]
    pub fn new(
        key_id: ClientApiKeyId,
        key_generation: u64,
        group_ids: Vec<AccountGroupId>,
        limits: RateLimits,
    ) -> Self {
        Self {
            key_id,
            key_generation,
            name_snapshot: None,
            request_profiles: BTreeMap::new(),
            group_ids,
            limits,
        }
    }
}

/// Store 读取到的账号分组事实
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SnapshotAccountGroupFacts {
    controls: crate::metering::GroupControls,
    pricing: (u32, crate::metering::GroupPricing),
    model_routes: Option<BTreeMap<String, String>>,
    allow_image_generation: bool,
    fast_mode: FastMode,
    id: AccountGroupId,
    name: String,
    enabled: bool,
}

impl SnapshotAccountGroupFacts {
    pub fn with_controls(mut self, controls: crate::metering::GroupControls) -> Self {
        self.controls = controls;
        self
    }
    pub fn with_pricing(mut self, multiplier: u32, pricing: crate::metering::GroupPricing) -> Self {
        self.pricing = (multiplier, pricing);
        self
    }
    #[must_use]
    pub fn with_model_routes(mut self, routes: Option<BTreeMap<String, String>>) -> Self {
        self.model_routes = routes;
        self
    }
    #[must_use]
    pub const fn with_image_generation(mut self, allowed: bool) -> Self {
        self.allow_image_generation = allowed;
        self
    }

    #[must_use]
    pub const fn with_fast_mode(mut self, fast_mode: FastMode) -> Self {
        self.fast_mode = fast_mode;
        self
    }

    #[must_use]
    pub fn new(id: AccountGroupId, name: String, enabled: bool) -> Self {
        Self {
            model_routes: None,
            pricing: (10_000, Default::default()),
            controls: Default::default(),
            id,
            name,
            enabled,
            allow_image_generation: true,
            fast_mode: FastMode::Default,
        }
    }
}

/// Store 读取到的账号及其固有 Provider 事实
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SnapshotProviderAccountFacts {
    account_id: ProviderAccountId,
    provider_kind: String,
    model_access: crate::account::AccountModelAccess,
}

impl SnapshotProviderAccountFacts {
    #[must_use]
    pub fn new(account_id: ProviderAccountId, provider_kind: impl Into<String>) -> Self {
        Self {
            account_id,
            provider_kind: provider_kind.into(),
            model_access: crate::account::AccountModelAccess::all(),
        }
    }
}

impl SnapshotProviderAccountFacts {
    #[must_use]
    pub fn with_model_access(mut self, model_access: crate::account::AccountModelAccess) -> Self {
        self.model_access = model_access;
        self
    }
}

/// Store 读取到的一条分组成员关系
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SnapshotAccountGroupMemberFacts {
    group_id: AccountGroupId,
    account_id: ProviderAccountId,
}

impl SnapshotAccountGroupMemberFacts {
    #[must_use]
    pub const fn new(group_id: AccountGroupId, account_id: ProviderAccountId) -> Self {
        Self {
            group_id,
            account_id,
        }
    }
}

/// 一次一致性读取产生的全部 RuntimeSnapshot 持久事实
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SnapshotFacts {
    config_revision: ConfigRevision,
    observed_current_revision: ConfigRevision,
    settings: SettingsValues,
    client_policies: Vec<SnapshotClientPolicyFacts>,
    account_groups: Vec<SnapshotAccountGroupFacts>,
    provider_accounts: Vec<SnapshotProviderAccountFacts>,
    group_memberships: Vec<SnapshotAccountGroupMemberFacts>,
}

impl SnapshotFacts {
    #[must_use]
    pub fn new(
        config_revision: ConfigRevision,
        observed_current_revision: ConfigRevision,
        settings: SettingsValues,
        client_policies: Vec<SnapshotClientPolicyFacts>,
        account_groups: Vec<SnapshotAccountGroupFacts>,
        provider_accounts: Vec<SnapshotProviderAccountFacts>,
        group_memberships: Vec<SnapshotAccountGroupMemberFacts>,
    ) -> Self {
        Self {
            config_revision,
            observed_current_revision,
            settings,
            client_policies,
            account_groups,
            provider_accounts,
            group_memberships,
        }
    }

    #[must_use]
    pub const fn config_revision(&self) -> ConfigRevision {
        self.config_revision
    }

    #[must_use]
    pub const fn observed_current_revision(&self) -> ConfigRevision {
        self.observed_current_revision
    }
}

/// 不泄漏持久化实现细节的 Snapshot store 错误
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
#[error("runtime snapshot store is unavailable")]
pub struct SnapshotStoreError;

impl SnapshotStoreError {
    #[must_use]
    pub const fn unavailable() -> Self {
        Self
    }
}

/// RuntimeSnapshot 持久事实的数据库中立端口
pub trait SnapshotStorePort: Send + Sync {
    fn load_snapshot_facts(&self) -> BoxFuture<'_, Result<SnapshotFacts, SnapshotStoreError>>;

    fn current_config_revision(&self) -> BoxFuture<'_, Result<ConfigRevision, SnapshotStoreError>>;
}

/// 快照未发布时可安全记录的稳定错误
#[derive(Debug, Clone, Copy, PartialEq, Eq, thiserror::Error)]
pub enum RuntimeSnapshotCompileError {
    #[error("runtime extensions could not be prepared")]
    ExtensionsUnavailable,
    #[error("runtime snapshot store is unavailable")]
    StoreUnavailable,
    #[error("runtime configuration changed while the snapshot was loading")]
    RevisionChanged,
    #[error("runtime snapshot contains invalid frozen data")]
    InvalidData,
    #[error("provider model catalog changed while the snapshot was compiling")]
    CatalogChanged,
}

/// Store 一致性事实与 Provider 实时目录的唯一快照编译器
#[derive(Clone)]
pub struct RuntimeSnapshotCompiler {
    store: Arc<dyn SnapshotStorePort>,
    pricing_defaults: Arc<crate::metering::PricingOverrides>,
    privacy_compiler: Option<Arc<dyn crate::settings::privacy::PrivacyPolicyCompiler>>,
    catalogs: Arc<dyn ProviderCatalogPort>,
    extensions: Option<Arc<dyn crate::routing::extensions::ExtensionPreparationPort>>,
}

impl RuntimeSnapshotCompiler {
    #[must_use]
    pub fn new(
        store: Arc<dyn SnapshotStorePort>,
        catalogs: Arc<dyn ProviderCatalogPort>,
    ) -> Self {
        Self {
            store,
            pricing_defaults: Arc::new(BTreeMap::new()),
            privacy_compiler: None,
            catalogs,
            extensions: None,
        }
    }

    #[must_use]
    pub fn with_pricing_defaults(mut self, defaults: Arc<crate::metering::PricingOverrides>) -> Self {
        self.pricing_defaults = defaults;
        self
    }

    #[must_use]
    pub fn with_extensions(
        mut self,
        extensions: Arc<dyn crate::routing::extensions::ExtensionPreparationPort>,
    ) -> Self {
        self.extensions = Some(extensions);
        self
    }

    #[must_use]
    pub fn with_privacy_compiler(
        mut self,
        compiler: Arc<dyn crate::settings::privacy::PrivacyPolicyCompiler>,
    ) -> Self {
        self.privacy_compiler = Some(compiler);
        self
    }

    pub(crate) fn store(&self) -> Arc<dyn SnapshotStorePort> {
        Arc::clone(&self.store)
    }

    pub(crate) fn provider_catalog_generations(
        &self,
    ) -> BTreeMap<ProviderKind, ProviderCatalogGeneration> {
        self.catalogs.catalog_generations()
    }

    /// 读取一个 revision，并为已注册 Provider 查询实时模型目录
    pub async fn compile(&self) -> Result<RuntimeSnapshot, RuntimeSnapshotCompileError> {
        self.compile_inner(None, true).await
    }

    /// 配置提交复用同一扩展集合的已发布目录，目录留待对账刷新
    pub(crate) async fn compile_with_cached_catalog(
        &self,
        previous: &RuntimeSnapshot,
    ) -> Result<RuntimeSnapshot, RuntimeSnapshotCompileError> {
        self.compile_inner(Some(previous), false).await
    }

    /// 刷新目录，单个 Provider 读取失败时保留同一扩展集合的已知模型归属
    pub(crate) async fn compile_with_catalog_fallback(
        &self,
        previous: &RuntimeSnapshot,
    ) -> Result<RuntimeSnapshot, RuntimeSnapshotCompileError> {
        self.compile_inner(Some(previous), true).await
    }

    async fn compile_inner(
        &self,
        previous: Option<&RuntimeSnapshot>,
        refresh_catalog: bool,
    ) -> Result<RuntimeSnapshot, RuntimeSnapshotCompileError> {
        // 同一配置 revision 的重试复用扩展候选，保留插件策略的发布一致性
        let mut prepared_extensions: Option<(
            ConfigRevision,
            crate::routing::extensions::ExtensionSetReference,
        )> = None;
        for _ in 0..MAXIMUM_CATALOG_STABILITY_ATTEMPTS {
            let facts = self
                .store
                .load_snapshot_facts()
                .await
                .map_err(|_| RuntimeSnapshotCompileError::StoreUnavailable)?;
            if facts.config_revision != facts.observed_current_revision {
                return Err(RuntimeSnapshotCompileError::RevisionChanged);
            }
            let revision = facts.config_revision;
            let extensions = match &self.extensions {
                Some(preparer) => {
                    let must_prepare =
                        prepared_extensions
                            .as_ref()
                            .is_none_or(|(prepared_revision, prepared)| {
                                *prepared_revision != revision || !prepared.is_ready()
                            });
                    if must_prepare {
                        let prepared = preparer
                            .prepare_with_request_body_limit(
                                revision,
                                usize::try_from(
                                    facts.settings.responses_max_decompressed_body_bytes,
                                )
                                .unwrap_or(usize::MAX),
                            )
                            .await
                            .map_err(|_| RuntimeSnapshotCompileError::ExtensionsUnavailable)?;
                        prepared_extensions = Some((revision, prepared));
                    }
                    prepared_extensions
                        .as_ref()
                        .map(|(_, prepared)| prepared.clone())
                }
                None => None,
            };
            let catalogs = &self.catalogs;
            let catalog_generations = catalogs.catalog_generations();
            let provider_kinds = catalog_generations.keys().cloned().collect();
            let cached = previous.filter(|previous| {
                previous.extensions().map(|set| set.id()) == extensions.as_ref().map(|set| set.id())
            });
            let (snapshot, catalog_fallbacks) = compile_runtime_snapshot(
                facts,
                catalogs.as_ref(),
                provider_kinds,
                cached,
                refresh_catalog,
                self.privacy_compiler.clone(),
            )
            .await?;
            let observed_generations = catalogs.catalog_generations();
            if catalog_generations == observed_generations {
                if extensions.is_some()
                    && self
                        .store
                        .current_config_revision()
                        .await
                        .map_err(|_| RuntimeSnapshotCompileError::StoreUnavailable)?
                        != revision
                {
                    return Err(RuntimeSnapshotCompileError::RevisionChanged);
                }
                let mut generations = observed_generations;
                if cached.is_some() && !refresh_catalog {
                    generations.clear();
                } else if let Some(cached) = cached {
                    for provider in catalog_fallbacks {
                        if let Some(generation) = cached.provider_catalog_generations().get(&provider) {
                            generations.insert(provider, *generation);
                        } else {
                            generations.remove(&provider);
                        }
                    }
                }
                let snapshot = snapshot
                    .with_pricing_defaults(Arc::clone(&self.pricing_defaults))
                    .with_provider_catalog_generations(generations)
                    .with_extensions(extensions);
                return Ok(snapshot);
            }
        }
        Err(RuntimeSnapshotCompileError::CatalogChanged)
    }
}

async fn compile_runtime_snapshot(
    facts: SnapshotFacts,
    catalogs: &dyn ProviderCatalogPort,
    provider_kinds: Vec<ProviderKind>,
    previous: Option<&RuntimeSnapshot>,
    refresh_catalog: bool,
    privacy_compiler: Option<Arc<dyn crate::settings::privacy::PrivacyPolicyCompiler>>,
) -> Result<(RuntimeSnapshot, BTreeSet<ProviderKind>), RuntimeSnapshotCompileError> {
    // 目录读取失败不能抹掉已知归属；成功返回空目录则仍是权威的模型撤回
    let mut provider_models = Vec::new();
    let mut catalog_accounts = BTreeMap::new();
    let mut operation_accounts = ModelOperationAccounts::new();
    let mut pricing_parents = super::pricing::PricingParents::new();
    let mut exhaustive_provider_catalogs = BTreeSet::new();
    let mut catalog_fallbacks = BTreeSet::new();
    for provider in &provider_kinds {
        let models = if refresh_catalog || previous.is_none() {
            catalogs.query_model_capabilities(provider).await.ok()
        } else {
            None
        };
        if let Some(previous) = previous.filter(|_| models.is_none()) {
            if refresh_catalog {
                catalog_fallbacks.insert(provider.clone());
            }
            if let Some(accounts) = previous.model_catalog_accounts.get(provider) {
                catalog_accounts.insert(provider.clone(), accounts.clone());
            }
            if let Some(accounts) = previous.model_operation_accounts.get(provider) {
                operation_accounts.insert(provider.clone(), accounts.clone());
            }
            if let Some(parents) = previous.pricing_parents.get(provider.as_str()) {
                pricing_parents.insert(provider.as_str().to_owned(), parents.clone());
            }
            if previous.exhaustive_provider_catalogs.contains(provider) {
                exhaustive_provider_catalogs.insert(provider.clone());
            }
            if let Some(models) = previous.provider_models.get(provider) {
                provider_models.extend(models.iter().map(|(model, capabilities)| {
                    let compiled =
                        ProviderModel::new(provider.clone(), model.clone(), capabilities.clone());
                    match previous
                        .provider_model_presentations
                        .get(provider)
                        .and_then(|presentations| presentations.get(model))
                    {
                        Some(presentation) => compiled.with_presentation(presentation.clone()),
                        None => compiled,
                    }
                }));
            }
            continue;
        }
        let Some(models) = models else {
            continue;
        };
        if catalogs.model_catalog_is_exhaustive(provider) {
            exhaustive_provider_catalogs.insert(provider.clone());
        }
        provider_models.extend(models.into_iter().map(|model| {
            if let Some(parent) = model
                .pricing_parent()
                .filter(|id| *id != model.upstream_model())
            {
                pricing_parents
                    .entry(provider.as_str().to_owned())
                    .or_default()
                    .insert(
                        model.upstream_model().as_str().to_owned(),
                        parent.as_str().to_owned(),
                    );
            }
            if let Some(accounts) = model.catalog_accounts() {
                catalog_accounts
                    .entry(provider.clone())
                    .or_default()
                    .insert(model.upstream_model().as_str().to_owned(), accounts.clone());
            }
            if !model.operation_accounts().is_empty() {
                operation_accounts
                    .entry(provider.clone())
                    .or_default()
                    .insert(
                        model.upstream_model().as_str().to_owned(),
                        model.operation_accounts().clone(),
                    );
            }
            let compiled = ProviderModel::new(
                provider.clone(),
                model.upstream_model().clone(),
                model.capabilities().clone(),
            );
            match model.presentation().cloned() {
                Some(presentation) => compiled.with_presentation(presentation),
                None => compiled,
            }
        }));
    }

    let mut groups = BTreeMap::new();
    for group in facts.account_groups {
        if group.model_routes.as_ref().is_some_and(|routes| {
            routes.len() > 256
                || routes.iter().any(|(public, target)| {
                    PublicModelId::new(public.clone()).is_err()
                        || UpstreamModelId::new(target.clone()).is_err()
                })
        }) {
            return Err(RuntimeSnapshotCompileError::InvalidData);
        }
        if group.name.trim() != group.name
            || group.name.is_empty()
            || group.name.chars().count() > 100
            || group.name.chars().any(char::is_control)
            || groups.insert(group.id.clone(), group).is_some()
        {
            return Err(RuntimeSnapshotCompileError::InvalidData);
        }
    }

    let mut account_groups = BTreeMap::<ProviderAccountId, BTreeSet<AccountGroupId>>::new();
    let mut accounts = BTreeMap::new();
    for account in facts.provider_accounts {
        let provider_kind = ProviderKind::new(account.provider_kind)
            .map_err(|_| RuntimeSnapshotCompileError::InvalidData)?;
        // 账号归属独立于当前执行器集合；Provider 撤下后仍保留账号和分组，路由只选已注册执行器
        if accounts
            .insert(
                account.account_id.clone(),
                RuntimeAccount::new(provider_kind, BTreeSet::new())
                    .with_model_access(account.model_access),
            )
            .is_some()
        {
            return Err(RuntimeSnapshotCompileError::InvalidData);
        }
        account_groups.insert(account.account_id, BTreeSet::new());
    }
    let mut memberships = BTreeSet::new();
    for membership in facts.group_memberships {
        if !groups.contains_key(&membership.group_id)
            || !accounts.contains_key(&membership.account_id)
            || !memberships.insert((membership.group_id.clone(), membership.account_id.clone()))
        {
            return Err(RuntimeSnapshotCompileError::InvalidData);
        }
        account_groups
            .get_mut(&membership.account_id)
            .ok_or(RuntimeSnapshotCompileError::InvalidData)?
            .insert(membership.group_id);
    }
    for (account_id, group_ids) in account_groups {
        let account = accounts
            .get_mut(&account_id)
            .ok_or(RuntimeSnapshotCompileError::InvalidData)?;
        *account = RuntimeAccount::new(account.provider_kind().clone(), group_ids)
            .with_model_access(account.model_access().clone());
    }
    let account_directory = Arc::new(RuntimeAccountDirectory::new(accounts));

    let mut client_policies = Vec::with_capacity(facts.client_policies.len());
    for policy in facts.client_policies {
        let mut group_pricing = None;
        let mut group_controls = None;
        let mut fast_mode = FastMode::Default;
        let mut allow_image_generation = true;
        let mut model_routes: Option<BTreeMap<String, String>> = None;
        let account_scope = if policy.group_ids.is_empty() {
            FrozenAccountScope::new(
                Arc::clone(&account_directory),
                ClientRoutingScope::all_accounts(),
            )
        } else {
            let mut seen = BTreeSet::new();
            let mut bound_groups = Vec::with_capacity(policy.group_ids.len());
            let mut enabled_group_ids = BTreeSet::new();
            for group_id in policy.group_ids {
                if !seen.insert(group_id.clone()) {
                    return Err(RuntimeSnapshotCompileError::InvalidData);
                }
                let group = groups
                    .get(&group_id)
                    .ok_or(RuntimeSnapshotCompileError::InvalidData)?;
                group
                    .pricing
                    .1
                    .validate(group.pricing.0)
                    .map_err(|_| RuntimeSnapshotCompileError::InvalidData)?;
                if group_pricing
                    .as_ref()
                    .is_some_and(|pricing| pricing != &group.pricing)
                {
                    return Err(RuntimeSnapshotCompileError::InvalidData);
                }
                if group_controls
                    .as_ref()
                    .is_some_and(|controls| controls != &group.controls)
                {
                    return Err(RuntimeSnapshotCompileError::InvalidData);
                }
                group
                    .controls
                    .validate(&group.pricing.1)
                    .map_err(|_| RuntimeSnapshotCompileError::InvalidData)?;
                group_controls = Some(group.controls.clone());
                group_pricing = Some(group.pricing.clone());
                if let Some(routes) = &group.model_routes {
                    if let Some(current) = model_routes.as_mut() {
                        current.retain(|public, target| routes.get(public) == Some(target));
                    } else {
                        model_routes = Some(routes.clone());
                    }
                }
                // 停用只影响选号，仍绑定的分组继续贡献请求策略
                fast_mode = fast_mode.merge(group.fast_mode);
                allow_image_generation &= group.allow_image_generation;
                bound_groups.push(RoutingGroupSnapshot::new(
                    group.id.clone(),
                    group.name.clone(),
                ));
                if group.enabled {
                    enabled_group_ids.insert(group_id);
                }
            }
            bound_groups.sort_by(|left, right| left.id().cmp(right.id()));
            let provider_kinds = account_directory.providers_for_groups(&enabled_group_ids);
            FrozenAccountScope::new(
                Arc::clone(&account_directory),
                ClientRoutingScope::restricted(bound_groups, enabled_group_ids, provider_kinds)
                    .map_err(|_| RuntimeSnapshotCompileError::InvalidData)?,
            )
        };
        client_policies.push(
            ClientPolicy::new(
                policy.key_id,
                policy.key_generation,
                Arc::new(
                    account_scope
                        .with_model_routes(model_routes)
                        .with_pricing(group_pricing)
                        .with_group_controls(group_controls.unwrap_or_default())
                        .with_image_generation(allow_image_generation)
                        .with_fast_mode(fast_mode)
                        .with_request_profiles(policy.request_profiles),
                ),
                true,
                policy.limits,
            )
            .with_name_snapshot(policy.name_snapshot),
        );
    }

    RuntimeSnapshot::new_with_privacy_compiler(
        facts.config_revision,
        facts.settings,
        provider_kinds,
        provider_models,
        client_policies,
        privacy_compiler,
    )
    .map_err(|_| RuntimeSnapshotCompileError::InvalidData)
    .map(|mut snapshot| {
        snapshot.groups = Arc::new(groups);
        snapshot.pricing_parents = Arc::new(pricing_parents);
        snapshot.model_operation_accounts = Arc::new(operation_accounts);
        let snapshot = snapshot
            .with_account_directory(account_directory)
            .with_exhaustive_provider_catalogs(exhaustive_provider_catalogs)
            .with_model_catalog_accounts(catalog_accounts);
        (snapshot, catalog_fallbacks)
    })
}

/// 数据面使用的不可变配置快照
#[derive(Debug, Clone)]
pub struct RuntimeSnapshot {
    groups: Arc<BTreeMap<AccountGroupId, SnapshotAccountGroupFacts>>,
    settings: Arc<CompiledSettings>,
    privacy_compiler: Option<Arc<dyn crate::settings::privacy::PrivacyPolicyCompiler>>,
    extensions: Option<crate::routing::extensions::ExtensionSetReference>,
    revision: ConfigRevision,
    providers: Arc<BTreeSet<ProviderKind>>,
    provider_models: Arc<BTreeMap<ProviderKind, BTreeMap<UpstreamModelId, ModelCapabilities>>>,
    provider_model_presentations:
        Arc<BTreeMap<ProviderKind, BTreeMap<UpstreamModelId, super::ModelPresentation>>>,
    provider_catalog_generations: Arc<BTreeMap<ProviderKind, ProviderCatalogGeneration>>,
    exhaustive_provider_catalogs: Arc<BTreeSet<ProviderKind>>,
    model_catalog_accounts: Arc<ModelCatalogAccounts>,
    model_operation_accounts: Arc<ModelOperationAccounts>,
    pricing_parents: Arc<super::pricing::PricingParents>,
    pricing_defaults: Arc<crate::metering::PricingOverrides>,
    account_directory: Arc<RuntimeAccountDirectory>,
    client_policies: Arc<BTreeMap<ClientApiKeyId, ClientPolicy>>,
}

impl RuntimeSnapshot {
    /// Return discovered upstream IDs without a global tariff, excluding explicit deletions.
    #[must_use]
    pub fn unpriced_provider_models(&self) -> BTreeMap<String, BTreeSet<String>> {
        let mut unpriced = BTreeMap::<String, BTreeSet<String>>::new();
        let scope = self.all_account_scope();
        for (provider, models) in self.provider_models.iter() {
            let canonical = canonical_pricing_provider(provider.as_str());
            if !crate::identity::is_builtin_account_platform(canonical) {
                continue;
            }
            let configured = &self.settings.values.pricing;
            let tariffs = super::pricing::ProviderTariffs::new(
                provider,
                &self.pricing_defaults,
                configured,
                &self.pricing_parents,
            );
            for model in models.keys().map(UpstreamModelId::as_str) {
                if crate::metering::pricing_model_for_provider(configured, canonical, model)
                    .is_some_and(|price| price.deleted)
                    || [None, Some("search"), Some("realtime-calls")]
                        .into_iter()
                        .any(|fee| tariffs.resolve(&scope, None, model, fee).is_some())
                {
                    continue;
                }
                unpriced
                    .entry(canonical.to_owned())
                    .or_default()
                    .insert(model.to_owned());
            }
        }
        unpriced
    }

    #[must_use]
    fn with_pricing_defaults(mut self, defaults: Arc<crate::metering::PricingOverrides>) -> Self {
        self.pricing_defaults = defaults;
        self
    }

    /// Default concurrency limit for upstream accounts.
    #[must_use]
    pub fn account_concurrency(&self) -> crate::account::AccountConcurrency {
        self.settings
            .account_selection_policy
            .max_concurrent_per_account()
    }

    /// 设置事实与编译结果共享快照寿命，读取时不从执行策略反向拼装
    #[must_use]
    pub fn settings(&self) -> &SettingsValues {
        &self.settings.values
    }

    pub(crate) fn resolve_settings(
        self: &Arc<Self>,
        values: &SettingsValues,
    ) -> Result<Arc<Self>, RuntimeSnapshotCompileError> {
        if self.settings() == values {
            return Ok(self.clone());
        }
        self.with_settings(values).map(Arc::new)
    }

    /// 只替换设置及其编译结果，目录、发布代次和身份事实共享原快照
    pub fn with_settings(
        &self,
        values: &SettingsValues,
    ) -> Result<Self, RuntimeSnapshotCompileError> {
        let settings = CompiledSettings::new(
            values.clone(),
            self.privacy_compiler.as_deref(),
            Some(&self.settings),
        )
        .map_err(|_| RuntimeSnapshotCompileError::InvalidData)?;
        Ok(Self {
            settings: Arc::new(settings),
            ..self.clone()
        })
    }

    #[must_use]
    pub fn with_extensions(
        mut self,
        extensions: Option<crate::routing::extensions::ExtensionSetReference>,
    ) -> Self {
        self.extensions = extensions;
        self
    }

    #[must_use]
    pub const fn extensions(&self) -> Option<&crate::routing::extensions::ExtensionSetReference> {
        self.extensions.as_ref()
    }

    fn model_aliases(&self) -> &[super::ContributedModelAlias] {
        self.extensions
            .as_ref()
            .map_or(&[], |set| set.model_aliases())
    }

    fn contributed_models(&self) -> &[super::ContributedModel] {
        self.extensions.as_ref().map_or(&[], |set| set.models())
    }

    pub(crate) fn contributed_profiles_for_scope(
        &self,
        provider: &ProviderKind,
        scope: &FrozenAccountScope,
    ) -> Vec<super::PublicModelProfile> {
        self.contributed_models()
            .iter()
            .filter(|model| {
                &model.provider == provider
                    && scope.allows_public_model(model.id.as_str())
                    && model.accounts.iter().any(|account| {
                        scope.account_provider(account) == Some(provider)
                            && self
                                .mapped_model_for_scope(model.id.as_str(), scope)
                                .is_some_and(|target| scope.allows_model(account, &target))
                    })
            })
            .map(|model| {
                super::PublicModelProfile::new(model.id.clone(), model.presentation.clone())
            })
            .collect()
    }

    fn model_alias(&self, model: &str) -> Option<&super::ContributedModelAlias> {
        self.model_aliases()
            .iter()
            .find(|alias| alias.id.as_str() == model)
    }

    #[must_use]
    pub fn responses_max_decompressed_body_bytes(&self) -> usize {
        self.settings.responses_max_decompressed_body_bytes.get()
    }

    #[must_use]
    pub fn client_queue_policy(&self) -> ConcurrencyQueuePolicy {
        self.settings.client_queue_policy
    }

    /// 校验 Provider、实时模型目录和 Client API Key，并构建快照
    pub fn new(
        revision: ConfigRevision,
        values: SettingsValues,
        providers: Vec<ProviderKind>,
        provider_models: Vec<ProviderModel>,
        client_policies: Vec<ClientPolicy>,
    ) -> Result<Self, RoutingError> {
        Self::new_with_privacy_compiler(
            revision,
            values,
            providers,
            provider_models,
            client_policies,
            None,
        )
    }

    pub fn new_with_privacy_compiler(
        revision: ConfigRevision,
        values: SettingsValues,
        providers: Vec<ProviderKind>,
        provider_models: Vec<ProviderModel>,
        client_policies: Vec<ClientPolicy>,
        privacy_compiler: Option<Arc<dyn crate::settings::privacy::PrivacyPolicyCompiler>>,
    ) -> Result<Self, RoutingError> {
        let mut provider_set = BTreeSet::new();
        for provider in providers {
            if !provider_set.insert(provider.clone()) {
                return Err(RoutingError::DuplicateEntity {
                    entity: "provider",
                    id: provider.to_string(),
                });
            }
        }

        let mut exhaustive_provider_catalogs = BTreeSet::new();
        let mut model_map =
            BTreeMap::<ProviderKind, BTreeMap<UpstreamModelId, ModelCapabilities>>::new();
        let mut presentation_map =
            BTreeMap::<ProviderKind, BTreeMap<UpstreamModelId, super::ModelPresentation>>::new();
        for model in provider_models {
            let ProviderModel {
                provider,
                upstream_model,
                capabilities,
                presentation,
            } = model;
            exhaustive_provider_catalogs.insert(provider.clone());
            if !provider_set.contains(&provider) {
                return Err(RoutingError::NotFound {
                    entity: "provider",
                    id: provider.to_string(),
                });
            }
            let models = model_map.entry(provider.clone()).or_default();
            if models
                .insert(upstream_model.clone(), capabilities)
                .is_some()
            {
                return Err(RoutingError::DuplicateEntity {
                    entity: "provider model",
                    id: upstream_model.to_string(),
                });
            }
            if let Some(presentation) = presentation {
                presentation_map
                    .entry(provider)
                    .or_default()
                    .insert(upstream_model, presentation);
            }
        }

        let mut client_policy_map = BTreeMap::new();
        for policy in client_policies {
            let id = policy.key_id().clone();
            if client_policy_map.insert(id.clone(), policy).is_some() {
                return Err(RoutingError::DuplicateEntity {
                    entity: "client API key",
                    id: id.to_string(),
                });
            }
        }
        client_policy_map.retain(|_, policy| policy.enabled());

        let settings = CompiledSettings::new(values, privacy_compiler.as_deref(), None)
            .map_err(|_| RoutingError::InvalidSettings)?;
        Ok(Self {
            settings: Arc::new(settings),
            privacy_compiler,
            extensions: None,
            revision,
            providers: Arc::new(provider_set),
            provider_models: Arc::new(model_map),
            provider_model_presentations: Arc::new(presentation_map),
            provider_catalog_generations: Arc::new(BTreeMap::new()),
            exhaustive_provider_catalogs: Arc::new(exhaustive_provider_catalogs),
            model_catalog_accounts: Arc::default(),
            model_operation_accounts: Arc::default(),
            pricing_parents: Arc::default(),
            pricing_defaults: Arc::default(),
            groups: Arc::default(),
            account_directory: Arc::new(RuntimeAccountDirectory::default()),
            client_policies: Arc::new(client_policy_map),
        })
    }

    #[must_use]
    pub fn with_account_directory(mut self, directory: Arc<RuntimeAccountDirectory>) -> Self {
        self.account_directory = directory;
        self
    }

    #[must_use]
    fn with_exhaustive_provider_catalogs(mut self, providers: BTreeSet<ProviderKind>) -> Self {
        self.exhaustive_provider_catalogs = Arc::new(providers);
        self
    }

    fn with_model_catalog_accounts(mut self, accounts: ModelCatalogAccounts) -> Self {
        self.model_catalog_accounts = Arc::new(accounts);
        self
    }

    #[must_use]
    pub fn all_account_scope(&self) -> Arc<FrozenAccountScope> {
        Arc::new(FrozenAccountScope::new(
            Arc::clone(&self.account_directory),
            ClientRoutingScope::all_accounts(),
        ))
    }

    #[must_use]
    fn with_provider_catalog_generations(
        mut self,
        generations: BTreeMap<ProviderKind, ProviderCatalogGeneration>,
    ) -> Self {
        self.provider_catalog_generations = Arc::new(generations);
        self
    }

    #[must_use]
    pub fn provider_catalog_generations(
        &self,
    ) -> &BTreeMap<ProviderKind, ProviderCatalogGeneration> {
        &self.provider_catalog_generations
    }

    #[must_use]
    pub const fn revision(&self) -> ConfigRevision {
        self.revision
    }

    /// 返回目录发现模型与设置映射的并集，仅用于公开模型展示
    #[must_use]
    pub fn public_models_for_provider(&self, provider: &ProviderKind) -> Vec<PublicModelId> {
        if !self.providers.contains(provider) {
            return Vec::new();
        }
        let mut models = BTreeSet::new();
        if let Some(discovered) = self.provider_models.get(provider) {
            models.extend(
                discovered
                    .keys()
                    .filter_map(|model| PublicModelId::new(model.as_str().to_owned()).ok()),
            );
        }
        models.extend(
            self.settings
                .values
                .model_mappings
                .keys()
                .filter_map(|model| PublicModelId::new(model.clone()).ok()),
        );
        models.extend(
            self.model_aliases()
                .iter()
                .filter(|alias| &alias.provider == provider)
                .map(|alias| alias.id.clone()),
        );
        models.extend(
            self.contributed_models()
                .iter()
                .filter(|model| &model.provider == provider)
                .map(|model| model.id.clone()),
        );
        models.into_iter().collect()
    }

    /// 返回 Provider 已明确声明画像的公开模型；没有画像时不猜测 Provider 语义
    #[must_use]
    pub fn public_model_profiles_for_provider(
        &self,
        provider: &ProviderKind,
    ) -> Vec<super::PublicModelProfile> {
        let Some(presentations) = self.provider_model_presentations.get(provider) else {
            return Vec::new();
        };
        let mut profiles = BTreeMap::new();
        for (model, presentation) in presentations {
            if let Ok(public_model) = PublicModelId::new(model.as_str().to_owned()) {
                profiles.insert(public_model, presentation.clone());
            }
        }
        for alias in self.settings.values.model_mappings.keys() {
            let target = self.mapped_model(alias);
            let Some(presentation) = presentations.iter().find_map(|(model, presentation)| {
                (model.as_str() == target).then_some(presentation)
            }) else {
                continue;
            };
            if let Ok(public_model) = PublicModelId::new(alias.clone()) {
                profiles.insert(public_model, presentation.clone());
            }
        }
        for alias in self
            .model_aliases()
            .iter()
            .filter(|alias| &alias.provider == provider)
        {
            if let Some(presentation) = presentations.get(&alias.target) {
                profiles.insert(alias.id.clone(), presentation.clone());
            }
        }
        profiles
            .into_iter()
            .map(|(model, presentation)| super::PublicModelProfile::new(model, presentation))
            .collect()
    }

    #[must_use]
    pub fn public_models(&self) -> Vec<PublicModelId> {
        self.providers
            .iter()
            .flat_map(|provider| self.public_models_for_provider(provider))
            .collect::<BTreeSet<_>>()
            .into_iter()
            .collect()
    }

    pub fn public_models_for_group(&self, id: &AccountGroupId) -> Option<Vec<PublicModelId>> {
        let group = self.groups.get(id).filter(|group| group.enabled)?;
        Some(self.public_models_for_scope(&self.scope_for_group(group)?))
    }

    fn scope_for_group(&self, group: &SnapshotAccountGroupFacts) -> Option<FrozenAccountScope> {
        let ids = group
            .enabled
            .then(|| group.id.clone())
            .into_iter()
            .collect();
        let kinds = self.account_directory.providers_for_groups(&ids);
        let routing = ClientRoutingScope::restricted(
            vec![RoutingGroupSnapshot::new(
                group.id.clone(),
                group.name.clone(),
            )],
            ids,
            kinds,
        )
        .ok()?;
        Some(
            FrozenAccountScope::new(Arc::clone(&self.account_directory), routing)
                .with_model_routes(group.model_routes.clone())
                .with_pricing(Some(group.pricing.clone()))
                .with_group_controls(group.controls.clone())
                .with_fast_mode(group.fast_mode)
                .with_image_generation(group.allow_image_generation),
        )
    }

    pub fn group_catalog_diagnostics(
        &self,
        group_id: &AccountGroupId,
        account_id: &ProviderAccountId,
        defaults: &crate::metering::PricingOverrides,
    ) -> Option<GroupCatalogDiagnostics> {
        let group = self.groups.get(group_id)?;
        let scope = self.scope_for_group(group)?;
        let provider = ProviderKind::new("gemini").ok()?;
        let account_in_scope =
            scope.allows(account_id) && scope.account_provider(account_id) == Some(&provider);
        if !account_in_scope {
            return Some(GroupCatalogDiagnostics {
                group_enabled: group.enabled,
                account_in_scope,
                config_revision: self.revision().get(),
                rows: Vec::new(),
            });
        }
        let scope = scope.restricted_to(
            &BTreeSet::from([provider.clone()]),
            &BTreeSet::from([account_id.clone()]),
        );
        let owned: BTreeSet<&str> = self
            .model_catalog_accounts
            .get(&provider)
            .into_iter()
            .flat_map(|models| models.iter())
            .filter(|(_, owners)| owners.contains(account_id))
            .map(|(id, _)| id.as_str())
            .collect();
        let mut public: BTreeSet<_> = self
            .public_models_for_provider(&provider)
            .into_iter()
            .collect();
        public.extend(
            scope
                .model_routes()
                .into_iter()
                .flat_map(|routes| routes.keys())
                .filter_map(|id| PublicModelId::new(id.clone()).ok()),
        );
        let rows = public
            .into_iter()
            .filter_map(|public_id| {
                let target = self.mapped_model_for_scope(public_id.as_str(), &scope)?;
                if !owned.contains(target.as_str()) {
                    return None;
                }
                let outcome = self.catalog_admission(
                    &provider,
                    &public_id,
                    &scope,
                    Some(OperationKind::Generate),
                    defaults,
                );
                let reason = match outcome {
                    CatalogAdmission::AliasOnly => "alias_hidden",
                    CatalogAdmission::Excluded => "account_excluded",
                    CatalogAdmission::Unpriced => "missing_price",
                    CatalogAdmission::Published => "published",
                };
                Some(GroupCatalogRow {
                    model_id: target,
                    public_model_id: public_id.to_string(),
                    group_authorized: matches!(
                        outcome,
                        CatalogAdmission::Unpriced | CatalogAdmission::Published
                    ),
                    priced: outcome == CatalogAdmission::Published,
                    published: outcome == CatalogAdmission::Published,
                    reason,
                })
            })
            .collect();
        Some(GroupCatalogDiagnostics {
            group_enabled: group.enabled,
            account_in_scope,
            config_revision: self.revision().get(),
            rows,
        })
    }

    /// 合并冻结账号范围内实际存在 Provider 的公开模型
    #[must_use]
    pub fn public_models_for_scope(&self, scope: &FrozenAccountScope) -> Vec<PublicModelId> {
        scope
            .provider_kinds()
            .iter()
            .flat_map(|provider| {
                self.public_models_for_provider(provider)
                    .into_iter()
                    .chain(scope.model_routes().into_iter().flat_map(|routes| {
                        routes
                            .keys()
                            .filter_map(|model| PublicModelId::new(model.clone()).ok())
                    }))
                    .filter(|model| self.catalog_model_allowed_for_scope(provider, model, scope))
            })
            .collect::<BTreeSet<_>>()
            .into_iter()
            .collect()
    }

    /// The public discovery endpoints and model detail share the same scoped admission.
    #[must_use]
    pub fn available_public_models(
        &self,
        scope: &FrozenAccountScope,
        protocol: super::PublicModelProtocol,
        defaults: &crate::metering::PricingOverrides,
    ) -> Vec<PublicModelId> {
        let operation =
            (protocol == super::PublicModelProtocol::Gemini).then_some(OperationKind::Generate);
        scope
            .provider_kinds()
            .iter()
            .filter(|provider| protocol.allows_provider(provider))
            .flat_map(|provider| {
                self.public_models_for_provider(provider)
                    .into_iter()
                    .chain(scope.model_routes().into_iter().flat_map(|routes| {
                        routes
                            .keys()
                            .filter_map(|id| PublicModelId::new(id.clone()).ok())
                    }))
                    .filter(move |id| {
                        self.public_catalog_allows(provider, id, scope, operation, defaults)
                    })
            })
            .collect::<BTreeSet<_>>()
            .into_iter()
            .collect()
    }

    pub(crate) fn public_catalog_allows(
        &self,
        provider: &ProviderKind,
        id: &PublicModelId,
        scope: &FrozenAccountScope,
        operation: Option<OperationKind>,
        defaults: &crate::metering::PricingOverrides,
    ) -> bool {
        self.catalog_admission(provider, id, scope, operation, defaults)
            == CatalogAdmission::Published
    }

    /// Return whether a scoped Gemini model supports the given native action.
    #[must_use]
    pub fn supports_gemini_action(
        &self,
        id: &PublicModelId,
        scope: &FrozenAccountScope,
        operation: OperationKind,
    ) -> bool {
        scope.provider_kinds().iter().filter(|provider| {
            super::PublicModelProtocol::Gemini.allows_provider(provider)
        }).any(|provider| matches!(
            self.catalog_admission(provider, id, scope, Some(operation), &Default::default()),
            CatalogAdmission::Published | CatalogAdmission::Unpriced
        ))
    }

    fn catalog_admission(
        &self,
        provider: &ProviderKind,
        id: &PublicModelId,
        scope: &FrozenAccountScope,
        operation: Option<OperationKind>,
        defaults: &crate::metering::PricingOverrides,
    ) -> CatalogAdmission {
        if scope.model_routes().is_some_and(|routes| {
            !routes.contains_key(id.as_str()) && routes.values().any(|target| target == id.as_str())
        }) {
            return CatalogAdmission::AliasOnly;
        }
        if !self.contains_public_model_for_provider_scope(id, provider, scope) {
            return CatalogAdmission::Excluded;
        }
        let Some(target) = self.mapped_model_for_scope(id.as_str(), scope) else {
            return CatalogAdmission::Excluded;
        };
        let Ok(upstream) = UpstreamModelId::new(target.clone()) else {
            return CatalogAdmission::Excluded;
        };
        let native = self
            .provider_models
            .get(provider)
            .and_then(|models| models.get(&upstream));
        let contributed: Vec<_> = self
            .contributed_models()
            .iter()
            .filter(|model| &model.provider == provider && &model.id == id)
            .collect();
        let tariffs = super::pricing::ProviderTariffs::new(
            provider,
            defaults,
            &self.settings.values.pricing,
            &self.pricing_parents,
        );
        let mut outcome = CatalogAdmission::Excluded;
        for kind in [
            OperationKind::Generate,
            OperationKind::GenerateImage,
            OperationKind::Search,
            OperationKind::CountTokens,
            OperationKind::ProviderHttp,
        ] {
            if operation.is_some_and(|required| required != kind)
                || (kind == OperationKind::GenerateImage && !scope.allows_image_generation())
                || (kind == OperationKind::ProviderHttp && provider.as_str() != "openai")
            {
                continue;
            }
            let owners = self.catalog_operation_owners(provider, &target, kind);
            let supported = scope
                .account_ids_for_model(provider, &target)
                .any(|account| {
                    let mut adapted = contributed
                        .iter()
                        .filter(|model| model.accounts.contains(account))
                        .peekable();
                    if adapted.peek().is_some() {
                        return adapted.any(|model| model.capabilities.operations.contains(&kind));
                    }
                    owners.is_none_or(|ids| ids.contains(account))
                        && native.is_some_and(|caps| caps.operations.contains(&kind))
                });
            if !supported {
                continue;
            }
            let fee = match kind {
                OperationKind::Search => Some("search"),
                OperationKind::ProviderHttp => Some("realtime"),
                _ => None,
            };
            outcome = CatalogAdmission::Unpriced;
            if tariffs
                .resolve(scope, Some(id.as_str()), &target, fee)
                .is_some()
            {
                return CatalogAdmission::Published;
            }
        }
        outcome
    }

    /// 合并冻结账号范围内实际存在 Provider 的公开模型画像
    #[must_use]
    pub fn public_model_profiles_for_scope(
        &self,
        scope: &FrozenAccountScope,
    ) -> Vec<super::PublicModelProfile> {
        let mut profiles = BTreeMap::new();
        for provider in scope.provider_kinds() {
            for profile in self.profiles_for_provider_scope(provider, scope) {
                profiles
                    .entry(profile.model().clone())
                    .or_insert_with(|| profile.presentation().clone());
            }
        }
        profiles
            .into_iter()
            .map(|(model, presentation)| super::PublicModelProfile::new(model, presentation))
            .collect()
    }

    pub fn profiles_for_provider_scope(
        &self,
        provider: &ProviderKind,
        scope: &FrozenAccountScope,
    ) -> Vec<super::PublicModelProfile> {
        let group_profiles = scope
            .model_routes()
            .into_iter()
            .flat_map(|routes| routes.iter())
            .filter_map(|(public, target)| {
                let model = PublicModelId::new(public.clone()).ok()?;
                let target = UpstreamModelId::new(target.clone()).ok()?;
                let presentation = self
                    .provider_model_presentations
                    .get(provider)?
                    .get(&target)?
                    .clone();
                self.catalog_model_allowed_for_scope(provider, &model, scope)
                    .then(|| super::PublicModelProfile::new(model, presentation))
            });
        self.public_model_profiles_for_provider(provider)
            .into_iter()
            .filter(|profile| scope.model_target(profile.model().as_str()).is_none())
            .filter(|profile| {
                self.native_catalog_model_allowed_for_scope(provider, profile.model(), scope)
            })
            .chain(self.contributed_profiles_for_scope(provider, scope))
            .chain(group_profiles)
            .collect()
    }

    /// 已知模型只属于明确声明它的 Provider；未知模型仍可由非完整目录透传
    #[must_use]
    pub fn contains_public_model_for_provider(
        &self,
        public_model: &PublicModelId,
        provider: &ProviderKind,
    ) -> bool {
        if !self.providers.contains(provider) {
            return false;
        }
        if self
            .model_alias(public_model.as_str())
            .is_some_and(|alias| &alias.provider != provider)
        {
            return false;
        }
        let Ok(upstream_model) =
            UpstreamModelId::from_client_wire(self.mapped_model(public_model.as_str()))
        else {
            return false;
        };
        self.provider_models
            .get(provider)
            .is_some_and(|models| models.contains_key(&upstream_model))
            || self
                .contributed_models()
                .iter()
                .any(|model| &model.provider == provider && &model.id == public_model)
            || (!self.exhaustive_provider_catalogs.contains(provider)
                && !self
                    .contributed_models()
                    .iter()
                    .any(|model| &model.id == public_model)
                && !self.is_known_upstream_model(&upstream_model))
    }

    fn is_known_upstream_model(&self, upstream_model: &UpstreamModelId) -> bool {
        self.provider_models
            .values()
            .any(|models| models.contains_key(upstream_model))
            || self
                .contributed_models()
                .iter()
                .any(|model| model.id.as_str() == upstream_model.as_str())
    }

    #[must_use]
    pub fn contains_public_model_for_scope(
        &self,
        public_model: &PublicModelId,
        scope: &FrozenAccountScope,
    ) -> bool {
        scope.provider_kinds().iter().any(|provider| {
            self.contains_public_model_for_provider_scope(public_model, provider, scope)
                && self.catalog_model_allowed_for_scope(provider, public_model, scope)
        })
    }

    pub(crate) fn catalog_model_allowed_for_scope(
        &self,
        provider: &ProviderKind,
        public_model: &PublicModelId,
        scope: &FrozenAccountScope,
    ) -> bool {
        if !self.contains_public_model_for_provider_scope(public_model, provider, scope) {
            return false;
        }
        self.native_catalog_model_allowed_for_scope(provider, public_model, scope)
            || self.contributed_models().iter().any(|model| {
                &model.provider == provider
                    && &model.id == public_model
                    && model.accounts.iter().any(|account| {
                        scope.account_provider(account) == Some(provider)
                            && scope.allows_model(
                                account,
                                &self
                                    .mapped_model_for_scope(public_model.as_str(), scope)
                                    .unwrap_or_default(),
                            )
                    })
            })
    }

    fn catalog_operation_owners(
        &self,
        provider: &ProviderKind,
        model: &str,
        operation: OperationKind,
    ) -> Option<&BTreeSet<ProviderAccountId>> {
        self.model_operation_accounts
            .get(provider)
            .and_then(|models| models.get(model))
            .and_then(|operations| operations.get(&operation))
            .or_else(|| {
                self.model_catalog_accounts
                    .get(provider)
                    .and_then(|models| models.get(model))
            })
    }

    // Keep scheduling on the same accounts that supplied the native catalog. Adapted
    // accounts have already been filtered against the operation's required features.
    fn catalog_candidate_scope<'a>(
        &'a self,
        scope: &Arc<FrozenAccountScope>,
        provider: &ProviderKind,
        model: &UpstreamModelId,
        operation: OperationKind,
        adapted: impl Iterator<Item = &'a ProviderAccountId>,
    ) -> Option<Arc<FrozenAccountScope>> {
        let Some(owners) = self.catalog_operation_owners(provider, model.as_str(), operation) else {
            return Some(Arc::clone(scope));
        };
        let eligible: BTreeSet<_> = owners
            .iter()
            .chain(adapted)
            .filter(|id| {
                scope.account_provider(id) == Some(provider)
                    && scope.allows_model(id, model.as_str())
            })
            .cloned()
            .collect();
        (!eligible.is_empty()).then(|| Arc::new(scope.restricted_to(&BTreeSet::new(), &eligible)))
    }

    fn native_catalog_model_allowed_for_scope(
        &self,
        provider: &ProviderKind,
        public_model: &PublicModelId,
        scope: &FrozenAccountScope,
    ) -> bool {
        if !self.contains_public_model_for_provider_scope(public_model, provider, scope) {
            return false;
        }
        let Some(upstream_model) = self.mapped_model_for_scope(public_model.as_str(), scope) else {
            return false;
        };
        match self
            .model_catalog_accounts
            .get(provider)
            .and_then(|models| models.get(&upstream_model))
        {
            Some(accounts) => accounts.iter().any(|account| {
                scope.account_provider(account) == Some(provider)
                    && scope.allows_model(account, &upstream_model)
            }),
            None => {
                // 只有插件声明的模型不能借非完整原生目录扩大到其他账号
                let native = self.provider_models.get(provider).is_some_and(|models| {
                    models.keys().any(|model| model.as_str() == upstream_model)
                });
                let contributed = self
                    .contributed_models()
                    .iter()
                    .any(|model| &model.provider == provider && &model.id == public_model);
                (native || !contributed) && scope.allows_provider_model(provider, &upstream_model)
            }
        }
    }

    #[must_use]
    pub fn mapped_model_for_scope(
        &self,
        requested: &str,
        scope: &FrozenAccountScope,
    ) -> Option<String> {
        scope.allows_public_model(requested).then(|| {
            scope
                .model_target(requested)
                .map_or_else(|| self.mapped_model(requested), str::to_owned)
        })
    }

    #[must_use]
    pub fn contains_public_model_for_provider_scope(
        &self,
        public_model: &PublicModelId,
        provider: &ProviderKind,
        scope: &FrozenAccountScope,
    ) -> bool {
        let Some(target) = self.mapped_model_for_scope(public_model.as_str(), scope) else {
            return false;
        };
        let Ok(target) = PublicModelId::new(target) else {
            return false;
        };
        if scope.model_target(public_model.as_str()).is_some() {
            let Ok(upstream) = UpstreamModelId::new(target.as_str().to_owned()) else {
                return false;
            };
            return self.providers.contains(provider)
                && (self
                    .provider_models
                    .get(provider)
                    .is_some_and(|models| models.contains_key(&upstream))
                    || (!self.exhaustive_provider_catalogs.contains(provider)
                        && !self.is_known_upstream_model(&upstream)));
        }
        self.contains_public_model_for_provider(public_model, provider)
    }

    #[must_use]
    pub fn routes_image_model(
        &self,
        requested: &PublicModelId,
        scope: &FrozenAccountScope,
    ) -> bool {
        let id = requested.as_str();
        if self.settings.values.model_mappings.contains_key(id)
            || self.model_alias(id).is_some()
            || scope.model_target(id).is_some()
        {
            return true;
        }
        let Ok(upstream) = UpstreamModelId::from_client_wire(id) else {
            return false;
        };
        let requirements =
            crate::operation::CapabilityRequirements::new(OperationKind::GenerateImage);
        self.provider_models.values().any(|models| {
            models.get(&upstream).is_some_and(|capabilities| {
                capabilities.match_requirements(&requirements).is_some()
            })
        }) || self.contributed_models().iter().any(|model| {
            &model.id == requested
                && model
                    .capabilities
                    .match_requirements(&requirements)
                    .is_some()
        })
    }

    #[must_use]
    pub fn mapped_model(&self, requested: &str) -> String {
        if let Some(alias) = self.model_alias(requested) {
            return alias.target.as_str().to_owned();
        }
        let original = requested;
        let mut current = original.to_owned();
        let mut seen = BTreeSet::new();
        for _ in 0..20 {
            let Some(target) = self
                .settings
                .values
                .model_mappings
                .get(&current)
                .map(String::as_str)
            else {
                return current;
            };
            if !seen.insert(current.clone()) || seen.contains(target) {
                return original.to_owned();
            }
            current = target.to_owned();
        }
        original.to_owned()
    }

    pub fn client_policies(&self) -> impl Iterator<Item = &ClientPolicy> {
        self.client_policies.values()
    }

    #[must_use]
    pub fn client_policy(&self, id: &ClientApiKeyId) -> Option<&ClientPolicy> {
        self.client_policies.get(id)
    }

    /// 返回当前 Key 范围、本代次注册表与请求路由限制共同允许的 Provider
    #[must_use]
    pub fn available_providers(
        &self,
        account_scope: &FrozenAccountScope,
        context: &RoutingContext,
    ) -> BTreeSet<ProviderKind> {
        account_scope
            .provider_kinds()
            .iter()
            .filter(|provider| {
                self.providers.contains(*provider)
                    && context
                        .required_provider
                        .as_ref()
                        .is_none_or(|required| required == *provider)
                    && !context.blocked_providers.contains(*provider)
            })
            .cloned()
            .collect()
    }

    #[must_use]
    pub fn min_codex_client_versions(&self) -> &CodexClientMinVersions {
        &self.settings.min_codex_client_versions
    }

    pub fn plan(
        &self,
        public_model: &PublicModelId,
        operation: &Operation,
        account_scope: Arc<FrozenAccountScope>,
        context: &RoutingContext,
    ) -> Result<RoutingPlan, RoutingError> {
        self.plan_inner(public_model, operation, account_scope, context, true)
    }

    /// 管理探测已固定目标账号，不使用数据面 Key 的账号模型政策裁决探测资格
    pub(crate) fn plan_diagnostic(
        &self,
        public_model: &PublicModelId,
        operation: &Operation,
        context: &RoutingContext,
    ) -> Result<RoutingPlan, RoutingError> {
        self.plan_inner(
            public_model,
            operation,
            self.all_account_scope(),
            context,
            false,
        )
    }

    fn plan_inner(
        &self,
        public_model: &PublicModelId,
        operation: &Operation,
        account_scope: Arc<FrozenAccountScope>,
        context: &RoutingContext,
        enforce_account_model_policy: bool,
    ) -> Result<RoutingPlan, RoutingError> {
        let requirements = operation.capability_requirements();
        let mut candidates = Vec::new();

        if context.required_provider.is_none() && account_scope.provider_kinds().is_empty() {
            return Err(RoutingError::EmptyAccountScope);
        }

        let requested_model = public_model.as_str();
        let mapped_model = self
            .mapped_model_for_scope(requested_model, &account_scope)
            .ok_or_else(|| RoutingError::ModelNotFound {
                model: requested_model.to_owned(),
                mapped_model: requested_model.to_owned(),
            })?;
        let upstream_model = if self
            .settings
            .values
            .model_mappings
            .contains_key(requested_model)
            || self.model_alias(requested_model).is_some()
            || account_scope.model_target(requested_model).is_some()
        {
            UpstreamModelId::new(mapped_model)
        } else {
            UpstreamModelId::from_client_wire(mapped_model)
        }
        .map_err(|_| RoutingError::InvalidIdentifier)?;
        // 归属先于账号范围、能力与路由约束判定，原 Provider 被排除不能变成跨平台透传
        let known_model = self.is_known_upstream_model(&upstream_model)
            || self
                .contributed_models()
                .iter()
                .any(|model| &model.id == public_model);

        let providers = context.required_provider.as_ref().map_or_else(
            || account_scope.provider_kinds().clone(),
            |provider| BTreeSet::from([provider.clone()]),
        );
        let mut missing_price = false;
        for provider in &providers {
            let built_in_support = match operation {
                Operation::Generate(request) => match request.protocol_payload().protocol() {
                    "claude" => super::PublicModelProtocol::Claude.allows_provider(provider),
                    "gemini" => super::PublicModelProtocol::Gemini.allows_provider(provider),
                    _ => true,
                },
                Operation::CountTokens(request) if request.payload().protocol() == "openai" => {
                    provider.as_str() == "openai_api"
                }
                Operation::CountTokens(request) if request.payload().protocol() == "gemini" => {
                    provider.as_str() == "gemini"
                }
                Operation::CountTokens(request) if request.payload().protocol() == "claude" => {
                    provider.as_str() == "claude"
                }
                Operation::ProviderHttp(request) if request.payload().protocol() == "openai" => {
                    match request.endpoint() {
                        "responses-compact" => matches!(provider.as_str(), "openai" | "openai_api"),
                        "embeddings" => provider.as_str() == "openai_api",
                        _ => true,
                    }
                }
                _ => true,
            };
            if !self.providers.contains(provider) || !built_in_support {
                continue;
            }
            if self
                .model_alias(public_model.as_str())
                .is_some_and(|alias| {
                    account_scope.model_target(requested_model).is_none()
                        && &alias.provider != provider
                })
            {
                continue;
            }
            if context
                .required_provider
                .as_ref()
                .is_some_and(|expected| expected != provider)
                || context.blocked_providers.contains(provider)
            {
                continue;
            }
            // 强制 Provider 路由也不能扩大 Key 授权；管理诊断的目标账号由探测入口固定
            if enforce_account_model_policy
                && !account_scope.allows_provider_model(provider, upstream_model.as_str())
            {
                continue;
            }
            let capabilities = self
                .provider_models
                .get(provider)
                .and_then(|models| models.get(&upstream_model));
            let contributions: Vec<_> = self
                .contributed_models()
                .iter()
                .filter(|model| &model.provider == provider && &model.id == public_model)
                .collect();
            let mut candidate_scope = Arc::clone(&account_scope);
            let emulated_features = if contributions.is_empty() {
                match capabilities {
                    Some(capabilities) => {
                        let Some(emulated) = capabilities.match_requirements(&requirements) else {
                            continue;
                        };
                        emulated
                    }
                    None if known_model || self.exhaustive_provider_catalogs.contains(provider) => {
                        continue;
                    }
                    None => BTreeSet::new(),
                }
            } else {
                let native = capabilities.and_then(|value| value.match_requirements(&requirements));
                let capable_accounts: BTreeSet<_> = contributions
                    .iter()
                    .filter(|model| {
                        model
                            .capabilities
                            .match_requirements(&requirements)
                            .is_some()
                    })
                    .flat_map(|model| model.accounts.iter())
                    .filter(|account| {
                        account_scope.account_provider(account) == Some(provider)
                            && account_scope.allows_model(account, upstream_model.as_str())
                    })
                    .cloned()
                    .collect();
                if native.is_some() {
                    // 这些账号实际由适配器执行，不能借用同名原生模型的能力
                    let mut restricted = account_scope.as_ref().clone();
                    for account in contributions.iter().flat_map(|model| &model.accounts) {
                        if !capable_accounts.contains(account) {
                            restricted = restricted.excluding_account(account.clone());
                        }
                    }
                    candidate_scope = Arc::new(restricted);
                } else {
                    // restricted_to 的空集合表示不收窄，因此必须先拒绝空候选
                    if capable_accounts.is_empty() {
                        continue;
                    }
                    candidate_scope = Arc::new(
                        account_scope.restricted_to(&Default::default(), &capable_accounts),
                    );
                }
                if !candidate_scope.allows_provider_model(provider, upstream_model.as_str()) {
                    continue;
                }
                native.unwrap_or_default()
            };
            if enforce_account_model_policy {
                let Some(restricted) = self.catalog_candidate_scope(
                    &candidate_scope,
                    provider,
                    &upstream_model,
                    operation.kind(),
                    contributions.iter().flat_map(|model| model.accounts.iter()),
                ) else {
                    continue;
                };
                candidate_scope = restricted;
            }
            if enforce_account_model_policy
                && self
                    .settings
                    .values
                    .pricing
                    .get(canonical_pricing_provider(provider.as_str()))
                    .and_then(|models| models.get(upstream_model.as_str()))
                    .is_some_and(|price| price.deleted)
            {
                missing_price = true;
                continue;
            }
            candidates.push(ProviderCandidate {
                provider: provider.clone(),
                model_presentation: self
                    .provider_model_presentations
                    .get(provider)
                    .and_then(|models| models.get(&upstream_model))
                    .cloned()
                    .or_else(|| {
                        contributions
                            .first()
                            .map(|model| model.presentation.clone())
                    }),
                upstream_model: Some(upstream_model.clone()),
                emulated_features,
                account_scope: candidate_scope,
            });
        }

        // 冷启动或目录不可读时不能按 Provider 名称猜测模型归属
        if !known_model && candidates.len() > 1 {
            return Err(RoutingError::NoCapableProvider {
                model: public_model.as_str().to_owned(),
            });
        }

        if candidates.is_empty() {
            if missing_price {
                return Err(RoutingError::ModelPricingUnavailable);
            }
            // 模型存在性必须包含被请求路由限制排除的 Provider；目录未知时不能断言模型不存在
            let mut scoped_providers = providers.intersection(&self.providers).peekable();
            if scoped_providers.peek().is_some()
                && scoped_providers.all(|provider| {
                    self.exhaustive_provider_catalogs.contains(provider)
                        && !self.contains_public_model_for_provider_scope(
                            public_model,
                            provider,
                            &account_scope,
                        )
                })
            {
                return Err(RoutingError::ModelNotFound {
                    model: public_model.as_str().to_owned(),
                    mapped_model: upstream_model.as_str().to_owned(),
                });
            }
            return Err(RoutingError::NoCapableProvider {
                model: public_model.as_str().to_owned(),
            });
        }

        Ok(RoutingPlan {
            pricing_parents: Arc::clone(&self.pricing_parents),
            configured_prices: Arc::clone(&self.settings.values.pricing),
            pricing_model: Some(public_model.as_str().to_owned()),
            request_body_limit: self.responses_max_decompressed_body_bytes(),
            config_revision: self.revision,
            pricing: self.group_request_pricing(
                &account_scope,
                &candidates,
                Some(public_model.as_str()),
            ),
            request_location: self.settings.request_location.clone(),
            privacy: self.settings.privacy.clone(),
            account_selection_policy: self.settings.account_selection_policy,
            retryable_http_statuses: Arc::from(
                self.settings.values.retryable_http_statuses.as_slice(),
            ),
            operation: operation.kind(),
            max_attempts: NonZeroU32::new(super::MAX_REQUEST_ATTEMPTS)
                .expect("constant request attempt limit is non-zero"),
            account_scope,
            candidates: Arc::from(candidates),
        })
    }

    fn group_request_pricing(
        &self,
        scope: &FrozenAccountScope,
        candidates: &[ProviderCandidate],
        public: Option<&str>,
    ) -> Arc<crate::metering::PricingOverrides> {
        let Some((base, group)) = scope.group_pricing() else {
            return Arc::clone(&self.settings.values.pricing);
        };
        let mut prices = (*self.settings.values.pricing).clone();
        let multiplier = group.multiplier_at(*base, chrono::Utc::now());
        for candidate in candidates {
            let Some(model) = candidate.upstream_model.as_ref() else {
                continue;
            };
            let custom = public
                .and_then(|id| group.model_prices.get(id))
                .or_else(|| group.model_prices.get(model.as_str()));
            let price = prices
                .entry(canonical_pricing_provider(candidate.provider.as_str()).to_owned())
                .or_default()
                .entry(model.as_str().to_owned())
                .or_insert_with(|| crate::metering::ModelPriceOverride {
                    search_call_usd: None,
                    realtime_session_usd: None,
                    deleted: false,
                    multiplier_bps: 10_000,
                    bands: BTreeMap::new(),
                });
            price.multiplier_bps = multiplier;
            if let Some(custom) =
                custom.and_then(|patch| patch.resolve(price.bands.get("standard")))
            {
                price.deleted = false;
                price.bands.insert("standard".to_owned(), custom);
            }
        }
        Arc::new(prices)
    }

    /// 为 Provider 自有端点冻结请求计划
    ///
    /// 端点 adapter 已经确定 Provider
    /// 非模型 HTTP 端点不读取文本模型目录；Token
    /// 计数端点仍必须匹配冻结账号范围及该模型声明的计数能力
    pub fn plan_provider_endpoint(
        &self,
        provider: &ProviderKind,
        upstream_model: Option<&UpstreamModelId>,
        operation: &Operation,
        account_scope: Arc<FrozenAccountScope>,
        context: &RoutingContext,
    ) -> Result<RoutingPlan, RoutingError> {
        let available = !account_scope.provider_kinds().is_empty()
            && account_scope.provider_kinds().contains(provider)
            && self.providers.contains(provider)
            && context
                .required_provider
                .as_ref()
                .is_none_or(|required| required == provider)
            && !context.blocked_providers.contains(provider);
        if !available
            || upstream_model.is_some_and(|model| {
                !account_scope.allows_provider_model(provider, model.as_str())
                    || !account_scope.allows_public_model(model.as_str())
                    || account_scope
                        .model_target(model.as_str())
                        .is_some_and(|target| target != model.as_str())
            })
        {
            return Err(RoutingError::NoCapableProviderEndpoint {
                provider: provider.as_str().to_owned(),
            });
        }
        // CountTokens 必须绑定目标模型；其余端点可选携带上游模型——Provider 原生
        // 端点（如 live 语音）借此让账号模型权限参与路由检查。
        let model_binding_valid = if matches!(operation.kind(), OperationKind::CountTokens) {
            upstream_model.is_some()
        } else {
            true
        };
        let realtime_credential = matches!(
            operation,
            Operation::ProviderHttp(request) if request.is_realtime_credential()
        );
        if realtime_credential && provider.as_str() != "openai_api" {
            return Err(RoutingError::UnsupportedProviderEndpoint {
                provider: provider.as_str().to_owned(),
                operation: operation.kind().as_str(),
            });
        }
        let model_capable = realtime_credential
            || matches!(operation, Operation::ProviderHttp(request) if request.is_audio())
            || upstream_model.is_none_or(|model| {
                match self
                    .provider_models
                    .get(provider)
                    .and_then(|models| models.get(model))
                {
                    Some(capabilities) => capabilities
                        .match_requirements(&operation.capability_requirements())
                        .is_some(),
                    None => !self.exhaustive_provider_catalogs.contains(provider),
                }
            });
        if !model_binding_valid || !model_capable {
            return Err(RoutingError::UnsupportedProviderEndpoint {
                provider: provider.as_str().to_owned(),
                operation: operation.kind().as_str(),
            });
        }
        if !realtime_credential
            && upstream_model.is_some_and(|model| {
                self.settings
                    .values
                    .pricing
                    .get(canonical_pricing_provider(provider.as_str()))
                    .and_then(|models| models.get(model.as_str()))
                    .is_some_and(|price| price.deleted)
            })
        {
            return Err(RoutingError::ModelPricingUnavailable);
        }
        let candidate_scope = match upstream_model {
            Some(model) if !realtime_credential => self
                .catalog_candidate_scope(
                    &account_scope,
                    provider,
                    model,
                    operation.kind(),
                    std::iter::empty(),
                )
                .ok_or_else(|| RoutingError::NoCapableProviderEndpoint {
                    provider: provider.as_str().to_owned(),
                })?,
            _ => Arc::clone(&account_scope),
        };
        let candidate = ProviderCandidate {
            provider: provider.clone(),
            model_presentation: upstream_model
                .and_then(|model| {
                    self.provider_model_presentations
                        .get(provider)
                        .and_then(|models| models.get(model))
                })
                .cloned(),
            upstream_model: upstream_model.cloned(),
            emulated_features: BTreeSet::new(),
            account_scope: candidate_scope,
        };
        Ok(RoutingPlan {
            pricing_parents: Arc::clone(&self.pricing_parents),
            configured_prices: Arc::clone(&self.settings.values.pricing),
            pricing_model: upstream_model.map(|model| model.as_str().to_owned()),
            request_body_limit: self.responses_max_decompressed_body_bytes(),
            config_revision: self.revision,
            pricing: self.group_request_pricing(
                &account_scope,
                std::slice::from_ref(&candidate),
                upstream_model.map(|m| m.as_str()),
            ),
            request_location: self.settings.request_location.clone(),
            privacy: self.settings.privacy.clone(),
            account_selection_policy: self.settings.account_selection_policy,
            retryable_http_statuses: Arc::from(
                self.settings.values.retryable_http_statuses.as_slice(),
            ),
            operation: operation.kind(),
            max_attempts: NonZeroU32::new(super::MAX_REQUEST_ATTEMPTS)
                .expect("constant request attempt limit is non-zero"),
            account_scope,
            candidates: Arc::from([candidate]),
        })
    }
}
