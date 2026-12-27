//! 网关协议编解码器
//!
//! 本 crate 只处理 wire contract，不包含 Provider 认证、路由、重试或传输策略

/// OpenAI wire contract
pub mod openai;

/// Google Gemini GenerateContent pure wire contract and directional converters
pub mod gemini;

/// Anthropic Claude Messages pure wire contract and directional converters
pub mod claude;

/// HTTP response metadata shared by provider protocols.
pub mod http;

/// Request-body extraction shared by provider observation paths.
pub mod reasoning;
