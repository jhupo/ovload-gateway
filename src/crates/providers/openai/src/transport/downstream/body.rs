//! 下游客户端模型请求正文的 Codex 协议兼容

use std::collections::HashSet;

use serde_json::{Map, Value, json};

pub(super) fn normalize_codex_request_body(body: &mut Map<String, Value>) {
    body.insert("store".to_owned(), Value::Bool(false));
    for field in [
        "max_completion_tokens",
        "max_tokens",
        "top_p",
        "frequency_penalty",
        "presence_penalty",
        "metadata",
        "prompt_cache_breakpoint",
        "chat_template_kwargs",
        "user",
        "safety_identifier",
    ] {
        body.shift_remove(field);
    }
    if let Some(options) = body
        .get_mut("stream_options")
        .and_then(Value::as_object_mut)
    {
        options.shift_remove("include_usage");
        if options.is_empty() {
            body.shift_remove("stream_options");
        }
    }
    if body.get("truncation").and_then(Value::as_str) == Some("disabled") {
        body.shift_remove("truncation");
    }
    if body
        .get("stop_sequences")
        .and_then(Value::as_array)
        .is_some_and(Vec::is_empty)
    {
        body.shift_remove("stop_sequences");
    }
    if body
        .get("prompt_cache_options")
        .and_then(Value::as_object)
        .is_some_and(Map::is_empty)
    {
        body.shift_remove("prompt_cache_options");
    }

    if let Some(tools) = body.get_mut("tools").and_then(Value::as_array_mut) {
        for tool in tools {
            normalize_search_alias(tool);
        }
    }
    let choice = body.entry("tool_choice").or_insert_with(|| json!("auto"));
    normalize_search_alias(choice);
    body.entry("parallel_tool_calls")
        .or_insert(Value::Bool(true));
    let encrypted = json!("reasoning.encrypted_content");
    if let Some(include) = body
        .entry("include")
        .or_insert_with(|| json!([]))
        .as_array_mut()
        && !include.contains(&encrypted)
    {
        include.push(encrypted);
    }

    if let Some(input) = body.get_mut("input").and_then(Value::as_array_mut) {
        let references: HashSet<String> = input
            .iter()
            .filter(|item| item["type"] == "item_reference")
            .filter_map(|item| item["id"].as_str().map(str::to_owned))
            .collect();
        for item in input {
            normalize_search_alias(item);
            if let Some(obj) = item.as_object_mut() {
                normalize_message(obj);
                obj.shift_remove("prompt_cache_breakpoint");
                if let Some(parts) = obj.get_mut("content").and_then(Value::as_array_mut) {
                    for part in parts {
                        if let Some(part_obj) = part.as_object_mut() {
                            part_obj.shift_remove("prompt_cache_breakpoint");
                        }
                    }
                }
            }
            if item["type"] == "message"
                && item["id"]
                    .as_str()
                    .is_some_and(|id| id.starts_with("item_") && !references.contains(id))
                && has_inline_text(&item["content"])
                && let Some(message) = item.as_object_mut()
            {
                message.shift_remove("id");
            }
        }
    }
}

fn normalize_message(item: &mut Map<String, Value>) {
    if item.get("type").is_some_and(|kind| kind != "message") {
        return;
    }
    let text_type = match item.get("role").and_then(Value::as_str) {
        Some("assistant") => "output_text",
        Some("user" | "developer" | "system") => "input_text",
        _ => return,
    };
    match item.get_mut("content") {
        Some(content @ Value::String(_)) => {
            let text = std::mem::take(content);
            *content = json!([{"type": text_type, "text": text}]);
        }
        Some(Value::Array(_)) => {}
        _ => return,
    }
    item.entry("type").or_insert_with(|| json!("message"));
    if item["role"] == "system" {
        item.insert("role".to_owned(), json!("developer"));
    }
}

fn has_inline_text(content: &Value) -> bool {
    content.is_string()
        || content.as_array().is_some_and(|parts| {
            parts.iter().any(|part| {
                matches!(part["type"].as_str(), Some("input_text" | "output_text"))
                    && part["text"].is_string()
            })
        })
}

fn is_search_alias(value: &Value) -> bool {
    matches!(
        value.as_str(),
        Some("web_search_preview" | "web_search_preview_2025_03_11")
    )
}

fn normalize_search_alias(value: &mut Value) {
    if is_search_alias(value) {
        *value = json!("web_search");
        return;
    }
    if let Some(object) = value.as_object_mut() {
        if let Some(kind) = object.get_mut("type")
            && is_search_alias(kind)
        {
            *kind = json!("web_search");
        }
        if let Some(tools) = object.get_mut("tools").and_then(Value::as_array_mut) {
            for tool in tools {
                normalize_search_alias(tool);
            }
        }
    }
}

/// 非官方客户端及跨客户端历史回填的兼容入口；调用方必须已选定 Codex/OAuth 上游
/// 只处理已验证被拒绝的字段，不根据客户端品牌推断整份历史是否合法
pub(crate) fn normalize_non_codex_request_body(body: &mut Map<String, Value>) {
    let Some(input) = body.get_mut("input").and_then(Value::as_array_mut) else {
        return;
    };
    for item in input {
        let Some(item) = item.as_object_mut() else {
            continue;
        };
        if item.get("type").and_then(Value::as_str) != Some("reasoning") {
            continue;
        }
        // SDK 输出项的 status 不属于 Codex reasoning 输入合同；其他项的 status 可能合法
        item.shift_remove("status");
        // Codex 只接受空 content 数组；仅在加密历史仍可回填时去掉冗余明文，
        // 没有加密内容的历史不自动丢弃，保留给上游明确拒绝
        if item
            .get("encrypted_content")
            .and_then(Value::as_str)
            .is_some_and(|content| !content.trim().is_empty())
            && item
                .get("content")
                .and_then(Value::as_array)
                .is_some_and(|content| !content.is_empty())
        {
            item.shift_remove("content");
        }
    }
}

/// 补齐 Codex 请求缺省字段并适配已确认不兼容的请求形状，不递归清洗业务正文
///
/// 兼容基准是 Codex Core/Desktop 的模型请求，不是公开 OpenAI Responses API
/// 未知字段继续透传，不能因官方请求结构中没有某个字段就将其列入过滤规则
pub(in crate::transport) fn normalize_codex_compatible_body(body: &mut Map<String, Value>) {
    // 官方 Core/Desktop 显式发送 store=false；仅为缺字段的下游请求补齐，保留显式值
    body.entry("store").or_insert(Value::Bool(false));

    // 公开 Responses API 允许 `input` 为字符串（等价于一条 user 文本消息），
    // 而 Codex 后端只接受条目数组，否则返回 400 "Input must be a list"
    // 这里按官方 ResponseItem::Message 的形状展开；其他非数组类型不猜测语义，交给上游判定
    if let Some(Value::String(text)) = body.get_mut("input") {
        let text = std::mem::take(text);
        body.insert(
            "input".to_owned(),
            Value::Array(vec![crate::transport::request::text_input_message(
                "user", text,
            )]),
        );
    }

    // Codex 上游拒绝显式 message 的 system role；沿用官方客户端的 developer
    // role 承载指令，只转换已确认的消息形状，保留内容与其他字段
    if let Some(input) = body.get_mut("input").and_then(Value::as_array_mut) {
        for item in input {
            let Some(item) = item.as_object_mut() else {
                continue;
            };
            if item.get("type").and_then(Value::as_str) == Some("message")
                && item.get("role").and_then(Value::as_str) == Some("system")
            {
                item.insert("role".to_owned(), Value::String("developer".to_owned()));
            }
        }
    }

    for field in [
        // Pi 的 Codex 适配也可能发送 temperature
        "temperature",
        // Pi 开启长缓存时发送 24h；保留有效的 prompt_cache_key，
        // 只剥离 Codex Responses 明确拒绝的缓存保留时长参数
        "prompt_cache_retention",
    ] {
        body.remove(field);
    }
}
