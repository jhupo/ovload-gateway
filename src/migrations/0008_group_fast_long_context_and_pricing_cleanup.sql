ALTER TABLE account_groups DROP CONSTRAINT account_groups_fast_mode_check;
UPDATE account_groups SET fast_mode = 'enabled' WHERE fast_mode = 'ultrafast';
UPDATE account_groups SET fast_mode = 'default' WHERE fast_mode = 'disabled';
ALTER TABLE account_groups ADD CONSTRAINT account_groups_fast_mode_check
    CHECK (fast_mode IN ('default', 'enabled'));

ALTER TABLE account_groups ADD COLUMN long_context boolean NOT NULL DEFAULT false;
UPDATE account_groups SET pricing_json = pricing_json - 'modelPrices' WHERE pricing_json ? 'modelPrices';
ALTER TABLE account_groups ALTER COLUMN pricing_json SET DEFAULT '{"peak": null}'::jsonb;
