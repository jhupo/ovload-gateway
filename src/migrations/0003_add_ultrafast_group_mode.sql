ALTER TABLE account_groups DROP CONSTRAINT IF EXISTS account_groups_fast_mode_check;
ALTER TABLE account_groups ADD CONSTRAINT account_groups_fast_mode_check
    CHECK (fast_mode = ANY (ARRAY['default'::text, 'enabled'::text, 'ultrafast'::text, 'disabled'::text]));
