# Docker Deployment

The Compose application consists of one Rust gateway serving the API and frontend,
its Docker updater, PostgreSQL, and Redis. The gateway publishes its HTTP port directly on the host;
Caddy, when used for a custom domain and TLS, runs as a host service rather than a
Compose container. The gateway uses `serve`, applies SQLx migrations during store
startup, and exposes `/healthz`.
There is no separate worker or migration command.

Run builds, dependency installation, and application tests on the remote test
server as required by [the project workflow](../AGENTS.md). The commands below
run on a Linux Docker host with Docker Compose and BuildKit. Keep the source in
`/opt/ovload-gateway/source`; keep private configuration and the Compose environment
outside the source directory.

## Initial Configuration

From the source directory, initialize a new installation as root:

```sh
python3 scripts/initialize_docker.py \
  --directory /opt/ovload-gateway/private \
  --public-origin https://gateway.ovload.com \
  --owner-login admin
```

The initializer generates private `config.yaml`, a persistent 32-byte provider
credential key, PostgreSQL and Redis passwords, Redis configuration, and an
initial owner password. It refuses to replace existing private files. Preserve
the provider credential key together with database backups: encrypted provider
credentials cannot be recovered without it.

The private directory is accessible to gateway UID 10001. Gateway configuration,
key, and owner password files are owned by UID 10001 with mode `0400`; PostgreSQL
and Redis secret files are owned by UID 999 with mode `0400`. Do not put passwords
in image build arguments, database URLs, source control, or deployment logs.

Copy `deploy/.env.example` to `/opt/ovload-gateway/deploy.env` and configure:

```dotenv
OVLOAD_IMAGE=ghcr.io/jhupo/ovload-gateway:latest
OVLOAD_BIND=0.0.0.0
OVLOAD_PORT=51771
OVLOAD_PUBLIC_HOST=47.96.235.250
OVLOAD_PUBLIC_ORIGIN=https://gateway.example.com
OVLOAD_CONFIG_DIRECTORY=/opt/ovload-gateway/private
OVLOAD_CARGO_PROFILE=dev
OVLOAD_BUILD_JOBS=0
OVLOAD_RUN_BACKEND_TESTS=true
OVLOAD_REVISION=<source-commit>
OVLOAD_BUILD_TIME=<UTC-build-time>
```

Keep the infrastructure image versions from the example unless deliberately
upgrading them. Set `OVLOAD_BUILD_PROXY` only when the build needs a network proxy;
the standard proxy arguments apply to build steps and are not runtime settings.
The gateway is intentionally bound to `0.0.0.0` so Cloudflare Tunnel and other
approved ingress can reach it directly. The host firewall and any upstream NAT
must allow the selected public port.

The application reads `/app/deploy/config.yaml`, using the schema in
[`deploy/config.example.yaml`](../deploy/config.example.yaml). The generated
database and Redis URLs use Compose service names and separate password fields.
`OVLOAD_PUBLIC_ORIGIN` overrides `api.identity_public_origin` at runtime. Set it
to the exact external HTTPS origin, including a non-default port. This keeps the
canonical browser origin out of the image and lets a domain or IP change be
handled by editing `deploy.env` and recreating only the gateway container.

## Build And Bootstrap

### Gemini Authorization

The deployment supplies the existing OAuth client's credentials through
`CPR_GEMINI_OAUTH_CLIENT_ID` and `CPR_GEMINI_OAUTH_CLIENT_SECRET` in the private
Compose environment. When upgrading an installation that uses
`CPR_ANTIGRAVITY_CLIENT_ID` and `CPR_ANTIGRAVITY_CLIENT_SECRET`, move those values
to the new variable names before recreating the gateway.

Set `gemini.oauth_redirect_uri` in private configuration to the callback
registered for that client. If omitted, the application derives
`<api.identity_public_origin>/auth/callback`. The same callback is used
for generating the authorization link, validating the pasted URL, and exchanging
the authorization code. Each account addition creates fresh state and PKCE
values. Administrators open or copy the generated link, authorize with Google,
and paste the complete callback URL into the account form.

For a local deployment published at port 51771, a client registered with
`http://localhost:51771/auth/callback` can use that URL. For a hosted Web client,
register the public HTTPS callback in Google Cloud and configure the same URL
in the gateway. A loopback address always resolves on the administrator's
browser machine. The form explains how to
copy the callback URL after authorization even when the browser cannot connect
to a local listener. Verify the generated link reaches Google's sign-in screen
and check for `redirect_uri_mismatch` before considering the setup ready.

For a source build, set `OVLOAD_IMAGE` to `ovload-gateway:local` in `deploy.env`.
Validate and build from `/opt/ovload-gateway/source`:

```sh
docker compose --env-file /opt/ovload-gateway/deploy.env \
  -f deploy/compose.yml -f deploy/compose.build.yml config --quiet
docker compose --env-file /opt/ovload-gateway/deploy.env \
  -f deploy/compose.yml -f deploy/compose.build.yml build gateway
```

The image builds the frontend and Rust binary on the server. Cargo registry,
Git, and target artifacts use persistent BuildKit caches and do not become image
layers. `OVLOAD_BUILD_JOBS=0` lets Cargo use all available CPU threads; set a
positive value to cap parallelism when memory is constrained. `OVLOAD_RUN_BACKEND_TESTS=true`
runs the explicitly selected gateway `bootstrap::` regression tests before the
binary build; leave it false for routine incremental deploys after the release
test has passed.

Start the data services and gateway:

```sh
docker compose --env-file /opt/ovload-gateway/deploy.env \
  -f deploy/compose.yml up -d --wait postgres redis
docker compose --env-file /opt/ovload-gateway/deploy.env \
  -f deploy/compose.yml run --rm --no-deps gateway \
  identity bootstrap-owner admin --password-file /app/deploy/owner-password
docker compose --env-file /opt/ovload-gateway/deploy.env \
  -f deploy/compose.yml up -d --wait gateway
```

The first management administrator is a database identity created by
`identity bootstrap-owner`, not automatically created or reset by an environment
variable. Bootstrap succeeds only when no management principals exist. Changing
the legacy `admin.default_username` or `admin.default_password` configuration does
not reset an existing management account. Use the generated private
`owner-password` through a secure administrative channel for the first login.

## HTTPS And Verification

When Caddy is not used, the gateway's published port is plain HTTP and should be
placed behind Cloudflare Tunnel or another TLS-terminating ingress. For direct
local verification:

```sh
docker compose --env-file /opt/ovload-gateway/deploy.env \
  -f deploy/compose.yml ps
curl --fail http://127.0.0.1:51771/healthz
```

For host Caddy, install Caddy with the operating system package, copy
`deploy/Caddyfile` to `/etc/caddy/Caddyfile`, and run `systemctl enable --now caddy`.
The supplied file serves HTTP on port 80 and proxies to `127.0.0.1:51771`; TLS is
terminated by Cloudflare or another external ingress. Do not add Caddy back to
Compose. Cloudflare Tunnel may instead target `http://127.0.0.1:51771` directly.

Verify that the frontend loads, the owner can sign in, and authenticated
management requests succeed. Check service health and affected workflows after
each update; successful compilation alone does not verify deployment or provider
connectivity.

## Docker updates from the admin console

The release workflow publishes exact version tags to
\`ghcr.io/jhupo/ovload-gateway\` and updates \`latest\` for stable releases. Use
\`OVLOAD_IMAGE=ghcr.io/jhupo/ovload-gateway:vX.Y.Z\` to pin the initial image. The
online updater pulls public GHCR images and uses Docker Engine 25 or later.

With the initial gateway and database configuration in place, one Compose
command starts the application and its updater:

\`\`\`sh
docker compose --env-file /opt/ovload-gateway/deploy.env -f deploy/compose.yml up -d
\`\`\`

Both services use the same image from \`OVLOAD_IMAGE\`. The updater initializes
the shared runtime directory and has no published ports or database credentials.
Only the updater mounts the Docker Engine socket. The gateway runs as UID
10001 with a read-only filesystem and dropped capabilities. Set
\`OVLOAD_DOCKER_UPDATER_ENABLED=false\` to disable operations from the admin
console.

Administrators with \`security.settings.manage\` can open **System update** in
the top bar. The updater saves a local reference to the running image and
replaces the gateway while preserving its configuration and both networks. If
the replacement does not return \`204\` from \`/healthz\` within 30 seconds, the
updater restores the previous container and checks its health. Use
\`docker compose logs updater\` to inspect operations.

An online update changes the running gateway through Docker Engine. When
reconciling the deployment with Compose later, set \`OVLOAD_IMAGE\` to the exact
release you want Compose to manage. For a source build, set
\`OVLOAD_IMAGE=ovload-gateway:local\` before using the build override. Application
rollback leaves PostgreSQL, Redis, and their data in place. Verify migration
compatibility before an update.

## State And Updates

PostgreSQL, Redis, and gateway runtime data use separate persistent volumes. Keep
the private host configuration and credential key when replacing the gateway image.

Build a new image, retain the previous image tag or digest, and replace the
gateway with `docker compose ... up -d --no-deps --wait gateway`. Restarting the
single gateway can interrupt
active requests. Review schema changes and take database and credential-key
backups before an update; replacing the application image does not roll back
database migrations. See [Database](DATABASE.md).

Do not use `docker compose down -v` for an update, flush Redis, or prune unrelated
services and volumes. Only the updater receives the Docker socket. See [Releasing](RELEASING.md) for
the image publication and verification workflow.
