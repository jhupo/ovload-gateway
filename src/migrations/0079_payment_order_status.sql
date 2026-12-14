create function payment_order_effective_status(status text, expires_at timestamptz)
returns text
language sql stable strict parallel safe
as $$
  select case
    when status = 'pending' and expires_at <= current_timestamp then 'expired'
    else status
  end
$$;
