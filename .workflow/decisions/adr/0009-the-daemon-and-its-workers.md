# ADR-0009: The daemon owns the queue; jobs run in worker processes

Status: Accepted

## Context

Scheduled backups, queue ordering, cancellation, and multi-hour runs need one long-running coordinator. Running backups inside the coordinator would risk crashing or leaking memory into the scheduler, while secrets resolved by the daemon must never be written to disk or exposed in command-line arguments.

## Decision

1. **Single-owner daemon core:** `sietch daemon` owns the queue, running jobs, and coordination over a local socket using newline-delimited JSON `sietch-proto` messages (request, events, final response). Only pure config/disk rule commands (`rules`, `explain`, `preview`) run without the daemon; a test enforces CLI parity for every protocol request.
2. **Isolated worker processes:** each queued job runs in a hidden `sietch worker` subprocess of the same executable. The daemon passes job input and resolved secrets over stdin (kept open), reads JSON-line progress/results from stdout, and cancels by killing the worker. Workers exit automatically if stdin closes.
3. **Off-core repository requests:** blocking repository reads (`dest ls`, `dest init`, `snapshots`) execute on worker threads so slow disks never stall the queue.
4. **Durable local queue:** `local.db` (SQLite WAL, `synchronous = FULL`) persists jobs, priorities, order, and pause state; jobs interrupted by daemon shutdown requeue at the front marked interrupted.
5. **Socket-activated service:** on Linux, `sietch.socket` and `sietch.service` (`Type=notify`, watchdog) start the daemon on demand; the daemon also binds its own socket when run directly.
6. **Environment-injected test hooks:** `SIETCH_TEST_CLOCK`, `SIETCH_TEST_CONDITIONS`, and `SIETCH_TEST_READ_LIMIT` allow deterministic end-to-end testing of schedules, catch-up, cancellation, and resume.

## Rationale

Worker isolation makes cancellation immediate and safe (atomic pack writes mean a killed worker never corrupts a repository), keeps secrets out of argv and disk, and keeps the scheduler responsive.

## Scope

Applies to `sietch-daemon`, `sietch-cli`, `sietch-proto`, and systemd user units.

## Consequences

- Each job pays a process startup and repository open cost, so per-file operations stay batched.
- The worker protocol is internal and always version-matched to the daemon's own executable.

## Related records

- [ADR-0001: One binary and three-layer crate layout](0001-one-binary-and-crate-layout.md)
- [ADR-0013: Web UI API, sign-in and live updates](0013-web-ui-api-and-sign-in.md)
- [B-0001: Linux daemon bootstrap and diagnostics](../../features/B-0001/brief.md)
