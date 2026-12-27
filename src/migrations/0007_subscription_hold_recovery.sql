-- A request can be active before its buffered observation reaches model_requests.
ALTER TABLE commerce_admission_bindings ADD COLUMN hold_renewed_at timestamptz;

CREATE OR REPLACE FUNCTION commerce_execution_admit(model_key text, req_id text) RETURNS boolean
LANGUAGE plpgsql AS $$
DECLARE
    k client_api_keys;
    s commerce_subscriptions;
    periods jsonb;
    hold numeric := 0;
BEGIN
    SELECT * INTO k FROM client_api_keys WHERE id = model_key;
    IF NOT FOUND THEN RETURN false; END IF;
    IF k.user_id IS NULL THEN RETURN true; END IF;
    IF NOT k.enabled OR k.billing_mode = 'unconfirmed' THEN RETURN false; END IF;
    IF req_id IS NOT NULL THEN
        IF EXISTS (SELECT 1 FROM client_api_key_charge_events WHERE request_id = req_id) THEN RETURN false; END IF;
        IF EXISTS (SELECT 1 FROM commerce_admission_bindings WHERE request_id = req_id) THEN
            RETURN EXISTS (SELECT 1 FROM commerce_admission_bindings WHERE request_id = req_id AND client_api_key_id = k.id
                           AND (billing_mode = 'wallet' OR held_usd > 0));
        END IF;
    END IF;
    IF k.billing_mode = 'subscription' THEN
        SELECT * INTO s FROM commerce_subscriptions
        WHERE id = k.subscription_id AND tenant_id = k.tenant_id AND user_id = k.user_id
          AND NOT revoked AND starts_at <= now() AND ends_at > now() FOR UPDATE;
        IF NOT FOUND THEN RETURN false; END IF;
        periods := commerce_periods(s, now());
        -- A reset starts a fresh estimate, even if a previous request settles late.
        SELECT greatest(0.01, 2 * (SELECT amount_usd FROM commerce_execution_charges
            WHERE subscription_id = s.id AND key_id = k.id
              AND subscription_generation = s.quota_generation AND subscription_periods = periods
            ORDER BY completed_at DESC LIMIT 1)) INTO hold;
        IF commerce_plan_remaining(s, s.quota_generation, periods, NULL) < hold THEN RETURN false; END IF;
    ELSE
        PERFORM commerce_settle_execution(k.tenant_id);
        IF EXISTS (SELECT 1 FROM commerce_execution_charges WHERE tenant_id = k.tenant_id AND state = 'pending')
           OR NOT EXISTS (SELECT 1 FROM identity_tenant_wallets WHERE tenant_id = k.tenant_id AND balance_usd > held_usd)
        THEN RETURN false; END IF;
    END IF;
    IF req_id IS NOT NULL THEN
        INSERT INTO commerce_admission_bindings (request_id, client_api_key_id, billing_mode, subscription_id,
            subscription_generation, subscription_periods, held_usd)
        VALUES (req_id, k.id, k.billing_mode, s.id, s.quota_generation, periods, hold)
        ON CONFLICT (request_id) DO NOTHING;
        RETURN FOUND;
    END IF;
    RETURN true;
END $$;
