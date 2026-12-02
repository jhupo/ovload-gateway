//! Explicit tariffs for the model IDs used by the execution integration fixtures.

use ovload_core::metering::{ModelPriceOverride, PricingOverrides};
use serde_json::json;
use std::sync::Arc;

pub fn catalog() -> Arc<PricingOverrides> {
    let rate = json!({"input":"1","output":"2","cacheRead":"0.25","cacheWrite":"1"});
    let text: ModelPriceOverride = serde_json::from_value(json!({
        "multiplierBps": 10000, "bands": {"standard": rate, "fast": rate}
    }))
    .unwrap();
    let mut prices = PricingOverrides::new();
    for (provider, models) in [
        (
            "openai",
            &["model-a", "model-b", "gpt-start", "gpt-probe", "adapted"][..],
        ),
        ("xai", &["gpt-start"][..]),
        ("nested", &["gpt-start"][..]),
    ] {
        for model in models {
            prices
                .entry(provider.into())
                .or_default()
                .insert((*model).into(), text.clone());
        }
    }
    prices.entry("openai".into()).or_default().insert(
        "gpt-image-2".into(),
        serde_json::from_value(
            json!({"multiplierBps": 10000, "bands": {"standard": rate, "image": rate}}),
        )
        .unwrap(),
    );
    Arc::new(prices)
}
