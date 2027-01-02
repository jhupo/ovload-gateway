ALTER TABLE provider_accounts
    ADD COLUMN client_os_persona text NOT NULL DEFAULT 'auto'
        CHECK (client_os_persona IN ('auto', 'auto:windows', 'auto:macos', 'auto:linux', 'windows', 'macos', 'linux')),
    ADD COLUMN quality_status_json jsonb;

ALTER TABLE runtime_settings
    ADD COLUMN soft_max_tenants_per_account integer NOT NULL DEFAULT 2
        CHECK (soft_max_tenants_per_account BETWEEN 0 AND 64),
    ADD COLUMN quality_probe_json jsonb NOT NULL
        DEFAULT '{"enabled":false,"intervalHours":12,"degradedAction":"deprioritize","providerModels":{}}'::jsonb;
