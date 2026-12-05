alter table runtime_settings drop constraint runtime_settings_retention_ck;
alter table runtime_settings add constraint runtime_settings_retention_ck check (
    usage_retention_days between 1 and 365
    and ops_event_retention_days > 0
    and audit_retention_days > 0
);
