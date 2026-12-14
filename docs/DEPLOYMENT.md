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

## SSH from Windows

`scripts/ovload_ssh.py` requires Python, `paramiko`, and `pywin32`. It verifies the
host key against `~/.ssh/known_hosts` and can reuse an SSH password saved in
Windows Credential Manager. Run `--save-password` once in a local terminal to
verify and save it. Later `--script` runs use the saved credential without a prompt.

```powershell
py scripts/ovload_ssh.py --save-password
py scripts/ovload_ssh.py --script C:\path\to\check-gateway.sh
```

Add `--proxy system` to use the workstation's HTTP CONNECT proxy for SSH. That
setting does not control network access from the remote build host.

## Build host network access

If the build host has a SOCKS5 proxy, test access from the host and from the
build container separately. A proxy bound to a host interface might be reachable
from `--network host` but not from Docker's default bridge. On the build host:

```sh
proxy='socks5h://<host-address>:<port>'
docker run --rm --network host rust:1.99.1-bookworm \
  curl --proxy "$proxy" --noproxy '' --max-time 10 --fail --silent \
  https://index.crates.io/config.json
docker run --rm --network host rust:1.99.1-bookworm \
  git -c "http.proxy=$proxy" ls-remote https://github.com/transact-rs/sqlx.git HEAD
```

Keep this network setting and proxy scoped to the temporary build container.

## Key Environment Variables (`deploy.env`)

- `OVLOAD_IMAGE`: gateway container image tag.
- `OVLOAD_IMAGE_REGISTRY`: registry host for online Docker updates (default `ghcr.io`).
- `OVLOAD_PUBLIC_ORIGIN`: external browser HTTPS origin.
- `OVLOAD_CONFIG_DIRECTORY`: host directory holding `config.yaml` and secret files (`0400`).
- `CPR_GEMINI_OAUTH_CLIENT_ID` / `CPR_GEMINI_OAUTH_CLIENT_SECRET`: Google OAuth client credentials.
