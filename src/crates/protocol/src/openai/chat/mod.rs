//! Conversion between Chat Completions and Responses.

mod request;
mod response;
mod stream;

pub(crate) use request::shorten_call_id;
pub use request::{ChatRequest, convert_request, project_http_request};
pub use response::convert_response;
pub use stream::{
    ChatResponsesStream, ChatStreamConverter, NativeGeneration, NativeObservation,
    NativeSseTerminal,
};

/// Generation protocol used by an OpenAI-compatible API-key relay.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, serde::Deserialize, serde::Serialize)]
#[serde(rename_all = "snake_case")]
pub enum UpstreamProtocol {
    #[default]
    Responses,
    ChatCompletions,
}

impl UpstreamProtocol {
    #[must_use]
    pub const fn wire_protocol(self) -> &'static str {
        match self {
            Self::Responses => "responses",
            Self::ChatCompletions => "chat_completions",
        }
    }

    /// Prepare a same-protocol body without converting its fields.
    pub fn prepare_native(
        self,
        body: &mut serde_json::Map<String, serde_json::Value>,
        model: &str,
    ) -> bool {
        use serde_json::{Value, json};
        body.insert("model".into(), json!(model));
        let stream = body
            .get("stream")
            .is_some_and(|value| value.as_bool().unwrap_or(true));
        if stream && self == Self::ChatCompletions {
            let options = body.entry("stream_options").or_insert(Value::Null);
            if let Some(options) = options.as_object_mut() {
                options.insert("include_usage".into(), json!(true));
            } else {
                *options = json!({"include_usage":true});
            }
        }
        stream
    }

    #[must_use]
    pub const fn endpoint(self) -> &'static str {
        match self {
            Self::Responses => "responses",
            Self::ChatCompletions => "chat/completions",
        }
    }

    pub fn encode_generation(
        self,
        mut body: serde_json::Map<String, serde_json::Value>,
    ) -> Result<serde_json::Value, ConversionError> {
        match self {
            Self::Responses => {
                body.insert("stream".into(), serde_json::Value::Bool(true));
                Ok(serde_json::Value::Object(body))
            }
            Self::ChatCompletions => request::responses_to_chat_request(&body),
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, thiserror::Error)]
pub enum ConversionError {
    #[error("invalid or unsupported Chat Completions request")]
    InvalidRequest,
    #[error("invalid or unsupported Responses output")]
    InvalidResponse,
    #[error("protocol conversion exceeded its bounded state")]
    LimitExceeded,
}

pub(super) const MAX_ITEMS: usize = 128;
pub(super) const MAX_FRAME_BYTES: usize = 4 * 1024 * 1024;

/// Ordinary tool IDs retain their existing bound. Providers may return a bounded,
/// opaque continuation handle when a stateless Chat turn must carry upstream state.
#[must_use]
pub fn valid_tool_call_id(value: &str) -> bool {
    if value.is_empty() || value.chars().any(char::is_control) {
        return false;
    }
    value.len() <= 256
        || (value.len() <= 48 * 1024
            && value
                .bytes()
                .all(|byte| byte.is_ascii_alphanumeric() || b"-_".contains(&byte)))
}
