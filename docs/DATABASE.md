# Database & Recovery

PostgreSQL migrations in `src/migrations/` run automatically on `ovload-gateway serve` startup and are frozen by SHA-256 in `src/migrations/.frozen-sha256` (enforced by `tests/tooling/test_migrations_contract.py`).

## Backup & Restore

- Preserve the 32-byte provider credential key in `OVLOAD_CONFIG_DIRECTORY` alongside every PostgreSQL `pg_dump` backup; encrypted upstream credentials cannot be decrypted without it.
- Restore into an empty PostgreSQL 17 database before starting `gateway` against the restored instance.
