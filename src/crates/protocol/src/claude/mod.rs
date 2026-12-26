//! Anthropic Messages and token-count wire contracts and conversion.
//!
//! This module does not own credentials, OAuth, fingerprints, or transport.

pub mod codec;
pub mod converter;
pub mod stream_decoder;
pub mod to_openai;

/// Default Anthropic Messages API version header.
pub const ANTHROPIC_VERSION: &str = "2023-06-01";
pub const ANTHROPIC_BETA_HEADER: &str = "anthropic-beta";
/// Default output limit when the client omits max_tokens.
pub const DEFAULT_MAX_TOKENS: u64 = 32_768;
/// System prompt prefix required by the Claude Code subscription endpoint.
pub const CLAUDE_CODE_SYSTEM_PROMPT: &str =
    "You are Claude Code, Anthropic's official CLI for Claude.";

/// Claude protocol encoding, decoding, and conversion errors.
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
