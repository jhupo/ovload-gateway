// Modified for Ovload on 2026-10-27: workspace integration.

//! 验证外部价格源的 Provider 选择、免费价格与无效文档拒绝

use ovload_host::pricing::decode_catalog;
use serde_json::json;

#[test]
fn source_selects_supported_providers_and_preserves_free_prices() {
    let catalog = json!({
        "openai":{"models":{
            "free":{"modalities":{"output":["text"]},"cost":{"input":0,"output":0}},
            "normal":{"modalities":{"output":["text"]},"cost":{"input":2.5,"output":10,"cache_read":0.25}},
            "gpt-6.3-astra":{"modalities":{"output":["text"]},"cost":{"input":8,"output":40,"cache_read":0.4,"cache_write":10,"input_audio":8}},
            "image":{"modalities":{"output":["image"]},"cost":{"input":1,"output":2}},
            "invalid":{"modalities":{"output":["text"]},"cost":{"input":-1,"output":2}},
            "tiered":{"modalities":{"output":["text"]},"cost":{"input":1,"output":2,"tiers":[{"tier":{"size":200000},"input":2,"output":4}]}}
        }},
        "xai":{"models":{"grok-example":{"modalities":{"output":["text"]},"cost":{"input":1,"output":2}}}},
        "google":{"models":{
            "gemini-example":{"modalities":{"output":["text"]},"cost":{"input":1,"output":2}},
            "gemini-3-pro-image":{"modalities":{"output":["text","image"]},"cost":{"input":2,"output":12}}
        }},
        "anthropic":{"models":{"claude-example":{"modalities":{"output":["text"]},"cost":{"input":2,"output":3}}}},
        "unrelated":{"models":{"secret":{}}}
    });
    let result = decode_catalog(&serde_json::to_vec(&catalog).unwrap()).unwrap();
    let models = &result.prices["openai"];
    assert_eq!(models.len(), 4);
    assert_eq!(
        models["gpt-6.3-astra"].bands["standard"]
            .input
            .ticks_per_token(),
        80_000
    );
    assert_eq!(
        models["gpt-6.3-astra"].bands["standard"]
            .output
            .ticks_per_token(),
        400_000
    );
    assert_eq!(models["tiered"].bands.len(), 1);
    assert_eq!(
        models["tiered"].bands["standard"].input.ticks_per_token(),
        10_000
    );
    assert_eq!(models["free"].bands["standard"].input.ticks_per_token(), 0);
    assert_eq!(
        models["normal"].bands["standard"]
            .cache_read
            .ticks_per_token(),
        2500
    );
    assert_eq!(result.skipped.len(), 2);
    assert_eq!(
        result.prices.keys().map(String::as_str).collect::<Vec<_>>(),
        ["claude", "gemini", "openai", "xai"]
    );
    assert!(result.prices["xai"].contains_key("grok-example"));
    assert!(result.prices["gemini"].contains_key("gemini-example"));
    assert!(result.prices["gemini"].contains_key("gemini-3-pro-image"));
    assert!(result.prices["claude"].contains_key("claude-example"));
    assert!(!result.prices.contains_key("unrelated"));
}

#[test]
fn source_rejects_empty_partial_or_malformed_documents() {
    for document in [
        json!({}),
        json!({"openai":{"models":{}}}),
        json!({"openai":{"models":{}},"xai":{"models":{}}}),
    ] {
        assert!(decode_catalog(&serde_json::to_vec(&document).unwrap()).is_err());
    }
    assert!(decode_catalog(b"not json").is_err());
}
