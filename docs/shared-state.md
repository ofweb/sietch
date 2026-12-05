# Shared state

> **Status: draft.** The mechanism is decided in
> [ADR 0006](adr/0006-shared-state-as-sqlite-records.md); the tables below are a
> first draft to argue about, not a schema yet.

Every device keeps a copy of what every device has, how each device is doing,
and the settings, in `shared.db`. Devices publish their changes as **records**
in the storage, and apply each other's records. This page describes the
tables, the record files, and how a device syncs.

## Where it lives

```
<repository>/                  restic repository (config, keys, data, index, snapshots)
<repository>/sietch/
    laptop/                    records written by the laptop
        0000000000000001.rec
        0000000000000002.rec
        ...
        0000000000000040.rec   a checkpoint: all the laptop's rows
    desktop/
        ...
```

Each destination holds the full set, encrypted with that repository's key, so
any one destination is enough to rebuild everything.

## Tables

Every table is `WITHOUT ROWID` with an explicit primary key (sessions need
one). Times are Unix seconds. Paths are absolute, as on the device.

### Written by the administrator (settings)

Changesets, several writers, the newer `(edited_at, edited_by)` wins.

```sql
CREATE TABLE person (
    person      TEXT PRIMARY KEY,         -- "anna"
    name        TEXT NOT NULL,            -- "Anna"
    edited_at   INTEGER NOT NULL,
    edited_by   TEXT NOT NULL             -- device id
) WITHOUT ROWID;

CREATE TABLE member (
    device      TEXT PRIMARY KEY,         -- "anna-phone"
    person      TEXT NOT NULL,
    name        TEXT NOT NULL,            -- "Anna's phone"
    kind        TEXT NOT NULL,            -- computer | phone
    role        TEXT NOT NULL,            -- admin | member
    hosted_by   TEXT,                     -- for a phone: the computer that writes its rows
    public_key  BLOB NOT NULL,            -- Ed25519, checks the device's records
    added_at    INTEGER NOT NULL,
    removed_at  INTEGER,                  -- records after this are ignored
    edited_at   INTEGER NOT NULL,
    edited_by   TEXT NOT NULL
) WITHOUT ROWID;

-- Settings stay TOML (comments, git history, toml_edit). A record carries
-- whole files; the device writes them into its config folder and commits.
CREATE TABLE config_file (
    scope       TEXT NOT NULL,            -- "shared" or a device id
    path        TEXT NOT NULL,            -- relative to the config folder: "sietch.toml", "conf.d/rules.toml"
    text        TEXT NOT NULL,
    edited_at   INTEGER NOT NULL,
    edited_by   TEXT NOT NULL,
    PRIMARY KEY (scope, path)
) WITHOUT ROWID;
```

A device may also write `config_file` rows for its own scope (someone edits
rules on the laptop itself). The administrator's devices may write any row.

### Written by each device

Patchsets, one writer per row.

```sql
-- How the device is doing. Replaced on every heartbeat.
CREATE TABLE device_status (
    device          TEXT PRIMARY KEY,
    seen_at         INTEGER NOT NULL,
    sietch_version  TEXT NOT NULL,
    schema_version  INTEGER NOT NULL,
    state           TEXT NOT NULL,        -- idle | busy | error
    message         TEXT,                 -- "Backing up Documents, 40%"
    free_bytes      INTEGER,
    total_bytes     INTEGER,
    config_revision TEXT                  -- the config commit it runs
) WITHOUT ROWID;

-- Per plan: the summary the status page shows.
CREATE TABLE plan_status (
    device          TEXT NOT NULL,
    plan            TEXT NOT NULL,
    last_attempt_at INTEGER,
    last_success_at INTEGER,
    last_run        INTEGER,
    error           TEXT,
    PRIMARY KEY (device, plan)
) WITHOUT ROWID;

-- One backup of one plan. A run is stored in every destination of the plan.
CREATE TABLE run (
    device          TEXT NOT NULL,
    run             INTEGER NOT NULL,     -- increasing per device
    plan            TEXT NOT NULL,
    started_at      INTEGER NOT NULL,
    finished_at     INTEGER,
    outcome         TEXT NOT NULL,        -- ok | partial | failed | held
    files           INTEGER,
    bytes           INTEGER,
    files_new       INTEGER,
    files_changed   INTEGER,
    files_removed   INTEGER,
    PRIMARY KEY (device, run)
) WITHOUT ROWID;

CREATE TABLE run_snapshot (
    device          TEXT NOT NULL,
    run             INTEGER NOT NULL,
    destination     TEXT NOT NULL,
    snapshot        TEXT NOT NULL,        -- the restic snapshot id in that destination
    PRIMARY KEY (device, run, destination)
) WITHOUT ROWID;

-- The catalog: every version of every file a plan backed up. A changed file
-- closes its row (until_run) and opens a new one, so the table is the history.
CREATE TABLE file_version (
    device          TEXT NOT NULL,
    plan            TEXT NOT NULL,
    path            TEXT NOT NULL,
    since_run       INTEGER NOT NULL,
    until_run       INTEGER,              -- NULL while it is the current version
    kind            TEXT NOT NULL,        -- file | dir | symlink
    size            INTEGER NOT NULL,
    mtime           INTEGER,
    content         BLOB,                 -- hash of the file's chunk ids: equal content, equal hash
    PRIMARY KEY (device, plan, path, since_run)
) WITHOUT ROWID;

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
kilobytes per day after that.

## Records

```
magic            "SIETCHR1"
header           format version, schema version, device, sequence,
                 kind (patchset | changeset | checkpoint), created_at,
                 hash of the previous record
body             zstd, then encrypted (key derived with HKDF from the
                 repository master key)
signature        Ed25519 by the writing device, over header and body
```

## Syncing

For each destination it can reach, a device:

1. Lists `sietch/` and, for each device, finds records after the last one it
   applied (kept in `local.db`). A new device starts from each device's latest
   checkpoint.
2. Downloads, checks the signature and the previous-record hash, decrypts and
   decompresses each record.
3. Checks that every row belongs to the writer (or to a phone it hosts, or is
   a settings row the writer may edit), and that the schema version is one it
   knows.
4. Applies the records in order, in one transaction per record. A gap stops
   that device's stream until the missing record appears.

Records are identical in content across destinations, so a device may read
each stream from whichever destination is reachable.

## Trust

- The administrator's public key is pinned when a device joins (in the
  invite). The `member` table, signed by the administrator, lists every
  device's public key; a device's records are checked against it.
- A removed device's records after `removed_at` are ignored, and its storage
  keys are revoked.

## Open questions

- **Status heartbeats** make a record every hour per device; checkpoints keep
  that bounded, but maybe status should be a separate stream that only keeps
  the latest.
- **The `content` hash**: rustic computes chunk ids anyway; a hash of the list
  costs nothing, but equal hashes need equal chunker parameters across
  destinations.
- **Phones hosted by a computer**: what if the phone uploads to two computers.
- **Large first records**: split by plan or by folder so a slow upload can
  resume.
