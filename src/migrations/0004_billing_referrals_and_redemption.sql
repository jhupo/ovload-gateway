ALTER TABLE client_api_keys
    ADD COLUMN IF NOT EXISTS billing_mode text NOT NULL DEFAULT 'wallet',
    ADD COLUMN IF NOT EXISTS subscription_id uuid REFERENCES commerce_subscriptions(id) ON DELETE RESTRICT;

ALTER TABLE client_api_keys
    DROP CONSTRAINT IF EXISTS client_api_keys_billing_mode_ck,
    DROP CONSTRAINT IF EXISTS client_api_keys_billing_ck;
ALTER TABLE client_api_keys
    ADD CONSTRAINT client_api_keys_billing_mode_ck CHECK (billing_mode = ANY (ARRAY['wallet'::text, 'subscription'::text])),
    ADD CONSTRAINT client_api_keys_billing_ck CHECK (
        (billing_mode = 'wallet' AND subscription_id IS NULL) OR
        (billing_mode = 'subscription' AND subscription_id IS NOT NULL)
    );

CREATE OR REPLACE FUNCTION commerce_execution_admit(model_key text) RETURNS boolean
LANGUAGE plpgsql AS $$
DECLARE
    k client_api_keys;
    s commerce_subscriptions;
    available numeric;
BEGIN
    SELECT * INTO k FROM client_api_keys WHERE id = model_key;
    IF k.user_id IS NULL THEN RETURN true; END IF;
    IF k.billing_mode = 'subscription' THEN
        SELECT * INTO s FROM commerce_subscriptions
        WHERE id = k.subscription_id AND tenant_id = k.tenant_id AND user_id = k.user_id
          AND NOT revoked AND starts_at <= now() AND ends_at > now();
        IF NOT FOUND THEN RETURN false; END IF;
        RETURN commerce_subscription_available(s, 0.0000000001);
    END IF;
    PERFORM commerce_settle_execution(k.tenant_id);
    IF EXISTS (SELECT 1 FROM commerce_execution_charges WHERE tenant_id = k.tenant_id AND state = 'pending') THEN
        RETURN false;
    END IF;
    SELECT balance_usd - held_usd INTO available FROM identity_tenant_wallets WHERE tenant_id = k.tenant_id;
    RETURN coalesce(available > 0, false);
END $$;

CREATE OR REPLACE FUNCTION commerce_record_execution() RETURNS trigger
LANGUAGE plpgsql AS $$
DECLARE
    k client_api_keys;
    s commerce_subscriptions;
    charge_id uuid;
BEGIN
    IF new.amount_usd = 0 THEN RETURN new; END IF;
    SELECT * INTO k FROM client_api_keys WHERE id = new.client_api_key_id;
    IF k.user_id IS NULL THEN RETURN new; END IF;
    PERFORM 1 FROM identity_tenant_wallets WHERE tenant_id = k.tenant_id FOR UPDATE;
    INSERT INTO commerce_execution_charges (request_id, key_id, tenant_id, user_id, amount_usd, completed_at, state)
    VALUES (new.request_id, k.id, k.tenant_id, k.user_id, new.amount_usd, new.completed_at, 'pending')
    ON CONFLICT (request_id) DO NOTHING RETURNING id INTO charge_id;
    IF charge_id IS NULL THEN RETURN new; END IF;
    IF k.billing_mode = 'subscription' THEN
        SELECT * INTO STRICT s FROM commerce_subscriptions
        WHERE id = k.subscription_id AND tenant_id = k.tenant_id AND user_id = k.user_id FOR UPDATE;
        UPDATE commerce_execution_charges
        SET state = 'subscription', subscription_id = s.id, subscription_generation = s.quota_generation,
            subscription_periods = commerce_periods(s, new.completed_at)
        WHERE id = charge_id;
    ELSE
        PERFORM commerce_settle_execution(k.tenant_id);
    END IF;
    RETURN new;
END $$;

DROP FUNCTION IF EXISTS commerce_select_subscription(uuid, uuid, numeric);

CREATE OR REPLACE FUNCTION generate_referral_code_6() RETURNS text
LANGUAGE sql VOLATILE AS $$
    SELECT string_agg(substr('ABCDEFGHJKLMNPQRSTUVWXYZ23456789', 1 + floor(random() * 32)::int, 1), '' ORDER BY position)
    FROM generate_series(1, 6) AS positions(position);
$$;

CREATE OR REPLACE FUNCTION create_referral_account() RETURNS trigger
LANGUAGE plpgsql AS $$
BEGIN
    LOOP
        INSERT INTO referral_accounts (user_id, code) VALUES (new.id, generate_referral_code_6())
        ON CONFLICT (code) DO NOTHING;
        EXIT WHEN FOUND;
    END LOOP;
    RETURN new;
END $$;

DO $$
DECLARE
    r record;
BEGIN
    FOR r IN SELECT user_id FROM referral_accounts WHERE code !~ '^[ABCDEFGHJKLMNPQRSTUVWXYZ23456789]{6}$' LOOP
        LOOP
            BEGIN
                UPDATE referral_accounts SET code = generate_referral_code_6() WHERE user_id = r.user_id;
                EXIT;
            EXCEPTION WHEN unique_violation THEN
                NULL;
            END;
        END LOOP;
    END LOOP;
END $$;

UPDATE application_settings
SET "values" = ("values" - 'simulation') || '{"enabled": false, "wechatEnabled": false}'::jsonb
WHERE kind = 'payment' AND coalesce(("values"->>'simulation')::boolean, false);
UPDATE application_settings
SET "values" = "values" - 'simulation'
WHERE kind = 'payment' AND "values" ? 'simulation';

UPDATE commerce_codes SET disabled = true
WHERE kind NOT IN ('balance', 'subscription') AND NOT disabled;

ALTER TABLE commerce_codes DROP CONSTRAINT IF EXISTS commerce_codes_kind_check;
-- Preserve codes referenced by immutable redemption history.
ALTER TABLE commerce_codes ADD CONSTRAINT commerce_codes_kind_check
    CHECK (kind = ANY (ARRAY['balance'::text, 'subscription'::text])) NOT VALID;
DO $$
BEGIN
    IF NOT EXISTS (SELECT 1 FROM commerce_codes WHERE kind NOT IN ('balance', 'subscription')) THEN
        ALTER TABLE commerce_codes VALIDATE CONSTRAINT commerce_codes_kind_check;
    END IF;
END $$;
