# Docker Deployment

Ovload Gateway is deployed via `deploy/compose.yml` as a hardened 3-service Docker Compose stack with no `/var/run/docker.sock` mount. TLS termination is handled by your host reverse proxy (Nginx, Caddy, Traefik, or Cloudflare Tunnel) in front of the published gateway port (`OVLOAD_BIND:OVLOAD_PORT`, default `0.0.0.0:51771`).

## What Gets Deployed

### Containers (3 services)

| Service | Image | Purpose | Network & Security |
| --- | --- | --- | --- |
| `gateway` | `${OVLOAD_IMAGE}` (`serve`) | Main Rust API gateway + embedded React web UI (`/healthz` -> HTTP `204`, listens on container port `8080`) | `edge` + `data`, non-root `10001:10001`, read-only rootfs, `cap_drop: ALL` |
| `postgres` | `${POSTGRES_IMAGE:-postgres:17.9-bookworm}` | Primary PostgreSQL database (`ovload`); migrations in `src/migrations/` run automatically on `gateway` startup | `data` (internal only) |
| `redis` | `${REDIS_IMAGE:-redis:7.4.8-bookworm}` | Cache, rate limits, sessions, and scheduling state (AOF persistence enabled) | `data` (internal only), non-root `redis`, read-only rootfs |

### Networks & Volumes

- **Networks**: `edge` (gateway ingress), `data` (`internal: true`, isolates PostgreSQL & Redis).
- **Named Volumes**:
  - `postgres-data` -> `/var/lib/postgresql/data`
  - `redis-data` -> `/data`
  - `runtime-data` -> `/app/.runtime` (logs and runtime data)

### Host Private Directory (`OVLOAD_CONFIG_DIRECTORY`, mode `0700`)

Created by `scripts/initialize_docker.py` (never commit to Git):

- `config.yaml` (`uid 10001`, `0400`): runtime gateway configuration
- `provider-credentials.key` (`uid 10001`, `0400`): 32-byte raw encryption key for upstream OAuth/API credentials (**must be backed up alongside PostgreSQL**)
- `owner-password` (`uid 10001`, `0400`): initial bootstrap admin password
- `postgres-password` (`uid 999`, `0400`): PostgreSQL secret mounted at `/run/secrets/postgres-password`
- `redis-password` (`uid 999`, `0400`): Redis secret mounted at `/run/secrets/redis-password`
- `redis.conf` (`uid 999`, `0400`): hardened Redis configuration with `appendonly yes` and `requirepass`

## Initialize & Run

```sh
# 1. Generate private files (as root on Linux)
python3 scripts/initialize_docker.py \
  --directory /opt/ovload-gateway/private \
  --public-origin https://gateway.example.com \
  --owner-login admin

# 2. Prepare deploy.env outside the repo
cp deploy/.env.example /opt/ovload-gateway/deploy.env
# Set OVLOAD_IMAGE, OVLOAD_PUBLIC_ORIGIN, and OVLOAD_CONFIG_DIRECTORY=/opt/ovload-gateway/private

# 3. Start the stack (gateway, postgres, redis)
docker compose --project-name ovload-gateway \
  --env-file /opt/ovload-gateway/deploy.env \
  -f deploy/compose.yml up -d

# 4. Bootstrap the initial admin account after postgres is healthy
OVLOAD_CONFIG_DIRECTORY=/opt/ovload-gateway/private \
docker compose --project-name ovload-gateway \
  --env-file /opt/ovload-gateway/deploy.env \
  -f deploy/compose.yml run --rm gateway \
  identity bootstrap-owner admin --password-file /app/deploy/owner-password
```

## Upgrading (Docker)

The admin UI checks GitHub Releases and displays Release Notes automatically. To upgrade a Docker deployment to the latest published image:

```sh
docker compose --project-name ovload-gateway \
  --env-file /opt/ovload-gateway/deploy.env \
  -f deploy/compose.yml pull
docker compose --project-name ovload-gateway \
  --env-file /opt/ovload-gateway/deploy.env \
  -f deploy/compose.yml up -d --remove-orphans
```

## Key Environment Variables (`deploy.env`)

- `OVLOAD_IMAGE`: gateway container image tag (default `ghcr.io/jhupo/ovload-gateway:latest`).
- `OVLOAD_UPDATE_REPOSITORY`: GitHub `<owner>/<repo>` queried for release checks (default `jhupo/ovload-gateway`).
- `OVLOAD_GITHUB_API_BASE`: GitHub API base URL for release checks (default `https://api.github.com/repos`).
- `OVLOAD_UPDATE_PROXY`: optional HTTP/HTTPS/SOCKS5/SOCKS5H proxy used **only** for release metadata checks (loopback bypassed).
- `OVLOAD_BIND` / `OVLOAD_PORT`: host bind address and port (default `0.0.0.0:51771`).
- `OVLOAD_PUBLIC_ORIGIN`: required external HTTPS origin (e.g., `https://gateway.example.com`).
- `OVLOAD_CONFIG_DIRECTORY`: host path holding `config.yaml` and `0400` secret files.
- `CPR_GEMINI_OAUTH_CLIENT_ID` / `CPR_GEMINI_OAUTH_CLIENT_SECRET`: optional Google OAuth client credentials for Gemini authorization.

## Building From Source

To build locally on a Linux Docker host with BuildKit:

```sh
DOCKER_BUILDKIT=1 docker build \
  --network host \
  -f deploy/Dockerfile \
  -t ovload-gateway:local .
```

If the build host requires a proxy for Rust/Node dependencies, pass `--build-arg http_proxy=... --build-arg https_proxy=... --build-arg NO_PROXY=localhost,127.0.0.1,::1` scoped to the build command.
