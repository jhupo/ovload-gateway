# Ovload Gateway

Multi-provider AI API gateway built with **Rust** (`src/`) and **React + TypeScript + Vite** (`web/`).

## Highlights

- **Multi-Provider Support**: OpenAI (Codex OAuth & API Key), Claude (OAuth & API Key), Gemini (Antigravity OAuth & API Key), and xAI (OAuth & API Key).
- **Resilient Routing & Failover**: Smart weighted scheduling, account cooldown/rotation, custom `retryable_http_statuses` (`400`–`599`), and bidirectional same-vendor `OAuth <=> API Key` failover before downstream commit.
- **Native Passthrough & Protocol Conversion**: Same-protocol thin passthrough for API Key relays with side-channel metering, plus cross-protocol translation across OpenAI Responses / Chat Completions, Claude Messages, and Gemini `generateContent`.
- **Operations & Governance**: Multi-tenant API keys, balance & subscription metering, usage logs, content audit policies, S3-compatible scheduled backups, public legal pages (`/legal/<slug>`), and built-in Docker online updates with proxy & mirror registry support.

## Quick Start (Docker Compose)

Production deployments use `deploy/compose.yml` with an isolated host private directory created by `scripts/initialize_docker.py`.

```bash
# 1. Generate private config.yaml, 32-byte credential key, and DB/Redis secrets (run as root on Linux)
python3 scripts/initialize_docker.py \
  --directory /opt/ovload-gateway/private \
  --public-origin https://gateway.example.com \
  --owner-login admin

# 2. Create your environment file outside the repository
cp deploy/.env.example /opt/ovload-gateway/deploy.env
# Edit /opt/ovload-gateway/deploy.env:
#   OVLOAD_IMAGE=ghcr.io/jhupo/ovload-gateway:latest
#   OVLOAD_PUBLIC_ORIGIN=https://gateway.example.com
#   OVLOAD_CONFIG_DIRECTORY=/opt/ovload-gateway/private

# 3. Start all services (gateway, updater, postgres, redis)
docker compose --project-name ovload-gateway \
  --env-file /opt/ovload-gateway/deploy.env \
  -f deploy/compose.yml up -d

# 4. Bootstrap the initial admin owner account
OVLOAD_CONFIG_DIRECTORY=/opt/ovload-gateway/private \
docker compose --project-name ovload-gateway \
  --env-file /opt/ovload-gateway/deploy.env \
  -f deploy/compose.yml run --rm gateway \
  identity bootstrap-owner admin --password-file /app/deploy/owner-password
```

Verify health:

```bash
curl -i http://127.0.0.1:51771/healthz   # HTTP 204
```

See [docs/DEPLOYMENT.md](docs/DEPLOYMENT.md) for the full list of deployed containers, volumes, private files, proxy/mirror settings, and reverse proxy setup.

## Documentation

- Docker deployment & operations: [docs/DEPLOYMENT.md](docs/DEPLOYMENT.md)
- Database migrations & backup/restore: [docs/DATABASE.md](docs/DATABASE.md)
- Outbound client identity: [docs/OUTBOUND_IDENTITY.md](docs/OUTBOUND_IDENTITY.md)
- Changelog: [CHANGELOG.md](CHANGELOG.md)
- Security policy: [SECURITY.md](SECURITY.md)

## License

This repository and its container distribution are licensed under **LGPL-3.0-only** ([LICENSE](LICENSE), [COPYING](COPYING), [THIRD_PARTY_NOTICES.md](THIRD_PARTY_NOTICES.md)). Individual Rust workspace crates under `src/` carry `Apache-2.0` metadata ([src/LICENSE-APACHE](src/LICENSE-APACHE)).
