use std::collections::BTreeMap;

use serde_json::{Map, Value, json};

use super::ProtocolClaudeError;

fn invalid() -> ProtocolClaudeError {
    ProtocolClaudeError::InvalidRequest("unsupported Messages to Responses payload")
}

fn text<'a>(value: &'a Value, key: &str) -> Result<&'a str, ProtocolClaudeError> {
    value.get(key).and_then(Value::as_str).ok_or_else(invalid)
}

/// Converts a validated Anthropic Messages body to an OpenAI Responses body.
pub fn messages_to_responses_request(
    body: &Map<String, Value>,
) -> Result<Map<String, Value>, ProtocolClaudeError> {
    let mut output = Map::new();
    for key in ["model", "temperature", "top_p", "stream"] {
        if let Some(value) = body.get(key) {
            output.insert(key.to_owned(), value.clone());
        }
    }
    output.insert("store".to_owned(), Value::Bool(false));
    if let Some(max) = body.get("max_tokens") {
        output.insert("max_output_tokens".to_owned(), max.clone());
    }
    if let Some(system) = body.get("system") {
        let instructions = match system {
            Value::String(value) => value.clone(),
            Value::Array(blocks) => blocks
                .iter()
                .map(|block| {
                    if block["type"] != "text" {
                        return Err(invalid());
                    }
                    text(block, "text")
                })
                .collect::<Result<Vec<_>, _>>()?
                .join("\n\n"),
            _ => return Err(invalid()),
        };
        output.insert("instructions".to_owned(), json!(instructions));
    }
    let mut input = Vec::new();
    for message in body
        .get("messages")
        .and_then(Value::as_array)
        .ok_or_else(invalid)?
    {
        let role = text(message, "role")?;
        let content = &message["content"];
        if let Some(content) = content.as_str() {
            input.push(json!({"type":"message","role":role,"content":[{"type":text_part_type(role),"text":content}]}));
            continue;
        }
        let mut parts = Vec::new();
        for block in content.as_array().ok_or_else(invalid)? {
            match text(block, "type")? {
                "tool_use" | "tool_result" => {
                    push_message(&mut input, role, &mut parts);
                    input.push(tool_history(block)?);
                }
                "thinking" | "redacted_thinking" | "server_tool_use" | "web_search_tool_result" => {
                }
                _ => parts.push(message_part(role, block)?),
            }
        }
        push_message(&mut input, role, &mut parts);
    }
    output.insert("input".to_owned(), Value::Array(input));
    let mut skipped_tool_names = std::collections::HashSet::new();
    let mut had_tools = false;
    let mut kept_any_tool = false;
    if let Some(tools) = body.get("tools") {
        let tools = tools.as_array().ok_or_else(invalid)?;
        had_tools = !tools.is_empty();
        let mut converted = Vec::with_capacity(tools.len());
        for tool in tools {
            if let Some(kind) = tool.get("type").and_then(Value::as_str) {
                if kind.starts_with("web_search_") {
                    converted.push(json!({"type": "web_search"}));
                    continue;
                }
                if is_unsupported_anthropic_server_tool(kind) {
                    if let Some(name) = tool.get("name").and_then(Value::as_str) {
                        skipped_tool_names.insert(name.to_owned());
                    }
                    continue;
                }
            }
            let name = text(tool, "name")?;
            let schema = tool
                .get("input_schema")
                .filter(|value| value.is_object())
                .ok_or_else(invalid)?;
            let mut value = json!({"type":"function","name":name,"parameters":schema});
            for key in ["description", "strict"] {
                if let Some(field) = tool.get(key) {
                    value[key] = field.clone();
                }
            }
            converted.push(value);
        }
        kept_any_tool = !converted.is_empty();
        if kept_any_tool {
            output.insert("tools".to_owned(), Value::Array(converted));
        }
    }
    if let Some(choice) = body.get("tool_choice") {
        let choice_kind = text(choice, "type")?;
        let skip_choice = (had_tools && !kept_any_tool)
            || (choice_kind == "tool"
                && choice
                    .get("name")
                    .and_then(Value::as_str)
                    .is_some_and(|name| skipped_tool_names.contains(name)));
        if !skip_choice {
            let mapped = match choice_kind {
                "auto" => json!("auto"),
                "none" => json!("none"),
                "any" => json!("required"),
                "tool" => json!({"type":"function","name":text(choice,"name")?}),
                _ => return Err(invalid()),
            };
            output.insert("tool_choice".to_owned(), mapped);
            if choice["disable_parallel_tool_use"] == true {
                output.insert("parallel_tool_calls".to_owned(), Value::Bool(false));
            }
        }
    }
    if let Some(thinking) = body.get("thinking") {
        let effort = match text(thinking, "type")? {
            "disabled" => "none",
            "adaptive" => match body
                .get("output_config")
                .and_then(|v| v.get("effort"))
                .and_then(Value::as_str)
            {
                Some("low") => "low",
                Some("high") => "high",
                Some("xhigh" | "max") => "xhigh",
                _ => "medium",
            },
            "enabled" => match thinking["budget_tokens"].as_u64().ok_or_else(invalid)? {
                0..=2_048 => "low",
                2_049..=8_192 => "medium",
                _ => "high",
            },
            _ => return Err(invalid()),
        };
        let mut reasoning = json!({"effort":effort});
        if effort != "none" {
            reasoning["summary"] = json!("auto");
        }
        output.insert("reasoning".to_owned(), reasoning);
    }
    Ok(output)
}

fn push_message(input: &mut Vec<Value>, role: &str, content: &mut Vec<Value>) {
    if !content.is_empty() {
        input.push(json!({"type":"message","role":role,"content":std::mem::take(content)}));
    }
}

fn text_part_type(role: &str) -> &'static str {
    if role == "assistant" {
        "output_text"
    } else {
        "input_text"
    }
}

fn message_part(role: &str, block: &Value) -> Result<Value, ProtocolClaudeError> {
    if text(block, "type")? == "text" {
        return Ok(json!({"type":text_part_type(role),"text":text(block,"text")?}));
    }
    if role == "assistant" {
        return Err(invalid());
    }
    input_part(block)
}

fn input_part(block: &Value) -> Result<Value, ProtocolClaudeError> {
    match text(block, "type")? {
        "text" => Ok(json!({"type":"input_text","text":text(block,"text")?})),
        "image" => {
            let source = &block["source"];
            let url = match text(source, "type")? {
                "url" => text(source, "url")?.to_owned(),
                "base64" => format!(
                    "data:{};base64,{}",
                    text(source, "media_type")?,
                    text(source, "data")?
                ),
                _ => return Err(invalid()),
            };
            Ok(json!({"type":"input_image","image_url":url,"detail":"auto"}))
        }
        _ => Err(invalid()),
    }
}

fn is_unsupported_anthropic_server_tool(kind: &str) -> bool {
    kind.starts_with("advisor_")
        || kind.starts_with("code_execution_")
        || kind.starts_with("web_fetch_")
        || kind.starts_with("tool_search_tool_")
        || kind.starts_with("bash_")
        || kind.starts_with("text_editor_")
}

fn tool_history(block: &Value) -> Result<Value, ProtocolClaudeError> {
    if block["type"] == "tool_use" {
        let input = block
            .get("input")
            .filter(|input| input.is_object())
            .ok_or_else(invalid)?;
        let call_id = crate::openai::chat::shorten_call_id(text(block, "id")?);
        return Ok(json!({"type":"function_call","call_id":call_id,
            "name":text(block,"name")?,"arguments":input.to_string()}));
    }
    let mut output = match block.get("content") {
        None | Some(Value::Null) => json!(""),
        Some(Value::String(text)) => json!(text),
        Some(Value::Array(parts)) => Value::Array(
            parts
                .iter()
                .map(input_part)
                .collect::<Result<Vec<_>, _>>()?,
        ),
        _ => return Err(invalid()),
    };
    if block["is_error"] == true {
        if let Some(content) = output.as_str() {
            output = json!(format!("Tool error: {content}"));
        } else if let Some(parts) = output.as_array_mut() {
            parts.insert(0, json!({"type":"input_text","text":"Tool error"}));
        }
    }
    let call_id = crate::openai::chat::shorten_call_id(text(block, "tool_use_id")?);
    Ok(json!({"type":"function_call_output","call_id":call_id,"output":output}))
}

fn malformed() -> ProtocolClaudeError {
    ProtocolClaudeError::MalformedStreamEvent
}

fn message(id: &str, model: &str, content: Vec<Value>, usage: Value) -> Value {
    json!({"id":id,"type":"message","role":"assistant","model":model,"content":content,
        "stop_reason":null,"stop_sequence":null,"usage":usage})
}

fn usage(response: &Value) -> Value {
    let usage = &response["usage"];
    let input = usage["input_tokens"].as_u64().unwrap_or_default();
    let cached = usage
        .pointer("/input_tokens_details/cached_tokens")
        .and_then(Value::as_u64);
    let written = usage
        .pointer("/input_tokens_details/cache_write_tokens")
        .and_then(Value::as_u64);
    let mut mapped = json!({
        "input_tokens":input.saturating_sub(cached.unwrap_or(0)).saturating_sub(written.unwrap_or(0)),
        "output_tokens":usage["output_tokens"].as_u64().unwrap_or_default(),
    });
    if let Some(cached) = cached {
        mapped["cache_read_input_tokens"] = json!(cached);
    }
    if let Some(written) = written {
        mapped["cache_creation_input_tokens"] = json!(written);
    }
    mapped
}

fn stop_reason(response: &Value, tools: bool) -> Result<&'static str, ProtocolClaudeError> {
    match response["status"].as_str() {
        Some("completed") if tools => Ok("tool_use"),
        Some("completed") => Ok("end_turn"),
        Some("incomplete") => match response
            .pointer("/incomplete_details/reason")
            .and_then(Value::as_str)
        {
            Some("max_output_tokens") => Ok("max_tokens"),
            Some("content_filter") => Ok("refusal"),
            _ => Err(malformed()),
        },
        _ => Err(malformed()),
    }
}

#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
enum BlockKind {
    Text,
    Summary,
    Thinking,
    Tool,
}

type BlockKey = (u64, BlockKind, u64);
type OrderedBlock = ((BlockKind, u64), Value);

fn blocks(item: &Value, incomplete: bool) -> Result<Vec<OrderedBlock>, ProtocolClaudeError> {
    let mut output = Vec::new();
    match item["type"].as_str() {
        Some("message") => {
            let parts = item["content"].as_array().ok_or_else(malformed)?;
            for (index, part) in parts.iter().enumerate() {
                let value = match part["type"].as_str() {
                    Some("output_text") => text(part, "text")?,
                    Some("refusal") => text(part, "refusal")?,
                    _ => return Err(malformed()),
                };
                output.push((
                    (BlockKind::Text, index as u64),
                    json!({"type":"text","text":value}),
                ));
            }
        }
        Some("reasoning") => {
            for (field, kind, expected) in [
                ("summary", BlockKind::Summary, "summary_text"),
                ("content", BlockKind::Thinking, "reasoning_text"),
            ] {
                if let Some(parts) = item[field].as_array() {
                    for (index, part) in parts.iter().enumerate() {
                        if part["type"] != expected {
                            return Err(malformed());
                        }
                        output.push((
                            (kind, index as u64),
                            json!({"type":"thinking","thinking":text(part,"text")?}),
                        ));
                    }
                }
            }
        }
        Some("function_call") => {
            let arguments = text(item, "arguments")?;
            let input: Map<String, Value> = match serde_json::from_str(arguments) {
                Ok(input) => input,
                Err(_) if incomplete || item["status"] == "incomplete" => return Ok(output),
                Err(_) => return Err(malformed()),
            };
            output.push((
                (BlockKind::Tool, 0),
                json!({"type":"tool_use","id":text(item,"call_id")?,
                "name":text(item,"name")?,"input":input}),
            ));
        }
        Some("web_search_call") => {}
        _ => return Err(malformed()),
    }
    Ok(output)
}

/// Projects a complete Responses result to a single Anthropic message.
pub fn responses_to_message(response: &Value, model: &str) -> Result<Value, ProtocolClaudeError> {
    let mut content = Vec::new();
    let incomplete = response["status"] == "incomplete";
    for item in response["output"].as_array().ok_or_else(malformed)? {
        content.extend(
            blocks(item, incomplete)?
                .into_iter()
                .map(|(_, block)| block),
        );
    }
    let stop = stop_reason(
        response,
        content.iter().any(|block| block["type"] == "tool_use"),
    )?;
    let mut message = message(text(response, "id")?, model, content, usage(response));
    message["stop_reason"] = json!(stop);
    Ok(message)
}

/// Projects the Responses event stream without exposing opaque reasoning or execution metadata.
pub struct ResponsesToMessages {
    model: String,
    id: Option<String>,
    blocks: BTreeMap<BlockKey, StreamBlock>,
    completed: bool,
}

struct StreamBlock {
    index: usize,
    sent_delta: bool,
    closed: bool,
}

/// Selects streaming or buffered delivery using the original Messages request.
pub fn responses_projector(
    request: &Map<String, Value>,
) -> impl FnMut(&str, &Value) -> Result<Vec<Value>, ProtocolClaudeError> + use<> {
    let model = request
        .get("model")
        .and_then(Value::as_str)
        .unwrap_or_default()
        .to_owned();
    let streaming = request
        .get("stream")
        .and_then(Value::as_bool)
        .unwrap_or_default();
    let mut streaming_projector = ResponsesToMessages::new(model.clone());
    move |kind, value| {
        if streaming {
            streaming_projector.push(kind, value)
        } else if matches!(kind, "response.completed" | "response.incomplete") {
            Ok(vec![responses_to_message(&value["response"], &model)?])
        } else {
            Ok(Vec::new())
        }
    }
}

impl ResponsesToMessages {
    #[must_use]
    pub fn new(model: String) -> Self {
        Self {
            model,
            id: None,
            blocks: BTreeMap::new(),
            completed: false,
        }
    }

    pub fn push(&mut self, kind: &str, value: &Value) -> Result<Vec<Value>, ProtocolClaudeError> {
        let mut frames = Vec::new();
        match kind {
            "response.created" => {
                self.start(&value["response"], &mut frames)?;
            }
            "response.in_progress" if self.id.is_none() => {
                self.start(&value["response"], &mut frames)?;
            }
            "response.output_item.added" if value["item"]["type"] == "function_call" => {
                let item = &value["item"];
                let key = (index(value, "output_index")?, BlockKind::Tool, 0);
                self.open(
                    key,
                    json!({"type":"tool_use","id":text(item,"call_id")?,
                    "name":text(item,"name")?,"input":{}}),
                    &mut frames,
                )?;
                if let Some(arguments) =
                    item["arguments"].as_str().filter(|value| !value.is_empty())
                {
                    self.delta(
                        key,
                        json!({"type":"input_json_delta","partial_json":arguments}),
                        &mut frames,
                    )?;
                }
            }
            "response.output_text.delta"
            | "response.refusal.delta"
            | "response.reasoning_summary_text.delta"
            | "response.reasoning_text.delta" => {
                let (block, field) = match kind {
                    "response.reasoning_summary_text.delta" => {
                        (BlockKind::Summary, "summary_index")
                    }
                    "response.reasoning_text.delta" => (BlockKind::Thinking, "content_index"),
                    _ => (BlockKind::Text, "content_index"),
                };
                let key = (index(value, "output_index")?, block, index(value, field)?);
                let fragment = text(value, "delta")?;
                let (start, delta) = if block == BlockKind::Text {
                    (
                        json!({"type":"text","text":""}),
                        json!({"type":"text_delta","text":fragment}),
                    )
                } else {
                    (
                        json!({"type":"thinking","thinking":""}),
                        json!({"type":"thinking_delta","thinking":fragment}),
                    )
                };
                self.open(key, start, &mut frames)?;
                self.delta(key, delta, &mut frames)?;
            }
            "response.function_call_arguments.delta" => {
                let key = (index(value, "output_index")?, BlockKind::Tool, 0);
                self.delta(
                    key,
                    json!({"type":"input_json_delta","partial_json":text(value,"delta")?}),
                    &mut frames,
                )?;
            }
            "response.output_item.done" => {
                self.finish_item(
                    index(value, "output_index")?,
                    &value["item"],
                    false,
                    &mut frames,
                )?;
            }
            "response.completed" | "response.incomplete" => {
                let response = &value["response"];
                let id = text(response, "id")?;
                if self.id.is_none() {
                    self.start(response, &mut frames)?;
                }
                if self.completed || self.id.as_deref() != Some(id) {
                    return Err(malformed());
                }
                if let Some(items) = response["output"].as_array() {
                    for (index, item) in items.iter().enumerate() {
                        self.finish_item(
                            index as u64,
                            item,
                            response["status"] == "incomplete",
                            &mut frames,
                        )?;
                    }
                }
                for block in self.blocks.values_mut() {
                    if !block.closed {
                        frames.push(json!({"type":"content_block_stop","index":block.index}));
                        block.closed = true;
                    }
                }
                let tools = self
                    .blocks
                    .keys()
                    .any(|(_, block, _)| *block == BlockKind::Tool);
                frames.push(json!({"type":"message_delta","delta":{"stop_reason":stop_reason(response,tools)?,
                    "stop_sequence":null},"usage":usage(response)}));
                frames.push(json!({"type":"message_stop"}));
                self.completed = true;
            }
            "response.failed" | "error" => return Err(malformed()),
            _ => {}
        }
        Ok(frames)
    }

    fn start(
        &mut self,
        response: &Value,
        frames: &mut Vec<Value>,
    ) -> Result<(), ProtocolClaudeError> {
        if self.id.is_some() {
            return Err(malformed());
        }
        let id = text(response, "id")?;
        self.id = Some(id.to_owned());
        frames.push(json!({"type":"message_start","message":message(id,&self.model,Vec::new(),usage(response))}));
        Ok(())
    }

    fn finish_item(
        &mut self,
        output: u64,
        item: &Value,
        incomplete: bool,
        frames: &mut Vec<Value>,
    ) -> Result<(), ProtocolClaudeError> {
        for ((kind, part), block) in blocks(item, incomplete)? {
            let key = (output, kind, part);
            if self.blocks.get(&key).is_some_and(|block| block.closed) {
                continue;
            }
            let (start, delta) = match kind {
                BlockKind::Text => (
                    json!({"type":"text","text":""}),
                    json!({"type":"text_delta","text":block["text"]}),
                ),
                BlockKind::Summary | BlockKind::Thinking => (
                    json!({"type":"thinking","thinking":""}),
                    json!({"type":"thinking_delta","thinking":block["thinking"]}),
                ),
                BlockKind::Tool => (
                    json!({"type":"tool_use","id":block["id"],"name":block["name"],"input":{}}),
                    json!({"type":"input_json_delta","partial_json":block["input"].to_string()}),
                ),
            };
            self.open(key, start, frames)?;
            if self.blocks.get(&key).is_some_and(|block| !block.sent_delta) {
                self.delta(key, delta, frames)?;
            }
            let block = self.blocks.get_mut(&key).ok_or_else(malformed)?;
            frames.push(json!({"type":"content_block_stop","index":block.index}));
            block.closed = true;
        }
        Ok(())
    }

    fn open(
        &mut self,
        key: BlockKey,
        block: Value,
        frames: &mut Vec<Value>,
    ) -> Result<(), ProtocolClaudeError> {
        if self.id.is_none() || self.completed {
            return Err(malformed());
        }
        if !self.blocks.contains_key(&key) {
            let index = self.blocks.len();
            if index >= 256 {
                return Err(malformed());
            }
            self.blocks.insert(
                key,
                StreamBlock {
                    index,
                    sent_delta: false,
                    closed: false,
                },
            );
            frames.push(json!({"type":"content_block_start","index":index,"content_block":block}));
        }
        Ok(())
    }

    fn delta(
        &mut self,
        key: BlockKey,
        delta: Value,
        frames: &mut Vec<Value>,
    ) -> Result<(), ProtocolClaudeError> {
        let block = self.blocks.get_mut(&key).ok_or_else(malformed)?;
        if block.closed {
            return Err(malformed());
        }
        block.sent_delta = true;
        frames.push(json!({"type":"content_block_delta","index":block.index,"delta":delta}));
        Ok(())
    }
}

fn index(value: &Value, field: &str) -> Result<u64, ProtocolClaudeError> {
    value[field].as_u64().ok_or_else(malformed)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn converts_multimodal_messages_and_preserves_tool_order() {
        let request = json!({
            "model":"gateway-model","system":[{"type":"text","text":"first"},{"type":"text","text":"second"}],
            "max_tokens":800,"stream":true,"temperature":0.1,"top_p":0.9,
            "thinking":{"type":"enabled","budget_tokens":5000},
            "tools":[{"name":"lookup","input_schema":{"type":"object"}}],
            "tool_choice":{"type":"tool","name":"lookup","disable_parallel_tool_use":true},
            "messages":[
                {"role":"user","content":[
                    {"type":"text","text":"check this"},
                    {"type":"image","source":{"type":"base64","media_type":"image/png","data":"AA=="}},
                    {"type":"image","source":{"type":"url","url":"https://example.invalid/image.png"}}
                ]},
                {"role":"assistant","content":[{"type":"tool_use","id":"toolu_1","name":"lookup","input":{"a":1}}]},
                {"role":"user","content":[{"type":"tool_result","tool_use_id":"toolu_1","content":"found"}]}
            ]
        });
        let body = messages_to_responses_request(request.as_object().unwrap()).unwrap();
        assert_eq!(body["instructions"], "first\n\nsecond");
        assert_eq!(body["max_output_tokens"], 800);
        assert_eq!(body["stream"], true);
        assert_eq!(
            body["reasoning"],
            json!({"effort":"medium","summary":"auto"})
        );
        assert_eq!(
            body["input"][0]["content"][1]["image_url"],
            "data:image/png;base64,AA=="
        );
        assert_eq!(
            body["input"][0]["content"][2]["image_url"],
            "https://example.invalid/image.png"
        );
        assert_eq!(
            body["input"][1],
            json!({"type":"function_call","call_id":"toolu_1","name":"lookup","arguments":"{\"a\":1}"})
        );
        assert_eq!(
            body["input"][2],
            json!({"type":"function_call_output","call_id":"toolu_1","output":"found"})
        );
        assert_eq!(
            body["tool_choice"],
            json!({"type":"function","name":"lookup"})
        );
        assert_eq!(body["parallel_tool_calls"], false);
    }

    #[test]
    fn replies_as_messages_json_and_sse_with_authoritative_usage() {
        let response = json!({
            "id":"resp_example","status":"completed",
            "output":[
                {"type":"reasoning","summary":[{"type":"summary_text","text":"consider options"}],"encrypted_content":"opaque"},
                {"type":"message","content":[{"type":"output_text","text":"answer"}]},
                {"type":"function_call","call_id":"call_1","name":"lookup","arguments":"{\"a\":1}"}
            ],
            "usage":{"input_tokens":19,"input_tokens_details":{"cached_tokens":5},"output_tokens":9}
        });
        let body = responses_to_message(&response, "gateway-model").unwrap();
        assert_eq!(body["stop_reason"], "tool_use");
        assert_eq!(
            body["usage"],
            json!({"input_tokens":14,"output_tokens":9,"cache_read_input_tokens":5})
        );
        assert_eq!(body["content"][0]["thinking"], "consider options");
        assert_eq!(body["content"][2]["input"], json!({"a":1}));
        let mut stream = ResponsesToMessages::new("gateway-model".to_owned());
        let mut frames = stream
            .push(
                "response.created",
                &json!({"response":{"id":"resp_example"}}),
            )
            .unwrap();
        frames.extend(
            stream
                .push(
                    "response.reasoning_summary_text.delta",
                    &json!({"output_index":0,"summary_index":0,"delta":"consider options"}),
                )
                .unwrap(),
        );
        frames.extend(
            stream
                .push("response.completed", &json!({"response":response}))
                .unwrap(),
        );
        assert_eq!(frames.first().unwrap()["type"], "message_start");
        assert_eq!(frames.last().unwrap()["type"], "message_stop");
        assert_eq!(frames[frames.len() - 2]["usage"], body["usage"]);
        assert_eq!(frames[frames.len() - 2]["delta"]["stop_reason"], "tool_use");
        let deltas: Vec<_> = frames
            .iter()
            .filter_map(|event| event["delta"]["type"].as_str())
            .collect();
        assert_eq!(deltas, ["thinking_delta", "text_delta", "input_json_delta"]);
        assert!(!serde_json::to_string(&frames).unwrap().contains("opaque"));
        assert!(!body.to_string().contains("opaque"));
    }

    #[test]
    fn token_limit_preserves_partial_text_and_stops_an_unfinished_tool() {
        let response = json!({
            "id":"resp_partial","status":"incomplete",
            "incomplete_details":{"reason":"max_output_tokens"},
            "output":[
                {"type":"message","content":[{"type":"output_text","text":"partial"}]},
                {"type":"function_call","call_id":"call_1","name":"lookup","arguments":"{\"a\":"}
            ],
            "usage":{"input_tokens":12,"output_tokens":8}
        });
        let message = responses_to_message(&response, "gateway-model").unwrap();
        assert_eq!(
            message["content"],
            json!([{"type":"text","text":"partial"}])
        );
        assert_eq!(message["stop_reason"], "max_tokens");

        let mut stream = ResponsesToMessages::new("gateway-model".to_owned());
        let frames = stream
            .push("response.incomplete", &json!({"response":response}))
            .unwrap();
        assert_eq!(
            frames[frames.len() - 2]["delta"]["stop_reason"],
            "max_tokens"
        );
        assert_eq!(frames[frames.len() - 2]["usage"]["output_tokens"], 8);
    }

    #[test]
    fn assistant_history_text_uses_output_text_for_responses_api() {
        let request = json!({
            "model": "gpt-5.4",
            "max_tokens": 64,
            "messages": [
                {"role": "user", "content": "hi"},
                {"role": "assistant", "content": "hello"},
                {"role": "assistant", "content": [{"type": "text", "text": "more"}]},
                {"role": "user", "content": [{"type": "text", "text": "next"}]}
            ]
        });
        let body = messages_to_responses_request(request.as_object().unwrap()).unwrap();
        assert_eq!(body["input"][0]["content"][0]["type"], "input_text");
        assert_eq!(body["input"][1]["content"][0]["type"], "output_text");
        assert_eq!(body["input"][2]["content"][0]["type"], "output_text");
        assert_eq!(body["input"][3]["content"][0]["type"], "input_text");
    }
}
