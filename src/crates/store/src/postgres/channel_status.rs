//! Unified, threshold-aligned channel status aggregation for both admins and customers.

use std::collections::{BTreeMap, HashMap};

use chrono::{DateTime, Utc};
use ovload_admin::model::{
    identity_access::{IdentityError, IdentityOwner, IdentityResult, IdentitySession},
    workspace_settings::{
        ChannelGroupQuality, ChannelMonitoringConfig, ChannelStatusBucket, ChannelStatusGroup,
        ChannelStatusSnapshot, ChannelStatusSummary, ChannelStatusWindow, WorkspaceSettingsKind,
        aggregate_channel_group_quality, evaluate_bucket_status, evaluate_channel_health,
        is_ignored_monitoring_error,
    },
};
use sqlx::{PgPool, Postgres, Row, Transaction};

use super::{identity::db_error, workspace_settings};

struct GroupMeta {
    id: String,
    name: String,
    enabled: bool,
    provider_counts: BTreeMap<String, u64>,
    quality: Option<ChannelGroupQuality>,
}

#[derive(Default)]
struct MetricAccum {
    effective_requests: i64,
    succeeded: i64,
    input_tokens: i64,
    cached_input_tokens: i64,
    ttft_samples: i64,
    ttft_sum_ms: f64,
}

impl MetricAccum {
    fn add_row(
        &mut self,
        outcome: &str,
        requests: i64,
        input_tokens: i64,
        cached_input_tokens: i64,
        ttft_samples: i64,
        ttft_sum_ms: f64,
    ) {
        self.effective_requests += requests;
        if outcome == "succeeded" {
            self.succeeded += requests;
        }
        self.input_tokens += input_tokens;
        self.cached_input_tokens += cached_input_tokens;
        self.ttft_samples += ttft_samples;
        self.ttft_sum_ms += ttft_sum_ms;
    }

    fn availability(&self) -> Option<f64> {
        if self.effective_requests > 0 {
            Some((self.succeeded as f64 / self.effective_requests as f64) * 100.0)
        } else {
            None
        }
    }

    fn cache_rate(&self) -> Option<f64> {
        if self.input_tokens > 0 {
            Some(((self.cached_input_tokens as f64 / self.input_tokens as f64) * 100.0).min(100.0))
        } else {
            None
        }
    }

    fn first_token_ms(&self) -> Option<f64> {
        if self.ttft_samples > 0 {
            Some(self.ttft_sum_ms / self.ttft_samples as f64)
        } else {
            None
        }
    }
}

pub(super) async fn read(
    pool: &PgPool,
    session: &IdentitySession,
    window: ChannelStatusWindow,
) -> IdentityResult<ChannelStatusSnapshot> {
    let mut tx = pool.begin().await.map_err(db_error)?;
    sqlx::query("set local statement_timeout='5s'")
        .execute(&mut *tx)
        .await
        .map_err(db_error)?;

    let pages = workspace_settings::load(&mut tx, WorkspaceSettingsKind::Pages, false).await?;
    let config = ChannelMonitoringConfig::from_pages(&pages.values);

    // Customers cannot access channel status when the page toggle is disabled.
    if matches!(session.owner, IdentityOwner::Customer { .. }) && !config.channel_status_enabled {
        return Err(IdentityError::Forbidden);
    }

    let now = Utc::now();
    if config.group_ids.is_empty() {
        tx.commit().await.map_err(db_error)?;
        return Ok(ChannelStatusSnapshot {
            window: window.as_str().to_owned(),
            fetched_at: now,
            summary: ChannelStatusSummary {
                availability: None,
                cache_rate: None,
            },
            thresholds: config.thresholds,
            groups: Vec::new(),
        });
    }

    let metas = load_monitored_groups(&mut tx, &config.group_ids).await?;
    if metas.is_empty() {
        tx.commit().await.map_err(db_error)?;
        return Ok(ChannelStatusSnapshot {
            window: window.as_str().to_owned(),
            fetched_at: now,
            summary: ChannelStatusSummary {
                availability: None,
                cache_rate: None,
            },
            thresholds: config.thresholds,
            groups: Vec::new(),
        });
    }

    let active_ids: Vec<String> = metas.iter().map(|g| g.id.clone()).collect();
    let bucket_secs = window.bucket_seconds();
    let bucket_count = window.bucket_count();
    let anchor_end_epoch = (now.timestamp().div_euclid(bucket_secs) + 1) * bucket_secs;
    let start_epoch = anchor_end_epoch - (bucket_count as i64) * bucket_secs;
    let from = DateTime::from_timestamp(start_epoch, 0).ok_or(IdentityError::Unavailable)?;

    let (mut active_totals, active_buckets) = query_bucketed_metrics(
        &mut tx,
        &active_ids,
        from,
        now,
        bucket_secs,
        &config.ignored_errors,
    )
    .await?;

    let enabled_ids: Vec<String> = metas
        .iter()
        .filter(|g| g.enabled)
        .map(|g| g.id.clone())
        .collect();
    let global = if enabled_ids.is_empty() {
        MetricAccum::default()
    } else {
        query_summary_metrics(&mut tx, &enabled_ids, from, now, &config.ignored_errors).await?
    };
    tx.commit().await.map_err(db_error)?;

    let mut groups_out = Vec::with_capacity(metas.len());
    for meta in metas {
        let metric_source = active_totals.remove(&meta.id).unwrap_or_default();
        let availability = metric_source.availability();
        let cache_rate = metric_source.cache_rate();
        let first_token_ms = metric_source.first_token_ms();
        let health = evaluate_channel_health(
            meta.enabled,
            metric_source.effective_requests,
            availability,
            cache_rate,
            first_token_ms,
            &config.thresholds,
        )
        .to_owned();

        let group_buckets = active_buckets.get(&meta.id);
        let mut history = Vec::with_capacity(bucket_count);
        for idx in 0..bucket_count {
            let bucket_epoch = start_epoch + (idx as i64) * bucket_secs;
            let bucket_dt = DateTime::from_timestamp(bucket_epoch, 0).unwrap_or(now);
            if let Some(acc) = group_buckets.and_then(|map| map.get(&bucket_epoch))
                && acc.effective_requests > 0
            {
                let b_avail = (acc.succeeded as f64 / acc.effective_requests as f64) * 100.0;
                let b_ttft = acc.first_token_ms();
                let b_cache = acc.cache_rate();
                let status = evaluate_bucket_status(
                    meta.enabled,
                    acc.effective_requests,
                    acc.succeeded,
                    acc.first_token_ms(),
                    &config.thresholds,
                )
                .to_owned();
                history.push(ChannelStatusBucket {
                    bucket: bucket_dt,
                    status,
                    availability: Some(b_avail),
                    cache_rate: b_cache,
                    first_token_ms: b_ttft,
                    requests: acc.effective_requests,
                });
            } else if !meta.enabled {
                history.push(ChannelStatusBucket {
                    bucket: bucket_dt,
                    status: "paused".to_owned(),
                    availability: None,
                    cache_rate: None,
                    first_token_ms: None,
                    requests: 0,
                });
            } else {
                history.push(ChannelStatusBucket {
                    bucket: bucket_dt,
                    status: "empty".to_owned(),
                    availability: None,
                    cache_rate: None,
                    first_token_ms: None,
                    requests: 0,
                });
            }
        }

        groups_out.push(ChannelStatusGroup {
            id: meta.id,
            name: meta.name,
            enabled: meta.enabled,
            provider_counts: meta.provider_counts,
            health,
            quality: meta.quality,
            availability,
            cache_rate,
            first_token_ms,
            total_requests: metric_source.effective_requests,
            history,
        });
    }

    Ok(ChannelStatusSnapshot {
        window: window.as_str().to_owned(),
        fetched_at: now,
        summary: ChannelStatusSummary {
            availability: global.availability(),
            cache_rate: global.cache_rate(),
        },
        thresholds: config.thresholds,
        groups: groups_out,
    })
}

async fn load_monitored_groups(
    tx: &mut Transaction<'_, Postgres>,
    group_ids: &[String],
) -> IdentityResult<Vec<GroupMeta>> {
    let rows = sqlx::query(
        "select g.id::text as id, g.name, g.enabled, g.platform,
                coalesce(members.provider_counts, '{}'::jsonb) as provider_counts,
                coalesce(quality.quality_normal, 0)::bigint as quality_normal,
                coalesce(quality.quality_suspected, 0)::bigint as quality_suspected,
                coalesce(quality.quality_degraded, 0)::bigint as quality_degraded,
                coalesce(quality.quality_checked_ats, array[]::text[]) as quality_checked_ats
         from account_groups g
         left join lateral (
           select jsonb_object_agg(counts.provider_kind, counts.provider_count) as provider_counts
           from (
             select a.provider_kind, count(*)::bigint as provider_count
             from account_group_accounts gm
             join provider_accounts a on a.id = gm.provider_account_id
             where gm.account_group_id = g.id
               and (g.platform is null or account_platform(g.platform) = account_platform(a.provider_kind))
             group by a.provider_kind
           ) counts
         ) members on true
         left join lateral (
           select
             count(*) filter (where a.quality_status_json ->> 'state' = 'normal')::bigint as quality_normal,
             count(*) filter (where a.quality_status_json ->> 'state' = 'suspected')::bigint as quality_suspected,
             count(*) filter (where a.quality_status_json ->> 'state' = 'degraded')::bigint as quality_degraded,
             coalesce(
               array_agg(a.quality_status_json ->> 'checkedAt') filter (
                 where a.quality_status_json ->> 'state' in ('normal', 'suspected', 'degraded')
                   and a.quality_status_json ->> 'checkedAt' is not null
               ),
               array[]::text[]
             ) as quality_checked_ats
           from account_group_accounts gm
           join provider_accounts a on a.id = gm.provider_account_id
           where gm.account_group_id = g.id
             and a.enabled
             and a.credential_state in ('ready', 'unknown')
             and (g.platform is null or account_platform(g.platform) = account_platform(a.provider_kind))
         ) quality on true
         where g.id::text = any($1::text[])",
    )
    .bind(group_ids)
    .fetch_all(&mut **tx)
    .await
    .map_err(db_error)?;

    let mut by_id = HashMap::with_capacity(rows.len());
    for row in rows {
        let id: String = row.try_get("id").map_err(db_error)?;
        let name: String = row.try_get("name").map_err(db_error)?;
        let enabled: bool = row.try_get("enabled").map_err(db_error)?;
        let platform: Option<String> = row.try_get("platform").map_err(db_error)?;
        let raw_counts: serde_json::Value = row.try_get("provider_counts").map_err(db_error)?;
        let quality_normal =
            u64::try_from(row.try_get::<i64, _>("quality_normal").map_err(db_error)?).unwrap_or(0);
        let quality_suspected =
            u64::try_from(row.try_get::<i64, _>("quality_suspected").map_err(db_error)?)
                .unwrap_or(0);
        let quality_degraded =
            u64::try_from(row.try_get::<i64, _>("quality_degraded").map_err(db_error)?)
                .unwrap_or(0);
        let checked_ats: Vec<String> = row.try_get("quality_checked_ats").map_err(db_error)?;
        let checked_at = checked_ats
            .iter()
            .filter_map(|raw| DateTime::parse_from_rfc3339(raw).ok())
            .map(|dt| dt.with_timezone(&Utc))
            .max();
        let quality = aggregate_channel_group_quality(
            quality_normal,
            quality_suspected,
            quality_degraded,
            checked_at,
        );
        let mut provider_counts =
            serde_json::from_value::<BTreeMap<String, u64>>(raw_counts).unwrap_or_default();
        if provider_counts.is_empty()
            && let Some(platform) = platform
            && !platform.trim().is_empty()
            && platform != "all"
        {
            provider_counts.insert(platform, 1);
        }
        by_id.insert(
            id.clone(),
            GroupMeta {
                id,
                name,
                enabled,
                provider_counts,
                quality,
            },
        );
    }

    // Preserve configured order in settings.
    let mut ordered = Vec::with_capacity(by_id.len());
    for id in group_ids {
        if let Some(meta) = by_id.remove(id) {
            ordered.push(meta);
        }
    }
    Ok(ordered)
}

async fn query_bucketed_metrics(
    tx: &mut Transaction<'_, Postgres>,
    group_ids: &[String],
    from: DateTime<Utc>,
    to: DateTime<Utc>,
    bucket_secs: i64,
    ignored_errors: &[String],
) -> IdentityResult<(
    HashMap<String, MetricAccum>,
    HashMap<String, HashMap<i64, MetricAccum>>,
)> {
    let rows = sqlx::query(
        "select
           grp.group_id,
           (floor(extract(epoch from m.started_at)::double precision / $4::double precision)::bigint * $4::bigint) as bucket_epoch,
           m.outcome,
           m.error_kind,
           m.client_status_code::int as client_status_code,
           m.upstream_status_code::int as upstream_status_code,
           (coalesce(m.error_details, '') ~* '(content_policy|content_filter|safety|moderation)') as content_policy_hint,
           (coalesce(m.error_details, '') ~* '(context_length|context_window|maximum context|max_tokens|too long)') as context_limit_hint,
           count(*)::bigint as requests,
           coalesce(sum(m.input_tokens), 0)::bigint as input_tokens,
           coalesce(sum(m.cached_input_tokens), 0)::bigint as cached_input_tokens,
           count(
             case
               when (m.request_observation_json #>> '{timings,local,firstTokenMs}') ~ '^[0-9]+(\\.[0-9]+)?$'
               then 1
             end
           )::bigint as ttft_samples,
           coalesce(sum(
             case
               when (m.request_observation_json #>> '{timings,local,firstTokenMs}') ~ '^[0-9]+(\\.[0-9]+)?$'
               then (m.request_observation_json #>> '{timings,local,firstTokenMs}')::double precision
             end
           ), 0)::double precision as ttft_sum_ms
         from model_requests m
         cross join lateral jsonb_array_elements_text(
           case
             when jsonb_typeof(m.request_observation_json #> '{routing,groupRefs}') = 'array'
             then m.request_observation_json #> '{routing,groupRefs}'
             else '[]'::jsonb
           end
         ) as grp(group_id)
         where m.owns_client_admission
           and m.outcome <> 'running'
           and m.started_at >= $1
           and m.started_at < $2
           and grp.group_id = any($3::text[])
         group by
           grp.group_id,
           bucket_epoch,
           m.outcome,
           m.error_kind,
           m.client_status_code,
           m.upstream_status_code,
           content_policy_hint,
           context_limit_hint",
    )
    .bind(from)
    .bind(to)
    .bind(group_ids)
    .bind(bucket_secs)
    .fetch_all(&mut **tx)
    .await
    .map_err(db_error)?;

    let mut totals: HashMap<String, MetricAccum> = HashMap::new();
    let mut buckets: HashMap<String, HashMap<i64, MetricAccum>> = HashMap::new();

    for row in rows {
        let outcome: String = row.try_get("outcome").map_err(db_error)?;
        let error_kind: Option<String> = row.try_get("error_kind").map_err(db_error)?;
        let client_status: Option<i32> = row.try_get("client_status_code").map_err(db_error)?;
        let upstream_status: Option<i32> = row.try_get("upstream_status_code").map_err(db_error)?;
        let content_policy_hint: bool = row.try_get("content_policy_hint").map_err(db_error)?;
        let context_limit_hint: bool = row.try_get("context_limit_hint").map_err(db_error)?;

        if outcome != "succeeded"
            && is_ignored_monitoring_error(
                ignored_errors,
                &outcome,
                error_kind.as_deref(),
                client_status,
                upstream_status,
                content_policy_hint,
                context_limit_hint,
            )
        {
            continue;
        }

        let group_id: String = row.try_get("group_id").map_err(db_error)?;
        let bucket_epoch: i64 = row.try_get("bucket_epoch").map_err(db_error)?;
        let requests: i64 = row.try_get("requests").map_err(db_error)?;
        let input_tokens: i64 = row.try_get("input_tokens").map_err(db_error)?;
        let cached_input_tokens: i64 = row.try_get("cached_input_tokens").map_err(db_error)?;
        let ttft_samples: i64 = row.try_get("ttft_samples").map_err(db_error)?;
        let ttft_sum_ms: f64 = row.try_get("ttft_sum_ms").map_err(db_error)?;

        totals.entry(group_id.clone()).or_default().add_row(
            &outcome,
            requests,
            input_tokens,
            cached_input_tokens,
            ttft_samples,
            ttft_sum_ms,
        );
        buckets
            .entry(group_id)
            .or_default()
            .entry(bucket_epoch)
            .or_default()
            .add_row(
                &outcome,
                requests,
                input_tokens,
                cached_input_tokens,
                ttft_samples,
                ttft_sum_ms,
            );
    }

    Ok((totals, buckets))
}

async fn query_summary_metrics(
    tx: &mut Transaction<'_, Postgres>,
    group_ids: &[String],
    from: DateTime<Utc>,
    to: DateTime<Utc>,
    ignored_errors: &[String],
) -> IdentityResult<MetricAccum> {
    let rows = sqlx::query(
        "select
           m.outcome,
           m.error_kind,
           m.client_status_code::int as client_status_code,
           m.upstream_status_code::int as upstream_status_code,
           (coalesce(m.error_details, '') ~* '(content_policy|content_filter|safety|moderation)') as content_policy_hint,
           (coalesce(m.error_details, '') ~* '(context_length|context_window|maximum context|max_tokens|too long)') as context_limit_hint,
           count(*)::bigint as requests,
           coalesce(sum(m.input_tokens), 0)::bigint as input_tokens,
           coalesce(sum(m.cached_input_tokens), 0)::bigint as cached_input_tokens,
           count(
             case
               when (m.request_observation_json #>> '{timings,local,firstTokenMs}') ~ '^[0-9]+(\\.[0-9]+)?$'
               then 1
             end
           )::bigint as ttft_samples,
           coalesce(sum(
             case
               when (m.request_observation_json #>> '{timings,local,firstTokenMs}') ~ '^[0-9]+(\\.[0-9]+)?$'
               then (m.request_observation_json #>> '{timings,local,firstTokenMs}')::double precision
             end
           ), 0)::double precision as ttft_sum_ms
         from model_requests m
         where m.owns_client_admission
           and m.outcome <> 'running'
           and m.started_at >= $1
           and m.started_at < $2
           and (m.request_observation_json #> '{routing,groupRefs}') ?| $3::text[]
         group by
           m.outcome,
           m.error_kind,
           m.client_status_code,
           m.upstream_status_code,
           content_policy_hint,
           context_limit_hint",
    )
    .bind(from)
    .bind(to)
    .bind(group_ids)
    .fetch_all(&mut **tx)
    .await
    .map_err(db_error)?;

    let mut totals = MetricAccum::default();
    for row in rows {
        let outcome: String = row.try_get("outcome").map_err(db_error)?;
        let error_kind: Option<String> = row.try_get("error_kind").map_err(db_error)?;
        let client_status: Option<i32> = row.try_get("client_status_code").map_err(db_error)?;
        let upstream_status: Option<i32> = row.try_get("upstream_status_code").map_err(db_error)?;
        let content_policy_hint: bool = row.try_get("content_policy_hint").map_err(db_error)?;
        let context_limit_hint: bool = row.try_get("context_limit_hint").map_err(db_error)?;

        if outcome != "succeeded"
            && is_ignored_monitoring_error(
                ignored_errors,
                &outcome,
                error_kind.as_deref(),
                client_status,
                upstream_status,
                content_policy_hint,
                context_limit_hint,
            )
        {
            continue;
        }

        let requests: i64 = row.try_get("requests").map_err(db_error)?;
        let input_tokens: i64 = row.try_get("input_tokens").map_err(db_error)?;
        let cached_input_tokens: i64 = row.try_get("cached_input_tokens").map_err(db_error)?;
        let ttft_samples: i64 = row.try_get("ttft_samples").map_err(db_error)?;
        let ttft_sum_ms: f64 = row.try_get("ttft_sum_ms").map_err(db_error)?;

        totals.add_row(
            &outcome,
            requests,
            input_tokens,
            cached_input_tokens,
            ttft_samples,
            ttft_sum_ms,
        );
    }

    Ok(totals)
}
