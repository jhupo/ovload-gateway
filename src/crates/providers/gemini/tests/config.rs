
use provider_gemini::config::GeminiConfig;

#[test]
fn default_gemini_config_validates_cleanly() {
    let mut cfg = GeminiConfig::default();
    assert!(cfg.resolve_and_validate().is_ok());
}
