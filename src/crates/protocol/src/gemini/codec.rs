//! Native Gemini action parsing, usage extraction, and Google RPC errors.

use serde::{Deserialize, Serialize};
use serde_json::Value;

use super::{GeminiUsageMetadata, GenerateContentPayload, ProtocolGeminiError};

/// A native Gemini model action.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum GeminiNativeAction {
    GenerateContent,
    StreamGenerateContent,
    CountTokens,
}

impl GeminiNativeAction {
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::GenerateContent => "generateContent",
            Self::StreamGenerateContent => "streamGenerateContent",
            Self::CountTokens => "countTokens",
        }
    }
}

/// Parse the model and action from a native Gemini model route.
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
        "countTokens" => GeminiNativeAction::CountTokens,
        _ => return Err(ProtocolGeminiError::InvalidModelAction),
    };
    Ok((model.to_owned(), action))
}

/// Decode a native GenerateContent request using the model from the path.
pub fn decode_native_request(
    model: &str,
    body: &Value,
) -> Result<GenerateContentPayload, ProtocolGeminiError> {
    let mut payload = GenerateContentPayload::deserialize(body)
        .map_err(|_| ProtocolGeminiError::InvalidRequest("invalid JSON body"))?;
    payload.model = model.to_owned();
    if payload.contents.is_empty() {
        return Err(ProtocolGeminiError::InvalidRequest(
            "contents must not be empty",
        ));
    }
    Ok(payload)
}

pub fn decode_count_tokens_request(
    model: &str,
    body: &Value,
) -> Result<GenerateContentPayload, ProtocolGeminiError> {
    if let Some(request) = body.get("generateContentRequest") {
        if body.get("contents").is_some() {
            return Err(ProtocolGeminiError::InvalidRequest(
                "provide contents or generateContentRequest, not both",
            ));
        }
        decode_native_request(model, request)
    } else {
        decode_native_request(model, body)
    }
}

/// Terminal usage is unknown when the upstream did not report it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum StreamTerminalUsage {
    Observed(GeminiUsageMetadata),
    Unknown,
}

/// Extract nonnegative integer counts from `usageMetadata`.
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
    if usage == GeminiUsageMetadata::default() {
        return StreamTerminalUsage::Unknown;
    }
    StreamTerminalUsage::Observed(usage)
}

/// Google Cloud RPC JSON error envelope.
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
