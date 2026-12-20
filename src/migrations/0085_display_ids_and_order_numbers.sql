alter table identity_users add column if not exists display_id bigserial unique not null;
alter table commerce_subscriptions add column if not exists display_id bigserial unique not null;

create sequence if not exists order_display_id_seq;

alter table payment_orders
    add column display_id bigint not null default nextval('order_display_id_seq'),
    add column order_number text;
alter table commerce_purchases
    add column display_id bigint not null default nextval('order_display_id_seq'),
    add column order_number text;

create function commerce_order_number(created_at timestamptz, display_id bigint)
returns text language sql stable strict as $$
    select 'ORD' || to_char(created_at at time zone 'UTC', 'YYYYMMDDHH24MISS')
        || lpad(display_id::text, greatest(4, length(display_id::text)), '0');
$$;

update payment_orders
set order_number = commerce_order_number(created_at, display_id)
where order_number is null;

-- Backfill identifiers without changing existing billing evidence.
alter table commerce_purchases disable trigger commerce_purchases_immutable;
update commerce_purchases
set order_number = commerce_order_number(created_at, display_id)
where order_number is null;
alter table commerce_purchases enable trigger commerce_purchases_immutable;

alter table payment_orders alter column order_number set not null;
alter table commerce_purchases alter column order_number set not null;
create unique index payment_orders_display_id_key on payment_orders (display_id);
create unique index payment_orders_order_number_key on payment_orders (order_number);
create unique index commerce_purchases_display_id_key on commerce_purchases (display_id);
create unique index commerce_purchases_order_number_key on commerce_purchases (order_number);

create function fill_commerce_order_number() returns trigger language plpgsql as $$
begin
    if new.order_number is null then
        new.order_number := commerce_order_number(coalesce(new.created_at, clock_timestamp()), new.display_id);
    end if;
    return new;
end;
$$;

create trigger payment_orders_fill_number before insert on payment_orders
    for each row execute function fill_commerce_order_number();
create trigger commerce_purchases_fill_number before insert on commerce_purchases
    for each row execute function fill_commerce_order_number();
