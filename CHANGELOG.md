# Changelog

All notable changes are documented here. Versions follow Semantic Versioning.

## [Unreleased]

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
