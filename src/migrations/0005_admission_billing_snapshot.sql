CREATE TABLE IF NOT EXISTS commerce_admission_bindings (
    request_id text PRIMARY KEY,
    client_api_key_id text NOT NULL,
    billing_mode text NOT NULL,
    subscription_id uuid REFERENCES commerce_subscriptions(id) ON DELETE RESTRICT,
    subscription_generation bigint,
    subscription_periods jsonb,
    admitted_at timestamp with time zone NOT NULL DEFAULT now(),
    CONSTRAINT commerce_admission_bindings_mode_ck CHECK (billing_mode = ANY (ARRAY['wallet'::text, 'subscription'::text])),
    CONSTRAINT commerce_admission_bindings_ck CHECK (
        (billing_mode = 'wallet' AND subscription_id IS NULL) OR
        (billing_mode = 'subscription' AND subscription_id IS NOT NULL)
    )
);

CREATE INDEX IF NOT EXISTS commerce_admission_bindings_key_idx
    ON commerce_admission_bindings (client_api_key_id);

DROP FUNCTION IF EXISTS commerce_execution_admit(text);

CREATE FUNCTION commerce_execution_admit(model_key text, req_id text) RETURNS boolean
LANGUAGE plpgsql AS $$
DECLARE
    k client_api_keys;
    s commerce_subscriptions;
    available numeric;
BEGIN
    SELECT * INTO k FROM client_api_keys WHERE id = model_key;
    IF NOT FOUND OR k.user_id IS NULL THEN RETURN true; END IF;
    IF k.billing_mode = 'subscription' THEN
        SELECT * INTO s FROM commerce_subscriptions
        WHERE id = k.subscription_id AND tenant_id = k.tenant_id AND user_id = k.user_id
          AND NOT revoked AND starts_at <= now() AND ends_at > now()
        FOR UPDATE;
        IF NOT FOUND THEN RETURN false; END IF;
        IF NOT commerce_subscription_available(s, 0.0000000001) THEN RETURN false; END IF;
        IF req_id IS NOT NULL THEN
            INSERT INTO commerce_admission_bindings (
                request_id, client_api_key_id, billing_mode,
                subscription_id, subscription_generation, subscription_periods
            ) VALUES (
                req_id, k.id, 'subscription',
                s.id, s.quota_generation, commerce_periods(s, now())
            )
            ON CONFLICT (request_id) DO NOTHING;
        END IF;
        RETURN true;
    END IF;
    PERFORM commerce_settle_execution(k.tenant_id);
    IF EXISTS (SELECT 1 FROM commerce_execution_charges WHERE tenant_id = k.tenant_id AND state = 'pending') THEN
        RETURN false;
    END IF;
    SELECT balance_usd - held_usd INTO available FROM identity_tenant_wallets WHERE tenant_id = k.tenant_id;
    IF NOT coalesce(available > 0, false) THEN RETURN false; END IF;
    IF req_id IS NOT NULL THEN
        INSERT INTO commerce_admission_bindings (
            request_id, client_api_key_id, billing_mode,
            subscription_id, subscription_generation, subscription_periods
        ) VALUES (
            req_id, k.id, 'wallet', NULL, NULL, NULL
        )
        ON CONFLICT (request_id) DO NOTHING;
    END IF;
    RETURN true;
END $$;

CREATE OR REPLACE FUNCTION commerce_record_execution() RETURNS trigger
LANGUAGE plpgsql AS $$
DECLARE
    k client_api_keys;
    b commerce_admission_bindings;
    has_binding boolean := false;
    s commerce_subscriptions;
    eff_mode text;
    eff_sub_id uuid;
    eff_gen bigint;
    eff_periods jsonb;
    charge_id uuid;
BEGIN
    DELETE FROM commerce_admission_bindings WHERE request_id = new.request_id RETURNING * INTO b;
    has_binding := FOUND;
    IF new.amount_usd = 0 THEN RETURN new; END IF;
    SELECT * INTO k FROM client_api_keys WHERE id = new.client_api_key_id;
    IF NOT FOUND OR k.user_id IS NULL THEN RETURN new; END IF;
    IF has_binding THEN
        eff_mode := b.billing_mode;
        eff_sub_id := b.subscription_id;
        eff_gen := b.subscription_generation;
        eff_periods := b.subscription_periods;
    ELSE
        eff_mode := k.billing_mode;
        eff_sub_id := k.subscription_id;
        eff_gen := NULL;
        eff_periods := NULL;
    END IF;
    PERFORM 1 FROM identity_tenant_wallets WHERE tenant_id = k.tenant_id FOR UPDATE;
    INSERT INTO commerce_execution_charges (request_id, key_id, tenant_id, user_id, amount_usd, completed_at, state)
    VALUES (new.request_id, k.id, k.tenant_id, k.user_id, new.amount_usd, new.completed_at, 'pending')
    ON CONFLICT (request_id) DO NOTHING RETURNING id INTO charge_id;
    IF charge_id IS NULL THEN RETURN new; END IF;
    IF eff_mode = 'subscription' THEN
        SELECT * INTO STRICT s FROM commerce_subscriptions
        WHERE id = eff_sub_id AND tenant_id = k.tenant_id AND user_id = k.user_id FOR UPDATE;
        UPDATE commerce_execution_charges
        SET state = 'subscription',
            subscription_id = s.id,
            subscription_generation = coalesce(eff_gen, s.quota_generation),
            subscription_periods = coalesce(eff_periods, commerce_periods(s, new.completed_at))
        WHERE id = charge_id;
    ELSE
        PERFORM commerce_settle_execution(k.tenant_id);
    END IF;
    RETURN new;
END $$;
