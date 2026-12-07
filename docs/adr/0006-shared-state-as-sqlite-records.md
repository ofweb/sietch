# 0006: Shared state as SQLite session records

- Status: accepted; details settled by [0010](0010-records-keys-and-sync.md)
- Date: 2026-12-05

> Building it (M4) changed three details, recorded in ADR 0010: sync
> positions live in `shared.db`, not `local.db`; until the `member` table
> exists (M5), a device's public key is trusted the first time it's seen;
> and a checkpoint is built as a patchset of inserts, not with
> `VACUUM INTO`.

## Context

Every device must see every device's files, status and settings, including
devices that are off, and work on its own ([vision](../vision.md)). There is
no server: the only shared place is the off-site storage, which holds files.
Devices can't reach each other to coordinate, so one device must be able to
read while another writes. Devices hold add-only storage keys, so nothing they
write can be changed afterwards. Storage can't answer queries, so queries must
run locally.

A database file in the storage doesn't work (no partial writes, no locks, every
change rewrites the file, which add-only keys can't do), and a database server
breaks "no server".

The [SQLite session extension](https://www.sqlite.org/sessionintro.html)
records the changes made to a database as a *changeset* or *patchset* (a
changeset without old values) that another database can apply. Tested with
`rusqlite` 0.43 (bundled SQLite 3.54.1, `session` feature):

| Test | Result |
|---|---|
| First catalog of 200,000 files as one patchset | 20 MB raw, 2.7 MB with zstd, made in 0.5 s |
| A day of changes (1,000 edited, 100 new, 200 deleted, a status update) | 13 KB with zstd |
| A second database applies both | 0.24 s; identical to the writer's |
| A record applied twice | refused (deletes find nothing) and rolled back; but a record of pure updates is accepted again silently |
| An old record on a table that gained a column (with a default) | applies; the column gets its default |
| A newer record (more columns) on an older table | **reports success and changes nothing** |
| A record lacking a `NOT NULL` column without a default | refused |

## Decision

1. **Each device keeps two SQLite databases**: `shared.db`, its copy of every
   device's shared tables, and `local.db`, state that is only its own (jobs,
   queue, change-detection cache, sync positions). Both can be rebuilt:
   `shared.db` from the records, `local.db` from scratch.
2. **One writer per row.** Every shared table's primary key starts with the
   device that owns the row. A device writes only its own rows. Settings
   tables are the exception (7).
3. **A device writes in a session** on its own connection. After each batch of
   changes (at least after every scheduled run, even one that changed
   nothing, so the last record also says when the device was last seen), it
   takes the patchset and publishes it as a **record**. A large batch is split
   into several records. Records from other devices
   are applied on another connection, so the session never captures them.
4. **A record is a new, never-changed file** in every destination:
   `<repository>/sietch/<device>/<sequence>.rec`, the sequence zero-padded so
   listing order is sequence order. It holds a header (format version, schema
   version, device, sequence, kind, hash of the previous record), then the
   patchset compressed with zstd and encrypted with a key derived (HKDF) from
   the repository's master key, then an Ed25519 signature by the writing
   device. Uploads are whole files (temporary name plus rename on file
   systems), so a reader sees a whole record or none.
5. **Readers apply each device's records in sequence.** A gap stops that
   device until it is filled. Before applying, a reader checks the signature
   against the device's public key in the member table, checks that every row
   belongs to the writer, and refuses records with a newer schema version than
   it knows (sietch asks to be updated).
6. **Checkpoints**: now and then a device publishes a record holding all its
   rows (from `VACUUM INTO`). A new device starts from each device's latest
   checkpoint. Only the administrator's cleanup deletes records, and only
   those older than a device's latest checkpoint plus a grace period.
7. **Settings have more than one writer** (the administrator's devices, and a
   device for its own settings). Their rows carry `edited_at` and
   `edited_by`; they are published as changesets (with old values), and a
   conflict is resolved by the newer `(edited_at, edited_by)`. Every reader
   resolves it the same way, so all copies agree.
8. **Schemas only grow**: new tables, or new columns at the end with a
   default. Columns are never dropped, renamed or retyped, and primary keys
   never change; anything else is a new table, published with a checkpoint.

## Consequences

- Catalog, device status and settings share one mechanism, readable from any
  device without coordination, and no server.
- Devices see each other eventually: as of the last sync. The live link
  (Tailscale) can prompt a sync, but nothing waits for it.
- The catalog is sietch's own data, cheap to sync. Snapshots stay the file
  contents; catalog rows point to the run and snapshot that hold a version.
- The schema and the record format are a compatibility surface, like the
  protocol: they carry versions and are covered by tests.
- SQLite with sessions also builds for the browser, so a phone could read
  records directly later.
