ALTER TABLE client_api_keys
    DROP CONSTRAINT client_api_keys_billing_mode_ck,
    DROP CONSTRAINT client_api_keys_billing_ck,
    ADD CONSTRAINT client_api_keys_billing_ck CHECK (
        (billing_mode = 'wallet' AND subscription_id IS NULL) OR
        (billing_mode = 'subscription' AND subscription_id IS NOT NULL) OR
        (billing_mode = 'unconfirmed' AND subscription_id IS NULL AND NOT enabled)
    );

-- Only suspend active legacy keys which have never been edited since per-key billing shipped.
WITH suspended AS (
    UPDATE client_api_keys k
    SET enabled = false, billing_mode = 'unconfirmed', revision = revision + 1,
        authority_generation = authority_generation + 1, updated_at = now()
    FROM _sqlx_migrations m
    WHERE m.version = 4 AND m.success AND k.created_at < m.installed_on AND k.updated_at < m.installed_on
      AND k.enabled AND k.revoked_at IS NULL AND (k.expires_at IS NULL OR k.expires_at > now())
      AND k.billing_mode = 'wallet'
      AND EXISTS (SELECT 1 FROM commerce_subscriptions s
                  WHERE s.tenant_id = k.tenant_id AND s.user_id = k.user_id
                    AND NOT s.revoked AND s.starts_at <= now() AND s.ends_at > now())
    RETURNING k.id
)
UPDATE runtime_settings SET config_revision = config_revision + 1, updated_at = now()
WHERE id = 1 AND EXISTS (SELECT 1 FROM suspended);

ALTER TABLE commerce_admission_bindings
    ADD COLUMN held_usd numeric(20,10) NOT NULL DEFAULT 0 CHECK (held_usd >= 0);
CREATE INDEX commerce_plan_holds ON commerce_admission_bindings (subscription_id, subscription_generation)
    WHERE subscription_id IS NOT NULL;
CREATE INDEX commerce_last_plan_charge ON commerce_execution_charges (subscription_id, key_id, completed_at DESC)
    WHERE subscription_id IS NOT NULL;

-- NULL means all three periods are unlimited. A settling request can consume its own hold.
CREATE FUNCTION commerce_plan_remaining(s commerce_subscriptions, generation bigint, periods jsonb, settling text)
RETURNS numeric LANGUAGE plpgsql STABLE AS $$
DECLARE
    p text;
    remaining numeric;
    spent numeric;
BEGIN
    FOREACH p IN ARRAY ARRAY['daily','weekly','monthly'] LOOP
        IF (s.plan->'unlimited'->>p)::boolean THEN CONTINUE; END IF;
        SELECT coalesce(sum(amount_usd), 0) INTO spent FROM commerce_execution_charges
        WHERE subscription_id = s.id AND subscription_generation = generation
          AND subscription_periods->>p = periods->>p;
        SELECT spent + coalesce(sum(held_usd), 0) INTO spent FROM commerce_admission_bindings
        WHERE subscription_id = s.id AND subscription_generation = generation
          AND subscription_periods->>p = periods->>p AND request_id IS DISTINCT FROM settling;
        SELECT spent + coalesce(sum(held_usd), 0) + coalesce(sum(settled_usd) FILTER (
            WHERE subscription_generation = generation AND subscription_periods->>p = periods->>p), 0)
        INTO spent FROM billing_reservations WHERE subscription_id = s.id;
        remaining := least(remaining, (s.plan->>(p || 'Cents'))::numeric / 100 - spent);
    END LOOP;
    RETURN remaining;
END $$;

CREATE OR REPLACE FUNCTION commerce_subscription_available(s commerce_subscriptions, amount numeric)
RETURNS boolean LANGUAGE sql STABLE AS $$
    SELECT coalesce(commerce_plan_remaining(s, s.quota_generation, commerce_periods(s, now()), NULL) >= amount, true)
$$;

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
            RETURN EXISTS (SELECT 1 FROM commerce_admission_bindings WHERE request_id = req_id AND client_api_key_id = k.id);
        END IF;
    END IF;
    IF k.billing_mode = 'subscription' THEN
        SELECT * INTO s FROM commerce_subscriptions
        WHERE id = k.subscription_id AND tenant_id = k.tenant_id AND user_id = k.user_id
          AND NOT revoked AND starts_at <= now() AND ends_at > now() FOR UPDATE;
        IF NOT FOUND THEN RETURN false; END IF;
        periods := commerce_periods(s, now());
        -- Estimate from the last settled charge for this key and plan, with a one-cent floor.
        SELECT greatest(0.01, 2 * (SELECT amount_usd FROM commerce_execution_charges
            WHERE subscription_id = s.id AND key_id = k.id ORDER BY completed_at DESC LIMIT 1)) INTO hold;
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

-- Cap before INSERT so the key budget, settlement ledger and usage view agree.
-- The existing AFTER INSERT trigger consumes the binding, including on zero-cost cancellation.
CREATE FUNCTION commerce_cap_plan_charge() RETURNS trigger LANGUAGE plpgsql AS $$
DECLARE
    b commerce_admission_bindings;
    s commerce_subscriptions;
    available numeric;
BEGIN
    SELECT * INTO b FROM commerce_admission_bindings WHERE request_id = NEW.request_id;
    IF FOUND AND b.client_api_key_id <> NEW.client_api_key_id THEN
        RAISE EXCEPTION 'billing admission key mismatch';
    END IF;
    IF NEW.amount_usd = 0 OR b.billing_mode = 'wallet' THEN RETURN NEW; END IF;
    IF b.subscription_id IS NULL THEN
        SELECT subscription_id INTO b.subscription_id FROM client_api_keys WHERE id = NEW.client_api_key_id;
        IF b.subscription_id IS NULL THEN RETURN NEW; END IF;
    END IF;
    SELECT * INTO STRICT s FROM commerce_subscriptions WHERE id = b.subscription_id FOR UPDATE;
    available := commerce_plan_remaining(s, coalesce(b.subscription_generation, s.quota_generation),
        coalesce(b.subscription_periods, commerce_periods(s, NEW.completed_at)), NEW.request_id);
    IF available IS NOT NULL THEN
        NEW.amount_usd := least(NEW.amount_usd, greatest(0, available));
        -- AFTER triggers run at the end of the statement. Protect this allocation from sibling rows.
        UPDATE commerce_admission_bindings SET held_usd = NEW.amount_usd
        WHERE request_id = NEW.request_id AND held_usd <> NEW.amount_usd;
    END IF;
    RETURN NEW;
END $$;
CREATE TRIGGER client_budget_cap_plan BEFORE INSERT ON client_api_key_charge_events
    FOR EACH ROW EXECUTE FUNCTION commerce_cap_plan_charge();
