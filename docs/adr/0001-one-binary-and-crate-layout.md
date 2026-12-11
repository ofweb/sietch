# 0001: One binary and three-layer crate layout

- Status: accepted
- Date: 2026-12-04

## Context

sietch needs a CLI, a long-running systemd daemon, a web UI (with an in-browser
rule preview powered by WASM), and later a storage gateway and WASM plugin host.
Splitting the project into separate binaries complicates deployment and invites
protocol drift between the CLI and daemon. Mixing I/O into business logic also
prevents compiling the rule engine to WebAssembly and slows down tests.

## Decision

1. **Ship one binary (`sietch`)** covering the CLI (`sietch <cmd>`), the daemon
   (`sietch daemon`), and later the storage gateway (`sietch daemon --gateway`),
   with the built web UI embedded inside it.
2. **Organise the Cargo workspace into three layers:**
   - **Pure crates** (`sietch-types`, `sietch-config`, `sietch-rules`, and later
     `sietch-sched`, `sietch-restic`, `sietch-proto`, `sietch-plugin`): no I/O,
     no OS or process dependencies, unit-tested without mocks, and built for
     `wasm32-unknown-unknown` in the gate script.
   - **Shell crates** (later: `sietch-walk`, `sietch-store`, `sietch-runner`,
     `sietch-secrets`, `sietch-os`, `sietch-plugin-host`): perform I/O around
     the pure crates, with platform-specific code isolated to `sietch-os`.
   - **Wiring crates** (`sietch-cli`, and later `sietch-daemon`, `sietch-web`):
     assemble the binary, daemon core, API, and embedded frontend.
3. **Enforce workspace-wide safety and error conventions:** `unsafe_code = "deny"`,
   `thiserror` in libraries, and `exn` in the binary.

## Consequences

- `sietch-rules` can compile directly to WebAssembly for instant browser
  previews without duplicating logic in TypeScript.
- Core logic stays fast to test and easy to reason about via functional core /
  imperative shell and Sans-I/O boundaries.
- Adding a new dependency to a pure crate requires verifying it builds cleanly
  for `wasm32-unknown-unknown`.

## Amendment (2026-12-05)

[ADR 0005](0005-storage-through-rustic.md) replaces `sietch-restic` (pure) and
`sietch-runner` (shell) with one shell crate, `sietch-repo`, that owns
`rustic_core`. The layering is unchanged.

## Amendment (2026-12-10)

The binary uses [`er`](https://github.com/Viterkim/er) instead of `exn`. Both
keep a tree of causes under a typed top error; `er` adds context with one
short call (`.er(..)`) and records where each error was made, which is what
`exn` was there for. Libraries keep `thiserror`. The CLI still prints only
the messages (`error:` and `caused by:` lines), not `er`'s report with source
locations, because people running sietch read them.
