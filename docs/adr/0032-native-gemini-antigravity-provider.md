# ADR 0032: Dedicated Native Gemini Provider with Dual-Channel Antigravity/GeminiCLI Runtime

- **Status**: Accepted and Implemented (remote Linux build/test verification pending SSH host keys)
- **Date**: 2026-11-25
- **Supersedes**: `ProviderAdapter::Gemini` and `src/crates/providers/http/src/runtime/native/antigravity_error.rs` inside `provider-http`
- **Related**: ADR 0007, ADR 0008, ADR 0011, ADR 0027, ADR 0028

## Context

`provider-http` previously hosted an incomplete `ProviderAdapter::Gemini` branch alongside `OpenAiApi`, `Claude`, and `XaiApi`. Production operation of Google Cloud Code Private API (`v1internal`) across Antigravity IDE and Gemini CLI channels requires per-account TLS/HTTP2 fingerprinting (`aws-lc-rs` `X25519MLKEM768` + Chromium `h2` SETTINGS), dual-channel credential routing with `loadCodeAssist`/`onboardUser` project activation, model-group-scoped distributed rate-limit cooldowns, three-tier distributed `thoughtSignature` recovery, orphaned tool-turn healing, recursive JSON Schema sanitization, native `/v1beta/models/*` ingress, and supervised zero-PII Unleash + Protobuf telemetry.

## Decision

1. **Dedicated First-Class Crate (`provider-gemini`)**: Created `src/crates/providers/gemini` (`provider-gemini`) depending exclusively on `ovload-core`, `ovload-protocol`, and `ovload-admin`. Removed `src/crates/providers/http/src/runtime/native/antigravity_error.rs` and stripped `ProviderAdapter::Gemini` from `provider-http` while leaving `OpenAiApi`, `Claude`, and `XaiApi` intact.
2. **In-Process Rust TLS/H2 Fingerprint Transport**: Implemented `HyperH2AntigravityTransport` using the workspace-locked `tokio-rustls` (`=0.26.4`, `aws_lc_rs`, `prefer-post-quantum`) and `h2` (`=0.4.20`), keyed by `(ProviderAccountId, ProxyDigest, GeminiChannelKind, EndpointOrigin)` with public-IP DNS SSRF verification.
3. **Cold `ProviderStream` & Model-Group Cooldowns**: Extended `ProviderCooldownScope` with `ModelGroup(String)` and added `ThoughtSignatureStorePort` backed by `RedisThoughtSignatureRepository` (7200s TTL + 400 eviction). `provider-gemini` dispatches one bound account lease per cold stream and hands 429 cross-account rotation back to `AttemptCoordinator`.
4. **Pure Protocol Layer & `/v1beta` Ingress**: Added `ovload-protocol::gemini` (zero workspace deps, 8 MiB bounded SSE decoder, directional converters, honest `StreamTerminalUsage::Unknown`) and `ovload-api::gemini` (`/v1beta/models/{model}:{generateContent|streamGenerateContent}`).
5. **Migration `0070` & Supervised Workers**: Added `src/migrations/0070_gemini_dual_channel_and_credits.sql` (registered in `.frozen-sha256`) and registered `provider-gemini` telemetry/Unleash daemons through `ProviderBundle::take_worker_contributions()`.

## Validation Boundary

Run on the isolated remote Linux server (`root@47.96.235.250:18422` per `AGENTS.md`):
- `(cd src/migrations && sha256sum --check --strict .frozen-sha256)`
- `cargo test --locked -p ovload-gateway --test main architecture::`
- `cargo clippy --locked --workspace --all-targets -- -D warnings`
- `cargo test --locked -p ovload-protocol -p ovload-core -p ovload-store -p provider-gemini -p provider-http -p ovload-api`
