//! `shared.db`: this device's copy of every device's shared rows, and the
//! records it publishes and applies ([ADR 0006](../../.workflow/decisions/adr/0006-shared-state-as-sqlite-records.md)).
//!
//! A device changes only its own rows, always through [`Shared::commit`]: the
//! changes are captured in a SQLite session and become the next record in the
//! outbox, in the same transaction. Other devices' records (and this device's
//! own, when it rebuilds) come in through [`Shared::apply`]. Both keep each
//! device's position: the last record applied and its chain hash.

use std::io::Read;
use std::path::Path;

use fallible_streaming_iterator::FallibleStreamingIterator;
use rusqlite::session::{ChangesetIter, ConflictAction, Session};
use rusqlite::types::ValueRef;
use rusqlite::{Connection, OptionalExtension, Transaction, TransactionBehavior, params};
use sietch_catalog::{
    ChainHash, ContentHash, Current, EncryptionKey, FileChanges, FileKind, Header, Hold, Kind,
    Listed, Peer, PublicKey, PublicKeys, Removed, is_checkpoint,
};
use sietch_proto::{AlertKind, CatalogEntry, Failure, FileVersion, HeldRun, RunView};
use sietch_sched::History;
use sietch_types::{ByteSize, DestinationId, DeviceId, PlanId, UnixTime};

mod alerts;
mod received;

pub use alerts::CheckStatus;
pub use received::ReceiveStatus;

/// The version of the shared tables that records carry. Tables only grow
/// (ADR 0006); a record with a newer schema is refused until sietch is
/// updated.
pub const SCHEMA: u32 = 3;

/// The shared tables, in the order a checkpoint copies them. Each one's
/// primary key starts with the device that owns the row.
const SHARED_TABLES: &[&str] = &[
    "device_status",
    "plan_status",
    "run",
    "file_version",
    "peer",
    "config_file",
    "held_run",
    "alert",
];

const MIGRATIONS: &[&str] = &[
    r"
CREATE TABLE device_status (
    device          TEXT    NOT NULL,
    seen_at         INTEGER NOT NULL,
    sietch_version  TEXT    NOT NULL,
    schema_version  INTEGER NOT NULL,
    PRIMARY KEY (device)
) WITHOUT ROWID;
CREATE TABLE plan_status (
    device          TEXT    NOT NULL,
    plan            TEXT    NOT NULL,
    last_attempt_at INTEGER,
    last_success_at INTEGER,
    failures        INTEGER NOT NULL DEFAULT 0,
    last_cleanup_at INTEGER,
    last_run        INTEGER,
    -- JSON: the last failure, while the plan is failing.
    error           TEXT,
    PRIMARY KEY (device, plan)
) WITHOUT ROWID;
CREATE TABLE run (
    device          TEXT    NOT NULL,
    run             INTEGER NOT NULL,
    plan            TEXT    NOT NULL,
    destination     TEXT    NOT NULL,
    snapshot        TEXT    NOT NULL,
    started_at      INTEGER NOT NULL,
    finished_at     INTEGER NOT NULL,
    -- ok, or partial when some files couldn't be read.
    outcome         TEXT    NOT NULL,
    files           INTEGER NOT NULL,
    bytes           INTEGER NOT NULL,
    files_new       INTEGER NOT NULL,
    files_changed   INTEGER NOT NULL,
    files_removed   INTEGER NOT NULL,
    PRIMARY KEY (device, run)
) WITHOUT ROWID;
CREATE TABLE file_version (
    device          TEXT    NOT NULL,
    plan            TEXT    NOT NULL,
    path            TEXT    NOT NULL,
    since_run       INTEGER NOT NULL,
    until_run       INTEGER,
    parent          TEXT    NOT NULL,
    kind            TEXT    NOT NULL,
    size            INTEGER NOT NULL,
    mtime           INTEGER,
    content         BLOB,
    PRIMARY KEY (device, plan, path, since_run)
) WITHOUT ROWID;
CREATE INDEX file_version_current ON file_version (device, parent) WHERE until_run IS NULL;
CREATE INDEX file_version_by_path ON file_version (device, path);

-- Not shared: where this device is in each device's records.
CREATE TABLE position (
    device          TEXT    PRIMARY KEY,
    sequence        INTEGER NOT NULL,
    chain           BLOB    NOT NULL,
    last_checkpoint INTEGER
);
-- Not shared: each device's public key, trusted the first time it's seen.
CREATE TABLE device_key (
    device          TEXT    PRIMARY KEY,
    public          BLOB    NOT NULL
);
-- Not shared: this device's records, until every destination has them. A
-- checkpoint makes the ones before it unnecessary.
CREATE TABLE outbox (
    sequence        INTEGER PRIMARY KEY,
    kind            TEXT    NOT NULL,
    created_at      INTEGER NOT NULL,
    previous        BLOB    NOT NULL,
    -- zstd-compressed patchset
    body            BLOB    NOT NULL
);
",
    r"
-- Each device's keys are in its peers' listings now.
DROP TABLE device_key;
-- The devices each device paired with, and the keys they sign and seal
-- with (ADR 0011). A removed device stays, with the last of its records
-- that counts.
CREATE TABLE peer (
    device          TEXT    NOT NULL,
    peer            TEXT    NOT NULL,
    signing         BLOB    NOT NULL,
    encryption      BLOB    NOT NULL,
    added_at        INTEGER NOT NULL,
    removed_at      INTEGER,
    removed_after   INTEGER,
    PRIMARY KEY (device, peer)
) WITHOUT ROWID;
-- Each device's config files as it last published them: read-only to every
-- other device.
CREATE TABLE config_file (
    device          TEXT    NOT NULL,
    path            TEXT    NOT NULL,
    edited_at       INTEGER NOT NULL,
    text            TEXT    NOT NULL,
    PRIMARY KEY (device, path)
) WITHOUT ROWID;

-- Not shared: small values about this device's pairing, such as the join
-- proof it publishes until the device that invited it lists it.
CREATE TABLE setup (
    key             TEXT    PRIMARY KEY,
    value           BLOB    NOT NULL
);
-- Not shared: invites this device made and that weren't used yet.
CREATE TABLE invite (
    device          TEXT    PRIMARY KEY,
    secret          BLOB    NOT NULL,
    created_at      INTEGER NOT NULL
);
-- Not shared: devices this device paired with before it could list them
-- itself, from the invite it joined with.
CREATE TABLE pin (
    device          TEXT    PRIMARY KEY,
    signing         BLOB    NOT NULL,
    encryption      BLOB    NOT NULL
);
",
    // Browsing a folder as of any run, not only the latest.
    r"
CREATE INDEX file_version_parent ON file_version (device, parent);
",
    // Receiving (M8).
    r"
-- Not shared: the copies this device's receives put here, each known by
-- the size and time it was restored with.
CREATE TABLE received (
    target          TEXT    PRIMARY KEY,
    receive         TEXT    NOT NULL,
    device          TEXT    NOT NULL,
    source          TEXT    NOT NULL,
    size            INTEGER NOT NULL,
    mtime           INTEGER
);
CREATE INDEX received_by_receive ON received (receive);
-- Not shared: how each receive went last, and the rule it went by, so a
-- changed rule runs again.
CREATE TABLE receive_status (
    receive         TEXT    PRIMARY KEY,
    device          TEXT    NOT NULL,
    rule            TEXT    NOT NULL,
    finished_at     INTEGER NOT NULL,
    seen_run        INTEGER,
    summary         TEXT,
    error           TEXT
);
",
    // Safety and notifications (M9).
    r"
-- Runs held for changing or losing a large share of their plan's files
-- (ADR 0017), until their device releases them.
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
-- Each device's problems: one per kind and subject, counted while it lasts.
CREATE TABLE alert (
    device          TEXT    NOT NULL,
    kind            TEXT    NOT NULL,
    subject         TEXT    NOT NULL,
    first_at        INTEGER NOT NULL,
    last_at         INTEGER NOT NULL,
    count           INTEGER NOT NULL,
    resolved_at     INTEGER,
    -- JSON: what went wrong, for alerts that carry it.
    error           TEXT,
    PRIMARY KEY (device, kind, subject)
) WITHOUT ROWID;
-- Not shared: the alerts this computer told its person about, by when each
-- began, so one that comes back is told again.
CREATE TABLE alert_notified (
    device          TEXT    NOT NULL,
    kind            TEXT    NOT NULL,
    subject         TEXT    NOT NULL,
    first_at        INTEGER NOT NULL,
    PRIMARY KEY (device, kind, subject)
);
-- Not shared: when this device first knew each destination and last
-- checked its repository there.
CREATE TABLE check_status (
    destination     TEXT    PRIMARY KEY,
    known_at        INTEGER NOT NULL,
    checked_at      INTEGER,
    error           TEXT
);
",
];

#[derive(Debug, thiserror::Error)]
pub enum SharedError {
    #[error("shared database: {0}")]
    Sqlite(#[from] rusqlite::Error),
    #[error(
        "shared database is from a newer sietch (schema {found}, this one knows up to {known})"
    )]
    TooNew { found: i64, known: i64 },
    #[error("shared database: a stored {what} can't be read: {problem}")]
    Corrupt { what: &'static str, problem: String },
    #[error("this device hasn't read its own records yet, so it can't write new ones")]
    NotSynced,
    #[error("{0}")]
    Refused(#[from] Refusal),
}

/// Why a record wasn't applied.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum Refusal {
    #[error(
        "it was written for schema {found}, and this sietch knows up to {known}: update sietch"
    )]
    NewerSchema { found: u32, known: u32 },
    #[error("record {expected} is missing (found {found})")]
    Gap { expected: u64, found: u64 },
    #[error("record {sequence} doesn't follow the record before it")]
    BrokenChain { sequence: u64 },
    #[error("record {sequence} is already applied")]
    AlreadyApplied { sequence: u64 },
    #[error("it changes a row of `{owner}` in `{table}`; a device may only change its own")]
    ForeignRow { table: String, owner: String },
    #[error("it changes `{0}`, which isn't a shared table")]
    UnknownTable(String),
    #[error("it doesn't fit the rows here (`{table}`)")]
    Conflict { table: String },
    #[error("its body is damaged: {0}")]
    Damaged(String),
}

/// Where this device is in one device's records.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Position {
    pub sequence: u64,
    pub chain: ChainHash,
    pub last_checkpoint: Option<u64>,
}

/// A record waiting to be published: everything but the sealing.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct OutboxRecord {
    pub header: Header,
    pub body: Vec<u8>,
}

/// One plan's history on one device.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct PlanStatus {
    pub history: History,
    pub last_success: Option<UnixTime>,
    pub last_cleanup: Option<UnixTime>,
    pub last_run: Option<u64>,
    pub error: Option<Failure>,
}

/// How a plan's run ended, for its status.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum PlanOutcome {
    Succeeded,
    Failed(Failure),
    /// Counts as an attempt, neither a success nor a failure.
    Cancelled,
}

/// A backup that made a snapshot.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct NewRun {
    pub plan: PlanId,
    pub destination: DestinationId,
    pub snapshot: String,
    pub started_at: UnixTime,
    pub finished_at: UnixTime,
    /// Some files couldn't be read.
    pub partial: bool,
}

/// What a device last said about itself.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DeviceStatus {
    pub device: DeviceId,
    pub seen_at: UnixTime,
    pub sietch_version: String,
}

pub struct Shared {
    conn: Connection,
    device: DeviceId,
    version: String,
}

fn sql_u64(value: u64) -> i64 {
    i64::try_from(value).unwrap_or(i64::MAX)
}

fn from_sql_u64(value: i64) -> u64 {
    u64::try_from(value).unwrap_or_default()
}

fn time(secs: Option<i64>) -> Option<UnixTime> {
    secs.map(UnixTime::from_secs)
}

fn chain(bytes: &[u8]) -> Result<ChainHash, SharedError> {
    bytes
        .try_into()
        .map(ChainHash)
        .map_err(|_| SharedError::Corrupt {
            what: "chain hash",
            problem: format!("{} bytes", bytes.len()),
        })
}

fn public_keys(signing: &[u8], encryption: &[u8]) -> Result<PublicKeys, SharedError> {
    let corrupt = |bytes: &[u8]| SharedError::Corrupt {
        what: "peer key",
        problem: format!("{} bytes", bytes.len()),
    };
    let signing = <[u8; 32]>::try_from(signing)
        .ok()
        .and_then(|bytes| PublicKey::from_bytes(&bytes).ok())
        .ok_or_else(|| corrupt(signing))?;
    let encryption = <[u8; 32]>::try_from(encryption)
        .map(EncryptionKey::from_bytes)
        .map_err(|_| corrupt(encryption))?;
    Ok(PublicKeys {
        signing,
        encryption,
    })
}

/// The folder a path is in: `/` for top-level paths.
fn parent(path: &str) -> &str {
    match path.rfind('/') {
        Some(0) if path.len() > 1 => "/",
        Some(at) if at > 0 => &path[..at],
        _ => "",
    }
}

fn kind_name(kind: Kind) -> &'static str {
    match kind {
        Kind::Delta => "delta",
        Kind::Checkpoint => "checkpoint",
    }
}

fn file_kind(text: &str) -> Result<FileKind, rusqlite::Error> {
    FileKind::parse(text).ok_or_else(|| {
        rusqlite::Error::FromSqlConversionFailure(
            0,
            rusqlite::types::Type::Text,
            format!("unknown file kind `{text}`").into(),
        )
    })
}

fn id<T: std::str::FromStr>(text: &str) -> Result<T, rusqlite::Error>
where
    T::Err: std::error::Error + Send + Sync + 'static,
{
    text.parse().map_err(|err| {
        rusqlite::Error::FromSqlConversionFailure(0, rusqlite::types::Type::Text, Box::new(err))
    })
}

impl Shared {
    /// Opens `shared.db` at `path` for `device`, creating it and upgrading
    /// its schema. `version` is this sietch's, for the device's status.
    pub fn open(path: &Path, device: DeviceId, version: &str) -> Result<Self, SharedError> {
        let conn = Connection::open(path)?;
        conn.pragma_update(None, "journal_mode", "WAL")?;
        conn.pragma_update(None, "synchronous", "FULL")?;
        Self::init(conn, device, version)
    }

    pub fn open_in_memory(device: DeviceId, version: &str) -> Result<Self, SharedError> {
        Self::init(Connection::open_in_memory()?, device, version)
    }

    fn init(mut conn: Connection, device: DeviceId, version: &str) -> Result<Self, SharedError> {
        // The daemon and its workers write here; a big run's catalog can take
        // a while.
        conn.busy_timeout(std::time::Duration::from_secs(60))?;
        let found: i64 = conn.pragma_query_value(None, "user_version", |row| row.get(0))?;
        let known = MIGRATIONS.len() as i64;
        if found > known {
            return Err(SharedError::TooNew { found, known });
        }
        for (index, migration) in MIGRATIONS.iter().enumerate().skip(found as usize) {
            let tx = conn.transaction()?;
            tx.execute_batch(migration)?;
            tx.pragma_update(None, "user_version", index as i64 + 1)?;
            tx.commit()?;
        }
        // Checkpoints are built in a scratch copy of the shared tables, so the
        // session that records them sees nothing but inserts.
        conn.execute_batch("ATTACH DATABASE ':memory:' AS scratch")?;
        for table in SHARED_TABLES {
            let create: String = conn.query_row(
                "SELECT sql FROM main.sqlite_schema WHERE type = 'table' AND name = ?1",
                [table],
                |row| row.get(0),
            )?;
            let create = create.replacen("CREATE TABLE ", "CREATE TABLE scratch.", 1);
            conn.execute_batch(&create)?;
        }
        Ok(Self {
            conn,
            device,
            version: version.to_owned(),
        })
    }

    pub const fn device(&self) -> &DeviceId {
        &self.device
    }

    pub fn position(&self, device: &DeviceId) -> Result<Option<Position>, SharedError> {
        position(&self.conn, device)
    }

    /// Every device this database has records from, with its position.
    pub fn positions(&self) -> Result<Vec<(DeviceId, Position)>, SharedError> {
        let mut stmt = self.conn.prepare(
            "SELECT device, sequence, chain, last_checkpoint FROM position ORDER BY device",
        )?;
        let rows = stmt
            .query_map([], |row| {
                Ok((
                    id::<DeviceId>(&row.get::<_, String>(0)?)?,
                    row.get::<_, i64>(1)?,
                    row.get::<_, Vec<u8>>(2)?,
                    row.get::<_, Option<i64>>(3)?,
                ))
            })?
            .collect::<Result<Vec<_>, _>>()?;
        rows.into_iter()
            .map(|(device, sequence, hash, last_checkpoint)| {
                Ok((
                    device,
                    Position {
                        sequence: from_sql_u64(sequence),
                        chain: chain(&hash)?,
                        last_checkpoint: last_checkpoint.map(from_sql_u64),
                    },
                ))
            })
            .collect()
    }

    /// Records that this device has no records anywhere yet: it starts its
    /// own from the first. Does nothing once it has a position.
    pub fn start_new_device(&mut self) -> Result<(), SharedError> {
        self.conn.execute(
            "INSERT INTO position (device, sequence, chain, last_checkpoint)
             VALUES (?1, 0, ?2, NULL) ON CONFLICT (device) DO NOTHING",
            params![self.device.as_str(), ChainHash::NONE.0.to_vec()],
        )?;
        Ok(())
    }

    fn setup_value(&self, key: &str) -> Result<Option<Vec<u8>>, SharedError> {
        Ok(self
            .conn
            .query_row("SELECT value FROM setup WHERE key = ?1", [key], |row| {
                row.get(0)
            })
            .optional()?)
    }

    /// What this device publishes, after joining, until the device that
    /// invited it lists it.
    pub fn join_proof(&self) -> Result<Option<[u8; 32]>, SharedError> {
        self.setup_value("join_proof")?
            .map(|bytes| {
                <[u8; 32]>::try_from(bytes.as_slice()).map_err(|_| SharedError::Corrupt {
                    what: "join proof",
                    problem: format!("{} bytes", bytes.len()),
                })
            })
            .transpose()
    }

    pub fn set_join_proof(&self, proof: Option<&[u8; 32]>) -> Result<(), SharedError> {
        match proof {
            Some(proof) => self.conn.execute(
                "INSERT INTO setup (key, value) VALUES ('join_proof', ?1)
                 ON CONFLICT (key) DO UPDATE SET value = ?1",
                [proof.to_vec()],
            ),
            None => self
                .conn
                .execute("DELETE FROM setup WHERE key = 'join_proof'", []),
        }?;
        Ok(())
    }

    /// Remembers an invite's secret until `device` joins with it. A new
    /// invite for the same device replaces the old one.
    pub fn add_invite(
        &self,
        device: &DeviceId,
        secret: &[u8; 32],
        now: UnixTime,
    ) -> Result<(), SharedError> {
        self.conn.execute(
            "INSERT INTO invite (device, secret, created_at) VALUES (?1, ?2, ?3)
             ON CONFLICT (device) DO UPDATE SET secret = ?2, created_at = ?3",
            params![device.as_str(), secret.to_vec(), now.as_secs()],
        )?;
        Ok(())
    }

    /// The secret of the invite waiting for `device`.
    pub fn invite(&self, device: &DeviceId) -> Result<Option<[u8; 32]>, SharedError> {
        let secret: Option<Vec<u8>> = self
            .conn
            .query_row(
                "SELECT secret FROM invite WHERE device = ?1",
                [device.as_str()],
                |row| row.get(0),
            )
            .optional()?;
        secret
            .map(|bytes| {
                <[u8; 32]>::try_from(bytes.as_slice()).map_err(|_| SharedError::Corrupt {
                    what: "invite secret",
                    problem: format!("{} bytes", bytes.len()),
                })
            })
            .transpose()
    }

    /// Every device with an invite waiting.
    pub fn invited(&self) -> Result<Vec<DeviceId>, SharedError> {
        let mut stmt = self
            .conn
            .prepare("SELECT device FROM invite ORDER BY device")?;
        let rows = stmt
            .query_map([], |row| id(&row.get::<_, String>(0)?))?
            .collect::<Result<Vec<_>, _>>()?;
        Ok(rows)
    }

    pub fn remove_invite(&self, device: &DeviceId) -> Result<(), SharedError> {
        self.conn
            .execute("DELETE FROM invite WHERE device = ?1", [device.as_str()])?;
        Ok(())
    }

    /// Trusts `device`'s keys before this device can list it: the device
    /// that invited it, while it joins.
    pub fn pin(&self, device: &DeviceId, keys: PublicKeys) -> Result<(), SharedError> {
        self.conn.execute(
            "INSERT INTO pin (device, signing, encryption) VALUES (?1, ?2, ?3)
             ON CONFLICT (device) DO UPDATE SET signing = ?2, encryption = ?3",
            params![
                device.as_str(),
                keys.signing.to_bytes().to_vec(),
                keys.encryption.to_bytes().to_vec()
            ],
        )?;
        Ok(())
    }

    pub fn pins(&self) -> Result<Vec<(DeviceId, PublicKeys)>, SharedError> {
        let mut stmt = self
            .conn
            .prepare("SELECT device, signing, encryption FROM pin ORDER BY device")?;
        let rows = stmt
            .query_map([], |row| {
                Ok((
                    id::<DeviceId>(&row.get::<_, String>(0)?)?,
                    row.get::<_, Vec<u8>>(1)?,
                    row.get::<_, Vec<u8>>(2)?,
                ))
            })?
            .collect::<Result<Vec<_>, _>>()?;
        rows.into_iter()
            .map(|(device, signing, encryption)| Ok((device, public_keys(&signing, &encryption)?)))
            .collect()
    }

    pub fn remove_pin(&self, device: &DeviceId) -> Result<(), SharedError> {
        self.conn
            .execute("DELETE FROM pin WHERE device = ?1", [device.as_str()])?;
        Ok(())
    }

    /// Every device's list of peers.
    pub fn peers(&self) -> Result<Vec<Peer>, SharedError> {
        let mut stmt = self.conn.prepare(
            "SELECT device, peer, signing, encryption, added_at, removed_at, removed_after
             FROM peer ORDER BY device, peer",
        )?;
        let rows = stmt
            .query_map([], |row| {
                Ok((
                    id::<DeviceId>(&row.get::<_, String>(0)?)?,
                    id::<DeviceId>(&row.get::<_, String>(1)?)?,
                    row.get::<_, Vec<u8>>(2)?,
                    row.get::<_, Vec<u8>>(3)?,
                    row.get::<_, i64>(4)?,
                    row.get::<_, Option<i64>>(5)?,
                    row.get::<_, Option<i64>>(6)?,
                ))
            })?
            .collect::<Result<Vec<_>, _>>()?;
        rows.into_iter()
            .map(
                |(by, device, signing, encryption, added_at, removed_at, after)| {
                    Ok(Peer {
                        by,
                        device,
                        keys: public_keys(&signing, &encryption)?,
                        added_at: UnixTime::from_secs(added_at),
                        removed: removed_at.map(|at| Removed {
                            at: UnixTime::from_secs(at),
                            after: after.map_or(0, from_sql_u64),
                        }),
                    })
                },
            )
            .collect()
    }

    /// `device`'s config files as it last published them: path, when, and
    /// text.
    pub fn config_files(
        &self,
        device: &DeviceId,
    ) -> Result<Vec<(String, UnixTime, String)>, SharedError> {
        let mut stmt = self.conn.prepare(
            "SELECT path, edited_at, text FROM config_file WHERE device = ?1 ORDER BY path",
        )?;
        let rows = stmt
            .query_map([device.as_str()], |row| {
                Ok((
                    row.get::<_, String>(0)?,
                    UnixTime::from_secs(row.get(1)?),
                    row.get::<_, String>(2)?,
                ))
            })?
            .collect::<Result<Vec<_>, _>>()?;
        Ok(rows)
    }

    /// Every device's status, as its latest record says.
    pub fn device_statuses(&self) -> Result<Vec<DeviceStatus>, SharedError> {
        let mut stmt = self
            .conn
            .prepare("SELECT device, seen_at, sietch_version FROM device_status ORDER BY device")?;
        let rows = stmt
            .query_map([], |row| {
                Ok(DeviceStatus {
                    device: id(&row.get::<_, String>(0)?)?,
                    seen_at: UnixTime::from_secs(row.get(1)?),
                    sietch_version: row.get(2)?,
                })
            })?
            .collect::<Result<Vec<_>, _>>()?;
        Ok(rows)
    }

    /// The plans `device` has status for.
    pub fn plans_of(&self, device: &DeviceId) -> Result<Vec<PlanId>, SharedError> {
        let mut stmt = self
            .conn
            .prepare("SELECT plan FROM plan_status WHERE device = ?1 ORDER BY plan")?;
        let rows = stmt
            .query_map([device.as_str()], |row| id(&row.get::<_, String>(0)?))?
            .collect::<Result<Vec<_>, _>>()?;
        Ok(rows)
    }

    /// Changes this device's rows with `change`, and makes the changes its
    /// next record, all in one transaction. The device's status is touched
    /// in every record, so the latest one says when it was last seen.
    /// Returns what `change` returned, and the record's sequence, or `None`
    /// when nothing changed.
    pub fn commit<T>(
        &mut self,
        now: UnixTime,
        change: impl FnOnce(&Writer<'_>) -> Result<T, SharedError>,
    ) -> Result<(T, Option<u64>), SharedError> {
        let tx = self
            .conn
            .transaction_with_behavior(TransactionBehavior::Immediate)?;
        let Some(at) = position(&tx, &self.device)? else {
            return Err(SharedError::NotSynced);
        };
        let mut session = Session::new(&tx)?;
        for table in SHARED_TABLES {
            session.attach(Some(*table))?;
        }
        let writer = Writer {
            tx: &tx,
            device: &self.device,
        };
        let value = change(&writer)?;
        tx.execute(
            "INSERT INTO device_status (device, seen_at, sietch_version, schema_version)
             VALUES (?1, ?2, ?3, ?4)
             ON CONFLICT (device) DO UPDATE SET seen_at = ?2, sietch_version = ?3,
                                                schema_version = ?4
             -- The session would record an update even when nothing changes.
             WHERE seen_at != ?2 OR sietch_version != ?3 OR schema_version != ?4",
            params![self.device.as_str(), now.as_secs(), self.version, SCHEMA],
        )?;
        let sequence = at.sequence + 1;
        let kind = if is_checkpoint(sequence, at.last_checkpoint) {
            Kind::Checkpoint
        } else {
            Kind::Delta
        };
        let patchset = match kind {
            Kind::Delta => {
                let mut out = Vec::new();
                session.patchset_strm(&mut out)?;
                if session.is_empty() {
                    drop(session);
                    tx.commit()?;
                    return Ok((value, None));
                }
                out
            }
            Kind::Checkpoint => checkpoint(&tx, &self.device)?,
        };
        drop(session);
        let body = zstd::encode_all(&patchset[..], 3).map_err(|err| SharedError::Corrupt {
            what: "record body",
            problem: err.to_string(),
        })?;
        let header = Header {
            schema: SCHEMA,
            kind,
            device: self.device.clone(),
            sequence,
            created_at: now,
            previous: at.chain,
        };
        tx.execute(
            "INSERT INTO outbox (sequence, kind, created_at, previous, body)
             VALUES (?1, ?2, ?3, ?4, ?5)",
            params![
                sql_u64(sequence),
                kind_name(kind),
                now.as_secs(),
                at.chain.0.to_vec(),
                body
            ],
        )?;
        let last_checkpoint = if kind == Kind::Checkpoint {
            // Everything before a checkpoint is in it.
            tx.execute(
                "DELETE FROM outbox WHERE sequence < ?1",
                [sql_u64(sequence)],
            )?;
            Some(sequence)
        } else {
            at.last_checkpoint
        };
        set_position(
            &tx,
            &self.device,
            Position {
                sequence,
                chain: header.chain(&body),
                last_checkpoint,
            },
        )?;
        tx.commit()?;
        Ok((value, Some(sequence)))
    }

    /// This device's records from `sequence` on, oldest first.
    pub fn outbox(&self, from: u64) -> Result<Vec<OutboxRecord>, SharedError> {
        let mut stmt = self.conn.prepare(
            "SELECT sequence, kind, created_at, previous, body FROM outbox
             WHERE sequence >= ?1 ORDER BY sequence",
        )?;
        let rows = stmt
            .query_map([sql_u64(from)], |row| {
                Ok((
                    row.get::<_, i64>(0)?,
                    row.get::<_, String>(1)?,
                    row.get::<_, i64>(2)?,
                    row.get::<_, Vec<u8>>(3)?,
                    row.get::<_, Vec<u8>>(4)?,
                ))
            })?
            .collect::<Result<Vec<_>, _>>()?;
        rows.into_iter()
            .map(|(sequence, kind, created_at, previous, body)| {
                Ok(OutboxRecord {
                    header: Header {
                        schema: SCHEMA,
                        kind: if kind == "checkpoint" {
                            Kind::Checkpoint
                        } else {
                            Kind::Delta
                        },
                        device: self.device.clone(),
                        sequence: from_sql_u64(sequence),
                        created_at: UnixTime::from_secs(created_at),
                        previous: chain(&previous)?,
                    },
                    body,
                })
            })
            .collect()
    }

    /// Applies a record whose signature has been checked. A delta must
    /// follow the device's last record; a checkpoint replaces all its rows,
    /// wherever this database was.
    pub fn apply(&mut self, header: &Header, body: &[u8]) -> Result<(), SharedError> {
        if header.schema > SCHEMA {
            return Err(Refusal::NewerSchema {
                found: header.schema,
                known: SCHEMA,
            }
            .into());
        }
        let tx = self
            .conn
            .transaction_with_behavior(TransactionBehavior::Immediate)?;
        let at = position(&tx, &header.device)?;
        let next = at.map_or(1, |at| at.sequence + 1);
        match (header.kind, at) {
            (_, Some(at)) if header.sequence <= at.sequence => {
                return Err(Refusal::AlreadyApplied {
                    sequence: header.sequence,
                }
                .into());
            }
            (Kind::Delta, _) if header.sequence != next => {
                return Err(Refusal::Gap {
                    expected: next,
                    found: header.sequence,
                }
                .into());
            }
            (Kind::Delta, None) => {
                return Err(Refusal::Gap {
                    expected: 1,
                    found: header.sequence,
                }
                .into());
            }
            _ => {}
        }
        // Right after the record before, the chain must continue; a
        // checkpoint further on starts it again.
        if let Some(at) = at
            && header.sequence == at.sequence + 1
            && header.previous != at.chain
        {
            return Err(Refusal::BrokenChain {
                sequence: header.sequence,
            }
            .into());
        }
        let patchset = zstd::decode_all(body).map_err(|err| Refusal::Damaged(err.to_string()))?;
        check_rows(&patchset, &header.device, header.kind)?;
        if header.kind == Kind::Checkpoint {
            for table in SHARED_TABLES {
                tx.execute(
                    &format!("DELETE FROM main.{table} WHERE device = ?1"),
                    [header.device.as_str()],
                )?;
            }
        }
        let conflict = std::sync::Arc::new(std::sync::Mutex::new(None));
        let seen = std::sync::Arc::clone(&conflict);
        let mut input: &[u8] = &patchset;
        let applied = tx.apply_strm(&mut input, None::<fn(&str) -> bool>, move |_, item| {
            if let (Ok(op), Ok(mut seen)) = (item.op(), seen.lock()) {
                *seen = Some(op.table_name().to_owned());
            }
            ConflictAction::SQLITE_CHANGESET_ABORT
        });
        if let Err(err) = applied {
            let table = conflict.lock().ok().and_then(|mut table| table.take());
            return Err(match table {
                Some(table) => Refusal::Conflict { table }.into(),
                None => err.into(),
            });
        }
        let last_checkpoint = match header.kind {
            Kind::Checkpoint => Some(header.sequence),
            Kind::Delta => at.and_then(|at| at.last_checkpoint),
        };
        set_position(
            &tx,
            &header.device,
            Position {
                sequence: header.sequence,
                chain: header.chain(body),
                last_checkpoint,
            },
        )?;
        tx.commit()?;
        Ok(())
    }

    pub fn plan_status(&self, device: &DeviceId, plan: &PlanId) -> Result<PlanStatus, SharedError> {
        let row = self
            .conn
            .query_row(
                "SELECT last_attempt_at, last_success_at, failures, last_cleanup_at, last_run, error
                 FROM plan_status WHERE device = ?1 AND plan = ?2",
                params![device.as_str(), plan.as_str()],
                |row| {
                    Ok((
                        row.get::<_, Option<i64>>(0)?,
                        row.get::<_, Option<i64>>(1)?,
                        row.get::<_, u32>(2)?,
                        row.get::<_, Option<i64>>(3)?,
                        row.get::<_, Option<i64>>(4)?,
                        row.get::<_, Option<String>>(5)?,
                    ))
                },
            )
            .optional()?;
        let Some((attempt, success, failures, cleanup, last_run, error)) = row else {
            return Ok(PlanStatus::default());
        };
        let error = error
            .map(|error| serde_json::from_str(&error))
            .transpose()
            .map_err(|err| SharedError::Corrupt {
                what: "plan error",
                problem: err.to_string(),
            })?;
        Ok(PlanStatus {
            history: History {
                last_attempt: time(attempt),
                failures,
            },
            last_success: time(success),
            last_cleanup: time(cleanup),
            last_run: last_run.map(from_sql_u64),
            error,
        })
    }

    /// The current versions of `plan`'s paths on this device: what its next
    /// run is compared with.
    pub fn current_versions(&self, plan: &PlanId) -> Result<Vec<Current>, SharedError> {
        let mut stmt = self.conn.prepare(
            "SELECT path, since_run, kind, size, mtime, content FROM file_version
             WHERE device = ?1 AND plan = ?2 AND until_run IS NULL",
        )?;
        let rows = stmt
            .query_map(params![self.device.as_str(), plan.as_str()], |row| {
                let content: Option<Vec<u8>> = row.get(5)?;
                Ok(Current {
                    since_run: from_sql_u64(row.get(1)?),
                    version: Listed {
                        path: row.get(0)?,
                        kind: file_kind(&row.get::<_, String>(2)?)?,
                        size: from_sql_u64(row.get(3)?),
                        mtime: time(row.get(4)?),
                        content: content
                            .and_then(|c| <[u8; 32]>::try_from(c).ok())
                            .map(ContentHash),
                    },
                })
            })?
            .collect::<Result<Vec<_>, _>>()?;
        Ok(rows)
    }

    /// Latest committed file observations for the local change scan.
    pub fn live_baseline(&self) -> Result<Vec<CatalogEntry>, SharedError> {
        let mut stmt = self.conn.prepare(&format!(
            "{ENTRY_COLUMNS} WHERE f.device = ?1 AND f.until_run IS NULL ORDER BY f.path, f.plan"
        ))?;
        let rows = stmt
            .query_map([self.device.as_str()], catalog_entry)?
            .collect::<Result<Vec<_>, _>>()?;
        Ok(rows)
    }

    /// What the latest runs of `device` hold directly inside `folder`,
    /// sorted by path, then plan.
    pub fn ls(
        &self,
        device: &DeviceId,
        folder: &str,
        plan: Option<&PlanId>,
    ) -> Result<Vec<CatalogEntry>, SharedError> {
        let mut stmt = self.conn.prepare(&format!(
            "{ENTRY_COLUMNS}
             WHERE f.device = ?1 AND f.parent = ?2 AND f.until_run IS NULL
               AND (?3 IS NULL OR f.plan = ?3)
             ORDER BY f.path, f.plan"
        ))?;
        let rows = stmt
            .query_map(
                params![device.as_str(), folder, plan.map(PlanId::as_str)],
                catalog_entry,
            )?
            .collect::<Result<Vec<_>, _>>()?;
        Ok(rows)
    }

    /// What `device`'s run `run` held directly inside `folder`, sorted by
    /// path. `None` if there is no such run.
    pub fn ls_at(
        &self,
        device: &DeviceId,
        folder: &str,
        run: u64,
    ) -> Result<Option<Vec<CatalogEntry>>, SharedError> {
        let Some(at) = self.run(device, run)? else {
            return Ok(None);
        };
        let mut stmt = self.conn.prepare(&format!(
            "{ENTRY_COLUMNS}
             WHERE f.device = ?1 AND f.parent = ?2 AND f.plan = ?3
               AND f.since_run <= ?4 AND (f.until_run IS NULL OR f.until_run > ?4)
             ORDER BY f.path"
        ))?;
        let rows = stmt
            .query_map(
                params![device.as_str(), folder, at.plan.as_str(), sql_u64(run)],
                catalog_entry,
            )?
            .collect::<Result<Vec<_>, _>>()?;
        Ok(Some(rows))
    }

    /// Every version of `path` on `device`, oldest first.
    pub fn history(
        &self,
        device: &DeviceId,
        path: &str,
        plan: Option<&PlanId>,
    ) -> Result<Vec<FileVersion>, SharedError> {
        let mut stmt = self.conn.prepare(&format!(
            "{VERSION_COLUMNS}
             WHERE f.device = ?1 AND f.path = ?2 AND (?3 IS NULL OR f.plan = ?3)
             ORDER BY f.since_run, f.plan"
        ))?;
        let rows = stmt
            .query_map(
                params![device.as_str(), path, plan.map(PlanId::as_str)],
                file_version,
            )?
            .collect::<Result<Vec<_>, _>>()?;
        Ok(rows)
    }

    /// The versions `device`'s run `run` held of `path` and everything
    /// below it, sorted by path. `None` if there is no such run.
    pub fn versions_at(
        &self,
        device: &DeviceId,
        run: u64,
        path: &str,
    ) -> Result<Option<Vec<FileVersion>>, SharedError> {
        let Some(at) = self.run(device, run)? else {
            return Ok(None);
        };
        // Below `/` is everything; below `/a` is `/a/...`, not `/ab`.
        let below = if path == "/" {
            "/".to_owned()
        } else {
            format!("{path}/")
        };
        let mut stmt = self.conn.prepare(&format!(
            "{VERSION_COLUMNS}
             WHERE f.device = ?1 AND f.plan = ?2
               AND (f.path = ?3 OR substr(f.path, 1, length(?4)) = ?4)
               AND f.since_run <= ?5 AND (f.until_run IS NULL OR f.until_run > ?5)
             ORDER BY f.path"
        ))?;
        let rows = stmt
            .query_map(
                params![device.as_str(), at.plan.as_str(), path, below, sql_u64(run)],
                file_version,
            )?
            .collect::<Result<Vec<_>, _>>()?;
        Ok(Some(rows))
    }

    /// `device`'s runs, newest first; only `plan`'s if given.
    pub fn runs(
        &self,
        device: &DeviceId,
        plan: Option<&PlanId>,
    ) -> Result<Vec<RunView>, SharedError> {
        let mut stmt = self.conn.prepare(&format!(
            "{RUN_COLUMNS} WHERE device = ?1 AND (?2 IS NULL OR plan = ?2) ORDER BY run DESC"
        ))?;
        let rows = stmt
            .query_map(params![device.as_str(), plan.map(PlanId::as_str)], run_view)?
            .collect::<Result<Vec<_>, _>>()?;
        Ok(rows)
    }

    /// One of `device`'s runs.
    pub fn run(&self, device: &DeviceId, run: u64) -> Result<Option<RunView>, SharedError> {
        Ok(self
            .conn
            .query_row(
                &format!("{RUN_COLUMNS} WHERE device = ?1 AND run = ?2"),
                params![device.as_str(), sql_u64(run)],
                run_view,
            )
            .optional()?)
    }
}

const ENTRY_COLUMNS: &str =
    "SELECT f.plan, f.path, f.kind, f.size, f.mtime, f.since_run, r.started_at, r.destination
     FROM file_version f JOIN run r ON r.device = f.device AND r.run = f.since_run";

fn catalog_entry(row: &rusqlite::Row<'_>) -> rusqlite::Result<CatalogEntry> {
    Ok(CatalogEntry {
        plan: id(&row.get::<_, String>(0)?)?,
        destination: id(&row.get::<_, String>(7)?)?,
        path: row.get(1)?,
        kind: file_kind(&row.get::<_, String>(2)?)?,
        size: ByteSize::from_bytes(from_sql_u64(row.get(3)?)),
        mtime: time(row.get(4)?),
        since_run: from_sql_u64(row.get(5)?),
        since: UnixTime::from_secs(row.get(6)?),
    })
}

const VERSION_COLUMNS: &str =
    "SELECT f.plan, f.path, f.kind, f.size, f.mtime, f.content, f.since_run, r.started_at,
            r.snapshot, f.until_run, u.started_at, r.destination
     FROM file_version f
     JOIN run r ON r.device = f.device AND r.run = f.since_run
     LEFT JOIN run u ON u.device = f.device AND u.run = f.until_run";

fn file_version(row: &rusqlite::Row<'_>) -> rusqlite::Result<FileVersion> {
    let content: Option<Vec<u8>> = row.get(5)?;
    Ok(FileVersion {
        plan: id(&row.get::<_, String>(0)?)?,
        path: row.get(1)?,
        kind: file_kind(&row.get::<_, String>(2)?)?,
        size: ByteSize::from_bytes(from_sql_u64(row.get(3)?)),
        mtime: time(row.get(4)?),
        content: content.map(hex_string),
        since_run: from_sql_u64(row.get(6)?),
        since: UnixTime::from_secs(row.get(7)?),
        snapshot: row.get(8)?,
        destination: id(&row.get::<_, String>(11)?)?,
        until_run: row.get::<_, Option<i64>>(9)?.map(from_sql_u64),
        until: time(row.get(10)?),
    })
}

// Runs with whether each is held: a subquery, so callers filter on `device`
// and `plan` as they would on `run`.
const RUN_COLUMNS: &str = "SELECT run, plan, destination, snapshot, started_at, finished_at,
            outcome, files, bytes, files_new, files_changed, files_removed,
            held, held_changed, held_removed, held_before, released_at
     FROM (SELECT r.*, h.run IS NOT NULL AS held, h.files_changed AS held_changed,
                  h.files_removed AS held_removed, h.files_before AS held_before,
                  h.released_at
           FROM run r LEFT JOIN held_run h ON h.device = r.device AND h.run = r.run)";

fn run_view(row: &rusqlite::Row<'_>) -> rusqlite::Result<RunView> {
    Ok(RunView {
        run: from_sql_u64(row.get(0)?),
        plan: id(&row.get::<_, String>(1)?)?,
        destination: id(&row.get::<_, String>(2)?)?,
        snapshot: row.get(3)?,
        started_at: UnixTime::from_secs(row.get(4)?),
        finished_at: UnixTime::from_secs(row.get(5)?),
        partial: row.get::<_, String>(6)? == "partial",
        files: from_sql_u64(row.get(7)?),
        size: ByteSize::from_bytes(from_sql_u64(row.get(8)?)),
        files_new: from_sql_u64(row.get(9)?),
        files_changed: from_sql_u64(row.get(10)?),
        files_removed: from_sql_u64(row.get(11)?),
        held: if row.get(12)? {
            Some(HeldRun {
                hold: Hold {
                    changed: from_sql_u64(row.get(13)?),
                    removed: from_sql_u64(row.get(14)?),
                    before: from_sql_u64(row.get(15)?),
                },
                released_at: row.get::<_, Option<i64>>(16)?.map(UnixTime::from_secs),
            })
        } else {
            None
        },
    })
}

fn hex_string(bytes: Vec<u8>) -> String {
    use std::fmt::Write;
    bytes.iter().fold(String::with_capacity(64), |mut out, b| {
        let _ = write!(out, "{b:02x}");
        out
    })
}

fn position(conn: &Connection, device: &DeviceId) -> Result<Option<Position>, SharedError> {
    let row = conn
        .query_row(
            "SELECT sequence, chain, last_checkpoint FROM position WHERE device = ?1",
            [device.as_str()],
            |row| {
                Ok((
                    row.get::<_, i64>(0)?,
                    row.get::<_, Vec<u8>>(1)?,
                    row.get::<_, Option<i64>>(2)?,
                ))
            },
        )
        .optional()?;
    row.map(|(sequence, hash, last_checkpoint)| {
        Ok(Position {
            sequence: from_sql_u64(sequence),
            chain: chain(&hash)?,
            last_checkpoint: last_checkpoint.map(from_sql_u64),
        })
    })
    .transpose()
}

fn set_position(conn: &Connection, device: &DeviceId, at: Position) -> Result<(), SharedError> {
    conn.execute(
        "INSERT INTO position (device, sequence, chain, last_checkpoint) VALUES (?1, ?2, ?3, ?4)
         ON CONFLICT (device) DO UPDATE SET sequence = ?2, chain = ?3, last_checkpoint = ?4",
        params![
            device.as_str(),
            sql_u64(at.sequence),
            at.chain.0.to_vec(),
            at.last_checkpoint.map(sql_u64)
        ],
    )?;
    Ok(())
}

/// A patchset that inserts all of `device`'s rows.
fn checkpoint(tx: &Transaction<'_>, device: &DeviceId) -> Result<Vec<u8>, SharedError> {
    for table in SHARED_TABLES {
        tx.execute(&format!("DELETE FROM scratch.{table}"), [])?;
    }
    let mut session = Session::new_with_name(tx, "scratch")?;
    for table in SHARED_TABLES {
        session.attach(Some(*table))?;
    }
    for table in SHARED_TABLES {
        tx.execute(
            &format!("INSERT INTO scratch.{table} SELECT * FROM main.{table} WHERE device = ?1"),
            [device.as_str()],
        )?;
    }
    let mut out = Vec::new();
    session.patchset_strm(&mut out)?;
    drop(session);
    for table in SHARED_TABLES {
        tx.execute(&format!("DELETE FROM scratch.{table}"), [])?;
    }
    Ok(out)
}

/// Every row a record changes must be one of the writer's, in a shared
/// table; a checkpoint only inserts.
fn check_rows(patchset: &[u8], device: &DeviceId, kind: Kind) -> Result<(), Refusal> {
    let damaged = |err: rusqlite::Error| Refusal::Damaged(err.to_string());
    let mut input: &[u8] = patchset;
    let reader: &mut dyn Read = &mut input;
    let mut items = ChangesetIter::start_strm(&reader).map_err(damaged)?;
    while let Some(item) = items.next().map_err(damaged)? {
        let op = item.op().map_err(damaged)?;
        let table = op.table_name().to_owned();
        if !SHARED_TABLES.contains(&table.as_str()) {
            return Err(Refusal::UnknownTable(table));
        }
        let insert = matches!(op.code(), rusqlite::hooks::Action::SQLITE_INSERT);
        if kind == Kind::Checkpoint && !insert {
            return Err(Refusal::Damaged(format!(
                "a checkpoint may only add rows, and it changes `{table}`"
            )));
        }
        let owner = if insert {
            item.new_value(0)
        } else {
            item.old_value(0)
        }
        .map_err(damaged)?;
        let owner = match owner {
            ValueRef::Text(text) => String::from_utf8_lossy(text).into_owned(),
            other => format!("{other:?}"),
        };
        if owner != device.as_str() {
            return Err(Refusal::ForeignRow { table, owner });
        }
    }
    Ok(())
}

/// Changes to this device's rows, inside [`Shared::commit`].
pub struct Writer<'a> {
    tx: &'a Transaction<'a>,
    device: &'a DeviceId,
}

impl Writer<'_> {
    /// Adds a run and the file versions it opened and closed. Returns the
    /// run's number: one more than the device's last.
    pub fn add_run(&self, run: &NewRun, changes: &FileChanges) -> Result<u64, SharedError> {
        let device = self.device.as_str();
        let number: i64 = self.tx.query_row(
            "SELECT COALESCE(MAX(run), 0) + 1 FROM run WHERE device = ?1",
            [device],
            |row| row.get(0),
        )?;
        let counts = changes.counts;
        self.tx.execute(
            "INSERT INTO run (device, run, plan, destination, snapshot, started_at, finished_at,
                              outcome, files, bytes, files_new, files_changed, files_removed)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12, ?13)",
            params![
                device,
                number,
                run.plan.as_str(),
                run.destination.as_str(),
                run.snapshot,
                run.started_at.as_secs(),
                run.finished_at.as_secs(),
                if run.partial { "partial" } else { "ok" },
                sql_u64(counts.files),
                sql_u64(counts.bytes),
                sql_u64(counts.files_new),
                sql_u64(counts.files_changed),
                sql_u64(counts.files_removed),
            ],
        )?;
        let mut close = self.tx.prepare(
            "UPDATE file_version SET until_run = ?1
             WHERE device = ?2 AND plan = ?3 AND path = ?4 AND since_run = ?5",
        )?;
        for (path, since) in &changes.closed {
            close.execute(params![
                number,
                device,
                run.plan.as_str(),
                path,
                sql_u64(*since)
            ])?;
        }
        let mut open = self.tx.prepare(
            "INSERT INTO file_version (device, plan, path, since_run, until_run, parent, kind,
                                       size, mtime, content)
             VALUES (?1, ?2, ?3, ?4, NULL, ?5, ?6, ?7, ?8, ?9)",
        )?;
        for version in &changes.opened {
            open.execute(params![
                device,
                run.plan.as_str(),
                version.path,
                number,
                parent(&version.path),
                version.kind.as_str(),
                sql_u64(version.size),
                version.mtime.map(UnixTime::as_secs),
                version.content.map(|c| c.0.to_vec()),
            ])?;
        }
        Ok(from_sql_u64(number))
    }

    /// Records how a run of `plan` that started at `started` ended: a
    /// success resets the failures and resolves the plan's alert, a failure
    /// adds one and raises it.
    pub fn plan_ran(
        &self,
        plan: &PlanId,
        started: UnixTime,
        outcome: &PlanOutcome,
        run: Option<u64>,
    ) -> Result<(), SharedError> {
        let at = started;
        let (device, plan, started) = (self.device.as_str(), plan.as_str(), started.as_secs());
        match outcome {
            PlanOutcome::Succeeded => {
                self.tx.execute(
                    "INSERT INTO plan_status (device, plan, last_attempt_at, last_success_at,
                                              failures, last_run, error)
                     VALUES (?1, ?2, ?3, ?3, 0, ?4, NULL)
                     ON CONFLICT (device, plan) DO UPDATE SET last_attempt_at = ?3,
                         last_success_at = ?3, failures = 0,
                         last_run = COALESCE(?4, last_run), error = NULL",
                    params![device, plan, started, run.map(sql_u64)],
                )?;
                self.resolve(AlertKind::PlanFailed, plan, at)
            }
            PlanOutcome::Failed(failure) => {
                let error = serde_json::to_string(failure).map_err(|err| SharedError::Corrupt {
                    what: "plan error",
                    problem: err.to_string(),
                })?;
                self.tx.execute(
                    "INSERT INTO plan_status (device, plan, last_attempt_at, failures, error)
                     VALUES (?1, ?2, ?3, 1, ?4)
                     ON CONFLICT (device, plan) DO UPDATE SET last_attempt_at = ?3,
                         failures = failures + 1, error = ?4",
                    params![device, plan, started, error],
                )?;
                self.raise(AlertKind::PlanFailed, plan, Some(failure), at)
            }
            PlanOutcome::Cancelled => {
                self.tx.execute(
                    "INSERT INTO plan_status (device, plan, last_attempt_at) VALUES (?1, ?2, ?3)
                     ON CONFLICT (device, plan) DO UPDATE SET last_attempt_at = ?3",
                    params![device, plan, started],
                )?;
                Ok(())
            }
        }
    }

    /// Lists `device` as paired with this one, or takes it back after a
    /// removal.
    pub fn add_peer(
        &self,
        device: &DeviceId,
        keys: PublicKeys,
        now: UnixTime,
    ) -> Result<(), SharedError> {
        let signing = keys.signing.to_bytes().to_vec();
        let encryption = keys.encryption.to_bytes().to_vec();
        self.tx.execute(
            "INSERT INTO peer (device, peer, signing, encryption, added_at)
             VALUES (?1, ?2, ?3, ?4, ?5)
             ON CONFLICT (device, peer) DO UPDATE SET signing = ?3, encryption = ?4,
                 added_at = ?5, removed_at = NULL, removed_after = NULL
             WHERE signing != ?3 OR encryption != ?4 OR removed_at IS NOT NULL",
            params![
                self.device.as_str(),
                device.as_str(),
                signing,
                encryption,
                now.as_secs()
            ],
        )?;
        Ok(())
    }

    /// Marks `device` removed: its records after `after` no longer count,
    /// and nobody trusts it again until a device pairs with it anew.
    /// Returns whether anything changed.
    pub fn remove_peer(
        &self,
        device: &DeviceId,
        keys: PublicKeys,
        now: UnixTime,
        after: u64,
    ) -> Result<bool, SharedError> {
        let changed = self.tx.execute(
            "INSERT INTO peer (device, peer, signing, encryption, added_at, removed_at,
                 removed_after)
             VALUES (?1, ?2, ?3, ?4, ?5, ?5, ?6)
             ON CONFLICT (device, peer) DO UPDATE SET removed_at = ?5, removed_after = ?6
             WHERE removed_at IS NULL",
            params![
                self.device.as_str(),
                device.as_str(),
                keys.signing.to_bytes().to_vec(),
                keys.encryption.to_bytes().to_vec(),
                now.as_secs(),
                sql_u64(after)
            ],
        )?;
        Ok(changed > 0)
    }

    /// Publishes one of this device's config files, or that it's gone.
    pub fn set_config_file(
        &self,
        path: &str,
        now: UnixTime,
        text: Option<&str>,
    ) -> Result<(), SharedError> {
        match text {
            Some(text) => self.tx.execute(
                "INSERT INTO config_file (device, path, edited_at, text) VALUES (?1, ?2, ?3, ?4)
                 ON CONFLICT (device, path) DO UPDATE SET edited_at = ?3, text = ?4
                 WHERE text != ?4",
                params![self.device.as_str(), path, now.as_secs(), text],
            ),
            None => self.tx.execute(
                "DELETE FROM config_file WHERE device = ?1 AND path = ?2",
                params![self.device.as_str(), path],
            ),
        }?;
        Ok(())
    }

    pub fn plan_cleaned_up(&self, plan: &PlanId, at: UnixTime) -> Result<(), SharedError> {
        self.tx.execute(
            "INSERT INTO plan_status (device, plan, last_cleanup_at) VALUES (?1, ?2, ?3)
             ON CONFLICT (device, plan) DO UPDATE SET last_cleanup_at = ?3",
            params![self.device.as_str(), plan.as_str(), at.as_secs()],
        )?;
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use sietch_catalog::{CHECKPOINT_EVERY, diff};

    use super::*;

    const T: i64 = 1_767_571_200;

    fn device(id: &str) -> DeviceId {
        DeviceId::new(id).unwrap()
    }

    fn plan(id: &str) -> PlanId {
        PlanId::new(id).unwrap()
    }

    fn open(id: &str) -> Shared {
        Shared::open_in_memory(device(id), "0.1.0").unwrap()
    }

    fn new_device(id: &str) -> Shared {
        let mut shared = open(id);
        shared.start_new_device().unwrap();
        shared
    }

    fn file(path: &str, content: &[u8]) -> Listed {
        Listed {
            path: path.to_owned(),
            kind: FileKind::File,
            size: content.len() as u64,
            mtime: Some(UnixTime::from_secs(T)),
            content: Some(ContentHash::of_chunks([content])),
        }
    }

    fn folder(path: &str) -> Listed {
        Listed {
            path: path.to_owned(),
            kind: FileKind::Dir,
            size: 0,
            mtime: Some(UnixTime::from_secs(T)),
            content: None,
        }
    }

    /// Backs up `listed` as a run of `docs` at `at`, the way the worker
    /// does: compare with the current versions, then commit.
    fn run(shared: &mut Shared, at: i64, listed: Vec<Listed>) -> (u64, Option<u64>) {
        let changes = diff(shared.current_versions(&plan("docs")).unwrap(), listed);
        let new = NewRun {
            plan: plan("docs"),
            destination: DestinationId::new("nas").unwrap(),
            snapshot: format!("snap{at}"),
            started_at: UnixTime::from_secs(at),
            finished_at: UnixTime::from_secs(at + 5),
            partial: false,
        };
        shared
            .commit(UnixTime::from_secs(at + 5), |writer| {
                let number = writer.add_run(&new, &changes)?;
                writer.plan_ran(
                    &plan("docs"),
                    new.started_at,
                    &PlanOutcome::Succeeded,
                    Some(number),
                )?;
                Ok(number)
            })
            .unwrap()
    }

    /// Every shared row, as text, for comparing two databases.
    fn rows(shared: &Shared) -> Vec<String> {
        let mut all = Vec::new();
        for table in SHARED_TABLES {
            let mut stmt = shared
                .conn
                .prepare(&format!("SELECT * FROM main.{table} ORDER BY 1, 2, 3, 4"))
                .unwrap_or_else(|_| {
                    shared
                        .conn
                        .prepare(&format!("SELECT * FROM main.{table} ORDER BY 1"))
                        .unwrap()
                });
            let columns = stmt.column_count();
            let mut found = stmt.query([]).unwrap();
            while let Some(row) = found.next().unwrap() {
                let values: Vec<String> = (0..columns)
                    .map(|i| format!("{:?}", row.get_ref(i).unwrap()))
                    .collect();
                all.push(format!("{table}: {}", values.join(", ")));
            }
        }
        all
    }

    /// Applies `from`'s outbox to `to`, from `sequence` on.
    fn replicate(from: &Shared, to: &mut Shared, sequence: u64) {
        for record in from.outbox(sequence).unwrap() {
            to.apply(&record.header, &record.body).unwrap();
        }
    }

    fn keys(seed: u8) -> PublicKeys {
        sietch_catalog::DeviceKey::from_seed([seed; 32]).public_keys()
    }

    #[test]
    fn peers_replicate_with_their_removals() {
        let mut laptop = new_device("laptop");
        let mut desk = new_device("desk");
        laptop
            .commit(UnixTime::from_secs(T), |writer| {
                writer.add_peer(&device("desk"), keys(2), UnixTime::from_secs(T))?;
                writer.add_peer(&device("phone"), keys(3), UnixTime::from_secs(T))
            })
            .unwrap();
        // Again: nothing changes, so no record.
        let (_, again) = laptop
            .commit(UnixTime::from_secs(T), |writer| {
                writer.add_peer(&device("desk"), keys(2), UnixTime::from_secs(T + 1))
            })
            .unwrap();
        assert_eq!(again, None);
        laptop
            .commit(UnixTime::from_secs(T + 2), |writer| {
                assert!(writer.remove_peer(
                    &device("phone"),
                    keys(3),
                    UnixTime::from_secs(T + 2),
                    7
                )?);
                assert!(!writer.remove_peer(
                    &device("phone"),
                    keys(3),
                    UnixTime::from_secs(T + 3),
                    9
                )?);
                // Never listed, removed all the same.
                writer.remove_peer(&device("tablet"), keys(4), UnixTime::from_secs(T + 2), 0)
            })
            .unwrap();
        replicate(&laptop, &mut desk, 1);
        let peers = desk.peers().unwrap();
        assert_eq!(peers, laptop.peers().unwrap());
        assert_eq!(peers.len(), 3);
        assert!(peers.iter().all(|peer| peer.by == device("laptop")));
        assert_eq!(peers[0].device, device("desk"));
        assert_eq!(peers[0].keys, keys(2));
        assert_eq!(peers[0].removed, None);
        assert_eq!(
            peers[1].removed,
            Some(Removed {
                at: UnixTime::from_secs(T + 2),
                after: 7
            })
        );
        assert_eq!(peers[2].removed.unwrap().after, 0);

        // Pairing again takes a removed device back.
        laptop
            .commit(UnixTime::from_secs(T + 5), |writer| {
                writer.add_peer(&device("phone"), keys(3), UnixTime::from_secs(T + 5))
            })
            .unwrap();
        assert_eq!(laptop.peers().unwrap()[1].removed, None);
    }

    #[test]
    fn invites_pins_and_join_proofs_stay_on_the_device() {
        let laptop = new_device("laptop");
        assert_eq!(laptop.invite(&device("desk")).unwrap(), None);
        laptop
            .add_invite(&device("desk"), &[1; 32], UnixTime::from_secs(T))
            .unwrap();
        laptop
            .add_invite(&device("desk"), &[2; 32], UnixTime::from_secs(T))
            .unwrap();
        assert_eq!(laptop.invite(&device("desk")).unwrap(), Some([2; 32]));
        assert_eq!(laptop.invited().unwrap(), [device("desk")]);
        laptop.remove_invite(&device("desk")).unwrap();
        assert!(laptop.invited().unwrap().is_empty());

        assert_eq!(laptop.join_proof().unwrap(), None);
        laptop.set_join_proof(Some(&[3; 32])).unwrap();
        assert_eq!(laptop.join_proof().unwrap(), Some([3; 32]));
        laptop.set_join_proof(None).unwrap();
        assert_eq!(laptop.join_proof().unwrap(), None);

        laptop.pin(&device("desk"), keys(2)).unwrap();
        assert_eq!(laptop.pins().unwrap(), [(device("desk"), keys(2))]);
        laptop.remove_pin(&device("desk")).unwrap();
        assert!(laptop.pins().unwrap().is_empty());
        // None of it is in a record.
        assert!(laptop.outbox(0).unwrap().is_empty());
    }

    #[test]
    fn config_files_replicate_read_only() {
        let mut laptop = new_device("laptop");
        let mut desk = new_device("desk");
        desk.commit(UnixTime::from_secs(T), |writer| {
            writer.set_config_file("sietch.toml", UnixTime::from_secs(T), Some("a"))?;
            writer.set_config_file("conf.d/x.toml", UnixTime::from_secs(T), Some("x"))
        })
        .unwrap();
        // The same text again changes nothing.
        let (_, same) = desk
            .commit(UnixTime::from_secs(T), |writer| {
                writer.set_config_file("sietch.toml", UnixTime::from_secs(T + 1), Some("a"))
            })
            .unwrap();
        assert_eq!(same, None);
        desk.commit(UnixTime::from_secs(T + 2), |writer| {
            writer.set_config_file("conf.d/x.toml", UnixTime::from_secs(T + 2), None)
        })
        .unwrap();
        replicate(&desk, &mut laptop, 1);
        assert_eq!(
            laptop.config_files(&device("desk")).unwrap(),
            [(
                "sietch.toml".to_owned(),
                UnixTime::from_secs(T),
                "a".to_owned()
            )]
        );
        assert!(laptop.config_files(&device("laptop")).unwrap().is_empty());
    }

    #[test]
    fn a_first_version_database_is_upgraded() {
        let conn = Connection::open_in_memory().unwrap();
        conn.execute_batch(MIGRATIONS[0]).unwrap();
        conn.pragma_update(None, "user_version", 1).unwrap();
        let shared = Shared::init(conn, device("desk"), "0").unwrap();
        assert!(shared.peers().unwrap().is_empty());
        assert!(shared.pins().unwrap().is_empty());
    }

    #[test]
    fn a_device_writes_nothing_before_it_knows_its_records() {
        let mut shared = open("laptop");
        let err = shared
            .commit(UnixTime::from_secs(T), |_| Ok(()))
            .unwrap_err();
        assert!(matches!(err, SharedError::NotSynced), "{err}");
    }

    #[test]
    fn another_database_applying_the_records_ends_up_the_same() {
        let mut laptop = new_device("laptop");
        let (first, sequence) = run(
            &mut laptop,
            T,
            vec![folder("/d"), file("/d/a", b"1"), file("/d/b", b"2")],
        );
        assert_eq!((first, sequence), (1, Some(1)));
        // The first record is a checkpoint; the next are deltas.
        let (second, sequence) = run(
            &mut laptop,
            T + 3600,
            vec![folder("/d"), file("/d/a", b"changed"), file("/d/c", b"3")],
        );
        assert_eq!((second, sequence), (2, Some(2)));
        let records = laptop.outbox(1).unwrap();
        let kinds: Vec<_> = records.iter().map(|r| r.header.kind).collect();
        assert_eq!(kinds, [Kind::Checkpoint, Kind::Delta]);
        assert_eq!(
            records[1].header.previous,
            records[0].header.chain(&records[0].body)
        );

        let mut desktop = new_device("desktop");
        replicate(&laptop, &mut desktop, 1);
        assert_eq!(rows(&desktop), rows(&laptop));
        assert_eq!(
            desktop.position(&device("laptop")).unwrap(),
            laptop.position(&device("laptop")).unwrap()
        );

        // What the catalog answers is the same on both.
        let ls = laptop.ls(&device("laptop"), "/d", None).unwrap();
        assert_eq!(desktop.ls(&device("laptop"), "/d", None).unwrap(), ls);
        let paths: Vec<_> = ls.iter().map(|e| (e.path.as_str(), e.since_run)).collect();
        assert_eq!(paths, [("/d/a", 2), ("/d/c", 2)]);
        let history = desktop.history(&device("laptop"), "/d/a", None).unwrap();
        assert_eq!(history.len(), 2);
        assert_eq!((history[0].since_run, history[0].until_run), (1, Some(2)));
        assert_eq!(history[0].until, Some(UnixTime::from_secs(T + 3600)));
        assert_eq!((history[1].since_run, history[1].until_run), (2, None));
        assert_eq!(history[1].snapshot, format!("snap{}", T + 3600));
        assert_ne!(history[0].content, history[1].content);
        let gone = desktop.history(&device("laptop"), "/d/b", None).unwrap();
        assert_eq!(gone[0].until_run, Some(2));
        assert_eq!(
            desktop.ls(&device("laptop"), "/", None).unwrap()[0].path,
            "/d"
        );

        let status = desktop
            .plan_status(&device("laptop"), &plan("docs"))
            .unwrap();
        assert_eq!(status.last_success, Some(UnixTime::from_secs(T + 3600)));
        assert_eq!(status.last_run, Some(2));
    }

    #[test]
    fn any_run_can_be_browsed_and_compared() {
        let mut laptop = new_device("laptop");
        let laptop_id = device("laptop");
        run(
            &mut laptop,
            T,
            vec![folder("/d"), file("/d/a", b"1"), file("/d/b", b"2")],
        );
        run(
            &mut laptop,
            T + 3600,
            vec![
                folder("/d"),
                file("/d/a", b"changed"),
                file("/d/c", b"3"),
                file("/dx", b"beside, not below"),
            ],
        );

        let runs = laptop.runs(&laptop_id, None).unwrap();
        let numbers: Vec<_> = runs.iter().map(|r| r.run).collect();
        assert_eq!(numbers, [2, 1], "newest first");
        assert_eq!(runs[1].started_at, UnixTime::from_secs(T));
        assert_eq!(runs[1].snapshot, format!("snap{T}"));
        assert!(
            laptop
                .runs(&laptop_id, Some(&plan("other")))
                .unwrap()
                .is_empty()
        );

        let names = |entries: Vec<CatalogEntry>| -> Vec<String> {
            entries.into_iter().map(|e| e.path).collect()
        };
        let first = laptop.ls_at(&laptop_id, "/d", 1).unwrap().unwrap();
        assert_eq!(names(first), ["/d/a", "/d/b"]);
        let second = laptop.ls_at(&laptop_id, "/d", 2).unwrap().unwrap();
        assert_eq!(names(second), ["/d/a", "/d/c"]);
        assert_eq!(laptop.ls_at(&laptop_id, "/d", 3).unwrap(), None);

        let below = laptop.versions_at(&laptop_id, 2, "/d").unwrap().unwrap();
        let paths: Vec<_> = below.iter().map(|v| v.path.as_str()).collect();
        assert_eq!(paths, ["/d", "/d/a", "/d/c"], "not `/dx`");
        let everything = laptop.versions_at(&laptop_id, 2, "/").unwrap().unwrap();
        assert_eq!(everything.len(), 4);
        let one = laptop.versions_at(&laptop_id, 1, "/d/a").unwrap().unwrap();
        assert_eq!(one.len(), 1);
        assert_ne!(one[0].content, below[1].content, "the first run's `/d/a`");
        assert_eq!(one[0].destination.as_str(), runs[1].destination.as_str());
    }

    #[test]
    fn a_new_reader_starts_from_the_latest_checkpoint() {
        let mut laptop = new_device("laptop");
        let mut last = 0;
        for n in 0..CHECKPOINT_EVERY + 3 {
            let at = T + 3600 * n as i64;
            let content = format!("version {n}");
            last = run(
                &mut laptop,
                at,
                vec![folder("/d"), file("/d/a", content.as_bytes())],
            )
            .1
            .unwrap();
        }
        let checkpoint = 1 + CHECKPOINT_EVERY;
        // The outbox keeps what a new destination needs, and no more.
        let outbox = laptop.outbox(0).unwrap();
        assert_eq!(outbox[0].header.sequence, checkpoint);
        assert_eq!(outbox[0].header.kind, Kind::Checkpoint);
        assert_eq!(outbox.last().unwrap().header.sequence, last);

        let mut fresh = new_device("desktop");
        replicate(&laptop, &mut fresh, checkpoint);
        assert_eq!(rows(&fresh), rows(&laptop));

        // A reader that fell behind jumps over the gap with the checkpoint.
        let mut behind = new_device("desktop");
        let records: Vec<_> = (1..=3)
            .map(|n| {
                let mut copy = new_device("laptop");
                for m in 0..n {
                    let content = format!("version {m}");
                    run(
                        &mut copy,
                        T + 3600 * m,
                        vec![folder("/d"), file("/d/a", content.as_bytes())],
                    );
                }
                copy.outbox(n as u64).unwrap().pop().unwrap()
            })
            .collect();
        for record in &records {
            behind.apply(&record.header, &record.body).unwrap();
        }
        replicate(&laptop, &mut behind, checkpoint);
        assert_eq!(rows(&behind), rows(&laptop));
    }

    #[test]
    fn records_out_of_order_or_again_are_refused() {
        let mut laptop = new_device("laptop");
        for n in 0..3 {
            let content = format!("v{n}");
            run(&mut laptop, T + n, vec![file("/a", content.as_bytes())]);
        }
        let records = laptop.outbox(1).unwrap();
        let mut reader = new_device("desktop");
        let refusal = |result: Result<(), SharedError>| match result.unwrap_err() {
            SharedError::Refused(refusal) => refusal,
            other => panic!("not a refusal: {other}"),
        };

        // A delta can't come first.
        assert_eq!(
            refusal(reader.apply(&records[1].header, &records[1].body)),
            Refusal::Gap {
                expected: 1,
                found: 2
            }
        );
        reader.apply(&records[0].header, &records[0].body).unwrap();
        assert_eq!(
            refusal(reader.apply(&records[2].header, &records[2].body)),
            Refusal::Gap {
                expected: 2,
                found: 3
            }
        );
        assert_eq!(
            refusal(reader.apply(&records[0].header, &records[0].body)),
            Refusal::AlreadyApplied { sequence: 1 }
        );
        // The right sequence, but not the record that followed.
        let mut swapped = records[1].header.clone();
        swapped.previous = ChainHash([7; 32]);
        assert_eq!(
            refusal(reader.apply(&swapped, &records[1].body)),
            Refusal::BrokenChain { sequence: 2 }
        );
        let mut newer = records[1].header.clone();
        newer.schema = SCHEMA + 1;
        assert_eq!(
            refusal(reader.apply(&newer, &records[1].body)),
            Refusal::NewerSchema {
                found: SCHEMA + 1,
                known: SCHEMA
            }
        );
        assert!(matches!(
            refusal(reader.apply(&records[1].header, b"not zstd")),
            Refusal::Damaged(_)
        ));
        // Nothing refused changed anything.
        reader.apply(&records[1].header, &records[1].body).unwrap();
        reader.apply(&records[2].header, &records[2].body).unwrap();
        assert_eq!(rows(&reader), rows(&laptop));
    }

    #[test]
    fn a_device_may_only_change_its_own_rows() {
        let mut desktop = new_device("desktop");
        run(&mut desktop, T, vec![file("/a", b"x")]);
        let record = desktop.outbox(1).unwrap().remove(0);
        // The desktop's rows, passed off as the laptop's.
        let mut forged = record.header.clone();
        forged.device = device("laptop");
        let mut reader = new_device("phone");
        let err = reader.apply(&forged, &record.body).unwrap_err();
        assert!(
            matches!(&err, SharedError::Refused(Refusal::ForeignRow { owner, .. }) if owner == "desktop"),
            "{err}"
        );
        assert!(rows(&reader).is_empty());
    }

    #[test]
    fn nothing_new_makes_no_record() {
        let mut laptop = new_device("laptop");
        let at = UnixTime::from_secs(T);
        assert_eq!(laptop.commit(at, |_| Ok(())).unwrap().1, Some(1));
        assert_eq!(laptop.commit(at, |_| Ok(())).unwrap().1, None);
        // A later time is news: the device was seen.
        assert_eq!(
            laptop
                .commit(UnixTime::from_secs(T + 1), |_| Ok(()))
                .unwrap()
                .1,
            Some(2)
        );
    }

    #[test]
    fn plan_status_follows_outcomes() {
        let mut laptop = new_device("laptop");
        let docs = plan("docs");
        let failure = Failure::new("the disk is full");
        let at = |n| UnixTime::from_secs(T + n);
        laptop
            .commit(at(0), |w| {
                w.plan_ran(&docs, at(0), &PlanOutcome::Failed(failure.clone()), None)
            })
            .unwrap();
        laptop
            .commit(at(1), |w| {
                w.plan_ran(&docs, at(1), &PlanOutcome::Failed(failure.clone()), None)
            })
            .unwrap();
        let status = laptop.plan_status(&device("laptop"), &docs).unwrap();
        assert_eq!(status.history.failures, 2);
        assert_eq!(status.error, Some(failure));
        assert_eq!(status.last_success, None);
        laptop
            .commit(at(2), |w| {
                w.plan_ran(&docs, at(2), &PlanOutcome::Cancelled, None)
            })
            .unwrap();
        laptop
            .commit(at(3), |w| {
                w.plan_ran(&docs, at(3), &PlanOutcome::Succeeded, Some(7))
            })
            .unwrap();
        laptop
            .commit(at(4), |w| w.plan_cleaned_up(&docs, at(4)))
            .unwrap();
        let status = laptop.plan_status(&device("laptop"), &docs).unwrap();
        assert_eq!(status.history.failures, 0);
        assert_eq!(status.history.last_attempt, Some(at(3)));
        assert_eq!(
            (status.last_success, status.last_cleanup),
            (Some(at(3)), Some(at(4)))
        );
        assert_eq!((status.last_run, status.error), (Some(7), None));
    }

    #[test]
    fn parents_of_paths() {
        assert_eq!(parent("/home/u/a"), "/home/u");
        assert_eq!(parent("/home"), "/");
        assert_eq!(parent("/"), "");
    }
}
