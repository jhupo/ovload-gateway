with owned as materialized (
    select distinct m.client_api_key_ref as key_id, m.requested_model_id as model,
        coalesce(k.name, m.request_observation_json #>> '{request,clientApiKeyNameSnapshot}', m.client_api_key_ref) as key_name,
        g.id as group_id, g.name as group_name
    from model_requests m
    left join client_api_keys k on k.id=m.client_api_key_ref and k.tenant_id=m.tenant_id and k.user_id=m.user_id
    left join account_groups g on g.id=k.account_group_id
    where m.owns_client_admission and m.outcome='succeeded' and m.tenant_id=$1 and m.user_id=$2 and m.started_at >= $3 and m.started_at < $4
)
select jsonb_build_object(
    'keys',coalesce((select jsonb_agg(jsonb_build_object('id',key_id,'name',key_name) order by key_name,key_id)
        from (select key_id,min(key_name) as key_name from owned group by key_id) k),'[]'),
    'models',coalesce((select jsonb_agg(distinct model order by model) from owned where model is not null),'[]'),
    'groups',coalesce((select jsonb_agg(jsonb_build_object('id',group_id,'name',group_name) order by group_name,group_id)
        from (select distinct group_id,group_name from owned where group_id is not null) g),'[]')
)
