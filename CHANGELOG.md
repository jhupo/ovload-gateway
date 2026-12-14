# Changelog

All notable changes are documented here. Versions follow Semantic Versioning.

## [Unreleased]

### Added
- Gemini API Key upstream accounts, referral records under the user sidebar, and standalone public legal pages at `/legal/<slug>` for the configured agreement documents.
- Outbound client identity documentation: [docs/OUTBOUND_IDENTITY.md](docs/OUTBOUND_IDENTITY.md).

### Changed
- Outbound identity is now fixed to the open-source CLI of each provider (OpenAI `codex_cli_rs` `0.174.0`). The Codex Desktop identity and its appcast polling are removed.
- Latest CLI versions are still polled but only displayed; they no longer change the version or `User-Agent` that is sent.
- Gateway Settings → 出站信息 is now a read-only view with the pinned version, the official latest version, the full `User-Agent`, and key headers.
- Codex requests now send `x-codex-exclude` and `x-codex-exclude-stream-fields`, an account-scoped `x-codex-installation-id` on HTTP SSE, and `x-codex-routing-hint` only on the WebSocket handshake. The WebSocket fast-path budget is 2 seconds.
- Long upstream `Retry-After` values (over 8 seconds) no longer block the request. The account is cooled down and the request rotates to another account or candidate immediately, which prevents client SSE idle timeouts.
- Redesigned sign-in, sign-up, and password reset pages; USD amounts are rounded up to 3 decimals.

### Fixed
- Failed streaming requests no longer show a red `200` status in the usage table.
- OpenAI OAuth re-authorization no longer fails with "settings cannot be changed".
- Revoked API keys are removed from the key list instead of being hidden.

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
