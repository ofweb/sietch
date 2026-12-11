# ADR-0005: Storage through rustic_core

Status: Accepted

## Context

Running `restic` and `rclone` as subprocesses had high friction: translating sietch rules into restic exclude patterns required fragile escaping and broke re-includes inside excluded folders; `--files-from-verbatim` bloated snapshots with every listed path; and restic lock files conflicted with add-only storage keys. `rustic_core` implements the restic repository v2 format in Rust, backs up an exact caller-supplied `ReadSource` list without locks, and cleans up with lockless two-phase pruning.

## Decision

1. **Use `rustic_core` as a library** for backup, listing, reading, restore, cleanup, and check, with no `restic` or `rclone` runtime subprocesses.
2. **The walk is the only filter:** each plan backs up the exact sorted, depth-first file list produced by `sietch-walk` through a `ReadSource`, with snapshot `paths` set to the plan's roots.
3. **Keep restic repository format v2:** every repository remains verifiable and restorable with plain `restic` (`restic check --read-data` and `restic restore` run in tests). Restic vocabulary (`forget`, `prune`, `tag`, repository) stays internal.
4. **Contain `rustic_core` in one shell crate (`sietch-repo`)**, pinned to an exact version to absorb 0.x API churn in one place.
5. **Share chunker parameters across destinations:** new destinations copy chunker parameters from the first existing repository so content hashes compare across destinations and snapshots can be copied between them.
6. **Direct mode first, gateway later:** a future append-only home-lab REST gateway points at the same underlying restic repositories with no migration.

*(Storage backends moved to the plugin trait in [ADR-0008](0008-storage-providers-as-plugins.md); per-device repositories replaced shared repositories in [ADR-0011](0011-devices-and-read-keys.md).)*

## Rationale

Embedding `rustic_core` preserves single-binary deployment and full restic compatibility while eliminating rule-to-exclude translation bugs, snapshot bloat, and backup lock files.

## Scope

Applies to `sietch-repo` and all backup, restore, cleanup, and check operations.

## Consequences

- Sietch has no runtime dependency on `restic` or `rclone`.
- `sietch-repo` constructs backup entries directly from file metadata; extended attributes are not stored initially.
- Scheduled checks and CI `restic check --read-data` tests guard long-term format compatibility across `rustic_core` upgrades.

## Related records

- [ADR-0001: One binary and three-layer crate layout](0001-one-binary-and-crate-layout.md)
- [ADR-0008: Every destination is a storage plugin](0008-storage-providers-as-plugins.md)
- [ADR-0011: Devices, pairing and read keys](0011-devices-and-read-keys.md)
