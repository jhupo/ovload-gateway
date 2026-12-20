alter table identity_sessions
    add column if not exists admin_key_hint text;
