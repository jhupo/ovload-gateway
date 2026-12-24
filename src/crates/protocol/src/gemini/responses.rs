//! OpenAI Responses API <-> Gemini `GenerateContentPayload` 显式双向纯转换器

use serde_json::{Value, json};

use super::{
    GeminiContent, GeminiFunctionCall, GeminiFunctionResponse, GeminiGenerationConfig, GeminiPart,
    GenerateContentPayload, ProtocolGeminiError,
};

/// 将 OpenAI `/v1/responses` 请求 JSON 转换为纯 `GenerateContentPayload`
pub fn request_to_generate_content(
    body: &Value,
) -> Result<GenerateContentPayload, ProtocolGeminiError> {
    let obj = body.as_object().ok_or(ProtocolGeminiError::InvalidRequest(
        "body must be JSON object",
    ))?;
    let model = obj
        .get("model")
        .and_then(Value::as_str)
        .unwrap_or_default()
        .to_owned();

    let mut system_instruction = obj
        .get("instructions")
        .and_then(Value::as_str)
        .filter(|s| !s.is_empty())
        .map(|s| GeminiContent {
            role: None,
            parts: vec![GeminiPart {
                text: Some(s.to_owned()),
                ..Default::default()
            }],
        });

    let mut contents = Vec::new();
    let mut call_names = std::collections::HashMap::new();
    match obj.get("input") {
        Some(Value::String(text)) => {
            contents.push(GeminiContent {
                role: Some("user".to_owned()),
                parts: vec![GeminiPart {
                    text: Some(text.clone()),
                    ..Default::default()
                }],
            });
        }
        Some(Value::Array(items)) => {
            for item in items {
                let item_type = item
                    .get("type")
                    .and_then(Value::as_str)
                    .unwrap_or("message");
                match item_type {
                    "function_call" => {
                        let id = item
                            .get("call_id")
                            .and_then(Value::as_str)
                            .map(str::to_owned);
                        let name = item
                            .get("name")
                            .and_then(Value::as_str)
                            .filter(|s| !s.is_empty())
                            .ok_or(ProtocolGeminiError::InvalidRequest("missing function name"))?
                            .to_owned();
                        let args_raw = item
                            .get("arguments")
                            .and_then(Value::as_str)
                            .unwrap_or("{}");
                        let args = if args_raw.is_empty() {
                            json!({})
                        } else {
                            serde_json::from_str::<Value>(args_raw).map_err(|_| {
                                ProtocolGeminiError::InvalidRequest("invalid function arguments")
                            })?
                        };
                        if !args.is_object() {
                            return Err(ProtocolGeminiError::InvalidRequest(
                                "function arguments must be an object",
                            ));
                        }
                        if let Some(id) = &id {
                            if call_names.insert(id.clone(), name.clone()).is_some() {
                                return Err(ProtocolGeminiError::InvalidRequest(
                                    "duplicate function call id",
                                ));
                            }
                        }
                        contents.push(GeminiContent {
                            role: Some("model".to_owned()),
                            parts: vec![GeminiPart {
                                function_call: Some(GeminiFunctionCall { id, name, args }),
                                ..Default::default()
                            }],
                        });
                    }
                    "function_call_output" => {
                        let id = item
                            .get("call_id")
                            .and_then(Value::as_str)
                            .map(str::to_owned);
                        let name = item
                            .get("name")
                            .and_then(Value::as_str)
                            .or_else(|| {
                                id.as_ref()
                                    .and_then(|id| call_names.get(id).map(String::as_str))
                            })
                            .ok_or(ProtocolGeminiError::InvalidRequest(
                                "unknown function result",
                            ))?
                            .to_owned();
                        let output_raw = item.get("output").and_then(Value::as_str).ok_or(
                            ProtocolGeminiError::InvalidRequest("unsupported function result"),
                        )?;
                        let output = serde_json::from_str::<Value>(output_raw)
                            .unwrap_or_else(|_| Value::String(output_raw.to_owned()));
                        let response = if output.is_object() {
                            output
                        } else {
                            json!({ "result": output })
                        };
                        contents.push(GeminiContent {
                            role: Some("user".to_owned()),
                            parts: vec![GeminiPart {
                                function_response: Some(GeminiFunctionResponse {
                                    id,
                                    name,
                                    response,
                                }),
                                ..Default::default()
                            }],
                        });
                    }
                    "reasoning" => {}
                    "message" => {
                        let role = item
                            .get("role")
                            .and_then(Value::as_str)
                            .ok_or(ProtocolGeminiError::InvalidRequest("missing message role"))?;
                        let parts = message_parts(&item["content"], role)?;
                        match role {
                            "system" | "developer" => system_instruction
                                .get_or_insert_with(GeminiContent::default)
                                .parts
                                .extend(parts),
                            "assistant" | "user" => contents.push(GeminiContent {
                                role: Some(
                                    if role == "assistant" { "model" } else { "user" }.to_owned(),
                                ),
                                parts,
                            }),
                            _ => {
                                return Err(ProtocolGeminiError::InvalidRequest(
                                    "unsupported message role",
                                ));
                            }
                        }
                    }
                    _ => {
                        return Err(ProtocolGeminiError::InvalidRequest(
                            "unsupported input item",
                        ));
                    }
                }
            }
        }
        _ => {
            return Err(ProtocolGeminiError::InvalidRequest("input is required"));
        }
    }

    validate_hosted_options(obj)?;
    let (tools, tool_config) = convert_tools(obj.get("tools"), obj.get("tool_choice"))?;
    let (response_mime_type, response_json_schema) =
        structured_output(body.pointer("/text/format"))?;

    Ok(GenerateContentPayload {
        model,
        contents,
        system_instruction,
        tools,
        tool_config,
        generation_config: Some(GeminiGenerationConfig {
            temperature: obj.get("temperature").and_then(Value::as_f64),
            top_p: obj.get("top_p").and_then(Value::as_f64),
            max_output_tokens: obj
                .get("max_output_tokens")
                .and_then(Value::as_u64)
                .and_then(|v| u32::try_from(v).ok()),
            response_mime_type,
            response_json_schema,
            ..Default::default()
        }),
        safety_settings: None,
    })
}

fn structured_output(
    format: Option<&Value>,
) -> Result<(Option<String>, Option<Value>), ProtocolGeminiError> {
    let Some(format) = format.filter(|format| !format.is_null()) else {
        return Ok((None, None));
    };
    let mime_type = || Some("application/json".to_owned());
    let invalid = || ProtocolGeminiError::InvalidRequest("invalid structured output format");
    match format["type"].as_str() {
        Some("text") => Ok((None, None)),
        Some("json_object") => Ok((mime_type(), None)),
        Some("json_schema") => {
            let schema = format
                .get("schema")
                .filter(|schema| schema.is_object())
                .ok_or_else(invalid)?;
            Ok((mime_type(), Some(schema.clone())))
        }
        _ => Err(invalid()),
    }
}

/// Check hosted operations before selecting an account or opening the response stream.
pub fn validate_hosted_options(
    obj: &serde_json::Map<String, Value>,
) -> Result<(), ProtocolGeminiError> {
    if obj.get("context_management").is_some_and(|v| !v.is_null())
        || obj
            .get("input")
            .and_then(Value::as_array)
            .is_some_and(|items| {
                items.iter().any(|item| {
                    matches!(
                        item["type"].as_str(),
                        Some("compaction_trigger" | "compaction")
                    )
                })
            })
    {
        return Err(ProtocolGeminiError::InvalidRequest(
            "context compaction is unavailable",
        ));
    }
    if let Some(tools) = obj.get("tools").filter(|v| !v.is_null()) {
        let invalid = || ProtocolGeminiError::InvalidRequest("unsupported tool configuration");
        for tool in tools.as_array().ok_or_else(invalid)? {
            match tool["type"].as_str() {
                Some("function") => {}
                Some("web_search" | "web_search_preview")
                    if tool.as_object().is_some_and(|o| o.len() == 1)
                        && obj.get("tool_choice").is_none_or(|v| {
                            v.is_null() || matches!(v.as_str(), Some("auto" | "none"))
                        }) => {}
                _ => return Err(invalid()),
            }
        }
    }
    Ok(())
}

fn message_parts(content: &Value, role: &str) -> Result<Vec<GeminiPart>, ProtocolGeminiError> {
    let invalid = || ProtocolGeminiError::InvalidRequest("unsupported message content");
    let text_part = |text: &str| GeminiPart {
        text: Some(text.to_owned()),
        ..Default::default()
    };
    if let Some(text) = content.as_str() {
        return Ok(vec![text_part(text)]);
    }
    let parts = content
        .as_array()
        .filter(|parts| !parts.is_empty())
        .ok_or_else(invalid)?;
    parts
        .iter()
        .map(|part| match part["type"].as_str() {
            Some("input_text" | "output_text" | "text") => {
                part["text"].as_str().map(text_part).ok_or_else(invalid)
            }
            Some("input_audio") if role == "user" => {
                let (data, format) =
                    crate::openai::audio::input_audio(&part["input_audio"]).ok_or_else(invalid)?;
                let mime = crate::openai::audio::audio_mime(format).ok_or_else(invalid)?;
                Ok(GeminiPart {
                    inline_data: Some(super::GeminiInlineData {
                        mime_type: mime.to_owned(),
                        data: data.to_owned(),
                    }),
                    ..Default::default()
                })
            }
            Some("input_image" | "input_file") if role == "user" => {
                let image = part["type"] == "input_image";
                let uri = part[if image { "image_url" } else { "file_data" }]
                    .as_str()
                    .ok_or_else(invalid)?;
                let (mime, data) = uri
                    .strip_prefix("data:")
                    .and_then(|v| v.split_once(";base64,"))
                    .ok_or_else(invalid)?;
                super::image::inline_media_part(mime, data, image)
            }
            _ => Err(invalid()),
        })
        .collect()
}

type ToolConfiguration = (Option<Vec<Value>>, Option<Value>);

fn convert_tools(
    tools: Option<&Value>,
    choice: Option<&Value>,
) -> Result<ToolConfiguration, ProtocolGeminiError> {
    let invalid = || ProtocolGeminiError::InvalidRequest("unsupported tool configuration");
    let mut declarations = Vec::new();
    let mut search = false;
    for tool in tools
        .filter(|v| !v.is_null())
        .map(|v| v.as_array().ok_or_else(invalid))
        .transpose()?
        .into_iter()
        .flatten()
    {
        match tool["type"].as_str() {
            Some("web_search" | "web_search_preview") => search = true,
            Some("function") => declarations.push(json!({
                "name":tool["name"].as_str().filter(|s| !s.is_empty()).ok_or_else(invalid)?,
                "description":tool["description"].as_str().unwrap_or_default(),
                "parameters":tool.get("parameters").cloned().unwrap_or_else(|| json!({"type":"object","properties":{}}))
            })),
            _ => return Err(invalid()),
        }
    }
    let config = match choice.filter(|v| !v.is_null()) {
        None => None,
        Some(v) if v == "auto" => None,
        Some(v) if v == "none" => return Ok((None, None)),
        Some(v) if v == "required" && !declarations.is_empty() && !search => {
            Some(json!({"functionCallingConfig":{"mode":"ANY"}}))
        }
        Some(v)
            if v["type"] == "function"
                && !search
                && declarations.iter().any(|tool| tool["name"] == v["name"]) =>
        {
            Some(json!({"functionCallingConfig":{"mode":"ANY","allowedFunctionNames":[v["name"]]}}))
        }
        _ => return Err(invalid()),
    };
    let mut converted = Vec::new();
    if !declarations.is_empty() {
        converted.push(json!({"functionDeclarations":declarations}));
    }
    if search {
        converted.push(json!({"googleSearch":{}}));
    }
    Ok(((!converted.is_empty()).then_some(converted), config))
}

#[cfg(test)]
mod search_tests {
    use super::*;

    #[test]
    fn chat_audio_is_preserved_in_responses_and_encoded_as_gemini_inline_data() {
        for (format, mime) in [
            ("wav", "audio/wav"),
            ("mp3", "audio/mp3"),
            ("ogg", "audio/ogg"),
            ("webm", "audio/webm"),
            ("flac", "audio/flac"),
            ("aac", "audio/aac"),
            ("m4a", "audio/mp4"),
        ] {
            let part = json!({"type":"input_audio","input_audio":{"data":"YQ==","format":format}});
            let chat =
                json!({"model":"gemini-2.5-pro","messages":[{"role":"user","content":[part]}]});
            let converted =
                crate::openai::chat::convert_request(&serde_json::to_vec(&chat).unwrap()).unwrap();
            assert_eq!(converted.responses["input"][0]["content"][0], part);
            let gemini = request_to_generate_content(&converted.responses).unwrap();
            let wire = serde_json::to_value(gemini).unwrap();
            assert_eq!(
                wire["contents"][0]["parts"][0]["inlineData"],
                json!({
                    "mimeType": mime, "data": "YQ=="
                })
            );
        }
    }

    #[test]
    fn forwards_structured_outputs_and_keeps_function_results_as_objects() {
        let schema = json!({"type":"object","$defs":{"field":{"type":"string"}},"properties":{"value":{"$ref":"#/$defs/field"}},"additionalProperties":false});
        let converted = request_to_generate_content(&json!({
            "text":{"format":{"type":"json_schema","name":"answer","schema":schema}},
            "input":[
                {"type":"function_call","call_id":"call_1","name":"lookup","arguments":"{}"},
                {"type":"function_call_output","call_id":"call_1","output":"[1,2]"}
            ]
        }))
        .unwrap();
        let wire = serde_json::to_value(converted).unwrap();
        assert_eq!(
            wire["generationConfig"]["responseMimeType"],
            "application/json"
        );
        assert_eq!(wire["generationConfig"]["responseJsonSchema"], schema);
        assert_eq!(
            wire["contents"][1]["parts"][0]["functionResponse"]["response"],
            json!({"result":[1,2]})
        );
        let invalid = json!({"input":"hi","text":{"format":{"type":"json_schema"}}});
        assert!(request_to_generate_content(&invalid).is_err());
        let plain_json = request_to_generate_content(
            &json!({"input":"hi","text":{"format":{"type":"json_object"}}}),
        )
        .unwrap();
        let plain_json = plain_json.generation_config.unwrap();
        assert_eq!(
            plain_json.response_mime_type.as_deref(),
            Some("application/json")
        );
        assert!(plain_json.response_json_schema.is_none());
    }
    #[test]
    fn replays_reasoning_and_empty_function_arguments() {
        let request = request_to_generate_content(&json!({
            "input":[
                {"role":"user","content":"Lookup"},
                {"type":"reasoning","summary":[{"type":"summary_text","text":"Decided to call lookup"}]},
                {"type":"function_call","call_id":"call_1","name":"lookup","arguments":""},
                {"type":"function_call_output","call_id":"call_1","output":"{}"}
            ]
        })).unwrap();
        let wire = serde_json::to_value(request).unwrap();
        assert_eq!(wire["contents"].as_array().unwrap().len(), 3);
        assert_eq!(
            wire["contents"][1]["parts"][0]["functionCall"]["args"],
            json!({})
        );
    }

    #[test]
    fn response_input_preserves_instruction_and_inline_media() {
        let payload = request_to_generate_content(&json!({
            "instructions":"global","input":[{"role":"developer","content":"style"},
            {"role":"user","content":[{"type":"input_text","text":"describe"},
            {"type":"input_image","image_url":"data:image/png;base64,YQ=="},
            {"type":"input_file","file_data":"data:application/pdf;base64,YQ=="}]}]}))
        .unwrap();
        let system = payload.system_instruction.unwrap();
        assert_eq!(system.parts[0].text.as_deref(), Some("global"));
        assert_eq!(system.parts[1].text.as_deref(), Some("style"));
        assert_eq!(payload.contents.len(), 1);
        assert_eq!(payload.contents[0].parts.len(), 3);
        assert_eq!(
            payload.contents[0].parts[2]
                .inline_data
                .as_ref()
                .unwrap()
                .mime_type,
            "application/pdf"
        );
        assert!(
            request_to_generate_content(
                &json!({"input":[{"role":"user","content":[{"type":"input_file","file_id":"id"}]}]})
            )
            .is_err()
        );
    }

    #[test]
    fn function_choice_respects_none_required_and_names() {
        let call = |choice| {
            request_to_generate_content(
                &json!({"input":"hello","tools":[{"type":"function","name":"lookup"}],"tool_choice":choice}),
            )
        };
        assert!(call(json!("none")).unwrap().tools.is_none());
        assert_eq!(
            call(json!("required")).unwrap().tool_config.unwrap()["functionCallingConfig"]["mode"],
            "ANY"
        );
        assert_eq!(
            call(json!({"type":"function","name":"lookup"}))
                .unwrap()
                .tool_config
                .unwrap()["functionCallingConfig"]["allowedFunctionNames"],
            json!(["lookup"])
        );
        assert!(call(json!({"type":"function","name":"different"})).is_err());
    }
    #[test]
    fn search_maps_only_when_requested_options_are_supported() {
        let req = |tool| request_to_generate_content(&json!({"input":"hello","tools":[tool]}));
        assert_eq!(
            req(json!({"type":"web_search"})).unwrap().tools,
            Some(vec![json!({"googleSearch":{}})])
        );
        assert!(
            req(json!({"type":"web_search","filters":{"allowed_domains":["example.com"]}}))
                .is_err()
        );
        assert!(req(json!({"type":"x_search"})).is_err());
        assert!(
            request_to_generate_content(&json!({"input":[{"type":"compaction_trigger"}]})).is_err()
        );
    }
}
