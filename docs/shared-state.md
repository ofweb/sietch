# Shared state

> The mechanism is decided in
> [ADR-0006](../.workflow/decisions/adr/0006-shared-state-as-sqlite-records.md), and the details as
> built in [ADR-0010](../.workflow/decisions/adr/0010-records-keys-and-sync.md) and
> [ADR-0011](../.workflow/decisions/adr/0011-devices-and-read-keys.md). The tables under
> **Built** exist since M4; the ones under **Later** are still a draft.

Every device keeps a copy of what every device has, how each device is doing,
and the settings, in `shared.db`. Devices publish their changes as **records**
in the storage, and apply each other's records. This page describes the
tables, the record files, and how a device syncs.

## Where it lives

```
<destination>/
    laptop/                    the laptop's restic repository (config, keys, data, ...)
    desktop/                   the desktop's
    sietch/
        laptop/                records written by the laptop
            device.pub                         its signing and encryption keys
            0000000000000001.checkpoint.rec    the first record is a checkpoint
            0000000000000002.rec
            ...
            0000000000000021.checkpoint.rec    every 20 records: all its rows
            join                               its join proof, while pairing
            readers/desktop                    the read key it gave the desktop
        desktop/
            ...
```

Each device's records are encrypted with a key derived from its own
repository, so a device reads another's records after opening that
repository with the read key it was given. Each destination holds the full
set, so any one destination is enough to rebuild everything.

## Tables

Every table is `WITHOUT ROWID` with an explicit primary key (sessions need
one). Times are Unix seconds. Paths are absolute, as on the device.

### Built: written by each device

Patchsets, one writer per row: every primary key starts with the device.

```sql
-- Touched in every record, so the latest one says when the device was last
-- seen, and with which sietch.
CREATE TABLE device_status (
    device          TEXT    NOT NULL,
    seen_at         INTEGER NOT NULL,
    sietch_version  TEXT    NOT NULL,
    schema_version  INTEGER NOT NULL,
    PRIMARY KEY (device)
) WITHOUT ROWID;

-- Per plan: what `sietch status` shows, and what the schedule counts from.
CREATE TABLE plan_status (
    device          TEXT    NOT NULL,
    plan            TEXT    NOT NULL,
    last_attempt_at INTEGER,
    last_success_at INTEGER,
    failures        INTEGER NOT NULL DEFAULT 0,
    last_cleanup_at INTEGER,
    last_run        INTEGER,
    error           TEXT,                 -- JSON: the last failure, while failing
    PRIMARY KEY (device, plan)
) WITHOUT ROWID;

-- One backup of one plan that made a snapshot.
CREATE TABLE run (
    device          TEXT    NOT NULL,
    run             INTEGER NOT NULL,     -- 1, 2, ... per device
    plan            TEXT    NOT NULL,
    destination     TEXT    NOT NULL,
    snapshot        TEXT    NOT NULL,     -- the restic snapshot id
    started_at      INTEGER NOT NULL,
    finished_at     INTEGER NOT NULL,
    outcome         TEXT    NOT NULL,     -- ok | partial (some files unreadable)
    files           INTEGER NOT NULL,     -- files and symlinks, not folders
    bytes           INTEGER NOT NULL,
    files_new       INTEGER NOT NULL,
    files_changed   INTEGER NOT NULL,
    files_removed   INTEGER NOT NULL,
    PRIMARY KEY (device, run)
) WITHOUT ROWID;

-- The catalog: every version of every path a plan backed up. A changed path
-- closes its row (until_run) and opens a new one, so the table is the history.
CREATE TABLE file_version (
    device          TEXT    NOT NULL,
    plan            TEXT    NOT NULL,
    path            TEXT    NOT NULL,     -- absolute, `/`-separated
    since_run       INTEGER NOT NULL,
    until_run       INTEGER,              -- NULL while it is the current version
    parent          TEXT    NOT NULL,     -- the folder it is in, for `ls`
    kind            TEXT    NOT NULL,     -- file | dir | symlink | other
    size            INTEGER NOT NULL,
    mtime           INTEGER,
    content         BLOB,                 -- SHA-256 of the file's chunk ids: equal content,
                                          -- equal hash, in every destination (they share
                                          -- chunker parameters)
    PRIMARY KEY (device, plan, path, since_run)
) WITHOUT ROWID;
CREATE INDEX file_version_current ON file_version (device, parent) WHERE until_run IS NULL;
CREATE INDEX file_version_by_path ON file_version (device, path);
```

A version changes when its kind, size, modification time or content does.
The worker that made the snapshot lists it, compares it with the plan's
current versions, and commits the run with the versions it opened and closed
as one record. The daemon commits plan status as records of its own.

### Built: this device's bookkeeping

Never in a record, and rebuilt by syncing.

```sql
-- Where this device is in each device's records.
CREATE TABLE position (
    device          TEXT    PRIMARY KEY,
    sequence        INTEGER NOT NULL,
    chain           BLOB    NOT NULL,     -- the last record's chain hash
    last_checkpoint INTEGER
);
-- This device's records since its last checkpoint, until every destination
-- has them.
CREATE TABLE outbox (
    sequence        INTEGER PRIMARY KEY,
    kind            TEXT    NOT NULL,     -- delta | checkpoint
    created_at      INTEGER NOT NULL,
    previous        BLOB    NOT NULL,
    body            BLOB    NOT NULL      -- zstd-compressed patchset
);
```

### Built: pairing and settings (M5)

Each table starts with its writer, as above, so checkpoints and the "a
device changes only its own rows" check work unchanged
([ADR-0011](../.workflow/decisions/adr/0011-devices-and-read-keys.md)). Migration 2 adds them and
drops M4's `device_key`.

```sql
-- The devices each device paired with, and their keys. A removed device
-- stays, with the last of its records that counts.
CREATE TABLE peer (
    device          TEXT    NOT NULL,     -- who lists it
    peer            TEXT    NOT NULL,
    signing         BLOB    NOT NULL,     -- Ed25519, checks its records
    encryption      BLOB    NOT NULL,     -- X25519, read keys are sealed to it
    added_at        INTEGER NOT NULL,
    removed_at      INTEGER,
    removed_after   INTEGER,              -- its last record that counts
    PRIMARY KEY (device, peer)
) WITHOUT ROWID;
-- Each device's config files as it last published them: read-only to every
-- other device. Settings stay TOML; a row carries a whole file.
CREATE TABLE config_file (
    device          TEXT    NOT NULL,
    path            TEXT    NOT NULL,     -- "sietch.toml", "conf.d/rules.toml"
    edited_at       INTEGER NOT NULL,
    text            TEXT    NOT NULL,
    PRIMARY KEY (device, path)
) WITHOUT ROWID;
```

Bookkeeping that is never in a record:

```sql
-- The join proof this device publishes until the device that invited it
-- lists it.
CREATE TABLE setup (key TEXT PRIMARY KEY, value BLOB NOT NULL);
-- Invites this device made that weren't used yet, with their one-time secret.
CREATE TABLE invite (device TEXT PRIMARY KEY, secret BLOB NOT NULL,
                     created_at INTEGER NOT NULL);
-- The device this one joined through, pinned from the invite until it is
-- listed by a device this one trusts.
CREATE TABLE pin (device TEXT PRIMARY KEY, signing BLOB NOT NULL,
                  encryption BLOB NOT NULL);
```

People (who owns which device) are left for the web UI.

### Safety: written by each device (schema 3)

```sql
-- Runs held for changing or losing a large share of their plan's files
-- (ADR 0017). Only the device that made the run releases it.
CREATE TABLE held_run (
    device          TEXT    NOT NULL,
    run             INTEGER NOT NULL,
    plan            TEXT    NOT NULL,
    files_changed   INTEGER NOT NULL,
    files_removed   INTEGER NOT NULL,
    files_before    INTEGER NOT NULL,
    released_at     INTEGER,
    PRIMARY KEY (device, run)
) WITHOUT ROWID;
-- Things a person should see, one row per kind and subject, counted while
-- they last: plan_failed (a plan), run_held (a run), check_failed (a
-- destination). One that comes back after it was resolved starts again.
CREATE TABLE alert (
    device          TEXT    NOT NULL,
    kind            TEXT    NOT NULL,
    subject         TEXT    NOT NULL,
    first_at        INTEGER NOT NULL,
    last_at         INTEGER NOT NULL,
    count           INTEGER NOT NULL,
    resolved_at     INTEGER,
    error           TEXT,                 -- JSON, for alerts that carry one
    PRIMARY KEY (device, kind, subject)
) WITHOUT ROWID;
```

Copies a receive put here (`received`, M8), the alerts this computer has
shown as notifications (`alert_notified`) and when it last checked each
destination (`check_status`) stay on the device and are never in a record.

From the experiment, 200,000 files cost about 2.7 MB for the first record and
kilobytes per day after that. A large change (a device's first catalog) is one
record for now; splitting it into records of a few MB, so an interrupted
upload only repeats the last one, is still to come.

## Records

A record is one file, written once and never changed:

```
header     "SIETCHR1", format u16 = 1, schema u32, kind u8 (1 delta,
           2 checkpoint), sequence u64, created_at i64, the previous
           record's chain hash [32], device length u8, device bytes
nonce      24 random bytes
ciphertext XChaCha20-Poly1305 of the zstd patchset; the header is the
           associated data. The key is HKDF-SHA256 (salt "sietch", info
           "records v1") of the repository master key.
signature  Ed25519 by the writing device, over header, nonce and ciphertext
```

The chain hash is SHA-256 of the header and the compressed patchset, the
same in every destination although each seals the record with its own key
and nonce. A checkpoint holds all the device's rows as inserts.

## Syncing

One pass at a time, in the daemon but off its core: at start, after every
job, after `sietch dest init`, every 10 minutes, and on `sietch sync`. For
each destination it can reach, a device:

1. Lists `sietch/`, and for each device finds the records after the last one
   it applied. A device it hasn't seen yet starts at that device's latest
   checkpoint; so does one whose next record is gone when a later checkpoint
   is there.
2. Reads each record, checks the signature against the device's key and
   decrypts it, and checks that the header names the device and sequence the
   file name does.
3. Checks the schema version, that the record follows the last one applied
   (sequence and chain hash), and that every row belongs to the writer, then
   applies it in one transaction. The first record refused stops that
   device's stream, and `sietch sync` reports it.
4. Writes this device's records from its outbox that the destination lacks,
   and its public key if missing. A record already there must be the same
   one; if not, another computer may be using the device id, and it is
   reported, never overwritten.

Jobs wait until a device knows its own position in its own records. A device
that has none reads them from the destinations; only when one destination
could be read and none holds any of its records does it start new ones.

## Trust

- A device publishes its public keys as `sietch/<device>/device.pub`, and
  checks its own records against its own key.
- A device trusts itself, the device it joined through (pinned from the
  invite), and, breadth first, every device listed in a trusted device's
  `peer` rows. The nearest listing decides a device's keys. Any other
  device's records are ignored, and `sietch sync` reports them as ignored,
  not as problems.
- A removal by any trusted device counts, at the earliest `removed_after`
  any of them gave: the device's later records don't count, it vouches for
  nobody, and every device deletes its read keys. A device never removes
  itself.
- A joining device publishes `sietch/<device>/join`, an HMAC of its id and
  keys keyed by the invite's secret. The inviting device checks it before
  listing the device.
- restic has no read-only keys: a removed device may have kept the master
  key of a repository it could read. Revoking its storage keys comes with
  storage plugins (M12).

## Open questions

- **Removing old records**: records before every device's latest checkpoint
  aren't needed by anyone; each device's cleanup could remove its own.
- **Phones** (later): a computer that backs up a phone's uploads would write
  the phone's rows; its peer rows would say which computer hosts it.
