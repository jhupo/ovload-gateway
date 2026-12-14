//! 分布式思维签名（`thoughtSignature`）Redis 缓存适配器（TTL 7200s + 400 污染原子驱逐）

use std::time::Duration;

use futures::future::BoxFuture;
use ovload_core::provider_ports::{
    ProviderStoreError, ProviderStoreErrorKind, ThoughtSignatureLookup, ThoughtSignatureStorePort,
};
use redis::{AsyncCommands, aio::ConnectionManager};

use crate::StoreResult;

use super::{namespace, resource_fingerprint};

#[derive(Clone)]
pub struct RedisThoughtSignatureRepository {
    connection: ConnectionManager,
    namespace: String,
}

impl RedisThoughtSignatureRepository {
    pub fn new(connection: ConnectionManager, key_namespace: &str) -> StoreResult<Self> {
        Ok(Self {
            connection,
            namespace: namespace(key_namespace)?,
        })
    }

    fn call_id_key(&self, tool_call_id: &str) -> Result<String, ProviderStoreError> {
        let fp = resource_fingerprint("thought signature call_id", tool_call_id).map_err(|_| {
            ProviderStoreError::new(ProviderStoreErrorKind::InvalidData, "thought_signature.key")
        })?;
        Ok(format!(
            "{}:gemini:thought-sig:v2:call:{fp}",
            self.namespace
        ))
    }

    fn text_digest_key(&self, session_text_digest: &str) -> Result<String, ProviderStoreError> {
        let fp = resource_fingerprint("thought signature text_digest", session_text_digest)
            .map_err(|_| {
                ProviderStoreError::new(
                    ProviderStoreErrorKind::InvalidData,
                    "thought_signature.key",
                )
            })?;
        Ok(format!(
            "{}:gemini:thought-sig:v2:text:{fp}",
            self.namespace
        ))
    }
}

impl ThoughtSignatureStorePort for RedisThoughtSignatureRepository {
    fn store_signature<'a>(
        &'a self,
        tool_call_id: Option<&'a str>,
        session_text_digest: Option<&'a str>,
        signature: &'a str,
        ttl: Duration,
    ) -> BoxFuture<'a, Result<(), ProviderStoreError>> {
        Box::pin(async move {
            if signature.is_empty() {
                return Ok(());
            }
            let ttl_secs = ttl.as_secs().max(1);
            let mut conn = self.connection.clone();
            if let Some(call_id) = tool_call_id.filter(|v| !v.is_empty()) {
                let key = self.call_id_key(call_id)?;
                let _: () = conn.set_ex(key, signature, ttl_secs).await.map_err(|_| {
                    ProviderStoreError::new(
                        ProviderStoreErrorKind::Unavailable,
                        "thought_signature.store",
                    )
                })?;
            }
            if let Some(digest) = session_text_digest.filter(|v| !v.is_empty()) {
                let key = self.text_digest_key(digest)?;
                let _: () = conn.set_ex(key, signature, ttl_secs).await.map_err(|_| {
                    ProviderStoreError::new(
                        ProviderStoreErrorKind::Unavailable,
                        "thought_signature.store",
                    )
                })?;
            }
            Ok(())
        })
    }

    fn resolve_signature<'a>(
        &'a self,
        lookup: &'a ThoughtSignatureLookup,
    ) -> BoxFuture<'a, Result<Option<String>, ProviderStoreError>> {
        Box::pin(async move {
            let mut conn = self.connection.clone();
            if let Some(call_id) = lookup.tool_call_id.as_deref().filter(|v| !v.is_empty()) {
                let key = self.call_id_key(call_id)?;
                let found: Option<String> = conn.get(key).await.map_err(|_| {
                    ProviderStoreError::new(
                        ProviderStoreErrorKind::Unavailable,
                        "thought_signature.resolve",
                    )
                })?;
                if found.is_some() {
                    return Ok(found);
                }
            }
            if let Some(digest) = lookup
                .session_text_digest
                .as_deref()
                .filter(|v| !v.is_empty())
            {
                let key = self.text_digest_key(digest)?;
                let found: Option<String> = conn.get(key).await.map_err(|_| {
                    ProviderStoreError::new(
                        ProviderStoreErrorKind::Unavailable,
                        "thought_signature.resolve",
                    )
                })?;
                if found.is_some() {
                    return Ok(found);
                }
            }
            Ok(None)
        })
    }

    fn evict_corrupted_signatures<'a>(
        &'a self,
        lookups: &'a [ThoughtSignatureLookup],
    ) -> BoxFuture<'a, Result<u64, ProviderStoreError>> {
        Box::pin(async move {
            let mut keys = Vec::new();
            for lookup in lookups {
                if let Some(call_id) = lookup.tool_call_id.as_deref().filter(|v| !v.is_empty()) {
                    keys.push(self.call_id_key(call_id)?);
                }
                if let Some(digest) = lookup
                    .session_text_digest
                    .as_deref()
                    .filter(|v| !v.is_empty())
                {
                    keys.push(self.text_digest_key(digest)?);
                }
            }
            if keys.is_empty() {
                return Ok(0);
            }
            let mut conn = self.connection.clone();
            let deleted: u64 = conn.del(keys).await.map_err(|_| {
                ProviderStoreError::new(
                    ProviderStoreErrorKind::Unavailable,
                    "thought_signature.evict",
                )
            })?;
            Ok(deleted)
        })
    }
}
