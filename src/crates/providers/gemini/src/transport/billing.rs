//! Gemini `usageMetadata` 高精度十位小数美元定点数计费推导（零 `f64`、严禁重复计费 `thoughtsTokenCount`）

use std::collections::BTreeMap;

use ovload_admin::model::pricing::ProviderPricingCatalog;
use ovload_core::metering::{
    CalculatedCostBreakdown, Decimal, ModelPriceOverride, TokenPrice, TokenPriceOverride, Usage,
    evaluate_token_price_override, merge_model_price_override,
};
use ovload_protocol::gemini::GeminiUsageMetadata;

use crate::transport::catalog::split_thinking_effort_suffix;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct BuiltinGeminiRates {
    input_ticks: u128,
    output_ticks: u128,
    cache_read_ticks: u128,
}

// Built-in per-token ticks (1 USD / 1M tokens = 10_000 ticks/token; 1 tick = 1e-10 USD).
const GEMINI_25_PRO_RATES: BuiltinGeminiRates = BuiltinGeminiRates {
    input_ticks: 12_500,
    output_ticks: 100_000,
    cache_read_ticks: 3_125,
};
const GEMINI_25_FLASH_RATES: BuiltinGeminiRates = BuiltinGeminiRates {
    input_ticks: 3_000,
    output_ticks: 25_000,
    cache_read_ticks: 750,
};
const GEMINI_25_FLASH_LITE_RATES: BuiltinGeminiRates = BuiltinGeminiRates {
    input_ticks: 1_000,
    output_ticks: 4_000,
    cache_read_ticks: 250,
};
const GEMINI_PRO_NEXT_RATES: BuiltinGeminiRates = BuiltinGeminiRates {
    input_ticks: 20_000,
    output_ticks: 120_000,
    cache_read_ticks: 5_000,
};
const GEMINI_FLASH_NEXT_RATES: BuiltinGeminiRates = BuiltinGeminiRates {
    input_ticks: 5_000,
    output_ticks: 30_000,
    cache_read_ticks: 1_250,
};
const GEMINI_FLASH_LITE_NEXT_RATES: BuiltinGeminiRates = BuiltinGeminiRates {
    input_ticks: 1_500,
    output_ticks: 6_000,
    cache_read_ticks: 375,
};
const ANTIGRAVITY_CLAUDE_OPUS_RATES: BuiltinGeminiRates = BuiltinGeminiRates {
    input_ticks: 50_000,
    output_ticks: 250_000,
    cache_read_ticks: 5_000,
};
const ANTIGRAVITY_CLAUDE_SONNET_RATES: BuiltinGeminiRates = BuiltinGeminiRates {
    input_ticks: 30_000,
    output_ticks: 150_000,
    cache_read_ticks: 3_000,
};
const ANTIGRAVITY_GPT_OSS_RATES: BuiltinGeminiRates = BuiltinGeminiRates {
    input_ticks: 2_000,
    output_ticks: 8_000,
    cache_read_ticks: 500,
};

const GEMINI_PRICING_RULES: &[(&[&str], BuiltinGeminiRates)] = &[
    (&["gemini-2.5-pro"], GEMINI_25_PRO_RATES),
    (
        &[
            "gemini-2.5-flash",
            "gemini-2.5-flash-image",
            "gemini-2.5-flash-thinking",
        ],
        GEMINI_25_FLASH_RATES,
    ),
    (&["gemini-2.5-flash-lite"], GEMINI_25_FLASH_LITE_RATES),
    (
        &[
            "gemini-3-pro-preview",
            "gemini-3-pro",
            "gemini-3.1-pro-preview",
            "gemini-4-neon",
            "gemini-4-carbon",
            "gemini-helium",
            "gemini-pro-orchestrator",
            "gemini-pro-orchestrator-neon",
        ],
        GEMINI_PRO_NEXT_RATES,
    ),
    (
        &[
            "gemini-3-flash",
            "gemini-3.1-flash-image",
            "gemini-3.1-flash-image-preview",
            "gemini-3.8-flash",
            "gemini-3.8-flash-tiered",
            "gemini-4-argon",
            "gemini-4-hydrogen",
            "gemini-4-hydrogen-sonar",
        ],
        GEMINI_FLASH_NEXT_RATES,
    ),
    (
        &["gemini-3.1-flash-lite", "gemini-3.5-flash-lite"],
        GEMINI_FLASH_LITE_NEXT_RATES,
    ),
    (
        &[
            "claude-opus-4-6-thinking",
            "claude-opus-4-6",
            "claude-opus-4-5",
            "claude-opus-5-5",
        ],
        ANTIGRAVITY_CLAUDE_OPUS_RATES,
    ),
    (
        &[
            "claude-sonnet-4-5",
            "claude-sonnet-4-5-thinking",
            "claude-sonnet-4-6",
            "claude-sonnet-5-5",
        ],
        ANTIGRAVITY_CLAUDE_SONNET_RATES,
    ),
    (&["gpt-oss-120b"], ANTIGRAVITY_GPT_OSS_RATES),
];

fn builtin_rates(model: &str) -> Option<BuiltinGeminiRates> {
    let normalized = model.trim().to_ascii_lowercase();
    let (base, _) = split_thinking_effort_suffix(&normalized);
    if let Some((_, rates)) = GEMINI_PRICING_RULES
        .iter()
        .find(|(models, _)| models.contains(&base) || models.contains(&normalized.as_str()))
    {
        return Some(*rates);
    }
    if base.starts_with("gemini-2.5-flash-lite") {
        Some(GEMINI_25_FLASH_LITE_RATES)
    } else if base.starts_with("gemini-2.5-flash") {
        Some(GEMINI_25_FLASH_RATES)
    } else if base.starts_with("gemini-2.5-pro") {
        Some(GEMINI_25_PRO_RATES)
    } else if base.starts_with("gemini-3") && base.contains("flash-lite") {
        Some(GEMINI_FLASH_LITE_NEXT_RATES)
    } else if (base.starts_with("gemini-3") || base.starts_with("gemini-4"))
        && (base.contains("flash") || base.contains("argon") || base.contains("hydrogen"))
    {
        Some(GEMINI_FLASH_NEXT_RATES)
    } else if [
        "gemini-3",
        "gemini-4",
        "gemini-helium-",
        "gemini-pro-orchestrator-",
    ]
    .into_iter()
    .any(|prefix| base.starts_with(prefix))
    {
        Some(GEMINI_PRO_NEXT_RATES)
    } else if base.starts_with("claude-opus") {
        Some(ANTIGRAVITY_CLAUDE_OPUS_RATES)
    } else if base.starts_with("claude-sonnet") {
        Some(ANTIGRAVITY_CLAUDE_SONNET_RATES)
    } else if base.starts_with("gpt-oss") {
        Some(ANTIGRAVITY_GPT_OSS_RATES)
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

fn token_prices(rates: BuiltinGeminiRates) -> Option<TokenPriceOverride> {
    Some(TokenPriceOverride {
        input: ticks_to_token_price(rates.input_ticks)?,
        output: ticks_to_token_price(rates.output_ticks)?,
        cache_read: ticks_to_token_price(rates.cache_read_ticks)?,
        cache_write: ticks_to_token_price(rates.input_ticks)?,
    })
}

fn builtin_model_override(model: &str, rates: BuiltinGeminiRates) -> Option<ModelPriceOverride> {
    let normalized = model.trim().to_ascii_lowercase();
    let (base, _) = split_thinking_effort_suffix(&normalized);
    let output_ticks = match base {
        "gemini-2.5-flash-image" => 300_000,
        "gemini-3.1-flash-image" | "gemini-3.1-flash-image-preview" => 600_000,
        _ => rates.output_ticks,
    };
    Some(ModelPriceOverride {
        search_call_usd: None,
        realtime_session_usd: None,
        deleted: false,
        multiplier_bps: 10_000,
        bands: BTreeMap::from([(
            "standard".into(),
            token_prices(BuiltinGeminiRates {
                output_ticks,
                ..rates
            })?,
        )]),
    })
}

/// Built-in Gemini & Antigravity pricing catalog exposed to the admin pricing table.
#[must_use]
pub fn pricing_catalog() -> ProviderPricingCatalog {
    GEMINI_PRICING_RULES
        .iter()
        .flat_map(|(models, rates)| {
            models.iter().filter_map(|model| {
                Some(((*model).to_owned(), builtin_model_override(model, *rates)?))
            })
        })
        .collect()
}

/// 推导出的互不重叠（disjoint）可计费 Token 桶
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct DisjointGeminiTokenBuckets {
    pub uncached_input_tokens: u64,
    pub cached_input_tokens: u64,
    pub visible_output_tokens: u64,
    pub thought_output_tokens: u64,
}

/// 从 Gemini 原生 `usageMetadata` 严格推导互不重叠的可计费分量；若计数矛盾返回 `None`
#[must_use]
pub fn derive_disjoint_buckets(usage: &GeminiUsageMetadata) -> Option<DisjointGeminiTokenBuckets> {
    let prompt = usage.prompt_token_count?;
    let cached = usage.cached_content_token_count.unwrap_or(0);
    if cached > prompt {
        return None;
    }
    let uncached_input_tokens = prompt - cached;
    let thoughts = usage.thoughts_token_count.unwrap_or(0);
    let candidates = usage.candidates_token_count.unwrap_or(0);
    let visible_output_tokens = match usage.total_token_count {
        Some(total) if prompt.saturating_add(candidates) == total && candidates >= thoughts => {
            candidates - thoughts
        }
        _ => candidates,
    };

    Some(DisjointGeminiTokenBuckets {
        uncached_input_tokens,
        cached_input_tokens: cached,
        visible_output_tokens,
        thought_output_tokens: thoughts,
    })
}

/// 使用 `ovload_core::metering::Decimal` 执行精确十位小数美元结算（每百万 Token 单价，半偶舍入）
#[must_use]
pub fn compute_checked_usd_cost(
    buckets: DisjointGeminiTokenBuckets,
    input_per_million: Decimal,
    cached_per_million: Decimal,
    output_per_million: Decimal,
    thought_per_million: Decimal,
) -> Option<Decimal> {
    const MILLION: u128 = 1_000_000;
    let term = |tokens: u64, rate: Decimal| -> Option<Decimal> {
        let numerator = u128::from(tokens).checked_mul(rate.scaled())?;
        let quotient = numerator / MILLION;
        let remainder = numerator % MILLION;
        let rounded = match (remainder * 2).cmp(&MILLION) {
            std::cmp::Ordering::Greater => quotient.checked_add(1)?,
            std::cmp::Ordering::Equal if quotient % 2 == 1 => quotient.checked_add(1)?,
            _ => quotient,
        };
        Decimal::from_scaled(rounded).ok()
    };
    let c1 = term(buckets.uncached_input_tokens, input_per_million)?;
    let c2 = term(buckets.cached_input_tokens, cached_per_million)?;
    let c3 = term(buckets.visible_output_tokens, output_per_million)?;
    let c4 = term(buckets.thought_output_tokens, thought_per_million)?;
    c1.checked_add(c2)?.checked_add(c3)?.checked_add(c4)
}

/// Normalize Gemini native `usageMetadata` into canonical gateway `Usage`.
#[must_use]
pub fn usage_from_metadata(metadata: &GeminiUsageMetadata) -> Usage {
    let buckets = derive_disjoint_buckets(metadata);
    let input_tokens = metadata.prompt_token_count;
    let cached_input_tokens = Some(metadata.cached_content_token_count.unwrap_or(0));
    let reasoning_output_tokens = metadata.thoughts_token_count;
    let output_tokens = buckets
        .map(|b| {
            b.visible_output_tokens
                .saturating_add(b.thought_output_tokens)
        })
        .or(metadata.candidates_token_count);
    let total_tokens = metadata.total_token_count.or_else(|| {
        input_tokens
            .zip(output_tokens)
            .map(|(i, o)| i.saturating_add(o))
    });
    Usage {
        input_tokens,
        output_tokens,
        cached_input_tokens,
        cache_write_input_tokens: Some(0),
        reasoning_output_tokens,
        image_input_tokens: Some(0),
        image_output_tokens: Some(0),
        total_tokens,
    }
}

/// Evaluate exact USD cost breakdown using an explicit override merged over the built-in catalog.
#[must_use]
pub fn billing_breakdown_with_override(
    model: &str,
    usage: &Usage,
    service_tier: Option<&str>,
    pricing: Option<&ModelPriceOverride>,
) -> Option<CalculatedCostBreakdown> {
    let tier = match service_tier.map(str::trim) {
        None | Some("default" | "standard") => "default",
        Some("flex") => "flex",
        Some("priority" | "fast") => "priority",
        Some("image") => "image",
        Some(_) => return None,
    };
    let base = builtin_rates(model).and_then(|rates| builtin_model_override(model, rates));
    let resolved = merge_model_price_override(base, pricing)?;
    evaluate_token_price_override(usage, tier, &resolved)
}

/// Evaluate exact USD cost breakdown using only the built-in Gemini catalog.
#[must_use]
pub fn billing_breakdown(
    model: &str,
    usage: &Usage,
    service_tier: Option<&str>,
) -> Option<CalculatedCostBreakdown> {
    billing_breakdown_with_override(model, usage, service_tier, None)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sample_usage() -> Usage {
        Usage {
            input_tokens: Some(1_000),
            output_tokens: Some(200),
            cached_input_tokens: Some(200),
            cache_write_input_tokens: Some(0),
            reasoning_output_tokens: None,
            image_input_tokens: Some(0),
            image_output_tokens: Some(0),
            total_tokens: Some(1_200),
        }
    }

    #[test]
    fn advertised_variant_prices_match_their_existing_billing_rules() {
        let catalog = pricing_catalog();
        for (alias, base) in [
            ("gemini-4-hydrogen-sonar", "gemini-4-hydrogen"),
            ("gemini-3.8-flash-tiered", "gemini-3.8-flash"),
            ("gemini-2.5-flash-thinking", "gemini-2.5-flash"),
        ] {
            assert_eq!(catalog.get(alias).unwrap(), &catalog[base]);
        }
        assert!(!catalog.contains_key("unpriced-preview"));
    }

    #[test]
    fn strips_thinking_effort_suffix_for_builtin_pricing() {
        let base = billing_breakdown("claude-opus-5-5", &sample_usage(), None).unwrap();
        let suffixed = billing_breakdown("claude-opus-5-5-high", &sample_usage(), None).unwrap();
        assert_eq!(base.total_amount(), suffixed.total_amount());
    }

    #[test]
    fn helium_and_pro_orchestrator_use_next_pro_rates() {
        for model in [
            "gemini-helium-high",
            "gemini-helium-preview",
            "gemini-pro-orchestrator",
            "gemini-pro-orchestrator-neon",
            "gemini-pro-orchestrator-preview",
        ] {
            assert_eq!(builtin_rates(model), Some(GEMINI_PRO_NEXT_RATES), "{model}");
        }
        for model in ["gemini-heliumx", "gemini-pro-orchestratorfoo"] {
            assert_eq!(builtin_rates(model), None, "{model}");
        }
    }

    #[test]
    fn gemini_flash_standard_and_priority_pricing() {
        let std_cost = billing_breakdown("gemini-2.5-flash", &sample_usage(), None).unwrap();
        // uncached=800*$0.30/M=$0.00024, cached=200*$0.075/M=$0.000015, output=200*$2.50/M=$0.0005
        // total = $0.000755
        assert_eq!(std_cost.total_amount().amount().canonical(), "0.000755");
        let fast_cost =
            billing_breakdown("gemini-2.5-flash", &sample_usage(), Some("priority")).unwrap();
        assert_eq!(fast_cost.total_amount().amount().canonical(), "0.000755");
        assert_eq!(fast_cost.multiplier_percent(), 100);
    }

    #[test]
    fn image_catalog_bills_all_output_at_the_standard_rate() {
        let catalog = pricing_catalog();
        let mut usage = sample_usage();
        usage.image_output_tokens = Some(150);
        for (model, expected_output) in [
            ("gemini-3.1-flash-image", "0.012"),
            ("gemini-3.1-flash-image-preview", "0.012"),
            ("gemini-2.5-flash-image", "0.006"),
        ] {
            assert_eq!(
                catalog[model]
                    .bands
                    .keys()
                    .map(String::as_str)
                    .collect::<Vec<_>>(),
                ["standard"]
            );
            let cost = billing_breakdown(model, &usage, Some("image")).unwrap();
            assert_eq!(cost.output_amount().amount().canonical(), expected_output);
            let mut unclassified = usage.clone();
            unclassified.image_output_tokens = None;
            unclassified.reasoning_output_tokens = Some(50);
            let cost = billing_breakdown(model, &unclassified, Some("image")).unwrap();
            assert_eq!(cost.output_amount().amount().canonical(), expected_output);
        }
    }

    #[test]
    fn standard_override_applies_to_priority() {
        let mut bands = BTreeMap::new();
        bands.insert(
            "standard".to_owned(),
            TokenPriceOverride {
                input: "0.5".to_owned().try_into().unwrap(),
                output: "3".to_owned().try_into().unwrap(),
                cache_read: "0.1".to_owned().try_into().unwrap(),
                cache_write: "0.5".to_owned().try_into().unwrap(),
            },
        );
        let partial = ModelPriceOverride {
            search_call_usd: None,
            realtime_session_usd: None,
            deleted: false,
            multiplier_bps: 10_000,
            bands,
        };
        let fast = billing_breakdown_with_override(
            "gemini-2.5-flash",
            &sample_usage(),
            Some("fast"),
            Some(&partial),
        )
        .expect("priority tier uses the standard override");
        assert_eq!(fast.service_tier(), Some("priority"));
    }
}
