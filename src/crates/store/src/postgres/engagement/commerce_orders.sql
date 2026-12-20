select coalesce(jsonb_agg(v order by created desc),'[]') from (
 select o.created_at created,jsonb_build_object('id',o.id,'displayId',o.display_id,'number',o.order_number,'user',u.display_name,'email',u.email,
 'type',case when o.plan_snapshot is null then 'balance' else 'plan' end,'plan',coalesce(o.plan_snapshot->>'name',''),'credited',round(o.credit_usd*100)::bigint,'paid',round((o.amount_cny+o.fee_cny)*100)::bigint,
 'fee',round(o.fee_cny*100)::bigint,'currency','CNY','method',coalesce(o.provider_config->>'method','alipay'),'status',payment_order_effective_status(o.status,o.expires_at),
 'created',o.created_at,'settled',o.paid_at) || case when o.subscription_id is null then '{}'::jsonb else jsonb_build_object('subscriptionId',o.subscription_id,'subscriptionDisplayId',s.display_id) end v
 from payment_orders o join identity_users u on u.id=o.user_id left join commerce_subscriptions s on s.id=o.subscription_id
 where ($1::uuid is null or o.user_id=$1) and ($2::uuid[] is null or o.id=any($2))
 union all
 select p.created_at,jsonb_build_object('id',p.id,'displayId',p.display_id,'number',p.order_number,'user',u.display_name,'email',u.email,
 'type','plan','plan',s.plan->>'name','credited',0,'paid',round(p.amount_usd*100)::bigint,
 'fee',0,'subscriptionId',s.id,'subscriptionDisplayId',s.display_id,'currency','USD','method','wallet','status','paid','created',p.created_at,'settled',p.created_at)
 from commerce_purchases p join identity_users u on u.id=p.user_id join commerce_subscriptions s on s.id=p.subscription_id
 where ($1::uuid is null or p.user_id=$1) and ($2::uuid[] is null or p.id=any($2))
) orders
