# Project Workflow

- Run all Cargo builds/tests, frontend builds/installs, and Docker builds on `root@47.96.235.250:18422`, never on this workstation. Local static inspection, Python `tests/tooling` checks, and Git operations are allowed.
- Never place SSH credentials, application secrets, or private keys in tracked files, CLI arguments, logs, or images; verify host keys via `~/.ssh/known_hosts`.
- On the remote host, work inside an isolated Ovload directory/Compose project and preserve unrelated containers, images, and volumes.
- Report the deployed revision, test outcome, and access URL, or state explicitly when deployment was not performed.
