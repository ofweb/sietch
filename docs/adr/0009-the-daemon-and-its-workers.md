# 0009: The daemon owns the queue; jobs run in worker processes

- Status: accepted
- Date: 2026-12-06

## Context

Until M3, every `sietch` command did its own work: `sietch run` opened the
repository and backed up in the CLI process. A schedule needs something
that stays running, and a queue that can be reordered, paused and
cancelled needs one owner. Some things only matter once that owner exists:

- A backup can take hours, and cancelling one has to stop it promptly
  without leaving a broken repository.
- A crash in rustic, or memory it doesn't give back, mustn't take the
  scheduler down with it.
- The destination password is resolved by the daemon (it may come from a
  password manager), and mustn't be written to disk or put in arguments
  other users can read.
- A test has to run the daemon on a clock and conditions it controls, and
  prove schedules, catch-up and resume without waiting real hours.

## Decision

1. **The daemon owns state; the CLI asks it.** `sietch daemon` runs one
   `Core` that owns the queue, the plans' history and running jobs. Every
   command that touches destinations, jobs or state sends a `sietch-proto`
   request over a unix socket (JSON lines: a request, then events, then one
   response). Commands that only read the config and the disk (`rules`,
   `explain`, `preview`) stay in the CLI. A test checks that every request
   has a CLI command.
2. **Each job runs in a worker process**, `sietch worker`, a hidden
   subcommand of the same binary. The daemon writes the job, with the
   password, to the worker's stdin and keeps stdin open; the worker prints
   JSON-line progress and its result on stdout. Cancelling kills the
   worker. A worker exits when its stdin closes, so it doesn't outlive a
   daemon that died. A worker that stops without a result fails its job
   with its exit status and the last line it wrote to stderr.
3. **Requests that touch a repository** (`dest ls`, `dest init`,
   `snapshots`) **are answered off the core**, on threads of their own, so
   a slow disk doesn't hold up the queue.
4. **`local.db` makes the queue survive.** Jobs, their order, priorities,
   the paused flag and each plan's history are in SQLite (WAL,
   `synchronous = FULL`). A job that was running when the daemon stopped is
   put back at the front of the queue, marked interrupted.
5. **systemd starts it on demand.** `sietch.socket` and `sietch.service`
   (`Type=notify`, a watchdog) are written by `sietch daemon install`. The
   daemon also binds the socket itself when it isn't socket-activated.
6. **The clock, conditions and read speed can be injected for tests**:
   `SIETCH_TEST_CLOCK` (a file holding unix seconds),
   `SIETCH_TEST_CONDITIONS` (a JSON file) and `SIETCH_TEST_READ_LIMIT`
   (bytes a second, to keep a backup running long enough to cancel or kill).

## Consequences

- Cancelling is always prompt and always safe for the repository: storage
  writes are atomic and a snapshot is only written at the end, so a killed
  worker leaves at most data no snapshot uses. That data isn't reused by
  the next run when its index wasn't written yet; the next cleanup removes
  it. Tests run `restic check` after a cancel and after a kill.
- A job costs a process start and a repository open. That's small next to a
  backup, but per-file work must not become one job each.
- The worker protocol is internal and versioned with the binary: the daemon
  only ever starts its own executable.
- The CLI needs a running daemon (or socket activation) for everything but
  the rule tools, and says how to start one when there is none.
- The test hooks are read only from the environment, never from the config,
  and only change time, conditions and read speed.
