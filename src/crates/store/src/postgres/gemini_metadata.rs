//! PostgreSQL storage for Gemini metadata with account revision guards.

use futures::future::BoxFuture;
use ovload_core::{
    account::{CredentialRevision, ProviderAccountId},
    provider_ports::{
        GeminiAccountMetadataPort, GeminiAccountMetadataRecord, ProviderStoreError,
        ProviderStoreErrorKind,
    },
};
use sqlx::PgPool;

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
                    action_required_verify_url,
                    last_quota_synced_at,
                    updated_at
                )
                SELECT
                    pa.id, $2, $3, $4, $5, $6, NOW(), NOW()
                FROM provider_accounts pa
                WHERE pa.id = $1 AND pa.credential_revision = $7
                ON CONFLICT (account_id) DO UPDATE SET
                    channel_kind = EXCLUDED.channel_kind,
                    cloudaicompanion_project = COALESCE(EXCLUDED.cloudaicompanion_project, gemini_account_metadata.cloudaicompanion_project),
                    onboarding_state = EXCLUDED.onboarding_state,
                    google_one_ai_credits_available = EXCLUDED.google_one_ai_credits_available,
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

    fn clear_action_required<'a>(
        &'a self,
        account_id: &'a ProviderAccountId,
        expected_revision: CredentialRevision,
    ) -> BoxFuture<'a, Result<(), ProviderStoreError>> {
        Box::pin(async move {
            let expected = i64::try_from(expected_revision.get()).map_err(|_| {
                ProviderStoreError::new(ProviderStoreErrorKind::InvalidData, "gemini_metadata.clear_action_required")
            })?;
            sqlx::query(
                "update gemini_account_metadata m set action_required_verify_url = null, updated_at = now()
                 from provider_accounts a where m.account_id = a.id and a.id = $1
                 and a.credential_revision = $2 and m.action_required_verify_url is not null",
            )
            .bind(account_id.as_str())
            .bind(expected)
            .execute(&self.pool)
            .await
            .map_err(|_| ProviderStoreError::new(ProviderStoreErrorKind::Unavailable, "gemini_metadata.clear_action_required"))?;
            Ok(())
        })
    }
}
