//! Exact Claude token pricing (input, output, cache read, and 5-minute cache write).

use std::collections::BTreeMap;

use ovload_admin::model::pricing::ProviderPricingCatalog;
use ovload_core::metering::{
    CalculatedCostBreakdown, Decimal, ModelPriceOverride, TokenPrice, TokenPriceOverride, Usage,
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

const CLAUDE_PRICING_RULES: &[(&[&str], BuiltinClaudeRates)] = &[
    (
        &[
            "claude-opus-4-6",
            "claude-opus-4-5",
            "claude-opus-4-5-20251101",
            "claude-opus-5-5",
        ],
        CLAUDE_OPUS_45_RATES,
    ),
    (
        &[
            "claude-opus-4-1",
            "claude-opus-4-1-20250805",
            "claude-opus-4-20250514",
            "claude-opus-4-0",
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
            "claude-sonnet-5-5",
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
        || lower.starts_with("claude-opus-5")
    {
        Some(CLAUDE_OPUS_45_RATES)
    } else if lower.starts_with("claude-opus-4") {
        Some(CLAUDE_OPUS_4_RATES)
    } else if lower.starts_with("claude-sonnet-") || lower.starts_with("claude-3-7-sonnet") {
        Some(CLAUDE_SONNET_4_RATES)
    } else if lower.starts_with("claude-haiku-4") {
        Some(CLAUDE_HAIKU_45_RATES)
    } else if lower.starts_with("claude-3-5-haiku") {
        Some(CLAUDE_HAIKU_35_RATES)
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

fn build_band(rates: BuiltinClaudeRates, num: u128, den: u128) -> Option<TokenPriceOverride> {
    let scale = |ticks: u128| -> Option<TokenPrice> {
        ticks_to_token_price(ticks.checked_mul(num)?.checked_div(den)?)
    };
    Some(TokenPriceOverride {
        input: scale(rates.input_ticks)?,
        output: scale(rates.output_ticks)?,
        cache_read: scale(rates.cache_read_ticks)?,
        cache_write: scale(rates.cache_write_ticks)?,
    })
}

fn builtin_model_override(rates: BuiltinClaudeRates) -> Option<ModelPriceOverride> {
    let mut bands = BTreeMap::new();
    bands.insert("standard".to_owned(), build_band(rates, 1, 1)?);
    bands.insert("flex".to_owned(), build_band(rates, 1, 2)?);
    bands.insert("fast".to_owned(), build_band(rates, 2, 1)?);
    Some(ModelPriceOverride {
        search_call_usd: None,
        realtime_session_usd: None,
        deleted: false,
        multiplier_bps: 10_000,
        bands,
    })
}

pub(crate) fn pricing_catalog() -> ProviderPricingCatalog {
    CLAUDE_PRICING_RULES
        .iter()
        .flat_map(|(models, rates)| {
            models.iter().filter_map(|model| {
                Some(((*model).to_owned(), builtin_model_override(*rates)?))
            })
        })
        .collect()
}

pub(crate) fn evaluate(
    model: &str,
    usage: &Usage,
    service_tier: Option<&str>,
    pricing: Option<&ModelPriceOverride>,
) -> Option<CalculatedCostBreakdown> {
    let (band, tier) = match service_tier.map(str::trim) {
        None | Some("default" | "auto" | "standard") => ("standard", "default"),
        Some("flex" | "batch") => ("flex", "flex"),
        Some("priority" | "fast") => ("fast", "priority"),
        Some(_) => return None,
    };
    let base = builtin_rates(model).and_then(builtin_model_override);
    let resolved = merge_model_price_override(base, pricing)?;
    evaluate_token_price_override(usage, band, tier, &resolved)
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
        assert_eq!(prio_cost.total_amount().amount().canonical(), "0.00999");
        assert_eq!(prio_cost.multiplier_percent(), 200);
    }

    #[test]
    fn partial_override_inherits_builtin_bands() {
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
        let flex = evaluate("claude-sonnet-4-6", &sample_usage(), Some("batch"), Some(&partial))
            .expect("batch tier inherits builtin flex band");
        assert_eq!(flex.custom_multiplier_bps(), 12_000);
        assert_eq!(flex.service_tier(), Some("flex"));
    }

    #[test]
    fn deleted_override_disables_billing() {
        let deleted = ModelPriceOverride::deleted();
        assert!(evaluate("claude-opus-4-6", &sample_usage(), None, Some(&deleted)).is_none());
    }
}
