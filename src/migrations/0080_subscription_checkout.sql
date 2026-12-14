-- Existing purchases remain historical wallet transactions. New subscriptions
-- are fulfilled by their provider order and carry no wallet credit.
update application_settings
set values = values || '{"subscriptionEnabled":false}'::jsonb,
    revision = revision + 1, updated_at = clock_timestamp()
where kind = 'payment' and not (values ? 'subscriptionEnabled');

alter table payment_orders
    add column plan_snapshot jsonb,
    add column subscription_id uuid unique,
    add foreign key (subscription_id, tenant_id, user_id)
        references commerce_subscriptions(id, tenant_id, user_id),
    drop constraint payment_orders_credit_usd_check,
    add constraint payment_order_product check (
        (plan_snapshot is null and credit_usd > 0 and subscription_id is null)
        or (plan_snapshot is not null and jsonb_typeof(plan_snapshot) = 'object'
            and plan_snapshot ?& array['id', 'revision', 'priceCents', 'days', 'name']
            and credit_usd = 0 and (status = 'paid') = (subscription_id is not null))
    );
