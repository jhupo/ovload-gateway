use ovload_core::metering::Decimal;
use ovload_protocol::gemini::GeminiUsageMetadata;
use provider_gemini::transport::billing::{compute_checked_usd_cost, derive_disjoint_buckets};
use std::str::FromStr;

#[test]
fn disjoint_buckets_avoid_double_counting_thoughts_and_use_checked_decimal() {
    let usage = GeminiUsageMetadata {
        prompt_token_count: Some(1_000),
        cached_content_token_count: Some(250),
        candidates_token_count: Some(400),
        thoughts_token_count: Some(150),
        tool_use_prompt_token_count: None,
        total_token_count: Some(1_400),
    };
    let buckets = derive_disjoint_buckets(&usage).expect("coherent usage");
    assert_eq!(buckets.uncached_input_tokens, 750);
    assert_eq!(buckets.cached_input_tokens, 250);
    assert_eq!(buckets.visible_output_tokens, 250);
    assert_eq!(buckets.thought_output_tokens, 150);

    let rate = Decimal::from_str("2.0").expect("decimal");
    let cost = compute_checked_usd_cost(buckets, rate, rate, rate, rate).expect("checked cost");
    assert_eq!(cost.canonical(), "0.0028");
}
