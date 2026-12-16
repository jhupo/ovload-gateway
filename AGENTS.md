# Project Workflow

- Run all Cargo builds/tests, frontend builds/installs, and Docker builds on `root@47.96.235.250:18422`, never on this workstation. Local static inspection, Python `tests/tooling` checks, and Git operations are allowed.
- Never place SSH credentials, application secrets, or private keys in tracked files, CLI arguments, logs, or images; verify host keys via `~/.ssh/known_hosts`.
- On the remote host, work inside an isolated Ovload directory/Compose project and preserve unrelated containers, images, and volumes.
- Report the deployed revision, test outcome, and access URL, or state explicitly when deployment was not performed.

## Default release workflow

For future application changes, complete the following steps in order without waiting for separate deployment confirmation unless the user requests a different scope. Documentation-only changes do not trigger deployment.

1. Edit the code on this workstation. Review the diff, stage only files for the requested change, commit locally, and push to the corresponding branch on `origin`. Record the pushed commit SHA. For GitHub operations on this workstation, use the local proxy with `git -c http.proxy=http://127.0.0.1:12334`. If local push authentication is unavailable, transfer the committed Git bundle over verified SSH and push that exact commit from the server. Verify the remote SHA and pull locally through the proxy.
2. Connect to the server using `scripts/ovload_ssh.py`. In `/opt/ovload-gateway/repo`, check the branch and working tree, then pull the pushed branch with `git pull --ff-only`. Preserve existing server changes. If needed, use an isolated clean Ovload worktree. Verify that the build checkout matches the pushed SHA.
3. Build and test that revision on the server. Prefer the server's HTTP/SOCKS5 proxy on port `12334` for dependency downloads. Use `127.0.0.1:12334` from the host or a host-networked build container. Keep proxy settings scoped to the build.
4. After successful builds and tests, deploy the verified revision directly to the production `ovload-gateway` Compose project. Preserve the existing production configuration and data. If a required build or test fails, resolve the failure before deploying.
5. Verify the running image revision, container health, and public endpoints at `https://gateway.ovload.com` (HTTP 200) and `/healthz` (HTTP 204). Report the results and any skipped checks.
