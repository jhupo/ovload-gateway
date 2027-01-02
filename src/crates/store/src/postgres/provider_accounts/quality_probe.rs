use super::*;
use ovload_admin::{
    model::{
        audit::MutationAuditOperation,
        workspace_settings::{ChannelMonitoringConfig, WorkspaceSettingsKind},
    },
    ports::quality_probe::{ChannelQualityProbeSchedule, QualityProbeStore},
};
use ovload_core::account::AccountQualitySnapshot;

#[async_trait]
impl QualityProbeStore for PgAdminAccountStore {
    async fn load_channel_quality_probe_schedule(
        &self,
    ) -> AdminStoreResult<ChannelQualityProbeSchedule> {
        let values: Option<serde_json::Value> =
            sqlx::query_scalar("select values from workspace_settings where kind = 'pages'")
                .fetch_optional(&self.pool)
                .await
                .map_err(|source| quality_error("load channel quality probe schedule", source))?;
        let values = values.unwrap_or_else(|| WorkspaceSettingsKind::Pages.defaults());
        let config = ChannelMonitoringConfig::from_pages(&values);
        Ok(ChannelQualityProbeSchedule {
            enabled: config.quality_probe.enabled,
            interval_hours: config.quality_probe.interval_hours,
            group_ids: config.group_ids,
        })
    }

    async fn due_quality_probe_accounts(
        &self,
        now: DateTime<Utc>,
        schedule: &ChannelQualityProbeSchedule,
        limit: u32,
    ) -> AdminStoreResult<Vec<String>> {
        if !schedule.enabled || schedule.group_ids.is_empty() || limit == 0 {
            return Ok(Vec::new());
        }
        sqlx::query_scalar(
            "select a.id from provider_accounts a
             where a.enabled and a.credential_state in ('ready', 'unknown')
               and exists (
                 select 1
                 from account_group_accounts gm
                 join account_groups g on g.id = gm.account_group_id
                 where gm.provider_account_id = a.id
                   and g.enabled
                   and g.id::text = any($1::text[])
                   and (g.platform is null or account_platform(g.platform) = account_platform(a.provider_kind))
               )
               and coalesce((a.quality_status_json ->> 'checkedAt')::timestamptz, '-infinity'::timestamptz) <= $2
               and coalesce((a.quality_status_json ->> 'deferredUntil')::timestamptz, '-infinity'::timestamptz) <= $3
             order by coalesce((a.quality_status_json ->> 'checkedAt')::timestamptz, '-infinity'::timestamptz), a.id
             limit $4",
        )
        .bind(&schedule.group_ids)
        .bind(now - chrono::Duration::hours(i64::from(schedule.interval_hours)))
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
            .ok()
            .filter(|value| *value < i64::MAX)
            .ok_or_else(|| {
                AdminStoreError::new(AdminStoreErrorKind::Invalid, ENTITY, "invalid quality revision")
            })?;
        let mut tx = self
            .pool
            .begin()
            .await
            .map_err(|source| quality_error("begin quality update", source))?;
        let audit = if let Some(context) = context {
            let revision = bump_config_revision_in_transaction(&mut tx)
                .await
                .map_err(|error| admin_store_error(ENTITY, error))?;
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
            return Err(AdminStoreError::new(
                AdminStoreErrorKind::Conflict,
                ENTITY,
                "quality status changed",
            ));
        }
        if let Some((context, revision)) = audit {
            append_admin_audit_event_in_transaction(
                &mut tx,
                mutation_audit(
                    context,
                    MutationAuditOperation::ProviderAccountUpdate,
                    account_id,
                    vec!["quality_status".to_owned()],
                ),
                revision,
            )
            .await
            .map_err(|error| admin_store_error(ENTITY, error))?;
        }
        tx.commit()
            .await
            .map_err(|source| quality_error("commit quality update", source))?;
        Ok(snapshot.revision + 1)
    }
}

fn quality_error(operation: &'static str, source: sqlx::Error) -> AdminStoreError {
    admin_store_error(ENTITY, postgres_unavailable(operation, source))
}
