use super::*;
use ovload_admin::{model::audit::MutationAuditOperation, ports::quality_probe::QualityProbeStore};
use ovload_core::account::{AccountQualitySnapshot, QualityProbePolicy};

#[async_trait]
impl QualityProbeStore for PgAdminAccountStore {
    async fn due_quality_probe_accounts(
        &self,
        now: DateTime<Utc>,
        policy: &QualityProbePolicy,
        limit: u32,
    ) -> AdminStoreResult<Vec<String>> {
        sqlx::query_scalar(
            "select id from provider_accounts
             where enabled and credential_state in ('ready', 'unknown')
               and coalesce((quality_status_json ->> 'scheduleOverride')::boolean, $1)
               and coalesce((quality_status_json ->> 'checkedAt')::timestamptz, '-infinity'::timestamptz) <= $2
               and coalesce((quality_status_json ->> 'deferredUntil')::timestamptz, '-infinity'::timestamptz) <= $3
             order by coalesce((quality_status_json ->> 'checkedAt')::timestamptz, '-infinity'::timestamptz), id
             limit $4",
        )
        .bind(policy.enabled)
        .bind(now - chrono::Duration::hours(i64::from(policy.interval_hours)))
        .bind(now)
        .bind(i64::from(limit))
        .fetch_all(&self.pool)
        .await
        .map_err(|source| quality_error("list due quality probes", source))
    }

    async fn save_quality_status(
        &self,
        account_id: &str,
        snapshot: &AccountQualitySnapshot,
        context: Option<&MutationContext>,
    ) -> AdminStoreResult<u64> {
        let expected = i64::try_from(snapshot.revision)
            .ok().filter(|value| *value < i64::MAX)
            .ok_or_else(|| AdminStoreError::new(AdminStoreErrorKind::Invalid, ENTITY, "invalid quality revision"))?;
        let mut tx = self.pool.begin().await.map_err(|source| quality_error("begin quality update", source))?;
        let audit = if let Some(context) = context {
            let revision = bump_config_revision_in_transaction(&mut tx)
                .await.map_err(|error| admin_store_error(ENTITY, error))?;
            Some((context, revision))
        } else {
            None
        };
        let saved = sqlx::query(
            "update provider_accounts set quality_status_json = jsonb_set($2, '{revision}', to_jsonb($3::bigint + 1))
             where id = $1 and coalesce((quality_status_json ->> 'revision')::bigint, 0) = $3",
        )
        .bind(account_id)
        .bind(sqlx::types::Json(snapshot))
        .bind(expected)
        .execute(&mut *tx)
        .await
        .map_err(|source| quality_error("save quality status", source))?;
        if saved.rows_affected() != 1 {
            return Err(AdminStoreError::new(AdminStoreErrorKind::Conflict, ENTITY, "quality status changed"));
        }
        if let Some((context, revision)) = audit {
            append_admin_audit_event_in_transaction(
                &mut tx,
                mutation_audit(context, MutationAuditOperation::ProviderAccountUpdate, account_id, vec!["quality_status".to_owned()]),
                revision,
            )
            .await.map_err(|error| admin_store_error(ENTITY, error))?;
        }
        tx.commit().await.map_err(|source| quality_error("commit quality update", source))?;
        Ok(snapshot.revision + 1)
    }
}

fn quality_error(operation: &'static str, source: sqlx::Error) -> AdminStoreError {
    admin_store_error(ENTITY, postgres_unavailable(operation, source))
}
