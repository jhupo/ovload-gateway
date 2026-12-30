// Modified for Ovload on 2026-10-27: workspace integration.

//! OpenAI 用量解析、模型价格匹配与费用明细计算

use ovload_core::metering::{
    BillingSurchargePolicy, CalculatedCost, CalculatedCostAmounts, CalculatedCostBreakdown, CalculatedCostRates,
    CurrencyCode, Decimal, Money,
};
use ovload_protocol::openai::events::{TokenUsage, retry_after_seconds_from_body};
use reqwest::StatusCode;
use serde_json::Value;

use super::{
    CodexBackendClient, CodexClientError, CodexClientResult, CodexRequestContext,
    client::{
        CodexAuxiliaryResponse, read_capped_response_body, retry_after_seconds, truncate_for_error,
    },
    endpoints::usage_endpoint_url,
    response_meta,
};

const LONG_CONTEXT_THRESHOLD: u64 = 272_000;
const WEB_SEARCH_CALL_TICKS: u128 = 100_000_000;
const WEB_SEARCH_PREVIEW_NON_REASONING_CALL_TICKS: u128 = 250_000_000;
const FILE_SEARCH_CALL_TICKS: u128 = 25_000_000;

/// OpenAI 公开 Token 价格计算所需的单次用量事实
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct OpenAiBillingUsage {
    input_tokens: u64,
    output_tokens: u64,
    cached_input_tokens: u64,
    cache_write_input_tokens: u64,
    image_input_tokens: u64,
    image_output_tokens: u64,
    web_search_calls: u64,
    file_search_calls: u64,
    web_search_pricing: Option<WebSearchPricing>,
}

impl OpenAiBillingUsage {
    /// 构造不含托管工具费用的 Token 用量
    #[must_use]
    pub const fn new(
        input_tokens: u64,
        output_tokens: u64,
        cached_input_tokens: u64,
        cache_write_input_tokens: u64,
    ) -> Self {
        Self {
            input_tokens,
            output_tokens,
            cached_input_tokens,
            cache_write_input_tokens,
            image_input_tokens: 0,
            image_output_tokens: 0,
            web_search_calls: 0,
            file_search_calls: 0,
            web_search_pricing: None,
        }
    }

    pub(crate) const fn with_web_search_calls(
        mut self,
        calls: u64,
        pricing: Option<WebSearchPricing>,
    ) -> Self {
        self.web_search_calls = calls;
        self.web_search_pricing = pricing;
        self
    }

    pub(crate) const fn with_file_search_calls(mut self, calls: u64) -> Self {
        self.file_search_calls = calls;
        self
    }
}

impl From<TokenUsage> for OpenAiBillingUsage {
    fn from(usage: TokenUsage) -> Self {
        Self {
            input_tokens: usage.input_tokens,
            output_tokens: usage.output_tokens,
            cached_input_tokens: usage.cached_input_tokens,
            cache_write_input_tokens: usage.cache_write_input_tokens,
            image_input_tokens: usage.image_input_tokens,
            image_output_tokens: usage.image_output_tokens,
            web_search_calls: 0,
            file_search_calls: 0,
            web_search_pricing: None,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum WebSearchPricing {
    Standard,
    PreviewNonReasoning,
}

impl WebSearchPricing {
    const fn price_per_call_ticks(self) -> u128 {
        match self {
            Self::Standard => WEB_SEARCH_CALL_TICKS,
            Self::PreviewNonReasoning => WEB_SEARCH_PREVIEW_NON_REASONING_CALL_TICKS,
        }
    }
}

#[derive(Clone, Copy)]
struct TokenRates {
    explicit_cache: bool,
    cache_write_ticks: Option<u128>,
    input_ticks: u128,
    output_ticks: u128,
    cache_read_ticks: u128,
}

impl TokenRates {
    /// 参数单位为 USD / 1M Token 的万分之一，数值也恰好等于单 Token 的 USD ticks
    const fn new(input_ticks: u128, output_ticks: u128, cache_read_ticks: u128) -> Self {
        Self {
            input_ticks,
            output_ticks,
            cache_read_ticks,
            explicit_cache: false,
            cache_write_ticks: None,
        }
    }

}

#[derive(Clone, Copy)]
struct ModelPricing {
    standard: TokenRates,
    cache_write_percent: u32,
}

impl ModelPricing {
    const fn new(input: u128, output: u128, cache_read: u128) -> Self {
        Self {
            standard: TokenRates::new(input, output, cache_read),
            cache_write_percent: 0,
        }
    }

    const fn with_cache_write(mut self, percent: u32) -> Self {
        self.cache_write_percent = percent;
        self
    }

}

#[derive(Clone, Copy)]
struct PricingRule {
    model: &'static str,
    pricing: ModelPricing,
}

// 价格来源：https://developers.openai.com/api/docs/pricing
// 只登记已核验的常规价格及服务档位；临时优惠不写入内置价目
// 原有规则于 2026-09-09 核验，GPT-6.1 Sol 于 2026-09-29 核验，其余新增型号见对应条目
// Astra 与 GPT-6.1 Sol 的 Ultrafast 档位于 2026-10-12 对照官方价目表核验
// 已按 https://developers.openai.com/api/docs/deprecations 核验至 2026-09-13，
// 移除已关闭的型号；仅宣布弃用但尚未到关闭日期的型号继续保留
const PRICING_RULES: &[PricingRule] = &[
    PricingRule {
        model: "gpt-6.2-astra",
        pricing: ModelPricing::new(80_000, 400_000, 4_000)
            .with_cache_write(125),
    },
    PricingRule {
        model: "gpt-6.2-sol",
        pricing: ModelPricing::new(20_000, 100_000, 1_000)
            .with_cache_write(125),
    },
    // Astra：https://developers.openai.com/api/docs/models/gpt-6-astra
    // 已于 2026-09-09 对照官方价目表核验
    PricingRule {
        model: "gpt-6-astra",
        pricing: ModelPricing::new(100_000, 500_000, 10_000)
            .with_cache_write(125),
    },
    PricingRule {
        model: "gpt-6.1-sol",
        pricing: ModelPricing::new(20_000, 100_000, 1_000)
            .with_cache_write(125),
    },
    // https://developers.openai.com/api/docs/models/gpt-6.1-terra，核验日期 2026-10-27
    PricingRule {
        model: "gpt-6.1-terra",
        pricing: ModelPricing::new(10_000, 50_000, 500)
            .with_cache_write(125),
    },
    // https://developers.openai.com/api/docs/models/gpt-6-sol，核验日期 2026-09-24
    PricingRule {
        model: "gpt-6-sol",
        pricing: ModelPricing::new(20_000, 100_000, 2_000)
            .with_cache_write(125),
    },
    // https://developers.openai.com/api/docs/models/gpt-6-luna，核验日期 2026-09-24
    PricingRule {
        model: "gpt-6-luna",
        pricing: ModelPricing::new(1_000, 5_000, 100)
            .with_cache_write(125),
    },
    PricingRule {
        model: "gpt-5.6-sol",
        pricing: ModelPricing::new(50_000, 300_000, 5_000)
            .with_cache_write(125),
    },
    PricingRule {
        model: "gpt-5.6-terra",
        pricing: ModelPricing::new(20_000, 120_000, 2_000)
            .with_cache_write(125),
    },
    PricingRule {
        model: "gpt-5.6-luna",
        pricing: ModelPricing::new(2_000, 12_000, 200)
            .with_cache_write(125),
    },
    PricingRule {
        model: "gpt-5.6",
        pricing: ModelPricing::new(50_000, 300_000, 5_000)
            .with_cache_write(125),
    },
    PricingRule {
        model: "gpt-5.5-pro",
        pricing: ModelPricing::new(300_000, 1_800_000, 0),
    },
    PricingRule {
        model: "gpt-5.5",
        pricing: ModelPricing::new(50_000, 300_000, 5_000),
    },
    PricingRule {
        model: "gpt-5.4-mini",
        pricing: ModelPricing::new(7_500, 45_000, 750),
    },
    PricingRule {
        model: "gpt-5.4-nano",
        pricing: ModelPricing::new(2_000, 12_500, 200),
    },
    PricingRule {
        model: "gpt-5.4-pro",
        pricing: ModelPricing::new(300_000, 1_800_000, 0),
    },
    PricingRule {
        model: "gpt-5.4",
        pricing: ModelPricing::new(25_000, 150_000, 2_500),
    },
    PricingRule {
        model: "gpt-5.3-codex",
        pricing: ModelPricing::new(17_500, 140_000, 1_750),
    },
    PricingRule {
        model: "gpt-5.2-pro",
        pricing: ModelPricing::new(210_000, 1_680_000, 0),
    },
    PricingRule {
        model: "gpt-5.2",
        pricing: ModelPricing::new(17_500, 140_000, 1_750),
    },
    PricingRule {
        model: "gpt-5.1",
        pricing: ModelPricing::new(12_500, 100_000, 1_250),
    },
    PricingRule {
        model: "gpt-5-mini",
        pricing: ModelPricing::new(2_500, 20_000, 250),
    },
    PricingRule {
        model: "gpt-5-nano",
        pricing: ModelPricing::new(500, 4_000, 50),
    },
    PricingRule {
        model: "gpt-5-pro",
        pricing: ModelPricing::new(150_000, 1_200_000, 0),
    },
    PricingRule {
        model: "gpt-5",
        pricing: ModelPricing::new(12_500, 100_000, 1_250),
    },
    PricingRule {
        model: "gpt-4.1-mini",
        pricing: ModelPricing::new(4_000, 16_000, 1_000),
    },
    PricingRule {
        model: "gpt-4.1-nano",
        pricing: ModelPricing::new(1_000, 4_000, 250),
    },
    PricingRule {
        model: "gpt-4.1",
        pricing: ModelPricing::new(20_000, 80_000, 5_000),
    },
    PricingRule {
        model: "gpt-4o-2024-05-13",
        pricing: ModelPricing::new(50_000, 150_000, 0),
    },
    PricingRule {
        model: "gpt-4o-mini",
        pricing: ModelPricing::new(1_500, 6_000, 750),
    },
    PricingRule {
        model: "gpt-4o",
        pricing: ModelPricing::new(25_000, 100_000, 12_500),
    },
    PricingRule {
        model: "o1-pro",
        pricing: ModelPricing::new(1_500_000, 6_000_000, 0),
    },
    PricingRule {
        model: "o1",
        pricing: ModelPricing::new(150_000, 600_000, 75_000),
    },
    PricingRule {
        model: "o3-pro",
        pricing: ModelPricing::new(200_000, 800_000, 0),
    },
    PricingRule {
        model: "o3-mini",
        pricing: ModelPricing::new(11_000, 44_000, 5_500),
    },
    PricingRule {
        model: "o3",
        pricing: ModelPricing::new(20_000, 80_000, 5_000),
    },
    PricingRule {
        model: "o4-mini",
        pricing: ModelPricing::new(11_000, 44_000, 2_750),
    },
    PricingRule {
        model: "gpt-4-turbo",
        pricing: ModelPricing::new(100_000, 300_000, 0),
    },
    PricingRule {
        model: "gpt-4",
        pricing: ModelPricing::new(300_000, 600_000, 0),
    },
    PricingRule {
        model: "gpt-3.5-turbo-instruct",
        pricing: ModelPricing::new(15_000, 20_000, 0),
    },
    PricingRule {
        model: "gpt-3.5-turbo-1106",
        pricing: ModelPricing::new(10_000, 20_000, 0),
    },
    PricingRule {
        model: "gpt-3.5-turbo",
        pricing: ModelPricing::new(5_000, 15_000, 0),
    },
    // 各变体独立采用已公开的价格与档位，不能继承父型号的所有档位
    // Cyber 长上下文的官方来源存在差异，该区间暂不估价
    PricingRule {
        model: "gpt-5.6-cyber",
        pricing: ModelPricing::new(125_000, 750_000, 12_500)
            .with_cache_write(125),
    },
    PricingRule {
        model: "gpt-5.5-cyber",
        pricing: ModelPricing::new(125_000, 750_000, 12_500),
    },
    PricingRule {
        model: "chat-latest",
        pricing: ModelPricing::new(50_000, 300_000, 5_000),
    },
];

#[derive(Clone, Copy)]
struct TokenAmounts {
    input_ticks: u128,
    output_ticks: u128,
    cache_read_ticks: u128,
    cache_write_ticks: u128,
    total_ticks: u128,
}

/// 按 OpenAI Provider 当前受控价格规则计算费用明细
#[must_use]
pub fn openai_billing_breakdown(
    model: &str,
    usage: OpenAiBillingUsage,
    service_tier: Option<&str>,
) -> Option<CalculatedCostBreakdown> {
    openai_billing_breakdown_with_override(model, usage, service_tier, None, Default::default())
}

/// 使用请求开始时冻结的价格覆盖，不读取管理存储
#[must_use]
pub fn openai_billing_breakdown_with_override(
    model: &str,
    usage: OpenAiBillingUsage,
    service_tier: Option<&str>,
    custom: Option<&ovload_core::metering::ModelPriceOverride>,
    policy: BillingSurchargePolicy,
) -> Option<CalculatedCostBreakdown> {
    if custom.is_some_and(|price| price.deleted) {
        return None;
    }
    if usage
        .cached_input_tokens
        .checked_add(usage.cache_write_input_tokens)?
        > usage.input_tokens
        || usage.image_input_tokens > 0
        || usage.image_output_tokens > 0
    {
        return None;
    }
    let tool_ticks = web_search_amount_ticks(usage)?
        .checked_add(u128::from(usage.file_search_calls).checked_mul(FILE_SEARCH_CALL_TICKS)?)?;
    let pricing = model_pricing(model);
    let tier = normalize_service_tier(service_tier).unwrap_or_else(|| "default".to_owned());
    if !matches!(tier.as_str(), "auto" | "default" | "standard" | "flex" | "fast" | "priority" | "ultrafast") {
        return None;
    }
    let surcharge = policy.rates(&tier, usage.input_tokens > LONG_CONTEXT_THRESHOLD);
    let standard_rates = effective_rates(pricing, custom)?;
    let cache_write_percent = pricing.map_or(0, |pricing| pricing.cache_write_percent);
    let standard = token_amounts(
        standard_rates,
        cache_write_percent,
        usage.input_tokens,
        usage.output_tokens,
        usage.cached_input_tokens,
        usage.cache_write_input_tokens,
    )?;
    let input = surcharge.scale(standard.input_ticks)?;
    let output = surcharge.scale(standard.output_ticks)?;
    let cache_read = surcharge.scale(standard.cache_read_ticks)?;
    let cache_write = surcharge.scale(standard.cache_write_ticks)?;
    let total = input.checked_add(output)?.checked_add(cache_read)?
        .checked_add(cache_write)?.checked_add(tool_ticks)?;
    let per_million = |ticks: u128| usd_money(surcharge.scale(ticks.checked_mul(1_000_000)?)?);

    CalculatedCostBreakdown::new(
        CalculatedCostAmounts::new(
            usd_money(input)?,
            usd_money(output)?,
            usd_money(cache_read)?,
            usd_money(cache_write)?,
            usd_money(standard.total_ticks.checked_add(tool_ticks)?)?,
            usd_money(total)?,
        ),
        CalculatedCostRates::new(
            per_million(standard_rates.input_ticks)?,
            per_million(standard_rates.output_ticks)?,
            per_million(standard_rates.cache_read_ticks)?,
            per_million(cache_write_rate(standard_rates, cache_write_percent)?)?,
        ),
        Some(tier),
        surcharge.percent,
    )
    .with_long_context_billing(surcharge.long_context)
    .with_custom_multiplier(custom.map_or(10_000, |pricing| pricing.multiplier_bps))
}

fn effective_rates(
    default: Option<ModelPricing>,
    custom: Option<&ovload_core::metering::ModelPriceOverride>,
) -> Option<TokenRates> {
    if let Some(rates) = custom.and_then(|p| p.bands.get("standard")) {
        return Some(TokenRates {
                input_ticks: rates.input.ticks_per_token(),
                output_ticks: rates.output.ticks_per_token(),
                cache_read_ticks: rates.cache_read.ticks_per_token(),
                cache_write_ticks: Some(rates.cache_write.ticks_per_token()),
                explicit_cache: true,
        });
    }
    default.map(|pricing| pricing.standard)
}

pub(crate) fn pricing_catalog()
-> std::collections::BTreeMap<String, ovload_core::metering::ModelPriceOverride> {
    use ovload_core::metering::{ModelPriceOverride, OperationFee, TokenPrice, TokenPriceOverride};
    let price = |ticks: u128| -> Option<TokenPrice> {
        Decimal::from_scaled(ticks.checked_mul(1_000_000)?)
            .ok()?
            .canonical()
            .try_into()
            .ok()
    };
    let entry = |rates: TokenRates, write_percent| -> Option<ModelPriceOverride> {
        let standard = TokenPriceOverride {
            input: price(rates.input_ticks)?,
            output: price(rates.output_ticks)?,
            cache_read: price(if rates.cache_read_ticks == 0 && !rates.explicit_cache {
                rates.input_ticks
            } else {
                rates.cache_read_ticks
            })?,
            cache_write: price(if write_percent == 0 {
                rates.cache_write_ticks.unwrap_or(rates.input_ticks)
            } else {
                cache_write_rate(rates, write_percent)?
            })?,
        };
        Some(ModelPriceOverride {
            search_call_usd: None,
            realtime_session_usd: None,
            deleted: false,
            multiplier_bps: 10_000,
            bands: std::collections::BTreeMap::from([("standard".into(), standard)]),
        })
    };
    let mut catalog: std::collections::BTreeMap<_, _> = PRICING_RULES
        .iter()
        .filter_map(|rule| {
            let pricing = rule.pricing;
            Some((
                rule.model.to_owned(),
                entry(pricing.standard, pricing.cache_write_percent)?,
            ))
        })
        .collect();
    for &(alias, canonical) in PRICING_ALIASES {
        if let Some(price) = catalog.get(canonical).cloned() {
            catalog.insert(alias.to_owned(), price);
        }
    }
    for model in IMAGE_MODELS {
        if let Some(price) = entry(IMAGE_RATES, 0) {
            catalog.insert((*model).to_owned(), price);
        }
    }
    // Official OpenAI Web Search tool rate: $10.00 / 1,000 calls ($0.01 per call).
    if let Ok(search_call_usd) = OperationFee::try_from("0.01".to_owned()) {
        catalog.insert(
            "alpha-search".to_owned(),
            ModelPriceOverride {
                search_call_usd: Some(search_call_usd),
                realtime_session_usd: None,
                deleted: false,
                multiplier_bps: 10_000,
                bands: std::collections::BTreeMap::new(),
            },
        );
    }
    catalog
}

pub(crate) const IMAGE_MODELS: &[&str] = &[
    "gpt-image-2",
    "gpt-image-2-2026-04-21",
    "gpt-image-2.5-sunburst",
    "gpt-image-2.5-sunburst-2026-09-08",
    "gpt-image-2.5-flare",
    "gpt-image-2.5-flare-2026-09-08",
];
const IMAGE_RATES: TokenRates = TokenRates {
    cache_write_ticks: Some(0),
    ..TokenRates::new(50_000, 300_000, 12_500)
};

/// 独立 Images 端点按公开标准 API 单价估算；不是 ChatGPT 账号实际扣费
pub(crate) fn image_calculated_cost(
    request_body: &[u8],
    usage: &Value,
    prices: &ovload_core::metering::PricingOverrides,
) -> Option<CalculatedCost> {
    #[derive(serde::Deserialize)]
    struct ImageModel {
        model: String,
    }
    // 只读取模型，跳过编辑请求中可能很大的 base64 图片
    let request = serde_json::from_slice::<ImageModel>(request_body).ok()?;
    let custom = prices
        .get("openai")
        .and_then(|models| models.get(&request.model));
    if custom.is_some_and(|price| price.deleted) {
        return None;
    }
    let known = IMAGE_MODELS.contains(&request.model.as_str());
    let rates = custom
        .and_then(|p| p.bands.get("standard"))
        .map(|p| TokenRates {
            input_ticks: p.input.ticks_per_token(),
            output_ticks: p.output.ticks_per_token(),
            cache_read_ticks: p.cache_read.ticks_per_token(),
            cache_write_ticks: Some(p.cache_write.ticks_per_token()),
            explicit_cache: true,
        })
        .or_else(|| known.then_some(IMAGE_RATES))?;
    let input = usage.get("input_tokens")?.as_u64()?;
    let output = usage.get("output_tokens")?.as_u64()?;
    let details = usage.get("input_tokens_details")?;
    let text_input = details.get("text_tokens")?.as_u64()?;
    let image_input = details.get("image_tokens")?.as_u64()?;
    if text_input.checked_add(image_input)? != input {
        return None;
    }
    if let Some(total) = usage.get("total_tokens")
        && total.as_u64()? != input.checked_add(output)?
    {
        return None;
    }
    // 此模型仅输出图片；上游如报告其他输出模态，不能套用图片单价
    if let Some(details) = usage.get("output_tokens_details")
        && (details.get("image_tokens")?.as_u64()? != output
            || details.get("text_tokens")?.as_u64()? != 0)
    {
        return None;
    }
    let cached = match details.get("cached_tokens") {
        None => 0,
        Some(value) => value.as_u64()?,
    };
    if cached > input {
        return None;
    }
    let cached_image = match (text_input, image_input, cached) {
        (_, _, 0) | (_, 0, _) => Some(0),
        (0, _, cached) => Some(cached),
        (_, _, cached) if cached == input => Some(image_input),
        _ => None,
    };
    // A missing modality split still allows an exact aggregate charge.
    let image = token_amounts(
        rates,
        0,
        cached_image.map_or(0, |_| image_input),
        0,
        cached_image.unwrap_or(0),
        0,
    )?;
    let amounts = token_amounts(rates, 0, input, output, cached, 0)?;
    let total = usd_money(amounts.total_ticks)?;
    let mut breakdown = CalculatedCostBreakdown::new(
        CalculatedCostAmounts::new(
            usd_money(amounts.input_ticks.checked_sub(image.input_ticks)?)?,
            usd_money(amounts.output_ticks)?,
            usd_money(
                amounts
                    .cache_read_ticks
                    .checked_sub(image.cache_read_ticks)?,
            )?,
            usd_money(0)?,
            total,
            total,
        ),
        CalculatedCostRates::new(
            usd_price_per_million(rates.input_ticks)?,
            usd_price_per_million(rates.output_ticks)?,
            usd_price_per_million(rates.cache_read_ticks)?,
            usd_price_per_million(cache_write_rate(rates, 0)?)?,
        ),
        Some("default".to_owned()),
        100,
    );
    if let Some(cached_image) = cached_image {
        breakdown = breakdown.with_image(ovload_core::metering::ImageCostBreakdown {
            input_tokens: image_input,
            cached_input_tokens: cached_image,
            input_amount: usd_money(image.input_ticks)?,
            cache_read_amount: usd_money(image.cache_read_ticks)?,
            input_price_per_million: usd_price_per_million(rates.input_ticks)?,
            cache_read_price_per_million: usd_price_per_million(rates.cache_read_ticks)?,
        });
    }
    Some(
        breakdown
            .with_custom_multiplier(custom.map_or(10_000, |p| p.multiplier_bps))?
            .calculated_cost(),
    )
}

fn model_pricing(model: &str) -> Option<ModelPricing> {
    let normalized = normalize_model_name(model);
    let model = pricing_model_name(&normalized);
    PRICING_RULES
        .iter()
        .find(|rule| model == rule.model)
        .map(|rule| rule.pricing)
}

pub(crate) fn web_search_pricing(model: &str, tools: Option<&[Value]>) -> Option<WebSearchPricing> {
    let mut standard = false;
    let mut preview = false;
    for tool_type in tools
        .into_iter()
        .flatten()
        .filter_map(|tool| tool.get("type").and_then(Value::as_str))
    {
        if tool_type == "web_search_preview" || tool_type.starts_with("web_search_preview_") {
            preview = true;
        } else if tool_type == "web_search" || tool_type.starts_with("web_search_") {
            standard = true;
        }
    }
    match (standard, preview) {
        // 这两个模型将非预览搜索内容按固定 8K 输入块计费
        // 响应缺少足够明细，无法排除与普通输入重复计费，因此保留为未定价
        (true, false) if fixed_block_web_search_model(model) => None,
        (true, false) => Some(WebSearchPricing::Standard),
        (false, true) if reasoning_model(model) => Some(WebSearchPricing::Standard),
        (false, true) => Some(WebSearchPricing::PreviewNonReasoning),
        (false, false) | (true, true) => None,
    }
}

fn fixed_block_web_search_model(model: &str) -> bool {
    let normalized = normalize_model_name(model);
    ["gpt-4o-mini", "gpt-4.1-mini"]
        .iter()
        .any(|rule| model_matches_rule(&normalized, rule))
}

fn reasoning_model(model: &str) -> bool {
    let normalized = normalize_model_name(model);
    let model = pricing_model_name(&normalized);
    model.starts_with("gpt-5")
        || matches!(
            model,
            "gpt-6.2-astra"
                | "gpt-6.2-sol"
                | "gpt-6-astra"
                | "gpt-6.1-sol"
                | "gpt-6.1-terra"
                | "gpt-6-sol"
                | "gpt-6-luna"
        )
        || model.starts_with("o1")
        || model.starts_with("o3")
        || model.starts_with("o4")
}

fn web_search_amount_ticks(usage: OpenAiBillingUsage) -> Option<u128> {
    if usage.web_search_calls == 0 {
        return Some(0);
    }
    u128::from(usage.web_search_calls).checked_mul(usage.web_search_pricing?.price_per_call_ticks())
}

fn token_amounts(
    rates: TokenRates,
    cache_write_percent: u32,
    input_tokens: u64,
    output_tokens: u64,
    cached_input_tokens: u64,
    cache_write_input_tokens: u64,
) -> Option<TokenAmounts> {
    if cached_input_tokens.checked_add(cache_write_input_tokens)? > input_tokens {
        return None;
    }
    let billed_cache_read = if rates.explicit_cache || rates.cache_read_ticks > 0 {
        cached_input_tokens
    } else {
        0
    };
    let cache_write_rate = cache_write_rate(rates, cache_write_percent)?;
    let billed_cache_write = if rates.explicit_cache || cache_write_rate > 0 {
        cache_write_input_tokens
    } else {
        0
    };
    let uncached_input = input_tokens
        .checked_sub(billed_cache_read)?
        .checked_sub(billed_cache_write)?;
    let input_ticks = u128::from(uncached_input).checked_mul(rates.input_ticks)?;
    let output_ticks = u128::from(output_tokens).checked_mul(rates.output_ticks)?;
    let cache_read_ticks = u128::from(billed_cache_read).checked_mul(rates.cache_read_ticks)?;
    let cache_write_ticks = u128::from(billed_cache_write).checked_mul(cache_write_rate)?;
    let total_ticks = input_ticks
        .checked_add(output_ticks)?
        .checked_add(cache_read_ticks)?
        .checked_add(cache_write_ticks)?;
    Some(TokenAmounts {
        input_ticks,
        output_ticks,
        cache_read_ticks,
        cache_write_ticks,
        total_ticks,
    })
}

fn cache_write_rate(rates: TokenRates, percent: u32) -> Option<u128> {
    if let Some(ticks) = rates.cache_write_ticks {
        return Some(ticks);
    }
    if percent == 0 {
        return Some(0);
    }
    apply_percent(rates.input_ticks, percent)
}

fn normalize_model_name(model: &str) -> String {
    model
        .trim()
        .trim_start_matches('/')
        .rsplit('/')
        .next()
        .unwrap_or_default()
        .to_ascii_lowercase()
}

// 仅已核验的别名和快照可以共用价格；未知后缀、未来日期和微调模型
// 不得直接继承父型号的价格
const PRICING_ALIASES: &[(&str, &str)] = &[
    ("gpt-3.5-turbo-0125", "gpt-3.5-turbo"),
    ("gpt-4-0613", "gpt-4"),
    ("gpt-4-turbo-2024-04-09", "gpt-4-turbo"),
    ("gpt-4.1-2025-04-14", "gpt-4.1"),
    ("gpt-4.1-mini-2025-04-14", "gpt-4.1-mini"),
    ("gpt-4.1-nano-2025-04-14", "gpt-4.1-nano"),
    ("gpt-4o-2024-08-06", "gpt-4o"),
    ("gpt-4o-2024-11-20", "gpt-4o"),
    ("gpt-4o-mini-2024-07-18", "gpt-4o-mini"),
    ("gpt-5-2025-08-07", "gpt-5"),
    ("gpt-5-mini-2025-08-07", "gpt-5-mini"),
    ("gpt-5-nano-2025-08-07", "gpt-5-nano"),
    ("gpt-5-pro-2025-10-06", "gpt-5-pro"),
    ("gpt-5.1-2025-11-13", "gpt-5.1"),
    ("gpt-5.2-2025-12-11", "gpt-5.2"),
    ("gpt-5.2-pro-2025-12-11", "gpt-5.2-pro"),
    ("gpt-5.4-2026-03-05", "gpt-5.4"),
    ("gpt-5.4-mini-2026-03-17", "gpt-5.4-mini"),
    ("gpt-5.4-nano-2026-03-17", "gpt-5.4-nano"),
    ("gpt-5.4-pro-2026-03-05", "gpt-5.4-pro"),
    ("gpt-5.5-2026-04-23", "gpt-5.5"),
    ("gpt-5.5-pro-2026-04-23", "gpt-5.5-pro"),
    ("gpt-daybreak-blue-latest", "gpt-5.6-sol"),
    ("gpt-daybreak-red-latest", "gpt-5.6-cyber"),
    ("o1-2024-12-17", "o1"),
    ("o1-pro-2025-03-19", "o1-pro"),
    ("o3-2025-04-16", "o3"),
    ("o3-mini-2025-01-31", "o3-mini"),
    ("o3-pro-2025-06-10", "o3-pro"),
    ("o4-mini-2025-04-16", "o4-mini"),
];

fn pricing_model_name(model: &str) -> &str {
    PRICING_ALIASES
        .iter()
        .find(|(alias, _)| *alias == model)
        .map_or(model, |(_, canonical)| *canonical)
}

fn model_matches_rule(model: &str, rule: &str) -> bool {
    pricing_model_name(model) == rule
}

/// 规范化请求或响应携带的服务档位，供观测与计费共用
pub(crate) fn normalize_service_tier(service_tier: Option<&str>) -> Option<String> {
    service_tier
        .map(str::trim)
        .filter(|value| {
            !value.is_empty() && value.len() <= 64 && !value.chars().any(char::is_control)
        })
        .map(str::to_ascii_lowercase)
}

fn apply_percent(value: u128, percent: u32) -> Option<u128> {
    value
        .checked_mul(u128::from(percent))?
        .checked_add(50)
        .map(|scaled| scaled / 100)
}

fn usd_money(ticks: u128) -> Option<Money> {
    Some(Money::new(
        Decimal::from_scaled(ticks).ok()?,
        CurrencyCode::new("USD").ok()?,
    ))
}

fn usd_price_per_million(per_token_ticks: u128) -> Option<Money> {
    usd_money(per_token_ticks.checked_mul(1_000_000)?)
}

/// 单次 Codex usage 响应允许保留和解析的最大字节数
pub const MAX_CODEX_USAGE_BODY_BYTES: usize = 1024 * 1024;

impl CodexBackendClient {
    /// 获取 Codex usage JSON
    pub async fn fetch_usage(
        &self,
        context: CodexRequestContext<'_>,
    ) -> CodexClientResult<CodexAuxiliaryResponse<Value>> {
        let headers = self.account_request_headers(context)?;
        let request = |base_url| {
            self.client
                .get(usage_endpoint_url(base_url))
                .headers(headers.clone())
        };
        let response = self
            .send_account_request(request(&self.base_url), request(&self.official_base_url))
            .await?;
        let status = response.status();
        let cookies = self.auxiliary_cookies(&response);
        let diagnostics = response_meta::diagnostics(Some(status.as_u16()), response.headers())
            .with_response_origin(Some(response.url().clone()));
        let retry_after_seconds = retry_after_seconds(response.headers(), None);
        let body = read_capped_response_body(response, MAX_CODEX_USAGE_BODY_BYTES).await?;
        if body.limit_exceeded() {
            return Err(CodexClientError::Upstream {
                status: if status.is_success() {
                    StatusCode::BAD_GATEWAY
                } else {
                    status
                },
                retry_after_seconds,
                body: "upstream usage response exceeded the body limit".to_owned(),
                client_response: None,
                diagnostics: Box::new(diagnostics),
                set_cookie_headers: cookies.map(|(_, headers)| headers).unwrap_or_default(),
                rate_limit_headers: Vec::new(),
                transport: super::client::CodexBackendTransport::HttpSse,
                transport_metrics: Box::default(),
                send_phase: super::diagnostics::CodexUpstreamSendPhase::AfterPayload,
            });
        }
        let body = body.into_string();

        if !status.is_success() {
            return Err(CodexClientError::Upstream {
                status,
                retry_after_seconds: retry_after_seconds
                    .or_else(|| retry_after_seconds_from_body(&body)),
                body,
                client_response: None,
                diagnostics: Box::new(diagnostics),
                set_cookie_headers: cookies.map(|(_, headers)| headers).unwrap_or_default(),
                rate_limit_headers: Vec::new(),
                transport: super::client::CodexBackendTransport::HttpSse,
                transport_metrics: Box::default(),
                send_phase: super::diagnostics::CodexUpstreamSendPhase::AfterPayload,
            });
        }

        match serde_json::from_str::<Value>(&body) {
            Ok(value) if is_usage_response(&value) => Ok(CodexAuxiliaryResponse { value, cookies }),
            _ => Err(CodexClientError::Upstream {
                status: StatusCode::BAD_GATEWAY,
                retry_after_seconds: None,
                body: format!("invalid usage response: {}", truncate_for_error(&body)),
                client_response: None,
                diagnostics: Box::new(diagnostics),
                set_cookie_headers: cookies.map(|(_, headers)| headers).unwrap_or_default(),
                rate_limit_headers: Vec::new(),
                transport: super::client::CodexBackendTransport::HttpSse,
                transport_metrics: Box::default(),
                send_phase: super::diagnostics::CodexUpstreamSendPhase::AfterPayload,
            }),
        }
    }
}

fn is_usage_response(value: &Value) -> bool {
    value.as_object().is_some_and(|object| {
        object.get("rate_limit").is_some_and(Value::is_object)
            || object
                .get("additional_rate_limits")
                .is_some_and(Value::is_array)
            || object.get("spend_control").is_some_and(Value::is_object)
            || object.get("credits").is_some_and(Value::is_object)
    })
}
