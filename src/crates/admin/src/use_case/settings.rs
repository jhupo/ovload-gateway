// Modified for Ovload on 2026-10-27: workspace integration.

//! Runtime settings 与管理员 API Key 用例

use std::{
    collections::{BTreeMap, BTreeSet},
    sync::Arc,
};

use async_trait::async_trait;
use ovload_core::{
    identity::is_builtin_account_platform,
    metering::{PricingOverrides, canonical_pricing_provider, standardize_pricing},
    runtime::SnapshotControl,
};
use rand_core::{OsRng, RngCore as _};

use crate::{
    model::{
        AdminError, MutationContext,
        settings::{
            AdminApiKey, AdminApiKeyMutation, RegeneratedAdminApiKey, ReplaceRuntimeSettings,
            RuntimeSettings,
        },
    },
    ports::store::SettingsStore,
};

use super::{map_store_error, publish_committed};

/// API 消费的 Runtime settings 管理服务
#[async_trait]
pub trait SettingsService: Send + Sync {
    async fn preview_privacy_policy(
        &self,
        _request: ovload_core::settings::privacy::PrivacyPreviewRequest,
    ) -> Result<ovload_core::settings::privacy::PrivacyPreviewResult, AdminError> {
        Err(AdminError::invalid("隐私预览不可用"))
    }

    async fn preview_pricing_sync(
        &self,
    ) -> Result<crate::model::pricing::PricingSyncPreview, AdminError>;
    async fn sync_pricing(
        &self,
        context: &MutationContext,
        command: crate::model::pricing::SyncPricing,
    ) -> Result<(), AdminError>;
    async fn pricing(&self) -> Result<crate::model::pricing::PricingCatalog, AdminError>;
    async fn update_pricing(
        &self,
        context: &MutationContext,
        command: crate::model::pricing::UpdatePricing,
    ) -> Result<(), AdminError>;
    async fn client_profile_options(
        &self,
        _provider: &str,
    ) -> Result<ovload_core::account::OpaqueProviderData, AdminError> {
        Err(AdminError::invalid("当前 Provider 不支持客户端身份配置"))
    }
    async fn preview_client_profile(
        &self,
        _provider: &str,
        _configuration: Option<&ovload_core::account::OpaqueProviderData>,
    ) -> Result<ovload_core::account::OpaqueProviderData, AdminError> {
        Err(AdminError::invalid("当前 Provider 不支持客户端身份配置"))
    }
    async fn load(&self) -> Result<RuntimeSettings, AdminError>;
    async fn replace(
        &self,
        context: &MutationContext,
        command: ReplaceRuntimeSettings,
    ) -> Result<RuntimeSettings, AdminError>;
    async fn admin_api_key_exists(&self) -> Result<bool, AdminError>;
    async fn regenerate_admin_api_key(
        &self,
        context: &MutationContext,
    ) -> Result<RegeneratedAdminApiKey, AdminError>;
    async fn delete_admin_api_key(
        &self,
        context: &MutationContext,
    ) -> Result<AdminApiKeyMutation, AdminError>;
}

pub(crate) struct DefaultSettingsService {
    providers: crate::ports::provider::ProviderAdminRegistry,
    pricing_source: Arc<dyn crate::ports::pricing::PricingSource>,
    store: Arc<dyn SettingsStore>,
    snapshot: Arc<dyn SnapshotControl>,
}

impl DefaultSettingsService {
    fn profile_provider(
        &self,
        provider: &str,
    ) -> Result<std::sync::Arc<dyn crate::ports::provider::ProviderAdmin>, AdminError> {
        let kind = ovload_core::routing::ProviderKind::new(provider)
            .map_err(|_| AdminError::invalid("Provider 不合法"))?;
        self.providers
            .require(&kind)
            .map_err(|error| super::map_provider_error(error, "client profile"))
    }

    #[must_use]
    pub(crate) fn new(
        store: Arc<dyn SettingsStore>,
        snapshot: Arc<dyn SnapshotControl>,
        providers: crate::ports::provider::ProviderAdminRegistry,
        pricing_source: Arc<dyn crate::ports::pricing::PricingSource>,
    ) -> Self {
        Self {
            providers,
            pricing_source,
            store,
            snapshot,
        }
    }
}

fn validate_settings(command: &ReplaceRuntimeSettings) -> Result<(), AdminError> {
    crate::model::settings::validate_model_mappings(
        command
            .model_mappings
            .iter()
            .map(|(requested, upstream)| (requested.as_str(), upstream.as_str())),
    )
    .map_err(|_| AdminError::invalid("运行时设置不满足约束"))?;
    command
        .values
        .validate()
        .map_err(|_| AdminError::invalid("运行时设置不满足约束"))
}

#[async_trait]
impl SettingsService for DefaultSettingsService {
    async fn preview_privacy_policy(
        &self,
        request: ovload_core::settings::privacy::PrivacyPreviewRequest,
    ) -> Result<ovload_core::settings::privacy::PrivacyPreviewResult, AdminError> {
        self.profile_provider("openai")?
            .preview_privacy_policy(request)
            .map_err(|error| {
                AdminError::invalid(format!(
                    "第 {} 条规则：{}",
                    error.rule_index + 1,
                    error.reason
                ))
            })
    }

    async fn preview_pricing_sync(
        &self,
    ) -> Result<crate::model::pricing::PricingSyncPreview, AdminError> {
        let mut preview = self.pricing_source.fetch().await?;
        preview.prices = procurement_prices(preview.prices);
        Ok(preview)
    }

    async fn sync_pricing(
        &self,
        context: &MutationContext,
        command: crate::model::pricing::SyncPricing,
    ) -> Result<(), AdminError> {
        let mut selected = BTreeMap::<String, BTreeSet<String>>::new();
        for (provider, models) in command.models {
            selected
                .entry(canonical_pricing_provider(&provider).to_owned())
                .or_default()
                .extend(models);
        }
        let count = selected.values().map(BTreeSet::len).sum::<usize>();
        if count == 0 || count > 10_000 || selected.values().any(BTreeSet::is_empty) {
            return Err(AdminError::invalid("请选择 1 至 10000 个模型"));
        }
        let providers = self.providers.pricing_catalog();
        if selected
            .keys()
            .any(|provider| !providers.contains_key(provider))
        {
            return Err(AdminError::invalid("Provider 不支持价目管理"));
        }
        let mut submitted = command.preview;
        submitted.prices = procurement_prices(submitted.prices);
        let mut current = self.preview_pricing_sync().await?;
        if current != submitted {
            return Err(AdminError::invalid(
                "models.dev 价目已变化，请重新预览后确认",
            ));
        }
        let stored = self
            .store
            .load_pricing()
            .await
            .map_err(|error| map_store_error(error, "model pricing"))?;
        let synced = procurement_prices(stored.synced);
        let mut changes = crate::model::pricing::PricingSyncChanges::new();
        for (provider, models) in selected {
            let selected = changes.entry(provider.clone()).or_default();
            for model in models {
                let price = current
                    .prices
                    .get_mut(&provider)
                    .and_then(|prices| prices.remove(&model));
                if price.is_none()
                    && !synced
                        .get(&provider)
                        .is_some_and(|prices| prices.contains_key(&model))
                {
                    return Err(AdminError::invalid("所选模型不在来源价目中，请重新预览"));
                }
                selected.insert(model, price);
            }
        }
        let revision = self
            .store
            .sync_pricing(
                changes,
                crate::model::pricing::PricingSyncMode::SelectedPatch,
                context,
            )
            .await
            .map_err(|error| map_store_error(error, "model pricing sync"))?;
        publish_committed(self.snapshot.as_ref(), revision).await
    }

    async fn pricing(&self) -> Result<crate::model::pricing::PricingCatalog, AdminError> {
        let stored = self
            .store
            .load_pricing()
            .await
            .map_err(|error| map_store_error(error, "model pricing"))?;
        Ok(crate::model::pricing::PricingCatalog {
            defaults: self.providers.pricing_catalog(),
            overrides: procurement_prices(stored.overrides),
            synced: procurement_prices(stored.synced),
            synced_at: stored.synced_at,
        })
    }

    async fn update_pricing(
        &self,
        context: &MutationContext,
        mut command: crate::model::pricing::UpdatePricing,
    ) -> Result<(), AdminError> {
        use crate::model::pricing::PricingChange;
        command.provider = canonical_pricing_provider(&command.provider).to_owned();
        let catalog = self.pricing().await?;
        if !catalog.defaults.contains_key(&command.provider)
            || command.models.is_empty()
            || command.models.len() > 500
            || command.models.iter().any(|model| {
                model.is_empty()
                    || model.len() > 128
                    || model.trim() != model
                    || model.chars().any(char::is_whitespace)
                    || model.chars().any(char::is_control)
            })
        {
            return Err(AdminError::invalid("Provider、模型 ID 或批量数量不合法"));
        }
        let deleted = |model: &String| {
            catalog
                .overrides
                .get(&command.provider)
                .and_then(|models| models.get(model))
                .is_some_and(|price| price.deleted)
        };
        if matches!(
            command.change,
            PricingChange::Reset | PricingChange::Multiplier(_)
        ) && command.models.iter().any(deleted)
        {
            return Err(AdminError::invalid("模型价格已删除，请重新定价或同步价格"));
        }
        let defaults = ovload_core::metering::merge_pricing(catalog.defaults, &catalog.synced);
        let defaults = defaults.get(&command.provider);
        let has_default_price = |model: &String| {
            defaults
                .and_then(|prices| prices.get(model))
                .is_some_and(|price| price.has_base_price())
        };
        match &command.change {
            PricingChange::Replace(pricing) => {
                pricing.validate().map_err(AdminError::invalid)?;
                if command.provider != "openai"
                    && (pricing.search_call_usd.is_some() || pricing.realtime_session_usd.is_some())
                {
                    return Err(AdminError::invalid("OpenAI 才支持搜索与实时会话单次费用"));
                }
                if pricing.deleted {
                    return Err(AdminError::invalid("请使用删除操作移除模型价格"));
                }
                if !pricing.has_base_price()
                    && command
                        .models
                        .iter()
                        .any(|model| deleted(model) || !has_default_price(model))
                {
                    return Err(AdminError::invalid(
                        "未知模型必须提供标准档价格或单次操作费用",
                    ));
                }
            }
            PricingChange::Multiplier(bps) if *bps > 1_000_000 => {
                return Err(AdminError::invalid("倍率必须在 0 至 100 倍之间"));
            }
            PricingChange::Multiplier(_)
                if command.models.iter().any(|model| {
                    !has_default_price(model)
                        && !catalog
                            .overrides
                            .get(&command.provider)
                            .and_then(|p| p.get(model))
                            .is_some_and(|p| p.has_base_price())
                }) =>
            {
                return Err(AdminError::invalid(
                    "请先为未知模型配置标准档价格或单次操作费用",
                ));
            }
            _ => {}
        }
        let revision = self
            .store
            .update_pricing(command, context)
            .await
            .map_err(|error| map_store_error(error, "model pricing"))?;
        publish_committed(self.snapshot.as_ref(), revision).await
    }

    async fn client_profile_options(
        &self,
        provider: &str,
    ) -> Result<ovload_core::account::OpaqueProviderData, AdminError> {
        let profile_provider = self.profile_provider(provider)?;
        let mut options = profile_provider
            .client_profile_options()
            .map_err(|error| super::map_provider_error(error, "client profile"))?
            .into_inner();
        let configuration = self
            .load()
            .await?
            .client_profile(provider)
            .cloned()
            .or_else(|| profile_provider.default_client_profile())
            .ok_or_else(|| AdminError::internal("通用客户端身份尚未初始化"))?;
        options.insert(
            "globalConfiguration".to_owned(),
            serde_json::Value::Object(configuration.into_inner()),
        );
        if let Some(default) = profile_provider.default_client_profile() {
            let effective = profile_provider
                .preview_client_profile(&default)
                .map_err(|error| super::map_provider_error(error, "client profile"))?;
            options.insert(
                "effectiveProfile".to_owned(),
                serde_json::Value::Object(effective.into_inner()),
            );
        }
        Ok(ovload_core::account::OpaqueProviderData::new(options))
    }

    async fn preview_client_profile(
        &self,
        provider: &str,
        configuration: Option<&ovload_core::account::OpaqueProviderData>,
    ) -> Result<ovload_core::account::OpaqueProviderData, AdminError> {
        let profile_provider = self.profile_provider(provider)?;
        let global;
        let (configuration, source) = if let Some(configuration) = configuration {
            (configuration, "override")
        } else {
            global = self
                .load()
                .await?
                .client_profile(provider)
                .cloned()
                .or_else(|| profile_provider.default_client_profile())
                .ok_or_else(|| AdminError::internal("通用客户端身份尚未初始化"))?;
            (&global, "global")
        };
        let mut preview = profile_provider
            .preview_client_profile(configuration)
            .map_err(|error| super::map_provider_error(error, "client profile"))?
            .into_inner();
        preview.insert("source".to_owned(), serde_json::Value::from(source));
        Ok(ovload_core::account::OpaqueProviderData::new(preview))
    }

    async fn load(&self) -> Result<RuntimeSettings, AdminError> {
        self.store
            .load_runtime_settings()
            .await
            .map_err(|error| map_store_error(error, "runtime settings"))
    }

    async fn replace(
        &self,
        context: &MutationContext,
        mut command: ReplaceRuntimeSettings,
    ) -> Result<RuntimeSettings, AdminError> {
        validate_settings(&command)?;
        if command.values.codex_privacy_policy != Default::default() {
            self.profile_provider("openai")?
                .compile_privacy_policy(&command.values.codex_privacy_policy)
                .map_err(|error| {
                    AdminError::invalid(format!(
                        "第 {} 条规则：{}",
                        error.rule_index + 1,
                        error.reason
                    ))
                })?;
        }
        if command
            .request_profile_updates
            .values()
            .any(Option::is_some)
        {
            let current = self
                .store
                .load_runtime_settings()
                .await
                .map_err(|error| map_store_error(error, "runtime settings"))?;
            command.request_profile_updates.retain(|provider, update| {
                !update
                    .as_ref()
                    .is_some_and(|profile| current.request_profiles.get(provider) == Some(profile))
            });
        }
        if command
            .request_profile_updates
            .values()
            .any(Option::is_some)
        {
            let providers = &self.providers;
            for (provider, profile) in &command.request_profile_updates {
                let Some(profile) = profile else {
                    continue;
                };
                providers
                    .require(provider)
                    .and_then(|provider| provider.preview_client_profile(profile))
                    .map_err(|error| super::map_provider_error(error, "client profile"))?;
            }
        }
        let settings = self
            .store
            .replace_runtime_settings(command, context)
            .await
            .map_err(|error| {
                if matches!(
                    error.kind(),
                    crate::ports::store::AdminStoreErrorKind::Conflict
                        | crate::ports::store::AdminStoreErrorKind::StaleRevision
                ) {
                    AdminError::conflict("运行设置已被其他调用修改，请重新读取并确认后提交")
                } else {
                    map_store_error(error, "runtime settings")
                }
            })?;
        publish_committed(self.snapshot.as_ref(), settings.config_revision).await?;
        Ok(settings)
    }

    async fn admin_api_key_exists(&self) -> Result<bool, AdminError> {
        self.store
            .admin_api_key_exists()
            .await
            .map_err(|error| map_store_error(error, "administrator API key"))
    }

    async fn regenerate_admin_api_key(
        &self,
        context: &MutationContext,
    ) -> Result<RegeneratedAdminApiKey, AdminError> {
        let mut bytes = [0_u8; 32];
        OsRng.fill_bytes(&mut bytes);
        let key = AdminApiKey::new(format!("admin-{}", hex::encode(bytes)));
        let mutation = self
            .store
            .replace_admin_api_key(key.clone(), context)
            .await
            .map_err(|error| map_store_error(error, "administrator API key"))?;
        publish_committed(self.snapshot.as_ref(), mutation.config_revision).await?;
        Ok(RegeneratedAdminApiKey { mutation, key })
    }

    async fn delete_admin_api_key(
        &self,
        context: &MutationContext,
    ) -> Result<AdminApiKeyMutation, AdminError> {
        let mutation = self
            .store
            .delete_admin_api_key(context)
            .await
            .map_err(|error| map_store_error(error, "administrator API key"))?;
        publish_committed(self.snapshot.as_ref(), mutation.config_revision).await?;
        Ok(mutation)
    }
}

fn procurement_prices(prices: PricingOverrides) -> PricingOverrides {
    let mut prices = standardize_pricing(prices);
    prices.retain(|provider, _| is_builtin_account_platform(provider));
    prices
}
