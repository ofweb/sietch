# ADR-0016: Receiving: copies of other devices' files from backups

Status: Accepted

## Context

Devices need to keep read-only local copies of selected files from another paired device's backups—even while that source device is offline—without risking local user files or doubling backup storage by re-backing up received copies.

## Decision

1. **Receive rules in config (`[[receive]]`):** each rule specifies `name`, `from` device, a catalog-compiled `match` (`Matcher::for_catalog`: full paths on the source device; `marker:` and `gitignored` refused), an `into` target folder, and optional `enabled`. A rule must root at a single non-`/` folder, and two receives cannot share a target folder.
2. **Pure reconciliation planner (`sietch_catalog::steps`):** compares wanted versions from the source device's catalog, tracked copies in local `received` rows, and on-disk files (size, mtime in seconds and a SHA-256 checksum recorded at restore time) to produce `fetch`, `remove`, `forget`, and `in_the_way` actions.
3. **Never overwrite non-copy files:**
   - Local files already at a target path are left untouched and reported as `not_ours`.
   - Copies modified locally stop being tracked (`changed`), stay untouched, and are never overwritten by later updates.
   - Existing files without a recorded checksum stay untouched, even when size and time match. A receive refetches missing copies and removes unwanted, unchanged copies and their empty parent folders.
   - Conflicts and failures surface in the Inbox (`receive_in_the_way`, `receive_failed`).
4. **Atomic staging and read-only copies:** each worker creates a fresh temporary folder under `into` so it never claims or deletes an existing folder. It restores files there, checks targets again, renames files into place atomically, and marks copies read-only. Jobs run serially per source destination.
5. **Automatic scheduling and cleanup:** the daemon queues a receive when new, when its rule changes, when the source device completes a newer run, or 15 minutes after failure. Removing a receive deletes its copies unless `receive rm --keep` forgets tracking first; disabling keeps copies in place.
6. **Backups skip copies:** plan runs verify each selected copy against its recorded checksum and metadata, then drop unchanged copies and copy-only subfolders before backup, regardless of broad rules like `~/**`, while still backing up any local files placed inside the folder.
7. **One-off copies (`sietch copy`):** performs a flat restore of a file or folder into a destination directory without overwriting existing names; UI Files offers both one-off copy and continuous receive.

## Rationale

Restoring from backups with pure conflict detection eliminates two-way sync conflicts, works when the source device is offline, protects user edits, and avoids duplicate backup storage.

## Scope

Applies to `sietch-catalog`, `sietch-config`, `sietch-daemon`, `sietch receive`, `sietch copy`, and UI Files/Devices/Inbox.

## Consequences

- Copies follow the source device's completed backups, not its live disk.
- To resume tracking an edited copy, the user deletes the local file and the next receive refetches it.

## Related records

- [ADR-0011: Devices, pairing and read keys](0011-devices-and-read-keys.md)
- [ADR-0017: Held runs, alerts, checks and notifications](0017-held-runs-and-alerts.md)
