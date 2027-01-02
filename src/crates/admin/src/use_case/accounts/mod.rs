// Modified for Ovload on 2026-10-27: workspace integration.

//! 统一账号目录与原生 Provider 分派

mod quality_probe;
mod reset_credit_automation;

use std::{
    collections::{BTreeMap, HashSet},
    sync::{Arc, Mutex},
};

use async_trait::async_trait;
use chrono::{Duration, Utc};
use futures::StreamExt as _;
use ovload_core::{
    account::ProviderAccountId,
    engine::{
        ModelRequestId,
        probe::{AccountProbe, AccountProbeError, AccountProbeRequest, AccountProbeResult},
    },
    routing::{ProviderKind, UpstreamModelId},
    runtime::SnapshotControl,
};

use crate::{
    model::{
        AdminError, MutationContext,
        accounts::{
            AccountConnectionTestEvent, AccountConnectionTestEventStream, AccountListQuery,
            AccountPageItem, AccountUpdateResult, AccountUsage, AccountUsageWindowQuery,
            AccountsUpdateResult, BatchUpdateAccounts, UpdateAccount,
        },
        observability::{Granularity, RequestMetricPoint, TimeRange, UsageFilter},
        provider_credentials::{
            AccountDirectoryItem, AccountDirectoryPage, AccountExportBundle, AccountPersonalInfo,
            AccountQualityProbeStart, AccountRefreshResult, AccountUsagePeriod,
            ConsumeProviderResetCredit, PrepareCredentialRefresh, ProviderModelCatalogDocument,
            ProviderModels, ProviderProfileAvatar, ProviderProfileDailyUsage,
            ProviderProfileStatistics, ProviderQuota, ProviderQuotaReadRequest,
            ProviderQuotaRequest, ProviderQuotaWindow, ProviderResetCreditResult,
            ProviderResetCredits, QuotaLocalUsageAttribution,
        },
    },
    ports::{
        provider::{ProviderAdminErrorKind, ProviderAdminRegistry},
        store::{AccountRuntimeStore, AccountStore, AdminStorePorts, ObservabilityStore},
    },
};

use super::{
    commit_credential_refresh, map_provider_error, map_store_error, publish_committed,
    validate_prepared_rotation,
};

const CONNECTION_TEST_INPUT: &str = "Reply with exactly OK.";

/// 统一账号页消费的服务
#[async_trait]
pub trait AccountsService: Send + Sync {
    async fn run_quality_probe(
        &self,
        context: &MutationContext,
        account_id: ProviderAccountId,
        model: Option<UpstreamModelId>,
        reasoning_effort: Option<String>,
    ) -> Result<ovload_core::account::AccountQualitySnapshot, AdminError>;

    async fn start_quality_probe(
        &self,
        context: &MutationContext,
        account_id: ProviderAccountId,
        model: Option<UpstreamModelId>,
        reasoning_effort: Option<String>,
    ) -> Result<AccountQualityProbeStart, AdminError>;

    fn is_quality_probing(&self, account_id: &str) -> bool;

    async fn concurrency(
        &self,
        account_id: ProviderAccountId,
        page: u32,
        page_size: u32,
    ) -> Result<crate::model::accounts::AccountConcurrencyPage, AdminError>;

    async fn list(&self, query: AccountListQuery) -> Result<AccountDirectoryPage, AdminError>;

    async fn export(
        &self,
        context: &MutationContext,
        account_ids: Vec<ProviderAccountId>,
    ) -> Result<AccountExportBundle, AdminError>;

    async fn refresh(
        &self,
        context: &MutationContext,
        account_id: ProviderAccountId,
    ) -> Result<AccountRefreshResult, AdminError>;

    async fn recover(
        &self,
        context: &MutationContext,
        account_id: ProviderAccountId,
    ) -> Result<AccountRefreshResult, AdminError>;

    async fn update(
        &self,
        context: &MutationContext,
        command: UpdateAccount,
    ) -> Result<AccountUpdateResult, AdminError>;

    async fn lower_concurrency_limit(
        &self,
        context: &MutationContext,
        account_id: ProviderAccountId,
        limit: ovload_core::account::AccountConcurrencyLimit,
    ) -> Result<Option<AccountUpdateResult>, AdminError>;

    async fn batch_update(
        &self,
        context: &MutationContext,
        command: BatchUpdateAccounts,
    ) -> Result<AccountsUpdateResult, AdminError>;

    async fn account_configuration(
        &self,
        account_id: &ProviderAccountId,
        expected_revision: crate::model::Revision,
    ) -> Result<Option<crate::model::provider_credentials::ProviderDocument>, AdminError>;

    async fn quota(
        &self,
        account_id: &ProviderAccountId,
        refresh: bool,
    ) -> Result<AccountDirectoryItem, AdminError>;

    async fn personal_info(
        &self,
        _account_id: &ProviderAccountId,
    ) -> Result<AccountPersonalInfo, AdminError> {
        Err(AdminError::invalid("当前 Provider 不支持个人信息"))
    }

    async fn profile_avatar(
        &self,
        _account_id: &ProviderAccountId,
    ) -> Result<ProviderProfileAvatar, AdminError> {
        Err(AdminError::invalid("当前 Provider 不支持账号头像"))
    }

    async fn reset_credit_automation_status(
        &self,
        _account_id: ProviderAccountId,
    ) -> Result<crate::model::reset_credit_automation::ResetCreditAutomationStatus, AdminError>
    {
        Err(AdminError::invalid("账号不支持自动重置卡"))
    }
    async fn set_reset_credit_automation(
        &self,
        _context: &MutationContext,
        _account_id: ProviderAccountId,
        _enabled: bool,
    ) -> Result<crate::model::reset_credit_automation::ResetCreditAutomationStatus, AdminError>
    {
        Err(AdminError::invalid("账号不支持自动重置卡"))
    }
    async fn reconcile_reset_credit_automation(
        &self,
        _account_id: ProviderAccountId,
    ) -> Result<(), AdminError> {
        Err(AdminError::invalid("账号不支持自动重置卡"))
    }

    async fn reset_credits(
        &self,
        _context: &MutationContext,
        _account_id: ProviderAccountId,
    ) -> Result<ProviderResetCredits, AdminError> {
        Err(AdminError::invalid("当前 Provider 不支持重置额度"))
    }

    async fn consume_reset_credit(
        &self,
        _context: &MutationContext,
        _command: ConsumeProviderResetCredit,
    ) -> Result<ProviderResetCreditResult, AdminError> {
        Err(AdminError::invalid("当前 Provider 不支持重置额度"))
    }

    async fn models(
        &self,
        account_id: &ProviderAccountId,
        refresh: bool,
    ) -> Result<ProviderModels, AdminError>;

    async fn model_catalog_document(
        &self,
        account_id: &ProviderAccountId,
    ) -> Result<ProviderModelCatalogDocument, AdminError>;

    async fn connection_test_models(
        &self,
        _account_id: &ProviderAccountId,
    ) -> Result<Vec<crate::model::accounts::AccountTestModel>, AdminError> {
        Err(AdminError::invalid("连接测试模型列表尚未实现"))
    }
    async fn test_connection_with_prompt(
        &self,
        account_id: ProviderAccountId,
        model: UpstreamModelId,
        _prompt: Option<String>,
    ) -> Result<AccountConnectionTestEventStream, AdminError> {
        self.test_connection(account_id, model).await
    }
    async fn test_connection_with_mode(
        &self,
        account_id: ProviderAccountId,
        model: UpstreamModelId,
        prompt: Option<String>,
        mode: &str,
    ) -> Result<AccountConnectionTestEventStream, AdminError> {
        self.test_connection_with_options(account_id, model, prompt, mode, None)
            .await
    }
    async fn test_connection_with_options(
        &self,
        account_id: ProviderAccountId,
        model: UpstreamModelId,
        prompt: Option<String>,
        mode: &str,
        _reasoning_effort: Option<String>,
    ) -> Result<AccountConnectionTestEventStream, AdminError> {
        if mode != "regular" {
            return Err(AdminError::invalid(
                "unsupported test mode for this account",
            ));
        }
        self.test_connection_with_prompt(account_id, model, prompt)
            .await
    }
    async fn test_connection(
        &self,
        account_id: ProviderAccountId,
        upstream_model: UpstreamModelId,
    ) -> Result<AccountConnectionTestEventStream, AdminError>;
}

pub(crate) struct DefaultAccountsService {
    accounts: Arc<dyn AccountStore>,
    account_runtime: Arc<dyn AccountRuntimeStore>,
    observability: Arc<dyn ObservabilityStore>,
    settings: Arc<dyn crate::ports::store::SettingsStore>,
    timezone: ovload_core::time::DeploymentTimeZone,
    providers: ProviderAdminRegistry,
    snapshot: Arc<dyn SnapshotControl>,
    probe: Arc<dyn AccountProbe>,
    reset_credit_locks:
        Arc<futures::lock::Mutex<BTreeMap<ProviderAccountId, Arc<futures::lock::Mutex<()>>>>>,
    quality_probes_in_flight: Arc<Mutex<HashSet<String>>>,
}

pub(super) async fn prepare_probe_with(
    probe: &Arc<dyn AccountProbe>,
    provider: &dyn crate::ports::provider::ProviderAdmin,
    account_id: &ProviderAccountId,
    model: &UpstreamModelId,
    input: &str,
    kind: &'static str,
    effort: Option<&str>,
) -> Result<(ModelRequestId, futures::future::BoxFuture<'static, Result<AccountProbeResult, AccountProbeError>>), AdminError> {
    let probe_id = new_probe_id()?;
    let operation = provider.connection_test_operation_for_kind(model, input, kind, effort)
        .await.map_err(|error| {
            tracing::warn!(target: "gateway_probe", probe_id = %probe_id,
                provider_kind = provider.provider_kind().as_str(), account_id = account_id.as_str(),
                upstream_model = model.as_str(), diagnostic_stage = "build_operation",
                error_kind = ?error.kind(), "Could not build probe operation");
            map_provider_error(error, "provider connection test")
        })?;
    let request = AccountProbeRequest {
        probe_id: Some(probe_id.clone()),
        account_id: account_id.clone(),
        provider_kind: provider.provider_kind().clone(),
        upstream_model: model.clone(),
        operation,
    };
    let probe = Arc::clone(probe);
    Ok((probe_id, Box::pin(async move { probe.probe(request, None).await })))
}

impl DefaultAccountsService {
    // Keep dispatch lazy so connection tests can emit their initial events before upstream I/O.
    async fn prepare_probe(
        &self,
        provider: &dyn crate::ports::provider::ProviderAdmin,
        account_id: &ProviderAccountId,
        model: &UpstreamModelId,
        input: &str,
        kind: &'static str,
        effort: Option<&str>,
    ) -> Result<(ModelRequestId, futures::future::BoxFuture<'static, Result<AccountProbeResult, AccountProbeError>>), AdminError> {
        prepare_probe_with(&self.probe, provider, account_id, model, input, kind, effort).await
    }

    async fn add_gateway_profile_usage(
        &self,
        account_id: &ProviderAccountId,
        provider: &ProviderKind,
        profile: &mut ProviderProfileStatistics,
    ) {
        let now = Utc::now();
        let Some(start) = self.timezone.days_before(now, 364) else {
            return;
        };
        let Ok(range) = TimeRange::new(start, now) else {
            return;
        };
        let filter = UsageFilter {
            provider_account_ref: Some(account_id.as_str().to_owned()),
            provider_kind: Some(provider.as_str().to_owned()),
            ..UsageFilter::default()
        };
        match self
            .observability
            .usage_trend(range, filter, Granularity::Day)
            .await
        {
            Ok(points) => fill_profile_usage(profile, points, self.timezone, range),
            Err(error) => tracing::warn!(
                provider = %provider,
                account_id = %account_id,
                diagnostic_stage = "profile_usage_trend",
                error_kind = ?error.kind(),
                "Gateway account usage trend unavailable"
            ),
        }
    }

    #[must_use]
    pub(crate) fn new(
        store: &AdminStorePorts,
        timezone: ovload_core::time::DeploymentTimeZone,
        providers: ProviderAdminRegistry,
        snapshot: Arc<dyn SnapshotControl>,
        probe: Arc<dyn AccountProbe>,
    ) -> Self {
        Self {
            accounts: store.accounts(),
            account_runtime: store.account_runtime(),
            observability: store.observability(),
            settings: store.settings(),
            timezone,
            providers,
            snapshot,
            probe,
            reset_credit_locks: Arc::new(futures::lock::Mutex::new(BTreeMap::new())),
            quality_probes_in_flight: Arc::new(Mutex::new(HashSet::new())),
        }
    }

    async fn reset_credit_lock(
        &self,
        account_id: &ProviderAccountId,
    ) -> Arc<futures::lock::Mutex<()>> {
        let mut locks = self.reset_credit_locks.lock().await;
        Arc::clone(
            locks
                .entry(account_id.clone())
                .or_insert_with(|| Arc::new(futures::lock::Mutex::new(()))),
        )
    }

    async fn read_quotas(
        providers: &ProviderAdminRegistry,
        items: &[AccountPageItem],
        rolling_usage: &BTreeMap<String, AccountUsage>,
    ) -> Vec<ProviderQuota> {
        let mut groups = BTreeMap::<_, Vec<usize>>::new();
        for (index, item) in items.iter().enumerate() {
            groups
                .entry(&item.account.provider_kind)
                .or_default()
                .push(index);
        }
        let batches = groups.into_iter().map(|(kind, indices)| async move {
            let provider = match providers.require(kind) {
                Ok(provider) => provider,
                Err(error) => {
                    tracing::warn!(
                        provider = %kind,
                        error = %error,
                        "account directory provider is not registered; showing empty quota"
                    );
                    return Vec::new();
                }
            };
            let requests = indices
                .iter()
                .map(|&index| {
                    let account = &items[index].account;
                    ProviderQuotaReadRequest {
                        account,
                        rolling_usage: rolling_usage.get(&account.id),
                    }
                })
                .collect::<Vec<_>>();
            let results = provider.read_quotas(&requests).await;
            if results.len() != indices.len() {
                tracing::warn!(
                    provider = %kind,
                    expected = indices.len(),
                    actual = results.len(),
                    "account directory quota batch has invalid length; showing empty quota"
                );
                return Vec::new();
            }
            indices
                .into_iter()
                .zip(results)
                .map(|(index, result)| {
                    let quota = result.unwrap_or_else(|error| {
                        tracing::warn!(
                            account_id = %items[index].account.id,
                            error = %error,
                            "account directory quota projection failed; showing empty quota"
                        );
                        empty_quota()
                    });
                    (index, quota)
                })
                .collect::<Vec<_>>()
        });
        // Provider 可独立完成，回填原页顺序并保留未注册或失败账号的位置
        let mut quotas = vec![empty_quota(); items.len()];
        for (index, quota) in futures::future::join_all(batches)
            .await
            .into_iter()
            .flatten()
        {
            quotas[index] = quota;
        }
        quotas
    }

    async fn load_account(
        &self,
        account_id: &ProviderAccountId,
    ) -> Result<AccountPageItem, AdminError> {
        let runtime = self
            .account_runtime
            .account_runtime(&[account_id.as_str().to_owned()])
            .await
            .map_err(|error| map_store_error(error, "account runtime"))?;
        self.accounts
            .load_account(account_id.as_str(), runtime)
            .await
            .map_err(|error| map_store_error(error, "provider account"))?
            .ok_or_else(|| AdminError::not_found("Provider 账号不存在"))
    }

    async fn provider_for_account(
        &self,
        account_id: &ProviderAccountId,
    ) -> Result<
        (
            AccountPageItem,
            std::sync::Arc<dyn crate::ports::provider::ProviderAdmin>,
        ),
        AdminError,
    > {
        let item = self.load_account(account_id).await?;
        let provider = self
            .providers
            .require(&item.account.provider_kind)
            .map_err(|error| map_provider_error(error, "provider account"))?;
        Ok((item, provider))
    }

    async fn attach_quota_local_usage(
        &self,
        accounts: &[AccountPageItem],
        quotas: &mut [ProviderQuota],
    ) -> Result<(), AdminError> {
        let windows = accounts
            .iter()
            .zip(quotas.iter())
            .flat_map(|(item, quota)| {
                quota
                    .windows
                    .iter()
                    .filter(|window| window.local_usage.is_none())
                    .filter_map(|window| quota_usage_window(&item.account.id, window))
            })
            .collect::<Vec<_>>();
        if windows.is_empty() {
            return Ok(());
        }
        let usage_by_window = self
            .accounts
            .load_account_usage_by_windows(&windows)
            .await
            .map_err(|error| map_store_error(error, "quota window usage"))?
            .into_iter()
            .map(|result| ((result.account_id, result.key), result.usage))
            .collect::<BTreeMap<_, _>>();
        for (item, quota) in accounts.iter().zip(quotas) {
            for window in &mut quota.windows {
                if window.local_usage.is_none()
                    && window.local_usage_attribution == QuotaLocalUsageAttribution::AccountWide
                {
                    let key = (item.account.id.clone(), window.key.clone());
                    if let Some(usage) = usage_by_window.get(&key) {
                        window.local_usage = Some(usage.clone());
                    }
                }
            }
        }
        Ok(())
    }

    async fn load_account_lifetime_usage(
        &self,
        accounts: &[AccountPageItem],
    ) -> Result<BTreeMap<String, AccountUsage>, AdminError> {
        let now = Utc::now();
        // 列表与用量详情展示账号累计，不能依赖 OAuth 上游额度窗口是否可用。
        // 额度窗口的本地用量由 attach_quota_local_usage 独立查询。
        let windows = accounts
            .iter()
            .map(|item| AccountUsageWindowQuery {
                account_id: item.account.id.clone(),
                key: "account-lifetime".to_owned(),
                range: TimeRange {
                    start: item.account.created_at,
                    end: now,
                },
            })
            .collect::<Vec<_>>();
        if windows.is_empty() {
            return Ok(BTreeMap::new());
        }
        Ok(self
            .accounts
            .load_account_usage_by_windows(&windows)
            .await
            .map_err(|error| map_store_error(error, "account lifetime usage"))?
            .into_iter()
            .filter(|result| result.key == "account-lifetime")
            .map(|result| (result.account_id, result.usage))
            .collect())
    }

    async fn load_directory_item(
        &self,
        account_id: &ProviderAccountId,
        refresh_quota: bool,
    ) -> Result<AccountDirectoryItem, AdminError> {
        let (stored, provider) = self.provider_for_account(account_id).await?;
        let account = &stored.account;
        let now = Utc::now();
        let rolling_range = TimeRange {
            start: now - Duration::hours(24),
            end: now,
        };
        let ids = vec![account.id.clone()];
        let rolling_usage = self
            .accounts
            .load_account_usage(rolling_range, &ids)
            .await
            .map_err(|error| map_store_error(error, "rolling account usage"))?;
        let rolling_usage = rolling_usage.into_iter().next();
        let mut quota = match provider
            .quota(ProviderQuotaRequest {
                account_id: account_id.clone(),
                refresh: refresh_quota,
                rolling_usage: rolling_usage.clone(),
            })
            .await
        {
            Ok(quota) => quota,
            // 凭据更新后的账号投影不要求 Provider 提供额度；显式刷新仍须支持该操作
            Err(error)
                if !refresh_quota
                    && error.kind()
                        == crate::ports::provider::ProviderAdminErrorKind::Unsupported =>
            {
                empty_quota()
            }
            Err(error) => return Err(map_provider_error(error, "provider quota")),
        };
        let mut stored = if refresh_quota {
            self.load_account(account_id).await?
        } else {
            stored
        };
        let usage = self
            .load_account_lifetime_usage(std::slice::from_ref(&stored))
            .await?
            .remove(&stored.account.id);
        self.attach_quota_local_usage(
            std::slice::from_ref(&stored),
            std::slice::from_mut(&mut quota),
        )
        .await?;
        Ok(AccountDirectoryItem {
            config_revision: stored.config_revision,
            capacity: stored.capacity,
            capabilities: provider
                .account_capabilities(account_id, &stored.account.authentication_kind),
            plan_type_display: self.providers.resolve_account_plan(
                stored.account.provider_kind.as_str(),
                &mut stored.account.plan_type,
                Some(&quota),
            ),
            projection: stored.projection,
            quality_probing: self.is_quality_probing(account_id.as_str()),
            usage,
            account: stored.account,
            quota,
        })
    }
}

#[async_trait]
impl AccountsService for DefaultAccountsService {
    async fn run_quality_probe(
        &self,
        context: &MutationContext,
        account_id: ProviderAccountId,
        model: Option<UpstreamModelId>,
        reasoning_effort: Option<String>,
    ) -> Result<ovload_core::account::AccountQualitySnapshot, AdminError> {
        self.probe_quality(context, &account_id, model, reasoning_effort.as_deref()).await
    }

    async fn start_quality_probe(
        &self,
        context: &MutationContext,
        account_id: ProviderAccountId,
        model: Option<UpstreamModelId>,
        reasoning_effort: Option<String>,
    ) -> Result<AccountQualityProbeStart, AdminError> {
        self.begin_quality_probe(context, &account_id, model, reasoning_effort).await
    }

    fn is_quality_probing(&self, account_id: &str) -> bool {
        self.quality_probes_in_flight
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .contains(account_id)
    }

    async fn concurrency(
        &self,
        account_id: ProviderAccountId,
        page: u32,
        page_size: u32,
    ) -> Result<crate::model::accounts::AccountConcurrencyPage, AdminError> {
        let offset = page
            .checked_sub(1)
            .and_then(|page| page.checked_mul(page_size))
            .filter(|_| (1..=100).contains(&page_size))
            .ok_or_else(|| AdminError::invalid("并发明细分页参数无效"))?;
        if !self
            .accounts
            .account_exists(account_id.as_str())
            .await
            .map_err(|error| map_store_error(error, "account concurrency"))?
        {
            return Err(AdminError::not_found("账号不存在"));
        }
        self.account_runtime
            .account_concurrency(account_id.as_str(), u64::from(offset), page_size)
            .await
            .map_err(|error| map_store_error(error, "account concurrency"))
    }

    async fn list(&self, query: AccountListQuery) -> Result<AccountDirectoryPage, AdminError> {
        let providers = &self.providers;
        let runtime = self
            .account_runtime
            .active_rate_limits()
            .await
            .map_err(|error| map_store_error(error, "account runtime"))?;
        let page = self
            .accounts
            .list_accounts(query, runtime)
            .await
            .map_err(|error| map_store_error(error, "account directory"))?;
        let now = Utc::now();
        let rolling_range = TimeRange {
            start: now - Duration::hours(24),
            end: now,
        };
        let ids = page
            .items
            .iter()
            .map(|item| item.account.id.clone())
            .collect::<Vec<_>>();
        // 只读取当前页的租约占用；观测失败不能把账号误报为空闲或拖垮目录
        let in_flight = if ids.is_empty() {
            None
        } else {
            match self.account_runtime.account_runtime(&ids).await {
                Ok(runtime) => runtime.in_flight,
                Err(error) => {
                    tracing::warn!(error = %error, "account capacity projection is unavailable");
                    None
                }
            }
        };
        let rolling_usage = self
            .accounts
            .load_account_usage(rolling_range, &ids)
            .await
            .map_err(|error| map_store_error(error, "rolling account usage"))?;
        let rolling_usage = rolling_usage
            .into_iter()
            .map(|usage| (usage.account_id.clone(), usage))
            .collect::<BTreeMap<_, _>>();
        let mut quotas = Self::read_quotas(providers, &page.items, &rolling_usage).await;
        let mut lifetime_usage = self.load_account_lifetime_usage(&page.items).await?;
        self.attach_quota_local_usage(&page.items, &mut quotas)
            .await?;
        let items = page
            .items
            .into_iter()
            .zip(quotas)
            .map(|(mut item, quota)| {
                let id = ProviderAccountId::new(item.account.id.clone())
                    .map_err(|_| AdminError::invalid("Provider 账号 ID 不合法"))?;
                let capabilities = providers
                    .require(&item.account.provider_kind)
                    .map(|provider| {
                        provider.account_capabilities(&id, &item.account.authentication_kind)
                    })
                    .unwrap_or_default();
                let usage = lifetime_usage.remove(&item.account.id);
                Ok(AccountDirectoryItem {
                    config_revision: item.config_revision,
                    capacity: crate::model::accounts::AccountCapacity {
                        used_slots: in_flight
                            .as_ref()
                            .map(|counts| counts.get(&item.account.id).copied().unwrap_or(0)),
                        ..item.capacity
                    },
                    capabilities,
                    plan_type_display: providers.resolve_account_plan(
                        item.account.provider_kind.as_str(),
                        &mut item.account.plan_type,
                        Some(&quota),
                    ),
                    usage,
                    quality_probing: self.is_quality_probing(item.account.id.as_str()),
                    account: item.account,
                    projection: item.projection,
                    quota,
                })
            })
            .collect::<Result<Vec<_>, AdminError>>()?;
        Ok(AccountDirectoryPage {
            config_revision: page.config_revision,
            items,
            total: page.total,
            summary: page.summary,
        })
    }

    async fn export(
        &self,
        context: &MutationContext,
        account_ids: Vec<ProviderAccountId>,
    ) -> Result<AccountExportBundle, AdminError> {
        let providers = &self.providers;
        if account_ids.is_empty() || account_ids.len() > 200 {
            return Err(AdminError::invalid("账号导出数量必须在 1 到 200 之间"));
        }
        let exported_ids = account_ids.clone();
        let mut grouped = BTreeMap::<ProviderKind, Vec<ProviderAccountId>>::new();
        for account_id in account_ids {
            let account = self.load_account(&account_id).await?;
            grouped
                .entry(account.account.provider_kind)
                .or_default()
                .push(account_id);
        }
        if grouped.values().any(|ids| {
            let unique = ids.iter().collect::<std::collections::BTreeSet<_>>();
            unique.len() != ids.len()
        }) {
            return Err(AdminError::invalid("账号导出列表包含重复 ID"));
        }
        // 混选时先确认全部 Provider 已注册，拒绝路径不读取任何一组明文凭据
        let export_groups = grouped
            .into_iter()
            .map(|(provider_kind, ids)| {
                let provider = providers
                    .require(&provider_kind)
                    .map_err(|error| map_provider_error(error, "provider account export"))?;
                Ok((provider_kind, provider, ids))
            })
            .collect::<Result<Vec<_>, AdminError>>()?;
        let mut documents = Vec::with_capacity(export_groups.len());
        for (provider_kind, provider, ids) in export_groups {
            let credentials = self
                .accounts
                .load_credentials_for_export(&provider_kind, &ids)
                .await
                .map_err(|error| map_store_error(error, "provider account export"))?;
            documents.push(
                provider
                    .export_credentials(credentials)
                    .await
                    .map_err(|error| map_provider_error(error, "provider account export"))?,
            );
        }
        self.accounts
            .record_credential_export(&exported_ids, context)
            .await
            .map_err(|error| map_store_error(error, "provider account export audit"))?;
        Ok(AccountExportBundle {
            exported_at: Utc::now(),
            documents,
        })
    }

    async fn refresh(
        &self,
        context: &MutationContext,
        account_id: ProviderAccountId,
    ) -> Result<AccountRefreshResult, AdminError> {
        let (stored, provider) = self.provider_for_account(&account_id).await?;
        let account = stored.account;
        let prepared = provider
            .prepare_refresh(PrepareCredentialRefresh {
                account: account.clone(),
            })
            .await
            .map_err(|error| map_provider_error(error, "provider credential refresh"))?;
        validate_prepared_rotation(&account, &prepared, "provider credential refresh")?;
        let result = commit_credential_refresh(
            self.accounts.as_ref(),
            prepared,
            context,
            "provider credential refresh",
        )
        .await?;
        provider
            .account_facts_changed(std::slice::from_ref(&result.account_id))
            .await;
        publish_committed(self.snapshot.as_ref(), result.config_revision).await?;
        let account = self.load_directory_item(&result.account_id, false).await?;
        Ok(AccountRefreshResult {
            config_revision: result.config_revision,
            account,
        })
    }

    async fn recover(
        &self,
        context: &MutationContext,
        account_id: ProviderAccountId,
    ) -> Result<AccountRefreshResult, AdminError> {
        let (stored, provider) = self.provider_for_account(&account_id).await?;
        let config_revision = if stored.account.enabled {
            self.accounts
                .recover_account(&account_id, context)
                .await
                .map_err(|error| map_store_error(error, "provider account recovery"))?
                .config_revision
        } else {
            // 停用只表示不参与调度，重新启用不能抹除已观测的额度、凭据或冷却事实
            self.accounts
                .batch_update_accounts(
                    BatchUpdateAccounts {
                        expected_revision: stored.config_revision,
                        account_ids: vec![account_id.to_string()],
                        enabled: Some(true),
                        concurrency_limit: None,
                        weight: None,
                        model_access: None,
                        group_ids: None,
                        outbound_proxy: None,
                    },
                    context,
                )
                .await
                .map_err(|error| map_store_error(error, "enable provider account"))?
                .config_revision
        };
        provider
            .account_facts_changed(std::slice::from_ref(&account_id))
            .await;
        publish_committed(self.snapshot.as_ref(), config_revision).await?;
        let account = self.load_directory_item(&account_id, false).await?;
        Ok(AccountRefreshResult {
            config_revision,
            account,
        })
    }

    async fn update(
        &self,
        context: &MutationContext,
        command: UpdateAccount,
    ) -> Result<AccountUpdateResult, AdminError> {
        let account_id = ProviderAccountId::new(command.account_id.clone())
            .map_err(|_| AdminError::invalid("Provider 账号 ID 不合法"))?;
        let (_, provider) = self.provider_for_account(&account_id).await?;
        let enabled = command.enabled;
        let result = self
            .accounts
            .update_account(command, context)
            .await
            .map_err(|error| map_store_error(error, "provider account"))?;
        if !enabled {
            provider.account_unavailable(&account_id).await;
        }
        provider
            .account_facts_changed(std::slice::from_ref(&account_id))
            .await;
        publish_committed(self.snapshot.as_ref(), result.config_revision).await?;
        Ok(result)
    }

    async fn lower_concurrency_limit(
        &self,
        context: &MutationContext,
        account_id: ProviderAccountId,
        limit: ovload_core::account::AccountConcurrencyLimit,
    ) -> Result<Option<AccountUpdateResult>, AdminError> {
        let (_, provider) = self.provider_for_account(&account_id).await?;
        let result = self
            .accounts
            .lower_concurrency_limit(&account_id, limit, context)
            .await
            .map_err(|error| map_store_error(error, "provider account"))?;
        if let Some(result) = &result {
            provider
                .account_facts_changed(std::slice::from_ref(&account_id))
                .await;
            publish_committed(self.snapshot.as_ref(), result.config_revision).await?;
        }
        Ok(result)
    }

    async fn batch_update(
        &self,
        context: &MutationContext,
        command: BatchUpdateAccounts,
    ) -> Result<AccountsUpdateResult, AdminError> {
        let account_ids = command
            .account_ids
            .iter()
            .map(|id| {
                ProviderAccountId::new(id.clone())
                    .map_err(|_| AdminError::invalid("Provider 账号 ID 不合法"))
            })
            .collect::<Result<Vec<_>, _>>()?;
        let mut providers = BTreeMap::<
            ProviderKind,
            (
                std::sync::Arc<dyn crate::ports::provider::ProviderAdmin>,
                Vec<ProviderAccountId>,
            ),
        >::new();
        for account_id in &account_ids {
            let (item, provider) = self.provider_for_account(account_id).await?;
            providers
                .entry(item.account.provider_kind)
                .or_insert_with(|| (provider, Vec::new()))
                .1
                .push(account_id.clone());
        }
        let enabled = command.enabled;
        let result = self
            .accounts
            .batch_update_accounts(command, context)
            .await
            .map_err(|error| map_store_error(error, "provider accounts"))?;
        for (provider, provider_ids) in providers.values() {
            if enabled == Some(false) {
                for account_id in provider_ids {
                    provider.account_unavailable(account_id).await;
                }
            }
            provider.account_facts_changed(provider_ids).await;
        }
        publish_committed(self.snapshot.as_ref(), result.config_revision).await?;
        Ok(result)
    }

    async fn account_configuration(
        &self,
        account_id: &ProviderAccountId,
        expected_revision: crate::model::Revision,
    ) -> Result<Option<crate::model::provider_credentials::ProviderDocument>, AdminError> {
        let (stored, provider) = self.provider_for_account(account_id).await?;
        if stored.config_revision != expected_revision {
            return Err(AdminError::new(
                crate::model::AdminErrorKind::Conflict,
                "account configuration changed; reload the account",
            ));
        }
        let configuration = provider
            .account_configuration(account_id)
            .await
            .map_err(|error| map_provider_error(error, "provider account configuration"))?;
        if self.load_account(account_id).await?.config_revision != expected_revision {
            return Err(AdminError::new(
                crate::model::AdminErrorKind::Conflict,
                "account configuration changed; reload the account",
            ));
        }
        Ok(configuration)
    }

    async fn quota(
        &self,
        account_id: &ProviderAccountId,
        refresh: bool,
    ) -> Result<AccountDirectoryItem, AdminError> {
        self.load_directory_item(account_id, refresh).await
    }

    async fn personal_info(
        &self,
        account_id: &ProviderAccountId,
    ) -> Result<AccountPersonalInfo, AdminError> {
        let (initial, provider) = self.provider_for_account(account_id).await?;
        let initial = initial.account;
        let (profile, subscription) = futures::join!(
            provider.profile_statistics_with_revision(account_id),
            provider.subscription(account_id),
        );
        let (profile, observed_revisions) = match profile {
            Ok((profile, revision)) => (Ok(profile), revision),
            Err(error)
                if error.kind() == ProviderAdminErrorKind::Unsupported
                    && initial.authentication_kind == "oauth"
                    && matches!(initial.provider_kind.as_str(), "claude" | "xai") =>
            {
                (
                    Ok(ProviderProfileStatistics {
                        plan_type: initial.plan_type.clone(),
                        ..Default::default()
                    }),
                    None,
                )
            }
            Err(error) => (
                Err(map_provider_error(error, "provider profile statistics")),
                None,
            ),
        };
        let (subscription, subscription_error) = match subscription {
            Ok(subscription) => (subscription, None),
            Err(error) if error.kind() == ProviderAdminErrorKind::Unsupported => (None, None),
            Err(error) => (
                None,
                Some(map_provider_error(error, "provider subscription")),
            ),
        };

        let mut profile = profile;
        if let Ok(stats) = &mut profile
            && stats.daily_usage.is_none()
        {
            self.add_gateway_profile_usage(account_id, &initial.provider_kind, stats)
                .await;
        }

        let current = self.load_account(account_id).await?.account;
        let initial_revision = initial.credential_revision.get();
        let (selected_revision, verified_revision) = observed_revisions
            .map_or((initial_revision, initial_revision), |revisions| {
                (revisions.selected.get(), revisions.verified.get())
            });
        if current.provider_kind != initial.provider_kind
            || current.authentication_kind != initial.authentication_kind
            || selected_revision != initial_revision
            || current.credential_revision.get() != verified_revision
            || current.upstream_user_id != initial.upstream_user_id
            || current.upstream_account_id != initial.upstream_account_id
            || (current.credential_revision != initial.credential_revision
                && (subscription.is_some() || subscription_error.is_some()))
        {
            return Err(AdminError::conflict("账号身份已变化，请刷新信息后重试"));
        }
        Ok(AccountPersonalInfo {
            profile,
            subscription,
            subscription_error,
        })
    }

    async fn profile_avatar(
        &self,
        account_id: &ProviderAccountId,
    ) -> Result<ProviderProfileAvatar, AdminError> {
        let (_, provider) = self.provider_for_account(account_id).await?;
        provider
            .profile_avatar(account_id)
            .await
            .map_err(|error| map_provider_error(error, "provider profile avatar"))
    }

    async fn reset_credit_automation_status(
        &self,
        account_id: ProviderAccountId,
    ) -> Result<crate::model::reset_credit_automation::ResetCreditAutomationStatus, AdminError>
    {
        self.automation_status(&account_id).await
    }
    async fn set_reset_credit_automation(
        &self,
        context: &MutationContext,
        account_id: ProviderAccountId,
        enabled: bool,
    ) -> Result<crate::model::reset_credit_automation::ResetCreditAutomationStatus, AdminError>
    {
        self.configure_automation(context, &account_id, enabled)
            .await
    }
    async fn reconcile_reset_credit_automation(
        &self,
        account_id: ProviderAccountId,
    ) -> Result<(), AdminError> {
        self.reconcile_automation(&account_id).await
    }

    async fn reset_credits(
        &self,
        context: &MutationContext,
        account_id: ProviderAccountId,
    ) -> Result<ProviderResetCredits, AdminError> {
        let lock = self.reset_credit_lock(&account_id).await;
        let _guard = lock.lock().await;
        let credits = self
            .reset_credits_upstream(context, account_id.clone())
            .await?;
        if let Err(error) = self.remember_reset_credits(&account_id, &credits).await {
            tracing::warn!(
                account_id = account_id.as_str(),
                error_kind = error.kind().as_str(),
                "保存重置卡计划失败"
            );
        }
        Ok(credits)
    }

    async fn consume_reset_credit(
        &self,
        context: &MutationContext,
        command: ConsumeProviderResetCredit,
    ) -> Result<ProviderResetCreditResult, AdminError> {
        let lock = self.reset_credit_lock(&command.account_id).await;
        let _guard = lock.lock().await;
        if self
            .accounts
            .reset_credit_automation(command.account_id.as_str())
            .await
            .map_err(|e| map_store_error(e, "reset-credit automation"))?
            .is_some_and(|record| {
                record
                    .state
                    .pending
                    .is_some_and(|pending| pending.credit.expires_at > Utc::now())
            })
        {
            return Err(AdminError::new(
                crate::model::AdminErrorKind::Conflict,
                "自动重置结果待确认，请稍后刷新",
            ));
        }
        self.consume_reset_credit_upstream(context, command).await
    }

    async fn models(
        &self,
        account_id: &ProviderAccountId,
        refresh: bool,
    ) -> Result<ProviderModels, AdminError> {
        let (_, provider) = self.provider_for_account(account_id).await?;
        let models = provider
            .models(account_id, refresh)
            .await
            .map_err(|error| map_provider_error(error, "provider model catalog"))?;
        if refresh {
            self.snapshot.refresh_catalog().await;
        }
        Ok(models)
    }

    async fn model_catalog_document(
        &self,
        account_id: &ProviderAccountId,
    ) -> Result<ProviderModelCatalogDocument, AdminError> {
        let (_, provider) = self.provider_for_account(account_id).await?;
        provider
            .model_catalog_document(account_id)
            .await
            .map_err(|error| map_provider_error(error, "provider model catalog document"))
    }

    async fn connection_test_models(
        &self,
        account_id: &ProviderAccountId,
    ) -> Result<Vec<crate::model::accounts::AccountTestModel>, AdminError> {
        let (stored, provider) = self.provider_for_account(account_id).await?;
        provider
            .connection_test_models(account_id, &stored.account)
            .await
            .map_err(|error| map_provider_error(error, "connection test models"))
    }
    async fn test_connection(
        &self,
        account_id: ProviderAccountId,
        upstream_model: UpstreamModelId,
    ) -> Result<AccountConnectionTestEventStream, AdminError> {
        self.test_connection_with_prompt(account_id, upstream_model, None)
            .await
    }
    async fn test_connection_with_prompt(
        &self,
        account_id: ProviderAccountId,
        upstream_model: UpstreamModelId,
        prompt: Option<String>,
    ) -> Result<AccountConnectionTestEventStream, AdminError> {
        self.test_connection_with_mode(account_id, upstream_model, prompt, "regular")
            .await
    }
    async fn test_connection_with_mode(
        &self,
        account_id: ProviderAccountId,
        upstream_model: UpstreamModelId,
        prompt: Option<String>,
        mode: &str,
    ) -> Result<AccountConnectionTestEventStream, AdminError> {
        self.test_connection_with_options(account_id, upstream_model, prompt, mode, None)
            .await
    }
    async fn test_connection_with_options(
        &self,
        account_id: ProviderAccountId,
        upstream_model: UpstreamModelId,
        prompt: Option<String>,
        mode: &str,
        reasoning_effort: Option<String>,
    ) -> Result<AccountConnectionTestEventStream, AdminError> {
        let (stored, provider) = self.provider_for_account(&account_id).await?;
        let account = stored.account;
        let kind = provider
            .resolve_connection_test_kind(&account_id, &account, upstream_model.as_str())
            .await
            .map_err(|error| map_provider_error(error, "connection test model"))?
            .ok_or_else(|| AdminError::invalid("该模型暂不支持连接测试"))?;
        let input = prompt.filter(|p| !p.trim().is_empty()).unwrap_or_else(|| {
            if kind == "image" {
                "Generate a simple orange cat sticker on a white background.".to_owned()
            } else {
                CONNECTION_TEST_INPUT.to_owned()
            }
        });
        if input.chars().count() > 2000 || input.contains('\0') {
            return Err(AdminError::invalid("测试提示词过长或无效"));
        }
        let started = |probe_id: &ModelRequestId| AccountConnectionTestEvent::Started {
            model: upstream_model.as_str().to_owned(),
            probe_id: probe_id.to_string(),
        };
        if mode == "compact" {
            let probe_id = new_probe_id()?;
            let started = started(&probe_id);
            if kind != "text" || !provider.supports_compact_test() {
                return Err(AdminError::invalid("当前账号或模型不支持 Compact 探测"));
            }
            let terminal = futures::stream::once(async move {
                match provider
                    .test_compact(&account_id, &upstream_model, &input)
                    .await
                {
                    Ok(()) => AccountConnectionTestEvent::Completed,
                    Err(error) => {
                        tracing::warn!(
                            target: "gateway_probe", probe_id = %probe_id,
                            provider_kind = account.provider_kind.as_str(),
                            account_id = account_id.as_str(), upstream_model = upstream_model.as_str(),
                            diagnostic_stage = "compact", error_kind = ?error.kind(),
                            "账号 Compact 探测失败"
                        );
                        AccountConnectionTestEvent::Failed {
                            probe_id: probe_id.to_string(),
                            source: ovload_core::engine::probe::AccountProbeErrorSource::Provider,
                            gateway_error_code: ovload_core::error::GatewayErrorKind::Internal,
                            send_state: None,
                            message: error
                                .public_message()
                                .unwrap_or("Compact 探测失败")
                                .to_owned(),
                            provider_error_code: None,
                            provider_error_type: None,
                            upstream_status: None,
                            upstream_content_type: None,
                            upstream_body: None,
                        }
                    }
                }
            });
            return Ok(Box::pin(
                futures::stream::once(async { started }).chain(terminal),
            ));
        }
        if mode != "regular" {
            return Err(AdminError::invalid("无效测试模式"));
        }
        let model = upstream_model.as_str().to_owned();
        let (probe_id, probe) = self.prepare_probe(
            provider.as_ref(), &account_id, &upstream_model, &input, kind, reasoning_effort.as_deref(),
        ).await?;
        let antigravity_oauth =
            account.provider_kind.as_str() == "gemini" && account.authentication_kind == "oauth";
        let initial = vec![
            started(&probe_id),
            AccountConnectionTestEvent::Request {
                model,
                input_text: input,
                stream: kind == "text",
                store: false,
            },
        ];
        let provider_kind = account.provider_kind;
        let terminal = futures::stream::once(async move {
            match probe.await {
                Ok(result) => {
                    let images = provider.connection_test_images(&result.wire);
                    let mut events: Vec<_> = result.text.into_iter().map(|text| AccountConnectionTestEvent::Content { text }).collect();
                    if kind == "image" && images.is_empty() {
                        tracing::warn!(
                            target: "gateway_probe", probe_id = %probe_id,
                            provider_kind = provider_kind.as_str(), account_id = account_id.as_str(),
                            upstream_model = upstream_model.as_str(), diagnostic_stage = "image_projection",
                            diagnostic_code = "empty_image", "账号连接测试未返回可展示的图片"
                        );
                        events.push(AccountConnectionTestEvent::Failed {
                            probe_id: probe_id.to_string(),
                            source: ovload_core::engine::probe::AccountProbeErrorSource::Provider,
                            gateway_error_code: ovload_core::error::GatewayErrorKind::Internal,
                            send_state: None, message: "上游未返回可展示的图片".to_owned(),
                            provider_error_code: None, provider_error_type: None, upstream_status: None,
                            upstream_content_type: None, upstream_body: None,
                        });
                    } else {
                        events.extend(images.into_iter().map(|url| AccountConnectionTestEvent::Image { url }));
                        events.push(AccountConnectionTestEvent::Completed);
                    }
                    events
                },
                Err(error) => {
                    let upstream_status = error.upstream_status();
                    tracing::warn!(
                        target: "gateway_probe", probe_id = %probe_id,
                        provider_kind = provider_kind.as_str(), account_id = account_id.as_str(),
                        upstream_model = upstream_model.as_str(), diagnostic_stage = "execution",
                        failure_kind = error.kind().as_str(), source = error.source().as_str(),
                        send_state = error.send_state().map(ovload_core::upstream::UpstreamSendState::as_str),
                        upstream_status, "账号连接测试返回失败"
                    );
                    let upstream_content_type = error
                        .upstream_response()
                        .and_then(|response| response.content_type())
                        .and_then(|value| std::str::from_utf8(value).ok())
                        .map(ToOwned::to_owned);
                    let upstream_body = error
                        .upstream_response()
                        .map(|response| String::from_utf8_lossy(response.body()).into_owned());
                    let antigravity_failure = match (antigravity_oauth, error.upstream_error_code()) {
                        (true, Some(code)) => antigravity_probe_failure(code),
                        _ => None,
                    };
                    let message = antigravity_failure.map_or_else(
                        || error.client_message().to_owned(),
                        |(_, message)| match upstream_status {
                            Some(status) => format!("{message}（HTTP {status}）"),
                            None => message.to_owned(),
                        },
                    );
                    let provider_error_code = antigravity_failure
                        .map(|(code, _)| code)
                        .or_else(|| error.client_error_code())
                        .map(ToOwned::to_owned);
                    vec![AccountConnectionTestEvent::Failed {
                        probe_id: probe_id.to_string(),
                        source: error.source(),
                        gateway_error_code: error.kind(),
                        send_state: error.send_state(),
                        message,
                        provider_error_code,
                        provider_error_type: error.client_error_type().map(ToOwned::to_owned),
                        upstream_status,
                        upstream_content_type,
                        upstream_body,
                    }]
                }
            }
        })
        .flat_map(futures::stream::iter);
        Ok(Box::pin(futures::stream::iter(initial).chain(terminal)))
    }
}

fn new_probe_id() -> Result<ModelRequestId, AdminError> {
    ModelRequestId::new(format!("req_{}", uuid::Uuid::now_v7().simple()))
        .map_err(|_| AdminError::internal("Could not generate probe ID"))
}

fn antigravity_probe_failure(code: &str) -> Option<(&str, &'static str)> {
    let message = match code {
        "MODEL_CAPACITY_EXHAUSTED" => {
            "Gemini 上游当前没有该模型的可用容量，请稍后重试或选择其他模型"
        }
        "QUOTA_EXHAUSTED" => "该账号的 Gemini 模型额度已用尽，请查看账号额度或等待重置",
        "QUOTA_CHECK_FAILED" => "Google 拒绝了本次请求的额度检查，请核对该账号的模型和项目额度",
        "INSUFFICIENT_G1_CREDITS_BALANCE" => "Google 返回 AI 积分余额不足，请检查该账号的积分余额",
        "RATE_LIMIT_EXCEEDED" => "Gemini 上游请求过于频繁，请降低请求频率后重试",
        "RESOURCE_EXHAUSTED" => "Google 返回 RESOURCE_EXHAUSTED，未提供具体的限流或额度原因",
        "UPSTREAM_UNAVAILABLE" => "Gemini 上游服务暂不可用，请稍后重试",
        _ => return None,
    };
    Some((code, message))
}

fn map_reset_credits_error_after_refresh(
    error: crate::ports::provider::ProviderAdminError,
) -> AdminError {
    if error.kind() == crate::ports::provider::ProviderAdminErrorKind::CredentialRefreshRequired {
        return AdminError::bad_gateway("上游服务拒绝了刷新后的凭据");
    }
    map_provider_error(error, "provider reset credits")
}

/// 账号目录中单个账号 quota 读取失败时使用的空额度投影
fn empty_quota() -> ProviderQuota {
    ProviderQuota {
        credits: None,
        plan_type: None,
        observed_at: None,
        refresh_token_expires_at: None,
        windows: Vec::new(),
        limit_reached: false,
        provider_data: None,
    }
}

fn quota_usage_window(
    account_id: &str,
    window: &ProviderQuotaWindow,
) -> Option<AccountUsageWindowQuery> {
    if window.local_usage_attribution != QuotaLocalUsageAttribution::AccountWide {
        return None;
    }
    let reset_at = window.reset_at?;
    let seconds = i64::try_from(window.window_seconds?).ok()?;
    let start = reset_at.checked_sub_signed(Duration::try_seconds(seconds)?)?;
    let range = TimeRange::new(start, reset_at).ok()?;
    // 上游百分比以该 reset 边界定义；以当前时间回推会让本地 Token 属于另一窗口
    Some(AccountUsageWindowQuery {
        account_id: account_id.to_owned(),
        key: window.key.clone(),
        range,
    })
}

fn fill_profile_usage(
    profile: &mut ProviderProfileStatistics,
    points: Vec<RequestMetricPoint>,
    timezone: ovload_core::time::DeploymentTimeZone,
    range: TimeRange,
) {
    let mut tokens_by_date = BTreeMap::<_, u64>::new();
    for point in points {
        let date = timezone.local(point.bucket_start).date_naive();
        let tokens = tokens_by_date.entry(date).or_default();
        *tokens = tokens.saturating_add(point.metrics.total_tokens);
    }
    let first = timezone.local(range.start).date_naive();
    let today = timezone.local(range.end).date_naive();
    let mut usage = Vec::with_capacity(365);
    let (mut total, mut peak, mut streak, mut longest) = (0_u64, 0_u64, 0_u64, 0_u64);
    for date in first.iter_days().take_while(|date| *date <= today) {
        let tokens = tokens_by_date.remove(&date).unwrap_or(0);
        total = total.saturating_add(tokens);
        peak = peak.max(tokens);
        if tokens > 0 {
            streak += 1;
            longest = longest.max(streak);
        } else if date < today {
            // An unfinished day does not end yesterday's streak.
            streak = 0;
        }
        usage.push(ProviderProfileDailyUsage { date, tokens });
    }
    let summary = &mut profile.summary;
    summary.total_text_tokens.get_or_insert(total);
    summary.peak_tokens.get_or_insert(peak);
    summary.current_streak_days.get_or_insert(streak);
    summary.longest_streak_days.get_or_insert(longest);
    profile.daily_usage = Some(usage);
}
