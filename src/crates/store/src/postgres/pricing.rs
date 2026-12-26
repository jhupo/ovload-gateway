// Modified for Ovload on 2026-10-27: workspace integration.

//! 价格覆盖与请求费用明细的持久化

use ovload_admin::model::pricing::{PricingChange, PricingSyncChanges, PricingSyncMode, UpdatePricing};
use ovload_core::{
    metering::{
        ModelPriceOverride, PricingOverrides, canonical_pricing_provider, canonicalize_pricing,
        standardize_pricing,
    },
    routing::ProviderKind,
};
use sqlx::types::Json;

use super::{
    AdminAuditEvent, PgControlPlaneRepository, append_admin_audit_event_in_transaction,
    bump_config_revision_in_transaction,
};
use crate::{Revision, StoreError, StoreResult, postgres_unavailable};

pub(crate) fn encode_billing_snapshot(
    b: &ovload_core::metering::CalculatedCostBreakdown,
) -> serde_json::Value {
    serde_json::json!({
        "version": 1,
        "longContextBillingApplied": b.long_context_billing_applied(),
        "image": b.image().map(|image| serde_json::json!({
            "inputTokens": image.input_tokens, "cachedTokens": image.cached_input_tokens,
            "input": image.input_amount.amount().canonical(),
            "cacheRead": image.cache_read_amount.amount().canonical(),
            "inputPrice": image.input_price_per_million.amount().canonical(),
            "cacheReadPrice": image.cache_read_price_per_million.amount().canonical(),
        })),
        "input": b.input_amount().amount().canonical(),
        "output": b.output_amount().amount().canonical(),
        "cacheRead": b.cache_read_amount().amount().canonical(),
        "cacheWrite": b.cache_write_amount().amount().canonical(),
        "standard": b.standard_amount().amount().canonical(),
        "total": b.total_amount().amount().canonical(),
        "inputPrice": b.input_price_per_million().amount().canonical(),
        "outputPrice": b.output_price_per_million().amount().canonical(),
        "cacheReadPrice": b.cache_read_price_per_million().amount().canonical(),
        "cacheWritePrice": b.cache_write_price_per_million().amount().canonical(),
        "currency": b.total_amount().currency().as_str(),
        "serviceTier": b.service_tier(),
        "multiplierPercent": b.multiplier_percent(),
        "customMultiplierBps": b.custom_multiplier_bps(),
    })
}

pub(crate) fn decode_billing_snapshot(
    value: &serde_json::Value,
) -> Option<ovload_admin::model::observability::CalculatedBillingBreakdown> {
    use ovload_admin::model::observability::{CalculatedBillingBreakdown, CurrencyCost};
    if value.get("version")?.as_u64()? != 1 {
        return None;
    }
    let currency = value.get("currency")?.as_str()?;
    ovload_core::metering::CurrencyCode::new(currency).ok()?;
    let amount = |key| {
        Some(CurrencyCost {
            currency: currency.to_owned(),
            amount: value.get(key)?.as_str()?.parse().ok()?,
        })
    };
    Some(CalculatedBillingBreakdown {
        // 旧快照未记录长上下文计费事实，不根据当前价格倒推历史标识
        long_context_billing_applied: value
            .get("longContextBillingApplied")
            .and_then(serde_json::Value::as_bool)
            .unwrap_or(false),
        image: match value.get("image").filter(|v| !v.is_null()) {
            Some(image) => {
                let amount = |key| {
                    Some(CurrencyCost {
                        currency: currency.to_owned(),
                        amount: image.get(key)?.as_str()?.parse().ok()?,
                    })
                };
                Some(ovload_admin::model::observability::ImageBillingBreakdown {
                    input_tokens: image.get("inputTokens")?.as_u64()?,
                    cached_input_tokens: image.get("cachedTokens")?.as_u64()?,
                    input_amount: amount("input")?,
                    cache_read_amount: amount("cacheRead")?,
                    input_price_per_million: amount("inputPrice")?,
                    cache_read_price_per_million: amount("cacheReadPrice")?,
                })
            }
            None => None,
        },
        input_amount: amount("input")?,
        output_amount: amount("output")?,
        cache_read_amount: amount("cacheRead")?,
        cache_write_amount: amount("cacheWrite")?,
        standard_amount: amount("standard")?,
        total_amount: amount("total")?,
        input_price_per_million: amount("inputPrice")?,
        output_price_per_million: amount("outputPrice")?,
        cache_read_price_per_million: amount("cacheReadPrice")?,
        cache_write_price_per_million: amount("cacheWritePrice")?,
        service_tier: value.get("serviceTier")?.as_str().map(str::to_owned),
        multiplier_percent: value.get("multiplierPercent")?.as_u64()?.try_into().ok()?,
        custom_multiplier_bps: value
            .get("customMultiplierBps")?
            .as_u64()?
            .try_into()
            .ok()?,
    })
}

pub(crate) fn validate_pricing(pricing: &PricingOverrides) -> StoreResult<()> {
    if pricing
        .values()
        .map(std::collections::BTreeMap::len)
        .sum::<usize>()
        > 10_000
    {
        return Err(invalid_pricing());
    }
    for (provider, models) in pricing {
        if ProviderKind::new(provider.clone()).is_err() {
            return Err(invalid_pricing());
        }
        for (model, pricing) in models {
            if model.is_empty()
                || model.len() > 128
                || model.chars().any(char::is_whitespace)
                || model.chars().any(char::is_control)
                || pricing.validate().is_err()
            {
                return Err(invalid_pricing());
            }
        }
    }
    Ok(())
}

fn invalid_pricing() -> StoreError {
    StoreError::InvalidData {
        source: None,
        entity: "model pricing",
        message: "invalid model pricing".to_owned(),
    }
}

impl PgControlPlaneRepository {
    pub(crate) async fn load_pricing(
        &self,
    ) -> StoreResult<ovload_admin::model::pricing::StoredPricing> {
        let (Json(overrides), Json(synced), synced_at) = sqlx::query_as::<_, (Json<PricingOverrides>, Json<PricingOverrides>, Option<chrono::DateTime<chrono::Utc>>)>(
            "select pricing_overrides_json, pricing_synced_json, pricing_synced_at from runtime_settings where id = 1")
            .fetch_one(&self.pool).await.map_err(|source| postgres_unavailable("load model pricing", source))?;
        let overrides = standardize_pricing(overrides);
        let synced = standardize_pricing(synced);
        validate_pricing(&overrides)?;
        validate_pricing(&synced)?;
        Ok(ovload_admin::model::pricing::StoredPricing {
            overrides,
            synced,
            synced_at,
        })
    }

    pub(crate) async fn sync_pricing(
        &self,
        changes: PricingSyncChanges,
        mode: PricingSyncMode,
        audit: AdminAuditEvent,
    ) -> StoreResult<Revision> {
        let mut transaction = self
            .pool
            .begin()
            .await
            .map_err(|source| postgres_unavailable("begin pricing sync", source))?;
        let (Json(prices), Json(overrides), current) = sqlx::query_as::<_, (Json<PricingOverrides>, Json<PricingOverrides>, i64)>(
            "select pricing_synced_json, pricing_overrides_json, config_revision from runtime_settings where id = 1 for update",
        )
        .fetch_one(&mut *transaction)
        .await
        .map_err(|source| postgres_unavailable("lock synced model pricing", source))?;
        let mut prices = standardize_pricing(prices);
        let mut overrides = standardize_pricing(overrides);
        // System backfill may race an administrator between preview and commit.
        let insert_only = mode == PricingSyncMode::InsertMissing;
        let mut inserted = false;
        for (provider, models) in canonicalize_pricing(changes) {
            let manual = overrides.entry(provider.clone()).or_default();
            let stored = prices.entry(provider).or_default();
            for (model, price) in models {
                if insert_only {
                    if !manual.get(&model).is_some_and(|entry| entry.deleted || entry.has_base_price())
                        && let std::collections::btree_map::Entry::Vacant(entry) = stored.entry(model)
                        && let Some(price) = price.filter(|price| !price.deleted)
                    {
                        entry.insert(price);
                        inserted = true;
                    }
                    continue;
                }
                if let Some(price) = price {
                    if manual.get(&model).is_some_and(|value| value.deleted) {
                        manual.remove(&model);
                    }
                    stored.insert(model, price);
                } else {
                    stored.remove(&model);
                }
            }
        }
        if insert_only && !inserted {
            transaction.commit().await
                .map_err(|source| postgres_unavailable("commit unchanged pricing sync", source))?;
            return Revision::new(u64::try_from(current).map_err(|_| invalid_pricing())?);
        }
        prices.retain(|_, models| !models.is_empty());
        overrides.retain(|_, models| !models.is_empty());
        validate_pricing(&prices)?;
        validate_pricing(&overrides)?;
        sqlx::query("update runtime_settings set pricing_synced_json = $1, pricing_overrides_json = $2, pricing_synced_at = now() where id = 1")
            .bind(Json(prices)).bind(Json(overrides)).execute(&mut *transaction).await.map_err(|source| postgres_unavailable("sync model pricing", source))?;
        let revision = bump_config_revision_in_transaction(&mut transaction).await?;
        append_admin_audit_event_in_transaction(&mut transaction, audit, revision).await?;
        transaction
            .commit()
            .await
            .map_err(|source| postgres_unavailable("commit pricing sync", source))?;
        Ok(revision)
    }

    pub(crate) async fn update_pricing(
        &self,
        command: UpdatePricing,
        audit: AdminAuditEvent,
    ) -> StoreResult<Revision> {
        let mut transaction = self
            .pool
            .begin()
            .await
            .map_err(|source| postgres_unavailable("begin model pricing update", source))?;
        // 锁定当前配置再更新选中项，避免批量操作覆盖其他管理员已提交的模型
        let (Json(pricing), Json(synced)) = sqlx::query_as::<_, (Json<PricingOverrides>, Json<PricingOverrides>)>(
            "select pricing_overrides_json, pricing_synced_json from runtime_settings where id = 1 for update",
        )
        .fetch_one(&mut *transaction)
        .await
        .map_err(|source| postgres_unavailable("lock model pricing", source))?;
        let mut pricing = standardize_pricing(pricing);
        let mut synced = standardize_pricing(synced);
        let provider = canonical_pricing_provider(&command.provider);
        let models = pricing.entry(provider.to_owned()).or_default();
        let source = synced.entry(provider.to_owned()).or_default();
        for model in command.models {
            // Recheck under the row lock: a concurrent deletion must not be undone
            // by a reset/multiplier edit validated against an older catalog.
            if models.get(&model).is_some_and(|price| price.deleted)
                && (matches!(
                    command.change,
                    PricingChange::Reset | PricingChange::Multiplier(_)
                ) || matches!(&command.change, PricingChange::Replace(price) if !price.has_base_price()))
            {
                return Err(invalid_pricing());
            }
            match &command.change {
                PricingChange::Reset => {
                    models.remove(&model);
                }
                PricingChange::Delete => {
                    source.remove(&model);
                    models.insert(model, ModelPriceOverride::deleted());
                }
                PricingChange::Replace(value) => {
                    models.insert(model, value.clone());
                }
                PricingChange::Multiplier(bps) => {
                    models
                        .entry(model)
                        .or_insert_with(|| ModelPriceOverride {
                            search_call_usd: None,
                            realtime_session_usd: None,
                            deleted: false,
                            multiplier_bps: 10_000,
                            bands: Default::default(),
                        })
                        .multiplier_bps = *bps;
                }
            }
        }
        pricing.retain(|_, models| !models.is_empty());
        synced.retain(|_, models| !models.is_empty());
        validate_pricing(&pricing)?;
        validate_pricing(&synced)?;
        sqlx::query("update runtime_settings set pricing_overrides_json = $1, pricing_synced_json = $2 where id = 1")
            .bind(Json(pricing))
            .bind(Json(synced))
            .execute(&mut *transaction)
            .await
            .map_err(|source| postgres_unavailable("update model pricing", source))?;
        let revision = bump_config_revision_in_transaction(&mut transaction).await?;
        append_admin_audit_event_in_transaction(&mut transaction, audit, revision).await?;
        transaction
            .commit()
            .await
            .map_err(|source| postgres_unavailable("commit model pricing", source))?;
        Ok(revision)
    }
}
