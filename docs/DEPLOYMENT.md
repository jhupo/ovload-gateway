# Docker Deployment

Compose runs `gateway` (`serve`, `/healthz` HTTP `204`), `updater` (`docker-updater` sidecar), `postgres`, and `redis`.

## Initialize & Run

```sh
python3 scripts/initialize_docker.py \
  --directory /opt/ovload-gateway/private \
  --public-origin https://gateway.example.com \
  --owner-login admin

cp deploy/.env.example /opt/ovload-gateway/deploy.env
docker compose --project-name ovload-gateway --env-file /opt/ovload-gateway/deploy.env -f deploy/compose.yml up -d
```

## Key Environment Variables (`deploy.env`)

- `OVLOAD_IMAGE`: gateway container image tag.
- `OVLOAD_IMAGE_REGISTRY`: registry host for online Docker updates (default `ghcr.io`).
- `OVLOAD_PUBLIC_ORIGIN`: external browser HTTPS origin.
- `OVLOAD_CONFIG_DIRECTORY`: host directory holding `config.yaml` and secret files (`0400`).
- `CPR_GEMINI_OAUTH_CLIENT_ID` / `CPR_GEMINI_OAUTH_CLIENT_SECRET`: Google OAuth client credentials.
