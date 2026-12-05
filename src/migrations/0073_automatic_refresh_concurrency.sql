alter table runtime_settings
    drop constraint runtime_settings_refresh_ck,
    alter column refresh_concurrency set default 0,
    add constraint runtime_settings_refresh_ck check (
        refresh_margin_seconds > 0
        and refresh_concurrency >= 0
        and max_concurrent_per_account >= 0
    );

-- A pristine singleton has never been configured. Keep existing operator choices.
update runtime_settings set refresh_concurrency = 0
where id = 1 and config_revision = 1 and refresh_concurrency = 2;
