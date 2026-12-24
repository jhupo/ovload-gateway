use std::{borrow::Cow, collections::BTreeSet, fmt::Write as _};

use serde_json::{Map, Value, json};
use sha2::{Digest as _, Sha256};

use super::{ConversionError, MAX_ITEMS};

pub struct ChatRequest {
    pub responses: Value,
    pub model: String,
    pub stream: bool,
    pub include_usage: bool,
}

pub fn convert_request(body: &[u8]) -> Result<ChatRequest, ConversionError> {
    let value: Value = serde_json::from_slice(body).map_err(|_| ConversionError::InvalidRequest)?;
    let object = object(&value)?;
    project_request(object, false)
}

/// Project known fields for routing while the HTTP boundary retains relay extensions.
pub fn project_http_request(object: &Map<String, Value>) -> Result<ChatRequest, ConversionError> {
    project_request(object, true)
}

fn project_request(
    object: &Map<String, Value>,
    allow_extensions: bool,
) -> Result<ChatRequest, ConversionError> {
    if !allow_extensions {
        keys(
            object,
            &[
                "model",
                "messages",
                "stream",
                "stream_options",
                "n",
                "max_tokens",
                "max_completion_tokens",
                "temperature",
                "top_p",
                "tools",
                "tool_choice",
                "parallel_tool_calls",
                "reasoning_effort",
                "response_format",
                "service_tier",
                "metadata",
                "store",
                // Accepted SDK options that this directional adapter does not implement.
                "user",
                "frequency_penalty",
                "presence_penalty",
                "seed",
                "stop",
                "logprobs",
                "top_logprobs",
                "logit_bias",
                "prediction",
                "modalities",
                "audio",
                "max_output_tokens",
            ],
        )?;
    }
    let model = string(object.get("model"))?;
    if model.len() > 256 || model.trim() != model || model.chars().any(char::is_control) {
        return Err(ConversionError::InvalidRequest);
    }
    let stream = boolean(object.get("stream"))?.unwrap_or(false);
    if object.get("n").is_some_and(|n| n.as_u64() != Some(1)) {
        return Err(ConversionError::InvalidRequest);
    }
    let include_usage = match object.get("stream_options") {
        None | Some(Value::Null) => false,
        Some(options) if stream => {
            let options = self::object(options)?;
            if !allow_extensions {
                keys(options, &["include_usage"])?;
            }
            boolean(options.get("include_usage"))?.unwrap_or(false)
        }
        _ => return Err(ConversionError::InvalidRequest),
    };
    let messages = object
        .get("messages")
        .and_then(Value::as_array)
        .ok_or(ConversionError::InvalidRequest)?;
    if messages.is_empty() || messages.len() > 256 {
        return Err(ConversionError::LimitExceeded);
    }
    let mut input = Vec::new();
    let mut calls = BTreeSet::new();
    let mut pending = BTreeSet::new();
    for message in messages {
        let message = self::object(message)?;
        if !allow_extensions {
            keys(message, &["role", "content", "tool_calls", "tool_call_id"])?;
        }
        let role = string(message.get("role"))?;
        if role == "tool" {
            if message.contains_key("tool_calls") {
                return Err(ConversionError::InvalidRequest);
            }
            let id = identifier(message.get("tool_call_id"))?;
            if !pending.remove(id) {
                return Err(ConversionError::InvalidRequest);
            }
            let id = shorten_call_id(id);
            let output = string_allow_empty(message.get("content"))?;
            input.push(json!({"type":"function_call_output", "call_id":id, "output":output}));
            continue;
        }
        if !matches!(role, "system" | "developer" | "user" | "assistant")
            || message.contains_key("tool_call_id")
        {
            return Err(ConversionError::InvalidRequest);
        }
        if !pending.is_empty() {
            return Err(ConversionError::InvalidRequest);
        }
        let content = message_content(message.get("content"), role, allow_extensions)?;
        if !content.is_empty() {
            input.push(json!({"type":"message","role":role,"content":content}));
        }
        if let Some(tools) = message.get("tool_calls") {
            if role != "assistant" {
                return Err(ConversionError::InvalidRequest);
            }
            let tools = tools.as_array().ok_or(ConversionError::InvalidRequest)?;
            if tools.is_empty() || tools.len() > MAX_ITEMS {
                return Err(ConversionError::LimitExceeded);
            }
            for tool in tools {
                let tool = self::object(tool)?;
                if !allow_extensions {
                    keys(tool, &["id", "type", "function"])?;
                }
                if string(tool.get("type"))? != "function" {
                    return Err(ConversionError::InvalidRequest);
                }
                let original_id = identifier(tool.get("id"))?;
                let id = shorten_call_id(original_id);
                if calls.len() >= MAX_ITEMS || !calls.insert(id.clone()) {
                    return Err(ConversionError::LimitExceeded);
                }
                pending.insert(original_id);
                let function = self::object(
                    tool.get("function")
                        .ok_or(ConversionError::InvalidRequest)?,
                )?;
                if !allow_extensions {
                    keys(function, &["name", "arguments"])?;
                }
                input.push(json!({"type":"function_call", "call_id":id, "name":function_name(function.get("name"))?, "arguments":string_allow_empty(function.get("arguments"))?}));
            }
        } else if content_is_missing(message.get("content")) {
            return Err(ConversionError::InvalidRequest);
        }
    }
    if !pending.is_empty() {
        return Err(ConversionError::InvalidRequest);
    }
    let mut responses = Map::from_iter([
        ("model".to_owned(), Value::String(model.to_owned())),
        ("input".to_owned(), Value::Array(input)),
        ("stream".to_owned(), Value::Bool(stream)),
    ]);
    for name in ["temperature", "top_p"] {
        if let Some(value) = object.get(name) {
            let number = value
                .as_f64()
                .filter(|number| number.is_finite())
                .ok_or(ConversionError::InvalidRequest)?;
            if !(0.0..=if name == "top_p" { 1.0 } else { 2.0 }).contains(&number) {
                return Err(ConversionError::InvalidRequest);
            }
            responses.insert(name.to_owned(), value.clone());
        }
    }
    if let Some(value) = object
        .get("max_completion_tokens")
        .or_else(|| object.get("max_tokens"))
    {
        if value.as_u64().filter(|n| *n > 0).is_none() {
            return Err(ConversionError::InvalidRequest);
        }
        responses.insert("max_output_tokens".to_owned(), value.clone());
    }
    for name in ["store", "parallel_tool_calls"] {
        if let Some(value) = boolean(object.get(name))? {
            responses.insert(name.to_owned(), Value::Bool(value));
        }
    }
    if let Some(value) = object.get("service_tier") {
        if !matches!(
            value.as_str(),
            Some("auto" | "default" | "flex" | "priority")
        ) {
            return Err(ConversionError::InvalidRequest);
        }
        responses.insert("service_tier".to_owned(), value.clone());
    }
    if let Some(metadata) = object.get("metadata") {
        let metadata = self::object(metadata)?;
        if metadata.len() > 16
            || metadata.iter().any(|(key, value)| {
                key.len() > 64 || value.as_str().is_none_or(|text| text.len() > 512)
            })
        {
            return Err(ConversionError::InvalidRequest);
        }
        responses.insert("metadata".to_owned(), Value::Object(metadata.clone()));
    }
    if let Some(effort) = object.get("reasoning_effort") {
        if !matches!(
            effort.as_str(),
            Some("none" | "minimal" | "low" | "medium" | "high" | "xhigh")
        ) {
            return Err(ConversionError::InvalidRequest);
        }
        responses.insert("reasoning".to_owned(), json!({"effort":effort}));
    }
    let mut names = BTreeSet::new();
    if let Some(tools) = object.get("tools") {
        let tools = tools.as_array().ok_or(ConversionError::InvalidRequest)?;
        if tools.len() > MAX_ITEMS {
            return Err(ConversionError::LimitExceeded);
        }
        let mut converted = Vec::new();
        for tool in tools {
            let tool = self::object(tool)?;
            if !allow_extensions {
                keys(tool, &["type", "function"])?;
            }
            if string(tool.get("type"))? != "function" {
                return Err(ConversionError::InvalidRequest);
            }
            let function = self::object(
                tool.get("function")
                    .ok_or(ConversionError::InvalidRequest)?,
            )?;
            if !allow_extensions {
                keys(function, &["name", "description", "parameters", "strict"])?;
            }
            let name = function_name(function.get("name"))?;
            if !names.insert(name.to_owned()) {
                return Err(ConversionError::InvalidRequest);
            }
            let mut converted_tool = function.clone();
            converted_tool.retain(|key, _| {
                matches!(
                    key.as_str(),
                    "name" | "description" | "parameters" | "strict"
                )
            });
            if function.get("description").is_some_and(|v| !v.is_string())
                || function.get("parameters").is_some_and(|v| !v.is_object())
            {
                return Err(ConversionError::InvalidRequest);
            }
            converted_tool.insert(
                "strict".to_owned(),
                Value::Bool(boolean(function.get("strict"))?.unwrap_or(false)),
            );
            converted_tool.insert("type".to_owned(), Value::String("function".to_owned()));
            converted.push(Value::Object(converted_tool));
        }
        responses.insert("tools".to_owned(), Value::Array(converted));
    }
    if let Some(choice) = object.get("tool_choice") {
        let converted = match choice.as_str() {
            Some("none" | "auto" | "required") => choice.clone(),
            Some(_) => return Err(ConversionError::InvalidRequest),
            None => {
                let choice = self::object(choice)?;
                if !allow_extensions {
                    keys(choice, &["type", "function"])?;
                }
                if string(choice.get("type"))? != "function" {
                    return Err(ConversionError::InvalidRequest);
                }
                let function = self::object(
                    choice
                        .get("function")
                        .ok_or(ConversionError::InvalidRequest)?,
                )?;
                if !allow_extensions {
                    keys(function, &["name"])?;
                }
                let name = function_name(function.get("name"))?;
                if !names.contains(name) {
                    return Err(ConversionError::InvalidRequest);
                }
                json!({"type":"function", "name":name})
            }
        };
        if names.is_empty() && converted != "none" {
            return Err(ConversionError::InvalidRequest);
        }
        responses.insert("tool_choice".to_owned(), converted);
    }
    if let Some(format) = object.get("response_format") {
        let format = self::object(format)?;
        if !allow_extensions {
            keys(format, &["type", "json_schema"])?;
        }
        let converted = match string(format.get("type"))? {
            "text" | "json_object" if !format.contains_key("json_schema") => {
                json!({"type":format["type"]})
            }
            "json_schema" => {
                let schema = self::object(
                    format
                        .get("json_schema")
                        .ok_or(ConversionError::InvalidRequest)?,
                )?;
                if !allow_extensions {
                    keys(schema, &["name", "description", "schema", "strict"])?;
                }
                function_name(schema.get("name"))?;
                if !schema.get("schema").is_some_and(Value::is_object)
                    || schema.get("description").is_some_and(|v| !v.is_string())
                {
                    return Err(ConversionError::InvalidRequest);
                }
                let mut converted = schema.clone();
                converted.retain(|key, _| {
                    matches!(key.as_str(), "name" | "description" | "schema" | "strict")
                });
                converted.insert("type".to_owned(), Value::String("json_schema".to_owned()));
                if let Some(strict) = boolean(schema.get("strict"))? {
                    converted.insert("strict".to_owned(), Value::Bool(strict));
                }
                Value::Object(converted)
            }
            _ => return Err(ConversionError::InvalidRequest),
        };
        responses.insert("text".to_owned(), json!({"format":converted}));
    }
    Ok(ChatRequest {
        responses: Value::Object(responses),
        model: model.to_owned(),
        stream,
        include_usage,
    })
}

#[cfg(test)]
#[test]
fn http_projection_accepts_nested_function_extensions() {
    let mut body = json!({"model":"test","messages":[{"role":"user","content":"Hi"}],
        "tools":[{"type":"function","function":{"name":"lookup","future_option":true}}]});
    let projection = project_http_request(body.as_object().unwrap()).unwrap();
    assert_eq!(projection.responses["tools"][0]["name"], "lookup");
    assert!(
        projection.responses["tools"][0]
            .get("future_option")
            .is_none()
    );
    assert!(convert_request(&serde_json::to_vec(&body).unwrap()).is_err());
    body["tools"][0]["function"]["name"] = Value::Null;
    assert!(project_http_request(body.as_object().unwrap()).is_err());
}

fn message_content(
    value: Option<&Value>,
    role: &str,
    allow_extensions: bool,
) -> Result<Vec<Value>, ConversionError> {
    match value {
        Some(Value::String(text)) => Ok(vec![json!({"type":text_part_type(role),"text":text})]),
        Some(Value::Array(parts)) => {
            if parts.is_empty() || parts.len() > 256 {
                return Err(ConversionError::LimitExceeded);
            }
            parts
                .iter()
                .map(|part| content_part(part, role, allow_extensions))
                .collect()
        }
        None | Some(Value::Null) if role == "assistant" => Ok(Vec::new()),
        _ => Err(ConversionError::InvalidRequest),
    }
}

fn text_part_type(role: &str) -> &'static str {
    if role == "assistant" {
        "output_text"
    } else {
        "input_text"
    }
}

fn content_part(
    part: &Value,
    role: &str,
    allow_extensions: bool,
) -> Result<Value, ConversionError> {
    let part = object(part)?;
    match string(part.get("type"))? {
        "text" => {
            if !allow_extensions {
                keys(part, &["type", "text"])?;
            }
            Ok(json!({"type":text_part_type(role),"text":string_allow_empty(part.get("text"))?}))
        }
        "input_audio" if role == "user" => {
            if !allow_extensions {
                keys(part, &["type", "input_audio"])?;
            }
            let audio = part
                .get("input_audio")
                .ok_or(ConversionError::InvalidRequest)?;
            if !allow_extensions {
                keys(object(audio)?, &["data", "format"])?;
            }
            let (data, format) =
                crate::openai::audio::input_audio(audio).ok_or(ConversionError::InvalidRequest)?;
            Ok(json!({"type":"input_audio","input_audio":{"data":data,"format":format}}))
        }
        "image_url" if role == "user" => {
            if !allow_extensions {
                keys(part, &["type", "image_url"])?;
            }
            let image = part
                .get("image_url")
                .ok_or(ConversionError::InvalidRequest)?;
            let (url, detail) = match image {
                Value::String(_) => (string(Some(image))?, None),
                Value::Object(image) => {
                    if !allow_extensions {
                        keys(image, &["url", "detail"])?;
                    }
                    (string(image.get("url"))?, image.get("detail"))
                }
                _ => return Err(ConversionError::InvalidRequest),
            };
            let mut converted = json!({"type":"input_image","image_url":url});
            if let Some(detail) = detail {
                let detail = string(Some(detail))?;
                if !matches!(detail, "auto" | "low" | "high" | "original") {
                    return Err(ConversionError::InvalidRequest);
                }
                converted["detail"] = json!(detail);
            }
            Ok(converted)
        }
        _ => Err(ConversionError::InvalidRequest),
    }
}

/// Encode the Responses payload used by the gateway as a streaming Chat request.
pub(super) fn responses_to_chat_request(
    body: &Map<String, Value>,
) -> Result<Value, ConversionError> {
    if ["previous_response_id", "conversation", "prompt"]
        .iter()
        .any(|key| body.get(*key).is_some_and(|value| !value.is_null()))
        || body.get("background").and_then(Value::as_bool) == Some(true)
    {
        return Err(ConversionError::InvalidRequest);
    }
    let mut messages = Vec::new();
    if let Some(instructions) = body.get("instructions").and_then(Value::as_str)
        && !instructions.is_empty()
    {
        messages.push(json!({"role":"developer", "content":instructions}));
    }
    match body.get("input") {
        Some(Value::String(text)) => messages.push(json!({"role":"user", "content":text})),
        Some(Value::Array(items)) => {
            for item in items {
                match item.get("type").and_then(Value::as_str) {
                    Some("message") | None => {
                        let role = string(item.get("role"))?;
                        if !matches!(role, "user" | "assistant" | "system" | "developer") {
                            return Err(ConversionError::InvalidRequest);
                        }
                        let content = match item.get("content") {
                            Some(text @ Value::String(_)) => text.clone(),
                            Some(Value::Array(parts)) => Value::Array(
                                parts
                                    .iter()
                                    .map(responses_content_part)
                                    .collect::<Result<_, _>>()?,
                            ),
                            _ => return Err(ConversionError::InvalidRequest),
                        };
                        messages.push(json!({"role":role, "content":content}));
                    }
                    Some("reasoning") => {}
                    Some("function_call") => {
                        if messages.last().and_then(|message| message["role"].as_str())
                            != Some("assistant")
                        {
                            messages.push(json!({"role":"assistant", "content":null}));
                        }
                        let message = messages.last_mut().ok_or(ConversionError::InvalidRequest)?;
                        let call = json!({
                            "type":"function", "id":string(item.get("call_id"))?,
                            "function":{"name":function_name(item.get("name"))?,
                                        "arguments":string_allow_empty(item.get("arguments"))?}
                        });
                        if let Some(calls) = message["tool_calls"].as_array_mut() {
                            calls.push(call);
                        } else {
                            message["tool_calls"] = json!([call]);
                        }
                    }
                    Some("function_call_output") => messages.push(json!({
                        "role":"tool", "tool_call_id":string(item.get("call_id"))?,
                        "content":string_allow_empty(item.get("output"))?
                    })),
                    _ => return Err(ConversionError::InvalidRequest),
                }
            }
        }
        _ => return Err(ConversionError::InvalidRequest),
    }
    let mut chat = json!({
        "model":string(body.get("model"))?, "messages":messages,
        "stream":true, "stream_options":{"include_usage":true}
    });
    for key in [
        "temperature",
        "top_p",
        "parallel_tool_calls",
        "service_tier",
        "store",
        "metadata",
        "user",
        "safety_identifier",
        "prompt_cache_key",
    ] {
        if let Some(value) = body.get(key) {
            chat[key] = value.clone();
        }
    }
    for (key, value) in [
        ("max_completion_tokens", body.get("max_output_tokens")),
        (
            "reasoning_effort",
            body.get("reasoning").and_then(|value| value.get("effort")),
        ),
    ] {
        if let Some(value) = value {
            chat[key] = value.clone();
        }
    }
    if let Some(tools) = body.get("tools").filter(|value| !value.is_null()) {
        let tools = tools.as_array().ok_or(ConversionError::InvalidRequest)?;
        let mut converted = Vec::with_capacity(tools.len());
        for tool in tools {
            let mut tool = object(tool)?.clone();
            if tool.shift_remove("type").as_ref().and_then(Value::as_str) != Some("function") {
                return Err(ConversionError::InvalidRequest);
            }
            converted.push(json!({"type":"function", "function":tool}));
        }
        chat["tools"] = Value::Array(converted);
    }
    if let Some(choice) = body.get("tool_choice").filter(|value| !value.is_null()) {
        chat["tool_choice"] = match choice.as_str() {
            Some("none" | "auto" | "required") => choice.clone(),
            _ if choice["type"] == "function" => json!({
                "type":"function", "function":{"name":function_name(choice.get("name"))?}
            }),
            _ => return Err(ConversionError::InvalidRequest),
        };
    }
    if let Some(format) = body.get("text").and_then(|value| value.get("format")) {
        chat["response_format"] = match format["type"].as_str() {
            Some("text" | "json_object") => format.clone(),
            Some("json_schema") => {
                let mut schema = object(format)?.clone();
                schema.shift_remove("type");
                json!({"type":"json_schema", "json_schema":schema})
            }
            _ => return Err(ConversionError::InvalidRequest),
        };
    }
    Ok(chat)
}

fn responses_content_part(part: &Value) -> Result<Value, ConversionError> {
    match part.get("type").and_then(Value::as_str) {
        Some("input_text" | "output_text" | "text") => {
            Ok(json!({"type":"text", "text":string_allow_empty(part.get("text"))?}))
        }
        Some("input_image") => {
            let mut image = json!({"url":string(part.get("image_url"))?});
            if let Some(detail) = part.get("detail") {
                image["detail"] = detail.clone();
            }
            Ok(json!({"type":"image_url", "image_url":image}))
        }
        Some("input_audio" | "refusal") => Ok(part.clone()),
        _ => Err(ConversionError::InvalidRequest),
    }
}

fn content_is_missing(value: Option<&Value>) -> bool {
    value.is_none_or(Value::is_null)
}
fn object(value: &Value) -> Result<&Map<String, Value>, ConversionError> {
    value.as_object().ok_or(ConversionError::InvalidRequest)
}
fn keys(object: &Map<String, Value>, allowed: &[&str]) -> Result<(), ConversionError> {
    if object.keys().any(|key| !allowed.contains(&key.as_str())) {
        Err(ConversionError::InvalidRequest)
    } else {
        Ok(())
    }
}
fn string(value: Option<&Value>) -> Result<&str, ConversionError> {
    string_allow_empty(value).and_then(|text| {
        if text.is_empty() {
            Err(ConversionError::InvalidRequest)
        } else {
            Ok(text)
        }
    })
}
fn string_allow_empty(value: Option<&Value>) -> Result<&str, ConversionError> {
    value
        .and_then(Value::as_str)
        .ok_or(ConversionError::InvalidRequest)
}
fn identifier(value: Option<&Value>) -> Result<&str, ConversionError> {
    let text = string(value)?;
    if !super::valid_tool_call_id(text) {
        Err(ConversionError::InvalidRequest)
    } else {
        Ok(text)
    }
}
pub(crate) fn shorten_call_id(id: &str) -> Cow<'_, str> {
    if id.len() <= 64 {
        Cow::Borrowed(id)
    } else {
        let mut shortened = String::from("call_");
        for byte in Sha256::digest(id.as_bytes()).iter().take(30) {
            write!(&mut shortened, "{byte:02x}").expect("writing to a String cannot fail");
        }
        shortened.truncate(64);
        Cow::Owned(shortened)
    }
}
fn function_name(value: Option<&Value>) -> Result<&str, ConversionError> {
    let text = string(value)?;
    if text.len() > 64
        || !text
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b == b'_' || b == b'-')
    {
        Err(ConversionError::InvalidRequest)
    } else {
        Ok(text)
    }
}
fn boolean(value: Option<&Value>) -> Result<Option<bool>, ConversionError> {
    value
        .map(|v| v.as_bool().ok_or(ConversionError::InvalidRequest))
        .transpose()
}
