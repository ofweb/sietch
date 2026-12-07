# 0010: Records, device keys and sync as built

- Status: accepted; trust and the repository layout superseded by [0011](0011-devices-and-read-keys.md)
- Date: 2026-12-06

## Context

[ADR 0006](0006-shared-state-as-sqlite-records.md) settled the mechanism:
each device writes its own rows of `shared.db` in a SQLite session and
publishes the patchsets as signed, encrypted records in every destination.
M4 builds it for the catalog, plan status and device status. Building it
answered questions 0006 left open:

- Where a device's identity and signing key come from, and how other
  devices learn the key before there is an administrator and a `member`
  table (M5).
- Which process writes which rows, now that backups run in worker processes
  ([ADR 0009](0009-the-daemon-and-its-workers.md)).
- What a device does after losing its local data, when the destinations
  hold records it wrote but no longer remembers.
- How the record bytes are laid out, so another implementation (the
  browser, later) can read them.

## Decision

1. **The device id** is `[device] id` in the config, or the hostname's first
   label (`Anna's MacBook.local` is `Anna-s-MacBook`). It names the device's
   rows, its records folder and its snapshots' host. Changing it makes the
   device a new one.
2. **The device key** is an Ed25519 key in `<config dir>/device.key` (mode
   0600), made the first time it's needed. It lives with the config, not the
   data, so deleting the data and syncing again leaves the device the same
   one. It is the one secret sietch writes to disk: it only signs records
   and can't read any backup. The public key is published as
   `sietch/<device>/device.pub`; other devices **trust it the first time**
   they see it and keep it in `shared.db`, refusing a different one later.
   M5's `member` table, signed by the administrator, replaces first-sight
   trust.
3. **The record key** is HKDF-SHA256 (salt `sietch`, info `records v1`) of
   the repository master key (restic's encryption key, then the MAC's `k`
   and `r`). Whoever can open the repository can read its records, and the
   key differs from every key restic uses.
4. **A record** is `sietch/<device>/<sequence:016>.rec`, or
   `.checkpoint.rec` for a checkpoint:

   ```
   header     "SIETCHR1", format u16 = 1, schema u32, kind u8 (1 delta,
              2 checkpoint), sequence u64, created_at i64, previous chain
              hash [32], device length u8, device bytes
   nonce      24 random bytes
   ciphertext XChaCha20-Poly1305 of the zstd patchset, the header as
              associated data
   signature  Ed25519 over header, nonce and ciphertext
   ```

   The chain hash is SHA-256 of the header and the compressed patchset, so
   it is the same in every destination although each seals with its own
   key and nonce. A reader checks the signature, decrypts, and checks the
   header against the file name: a record under another name is refused.
5. **Checkpoints** are the first record and then one every 20. A checkpoint
   holds all the device's rows as inserts; applying one replaces the
   device's rows wherever the reader was, so it also jumps a gap left by
   records that are gone.
6. **`shared.db` keeps its own bookkeeping**, in tables no record touches:
   `position` (each device's last applied record and chain hash),
   `outbox` (this device's records since its last checkpoint, kept until a
   checkpoint makes them unneeded) and `device_key`. Plan history moved
   there from `local.db`, so `sietch status` survives a rebuild.
7. **Who writes what.** The worker that made a snapshot lists it, diffs it
   against the plan's current file versions and commits the run and its
   file versions as one record. The daemon commits plan status (attempts,
   successes, failures and the last error, cleanups) as records of its own.
   Both write through one `commit` that takes SQLite's write lock, so the
   sequence never forks between processes.
8. **Sync is one pass at a time, off the core**: at start, after every job,
   after `dest init`, every 10 minutes and on `sietch sync`. For each
   reachable destination it first applies every device's new records, in
   order, from the latest checkpoint for a device not seen before, and
   stops a device's stream at the first record it refuses. Then it writes
   this device's outbox records that the destination lacks. It never
   overwrites: a record already there must decrypt to the same header and
   body, or the pass reports that another computer may be using the id.
9. **Jobs wait until a device knows its own records**: its position in its
   own stream. A device without one reads its records from the
   destinations. Only when at least one destination could be read and none
   holds any is it a new device, starting at sequence 0. With no
   destination reachable it waits, since its records may be on a disk that
   is unplugged.

## Consequences

- `sietch sync` alone rebuilds a device's catalog and status; the M4 test
  deletes the data folder and gets the same `status`, `ls` and `history`.
- Each run costs two records (the worker's, the daemon's). Small, and it
  keeps the daemon from waiting on a worker's database work.
- After a rebuild the outbox is empty, so a destination that missed some of
  the device's records gets them with the next checkpoint, not sooner.
- Two computers using one device id can fork the stream; the second to
  publish finds a different record under its sequence and reports it,
  rather than overwriting.
- A device that loses its config folder (and so its key) can't continue its
  own records; it needs a new `[device] id`.
- Records are never deleted yet; cleaning up those older than every
  device's latest checkpoint comes with the administrator (M5).
