# 0017: Held runs, alerts as records, checks and notifications

- Status: accepted
- Date: 2026-12-08

## Context

M9 is about noticing harm before cleanup makes it permanent, and about
telling someone. Ransomware, a bad sync or a script gone wrong rewrites or
deletes many files at once; the next backup records that faithfully, and
retention then removes the snapshots that still hold the good files. DESIGN
left open which signals count, which thresholds, and how a held run is
released. Problems also have to reach a person on any of the family's
computers, without one message per failed run, and without a server.

Local destinations can't stop something that can write to them from
deleting snapshots: add-only storage comes with storage plugins (M12). This
milestone protects against the far more common case, where the harm is in
the files and cleanup would finish the job.

## Decision

1. **A run that changes too much is held.**
   - The signal is the catalog's own diff of the run: files changed plus
     files gone, against the files the plan had before
     (`files - new + removed`). Files that couldn't be read are missing from
     the snapshot, so they count as gone. New files don't count: adding
     never destroys.
   - A run is held when that share is at least `[safety] share` percent
     (50 by default) and at least `[safety] files` files (20 by default), so
     a small plan rewritten by hand isn't flagged. A share of 0 turns it off.
   - The decision is pure (`sietch_catalog::hold`) and made by the worker in
     the same record that adds the run, so a run is never visible without
     its hold.
   - A plan's first run is never held.
2. **Held runs are shared rows, released only by their device.**
   - `held_run` holds the counts and `released_at`. Every device sees every
     device's held runs; `RunView.held` carries them.
   - `sietch runs release <run>` (request `run_release`) releases one of this
     device's own runs. Rows are only ever written by their device, so
     another device can only show the run and say who can release it.
3. **Cleanup keeps everything before a held run.**
   - The worker reads the earliest unreleased held run of the plan and
     passes its start time to cleanup: snapshots from before it are kept
     whatever the retention says, and reported as `held` in the cleanup
     summary. Snapshots after it, the held one included, follow retention.
   - Backups go on while a run is held: stopping them would lose new work
     and protect nothing more.
4. **Alerts are records, one per kind and subject.**
   - `alert` rows: `plan_failed` (subject: the plan), `run_held` (the run),
     `check_failed` (the destination). Raising one that is open counts it
     again (`count`, `last_at`); resolving sets `resolved_at`; raising a
     resolved one starts it again from a new `first_at`.
   - A failed run raises `plan_failed`, a successful one resolves it; a held
     run raises `run_held`, releasing resolves it; checks raise and resolve
     `check_failed`.
   - The inbox reads every live device's open alerts, held runs first, then
     failures; stale plans and devices, config problems and receives are
     still worked out from status as before. A failing plan is one item
     however often it fails.
   - The schema version of records goes to 3; an older sietch refuses newer
     records and says to update.
5. **Checks are jobs, per device and destination.**
   - `check` on a destination is a schedule, `weekly` by default; `manual`
     turns it off. Each device checks only its own repository, in the
     destinations its plans use, at background priority. The first check is
     due one interval after the device first knew the destination, not at
     once.
   - `sietch dest check <dest>` checks now, and `--read-data` reads every
     pack back. A scheduled check reads the index and structure only.
   - When the last check was is kept locally (`check_status`); a failure is
     an alert.
6. **Notifications are shown by each computer for every device.**
   - After a job ends and on each tick, the daemon takes the open alerts it
     hasn't shown since their `first_at` (local `alert_notified`) and shows
     them as desktop notifications through the freedesktop service on the
     session bus. A counted repeat isn't shown again; one that comes back
     is. `[notify] desktop = false` turns it off.
   - `SIETCH_NOTIFY_LOG` writes them to a file instead, for tests.
   - Routing, quiet hours and other channels wait for notification
     plugins.
7. **Pings for when every computer is off.**
   - A plan's `ping` is a URL, or a secret reference to one. After each run
     the daemon POSTs to it on success and to `<url>/fail`, with the error
     as the body, on failure, as healthchecks.io takes them. Cancelled runs
     don't ping. It happens off the core with a 10-second limit, and the
     URL isn't logged.

New requests: `run_release`. A check is `enqueue` with a `check` job. New
commands: `sietch runs release`, `sietch dest check`. New inbox items:
`run_held` and `check_failed`; `plan_failed` gains `since`, and the inbox
names the device answering.

## Consequences

- **A held run is noticed on every computer**, and its snapshots before it
  survive cleanup until someone who can look at that computer decides. A
  lost device's held runs can never be released; removing the device ends
  its alerts.
- **Big deliberate changes need a release.** Reorganising a folder or a
  photo tool rewriting metadata holds a run; the Inbox shows what changed
  before releasing. The threshold is per setup in `[safety]`, not per plan.
- **Unreleased held runs cost space**: everything before them is kept.
- **Notifications depend on a desktop session.** On a headless computer
  there's no notification service, and only the inbox and pings tell.
- **Encryption hides tampering from checks only partly**: a check finds
  missing and damaged packs, not snapshots deleted by something with write
  access to the destination.
