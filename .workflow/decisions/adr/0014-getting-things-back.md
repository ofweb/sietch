# ADR-0014: Browsing runs, comparing, downloading and restoring in place

Status: Accepted

## Context

Users need to browse any device's files as any past run saw them (even while that device is offline), compare two runs, download files or folders in the browser without staging archives on disk, and restore files in place safely.

## Decision

1. **Runs as the unit of time:** `sietch runs` lists a device's runs newest first; `sietch ls --run N` queries `shared.db` alone for versions matching `since_run <= N < until_run` for that run's plan. Run numbers are unique per device across plans.
2. **Comparing two runs of one plan:** `sietch compare <path> --from A --to B` runs a pure diff in `sietch-catalog`, classifying files below `path` as added, removed, or changed whenever their version identity (`since_run`) differs. Cross-plan comparisons are refused.
3. **Streaming `dump`:** `sietch dump <snapshot> <path> -o <file>` streams a single file or a zip/tar folder archive directly from `rustic_core::read_file_at` (using zip data descriptors so nothing buffers whole in memory or stages on disk). CLI writes atomically via `.<name>.sietch-partial`. Dump runs interactively in the daemon (not queued) because only the daemon holds secrets and read keys.
4. **Browser downloads (`GET /api/download`):** streams dump output through a bounded 256 KiB chunk channel for backpressure. Because plain links omit `Origin`, the route checks `Sec-Fetch-Site` (`same-origin` or `none`) alongside `Host` and the session cookie.
5. **Explicit in-place restore:** `sietch restore --in-place` restores to `/` with `overwrite`, requires explicit paths (never overwriting the whole system), prompts on a terminal or requires `--yes`, and shows a confirmation warning in the UI. Non-overwrite restores still refuse non-empty target folders.

## Rationale

Catalog-backed browsing and comparison work instantly offline, streaming downloads avoid disk staging and memory spikes, and explicit path/confirmation guards prevent destructive in-place restores.

## Scope

Applies to `sietch-catalog`, `sietch-daemon`, `/api/download`, CLI (`runs`, `compare`, `dump`, `ls --run`, `restore --in-place`), and the web UI Files page.

## Consequences

- Files rewritten with identical bytes get a new `since_run` and appear as changed in `compare`.
- Streaming downloads occupy a daemon thread while active.

## Related records

- [ADR-0011: Devices, pairing and read keys](0011-devices-and-read-keys.md)
- [ADR-0013: Web UI API, sign-in and live updates](0013-web-ui-api-and-sign-in.md)
