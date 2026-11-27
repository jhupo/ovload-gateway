use provider_gemini::transport::schema::sanitize_schema_value;
use serde_json::json;

#[test]
fn strips_unsupported_keywords_while_preserving_property_names() {
    let mut schema = json!({
        "$schema": "https://json-schema.org/draft/2020-12/schema",
        "type": "object",
        "additionalProperties": false,
        "properties": {
            "const": { "type": "string", "const": "fixed" },
            "$schema": { "type": "string" }
        }
    });
    sanitize_schema_value(&mut schema);
    assert!(schema.get("$schema").is_none());
    assert!(schema.get("additionalProperties").is_none());
    assert!(schema["properties"].get("$schema").is_some());
    assert_eq!(schema["properties"]["const"]["enum"], json!(["fixed"]));
}
