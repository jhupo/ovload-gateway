# Changelog

All notable changes are documented here. Versions follow Semantic Versioning.

## [Unreleased]

## [0.1.5]

### Added
- Native dual-architecture Linux release pipeline (`linux/amd64` and `linux/arm64`) publishing multi-arch GHCR Docker manifests (`ghcr.io/jhupo/ovload-gateway:v<VERSION>` / `:latest`), dual-arch `.tar.gz` release archives, SHA-256 `checksums.txt`, and formatted installation/documentation notes on every GitHub Release.

### Fixed
- Made baseline migration [src/migrations/0001_initial.sql](src/migrations/0001_initial.sql) fully schema-agnostic by removing `pg_dump` `search_path` resets and hardcoded `public.` qualifiers so fresh installations and isolated PostgreSQL schema tests migrate cleanly.
- Updated 18 Rust dependencies in `Cargo.lock` to patch RustSec advisories and yanked crates, added `apt-get upgrade` in `deploy/Dockerfile` for Debian security patches, fixed `cargo fmt` and `ovload-protocol` Clippy errors, and verified historical test fixtures in `.gitleaksignore`.

## [0.1.4]

### Added
- Standalone Linux `amd64` release tarball (`ovload-gateway-v<VERSION>-linux-amd64.tar.gz`) and SHA-256 `checksums.txt` automatically packaged and attached to every GitHub Release alongside the signed GHCR Docker image.
- Aligned built-in security audit rules to the 9 canonical Qwen3Guard risk categories (`violent`, `non_violent_illegal_acts`, `sexual_content_or_sexual_acts`, `pii`, `suicide_and_self_harm`, `unethical_acts`, `politically_sensitive_topics`, `copyright_violation`, `jailbreak`) with full Chinese/English localization.

### Changed
- Removed the `updater` Docker sidecar container and `/var/run/docker.sock` mount to align with the hardened 3-container Compose stack (`gateway`, `postgres`, `redis`).
- Updated the admin System Update dialog in Docker mode to display version status, Release Notes, and a one-click copyable `docker compose pull && docker compose up -d` upgrade command (keeping self-update actions for binary deployments only).

## [0.1.3]

### Added
- Bidirectional same-vendor `OAuth <=> API Key` failover across all providers (`openai <=> openai_api`, `xai <=> xai_api`, plus mixed OAuth/API-Key rotation for `claude` and `gemini`) with configurable `retryable_http_statuses` (`400`–`599`).
- Same-protocol API Key thin passthrough for OpenAI/xAI (`responses` & `chat_completions`), Claude (`/v1/messages`), and Gemini (`:generateContent` & `:streamGenerateContent`) with side-channel metering and terminal delivery barriers.
- Configurable Docker online update proxy and endpoints: `OVLOAD_UPDATE_PROXY` (HTTP/HTTPS/SOCKS5/SOCKS5H, scoped strictly to `system_update`), `OVLOAD_UPDATE_REPOSITORY`, `OVLOAD_GITHUB_API_BASE`, and `OVLOAD_IMAGE_REGISTRY`.
- Gemini API Key upstream accounts, referral records under the user sidebar, and standalone public legal pages at `/legal/<slug>`.
- Outbound client identity documentation: [docs/OUTBOUND_IDENTITY.md](docs/OUTBOUND_IDENTITY.md).

### Changed
- Squashed historical PostgreSQL migrations into a single baseline [src/migrations/0001_initial.sql](src/migrations/0001_initial.sql) with synchronized `.frozen-sha256` contract.
- Outbound identity is pinned to each provider's open-source CLI (`codex_cli_rs`, `claude-cli`, `grok-shell`, Antigravity CLI); latest-version polling is display-only.
- Streamlined admin settings UI: unified top-right save controls, merged registration/login into General Settings, simplified Legal Settings to direct bilingual Markdown documents without draft versioning, inline audit detection settings, and cleaned default URL query parameters.
- Release workflow now extracts the versioned section from `CHANGELOG.md` into GitHub Release notes automatically.

### Fixed
- Hardened API Key relay forwarding across all 4 providers: replay-safe `401`/`403`/`429` failover, unified `base_url` normalization, bounded error envelopes with `Retry-After` handling, strict Claude `count_tokens` validation, and cross-protocol converter edge cases.
- Failed streaming requests no longer display a red `200` status in usage logs; revoked API keys are removed from active key lists; OpenAI OAuth re-authorization no longer fails on settings lock.
- Removed unused frontend exports/files (`knip`) and obsolete historical refactor documentation.

## [0.1.2]

### Added
- Configurable GHCR mirror registry support (`OVLOAD_IMAGE_REGISTRY` / `CPR_DOCKER_IMAGE_REGISTRY`, defaulting to `ghcr.io`) for fast Docker online upgrades across regions.

### Changed
- Redesigned Channel Status cards: removed permanent detail row and white focus ring, hid request count from tooltips, improved Light Mode contrast, and added floating hover tooltips.
- Redesigned System Update dialog with version comparison hero card, structured Release Notes panel, visual upgrade progress stepper, and clean action footer.

## [0.1.1]

### Added
- GHCR Docker release pipeline (`ghcr.io/jhupo/ovload-gateway`) and host-side `ovload-docker-updater` systemd service with automatic `/healthz` verification and rollback.
- Admin header System Update dialog with live SSE progress, Release Notes, one-click upgrade, rollback, and restart controls.
- Gemini native image generation (`POST /v1/images/generations`), OAuth profile auto-refresh & avatar proxy, and unified gateway usage heatmap backfill.

### Changed
- Unified model pricing to 4 canonical platforms (`openai`, `claude`, `gemini`, `xai`) with single base `standard` pricing (tier multipliers managed on account groups).
- Consolidated Gateway Settings into 3 clean sections (`基础设置`, `客户端配置`, `模型定价`) and expanded usage retention limit up to 365 days (`0074_usage_retention_limit.sql`).
- Restored channel status card 3-column alignment and capsule hover micro-animations.

## [0.1.0]

### Added
- Initial Rust gateway and Vue welcome screen.
- Provider capability contracts and architecture standards.
- CI, security checks, tagged release packaging, and test infrastructure.

This section prepares the first release; it does not mean a release has been published.
