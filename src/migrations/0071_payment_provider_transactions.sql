alter table payment_orders drop constraint payment_orders_trade_no_key;
create unique index payment_orders_provider_trade on payment_orders
    ((coalesce(provider_config->>'method','alipay')), seller_id, trade_no) where trade_no is not null;
