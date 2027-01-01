// Modified for Ovload on 2026-10-27: workspace integration.

//! 核心 Generate operation 到 Codex Responses wire request 的严格编码

use std::io;

use base64::{Engine as _, engine::general_purpose::STANDARD};
use ovload_core::operation::GenerateRequest;
use ovload_protocol::openai::{
    WS_REQUEST_HEADER_RESPONSES_LITE_CLIENT_METADATA_KEY, is_transport_managed_request_header,
};
use reqwest::header::{HeaderMap, HeaderName, HeaderValue};
use roxmltree::Document;
use serde::{Deserialize, Serialize};
use serde_json::{Map, Value, json};
use sha2::{Digest, Sha256};

use crate::transport::downstream::{is_non_codex_request_header, normalize_codex_compatible_body};
use crate::transport::headers::is_managed_identity_header;
use crate::transport::profile::{CodexRequestLocation, CodexWireProfile};
use crate::transport::protocol::responses::{
    CodexResponsesRequest, X_CODEX_TURN_STATE_CLIENT_METADATA_KEY,
};

const PASSTHROUGH_HEADERS_CONTEXT_KEY: &str = "opaque_request_headers";
const TURN_ID_CLIENT_METADATA_KEY: &str = "turn_id";
const THREAD_SPAWN_SUBAGENT_KIND: &str = "thread_spawn";
const THREAD_SPAWN_CONVERSATION_PREFIX: &str = "thread-spawn:";
const ENVIRONMENT_CONTEXT_CONTENT_KIND: &str = "environments.environment_context";
const DESKTOP_TIME_CONTEXT_CONTENT_KIND: &str = "additional_content.codex_apps_client_time_context";

const CROSS_ACCOUNT_IDENTITY_KEYS: &[&str] = &[
    "authorization",
    "Authorization",
    "cookie",
    "Cookie",
    "chatgpt-account-id",
    "chatgpt_account_id",
    "chatgptAccountId",
    "account_id",
    "accountId",
    "user_id",
    "userId",
    "chatgpt_user_id",
    "chatgptUserId",
    "access_token",
    "accessToken",
    "session_token",
    "sessionToken",
    "refresh_token",
    "refreshToken",
    "id_token",
    "idToken",
    "token",
    "cookies",
    "cookie_header",
    "cookieHeader",
    "cf_clearance",
];

const TURN_STATE_KEYS: &[&str] = &["turnState", "turn_state", "x-codex-turn-state"];

const ACCOUNT_BOUND_STATE_KEYS: &[&str] = &[
    "previous_response_id",
    "previousResponseId",
    "response_id",
    "responseId",
    "conversation",
];

const TURN_METADATA_KEYS: &[&str] = &["turnMetadata", "turn_metadata", "x-codex-turn-metadata"];

const INSTALLATION_ID_KEYS: &[&str] = &[
    "installation_id",
    "installationId",
    "x-codex-installation-id",
];

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum RequestAccountScope {
    Same,
    Different,
    Unknown,
}

impl RequestAccountScope {
    pub(crate) const fn can_reuse_account_state(self) -> bool {
        matches!(self, Self::Same)
    }
}

/// Provider 专属编码错误；不保存 prompt、schema 或 option 值
#[derive(Debug, thiserror::Error, PartialEq, Eq)]
pub enum CodexRequestEncodeError {
    #[error("Codex request is missing its OpenAI protocol payload")]
    InvalidProtocolPayload,
}

pub fn encode_generate_request(
    request: &GenerateRequest,
    upstream_model: &str,
    location: Option<&CodexRequestLocation>,
) -> Result<CodexResponsesRequest, CodexRequestEncodeError> {
    let payload = request.protocol_payload();
    if payload.protocol() != "openai" {
        return Err(CodexRequestEncodeError::InvalidProtocolPayload);
    }
    let mut body = payload.body().clone();
    adapt_codex_responses_body(&mut body, upstream_model, location);

    let mut encoded = CodexResponsesRequest::from_body(body);
    encoded.explicit_prompt_cache_key = encoded.prompt_cache_key().is_some();
    extract_request_context(&mut encoded);
    apply_protocol_context(&mut encoded, payload.context());
    Ok(encoded)
}

fn adapt_codex_responses_body(
    body: &mut Map<String, Value>,
    upstream_model: &str,
    location: Option<&CodexRequestLocation>,
) {
    body.insert("model".to_owned(), Value::String(upstream_model.to_owned()));
    normalize_codex_compatible_body(body);
    if let Some(location) = location {
        align_structured_location_fields(body, location);
    }
}

pub(crate) fn align_structured_location_fields(
    body: &mut Map<String, Value>,
    location: &CodexRequestLocation,
) {
    // Codex distinguishes an explicitly unknown country from an omitted field.
    if let Some(country) = body.get_mut("request_country") {
        *country = if location.country == "XX" {
            Value::Null
        } else {
            Value::String(location.country.clone())
        };
    }
    if let Some(input) = body.get_mut("input").and_then(Value::as_array_mut) {
        for item in input {
            align_time_context(item, location.timezone.name());
        }
    }
    if let Some(tools) = body.get_mut("tools").and_then(Value::as_array_mut) {
        for tool in tools {
            align_web_search_location(tool, location);
        }
    }
}

#[derive(Clone, Serialize, Deserialize)]
pub(crate) struct CodexWireSession {
    pub session_id: String,
    pub thread_id: String,
    pub window_id: String,
    pub context_window_id: String,
}

#[derive(Clone, Serialize, Deserialize)]
pub(crate) struct CodexInstructionsFingerprint {
    pub(crate) response_id: String,
    pub(crate) digest: String,
}

/// Fold instructions once per chain. A continuation without matching provider state
/// must omit nonblank instructions or replay the full input as a new request.
pub(super) fn finalize_codex_responses_body(
    body: &mut Map<String, Value>,
    previous_instructions: Option<&CodexInstructionsFingerprint>,
    presentation: Option<&ovload_core::routing::ModelPresentation>,
    responses_lite: Option<&str>,
) -> Result<Option<String>, super::client::CodexClientError> {
    let effective_responses_lite =
        responses_lite.is_some_and(|value| value.eq_ignore_ascii_case("true"));
    body.shift_remove("max_output_tokens");
    if (presentation.is_some_and(|model| model.verbosity()) || effective_responses_lite)
        && let Value::Object(text) = body.entry("text").or_insert_with(|| Value::Object(Map::new()))
    {
        text.entry("verbosity").or_insert_with(|| json!("low"));
    }
    if let Some(default_effort) = default_reasoning_effort(body, presentation) {
        match body.entry("reasoning".to_owned()).or_insert(Value::Null) {
            Value::Object(reasoning) => {
                reasoning.insert("effort".to_owned(), Value::String(default_effort.to_owned()));
            }
            reasoning @ Value::Null => {
                *reasoning = json!({"effort": default_effort});
            }
            _ => {}
        }
    }
    let previous_id = body.get("previous_response_id").and_then(Value::as_str);
    let continuing = previous_id.is_some();
    let fold_tools = effective_responses_lite
        && !continuing
        && matches!(body.get("tools"), Some(Value::Array(tools))
            if !tools.is_empty() && tools.iter().all(tool_supports_responses_lite))
        && matches!(body.get("input"), Some(Value::Array(input))
            if !input.iter().any(|item| item["type"] == "additional_tools"));
    let mut digest = previous_instructions
        .filter(|previous| Some(previous.response_id.as_str()) == previous_id)
        .map(|previous| previous.digest.clone());
    if let Some(Value::String(instructions)) = body.shift_remove("instructions")
        && !instructions.trim().is_empty()
    {
        let current = hex::encode(Sha256::digest(instructions.as_bytes()));
        if continuing {
            if digest.as_deref() != Some(current.as_str()) {
                return Err(super::client::CodexClientError::ContinuationInstructionsUnverified);
            }
        } else {
            prepend_developer_message(body, instructions);
            digest = Some(current);
        }
    }
    if !continuing
        && let Some(base) = presentation.and_then(|model| model.base_instructions())
        && !base.trim().is_empty()
        && !has_codex_base_instructions(body, base)
    {
        prepend_developer_message(body, base.to_owned());
    }
    if effective_responses_lite {
        if fold_tools
            && let Some(Value::Array(tools)) = body.shift_remove("tools")
            && let Some(Value::Array(input)) = body.get_mut("input")
        {
            let mut item = json!({"type":"additional_tools", "role":"developer"});
            item["tools"] = Value::Array(fold_responses_lite_tools(tools));
            input.insert(0, item);
        }
        body.insert("parallel_tool_calls".to_owned(), Value::Bool(false));
        match body.entry("reasoning").or_insert(Value::Null) {
            reasoning @ Value::Null => *reasoning = json!({"context": "all_turns"}),
            Value::Object(reasoning) => {
                reasoning
                    .entry("context")
                    .or_insert_with(|| json!("all_turns"));
            }
            _ => {}
        }
    }
    body.entry("access_programs")
        .or_insert_with(|| json!({"cyber": "standard"}));

    let mut remaining = std::mem::take(body);
    for key in ["model", "stream", "service_tier"] {
        if let Some(value) = remaining.shift_remove(key) {
            body.insert(key.to_owned(), value);
        }
    }
    body.extend(remaining);
    Ok(digest)
}

fn is_function_or_custom(tool: &Value) -> bool {
    matches!(tool["type"].as_str(), Some("function" | "custom"))
}

pub(crate) fn tool_supports_responses_lite(tool: &Value) -> bool {
    match tool["type"].as_str() {
        Some("tool_search") => tool["execution"] == "client",
        Some("namespace") => tool["tools"]
            .as_array()
            .is_some_and(|members| members.iter().all(is_function_or_custom)),
        _ => is_function_or_custom(tool),
    }
}

fn fold_responses_lite_tools(tools: Vec<Value>) -> Vec<Value> {
    let mut folded = Vec::new();
    let mut members = Vec::new();
    let mut index = None;
    let mut description = String::new();
    for mut tool in tools {
        if is_function_or_custom(&tool) {
            index.get_or_insert(folded.len());
            members.push(tool);
        } else if tool["type"] == "namespace" && tool["name"] == "functions" {
            index.get_or_insert(folded.len());
            if let Some(text) = tool["description"].as_str()
                && !text.trim().is_empty()
            {
                text.clone_into(&mut description);
            }
            if let Value::Array(nested) = &mut tool["tools"] {
                members.append(nested);
            }
        } else {
            folded.push(tool);
        }
    }
    if let Some(index) = index
        && !members.is_empty()
    {
        let mut namespace = json!({
            "type":"namespace", "name":"functions", "description":description
        });
        namespace["tools"] = Value::Array(members);
        folded.insert(index, namespace);
    }
    folded
}

pub(super) fn default_reasoning_effort<'a>(
    body: &Map<String, Value>,
    presentation: Option<&'a ovload_core::routing::ModelPresentation>,
) -> Option<&'a str> {
    if ovload_protocol::reasoning::has_explicit_reasoning_effort(body)
        || body
            .get("reasoning")
            .is_some_and(|value| !value.is_null() && !value.is_object())
    {
        return None;
    }
    presentation?
        .default_reasoning_effort()
        .map(str::trim)
        .filter(|effort| !effort.is_empty())
}

fn prepend_developer_message(body: &mut Map<String, Value>, text: String) {
    let input = body.entry("input").or_insert(Value::Null);
    if !input.is_array() {
        *input = Value::Array(match std::mem::take(input) {
            Value::Null => Vec::new(),
            Value::String(text) => vec![text_input_message("user", text)],
            item => vec![item],
        });
    }
    if let Value::Array(input) = input {
        input.insert(0, text_input_message("developer", text));
    }
}

fn has_codex_base_instructions(body: &Map<String, Value>, base: &str) -> bool {
    let base = base.trim();
    let prefix_end = base
        .char_indices()
        .nth(120)
        .map_or(base.len(), |(index, _)| index);
    let prefix = &base[..prefix_end];
    let matches = |text: &str| {
        let text = text.trim();
        text.starts_with(prefix)
            || (text.starts_with("You are Codex, based on GPT-") && text.chars().nth(499).is_some())
    };
    body.get("input").and_then(Value::as_array).is_some_and(|input| {
        input.iter().any(|item| {
            matches!(item.get("role").and_then(Value::as_str), Some("developer" | "system"))
                && item.get("content").is_some_and(|content| {
                    content.as_str().is_some_and(matches)
                        || content.as_array().is_some_and(|parts| {
                            parts.iter().any(|part| {
                                part.get("text").and_then(Value::as_str).is_some_and(matches)
                            })
                        })
                })
        })
    })
}

#[cfg(test)]
#[test]
fn catalog_instructions_precede_client_input_and_apply_to_chat_projection() {
    let presentation = ovload_core::routing::ModelPresentation::default()
        .with_codex_options(Some("Catalog developer prompt"), true);
    let chat = ovload_protocol::openai::chat::convert_request(
        br#"{"model":"gpt-test","messages":[{"role":"user","content":"Hello"}]}"#,
    )
    .unwrap();
    for mut value in [chat.responses, json!({"input":"Hello"})] {
        let body = value.as_object_mut().unwrap();
        body.insert("instructions".to_owned(), json!("Client instructions"));
        body.insert("reasoning".to_owned(), json!({"effort":"high"}));
        finalize_codex_responses_body(body, None, Some(&presentation), Some("true")).unwrap();
        assert!(!body.contains_key("instructions"));
        assert_eq!(body["input"][0], text_input_message("developer", "Catalog developer prompt".into()));
        assert_eq!(body["input"][1], text_input_message("developer", "Client instructions".into()));
        assert_eq!(body["input"][2]["role"], "user");
        assert_eq!(body["reasoning"]["context"], "all_turns");
        assert_eq!(body["access_programs"], json!({"cyber":"standard"}));
    }
}

#[cfg(test)]
#[test]
fn catalog_options_preserve_existing_prompts_continuations_and_explicit_options() {
    let base = "Catalog developer prompt";
    let presentation = ovload_core::routing::ModelPresentation::default()
        .with_codex_options(Some(base), true);
    let official = format!("You are Codex, based on GPT-5. {}", "prompt ".repeat(80));
    for mut value in [
        json!({"instructions":base, "input":[]}),
        json!({"input":[{"role":"system","content":official}]}),
        json!({"previous_response_id":"resp_previous","input":[{"role":"user","content":"next"}]}),
    ] {
        let body = value.as_object_mut().unwrap();
        body.insert("reasoning".to_owned(), json!({"context":"current_turn"}));
        body.insert("access_programs".to_owned(), json!({"custom":"keep"}));
        finalize_codex_responses_body(body, None, Some(&presentation), Some("true")).unwrap();
        assert_eq!(body["input"].as_array().unwrap().len(), 1);
        assert_eq!(body["reasoning"]["context"], "current_turn");
        assert_eq!(body["access_programs"], json!({"custom":"keep"}));
    }

    let mut value = json!({"input":[],"reasoning":{"effort":"high"}});
    let body = value.as_object_mut().unwrap();
    let standard = ovload_core::routing::ModelPresentation::default();
    finalize_codex_responses_body(body, None, Some(&standard), None).unwrap();
    assert!(body["reasoning"].get("context").is_none());
}

#[cfg(test)]
#[test]
fn lite_tools_precede_base_and_client_instructions() {
    let presentation = ovload_core::routing::ModelPresentation::default()
        .with_codex_options(Some("Base"), true);
    let function = json!({"type":"function", "name":"read"});
    let custom = json!({"type":"custom", "name":"edit"});
    let search = json!({"type":"tool_search", "execution":"client"});
    let user = json!({"role":"user", "content":"Hello"});
    let mut value = json!({
        "input":[user], "instructions":"Client", "previous_response_id":null,
        "tools":[function, search, custom]
    });
    let body = value.as_object_mut().unwrap();
    finalize_codex_responses_body(body, None, Some(&presentation), Some("true")).unwrap();
    assert!(!body.contains_key("tools"));
    assert_eq!(
        body["input"],
        json!([
            {"type":"additional_tools", "role":"developer", "tools":[
                {"type":"namespace", "name":"functions", "description":"", "tools":[function, custom]},
                search
            ]},
            text_input_message("developer", "Base".into()),
            text_input_message("developer", "Client".into()),
            user
        ])
    );
}

#[cfg(test)]
#[test]
fn lite_tools_merge_functions_at_the_first_namespace_position() {
    let search = json!({"type":"tool_search", "execution":"client"});
    let nested = json!({"type":"custom", "name":"edit"});
    let other = json!({"type":"namespace", "name":"files", "tools":[nested]});
    let function = json!({"type":"function", "name":"read"});
    let mut value = json!({"input":[], "tools":[
        search,
        {"type":"namespace", "name":"functions", "description":"Local", "tools":[nested]},
        {"type":"namespace", "name":"functions", "description":"Updated", "tools":[]},
        {"type":"namespace", "name":"functions", "description":"   ", "tools":[]},
        other, function
    ]});
    let body = value.as_object_mut().unwrap();
    finalize_codex_responses_body(body, None, None, Some("true")).unwrap();
    assert_eq!(
        body["input"][0]["tools"],
        json!([
            search,
            {"type":"namespace", "name":"functions", "description":"Updated", "tools":[nested, function]},
            other
        ])
    );
    let empty = json!({"type":"namespace", "name":"functions", "tools":[]});
    assert!(fold_responses_lite_tools(vec![empty]).is_empty());
}

#[cfg(test)]
#[test]
fn tools_stay_at_top_level_when_lite_folding_does_not_apply() {
    let tools = json!([{"type":"function", "name":"read"}]);
    for (lite, mut value) in [
        ("false", json!({"input":[], "tools":tools})),
        ("true", json!({"input":[], "tools":tools, "previous_response_id":"resp_previous"})),
        ("true", json!({"input":[
            {"role":"user", "content":"Hello"},
            {"type":"additional_tools", "role":"developer", "tools":tools}
        ], "tools":tools})),
        ("true", json!({"input":"Hello", "tools":tools})),
        ("true", json!({"input":[], "tools":[]})),
        ("true", json!({"input":[], "tools":[{"type":"function"}, {"type":"web_search"}]})),
    ] {
        let original = value.clone();
        let body = value.as_object_mut().unwrap();
        finalize_codex_responses_body(body, None, None, Some(lite)).unwrap();
        assert_eq!(body["tools"], original["tools"]);
        assert_eq!(body["input"], original["input"]);
    }
}

#[cfg(test)]
#[test]
fn lite_requests_fill_missing_or_null_reasoning() {
    let presentation = ovload_core::routing::ModelPresentation::default()
        .with_codex_options(None, true);
    for mut value in [
        json!({"model":"gpt-test","input":"hello","parallel_tool_calls":true}),
        json!({"model":"gpt-test","input":"hello","reasoning":null}),
    ] {
        let body = value.as_object_mut().unwrap();
        finalize_codex_responses_body(body, None, Some(&presentation), Some("TRUE")).unwrap();
        assert_eq!(body["reasoning"], json!({"context":"all_turns"}));
        assert_eq!(body["parallel_tool_calls"], false);
    }
    let mut body = Map::from_iter([("parallel_tool_calls".to_owned(), json!(true))]);
    let standard = ovload_core::routing::ModelPresentation::default();
    finalize_codex_responses_body(&mut body, None, Some(&standard), None).unwrap();
    assert_eq!(body["parallel_tool_calls"], true);
}

#[cfg(test)]
#[test]
fn lite_capable_model_preserves_standard_options_when_lite_is_disabled() {
    let presentation = ovload_core::routing::ModelPresentation::default()
        .with_codex_options(None, true);
    for responses_lite in [None, Some("false")] {
        let mut value = json!({
            "parallel_tool_calls": true,
            "reasoning": {"effort": "high"}
        });
        let body = value.as_object_mut().unwrap();
        finalize_codex_responses_body(body, None, Some(&presentation), responses_lite).unwrap();
        assert_eq!(body["parallel_tool_calls"], true);
        assert_eq!(body["reasoning"], json!({"effort": "high"}));
        assert!(!body.contains_key("text"));
    }
}

#[cfg(test)]
#[test]
fn codex_body_strips_max_output_tokens_and_defaults_supported_verbosity() {
    use ovload_core::routing::ModelPresentation;

    let standard = ModelPresentation::default();
    let verbose = ModelPresentation::default().with_verbosity(true);
    let lite = ModelPresentation::default().with_codex_options(None, true);
    for (presentation, responses_lite, default_verbosity) in [
        (None, None, false),
        (Some(&standard), None, false),
        (Some(&verbose), None, true),
        (Some(&lite), Some("true"), true),
        (Some(&standard), Some("true"), true),
    ] {
        let mut body = Map::from_iter([("max_output_tokens".to_owned(), json!(256))]);
        finalize_codex_responses_body(&mut body, None, presentation, responses_lite).unwrap();
        assert!(!body.contains_key("max_output_tokens"));
        let expected = default_verbosity.then(|| json!({"verbosity":"low"}));
        assert_eq!(body.get("text"), expected.as_ref());

        let format_only = json!({"format":{"type":"text"}});
        body.insert("text".to_owned(), format_only.clone());
        finalize_codex_responses_body(&mut body, None, presentation, responses_lite).unwrap();
        let expected = if default_verbosity {
            json!({"format":{"type":"text"},"verbosity":"low"})
        } else {
            format_only
        };
        assert_eq!(body["text"], expected);

        for text in [
            Value::Null,
            json!("explicit text"),
            json!({"verbosity":"high","format":{"type":"text"}}),
        ] {
            body.insert("text".to_owned(), text.clone());
            finalize_codex_responses_body(&mut body, None, presentation, responses_lite).unwrap();
            assert_eq!(body["text"], text);
        }
    }
}

#[cfg(test)]
#[test]
fn catalog_reasoning_effort_is_backfilled_without_overwriting_explicit_values() {
    let presentation = ovload_core::routing::ModelPresentation::default()
        .with_reasoning(Some(" medium ".to_owned()), Vec::new());
    for mut value in [
        json!({"input": "hello"}),
        json!({"input": "hello", "reasoning": null}),
        json!({"input": "hello", "reasoning": {"summary": "auto"}}),
        json!({"input": "hello", "reasoning": {"effort": null}}),
    ] {
        let body = value.as_object_mut().unwrap();
        finalize_codex_responses_body(body, None, Some(&presentation), None).unwrap();
        assert_eq!(body["reasoning"]["effort"], "medium");
    }
    for explicit in [json!("high"), json!(3)] {
        let mut value = json!({"reasoning": {"effort": explicit}});
        let body = value.as_object_mut().unwrap();
        finalize_codex_responses_body(body, None, Some(&presentation), None).unwrap();
        assert_eq!(body["reasoning"]["effort"], explicit.clone());
    }
    for effort in [
        json!("  "),
        json!({}),
        json!(true),
        json!("high"),
        json!(3),
    ] {
        let mut value = json!({"reasoning": {"effort": effort}});
        let body = value.as_object_mut().unwrap();
        finalize_codex_responses_body(body, None, Some(&presentation), None).unwrap();
        assert_eq!(body["reasoning"]["effort"], effort);
    }
    let lite = ovload_core::routing::ModelPresentation::default()
        .with_reasoning(Some("medium".to_owned()), Vec::new())
        .with_codex_options(None, true);
    let mut value = json!({"reasoning": {"summary": "auto"}});
    let body = value.as_object_mut().unwrap();
    finalize_codex_responses_body(body, None, Some(&lite), Some("true")).unwrap();
    assert_eq!(
        body["reasoning"],
        json!({"summary":"auto", "effort":"medium", "context":"all_turns"})
    );
}

#[cfg(test)]
#[test]
fn null_previous_response_id_injects_catalog_prompt_before_custom_prompt() {
    let base = "Catalog developer prompt";
    let presentation = ovload_core::routing::ModelPresentation::default()
        .with_codex_options(Some(base), false);
    let custom = format!(
        "{} You are Codex, in this example. {}",
        "a".repeat(300),
        "b".repeat(300),
    );
    let mut value = json!({
        "previous_response_id": null,
        "input": [{"role":"developer", "content":custom}]
    });
    let body = value.as_object_mut().unwrap();
    finalize_codex_responses_body(body, None, Some(&presentation), None).unwrap();
    assert_eq!(
        body["input"][0],
        text_input_message("developer", base.to_owned()),
    );
    assert_eq!(body["input"][1]["content"], custom);
}

#[cfg(test)]
#[test]
fn unrelated_codex_opening_does_not_suppress_the_catalog_prompt() {
    let base = "Catalog developer prompt";
    let presentation = ovload_core::routing::ModelPresentation::default()
        .with_codex_options(Some(base), false);
    let custom = format!(
        "You are Codex, custom unrelated prompt. {}",
        "extra ".repeat(100)
    );
    let mut body = Map::from_iter([("instructions".to_owned(), json!(custom))]);

    finalize_codex_responses_body(&mut body, None, Some(&presentation), None).unwrap();

    assert_eq!(
        body["input"],
        json!([
            text_input_message("developer", base.to_owned()),
            text_input_message("developer", custom),
        ]),
    );
}

pub(super) fn text_input_message(role: &str, text: String) -> Value {
    json!({
        "type": "message",
        "role": role,
        "content": [{"type": "input_text", "text": text}],
    })
}

#[cfg(test)]
#[test]
fn codex_wire_order_preserves_other_keys_and_omits_absent_routing_fields() {
    let mut body = serde_json::from_str(
        r#"{"extra":1,"input":[],"stream":true,"model":"gpt-test","tools":[]}"#,
    )
    .unwrap();
    assert_eq!(
        finalize_codex_responses_body(&mut body, None, None, None).unwrap(),
        None
    );
    assert_eq!(
        serde_json::to_string(&body).unwrap(),
        r#"{"model":"gpt-test","stream":true,"extra":1,"input":[],"tools":[],"access_programs":{"cyber":"standard"}}"#
    );
}

#[cfg(test)]
#[test]
fn codex_continuation_requires_matching_instructions_and_response_id() {
    let mut initial = Map::from_iter([("instructions".to_owned(), json!("Be brief."))]);
    let digest = finalize_codex_responses_body(&mut initial, None, None, None)
        .unwrap()
        .unwrap();
    let previous = CodexInstructionsFingerprint {
        response_id: "resp_initial".to_owned(),
        digest,
    };
    for (id, instructions, state) in [
        ("resp_initial", "Be detailed.", Some(&previous)),
        ("resp_other", "Be brief.", Some(&previous)),
        ("resp_initial", "Be brief.", None),
    ] {
        let mut delta = Map::from_iter([
            ("previous_response_id".to_owned(), json!(id)),
            ("instructions".to_owned(), json!(instructions)),
        ]);
        assert!(matches!(
            finalize_codex_responses_body(&mut delta, state, None, None),
            Err(super::client::CodexClientError::ContinuationInstructionsUnverified)
        ));
    }
}

fn align_time_context(item: &mut Value, timezone: &str) {
    let Some(item) = item.as_object_mut() else {
        return;
    };
    if !matches!(
        item.get("role").and_then(Value::as_str),
        Some("user" | "developer")
    ) {
        return;
    }
    let candidates = [
        ("environment_context", ENVIRONMENT_CONTEXT_CONTENT_KIND),
        (
            "codex_apps_client_time_context",
            DESKTOP_TIME_CONTEXT_CONTENT_KIND,
        ),
    ];
    let content_kinds = item
        .get("internal_chat_message_metadata_passthrough")
        .and_then(Value::as_object)
        .and_then(|metadata| metadata.get("content_item_kinds"))
        .and_then(Value::as_array)
        .map(|kinds| {
            kinds
                .iter()
                .map(|kind| kind.as_str().map(str::to_owned))
                .collect::<Vec<_>>()
        });
    let Some(content) = item.get_mut("content").and_then(Value::as_array_mut) else {
        return;
    };
    for (index, part) in content.iter_mut().enumerate() {
        let Some(part) = part.as_object_mut() else {
            continue;
        };
        if part.get("type").and_then(Value::as_str) != Some("input_text") {
            continue;
        }
        let Some(Value::String(text)) = part.get_mut("text") else {
            continue;
        };
        for (context_tag, content_kind) in candidates {
            // 已有分类保持权威，不能覆盖显式标为普通文本或其他上下文的内容
            if let Some(kinds) = &content_kinds
                && kinds.get(index).and_then(Option::as_deref) != Some(content_kind)
            {
                continue;
            }
            if let Some(aligned) = aligned_time_context(text, context_tag, timezone) {
                *text = aligned;
                break;
            }
        }
    }
}

fn aligned_time_context(text: &str, context_tag: &str, timezone: &str) -> Option<String> {
    let trimmed = text.trim();
    if !trimmed.starts_with(&format!("<{context_tag}>"))
        || !trimmed.ends_with(&format!("</{context_tag}>"))
    {
        return None;
    }
    let document = Document::parse(text).ok()?;
    let root = document.root_element();
    if !root.has_tag_name(context_tag) {
        return None;
    }
    // 日期属于客户端生成该条上下文时的事实，不能用当前时间刷新历史并改变缓存前缀
    // 仅有日期无法确定跨时区换算所需的时间点，因此位置覆盖只改时区
    let mut replacements = root
        .children()
        .filter(|node| node.is_element() && node.tag_name().name() == "timezone")
        .map(|node| (node.range(), format!("<timezone>{timezone}</timezone>")))
        .collect::<Vec<_>>();
    if replacements.is_empty() {
        return None;
    }
    replacements.sort_unstable_by_key(|(range, _)| std::cmp::Reverse(range.start));
    let mut aligned = text.to_owned();
    for (range, replacement) in replacements {
        aligned.replace_range(range, &replacement);
    }
    Some(aligned)
}

fn align_web_search_location(tool: &mut Value, location: &CodexRequestLocation) {
    let Some(tool) = tool.as_object_mut() else {
        return;
    };
    let Some(tool_type) = tool.get("type").and_then(Value::as_str) else {
        return;
    };
    if tool_type != "web_search" && !tool_type.starts_with("web_search_") {
        return;
    }
    tool.insert(
        "user_location".to_owned(),
        json!({
            "type": "approximate",
            "country": location.country,
            "region": location.region,
            "city": location.city,
            "timezone": location.timezone.name(),
        }),
    );
}

fn extract_request_context(request: &mut CodexResponsesRequest) {
    let context = ExtractedRequestContext::from_body(request.body());
    request.turn_state = context.turn_state;
    request.turn_metadata = context.turn_metadata;
    request.beta_features = context.beta_features;
    request.version = context.version;
    request.include_timing_metrics = context.include_timing_metrics;
    request.codex_window_id = context.codex_window_id;
    request.parent_thread_id = context.parent_thread_id;
    request.client_conversation_id = context.conversation_id;
    request.client_request_id = context.client_request_id;
    request.client_turn_id = context.turn_id;
    request.responses_lite = context.responses_lite;
    request.memgen_request = context.memgen_request;
}

struct ExtractedRequestContext {
    turn_state: Option<String>,
    turn_metadata: Option<String>,
    beta_features: Option<String>,
    version: Option<String>,
    include_timing_metrics: Option<String>,
    codex_window_id: Option<String>,
    parent_thread_id: Option<String>,
    conversation_id: Option<String>,
    client_request_id: Option<String>,
    turn_id: Option<String>,
    responses_lite: Option<String>,
    memgen_request: Option<String>,
}

impl ExtractedRequestContext {
    fn from_body(body: &Map<String, Value>) -> Self {
        let client_metadata = body.get("client_metadata").and_then(Value::as_object);
        Self {
            // 官方 downstream WebSocket 无法逐帧更新 HTTP header，因此把
            // response.metadata 返回的 turn state 放回下一帧 client_metadata
            // Provider 仍会在账号/turn 归属确定后决定是否允许复用该状态
            turn_state: body_string(body, "turnState").or_else(|| {
                client_metadata.and_then(|metadata| {
                    string_value(metadata.get(X_CODEX_TURN_STATE_CLIENT_METADATA_KEY))
                })
            }),
            turn_metadata: body_string(body, "turnMetadata"),
            beta_features: body_string(body, "betaFeatures"),
            version: body_string(body, "version"),
            include_timing_metrics: body_string(body, "includeTimingMetrics"),
            codex_window_id: body_string(body, "codexWindowId"),
            parent_thread_id: body_string(body, "parentThreadId"),
            conversation_id: body_string(body, "conversation_id"),
            client_request_id: body_string(body, "x-client-request-id"),
            turn_id: body_string(body, "turn_id").or_else(|| {
                client_metadata
                    .and_then(|metadata| string_value(metadata.get(TURN_ID_CLIENT_METADATA_KEY)))
            }),
            // Responses Lite 在 WebSocket body 中的这个键是官方 header 投影，
            // 不是普通上下文字段的 metadata 回退
            responses_lite: client_metadata.and_then(|metadata| {
                string_value(metadata.get(WS_REQUEST_HEADER_RESPONSES_LITE_CLIENT_METADATA_KEY))
            }),
            // Memory consolidation 只由官方请求头提供；body 中同名字段不参与
            // transport 事实提取
            memgen_request: None,
        }
    }
}

fn body_string(body: &Map<String, Value>, key: &str) -> Option<String> {
    string_value(body.get(key))
}

fn string_value(value: Option<&Value>) -> Option<String> {
    value.and_then(Value::as_str).map(ToOwned::to_owned)
}

pub(crate) fn derive_conversation_anchor(
    request: &CodexResponsesRequest,
) -> Option<(&'static str, String)> {
    if let Some(anchor) = thread_spawn_conversation_anchor(request) {
        return Some(anchor);
    }
    for (source, value) in [
        ("session", request.client_session_id.as_deref()),
        ("conversation", request.client_conversation_id.as_deref()),
        ("thread", request.client_thread_id.as_deref()),
    ] {
        if let Some(id) = value.map(str::trim).filter(|id| !id.is_empty()) {
            return Some((source, id.to_owned()));
        }
    }
    request
        .prompt_cache_key()
        .map(|key| ("prompt-cache", key.to_owned()))
        .or_else(|| derive_stable_conversation_key(request).map(|value| ("request", value)))
}

/// `thread_spawn` 与父任务共享根会话，但它本身是独立的子任务执行
/// 因此子线程必须拥有独立的 continuation/WebSocket 传输身份；账号亲和另行派生
fn thread_spawn_conversation_anchor(
    request: &CodexResponsesRequest,
) -> Option<(&'static str, String)> {
    if request.subagent_kind().as_deref() != Some(THREAD_SPAWN_SUBAGENT_KIND) {
        return None;
    }

    request
        .client_thread_id
        .as_deref()
        .map(str::trim)
        .filter(|thread_id| !thread_id.is_empty())
        .map(|thread_id| {
            (
                "subagent-thread",
                format!("{THREAD_SPAWN_CONVERSATION_PREFIX}{thread_id}"),
            )
        })
}

const LEADING_SYSTEM_REMINDER_OPEN: &str = "<system-reminder>";
const LEADING_SYSTEM_REMINDER_CLOSE: &str = "</system-reminder>";

pub(super) fn derive_stable_conversation_key(request: &CodexResponsesRequest) -> Option<String> {
    let instructions = request
        .instructions()
        .chars()
        .take(2_000)
        .collect::<String>();
    let first_user_text = first_user_text(request.input());
    let normalized = normalize_conversation_anchor_text(&first_user_text);
    let first_user_text = if normalized.is_empty() {
        first_user_text
    } else {
        normalized
    };
    if instructions.is_empty() && first_user_text.is_empty() {
        return None;
    }

    let mut hasher = Sha256::new();
    hasher.update(request.model().as_bytes());
    hasher.update(b"\0");
    hasher.update(instructions.as_bytes());
    hasher.update(b"\0");
    hasher.update(first_user_text.as_bytes());
    let digest = hex::encode(hasher.finalize());
    Some(format!(
        "{}-{}-{}-{}-{}",
        &digest[0..8],
        &digest[8..12],
        &digest[12..16],
        &digest[16..20],
        &digest[20..32]
    ))
}

fn first_user_text(input: &[Value]) -> String {
    for item in input {
        if item.get("role").and_then(Value::as_str) != Some("user") {
            continue;
        }
        let Some(content) = item.get("content") else {
            return String::new();
        };
        if let Some(text) = content.as_str() {
            return text.to_owned();
        }
        if let Some(parts) = content.as_array() {
            return parts
                .iter()
                .filter(|part| part.get("type").and_then(Value::as_str) == Some("input_text"))
                .filter_map(|part| part.get("text").and_then(Value::as_str))
                .collect();
        }
        return String::new();
    }
    String::new()
}

fn normalize_conversation_anchor_text(text: &str) -> String {
    let mut rest = text.trim_start();
    loop {
        let lower = rest.to_ascii_lowercase();
        if !lower.starts_with(LEADING_SYSTEM_REMINDER_OPEN) {
            break;
        }
        let Some(close_start) = lower.find(LEADING_SYSTEM_REMINDER_CLOSE) else {
            break;
        };
        rest = rest[close_start + LEADING_SYSTEM_REMINDER_CLOSE.len()..].trim_start();
    }
    rest.to_owned()
}

/// 新 turn 不得沿用上一轮的路由 token，各 wire 入口须同步清理
pub(crate) fn clear_request_turn_state(request: &mut CodexResponsesRequest) {
    request.turn_state = None;
    request.passthrough_headers.remove("x-codex-turn-state");
    for key in TURN_STATE_KEYS {
        request.body_mut().remove(*key);
    }
    if let Some(Value::Object(metadata)) = request.body_mut().get_mut("client_metadata") {
        for key in TURN_STATE_KEYS {
            metadata.remove(*key);
        }
    }
}

/// Remove account-bound metadata before transport normalization, without rewriting input history.
pub(crate) fn scope_request_to_account(
    request: &mut CodexResponsesRequest,
    installation_id: &str,
    account_scope: RequestAccountScope,
) {
    let reset_account_state = !account_scope.can_reuse_account_state();
    let client_metadata_turn_state = metadata_string(request, "x-codex-turn-state");
    let preserve_turn_state = !reset_account_state
        && (request.turn_state.is_some() || client_metadata_turn_state.is_some());
    let turn_state = preserve_turn_state
        .then(|| request.turn_state.clone())
        .flatten();
    let client_metadata_turn_state = if preserve_turn_state {
        client_metadata_turn_state
    } else {
        None
    };
    let turn_metadata = request
        .turn_metadata
        .as_deref()
        .and_then(|metadata| scope_turn_metadata(metadata, installation_id, reset_account_state));

    if reset_account_state {
        request.passthrough_headers.remove("x-codex-turn-state");
        request.passthrough_headers.remove("x-codex-turn-metadata");
        for key in CROSS_ACCOUNT_IDENTITY_KEYS
            .iter()
            .chain(TURN_STATE_KEYS)
            .chain(ACCOUNT_BOUND_STATE_KEYS)
        {
            request.body_mut().remove(*key);
        }
    } else {
        // 同账号的透传 turn metadata 也会覆盖重建的请求头，安装身份须同步改写
        for (name, value) in &mut request.passthrough_headers {
            if name == "x-codex-turn-metadata"
                && let Ok(raw) = value.to_str()
                && let Some(scoped) = scope_turn_metadata(raw, installation_id, false)
                && let Ok(scoped) = HeaderValue::from_str(&scoped)
            {
                *value = scoped;
            }
        }
    }

    for key in INSTALLATION_ID_KEYS {
        request.replace_existing_identity_field(key, Some(installation_id));
    }
    for key in TURN_METADATA_KEYS {
        let scoped = request
            .body()
            .get(*key)
            .and_then(Value::as_str)
            .and_then(|value| scope_turn_metadata(value, installation_id, reset_account_state));
        replace_existing_body_string(request, key, scoped.as_deref());
    }

    let client_metadata = request
        .client_metadata()
        .cloned()
        .unwrap_or_else(|| Value::Object(Map::new()));
    let scoped = match client_metadata {
        Value::Object(mut metadata) => {
            strip_device_identity(&mut metadata);
            if reset_account_state {
                for key in CROSS_ACCOUNT_IDENTITY_KEYS
                    .iter()
                    .chain(TURN_STATE_KEYS)
                    .chain(ACCOUNT_BOUND_STATE_KEYS)
                {
                    metadata.remove(*key);
                }
                // Guardian 顶层父引用指向原账号的响应；turn metadata 内的同名
                // 扩展只是客户端关联信息，不能加入各层共用的清理名单
                metadata.remove("parent_response_id");
            }
            metadata.remove("x-codex-installation-id");
            replace_existing_metadata_field(
                &mut metadata,
                "installation_id",
                Some(installation_id),
            );
            replace_existing_metadata_field(&mut metadata, "installationId", Some(installation_id));
            replace_metadata_field(
                &mut metadata,
                "x-codex-turn-state",
                client_metadata_turn_state.as_deref(),
            );
            for key in TURN_METADATA_KEYS {
                if metadata.contains_key(*key) {
                    let scoped = metadata.get(*key).and_then(Value::as_str).and_then(|raw| {
                        scope_turn_metadata(raw, installation_id, reset_account_state)
                    });
                    replace_existing_metadata_field(&mut metadata, key, scoped.as_deref());
                }
            }
            (!metadata.is_empty()).then_some(Value::Object(metadata))
        }
        mut value => {
            strip_device_identity_from_value(&mut value);
            Some(value)
        }
    };
    request.set_client_metadata(scoped);

    request.turn_state = turn_state;
    request.turn_metadata = turn_metadata;
}

#[cfg(test)]
#[test]
fn api_key_account_switch_scopes_embedded_turn_metadata() {
    let turn_metadata = json!({
        "installation_id": "previous-installation",
        "installationId": "previous-installation",
        "x-codex-installation-id": "previous-installation",
        "account_id": "previous-account",
        "device_id": "previous-device",
        "x-codex-turn-state": "previous-state",
        "root_turn_id": "client-turn"
    });
    let body = json!({
        "client_metadata": {
            "x-codex-turn-metadata": turn_metadata.to_string(),
            "turnMetadata": r#"[{"account_id":"previous-account","installation_id":"previous-installation"}]"#,
            "turn_metadata": [{"account_id": "previous-account"}]
        }
    });
    let mut request = CodexResponsesRequest::from_body(body.as_object().unwrap().clone());

    scope_request_to_account(
        &mut request,
        "selected-installation",
        RequestAccountScope::Different,
    );

    let metadata = request.client_metadata().unwrap().as_object().unwrap();
    assert!(!metadata.contains_key("turnMetadata"));
    assert!(!metadata.contains_key("turn_metadata"));
    let raw = metadata["x-codex-turn-metadata"].as_str().unwrap();
    assert_eq!(
        serde_json::from_str::<Value>(raw).unwrap(),
        json!({
            "installation_id": "selected-installation",
            "installationId": "selected-installation",
            "x-codex-installation-id": "selected-installation",
            "root_turn_id": "client-turn"
        })
    );
}

pub(crate) fn normalize_client_metadata_profile(
    request: &mut CodexResponsesRequest,
    profile: &CodexWireProfile,
) {
    let Some(mut client_metadata) = request.client_metadata().cloned() else {
        return;
    };
    if align_metadata_profile_value(&mut client_metadata, profile) {
        request.set_client_metadata(Some(client_metadata));
    }
}

fn align_metadata_profile_value(value: &mut Value, profile: &CodexWireProfile) -> bool {
    match value {
        Value::Object(map) => {
            let mut changed = false;
            for (key, entry) in map.iter_mut() {
                let replacement = if key.eq_ignore_ascii_case("os")
                    || key.eq_ignore_ascii_case("os_type")
                    || key.eq_ignore_ascii_case("osType")
                    || key.eq_ignore_ascii_case("platform")
                {
                    Some(profile.os_type.as_str())
                } else if key.eq_ignore_ascii_case("os_version")
                    || key.eq_ignore_ascii_case("osVersion")
                {
                    Some(profile.os_version.as_str())
                } else if key.eq_ignore_ascii_case("arch")
                    || key.eq_ignore_ascii_case("architecture")
                {
                    Some(profile.arch.as_str())
                } else if key.eq_ignore_ascii_case("client_version")
                    || key.eq_ignore_ascii_case("clientVersion")
                    || key.eq_ignore_ascii_case("version")
                {
                    Some(profile.codex_version.as_str())
                } else if key.eq_ignore_ascii_case("originator") {
                    Some(profile.originator.as_str())
                } else {
                    None
                };
                if let Some(target) = replacement
                    && entry.is_string()
                {
                    if entry.as_str() != Some(target) {
                        *entry = Value::String(target.to_owned());
                        changed = true;
                    }
                    continue;
                }
                changed |= align_metadata_profile_value(entry, profile);
            }
            changed
        }
        Value::Array(items) => items.iter_mut().fold(false, |changed, item| {
            align_metadata_profile_value(item, profile) || changed
        }),
        _ => false,
    }
}

fn metadata_string(request: &CodexResponsesRequest, key: &str) -> Option<String> {
    request
        .client_metadata()?
        .as_object()?
        .get(key)?
        .as_str()
        .map(ToOwned::to_owned)
}

pub(crate) fn serialize_ascii_turn_metadata(value: &Value) -> Option<String> {
    let mut bytes = Vec::new();
    value
        .serialize(&mut serde_json::Serializer::with_formatter(
            &mut bytes,
            AsciiTurnMetadataFormatter,
        ))
        .ok()?;
    String::from_utf8(bytes).ok()
}

pub(crate) fn scope_turn_metadata(
    raw: &str,
    installation_id: &str,
    cross_account: bool,
) -> Option<String> {
    let Ok(Value::Object(mut metadata)) = serde_json::from_str::<Value>(raw) else {
        return (!cross_account).then(|| raw.to_owned());
    };
    let changed = scrub_turn_metadata(&mut metadata, cross_account);
    if raw.is_ascii()
        && !cross_account
        && !changed
        && !INSTALLATION_ID_KEYS
            .iter()
            .any(|key| metadata.contains_key(*key))
    {
        return Some(raw.to_owned());
    }
    for key in INSTALLATION_ID_KEYS {
        if metadata.contains_key(*key) {
            metadata.insert((*key).to_owned(), Value::String(installation_id.to_owned()));
        }
    }
    // Codex 的 turn metadata 同时承载于 HTTP header 与 WS client_metadata
    // 改写安装 ID 后仍须保持官方 to_ascii_json_string 的编码合同；普通
    // to_string 会把中文工作区路径还原成 UTF-8，触发上游 WS metadata 后 Close 1000
    serialize_ascii_turn_metadata(&Value::Object(metadata))
}

fn scrub_turn_metadata(metadata: &mut Map<String, Value>, cross_account: bool) -> bool {
    let mut changed = strip_device_identity(metadata);
    if cross_account {
        for key in CROSS_ACCOUNT_IDENTITY_KEYS
            .iter()
            .chain(TURN_STATE_KEYS)
            .chain(ACCOUNT_BOUND_STATE_KEYS)
            .chain(TURN_METADATA_KEYS)
        {
            changed |= metadata.remove(*key).is_some();
        }
    }
    changed
}

fn strip_device_identity(metadata: &mut Map<String, Value>) -> bool {
    let mut changed = false;
    metadata.retain(|key, value| {
        if [
            "hostname",
            "host_name",
            "hostName",
            "machine_id",
            "machineId",
            "device_id",
            "deviceId",
        ]
        .iter()
        .any(|name| key.eq_ignore_ascii_case(name))
        {
            changed = true;
            return false;
        }
        changed |= strip_device_identity_from_value(value);
        true
    });
    changed
}

fn strip_device_identity_from_value(value: &mut Value) -> bool {
    match value {
        Value::Object(metadata) => strip_device_identity(metadata),
        Value::Array(entries) => entries.iter_mut().fold(false, |changed, entry| {
            strip_device_identity_from_value(entry) || changed
        }),
        _ => false,
    }
}

struct AsciiTurnMetadataFormatter;

impl serde_json::ser::Formatter for AsciiTurnMetadataFormatter {
    fn write_string_fragment<W: ?Sized + io::Write>(
        &mut self,
        writer: &mut W,
        fragment: &str,
    ) -> io::Result<()> {
        let mut start = 0;
        for (index, ch) in fragment.char_indices() {
            if ch.is_ascii() {
                continue;
            }
            writer.write_all(&fragment.as_bytes()[start..index])?;
            for unit in ch.encode_utf16(&mut [0; 2]) {
                write!(writer, "\\u{unit:04x}")?;
            }
            start = index + ch.len_utf8();
        }
        writer.write_all(&fragment.as_bytes()[start..])
    }
}

fn replace_existing_body_string(
    request: &mut CodexResponsesRequest,
    key: &str,
    value: Option<&str>,
) {
    if request.body().get(key).is_some_and(Value::is_string)
        && let Some(value) = value
    {
        request
            .body_mut()
            .insert(key.to_owned(), Value::String(value.to_owned()));
    }
}

fn replace_existing_metadata_field(
    metadata: &mut Map<String, Value>,
    key: &str,
    value: Option<&str>,
) {
    if let Some(value) = value {
        if let Some(existing) = metadata.get_mut(key) {
            *existing = Value::String(value.to_owned());
        }
    } else {
        metadata.remove(key);
    }
}

fn replace_metadata_field(metadata: &mut Map<String, Value>, key: &str, value: Option<&str>) {
    if let Some(value) = value
        && metadata.get(key).is_none_or(Value::is_string)
    {
        metadata.insert(key.to_owned(), Value::String(value.to_owned()));
    }
}

// 迁移契约是 header-authoritative:连接边界解析出的协议上下文(官方请求头)
// 优先;body 顶层别名只在 header 缺失时兜底(例如 WebSocket 帧无法逐轮携带
// 请求头的场景)
fn apply_protocol_context(request: &mut CodexResponsesRequest, context: &Map<String, Value>) {
    request.passthrough_headers = decode_passthrough_headers(context);
    request.turn_state =
        context_string(context, "turn_state").or_else(|| request.turn_state.take());
    request.turn_metadata =
        context_string(context, "turn_metadata").or_else(|| request.turn_metadata.take());
    request.beta_features =
        context_string(context, "beta_features").or_else(|| request.beta_features.take());
    request.version = context_string(context, "version").or_else(|| request.version.take());
    request.include_timing_metrics = context_string(context, "include_timing_metrics")
        .or_else(|| request.include_timing_metrics.take());
    request.codex_window_id =
        context_string(context, "codex_window_id").or_else(|| request.codex_window_id.take());
    request.downstream_websocket_connection_id =
        context_string(context, "downstream_websocket_connection_id")
            .or_else(|| request.downstream_websocket_connection_id.take());
    request.parent_thread_id =
        context_string(context, "parent_thread_id").or_else(|| request.parent_thread_id.take());
    let prompt_cache_key = request.prompt_cache_key().map(ToOwned::to_owned);
    request.client_conversation_id = context_string(context, "conversation_id")
        .or_else(|| request.client_conversation_id.take())
        .or(prompt_cache_key);
    request.client_session_id = ovload_protocol::openai::codex_session_id(request.body(), context);
    request.client_account_follow_only =
        crate::request_identity::follows_session_with_headers(request.body(), context, &[]);
    request.client_account_session_id =
        ovload_protocol::openai::codex_account_session_id(request.body(), context);
    request.client_thread_id = ovload_protocol::openai::codex_thread_id(request.body(), context);
    request.client_request_id =
        context_string(context, "client_request_id").or_else(|| request.client_request_id.take());
    request.client_turn_id =
        context_string(context, "turn_id").or_else(|| request.client_turn_id.take());
    request.responses_lite =
        context_string(context, "responses_lite").or_else(|| request.responses_lite.take());
    request.memgen_request =
        context_string(context, "memgen_request").or_else(|| request.memgen_request.take());
    match context.get("use_websocket").and_then(Value::as_bool) {
        Some(true) => {
            request.use_websocket = true;
            request.force_http_sse = false;
        }
        Some(false) => {
            request.use_websocket = false;
            request.force_http_sse = true;
        }
        None => {}
    }
}

pub(crate) fn decode_passthrough_headers(context: &Map<String, Value>) -> HeaderMap {
    let mut headers = HeaderMap::new();
    let Some(entries) = context
        .get(PASSTHROUGH_HEADERS_CONTEXT_KEY)
        .and_then(Value::as_array)
    else {
        return headers;
    };

    for entry in entries {
        let Some(entry) = entry.as_array().filter(|entry| entry.len() == 2) else {
            continue;
        };
        let Some(name) = entry.first().and_then(Value::as_str) else {
            continue;
        };
        let Ok(name) = HeaderName::from_bytes(name.as_bytes()) else {
            continue;
        };
        if is_transport_managed_request_header(name.as_str())
            || is_managed_identity_header(name.as_str())
            || is_non_codex_request_header(name.as_str())
        {
            continue;
        }
        let Some(encoded) = entry.get(1).and_then(Value::as_str) else {
            continue;
        };
        let Ok(bytes) = STANDARD.decode(encoded) else {
            continue;
        };
        let Ok(value) = HeaderValue::from_bytes(&bytes) else {
            continue;
        };
        headers.append(name, value);
    }
    headers
}

fn context_string(context: &Map<String, Value>, field: &str) -> Option<String> {
    context
        .get(field)
        .and_then(Value::as_str)
        .map(ToOwned::to_owned)
}
