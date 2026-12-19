with funding as materialized (
    select exists (
        select 1 from commerce_subscriptions s
        where s.tenant_id = $1 and s.user_id = $2 and not s.revoked
          and s.starts_at <= now() and s.ends_at > now()
          and commerce_subscription_available(s, 0.0000000001)
    ) as has_subscription
), owned as (
    select k.id, k.tenant_id, k.user_id, k.account_group_id, k.name, k.label, k.key_prefix, k.encrypted_secret,
           k.enabled, k.max_concurrency, k.requests_per_minute, k.expires_at,
           k.revoked_at, k.revision, k.created_at, k.updated_at, k.supersedes_key_id,
           g.name as group_name, g.platform as group_platform, g.retail_multiplier_bps,
           funding.has_subscription,
           case when not k.enabled then 'disabled'
                when k.expires_at <= now() then 'expired' else 'active' end as key_status
    from client_api_keys k
    left join account_groups g on g.id = k.account_group_id
    cross join funding
    where k.tenant_id = $1 and k.user_id = $2 and k.revoked_at is null
      and ($3 = '' or strpos(lower(concat_ws(' ', k.name, k.key_prefix)), lower($3)) > 0)
      and (cardinality($5::text[]) = 0 or k.account_group_id = any($5))
      and ($11::boolean is null or funding.has_subscription = $11)
), filtered as (
    select * from owned where cardinality($4::text[]) = 0 or key_status = any($4)
), bounds as (
    select count(*) as total,
           least($9::bigint, greatest(1, (count(*) + $8::bigint - 1) / $8)) as page
    from filtered
), sort_values as (
    select *, case $6::text when 'name' then lower(name) when 'status' then key_status end as text_sort,
           case $6 when 'concurrency' then max_concurrency end as number_sort,
           case $6 when 'expires_at' then expires_at when 'created_at' then created_at end as date_sort
    from filtered
), visible as materialized (
    select *, row_number() over key_order as position
    from sort_values
    window key_order as (order by
        case when not $7::boolean then text_sort end asc,
        case when $7 then text_sort end desc,
        case when not $7 then number_sort end asc,
        case when $7 then number_sort end desc,
        case when not $7 then date_sort end asc nulls last,
        case when $7 then date_sort end desc nulls last,
        id)
    order by position
    limit $8 offset (select (page - 1) * $8 from bounds)
), charges as (
    select m.client_api_key_ref as key_id, sum(b.settled_usd) as lifetime,
           sum(b.settled_usd) filter (
               where (m.started_at at time zone $10::text)::date = (now() at time zone $10)::date
           ) as today
    from visible k
    join model_requests m on m.client_api_key_ref = k.id and m.tenant_id = $1 and m.user_id = $2
    join commerce_request_settlements b on b.operation_id = m.id and b.tenant_id = m.tenant_id
         and b.user_id = m.user_id and b.model_key_id = m.client_api_key_ref
    where m.owns_client_admission and m.started_at <= now() and b.state = 'settled'
    group by m.client_api_key_ref
)
select bounds.total, bounds.page, k.*, coalesce(charges.today, 0)::text as today_usd,
       coalesce(charges.lifetime, 0)::text as lifetime_usd
from bounds left join visible k on true
left join charges on charges.key_id = k.id
order by k.position
