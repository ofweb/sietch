# ADR-0013: Web UI API, sign-in and live updates

Status: Accepted

## Context

The daemon serves a local web UI on `127.0.0.1` without passwords. Unlike a Unix socket protected by filesystem permissions, a local TCP port can be probed by other local users, cross-origin browser requests, or DNS rebinding. Meanwhile, the UI must maintain strict CLI parity over one protocol and stay live while jobs run.

## Decision

1. **Single request endpoint (`POST /api/request`):** accepts the same `sietch-proto` `Envelope` as the Unix socket and returns the `Reply` as JSON (`200` success, `422` `Failure`, `401` signed out). No separate UI-only resource APIs exist; every request has a CLI command enforced by tests.
2. **One-time sign-in link:** `sietch ui` requests a 5-minute, single-use, memory-only code over the Unix socket and opens `GET /login?code=`. That sets an `HttpOnly`, `SameSite=Strict`, 1-year `sietch_session` cookie derived via HKDF (`"web ui session v1"`) from `device.key`, surviving daemon restarts with no session table.
3. **Host and Origin enforcement:** every request must carry a local `Host` (`127.0.0.1`, `localhost`, or `[::1]` with the server port) to stop DNS rebinding; `/api/request` and `/api/events` also require matching `Origin`. Static assets need no auth, and unknown paths fall back to `index.html`.
4. **Broadcast WebSocket (`GET /api/events`):** streams compact `Change` notifications (`status`, `queue`, `devices`, `destinations`, `config`, `progress`, or `lagged` after a 256-message buffer overflow) to all connected tabs without topic subscriptions.
5. **Port and embedding:** binds `127.0.0.1:7457` (or a free port if taken; overridable via `SIETCH_UI_LISTEN`). `sietch-web` embeds `web/dist` into the binary (`SIETCH_SKIP_WEB=1` skips Node builds for Rust-only CI).
6. **Generated TypeScript types and real-browser tests:** protocol types generate `web/src/api.generated.ts` via `ts_rs` (verified in CI), and Playwright tests drive the real binary across light, dark, and phone viewports.

## Rationale

Reusing the daemon protocol guarantees CLI parity and eliminates API drift, while socket-issued one-time links plus Host/Origin checks secure the local HTTP interface without passwords or session storage.

## Scope

Applies to `sietch-daemon` HTTP/WS routes, `sietch-web`, `web/`, and `sietch ui`.

## Consequences

- Browser scripts never read the session cookie; anyone who can read `device.key` already controls the device's signing key and repositories.
- Remote UI access over Tailscale identity remains future work ([B-0007](../../backlog.md#b-0007-tailscale-live-link-between-online-devices)).

## Related records

- [ADR-0009: The daemon owns the queue](0009-the-daemon-and-its-workers.md)
- [ADR-0014: Browsing runs, comparing, downloading and restoring in place](0014-getting-things-back.md)
- [ADR-0015: Rules in the browser and config history](0015-rules-in-the-browser.md)
