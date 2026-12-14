# Outbound Client Identity

The gateway presents each upstream provider as the matching **open-source CLI**. The identity is fixed in code,
not configurable at runtime. Gateway Settings → 出站信息 is a read-only view of what is actually sent.

## Pinned identities

| Provider | Client | Pinned version | Where it is pinned |
| --- | --- | --- | --- |
| OpenAI | `codex_cli_rs` (open-source Codex CLI) | `0.174.0` (verified 2026-12-08 against npm `latest`) | `PINNED_CLI_VERSION` / `PINNED_CLI_VERIFIED_AT` in `src/crates/providers/openai/src/transport/profile/cli_release.rs` |
| Claude | `claude-cli` | `2.1.318` | `DEFAULT_CLAUDE_CLI_VERSION` in `src/crates/providers/claude/src/profile.rs` |
| xAI | `grok-shell` | `1.0.104` | default `XaiWireProfile` in `src/crates/providers/xai/src/transport/profile.rs` |
| Gemini | Antigravity CLI | `1.5.21` | `DEFAULT_AGY_CLI_VERSION` in `src/crates/providers/gemini/src/profile.rs` |

There is no Desktop identity. The closed-source Codex Desktop attestation header (`x-oai-attestation`) cannot be
reproduced by a gateway, so it is stripped from downstream requests and never forged.

## Latest-version observation

Background workers poll the official npm packages (`@openai/codex`, `@anthropic-ai/claude-code`,
`@xai-official/grok`) and the GitHub releases of `google-antigravity/antigravity-cli`. The result is **display only**: it is shown next to the
pinned version in Gateway Settings so you can see when an update is available. It never changes the version,
`User-Agent`, or headers that are actually sent.

## Codex request headers (aligned with `openai/codex` tag `rust-v0.174.0`)

- Codex Responses requests use `originator`, `user-agent`, `version`, `authorization`, `x-client-request-id`,
  `x-codex-exclude`, and `x-codex-exclude-stream-fields`. OAuth also uses `chatgpt-account-id`.
- `session-id`, `thread-id`, `x-codex-window-id`, `x-codex-turn-metadata`, and `x-codex-beta-features`
  depend on the downstream client and request context. `x-codex-turn-state` is scoped to the current
  turn and upstream account; an ordinary new turn does not reuse the preceding turn's state.
- HTTP SSE: `accept: text/event-stream`, `content-encoding: zstd`, account-scoped `x-codex-installation-id`.
- WebSocket handshake: `OpenAI-Beta: responses_websockets=2026-02-06`, `x-codex-routing-hint`,
  and a `permessage-deflate` offer. A reused socket does not send another handshake for every turn.
- Native Codex can send a `generate:false` prewarm frame and then send inference on the same socket.
  Turn-specific `client_metadata` travels in each `response.create` frame. Count prewarm separately
  from inference when comparing traces.
- WebSocket fast-path budget before falling back to HTTP SSE: 2 seconds.

## Upgrading a pinned version

Do not bump a version only because a newer one exists. A new `User-Agent` with an old request shape is a mismatch.

1. Check the new release: `npm view @openai/codex dist-tags` (use the `latest` tag, not `alpha`).
2. Diff the request construction in the matching upstream source against `src/crates/providers/openai/src/transport/headers.rs`.
   For Codex `rust-v0.174.0` the relevant files are `codex-rs/login/src/auth/default_client.rs` (`originator`, `User-Agent`),
   `codex-rs/model-provider-info/src/lib.rs` (`version`), `codex-rs/core/src/client.rs` (`x-codex-exclude`,
   `x-codex-exclude-stream-fields`, WebSocket handshake and frame construction),
   `codex-rs/core/src/responses_metadata.rs` (turn metadata and its header projection), and
   `codex-rs/codex-api/src/requests/headers.rs` (`session-id`, `thread-id`).
3. Update the headers first if they changed, then change the pinned constant and its verified date.
4. Run the provider tests on the build host and deploy as usual (see `AGENTS.md`).
