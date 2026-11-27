//! 原生 `/v1beta/models/{model}:{action}` 路径解析、Usage 提取与 Google RPC 错误信封

use serde::Serialize;
use serde_json::Value;

use super::{GenerateContentPayload, GeminiUsageMetadata, ProtocolGeminiError};

/// 原生 Gemini 入站动作类型
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum GeminiNativeAction {
    GenerateContent,
    StreamGenerateContent,
}

/// 解析 `/v1beta/models/{model}:{action}` 中的模型名与动作
pub fn parse_native_model_action(
    segment: &str,
) -> Result<(String, GeminiNativeAction), ProtocolGeminiError> {
    let trimmed = segment.trim_start_matches('/');
    let (model, action_raw) = trimmed
        .rsplit_once(':')
        .ok_or(ProtocolGeminiError::InvalidModelAction)?;
    if model.is_empty()
        || model.len() > 256
        || !model
            .bytes()
            .all(|byte| byte.is_ascii_alphanumeric() || matches!(byte, b'-' | b'_' | b'.'))
    {
        return Err(ProtocolGeminiError::InvalidModelAction);
    }
    let action = match action_raw {
        "generateContent" => GeminiNativeAction::GenerateContent,
        "streamGenerateContent" => GeminiNativeAction::StreamGenerateContent,
        _ => return Err(ProtocolGeminiError::InvalidModelAction),
    };
    Ok((model.to_owned(), action))
}

/// 解码原生 Gemini `GenerateContent` JSON 请求体并绑定路径模型名
pub fn decode_native_request(
    model: &str,
    body: &[u8],
) -> Result<GenerateContentPayload, ProtocolGeminiError> {
    let mut payload: GenerateContentPayload = serde_json::from_slice(body)
        .map_err(|_| ProtocolGeminiError::InvalidRequest("invalid JSON body"))?;
    payload.model = model.to_owned();
    if payload.contents.is_empty() {
        return Err(ProtocolGeminiError::InvalidRequest(
            "contents must not be empty",
        ));
    }
    Ok(payload)
}

/// 终态 Usage 观测：缺失时必须诚实报告 `Unknown`，严禁伪造 0（ADR 0028）
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum StreamTerminalUsage {
    Observed(GeminiUsageMetadata),
    Unknown,
}

/// 从 `usageMetadata` JSON 对象严格提取非负整数计数
#[must_use]
pub fn parse_usage_metadata(value: &Value) -> StreamTerminalUsage {
    let Some(obj) = value.as_object() else {
        return StreamTerminalUsage::Unknown;
    };
    let read_u64 = |key: &str| obj.get(key).and_then(Value::as_u64);
    let usage = GeminiUsageMetadata {
        prompt_token_count: read_u64("promptTokenCount"),
        cached_content_token_count: read_u64("cachedContentTokenCount"),
        candidates_token_count: read_u64("candidatesTokenCount"),
        thoughts_token_count: read_u64("thoughtsTokenCount"),
        tool_use_prompt_token_count: read_u64("toolUsePromptTokenCount"),
        total_token_count: read_u64("totalTokenCount"),
    };
    if usage.prompt_token_count.is_none()
        && usage.candidates_token_count.is_none()
        && usage.total_token_count.is_none()
    {
        return StreamTerminalUsage::Unknown;
    }
    StreamTerminalUsage::Observed(usage)
}

/// 标准 Google Cloud RPC JSON 错误信封
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct GeminiRpcErrorBody {
    pub error: GeminiRpcErrorDetail,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct GeminiRpcErrorDetail {
    pub code: u16,
    pub message: String,
    pub status: &'static str,
}

impl GeminiRpcErrorBody {
    #[must_use]
    pub fn new(code: u16, status: &'static str, message: impl Into<String>) -> Self {
        Self {
            error: GeminiRpcErrorDetail {
                code,
                message: message.into(),
                status,
            },
        }
    }
}
