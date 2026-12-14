create table mail_opt_outs (
    user_id uuid primary key references identity_users(id) on delete cascade,
    updated_at timestamptz not null default now()
);

create function matches_announcement_groups(uid uuid, tenant uuid, groups text[])
returns boolean language sql stable as $$
    select cardinality(groups) = 0 or exists (
        select 1 from account_groups g
        left join model_key_group_grants mg on mg.account_group_id=g.id
            and mg.user_id=uid and mg.tenant_id=tenant
        where g.id=any(groups) and g.enabled and coalesce(mg.granted,g.visibility='public')
    )
$$;

create view mail_subscribers as
    select u.id,u.tenant_id,u.display_name,u.email from identity_users u
    join identity_tenants t on t.id=u.tenant_id
    where u.status='active' and t.status='active'
      and u.email ~ '^[^[:space:]@<>]+@[^[:space:]@<>]+[.][^[:space:]@<>]+$'
      and not exists(select 1 from mail_opt_outs o where o.user_id=u.id);

alter table announcements add column sync_mail boolean not null default false;
create table mail_campaigns (
    id uuid primary key,
    created_by uuid not null references identity_management_principals(id),
    announcement_id uuid unique,
    subject text not null check (length(subject) between 1 and 160 and subject !~ '[[:cntrl:]]'),
    body text not null check (octet_length(body) between 1 and 100000),
    audience jsonb not null,
    group_ids text[] not null,
    created_at timestamptz not null default now(),
    scheduled_at timestamptz not null,
    expires_at timestamptz,
    cancelled_at timestamptz
);
create index mail_campaigns_created on mail_campaigns(created_at desc,id desc);
alter table integration_mail_outbox
    add column campaign_id uuid references mail_campaigns(id),
    add column user_id uuid references identity_users(id),
    add column skipped boolean not null default false,
    add column failure text,
    add constraint mail_recipient_ck check ((campaign_id is null) = (user_id is null)),
    add constraint mail_recipient_uq unique (campaign_id,user_id);
create index mail_outbox_due on integration_mail_outbox ((campaign_id is not null),next_attempt_at,id)
    where delivered_at is null and not skipped and attempts < 12;

create view mail_delivery_status as
 select o.id,o.campaign_id,o.email,o.attempts,o.failure,o.delivered_at,
 case when o.delivered_at is not null then 'sent'
      when o.skipped and o.failure='cancelled' then 'cancelled'
      when o.skipped then 'skipped'
      when o.lease is not null and o.next_attempt_at>now() then 'sending'
      when o.attempts>=12 then 'failed'
      when c.cancelled_at is not null or c.expires_at<=now() then 'cancelled'
      when o.attempts>0 then 'retrying' else 'pending' end as status
 from integration_mail_outbox o join mail_campaigns c on c.id=o.campaign_id;

create view mail_campaign_status as
 select c.id,c.subject,c.created_at,c.scheduled_at,c.audience->>'kind' as scope,
        n.total,n.sent,n.failed,n.skipped,
        case when n.pending>0 and c.scheduled_at>now() then 'scheduled'
             when n.pending>0 then 'sending'
             when c.cancelled_at is not null or n.cancelled>0 then 'cancelled'
             when n.failed>0 then 'failed' else 'completed' end as status
 from mail_campaigns c join lateral (
    select count(*) as total,count(*) filter(where status='sent') as sent,
           count(*) filter(where status='failed') as failed,
           count(*) filter(where status='skipped') as skipped,
           count(*) filter(where status='cancelled') as cancelled,
           count(*) filter(where status in ('sending','pending','retrying')) as pending
    from mail_delivery_status where campaign_id=c.id
 ) n on true;
