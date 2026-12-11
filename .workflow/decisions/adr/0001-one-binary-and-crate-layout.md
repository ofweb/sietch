# ADR-0001: One binary and three-layer crate layout

Status: Accepted

## Context

Sietch needs a CLI, a long-running background daemon, an embedded web UI with in-browser WASM rule previews, and later a storage gateway and WASM plugin host. Splitting into multiple binaries complicates deployment and invites protocol drift, while mixing I/O into business logic blocks WebAssembly compilation and slows tests.

## Decision

1. **Ship one binary (`sietch`)** covering the CLI, the daemon (`sietch daemon`), worker subprocesses, and later the storage gateway, with the built web UI embedded inside it.
2. **Organize the Cargo workspace into three layers:**
   - **Pure crates** (`sietch-types`, `sietch-config`, `sietch-rules`, `sietch-sched`, `sietch-proto`, `sietch-catalog`, `sietch-wasm`, later `sietch-plugin`): zero I/O or OS/process dependencies, unit-tested without mocks, and verified to compile for `wasm32-unknown-unknown` in CI.
   - **Shell crates** (`sietch-walk`, `sietch-repo`, `sietch-secrets`, `sietch-store`, `sietch-os`, later `sietch-plugin-host`): perform I/O around pure crates, isolating platform-specific code to `sietch-os`.
   - **Wiring crates** (`sietch-cli`, `sietch-daemon`, `sietch-web`): assemble the binary, daemon core, API, and embedded frontend.
3. **Workspace-wide safety and error conventions:** enforce `unsafe_code = "deny"` (with documented `#[expect]` only on WASM FFI exports), use `thiserror` in libraries, and use `er` in the binary for contextual error trees while printing concise human-readable `error:` / `caused by:` messages.

## Rationale

Functional core / imperative shell lets `sietch-rules` compile directly to WebAssembly for browser previews without duplicating logic in TypeScript, keeps core tests fast and deterministic, and keeps distribution to a single binary.

## Scope

Applies to the entire Cargo workspace and CI gate checks.

## Consequences

- Every new dependency in a pure crate must build for `wasm32-unknown-unknown`.
- All `rustic_core` usage stays confined to `sietch-repo` ([ADR-0005](0005-storage-through-rustic.md)).

## Related records

- [ADR-0005: Storage through rustic_core](0005-storage-through-rustic.md)
- [ADR-0015: Rules in the browser and config history](0015-rules-in-the-browser.md)
