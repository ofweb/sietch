# 0003: Use restic and rclone as the backup and storage engine

- Status: decisions 1–3 superseded by [ADR 0005](0005-storage-through-rustic.md); 4–5 stand
- Date: 2026-12-04

## Context

Building encrypted, deduplicated, verifiable snapshot storage and cloud-provider
integrations (Google Drive OAuth and rate limits, Backblaze B2, and future
remotes) from scratch is high-risk and unnecessary. Both `restic` and `rclone`
are mature, widely deployed tools, and `restic` supports `rclone` natively as a
backend via `rclone serve restic --stdio`.

## Decision

1. **Use `restic` for encrypted, deduplicated snapshots, retention, checks,
   diffs, and restores**, and **`rclone` for cloud storage transport** (Google
   Drive, Backblaze B2, and future providers).
2. **Run them as subprocesses** with `--json` output parsed in a pure Sans-I/O
   crate (`sietch-restic`). Check minimum versions at startup.
3. **Compile sietch rules to restic arguments** per plan: stable root targets,
   an explicit `--parent`, a collapsed exclude file for excluded subtrees, and
   native restic exclude flags (`--exclude-larger-than`, `--exclude-if-present`)
   as a safety net.
4. **Keep restic's terminology internal:** user-facing UI, CLI, and docs use
   sietch's vocabulary (*destination*, *cleanup*, *check*, *label*).
5. **Support direct mode first, gateway mode later** pointing at the same
   underlying repositories so moving to an append-only home-lab gateway needs no
   data migration.

## Consequences

- Backups remain restorable with standard `restic` + `rclone` even without
  sietch installed.
- One repository lock per destination means the daemon serialises restic jobs
  per repository.
- Integration tests run against real `restic` and `rclone` binaries with local
  and `:memory:` remotes, avoiding brittle mocks of backup format behaviour.
