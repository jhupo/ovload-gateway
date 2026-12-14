//! 纯 Anthropic Messages API (`/v1/messages` & `/v1/messages/count_tokens`) 协议契约与转换器
//!
//! 本模块严禁包含账号凭据、OAuth、私有指纹或网络传输策略。

pub mod codec;
pub mod converter;
pub mod stream_decoder;
pub mod to_openai;

/// Anthropic Messages API 默认版本头
pub const ANTHROPIC_VERSION: &str = "2023-06-01";
pub const ANTHROPIC_BETA_HEADER: &str = "anthropic-beta";
/// 客户端未显式指定 `max_tokens` 时的现代 Claude 默认输出上限
pub const DEFAULT_MAX_TOKENS: u64 = 32_768;
/// Claude Code OAuth 订阅通道要求的身份引导提示词前缀
pub const CLAUDE_CODE_SYSTEM_PROMPT: &str =
    "You are Claude Code, Anthropic's official CLI for Claude.";

/// 纯 Claude 协议编解码与转换错误
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum ProtocolClaudeError {
    #[error("invalid claude request payload: {0}")]
    InvalidRequest(&'static str),
    #[error("unsupported claude operation feature: {0}")]
    UnsupportedFeature(&'static str),
    #[error("claude payload exceeded {max_bytes} byte limit")]
    PayloadTooLarge { max_bytes: usize },
    #[error("malformed claude sse event")]
    MalformedStreamEvent,
}
