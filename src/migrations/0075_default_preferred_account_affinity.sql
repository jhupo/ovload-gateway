-- Adopt Preferred for the untouched singleton installed by the earlier migrations.
UPDATE runtime_settings
SET openai_account_affinity = 'preferred'
WHERE id = 1 AND config_revision = 1 AND openai_account_affinity = 'strict';
