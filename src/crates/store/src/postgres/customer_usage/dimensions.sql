 left join client_api_keys k on k.id=m.client_api_key_ref and k.tenant_id=m.tenant_id and k.user_id=m.user_id
 left join account_groups g on g.id=k.account_group_id
 left join billing_reservations r on r.operation_id=m.id and r.tenant_id=m.tenant_id and r.user_id=m.user_id and r.model_key_id=m.client_api_key_ref
 left join commerce_execution_charges e on r.operation_id is null and e.request_id=m.id and e.tenant_id=m.tenant_id and e.user_id=m.user_id and e.key_id=m.client_api_key_ref
 left join lateral (select coalesce(
   case when count(distinct c.unit)>1 then 'mixed' else min(c.unit) end,
   case when e.request_id is not null and (coalesce(m.total_tokens,0)>0 or m.cost_amount is not null) then 'per_1m_tokens' end) as billing_unit
   from billing_usage_components c where c.operation_id=r.operation_id and c.tenant_id=r.tenant_id and c.quantity>0) units on true
 cross join lateral (select case when r.operation_id is not null then case when r.subscription_id is null then 'wallet' else 'subscription' end
   when e.state in ('wallet','subscription') then e.state end as funding) payment

