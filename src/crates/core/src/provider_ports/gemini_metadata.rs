//! Gemini 双通道与 `GOOGLE_ONE_AI` 积分池元数据存储端口（对应 `0070` 迁移表）

use futures::future::BoxFuture;

use crate::account::{CredentialRevision, ProviderAccountId};

use super::ProviderStoreError;

/// 存储在 `gemini_account_metadata` 表的非敏感路由与激活投影
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct GeminiAccountMetadataRecord {
    pub account_id: ProviderAccountId,
    pub channel_kind: String,
    pub cloudaicompanion_project: Option<String>,
    pub onboarding_state: String,
    pub google_one_ai_credits_available: bool,
    pub google_one_ai_credit_balance: Option<i64>,
    pub action_required_verify_url: Option<String>,
}

/// 受 `provider_accounts.revision` CAS 围栏保护的 Gemini 元数据端口（ADR 0027 / ADR 0032）
pub trait GeminiAccountMetadataPort: Send + Sync {
    fn project_reference(&self, project: &str) -> String;

    fn read_metadata<'a>(
        &'a self,
        account_id: &'a ProviderAccountId,
    ) -> BoxFuture<'a, Result<Option<GeminiAccountMetadataRecord>, ProviderStoreError>>;

    /// 仅当 `provider_accounts.revision == expected_revision` 时原子写入或更新元数据
    fn upsert_fenced<'a>(
        &'a self,
        record: GeminiAccountMetadataRecord,
        expected_revision: CredentialRevision,
    ) -> BoxFuture<'a, Result<bool, ProviderStoreError>>;

    /// 命中 403 `VALIDATION_REQUIRED` 时原子记录 `verify_url`
    fn record_action_required<'a>(
        &'a self,
        account_id: &'a ProviderAccountId,
        expected_revision: CredentialRevision,
        verify_url: Option<&'a str>,
    ) -> BoxFuture<'a, Result<bool, ProviderStoreError>>;
}
