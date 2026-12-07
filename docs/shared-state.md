# Shared state

> The mechanism is decided in
> [ADR 0006](adr/0006-shared-state-as-sqlite-records.md), and the details as
> built in [ADR 0010](adr/0010-records-keys-and-sync.md). The tables under
> **Built** exist since M4; the ones under **Later** are still a draft.

Every device keeps a copy of what every device has, how each device is doing,
and the settings, in `shared.db`. Devices publish their changes as **records**
in the storage, and apply each other's records. This page describes the
tables, the record files, and how a device syncs.

## Where it lives

```
<repository>/                  restic repository (config, keys, data, index, snapshots)
<repository>/sietch/
    laptop/                    records written by the laptop
        device.pub                         the key its records are signed with
        0000000000000001.checkpoint.rec    the first record is a checkpoint
        0000000000000002.rec
        ...
        0000000000000021.checkpoint.rec    every 20 records: all its rows
    desktop/
        ...
```

Each destination holds the full set, encrypted with that repository's key, so
any one destination is enough to rebuild everything.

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
-- Each device's public key, trusted the first time it is seen.
CREATE TABLE device_key (
    device          TEXT    PRIMARY KEY,
    public          BLOB    NOT NULL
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

### Built: the setup and its settings (M5)

Each table starts with its writer, as above, so checkpoints and the "a
device changes only its own rows" check work unchanged. Only the
administrator's `member` rows count
([ADR 0011](adr/0011-joining-members-and-settings.md)).

```sql
-- The setup's members, as the administrator lists them.
CREATE TABLE member (
    device          TEXT    NOT NULL,     -- the administrator who wrote it
    member          TEXT    NOT NULL,
    public          BLOB    NOT NULL,     -- Ed25519, checks the member's records
    role            TEXT    NOT NULL,     -- administrator | member
    added_at        INTEGER NOT NULL,
    removed_at      INTEGER,
    removed_after   INTEGER,              -- its last record that counts
    PRIMARY KEY (device, member)
) WITHOUT ROWID;
-- Each device's latest edit of each config file. Settings stay TOML
-- (comments, toml_edit); a row carries a whole file.
CREATE TABLE config_edit (
    device          TEXT    NOT NULL,     -- who edited
    scope           TEXT    NOT NULL,     -- whose config file
    path            TEXT    NOT NULL,     -- "sietch.toml", "conf.d/rules.toml"
    edited_at       INTEGER NOT NULL,
    text            TEXT,                 -- NULL: the file was removed
    PRIMARY KEY (device, scope, path)
) WITHOUT ROWID;
-- When the administrator last cleaned up a member's plan.
CREATE TABLE cleanup (
    device          TEXT    NOT NULL,     -- the administrator
    member          TEXT    NOT NULL,
    plan            TEXT    NOT NULL,
    cleaned_at      INTEGER NOT NULL,
    PRIMARY KEY (device, member, plan)
) WITHOUT ROWID;
```

The edit of a device's file that holds is the newest of the device's own and
the administrator's (equal times go to the greater editor id), so two edits
end the same everywhere. A device publishes its files when they change and
writes the edits that hold, if its config still loads with them.

Bookkeeping that is never in a record:

```sql
-- The administrator's id and key (pinned from the invite), and the join
-- proof this device publishes until it is a member.
CREATE TABLE setup (key TEXT PRIMARY KEY, value BLOB NOT NULL);
-- On the administrator: invites not yet used, with their one-time secret.
CREATE TABLE invite (member TEXT PRIMARY KEY, secret BLOB NOT NULL,
                     created_at INTEGER NOT NULL);
-- This device's config files as it last published or wrote them.
CREATE TABLE config_seen (path TEXT PRIMARY KEY, text TEXT NOT NULL);
```

People (who owns which device) are left for the web UI.

### Later: written by each device

```sql
-- Files this device holds as copies of another device's files. The scanner
-- leaves them out of the device's own backups.
CREATE TABLE received (
    device          TEXT NOT NULL,
    path            TEXT NOT NULL,
    from_device     TEXT NOT NULL,
    from_plan       TEXT NOT NULL,
    from_path       TEXT NOT NULL,
    from_run        INTEGER NOT NULL,
    PRIMARY KEY (device, path)
) WITHOUT ROWID;

-- Things a person should see: failures, held backups, a full disk.
CREATE TABLE alert (
    device          TEXT NOT NULL,
    alert           INTEGER NOT NULL,
    raised_at       INTEGER NOT NULL,
    kind            TEXT NOT NULL,        -- failed | stale | held | disk_full | ...
    message         TEXT NOT NULL,
    resolved_at     INTEGER,
    PRIMARY KEY (device, alert)
) WITHOUT ROWID;
```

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

- A device publishes its public key as `sietch/<device>/device.pub`, and
  checks its own records against its own key.
- Before a setup has an administrator (M4), others trust a key the first
  time they see it and refuse a different one after.
- Once it has one (M5), a device reads the administrator's records first.
  The administrator's key is pinned from the invite. Every other device's
  records are checked against the key in the administrator's `member` rows.
  A device not on the list is ignored, and a removed device's records after
  `removed_after` don't count. `sietch sync` reports both as ignored, not as
  problems.
- A joining device publishes `sietch/<device>/join`, an HMAC of its id and
  key keyed by the invite's secret. The administrator checks it before adding
  the device.
- Revoking a removed device's storage keys comes with storage plugins (M11).

## Open questions

- **Removing old records**: records before every device's latest checkpoint
  aren't needed by anyone; the administrator's cleanup could remove them.
- **Phones** (later): a computer that backs up a phone's uploads would write
  the phone's rows; the member table would say which computer hosts it.
