# 0005: Storage through rustic_core

- Status: accepted
- Date: 2026-12-05
- Supersedes: decisions 1–3 of [ADR 0003](0003-restic-and-rclone-engine.md)
- Amended: decision 4 is superseded by [ADR 0008](0008-storage-providers-as-plugins.md) (storage providers as plugins)

## Context

[ADR 0003](0003-restic-and-rclone-engine.md) planned to run `restic` and
`rclone` as subprocesses and to compile each plan's rule verdicts into restic
arguments. Experiments with restic 0.16.4 showed the cost of that:

- restic's exclude files are patterns, not paths: `[ ] * ? \` must be escaped,
  unanchored lines match anywhere, and re-including a file inside an excluded
  folder only works with `folder/*` plus `!folder/file`, not `folder` plus
  `!folder/file`. Every rule sietch can express has to survive that
  translation.
- Passing the exact list with `--files-from-verbatim` avoids patterns, but
  restic then stores every listed path in the snapshot: 21,540 files made a
  1.6 MB snapshot file.
- restic takes an exclusive lock to clean up, and backups create lock files
  that must be deleted afterwards, which add-only storage keys can't do
  cleanly.

The [vision](../vision.md) adds several devices backing up into one
repository and reading each other's backups, without a server.

[rustic](https://github.com/rustic-rs/rustic) is a Rust implementation of the
restic repository format, with a library, `rustic_core` (Apache-2.0 OR MIT).
Tested with `rustic_core` 0.14.0 and `rustic_backend` 0.8.0:

| Test | Result |
|---|---|
| rustic reads a repository and snapshot written by restic (list, read a file) | works |
| rustic backs up an exact list of files given by the caller (a `ReadSource`) | works, with no patterns or escaping |
| A file re-included inside an excluded folder; names with `[ ] * ?`; symlinks | stored as given |
| Snapshot size with a list of files | about 300 bytes: one root path, not one per file |
| restic reads rustic's snapshot: `ls`, `check --read-data`, `restore`, compare | everything matches, timestamps included |
| A second backup finds its parent and only reads changed files | yes |
| A `sietch/` folder inside the repository | restic `check` and `prune` leave it alone |
| `rustic_core` built for `wasm32-unknown-unknown` | not yet: `gethostname` and `xattr` don't build; the rest does |

rustic also backs up without locks (several clients may write at once) and
cleans up in two phases: unused packs are marked first and deleted on a later
run, so a backup running meanwhile is safe.

## Decision

1. **Use `rustic_core` and `rustic_backend` as libraries** for backup,
   listing, reading files, restore, cleanup and check. No `restic` or `rclone`
   process runs at runtime.
2. **The walk is the only filter.** A plan's backup is exactly the walk's
   output, handed to rustic through a `ReadSource` in sorted, depth-first
   order. Snapshot `paths` are the plan's roots. No restic excludes, no
   exclude files.
3. **Repositories stay in restic's format (version 2)**, readable and
   restorable by plain `restic`. That is sietch's no-lock-in guarantee, and it
   is tested: every repository written by the test suite is checked with
   `restic check --read-data`, and restored with `restic restore`.
4. **Storage providers through `rustic_backend`**: its built-in services (B2,
   S3, Google Drive, SFTP, WebDAV, local disks), with rclone as a fallback for
   anything else. Only the services sietch offers are compiled in.
5. **One crate owns rustic** (`sietch-repo`, a shell crate), pinned to an
   exact version, so its breaking 0.x releases (every two to three months)
   are absorbed in one place.
6. **Several devices share one repository per destination.** They back up
   concurrently; cleanup uses rustic's two-phase prune and is run only by the
   administrator.
7. **Every destination of a setup shares chunker parameters**, so equal files
   have equal chunk ids everywhere (the catalog's content hash compares
   across destinations) and snapshots can be copied between destinations.

Decisions 4 and 5 of ADR 0003 stand: restic's vocabulary stays internal, and
the gateway (now rustic's REST backend against an append-only REST server)
still points at the same repositories.

## Consequences

- sietch is one binary with no restic or rclone to install, and the rule
  engine never has to be translated into another filter language.
- `sietch-restic` (building command lines, parsing `--json`) isn't needed;
  progress comes from rustic's progress callbacks.
- rustic is younger than restic and its API changes often. The compatibility
  tests in (3) and a scheduled `check` guard the format; (5) contains the API
  churn.
- `rustic_core` adds about 500 crates to the build, mostly through
  `opendal`; trimming providers reduces that.
- Turning a path into a backup entry is done by sietch (from file metadata),
  because rustic's own helper only accepts entries from its walker. Extended
  attributes aren't stored at first.
- Google Drive needs an OAuth token for `opendal`; how sietch gets it stays an
  open question in DESIGN.md.
- Reading repositories in the browser would need `rustic_core` changes
  upstream; it is not planned.
