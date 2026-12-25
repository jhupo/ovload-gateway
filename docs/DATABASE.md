# Database & Recovery

PostgreSQL migrations in `src/migrations/` run automatically on `ovload-gateway serve` startup. The baseline checksum is recorded in `.frozen-sha256`; new migrations are registered in `.forward-sha256`. Both are enforced by `tests/tooling/test_migrations_contract.py`.

## Backup & Restore

- Preserve the 32-byte provider credential key in `OVLOAD_CONFIG_DIRECTORY` alongside every PostgreSQL `pg_dump` backup; encrypted upstream credentials cannot be decrypted without it.
- Restore into an empty PostgreSQL 17 database before starting `gateway` against the restored instance.
