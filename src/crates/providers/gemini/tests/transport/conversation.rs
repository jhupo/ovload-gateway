use ovload_protocol::gemini::GenerateContentPayload;
use provider_gemini::transport::conversation::normalize;
use serde_json::{Value, json};

fn payload(contents: Value) -> GenerateContentPayload {
    serde_json::from_value(json!({"contents": contents})).unwrap()
}

#[test]
fn preserves_signed_parts_and_merges_adjacent_roles() {
    let input = payload(json!([
        {"parts":[{"text":"first"}]},
        {"role":"user","parts":[{"text":"second"}]},
        {"role":"model","parts":[{"thought":true,"text":"signed","thoughtSignature":"sig"}]}
    ]));
    let normalized = normalize(input).unwrap();
    assert_eq!(normalized.contents.len(), 2);
    assert_eq!(normalized.contents[0].parts.len(), 2);
    assert_eq!(
        normalized.contents[1].parts[0].thought_signature.as_deref(),
        Some("sig")
    );
}

#[test]
fn checks_tool_identity_and_order() {
    let call = |id: Option<&str>| json!({"role":"model","parts":[{"functionCall":{"id":id,"name":"lookup"}}]});
    let result = |id: Option<&str>, name: &str| json!({"role":"user","parts":[{"functionResponse":{"id":id,"name":name,"response":{}}}]});
    for history in [
        json!([call(Some("a")), result(Some("b"), "lookup")]),
        json!([call(Some("a")), result(Some("a"), "wrong")]),
        json!([call(Some("a")), result(None, "lookup")]),
        json!([result(Some("a"), "lookup"), call(Some("a"))]),
        json!([
            call(Some("a")),
            result(Some("a"), "lookup"),
            result(Some("a"), "lookup")
        ]),
    ] {
        assert!(normalize(payload(history)).is_err());
    }
    let parallel = normalize(payload(json!([
        call(Some("a")),
        call(Some("b")),
        call(None),
        result(Some("b"), "lookup"),
        result(None, "lookup"),
        result(Some("a"), "lookup")
    ])))
    .unwrap();
    assert_eq!(parallel.contents[0].parts.len(), 3);
    assert_eq!(parallel.contents[1].parts.len(), 3);
}
