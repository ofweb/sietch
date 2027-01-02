# ADR-0017: Held runs, alerts as records, checks and notifications

Status: Accepted

## Context

Ransomware, a broken sync, or a bad script can modify or delete most files at once; normal backups record that state and retention cleanup would eventually delete the last good snapshots. Problems must also surface across every paired device without flooding repeated notifications or requiring a central server.

## Decision

1. **Mass-change hold detection (`[safety]`):** the pure `sietch_catalog::hold` function compares changed plus removed (including unreadable) files against the plan's prior file count (`files - new + removed`; new files never trigger a hold). Runs exceeding both `share` percent (default `50`) and `files` count (default `20`; `share = 0` disables) are marked held in the same record that commits the run. A plan's first run is never held.
2. **Device-owned release:** `held_run` rows publish across all devices so every Inbox shows what changed, while only the owning device can release a run (`sietch runs release <run>` / `run_release`).
3. **Cleanup protection:** during a hold, retention applies only to snapshots the catalog places at or after the plan's earliest unreleased held run. Run numbers establish order even when timestamps coincide or the clock moves back. Cleanup preserves snapshots missing from the catalog until release.
4. **Deduplicated alerts as shared records (schema 3):** `alert` rows (`plan_failed`, `run_held`, `check_failed`) are keyed by kind and subject. Repeated failures increment `count` and update `last_at` instead of creating duplicates; recovery sets `resolved_at`, and recurrence starts fresh with a new `first_at`.
5. **Scheduled repository checks:** each destination defaults to a `weekly` check (`manual` disables) run at background priority on each device's own repositories (index and structure on schedule; `sietch dest check --read-data` verifies all packs). Failures raise `check_failed`.
6. **Cross-device desktop notifications:** each computer sends freedesktop session-bus notifications once per open alert `first_at` across all devices (`[notify] desktop = false` disables; `SIETCH_NOTIFY_LOG` redirects in tests).
7. **Dead-man's switch pings:** plans with a `ping` URL or secret reference POST on success and `<url>/fail` (with error body) on failure off-core with a 10-second timeout, never logging the URL.

## Rationale

Holding cleanup at the catalog layer catches mass file damage even on non-add-only destinations, deduplicated shared alerts keep every computer's Inbox calm and accurate without a server, and external pings detect when every computer is offline.

## Scope

Applies to `sietch-catalog`, `sietch-store` (schema 3), `sietch-daemon`, `sietch-os` notifications, CLI (`runs release`, `dest check`), and UI Inbox/Overview.

## Consequences

- Deliberate bulk reorganizations require an explicit Inbox or CLI release.
- Unreleased held runs temporarily hold extra storage until released; removing a lost device clears its alerts.

## Related records

- [ADR-0006: Shared state as SQLite session records](0006-shared-state-as-sqlite-records.md)
- [ADR-0011: Devices, pairing and read keys](0011-devices-and-read-keys.md)
