# ADR 0032: Dedicated Native Gemini Provider for Antigravity

- **Status**: Accepted, amended December 5, 2026
- **Date**: 2026-11-25
- **Supersedes**: `ProviderAdapter::Gemini` and `src/crates/providers/http/src/runtime/native/antigravity_error.rs` inside `provider-http`
- **Related**: ADR 0007, ADR 0008, ADR 0011, ADR 0027, ADR 0028

## Context

`provider-http` previously hosted an incomplete `ProviderAdapter::Gemini` branch. The dedicated Gemini provider owns account-scoped credentials, model discovery, inference, streaming, quota handling and usage observations for Antigravity. The previous Gemini CLI channel values are accepted when reading historical credentials.

## Decision

1. **Dedicated First-Class Crate (`provider-gemini`)**: Created `src/crates/providers/gemini` (`provider-gemini`) depending exclusively on `ovload-core`, `ovload-protocol`, and `ovload-admin`. Removed `src/crates/providers/http/src/runtime/native/antigravity_error.rs` and stripped `ProviderAdapter::Gemini` from `provider-http` while leaving `OpenAiApi`, `Claude`, and `XaiApi` intact.
2. **Gateway HTTP/2 transport**. `GatewayHttp2Transport` uses the standard `h2` client handshake and native certificate roots. Its connection pool is keyed by account, proxy, channel and origin. Direct connections resolve and pin a public IP before opening TLS. Upstream authorization and deployment-specific settings follow the [account guide](../GEMINI_ACCOUNT_CATALOG.zh-CN.md).
3. **Cold `ProviderStream` & Model-Group Cooldowns**: Extended `ProviderCooldownScope` with `ModelGroup(String)` and added `ThoughtSignatureStorePort` backed by `RedisThoughtSignatureRepository` (7200s TTL + 400 eviction). `provider-gemini` dispatches one bound account lease per cold stream and hands 429 cross-account rotation back to `AttemptCoordinator`.
4. **Pure Protocol Layer & `/v1beta` Ingress**: Added `ovload-protocol::gemini` (zero workspace deps, 8 MiB bounded SSE decoder, directional converters, honest `StreamTerminalUsage::Unknown`) and `ovload-api::gemini` (`/v1beta/models/{model}:{generateContent|streamGenerateContent}`).
5. **Account maintenance and observations**. Migration `0070_gemini_dual_channel_and_credits.sql` stores account metadata. The provider registers scheduled workers for OAuth refresh and account catalog discovery. The shared management profile reads Google UserInfo and displays the observed account plan. Catalog HTTP 401 can trigger a same-account OAuth refresh; HTTP 403 records access denial and withdraws that account's published catalog.

## Validation Boundary

Run on the isolated remote Linux server (`root@47.96.235.250:18422` per `AGENTS.md`):
- `(cd src/migrations && sha256sum --check --strict .frozen-sha256)`
- `cargo test --locked -p ovload-gateway --test main architecture::`
- `cargo clippy --locked --workspace --all-targets -- -D warnings`
- `cargo test --locked -p ovload-protocol -p ovload-core -p ovload-store -p provider-gemini -p ovload-api`
