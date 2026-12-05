with clock as (
    select statement_timestamp() as as_of, date_trunc('day', statement_timestamp(), 'UTC') as day_start
), owned as (
    select m.id, m.started_at, m.total_tokens, m.input_tokens, m.output_tokens, m.cached_input_tokens,
           (m.request_observation_json #>> '{timings,local,latencyMs}')::numeric as latency_ms,
           case when b.state = 'settled' then b.settled_usd end as settled
    from model_requests m
    left join commerce_request_settlements b on b.operation_id = m.id and b.tenant_id = m.tenant_id
      and b.user_id = m.user_id and b.model_key_id = m.client_api_key_ref
    where m.owns_client_admission and m.tenant_id = $1 and m.user_id = $2
      and m.started_at <= (select as_of from clock)
), periods as (
    select p.name, jsonb_build_object(
        'requests', count(m.id),
        'total', case when count(m.total_tokens) = count(m.id) then coalesce(sum(m.total_tokens), 0) end,
        'input', case when count(m.input_tokens) = count(m.id) then coalesce(sum(m.input_tokens), 0) end,
        'output', case when count(m.output_tokens) = count(m.id) then coalesce(sum(m.output_tokens), 0) end,
        'cached', case when count(m.cached_input_tokens) = count(m.id) then coalesce(sum(m.cached_input_tokens), 0) end,
        'settled', coalesce(sum(m.settled), 0)::text,
        'latency_ms', avg(m.latency_ms)
    ) as metrics
    from clock cross join lateral (values
        ('lifetime', '-infinity'::timestamptz), ('today', day_start), ('minute', as_of - interval '1 minute')
    ) p(name, since)
    left join owned m on m.started_at >= p.since
    group by p.name
), keys as (
    select count(*) as total,
           count(*) filter (where enabled and revoked_at is null and (expires_at is null or expires_at > statement_timestamp())) as enabled
    from client_api_keys where tenant_id = $1 and user_id = $2
)
select jsonb_object_agg(name, metrics) || jsonb_build_object('keys', (select to_jsonb(keys) from keys))
from periods
