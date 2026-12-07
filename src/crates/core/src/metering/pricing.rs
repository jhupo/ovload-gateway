//! 请求冻结的本地价格覆盖；默认价目及模型别名继续由 Provider 拥有

use std::collections::BTreeMap;
use std::str::FromStr;

use serde::{Deserialize, Serialize};

use super::{
    CalculatedCostAmounts, CalculatedCostBreakdown, CalculatedCostRates, CurrencyCode, Decimal,
    Money, Usage,
};

/// 每百万 Token 的 USD 价格，保留四位小数以对齐单 Token 的金额精度
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(try_from = "String", into = "String")]
pub struct TokenPrice(Decimal);

impl TokenPrice {
    pub const fn decimal(self) -> Decimal {
        self.0
    }
    #[must_use]
    pub const fn ticks_per_token(self) -> u128 {
        self.0.scaled() / 1_000_000
    }
}

impl TryFrom<String> for TokenPrice {
    type Error = &'static str;

    fn try_from(value: String) -> Result<Self, Self::Error> {
        let amount = Decimal::from_str(&value).map_err(|_| "单价必须为非负十进制字符串")?;
        if amount.scaled() % 1_000_000 != 0 || amount.scaled() > 1_000_000 * 10_000_000_000 {
            return Err("单价最多四位小数且不超过 1000000 USD / 百万 Token");
        }
        Ok(Self(amount))
    }
}

impl From<TokenPrice> for String {
    fn from(value: TokenPrice) -> Self {
        value.0.canonical()
    }
}

/// 一档完整 Token 单价；零价格与未覆盖的档位有不同含义
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct TokenPriceOverride {
    pub input: TokenPrice,
    pub output: TokenPrice,
    pub cache_read: TokenPrice,
    pub cache_write: TokenPrice,
}

/// A USD flat fee per successful provider operation at database monetary precision.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(try_from = "String", into = "String")]
pub struct OperationFee(Decimal);

impl OperationFee {
    pub(crate) const ZERO: Self = Self(Decimal::ZERO);
}

impl TryFrom<String> for OperationFee {
    type Error = &'static str;

    fn try_from(value: String) -> Result<Self, Self::Error> {
        Decimal::from_str(&value).map(Self).map_err(|_| "Operation fee must be a nonnegative USD decimal with at most ten fractional digits")
    }
}

impl From<OperationFee> for String {
    fn from(price: OperationFee) -> Self {
        price.0.canonical()
    }
}

/// 一个精确模型的覆盖项；倍率使用基点，10000 表示 1 倍
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct ModelPriceOverride {
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub deleted: bool,
    pub multiplier_bps: u32,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub search_call_usd: Option<OperationFee>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub realtime_session_usd: Option<OperationFee>,
    #[serde(default)]
    pub bands: BTreeMap<String, TokenPriceOverride>,
}

impl ModelPriceOverride {
    #[must_use]
    pub fn deleted() -> Self {
        Self {
            search_call_usd: None,
            realtime_session_usd: None,
            deleted: true,
            multiplier_bps: 10_000,
            bands: BTreeMap::new(),
        }
    }
    /// Return the fee for this operation at the frozen request multiplier.
    pub fn operation_cost(&self, operation: &str) -> Option<super::CalculatedCost> {
        if self.deleted || self.multiplier_bps > 1_000_000 {
            return None;
        }
        let fee = match operation {
            "search" => self.search_call_usd?,
            "realtime" => self.realtime_session_usd?,
            _ => return None,
        };
        let ticks = fee
            .0
            .scaled()
            .checked_mul(u128::from(self.multiplier_bps))?
            .checked_add(5_000)?
            / 10_000;
        super::CalculatedCost::from_usd_ticks(ticks).ok()
    }

    pub fn has_base_price(&self) -> bool {
        self.bands.contains_key("standard")
            || self.search_call_usd.is_some()
            || self.realtime_session_usd.is_some()
    }

    /// 校验存储与管理入口共用的价格约束
    ///
    /// # Errors
    /// 倍率超过 100 倍或档位不受支持时返回错误
    pub fn validate(&self) -> Result<(), &'static str> {
        if self.deleted
            && (!self.bands.is_empty()
                || self.search_call_usd.is_some()
                || self.realtime_session_usd.is_some()
                || self.multiplier_bps != 10_000)
        {
            return Err("已删除的模型价格不能包含计费参数");
        }
        if self.multiplier_bps > 1_000_000 {
            return Err("倍率必须在 0 至 100 倍之间");
        }
        for (kind, fee) in [
            ("search", self.search_call_usd),
            ("realtime", self.realtime_session_usd),
        ] {
            if fee.is_some() && self.operation_cost(kind).is_none() {
                return Err(
                    "Operation fee exceeds supported USD precision after applying its multiplier",
                );
            }
        }
        if self.bands.keys().any(|band| band != "standard") {
            return Err("价格档位不受支持");
        }
        Ok(())
    }
}

/// 按 Provider、上游模型索引的不可变覆盖事实
pub type PricingOverrides = BTreeMap<String, BTreeMap<String, ModelPriceOverride>>;

const PRICING_PROVIDER_ALIASES: &[(&str, &str)] =
    &[("openai_api", "openai"), ("xai_api", "xai")];

/// The procurement provider shared by all credential types in a family.
#[must_use]
pub fn canonical_pricing_provider(provider: &str) -> &str {
    PRICING_PROVIDER_ALIASES
        .iter()
        .find_map(|&(alias, canonical)| (alias == provider).then_some(canonical))
        .unwrap_or(provider)
}

/// Normalize one pricing layer. A canonical model entry takes precedence over
/// a legacy entry for the same model, including when either entry is a tombstone.
#[must_use]
pub fn canonicalize_pricing<T>(
    mut prices: BTreeMap<String, BTreeMap<String, T>>,
) -> BTreeMap<String, BTreeMap<String, T>> {
    for &(alias, canonical) in PRICING_PROVIDER_ALIASES {
        if let Some(legacy) = prices.remove(alias) {
            let models = prices.entry(canonical.to_owned()).or_default();
            for (model, price) in legacy {
                models.entry(model).or_insert(price);
            }
        }
    }
    prices
}

/// Read older procurement catalogs using the original standard rates.
#[must_use]
pub fn standardize_pricing(prices: PricingOverrides) -> PricingOverrides {
    let mut prices = canonicalize_pricing(prices);
    for price in prices.values_mut().flat_map(|models| models.values_mut()) {
        price.bands.retain(|band, _| band == "standard");
    }
    prices
}

pub(crate) fn pricing_model_for_provider<'a, T>(
    prices: &'a BTreeMap<String, BTreeMap<String, T>>,
    provider: &str,
    model: &str,
) -> Option<&'a T> {
    let canonical = canonical_pricing_provider(provider);
    prices
        .get(canonical)
        .and_then(|models| models.get(model))
        .or_else(|| {
            let alias = PRICING_PROVIDER_ALIASES
                .iter()
                .find_map(|&(alias, key)| (key == canonical).then_some(alias))?;
            prices.get(alias)?.get(model)
        })
}

/// 按档位叠加配置；倍率仅由人工覆盖控制，同步价目不携带业务倍率
pub fn merge_pricing(mut base: PricingOverrides, overrides: &PricingOverrides) -> PricingOverrides {
    for (provider, models) in overrides {
        let target = base.entry(provider.clone()).or_default();
        for (model, pricing) in models {
            if pricing.deleted {
                target.insert(model.clone(), pricing.clone());
                continue;
            }
            let entry = target
                .entry(model.clone())
                .or_insert_with(|| ModelPriceOverride {
                    search_call_usd: None,
                    realtime_session_usd: None,
                    deleted: false,
                    multiplier_bps: 10_000,
                    bands: BTreeMap::new(),
                });
            entry.multiplier_bps = pricing.multiplier_bps;
            entry.deleted = false;
            entry.bands.extend(pricing.bands.clone());
            entry.search_call_usd = pricing.search_call_usd.or(entry.search_call_usd);
            entry.realtime_session_usd =
                pricing.realtime_session_usd.or(entry.realtime_session_usd);
        }
    }
    base
}

/// Merge a built-in per-model price catalog entry with an optional admin override.
/// Returns `None` if the override deletes the model or neither base nor override exists.
#[must_use]
pub fn merge_model_price_override(
    base: Option<ModelPriceOverride>,
    override_entry: Option<&ModelPriceOverride>,
) -> Option<ModelPriceOverride> {
    if let Some(custom) = override_entry {
        if custom.deleted {
            return None;
        }
        let mut merged = base.unwrap_or(ModelPriceOverride {
            search_call_usd: None,
            realtime_session_usd: None,
            deleted: false,
            multiplier_bps: 10_000,
            bands: BTreeMap::new(),
        });
        merged.deleted = false;
        merged.multiplier_bps = custom.multiplier_bps;
        if let Some(standard) = custom.bands.get("standard") {
            merged.bands.insert("standard".into(), standard.clone());
        }
        merged.bands.retain(|band, _| band == "standard");
        merged.search_call_usd = custom.search_call_usd.or(merged.search_call_usd);
        merged.realtime_session_usd = custom.realtime_session_usd.or(merged.realtime_session_usd);
        return Some(merged);
    }
    base.filter(|entry| !entry.deleted).map(|mut entry| {
        entry.bands.retain(|band, _| band == "standard");
        entry
    })
}

/// Evaluate exact USD fixed-point cost breakdown for a resolved `ModelPriceOverride`.
#[must_use]
pub fn evaluate_token_price_override(
    usage: &Usage,
    tier: &str,
    pricing: &ModelPriceOverride,
) -> Option<CalculatedCostBreakdown> {
    if pricing.deleted {
        return None;
    }
    pricing.validate().ok()?;
    let rates = pricing.bands.get("standard")?;
    let input = usage.input_tokens?;
    let output = usage.output_tokens?;
    let cached = usage.cached_input_tokens.unwrap_or(0);
    let written = usage.cache_write_input_tokens.unwrap_or(0);
    let uncached = input.checked_sub(cached.checked_add(written)?)?;
    let amounts = [
        u128::from(uncached).checked_mul(rates.input.ticks_per_token())?,
        u128::from(output).checked_mul(rates.output.ticks_per_token())?,
        u128::from(cached).checked_mul(rates.cache_read.ticks_per_token())?,
        u128::from(written).checked_mul(rates.cache_write.ticks_per_token())?,
    ];
    let total = amounts.into_iter().try_fold(0_u128, u128::checked_add)?;
    let usd = |ticks: u128| -> Option<Money> {
        Some(Money::new(
            Decimal::from_scaled(ticks).ok()?,
            CurrencyCode::new("USD").ok()?,
        ))
    };
    let per_m = |p: TokenPrice| usd(p.ticks_per_token().checked_mul(1_000_000)?);
    CalculatedCostBreakdown::new(
        CalculatedCostAmounts::new(
            usd(amounts[0])?,
            usd(amounts[1])?,
            usd(amounts[2])?,
            usd(amounts[3])?,
            usd(total)?,
            usd(total)?,
        ),
        CalculatedCostRates::new(
            per_m(rates.input)?,
            per_m(rates.output)?,
            per_m(rates.cache_read)?,
            per_m(rates.cache_write)?,
        ),
        Some(tier.to_owned()),
        100,
    )
    .with_custom_multiplier(pricing.multiplier_bps)
}

#[cfg(test)]
mod operation_fee_tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn flat_fees_distinguish_missing_and_zero_and_merge_each_field() {
        let base: ModelPriceOverride = serde_json::from_value(json!({
            "multiplierBps": 10000, "searchCallUsd":"0.1200000001", "realtimeSessionUsd":"2"
        }))
        .unwrap();
        let custom: ModelPriceOverride = serde_json::from_value(json!({
            "multiplierBps": 5000, "realtimeSessionUsd":"0"
        }))
        .unwrap();
        assert!(custom.operation_cost("search").is_none());
        let merged = merge_model_price_override(Some(base.clone()), Some(&custom)).unwrap();
        assert!(merged.validate().is_ok());
        assert!(merged.has_base_price());
        assert_eq!(
            merged
                .operation_cost("search")
                .unwrap()
                .total()
                .amount()
                .canonical(),
            "0.0600000001"
        );
        assert_eq!(
            merged
                .operation_cost("realtime")
                .unwrap()
                .total()
                .amount()
                .canonical(),
            "0"
        );
        assert!(!merged.bands.contains_key("standard"));
        assert!(
            merge_model_price_override(Some(base), Some(&ModelPriceOverride::deleted())).is_none()
        );
        let wire = serde_json::to_value(&custom).unwrap();
        assert_eq!(wire.get("realtimeSessionUsd"), Some(&json!("0")));
        assert!(wire.get("searchCallUsd").is_none());
    }

    #[test]
    fn flat_fees_reject_invalid_precision_overflow_or_deleted_entries() {
        for invalid in [json!("-1"), json!(1), json!("0.00000000001"), json!("NaN")] {
            assert!(
                serde_json::from_value::<ModelPriceOverride>(json!({
                    "multiplierBps":10000, "searchCallUsd":invalid
                }))
                .is_err()
            );
        }
        for value in [
            json!({"multiplierBps":1000000, "searchCallUsd":"9999999999.9999999999"}),
            json!({"deleted":true, "multiplierBps":10000,"searchCallUsd":"0"}),
        ] {
            assert!(
                serde_json::from_value::<ModelPriceOverride>(value)
                    .unwrap()
                    .validate()
                    .is_err()
            );
        }
    }
}
