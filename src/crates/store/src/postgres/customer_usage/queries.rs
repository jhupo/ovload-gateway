//! Parameterized owner filters are applied before pagination and aggregation.

use chrono::{DateTime, Utc};
use ovload_admin::model::{
    customer_usage::{CustomerUsageFilter, CustomerUsageRecord},
    identity_access::{IdentityError, IdentityResult},
};
use ovload_core::{
    access::{TenantId, UserId},
    engine::ModelRequestId,
    time::DeploymentTimeZone,
};
use sqlx::{Postgres, QueryBuilder, Row as _, Transaction, postgres::PgRow};

use super::{super::identity::db_error, mapping};

pub(super) const AGGREGATE_ROW_LIMIT: u64 = 100_000;

const RETAIL_JOIN: &str = " left join commerce_request_settlements b on b.operation_id=m.id
    and b.tenant_id=m.tenant_id and b.user_id=m.user_id and b.model_key_id=m.client_api_key_ref ";

const DIMENSIONS: &str = include_str!("dimensions.sql");

fn needs_dimensions(filter: &CustomerUsageFilter) -> bool {
    filter.group_id.is_some() || filter.funding.is_some() || filter.billing_unit.is_some()
}

fn scope(
    query: &mut QueryBuilder<Postgres>,
    tenant: TenantId,
    user: UserId,
    filter: Option<&CustomerUsageFilter>,
) {
    query
        .push(" where m.owns_client_admission and m.outcome='succeeded' and m.tenant_id=")
        .push_bind(tenant.as_uuid())
        .push(" and m.user_id=")
        .push_bind(user.as_uuid())
        .push(" and (m.provider_kind is distinct from 'openai' or m.request_kind is distinct from 'prewarm')");
    if let Some(filter) = filter {
        query
            .push(" and m.started_at>=")
            .push_bind(filter.from())
            .push(" and m.started_at<")
            .push_bind(filter.to());
        if let Some(key) = filter.api_key_id() {
            query
                .push(" and m.client_api_key_ref=")
                .push_bind(key.as_str().to_owned());
        }
        if let Some(model) = filter.public_model_id() {
            query
                .push(" and m.requested_model_id=")
                .push_bind(model.as_str().to_owned());
        }
        for (column, value) in [
            ("k.account_group_id", &filter.group_id),
            ("m.client_transport", &filter.transport),
            ("payment.funding", &filter.funding),
            ("units.billing_unit", &filter.billing_unit),
        ] {
            if let Some(value) = value {
                query
                    .push(" and ")
                    .push(column)
                    .push("=")
                    .push_bind(value.clone());
            }
        }
        if let Some(compact) = filter.compact {
            query
                .push(" and (m.request_observation_json #>> '{request,compact}')::boolean=")
                .push_bind(compact);
        }
        if let Some(outcome) = filter.outcome() {
            query.push(" and m.outcome=").push_bind(outcome.as_str());
        }
    }
}

pub(super) async fn position(
    tx: &mut Transaction<'_, Postgres>,
    tenant: TenantId,
    user: UserId,
    filter: &CustomerUsageFilter,
    cursor: &ModelRequestId,
) -> IdentityResult<(DateTime<Utc>, String, String)> {
    let mut query = QueryBuilder::<Postgres>::new(
        "select m.started_at,m.id,coalesce(m.requested_model_id,'') as model from model_requests m",
    );
    if needs_dimensions(filter) {
        query.push(DIMENSIONS);
    }
    scope(&mut query, tenant, user, Some(filter));
    query.push(" and m.id=").push_bind(cursor.as_str());
    let row = query
        .build()
        .fetch_optional(&mut **tx)
        .await
        .map_err(db_error)?
        .ok_or(IdentityError::Invalid)?;
    Ok((
        row.try_get("started_at").map_err(db_error)?,
        row.try_get("id").map_err(db_error)?,
        row.try_get("model").map_err(db_error)?,
    ))
}

pub(super) async fn records(
    tx: &mut Transaction<'_, Postgres>,
    tenant: TenantId,
    user: UserId,
    filter: Option<&CustomerUsageFilter>,
    position: Option<(DateTime<Utc>, String, String)>,
    request: Option<&ModelRequestId>,
    limit: i64,
) -> IdentityResult<Vec<CustomerUsageRecord>> {
    let mut query = QueryBuilder::<Postgres>::new("select m.id,m.client_api_key_ref,m.requested_model_id,m.operation,m.outcome,m.client_status_code,m.started_at,m.completed_at,
        jsonb_build_object('key_name',coalesce(m.request_observation_json #>> '{request,clientApiKeyNameSnapshot}',k.name),
            'reasoning_effort',m.request_observation_json #>> '{request,reasoningEffort}',
            'endpoint',split_part(m.request_observation_json #>> '{request,endpoint}','?',1),
            'ip',m.request_observation_json #>> '{request,clientIp}','host',m.request_observation_json #>> '{request,host}','user_agent',m.request_observation_json #>> '{request,userAgent}',
            'group_name',g.name,'transport',m.client_transport,'funding',payment.funding,'billing_unit',units.billing_unit) as context,
        m.input_tokens,m.output_tokens,m.cached_input_tokens,m.cache_write_input_tokens,m.reasoning_output_tokens,m.total_tokens,m.billing_snapshot_json,
        (m.request_observation_json #>> '{timings,local,firstTokenMs}')::bigint as first_token_ms,
        (m.request_observation_json #>> '{timings,local,latencyMs}')::bigint as latency_ms,
        case when b.state='settled' then b.settled_usd::text end as retail_charge_usd,b.state as retail_state
        from model_requests m");
    query.push(RETAIL_JOIN).push(DIMENSIONS);
    scope(&mut query, tenant, user, filter);
    let model_sort = filter.is_some_and(|f| f.sort_model);
    let ascending = filter.is_some_and(|f| f.ascending);
    let model = "coalesce(m.requested_model_id,'') collate \"C\"";
    if let Some((started, id, model_value)) = position {
        query.push(" and (");
        if model_sort {
            query.push(model).push(",");
        }
        query
            .push("m.started_at,m.id)")
            .push(if ascending { ">(" } else { "<(" });
        if model_sort {
            query.push_bind(model_value).push(",");
        }
        query.push_bind(started).push(",").push_bind(id).push(")");
    }
    if let Some(request) = request {
        query.push(" and m.id=").push_bind(request.as_str());
    }
    let direction = if ascending { " asc" } else { " desc" };
    query.push(" order by ");
    if model_sort {
        query.push(model).push(direction).push(",");
    }
    query
        .push("m.started_at")
        .push(direction)
        .push(",m.id")
        .push(direction)
        .push(" limit ")
        .push_bind(limit);
    query
        .build()
        .fetch_all(&mut **tx)
        .await
        .map_err(db_error)?
        .iter()
        .map(mapping::record)
        .collect()
}

pub(super) async fn aggregate(
    tx: &mut Transaction<'_, Postgres>,
    tenant: TenantId,
    user: UserId,
    filter: &CustomerUsageFilter,
    timezone: Option<DeploymentTimeZone>,
) -> IdentityResult<Vec<PgRow>> {
    let mut query = QueryBuilder::<Postgres>::new("with bounded as (select m.id,m.tenant_id,m.user_id,m.client_api_key_ref,m.started_at,m.outcome,(m.request_observation_json #>> '{timings,local,latencyMs}')::bigint as latency_ms,
        m.input_tokens,m.output_tokens,m.cached_input_tokens,m.cache_write_input_tokens,m.reasoning_output_tokens,m.total_tokens from model_requests m");
    if needs_dimensions(filter) {
        query.push(DIMENSIONS);
    }
    scope(&mut query, tenant, user, Some(filter));
    query
        .push(" order by m.started_at desc,m.id desc limit ")
        .push_bind(i64::try_from(AGGREGATE_ROW_LIMIT + 1).map_err(|_| IdentityError::Unavailable)?)
        .push(") select ");
    let grouping = match timezone {
        Some(_) if filter.hourly => {
            query.push("date_trunc('hour',m.started_at,'UTC') as bucket_start,");
            " group by bucket_start order by bucket_start"
        }
        Some(timezone) => {
            query
                .push("(m.started_at at time zone ")
                .push_bind(timezone.name())
                .push("::text)::date as local_date,");
            " group by local_date order by local_date"
        }
        None => "",
    };
    query.push("case when count(m.cached_input_tokens)=count(*) and count(m.input_tokens)=count(*)
        then round(10000 * sum(m.cached_input_tokens) / nullif(sum(m.input_tokens),0))::bigint end as cache_hit_bps,
        round(avg(m.latency_ms))::bigint as avg_latency_ms,count(*) as requests,
        count(*) filter(where m.outcome='succeeded') as succeeded,
        count(*) filter(where m.outcome='failed') as failed,
        count(*) filter(where m.outcome='cancelled') as cancelled,
        count(*) filter(where m.outcome='incomplete') as incomplete,
        count(*) filter(where m.outcome='running') as running,
        count(*) filter(where m.input_tokens is not null or m.output_tokens is not null or m.total_tokens is not null) as usage_reported_requests,
        sum(m.input_tokens)::text as input_tokens,sum(m.output_tokens)::text as output_tokens,
        sum(m.cached_input_tokens)::text as cached_input_tokens,sum(m.cache_write_input_tokens)::text as cache_write_input_tokens,
        sum(m.reasoning_output_tokens)::text as reasoning_output_tokens,sum(m.total_tokens)::text as total_tokens,
        count(*) filter(where b.state='settled') as settled_requests,
        (sum(b.settled_usd) filter(where b.state='settled'))::text as retail_charge_usd
        from bounded m").push(RETAIL_JOIN).push(grouping);
    query.build().fetch_all(&mut **tx).await.map_err(db_error)
}

#[cfg(test)]
mod tests {
    #[test]
    fn customer_overview_excludes_prewarm_and_sums_reported_tokens_with_nulls() {
        let overview = include_str!("overview.sql");
        assert!(overview.contains("m.provider_kind is distinct from 'openai' or m.request_kind is distinct from 'prewarm'"));
        for column in ["total_tokens", "input_tokens", "output_tokens", "cached_input_tokens"] {
            assert!(overview.contains(&format!("coalesce(sum(m.{column}), 0)")));
        }
        assert!(!overview.contains("count(m.cached_input_tokens) = count(m.id)"));
    }
}
