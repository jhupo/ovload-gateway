//! PostgreSQL `gemini_account_metadata`（`0070` 迁移表）CAS 版本围栏仓储

use futures::future::BoxFuture;
use ovload_core::{
    account::{CredentialRevision, ProviderAccountId},
    provider_ports::{
        GeminiAccountMetadataPort, GeminiAccountMetadataRecord, ProviderStoreError,
        ProviderStoreErrorKind,
    },
};
use sqlx::{PgPool, Row};

#[derive(Clone)]
pub struct PgGeminiAccountMetadataRepository {
    pool: PgPool,
    cipher: super::ProviderCredentialCipher,
}

impl PgGeminiAccountMetadataRepository {
    #[must_use]
    pub const fn new(pool: PgPool, cipher: super::ProviderCredentialCipher) -> Self {
        Self { pool, cipher }
    }
}

impl GeminiAccountMetadataPort for PgGeminiAccountMetadataRepository {
    fn project_reference(&self, project: &str) -> String {
        self.cipher.project_reference(project)
    }

    fn read_metadata<'a>(
        &'a self,
        account_id: &'a ProviderAccountId,
    ) -> BoxFuture<'a, Result<Option<GeminiAccountMetadataRecord>, ProviderStoreError>> {
        Box::pin(async move {
            let row = sqlx::query(
                r#"
                SELECT
                    account_id,
                    channel_kind,
                    cloudaicompanion_project,
                    onboarding_state,
                    google_one_ai_credits_available,
                    google_one_ai_credit_balance,
                    action_required_verify_url
                FROM gemini_account_metadata
                WHERE account_id = $1
                "#,
            )
            .bind(account_id.as_str())
            .fetch_optional(&self.pool)
            .await
            .map_err(|_| {
                ProviderStoreError::new(ProviderStoreErrorKind::Unavailable, "gemini_metadata.read")
            })?;

            let Some(row) = row else {
                return Ok(None);
            };
            let id_str: String = row.try_get("account_id").map_err(|_| {
                ProviderStoreError::new(ProviderStoreErrorKind::InvalidData, "gemini_metadata.read")
            })?;
            let parsed_id = ProviderAccountId::new(id_str).map_err(|_| {
                ProviderStoreError::new(ProviderStoreErrorKind::InvalidData, "gemini_metadata.read")
            })?;

            let read_invalid = || {
                ProviderStoreError::new(ProviderStoreErrorKind::InvalidData, "gemini_metadata.read")
            };
            Ok(Some(GeminiAccountMetadataRecord {
                account_id: parsed_id,
                channel_kind: row.try_get("channel_kind").map_err(|_| read_invalid())?,
                cloudaicompanion_project: row
                    .try_get("cloudaicompanion_project")
                    .map_err(|_| read_invalid())?,
                onboarding_state: row
                    .try_get("onboarding_state")
                    .map_err(|_| read_invalid())?,
                google_one_ai_credits_available: row
                    .try_get("google_one_ai_credits_available")
                    .map_err(|_| read_invalid())?,
                google_one_ai_credit_balance: row
                    .try_get("google_one_ai_credit_balance")
                    .map_err(|_| read_invalid())?,
                action_required_verify_url: row
                    .try_get("action_required_verify_url")
                    .map_err(|_| read_invalid())?,
            }))
        })
    }

    fn upsert_fenced<'a>(
        &'a self,
        record: GeminiAccountMetadataRecord,
        expected_revision: CredentialRevision,
    ) -> BoxFuture<'a, Result<bool, ProviderStoreError>> {
        Box::pin(async move {
            let expected = i64::try_from(expected_revision.get()).map_err(|_| {
                ProviderStoreError::new(
                    ProviderStoreErrorKind::InvalidData,
                    "gemini_metadata.upsert",
                )
            })?;
            let result = sqlx::query(
                r#"
                INSERT INTO gemini_account_metadata (
                    account_id,
                    channel_kind,
                    cloudaicompanion_project,
                    onboarding_state,
                    google_one_ai_credits_available,
                    google_one_ai_credit_balance,
                    action_required_verify_url,
                    last_quota_synced_at,
                    updated_at
                )
                SELECT
                    pa.id, $2, $3, $4, $5, $6, $7, NOW(), NOW()
                FROM provider_accounts pa
                WHERE pa.id = $1 AND pa.credential_revision = $8
                ON CONFLICT (account_id) DO UPDATE SET
                    channel_kind = EXCLUDED.channel_kind,
                    cloudaicompanion_project = COALESCE(EXCLUDED.cloudaicompanion_project, gemini_account_metadata.cloudaicompanion_project),
                    onboarding_state = EXCLUDED.onboarding_state,
                    google_one_ai_credits_available = EXCLUDED.google_one_ai_credits_available,
                    google_one_ai_credit_balance = EXCLUDED.google_one_ai_credit_balance,
                    action_required_verify_url = EXCLUDED.action_required_verify_url,
                    last_quota_synced_at = NOW(),
                    updated_at = NOW()
                "#,
            )
            .bind(record.account_id.as_str())
            .bind(&record.channel_kind)
            .bind(&record.cloudaicompanion_project)
            .bind(&record.onboarding_state)
            .bind(record.google_one_ai_credits_available)
            .bind(record.google_one_ai_credit_balance)
            .bind(&record.action_required_verify_url)
            .bind(expected)
            .execute(&self.pool)
            .await
            .map_err(|_| {
                ProviderStoreError::new(
                    ProviderStoreErrorKind::Unavailable,
                    "gemini_metadata.upsert",
                )
            })?;

            Ok(result.rows_affected() > 0)
        })
    }

    fn record_action_required<'a>(
        &'a self,
        account_id: &'a ProviderAccountId,
        expected_revision: CredentialRevision,
        verify_url: Option<&'a str>,
    ) -> BoxFuture<'a, Result<bool, ProviderStoreError>> {
        Box::pin(async move {
            let expected = i64::try_from(expected_revision.get()).map_err(|_| {
                ProviderStoreError::new(
                    ProviderStoreErrorKind::InvalidData,
                    "gemini_metadata.action_required",
                )
            })?;
            let result = sqlx::query(
                r#"
                INSERT INTO gemini_account_metadata (
                    account_id,
                    channel_kind,
                    onboarding_state,
                    action_required_verify_url,
                    updated_at
                )
                SELECT pa.id, 'antigravity', 'failed', $2, NOW()
                FROM provider_accounts pa
                WHERE pa.id = $1 AND pa.credential_revision = $3
                ON CONFLICT (account_id) DO UPDATE SET
                    action_required_verify_url = EXCLUDED.action_required_verify_url,
                    updated_at = NOW()
                "#,
            )
            .bind(account_id.as_str())
            .bind(verify_url)
            .bind(expected)
            .execute(&self.pool)
            .await
            .map_err(|_| {
                ProviderStoreError::new(
                    ProviderStoreErrorKind::Unavailable,
                    "gemini_metadata.action_required",
                )
            })?;

            Ok(result.rows_affected() > 0)
        })
    }
}
