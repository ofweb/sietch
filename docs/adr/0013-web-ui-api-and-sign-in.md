# 0013: The web UI's API, sign-in and live updates

- Status: accepted
- Date: 2026-12-07

## Context

M10 gives the family a web UI. It's served by the daemon, which already
answers the CLI over a unix socket whose file permissions are the auth. A
TCP port on `127.0.0.1` has no such protection:
- every user on the computer can connect to it;
- any website the person visits can send it requests from their browser;
- a website can also reach it by DNS rebinding: a name of its own that
  resolves to `127.0.0.1`.

Opening another computer's UI through Tailscale identity (see DESIGN.md,
"Access and auth") comes later. What's needed now is a UI on the computer
itself that only its own user can open, without passwords.

The UI must do nothing the CLI can't do (one protocol, CLI parity), and it
must stay current while backups run on this and other computers.

## Decision

1. **One request route.** `POST /api/request` takes the same `Envelope` as
   the unix socket and answers with the final `Reply` as JSON:
   - 200 when the request succeeds;
   - 422 with the `Failure` when it's refused;
   - 401 when the browser isn't signed in.

   There are no per-resource routes, so the UI has no API of its own.
   Requests that only the UI needs (`inbox`, `plans add`, `ui_link`) are
   protocol requests with CLI commands too.
2. **Signing in is a one-time link.**
   - `sietch ui` asks the daemon over the unix socket for a link and opens
     the browser on it, so only someone who may use the socket can sign in.
   - The link carries a random code that works once and for five minutes.
     Codes are kept in memory only.
   - `GET /login?code=` sets the cookie `sietch_session` (HttpOnly,
     SameSite=Strict, one year) and redirects to the app.
   - The cookie's value is derived from the device key (HKDF, `web ui
     session v1`). It survives restarts and needs no session table.
3. **Host and Origin are checked.**
   - Every request must name this server in `Host`: `127.0.0.1`,
     `localhost` or `[::1]` with its port. That stops DNS rebinding.
   - `/api/request` and `/api/events` also need an `Origin` of the same
     server. That stops other websites, on top of SameSite.
   - The app's static files need no sign-in. Any other path gets
     `index.html`, so the app's own routes work on reload.
4. **Live updates say what changed.**
   - `GET /api/events` is a WebSocket of `Change` values: `status`,
     `queue`, `devices`, `destinations`, `config`, and `progress`, which
     carries the job's progress.
   - Every socket gets every change; there are no topics to subscribe to.
     The changes are few and small.
   - The core sends them after requests that change something, when the
     config is reloaded, when jobs start, progress or finish, and when a
     records pass publishes or applies records or changes the problems it
     reports.
   - A socket that falls behind (a 256-change buffer) gets `lagged`, and the
     browser re-fetches everything. The browser also re-fetches status,
     devices and the inbox every minute, so "2 hours ago" stays true.
5. **Port 7457** on `127.0.0.1`, or any free port when it's taken.
   `SIETCH_UI_LISTEN` sets the address, for tests and for anyone who wants
   another one. The daemon logs the address, and `sietch ui` gets it in the
   link.
6. **The app is embedded.**
   - `sietch-web` embeds `web/dist` at build time. Its `build.rs` runs
     `pnpm install --frozen-lockfile && pnpm build` when `dist` is missing.
   - `SIETCH_SKIP_WEB=1`, or no pnpm, embeds a page saying the UI wasn't
     built, so Rust-only builds (the macOS and Windows CI jobs) don't need
     Node.
7. **Types are generated.**
   - The protocol's types derive `ts_rs::TS` behind a `ts` feature of the
     pure crates.
   - `web/src/api.generated.ts` is compared with them by a test.
     `SIETCH_UPDATE_GENERATED=1` rewrites it.
   - Numbers are `number`: no byte count, timestamp or id comes near 2^53.
8. **Tested in a browser.** Playwright drives the built binary in light,
   dark and phone-sized Chromium:
   - the world has three computers sharing a destination, a fake clock and
     slowed reads;
   - it checks every page, the queue's controls, pairing through the UI,
     first-run setup, and the loading, unreachable, refused and signed-out
     states;
   - the screenshots are kept as CI artifacts.

## Consequences

- Nothing in the browser holds a secret but the cookie, and it can't be
  read by scripts. Anyone who can read `device.key` can make the cookie, but
  they can already do everything as this device.
- Signing every browser out means a new device key. That's acceptable on a
  computer with one person, and it's revisited with Tailscale access.
- Another computer's UI isn't reachable yet; the Host check refuses it on
  purpose. Tailscale identity will add a second way in, not replace this
  one.
- Building the binary from a fresh checkout needs Node 22 and pnpm, unless
  `SIETCH_SKIP_WEB=1`. The gate runs the browser tests, so CI installs
  Node, pnpm and Chromium.
- Because the changes have no topics, a page re-fetches some queries it
  doesn't show. If that costs too much, topics can be added to the socket
  without changing the protocol.
