//! Exact Claude token pricing (input, output, cache reads, and cache writes by TTL).

use std::collections::BTreeMap;

use ovload_admin::model::pricing::ProviderPricingCatalog;
use ovload_core::metering::{
    CalculatedCostAmounts, CalculatedCostBreakdown, CalculatedCostRates, Decimal, ModelPriceOverride, Money, TokenPrice, TokenPriceOverride, Usage,
    evaluate_token_price_override, merge_model_price_override,
};

#[derive(Clone, Copy)]
struct BuiltinClaudeRates {
    input_ticks: u128,
    output_ticks: u128,
    cache_read_ticks: u128,
    cache_write_ticks: u128,
}

// Per-token ticks (1 USD / 1M tokens = 10_000 ticks/token; 1 tick = 1e-10 USD).
const CLAUDE_OPUS_45_RATES: BuiltinClaudeRates = BuiltinClaudeRates {
    input_ticks: 50_000,
    output_ticks: 250_000,
    cache_read_ticks: 5_000,
    cache_write_ticks: 62_500,
};
const CLAUDE_OPUS_4_RATES: BuiltinClaudeRates = BuiltinClaudeRates {
    input_ticks: 150_000,
    output_ticks: 750_000,
    cache_read_ticks: 15_000,
    cache_write_ticks: 187_500,
};
const CLAUDE_SONNET_4_RATES: BuiltinClaudeRates = BuiltinClaudeRates {
    input_ticks: 30_000,
    output_ticks: 150_000,
    cache_read_ticks: 3_000,
    cache_write_ticks: 37_500,
};
const CLAUDE_HAIKU_45_RATES: BuiltinClaudeRates = BuiltinClaudeRates {
    input_ticks: 10_000,
    output_ticks: 50_000,
    cache_read_ticks: 1_000,
    cache_write_ticks: 12_500,
};
const CLAUDE_HAIKU_35_RATES: BuiltinClaudeRates = BuiltinClaudeRates {
    input_ticks: 8_000,
    output_ticks: 40_000,
    cache_read_ticks: 800,
    cache_write_ticks: 10_000,
};

const CLAUDE_SONNET_4_LONG_RATES: BuiltinClaudeRates = BuiltinClaudeRates {
    input_ticks: 60_000,
    output_ticks: 225_000,
    cache_read_ticks: 6_000,
    cache_write_ticks: 75_000,
};
const CLAUDE_HAIKU_3_RATES: BuiltinClaudeRates = BuiltinClaudeRates {
    input_ticks: 2_500,
    output_ticks: 12_500,
    cache_read_ticks: 250,
    cache_write_ticks: 3_125,
};

const CLAUDE_PRICING_RULES: &[(&[&str], BuiltinClaudeRates)] = &[
    (
        &[
            "claude-opus-4-6",
            "claude-opus-4-5",
            "claude-opus-4-5-20251101",
        ],
        CLAUDE_OPUS_45_RATES,
    ),
    (
        &[
            "claude-opus-4-1",
            "claude-opus-4-1-20250805",
            "claude-opus-4-20250514",
            "claude-opus-4-0",
            "claude-3-opus-20240229",
            "claude-3-opus-latest",
        ],
        CLAUDE_OPUS_4_RATES,
    ),
    (
        &[
            "claude-sonnet-4-6",
            "claude-sonnet-4-5",
            "claude-sonnet-4-5-20250929",
            "claude-sonnet-4-20250514",
            "claude-sonnet-4-0",
            "claude-3-5-sonnet-20240620",
            "claude-3-5-sonnet-20241022",
            "claude-3-5-sonnet-latest",
            "claude-3-sonnet-20240229",
            "claude-3-7-sonnet-20250219",
        ],
        CLAUDE_SONNET_4_RATES,
    ),
    (
        &["claude-haiku-4-5", "claude-haiku-4-5-20251001"],
        CLAUDE_HAIKU_45_RATES,
    ),
    (
        &["claude-3-5-haiku-20241022", "claude-3-5-haiku-latest"],
        CLAUDE_HAIKU_35_RATES,
    ),
    (&["claude-3-haiku-20240307"], CLAUDE_HAIKU_3_RATES),
];

fn builtin_rates(model: &str) -> Option<BuiltinClaudeRates> {
    let lower = model.trim().to_ascii_lowercase();
    if let Some((_, rates)) = CLAUDE_PRICING_RULES
        .iter()
        .find(|(models, _)| models.contains(&lower.as_str()))
    {
        return Some(*rates);
    }
    if lower.starts_with("claude-opus-4-5")
        || lower.starts_with("claude-opus-4-6")
    {
        Some(CLAUDE_OPUS_45_RATES)
    } else if lower.starts_with("claude-opus-4") || lower.starts_with("claude-3-opus-") {
        Some(CLAUDE_OPUS_4_RATES)
    } else if lower.starts_with("claude-sonnet-4") || lower.starts_with("claude-3-7-sonnet")
        || lower.starts_with("claude-3-5-sonnet-") || lower.starts_with("claude-3-sonnet-")
    {
        Some(CLAUDE_SONNET_4_RATES)
    } else if lower.starts_with("claude-haiku-4") {
        Some(CLAUDE_HAIKU_45_RATES)
    } else if lower.starts_with("claude-3-5-haiku") {
        Some(CLAUDE_HAIKU_35_RATES)
    } else if lower.starts_with("claude-3-haiku-") {
        Some(CLAUDE_HAIKU_3_RATES)
    } else {
        None
    }
}

fn ticks_to_token_price(ticks: u128) -> Option<TokenPrice> {
    Decimal::from_scaled(ticks.checked_mul(1_000_000)?)
        .ok()?
        .canonical()
        .try_into()
        .ok()
}

fn token_prices(rates: BuiltinClaudeRates) -> Option<TokenPriceOverride> {
    Some(TokenPriceOverride {
        input: ticks_to_token_price(rates.input_ticks)?,
        output: ticks_to_token_price(rates.output_ticks)?,
        cache_read: ticks_to_token_price(rates.cache_read_ticks)?,
        cache_write: ticks_to_token_price(rates.cache_write_ticks)?,
    })
}

fn builtin_model_override(rates: BuiltinClaudeRates) -> Option<ModelPriceOverride> {
    Some(ModelPriceOverride {
        search_call_usd: None,
        realtime_session_usd: None,
        deleted: false,
        multiplier_bps: 10_000,
        bands: BTreeMap::from([("standard".into(), token_prices(rates)?)]),
    })
}

pub(crate) fn pricing_catalog() -> ProviderPricingCatalog {
    CLAUDE_PRICING_RULES
        .iter()
        .flat_map(|(models, rates)| {
            models
                .iter()
                .filter_map(|model| Some(((*model).to_owned(), builtin_model_override(*rates)?)))
        })
        .collect()
}

pub(crate) fn evaluate(
    model: &str,
    usage: &Usage,
    service_tier: Option<&str>,
    pricing: Option<&ModelPriceOverride>,
) -> Option<CalculatedCostBreakdown> {
    evaluate_with_cache_ttl(model, usage, service_tier, pricing, 0)
}

pub(crate) fn evaluate_with_cache_ttl(
    model: &str,
    usage: &Usage,
    service_tier: Option<&str>,
    pricing: Option<&ModelPriceOverride>,
    hourly_tokens: u64,
) -> Option<CalculatedCostBreakdown> {
    let tier = match service_tier.map(str::trim) {
        None | Some("default" | "auto" | "standard") => "default",
        Some("flex" | "batch") => "flex",
        Some("priority" | "fast") => "priority",
        Some(_) => return None,
    };
    let model = model.trim().to_ascii_lowercase();
    let builtin = builtin_rates(&model).and_then(builtin_model_override);
    let builtin_standard = builtin.as_ref().and_then(|price| price.bands.get("standard"));
    let standard = pricing.and_then(|price| price.bands.get("standard"));
    let long_context = usage.input_tokens? > 200_000
        && (model == "claude-sonnet-4" || model == "claude-sonnet-4-0"
            || model.starts_with("claude-sonnet-4-2025") || model.starts_with("claude-sonnet-4-5"))
        && standard.is_none_or(|standard| builtin_standard == Some(standard));
    // Routed pricing can contain the built-in band even without a custom rate.
    let custom_cache_write = standard.is_some_and(|standard| {
        builtin_standard.is_none_or(|builtin| builtin.cache_write != standard.cache_write)
    });
    let mut resolved = merge_model_price_override(builtin, pricing)?;
    if long_context {
        resolved.bands.insert("standard".into(), token_prices(CLAUDE_SONNET_4_LONG_RATES)?);
    }
    let written = usage.cache_write_input_tokens.unwrap_or_default();
    let short_write_tokens = written.checked_sub(hourly_tokens)?;
    if hourly_tokens == 0 || custom_cache_write {
        return Some(
            evaluate_token_price_override(usage, tier, &resolved)?
                .with_long_context_billing(long_context),
        );
    }

    // The 1-hour rate is 2x input, rather than the default 1.25x write rate.
    let multiplier = std::mem::replace(&mut resolved.multiplier_bps, 10_000);
    let cost = evaluate_token_price_override(usage, tier, &resolved)?;
    let rates = resolved.bands.get("standard")?;
    let hourly_ticks = rates.input.ticks_per_token().checked_mul(2)?;
    let write_ticks = u128::from(short_write_tokens)
        .checked_mul(rates.cache_write.ticks_per_token())?
        .checked_add(u128::from(hourly_tokens).checked_mul(hourly_ticks)?)?;
    let total = cost.total_amount().amount().scaled()
        .checked_sub(cost.cache_write_amount().amount().scaled())?.checked_add(write_ticks)?;
    let money = |ticks| Some(Money::new(Decimal::from_scaled(ticks).ok()?, cost.total_amount().currency()));
    let average_write_rate = write_ticks.checked_mul(1_000_000)?.checked_div(u128::from(written))?;
    CalculatedCostBreakdown::new(
        CalculatedCostAmounts::new(cost.input_amount(), cost.output_amount(), cost.cache_read_amount(),
            money(write_ticks)?, money(total)?, money(total)?),
        CalculatedCostRates::new(cost.input_price_per_million(), cost.output_price_per_million(),
            cost.cache_read_price_per_million(), money(average_write_rate)?),
        Some(tier.to_owned()), 100,
    ).with_long_context_billing(long_context).with_custom_multiplier(multiplier)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sample_usage() -> Usage {
        Usage {
            input_tokens: Some(1_000),
            output_tokens: Some(200),
            cached_input_tokens: Some(400),
            cache_write_input_tokens: Some(100),
            reasoning_output_tokens: None,
            image_input_tokens: Some(0),
            image_output_tokens: Some(0),
            total_tokens: Some(1_200),
        }
    }

    #[test]
    fn builtin_sonnet_standard_and_priority_tiers() {
        let std_cost = evaluate("claude-sonnet-4-6", &sample_usage(), None, None)
            .expect("sonnet standard pricing");
        // uncached=500 * $3/M = $0.0015, output=200 * $15/M = $0.003,
        // cache_read=400 * $0.3/M = $0.00012, cache_write=100 * $3.75/M = $0.000375
        // total = $0.004995
        assert_eq!(std_cost.total_amount().amount().canonical(), "0.004995");
        assert_eq!(std_cost.multiplier_percent(), 100);

        let prio_cost = evaluate("claude-sonnet-4-6", &sample_usage(), Some("priority"), None)
            .expect("sonnet priority pricing");
        assert_eq!(prio_cost.total_amount().amount().canonical(), "0.004995");
        assert_eq!(prio_cost.multiplier_percent(), 100);
    }

    #[test]
    fn standard_override_applies_to_batch() {
        let mut bands = BTreeMap::new();
        bands.insert(
            "standard".to_owned(),
            TokenPriceOverride {
                input: "4".to_owned().try_into().unwrap(),
                output: "20".to_owned().try_into().unwrap(),
                cache_read: "0.4".to_owned().try_into().unwrap(),
                cache_write: "5".to_owned().try_into().unwrap(),
            },
        );
        let partial = ModelPriceOverride {
            search_call_usd: None,
            realtime_session_usd: None,
            deleted: false,
            multiplier_bps: 12_000,
            bands,
        };
        let flex = evaluate(
            "claude-sonnet-4-6",
            &sample_usage(),
            Some("batch"),
            Some(&partial),
        )
        .expect("batch tier uses the standard override");
        assert_eq!(flex.custom_multiplier_bps(), 12_000);
        assert_eq!(flex.service_tier(), Some("flex"));
        assert_eq!(flex.output_amount().amount().canonical(), "0.0048");
    }

    #[test]
    fn routed_builtin_price_uses_long_context_rates() {
        let model = "claude-sonnet-4-5-20250929";
        let usage = Usage {
            input_tokens: Some(210_000),
            output_tokens: Some(0),
            total_tokens: Some(210_000),
            cached_input_tokens: Some(0),
            cache_write_input_tokens: Some(0),
            ..sample_usage()
        };
        let builtin = pricing_catalog().remove(model).unwrap();
        let routed = merge_model_price_override(Some(builtin), None).unwrap();
        let cost = evaluate(model, &usage, None, Some(&routed)).unwrap();
        assert!(cost.long_context_billing_applied());
        assert_eq!(cost.total_amount().amount().canonical(), "1.26");

        let mut custom = routed;
        custom.multiplier_bps = 12_000;
        let cost = evaluate(model, &usage, None, Some(&custom)).unwrap();
        assert_eq!(cost.custom_multiplier_bps(), 12_000);
        assert!(cost.long_context_billing_applied());

        custom.bands.get_mut("standard").unwrap().input = "4".to_owned().try_into().unwrap();
        let cost = evaluate(model, &usage, None, Some(&custom)).unwrap();
        assert!(!cost.long_context_billing_applied());
        assert_eq!(cost.total_amount().amount().canonical(), "1.008");
    }

    #[test]
    fn custom_cache_write_rate_applies_to_hourly_writes() {
        let model = "claude-sonnet-4-5";
        let usage = Usage {
            input_tokens: Some(100_000),
            output_tokens: Some(0),
            total_tokens: Some(100_000),
            cached_input_tokens: Some(0),
            cache_write_input_tokens: Some(100_000),
            ..sample_usage()
        };
        let mut price = pricing_catalog().remove(model).unwrap();
        let builtin = evaluate_with_cache_ttl(model, &usage, None, Some(&price), 100_000).unwrap();
        assert_eq!(builtin.cache_write_amount().amount().canonical(), "0.6");

        let standard = price.bands.get_mut("standard").unwrap();
        standard.input = "4".to_owned().try_into().unwrap();
        standard.cache_write = "0".to_owned().try_into().unwrap();
        let custom = evaluate_with_cache_ttl(model, &usage, None, Some(&price), 100_000).unwrap();
        assert_eq!(custom.cache_write_amount().amount().canonical(), "0");
        assert_eq!(custom.total_amount().amount().canonical(), "0");
    }

    #[test]
    fn deleted_override_disables_billing() {
        let deleted = ModelPriceOverride::deleted();
        assert!(evaluate("claude-opus-4-6", &sample_usage(), None, Some(&deleted)).is_none());
    }
}
