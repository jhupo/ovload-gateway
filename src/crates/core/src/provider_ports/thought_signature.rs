//! 分布式思维签名（`thoughtSignature`）跨轮存储与污染驱逐端口

use std::time::Duration;

use futures::future::BoxFuture;

use super::ProviderStoreError;

/// L2（`tool_call_id`）与 L3（`session_text_digest`）双级思维签名查询键
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct ThoughtSignatureLookup {
    /// 工具调用唯一标识符（如 `toolu_xxx` / `call_xxx`）
    pub tool_call_id: Option<String>,
    /// 归一化会话键 + 思维文本 SHA-256 十六进制摘要
    pub session_text_digest: Option<String>,
}

impl ThoughtSignatureLookup {
    #[must_use]
    pub fn new(tool_call_id: Option<String>, session_text_digest: Option<String>) -> Self {
        Self {
            tool_call_id,
            session_text_digest,
        }
    }

    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.tool_call_id.as_deref().is_none_or(str::is_empty)
            && self
                .session_text_digest
                .as_deref()
                .is_none_or(str::is_empty)
    }
}

/// 跨副本共享的思维签名存储端口；具体 Redis 实现由 `ovload-store` 提供
pub trait ThoughtSignatureStorePort: Send + Sync {
    /// 持久化响应中捕获的真实 `thoughtSignature`（推荐 TTL 为 7200 秒）
    fn store_signature<'a>(
        &'a self,
        tool_call_id: Option<&'a str>,
        session_text_digest: Option<&'a str>,
        signature: &'a str,
        ttl: Duration,
    ) -> BoxFuture<'a, Result<(), ProviderStoreError>>;

    /// 按 L2 (`tool_call_id`) -> L3 (`session_text_digest`) 优先级查询签名
    fn resolve_signature<'a>(
        &'a self,
        lookup: &'a ThoughtSignatureLookup,
    ) -> BoxFuture<'a, Result<Option<String>, ProviderStoreError>>;

    /// 上游返回 400 `THOUGHT_SIGNATURE_INVALID` 时原子驱逐污染键
    fn evict_corrupted_signatures<'a>(
        &'a self,
        lookups: &'a [ThoughtSignatureLookup],
    ) -> BoxFuture<'a, Result<u64, ProviderStoreError>>;
}
