//! `shared.db`: this device's copy of every device's shared rows, and the
//! records it publishes and applies ([ADR 0006](../../docs/adr/0006-shared-state-as-sqlite-records.md)).
//!
//! A device changes only its own rows, always through [`Shared::commit`]: the
//! changes are captured in a SQLite session and become the next record in the
//! outbox, in the same transaction. Other devices' records (and this device's
//! own, when it rebuilds) come in through [`Shared::apply`]. Both keep each
//! device's position: the last record applied and its chain hash.

use std::collections::BTreeMap;
use std::io::Read;
use std::path::Path;

use fallible_streaming_iterator::FallibleStreamingIterator;
use rusqlite::session::{ChangesetIter, ConflictAction, Session};
use rusqlite::types::ValueRef;
use rusqlite::{Connection, OptionalExtension, Transaction, TransactionBehavior, params};
use sietch_catalog::{
    ChainHash, ConfigEdit, ContentHash, Current, FileChanges, FileKind, Header, Kind, Listed,
    Member, PublicKey, Removed, is_checkpoint,
};
use sietch_proto::{CatalogEntry, Failure, FileVersion};
use sietch_sched::History;
use sietch_types::{ByteSize, DestinationId, DeviceId, PlanId, Role, UnixTime};

/// The version of the shared tables that records carry. Tables only grow
/// (ADR 0006); a record with a newer schema is refused until sietch is
/// updated.
pub const SCHEMA: u32 = 2;

/// The shared tables, in the order a checkpoint copies them. Each one's
/// primary key starts with the device that owns the row.
const SHARED_TABLES: &[&str] = &[
    "device_status",
    "plan_status",
    "run",
    "file_version",
    "member",
    "config_edit",
    "cleanup",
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
-- The setup's members, as its administrator lists them: only the rows the
-- administrator writes count.
CREATE TABLE member (
    device          TEXT    NOT NULL,
    member          TEXT    NOT NULL,
    public          BLOB    NOT NULL,
    role            TEXT    NOT NULL,
    added_at        INTEGER NOT NULL,
    removed_at      INTEGER,
    -- The member's last record that counts, once it is removed.
    removed_after   INTEGER,
    PRIMARY KEY (device, member)
) WITHOUT ROWID;
-- The latest edit of one of `scope`'s config files by the device that made
-- it. `text` is NULL when the file was removed.
CREATE TABLE config_edit (
    device          TEXT    NOT NULL,
    scope           TEXT    NOT NULL,
    path            TEXT    NOT NULL,
    edited_at       INTEGER NOT NULL,
    text            TEXT,
    PRIMARY KEY (device, scope, path)
) WITHOUT ROWID;
-- When the administrator last cleaned up a member's plan.
CREATE TABLE cleanup (
    device          TEXT    NOT NULL,
    member          TEXT    NOT NULL,
    plan            TEXT    NOT NULL,
    cleaned_at      INTEGER NOT NULL,
    PRIMARY KEY (device, member, plan)
) WITHOUT ROWID;

-- Not shared: the setup this device is in (its administrator and key) and
-- what it publishes to join it.
CREATE TABLE setup (
    key             TEXT    PRIMARY KEY,
    value           BLOB    NOT NULL
);
-- Not shared: on the administrator, invites not yet used.
CREATE TABLE invite (
    member          TEXT    PRIMARY KEY,
    secret          BLOB    NOT NULL,
    created_at      INTEGER NOT NULL
);
-- Not shared: the text of each of this device's config files as it last
-- published or wrote it, to tell its own edits from others'.
CREATE TABLE config_seen (
    path            TEXT    PRIMARY KEY,
    text            TEXT    NOT NULL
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
    #[error(
        "device `{device}` signs with a different key than before: another computer may be \
         using its id"
    )]
    KeyChanged { device: DeviceId },
    #[error("this device is already in the setup administered by `{administrator}`")]
    OtherSetup { administrator: DeviceId },
    #[error("only the administrator, `{administrator}`, can do that")]
    NotAdministrator { administrator: DeviceId },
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

fn public_key(bytes: &[u8], what: &'static str) -> Result<PublicKey, SharedError> {
    <[u8; 32]>::try_from(bytes)
        .ok()
        .and_then(|bytes| PublicKey::from_bytes(&bytes).ok())
        .ok_or(SharedError::Corrupt {
            what,
            problem: format!("{} bytes", bytes.len()),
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
    /// The key `device` signs with, if it has been seen.
    pub fn device_key(&self, device: &DeviceId) -> Result<Option<PublicKey>, SharedError> {
        let bytes: Option<Vec<u8>> = self
            .conn
            .query_row(
                "SELECT public FROM device_key WHERE device = ?1",
                [device.as_str()],
                |row| row.get(0),
            )
            .optional()?;
        bytes
            .map(|bytes| {
                <[u8; 32]>::try_from(bytes.as_slice())
                    .ok()
                    .and_then(|bytes| PublicKey::from_bytes(&bytes).ok())
                    .ok_or(SharedError::Corrupt {
                        what: "device key",
                        problem: format!("{} bytes", bytes.len()),
                    })
            })
            .transpose()
    }

    /// Remembers the key `device` signs with. Once known, a device's key
    /// can't change.
    pub fn trust_device_key(&self, device: &DeviceId, key: PublicKey) -> Result<(), SharedError> {
        match self.device_key(device)? {
            Some(known) if known == key => Ok(()),
            Some(_) => Err(SharedError::KeyChanged {
                device: device.clone(),
            }),
            None => {
                self.conn.execute(
                    "INSERT INTO device_key (device, public) VALUES (?1, ?2)",
                    params![device.as_str(), key.to_bytes().to_vec()],
                )?;
                Ok(())
            }
        }
    }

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

    fn set_setup_value(&self, key: &str, value: &[u8]) -> Result<(), SharedError> {
        self.conn.execute(
            "INSERT INTO setup (key, value) VALUES (?1, ?2)
             ON CONFLICT (key) DO UPDATE SET value = ?2",
            params![key, value],
        )?;
        Ok(())
    }

    /// The setup's administrator and the key it signs with, once this device
    /// knows them.
    pub fn administrator(&self) -> Result<Option<(DeviceId, PublicKey)>, SharedError> {
        let (Some(device), Some(key)) = (
            self.setup_value("administrator")?,
            self.setup_value("administrator_key")?,
        ) else {
            return Ok(None);
        };
        let device = String::from_utf8(device)
            .ok()
            .and_then(|device| device.parse().ok())
            .ok_or(SharedError::Corrupt {
                what: "administrator",
                problem: "not a device id".to_owned(),
            })?;
        Ok(Some((device, public_key(&key, "administrator key")?)))
    }

    /// Makes `device` this setup's administrator. A setup's administrator
    /// doesn't change: naming another one is refused.
    pub fn set_administrator(&self, device: &DeviceId, key: PublicKey) -> Result<(), SharedError> {
        match self.administrator()? {
            Some((known, known_key)) if &known == device && known_key == key => Ok(()),
            Some((known, _)) => Err(SharedError::OtherSetup {
                administrator: known,
            }),
            None => {
                self.set_setup_value("administrator", device.as_str().as_bytes())?;
                self.set_setup_value("administrator_key", &key.to_bytes())
            }
        }
    }

    /// What this device publishes to join its setup, until it is a member.
    pub fn join_proof(&self) -> Result<Option<[u8; 32]>, SharedError> {
        self.setup_value("join_proof")?
            .map(|proof| {
                <[u8; 32]>::try_from(proof.as_slice()).map_err(|_| SharedError::Corrupt {
                    what: "join proof",
                    problem: format!("{} bytes", proof.len()),
                })
            })
            .transpose()
    }

    pub fn set_join_proof(&self, proof: &[u8; 32]) -> Result<(), SharedError> {
        self.set_setup_value("join_proof", proof)
    }

    /// The administrator's member list, by device: empty without an
    /// administrator.
    pub fn members(&self) -> Result<Vec<Member>, SharedError> {
        let Some((administrator, _)) = self.administrator()? else {
            return Ok(Vec::new());
        };
        self.members_listed_by(&administrator)
    }

    /// The members `device` lists, whether or not it is the administrator.
    pub fn members_listed_by(&self, device: &DeviceId) -> Result<Vec<Member>, SharedError> {
        let mut stmt = self.conn.prepare(
            "SELECT member, public, role, added_at, removed_at, removed_after FROM member
             WHERE device = ?1 ORDER BY member",
        )?;
        let rows = stmt
            .query_map([device.as_str()], |row| {
                Ok((
                    id::<DeviceId>(&row.get::<_, String>(0)?)?,
                    row.get::<_, Vec<u8>>(1)?,
                    id::<Role>(&row.get::<_, String>(2)?)?,
                    row.get::<_, i64>(3)?,
                    row.get::<_, Option<i64>>(4)?,
                    row.get::<_, Option<i64>>(5)?,
                ))
            })?
            .collect::<Result<Vec<_>, _>>()?;
        rows.into_iter()
            .map(|(device, key, role, added_at, removed_at, removed_after)| {
                Ok(Member {
                    device,
                    key: public_key(&key, "member key")?,
                    role,
                    added_at: UnixTime::from_secs(added_at),
                    removed: removed_at.map(|at| Removed {
                        at: UnixTime::from_secs(at),
                        after: removed_after.map_or(0, from_sql_u64),
                    }),
                })
            })
            .collect()
    }

    /// Remembers an invite's secret until `member` joins with it. A new
    /// invite for the same device replaces the old one.
    pub fn add_invite(
        &self,
        member: &DeviceId,
        secret: &[u8; 32],
        now: UnixTime,
    ) -> Result<(), SharedError> {
        self.conn.execute(
            "INSERT INTO invite (member, secret, created_at) VALUES (?1, ?2, ?3)
             ON CONFLICT (member) DO UPDATE SET secret = ?2, created_at = ?3",
            params![member.as_str(), secret.to_vec(), now.as_secs()],
        )?;
        Ok(())
    }

    /// The secret of the invite waiting for `member`.
    pub fn invite(&self, member: &DeviceId) -> Result<Option<[u8; 32]>, SharedError> {
        let secret: Option<Vec<u8>> = self
            .conn
            .query_row(
                "SELECT secret FROM invite WHERE member = ?1",
                [member.as_str()],
                |row| row.get(0),
            )
            .optional()?;
        secret
            .map(|secret| {
                <[u8; 32]>::try_from(secret.as_slice()).map_err(|_| SharedError::Corrupt {
                    what: "invite secret",
                    problem: format!("{} bytes", secret.len()),
                })
            })
            .transpose()
    }

    /// Every device with an invite waiting.
    pub fn invited(&self) -> Result<Vec<DeviceId>, SharedError> {
        let mut stmt = self
            .conn
            .prepare("SELECT member FROM invite ORDER BY member")?;
        let rows = stmt
            .query_map([], |row| id::<DeviceId>(&row.get::<_, String>(0)?))?
            .collect::<Result<Vec<_>, _>>()?;
        Ok(rows)
    }

    pub fn remove_invite(&self, member: &DeviceId) -> Result<(), SharedError> {
        self.conn
            .execute("DELETE FROM invite WHERE member = ?1", [member.as_str()])?;
        Ok(())
    }

    /// Every edit of `scope`'s config files, by anyone.
    pub fn config_edits(&self, scope: &DeviceId) -> Result<Vec<ConfigEdit>, SharedError> {
        let mut stmt = self.conn.prepare(
            "SELECT device, path, edited_at, text FROM config_edit WHERE scope = ?1
             ORDER BY path, device",
        )?;
        let rows = stmt
            .query_map([scope.as_str()], |row| {
                Ok(ConfigEdit {
                    editor: id(&row.get::<_, String>(0)?)?,
                    path: row.get(1)?,
                    edited_at: UnixTime::from_secs(row.get(2)?),
                    text: row.get(3)?,
                })
            })?
            .collect::<Result<Vec<_>, _>>()?;
        Ok(rows)
    }

    /// The edits of `scope`'s config files that hold, by path.
    pub fn effective_config(
        &self,
        scope: &DeviceId,
    ) -> Result<BTreeMap<String, ConfigEdit>, SharedError> {
        let administrator = self.administrator()?.map(|(device, _)| device);
        Ok(sietch_catalog::effective_config(
            scope,
            administrator.as_ref(),
            self.config_edits(scope)?,
        ))
    }

    /// This device's config files as it last published or wrote them.
    pub fn config_seen(&self) -> Result<BTreeMap<String, String>, SharedError> {
        let mut stmt = self.conn.prepare("SELECT path, text FROM config_seen")?;
        let rows = stmt
            .query_map([], |row| Ok((row.get(0)?, row.get(1)?)))?
            .collect::<Result<BTreeMap<_, _>, _>>()?;
        Ok(rows)
    }

    /// Remembers the text of one of this device's config files: `None` when
    /// it's gone.
    pub fn set_config_seen(&self, path: &str, text: Option<&str>) -> Result<(), SharedError> {
        match text {
            Some(text) => self.conn.execute(
                "INSERT INTO config_seen (path, text) VALUES (?1, ?2)
                 ON CONFLICT (path) DO UPDATE SET text = ?2",
                params![path, text],
            ),
            None => self
                .conn
                .execute("DELETE FROM config_seen WHERE path = ?1", [path]),
        }?;
        Ok(())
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

    /// When the administrator last cleaned up `member`'s `plan`.
    pub fn cleaned_up_by_administrator(
        &self,
        member: &DeviceId,
        plan: &PlanId,
    ) -> Result<Option<UnixTime>, SharedError> {
        let Some((administrator, _)) = self.administrator()? else {
            return Ok(None);
        };
        Ok(self
            .conn
            .query_row(
                "SELECT cleaned_at FROM cleanup WHERE device = ?1 AND member = ?2 AND plan = ?3",
                params![administrator.as_str(), member.as_str(), plan.as_str()],
                |row| row.get::<_, i64>(0),
            )
            .optional()?
            .map(UnixTime::from_secs))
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

    /// What the latest runs of `device` hold directly inside `folder`,
    /// sorted by path, then plan.
    pub fn ls(
        &self,
        device: &DeviceId,
        folder: &str,
        plan: Option<&PlanId>,
    ) -> Result<Vec<CatalogEntry>, SharedError> {
        let mut stmt = self.conn.prepare(
            "SELECT f.plan, f.path, f.kind, f.size, f.mtime, f.since_run, r.started_at
             FROM file_version f JOIN run r ON r.device = f.device AND r.run = f.since_run
             WHERE f.device = ?1 AND f.parent = ?2 AND f.until_run IS NULL
               AND (?3 IS NULL OR f.plan = ?3)
             ORDER BY f.path, f.plan",
        )?;
        let rows = stmt
            .query_map(
                params![device.as_str(), folder, plan.map(PlanId::as_str)],
                |row| {
                    Ok(CatalogEntry {
                        plan: id(&row.get::<_, String>(0)?)?,
                        path: row.get(1)?,
                        kind: file_kind(&row.get::<_, String>(2)?)?,
                        size: ByteSize::from_bytes(from_sql_u64(row.get(3)?)),
                        mtime: time(row.get(4)?),
                        since_run: from_sql_u64(row.get(5)?),
                        since: UnixTime::from_secs(row.get(6)?),
                    })
                },
            )?
            .collect::<Result<Vec<_>, _>>()?;
        Ok(rows)
    }

    /// Every version of `path` on `device`, oldest first.
    pub fn history(
        &self,
        device: &DeviceId,
        path: &str,
        plan: Option<&PlanId>,
    ) -> Result<Vec<FileVersion>, SharedError> {
        let mut stmt = self.conn.prepare(
            "SELECT f.plan, f.path, f.kind, f.size, f.mtime, f.content, f.since_run, r.started_at,
                    r.snapshot, f.until_run, u.started_at
             FROM file_version f
             JOIN run r ON r.device = f.device AND r.run = f.since_run
             LEFT JOIN run u ON u.device = f.device AND u.run = f.until_run
             WHERE f.device = ?1 AND f.path = ?2 AND (?3 IS NULL OR f.plan = ?3)
             ORDER BY f.since_run, f.plan",
        )?;
        let rows = stmt
            .query_map(
                params![device.as_str(), path, plan.map(PlanId::as_str)],
                |row| {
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
                        until_run: row.get::<_, Option<i64>>(9)?.map(from_sql_u64),
                        until: time(row.get(10)?),
                    })
                },
            )?
            .collect::<Result<Vec<_>, _>>()?;
        Ok(rows)
    }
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
    /// success resets the failures, a failure adds one.
    pub fn plan_ran(
        &self,
        plan: &PlanId,
        started: UnixTime,
        outcome: &PlanOutcome,
        run: Option<u64>,
    ) -> Result<(), SharedError> {
        let (device, plan, started) = (self.device.as_str(), plan.as_str(), started.as_secs());
        match outcome {
            PlanOutcome::Succeeded => self.tx.execute(
                "INSERT INTO plan_status (device, plan, last_attempt_at, last_success_at,
                                          failures, last_run, error)
                 VALUES (?1, ?2, ?3, ?3, 0, ?4, NULL)
                 ON CONFLICT (device, plan) DO UPDATE SET last_attempt_at = ?3,
                     last_success_at = ?3, failures = 0,
                     last_run = COALESCE(?4, last_run), error = NULL",
                params![device, plan, started, run.map(sql_u64)],
            ),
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
                )
            }
            PlanOutcome::Cancelled => self.tx.execute(
                "INSERT INTO plan_status (device, plan, last_attempt_at) VALUES (?1, ?2, ?3)
                 ON CONFLICT (device, plan) DO UPDATE SET last_attempt_at = ?3",
                params![device, plan, started],
            ),
        }?;
        Ok(())
    }

    /// Adds `member` to the member list this device writes, or changes its
    /// key or role. Adding a removed device again takes it back.
    pub fn add_member(
        &self,
        member: &DeviceId,
        key: PublicKey,
        role: Role,
        now: UnixTime,
    ) -> Result<(), SharedError> {
        self.tx.execute(
            "INSERT INTO member (device, member, public, role, added_at) VALUES (?1, ?2, ?3, ?4, ?5)
             ON CONFLICT (device, member) DO UPDATE SET public = ?3, role = ?4, added_at = ?5,
                 removed_at = NULL, removed_after = NULL
             WHERE public != ?3 OR role != ?4 OR removed_at IS NOT NULL",
            params![
                self.device.as_str(),
                member.as_str(),
                key.to_bytes().to_vec(),
                role.as_str(),
                now.as_secs()
            ],
        )?;
        Ok(())
    }

    /// Marks `member` removed: its records after `after` no longer count.
    /// Returns whether it was a member.
    pub fn remove_member(
        &self,
        member: &DeviceId,
        now: UnixTime,
        after: u64,
    ) -> Result<bool, SharedError> {
        let changed = self.tx.execute(
            "UPDATE member SET removed_at = ?3, removed_after = ?4
             WHERE device = ?1 AND member = ?2 AND removed_at IS NULL",
            params![
                self.device.as_str(),
                member.as_str(),
                now.as_secs(),
                sql_u64(after)
            ],
        )?;
        Ok(changed > 0)
    }

    /// Records an edit of one of `scope`'s config files.
    pub fn edit_config(
        &self,
        scope: &DeviceId,
        path: &str,
        now: UnixTime,
        text: Option<&str>,
    ) -> Result<(), SharedError> {
        self.tx.execute(
            "INSERT INTO config_edit (device, scope, path, edited_at, text)
             VALUES (?1, ?2, ?3, ?4, ?5)
             ON CONFLICT (device, scope, path) DO UPDATE SET edited_at = ?4, text = ?5",
            params![
                self.device.as_str(),
                scope.as_str(),
                path,
                now.as_secs(),
                text
            ],
        )?;
        Ok(())
    }

    /// Records that this device, the administrator, cleaned up `member`'s
    /// `plan`.
    pub fn member_cleaned_up(
        &self,
        member: &DeviceId,
        plan: &PlanId,
        at: UnixTime,
    ) -> Result<(), SharedError> {
        self.tx.execute(
            "INSERT INTO cleanup (device, member, plan, cleaned_at) VALUES (?1, ?2, ?3, ?4)
             ON CONFLICT (device, member, plan) DO UPDATE SET cleaned_at = ?4",
            params![
                self.device.as_str(),
                member.as_str(),
                plan.as_str(),
                at.as_secs()
            ],
        )?;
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

    #[test]
    fn a_device_key_is_trusted_once_and_then_held_to() {
        let shared = Shared::open_in_memory(DeviceId::new("laptop").unwrap(), "0").unwrap();
        let desk = DeviceId::new("desk").unwrap();
        let key = sietch_catalog::DeviceKey::from_seed([1; 32]).public();
        assert_eq!(shared.device_key(&desk).unwrap(), None);
        shared.trust_device_key(&desk, key).unwrap();
        shared.trust_device_key(&desk, key).unwrap();
        assert_eq!(shared.device_key(&desk).unwrap(), Some(key));
        let other = sietch_catalog::DeviceKey::from_seed([2; 32]).public();
        assert!(matches!(
            shared.trust_device_key(&desk, other),
            Err(SharedError::KeyChanged { .. })
        ));
    }

    fn key(seed: u8) -> PublicKey {
        sietch_catalog::DeviceKey::from_seed([seed; 32]).public()
    }

    #[test]
    fn a_member_list_replicates_and_counts_only_from_the_administrator() {
        let mut laptop = new_device("laptop");
        laptop.set_administrator(&device("laptop"), key(1)).unwrap();
        laptop
            .commit(UnixTime::from_secs(T), |writer| {
                writer.add_member(
                    &device("laptop"),
                    key(1),
                    Role::Administrator,
                    UnixTime::from_secs(T),
                )?;
                writer.add_member(
                    &device("desk"),
                    key(2),
                    Role::Member,
                    UnixTime::from_secs(T),
                )
            })
            .unwrap();
        // Adding again changes nothing, so it makes no record.
        let (_, sequence) = laptop
            .commit(UnixTime::from_secs(T), |writer| {
                writer.add_member(
                    &device("desk"),
                    key(2),
                    Role::Member,
                    UnixTime::from_secs(T + 9),
                )
            })
            .unwrap();
        assert_eq!(sequence, None);
        let mut intruder = new_device("intruder");
        intruder
            .commit(UnixTime::from_secs(T), |writer| {
                writer.add_member(
                    &device("intruder"),
                    key(3),
                    Role::Administrator,
                    UnixTime::from_secs(T),
                )
            })
            .unwrap();

        let mut desk = new_device("desk");
        assert!(desk.members().unwrap().is_empty());
        desk.set_administrator(&device("laptop"), key(1)).unwrap();
        replicate(&laptop, &mut desk, 1);
        replicate(&intruder, &mut desk, 1);
        let members = desk.members().unwrap();
        let names: Vec<_> = members.iter().map(|m| m.device.as_str()).collect();
        assert_eq!(names, ["desk", "laptop"]);
        assert_eq!(members[1].role, Role::Administrator);
        assert_eq!(
            desk.members_listed_by(&device("intruder")).unwrap().len(),
            1
        );

        laptop
            .commit(UnixTime::from_secs(T + 10), |writer| {
                assert!(writer.remove_member(&device("desk"), UnixTime::from_secs(T + 10), 4)?);
                assert!(!writer.remove_member(
                    &device("nobody"),
                    UnixTime::from_secs(T + 10),
                    4
                )?);
                Ok(())
            })
            .unwrap();
        replicate(&laptop, &mut desk, 2);
        assert_eq!(
            desk.members().unwrap()[0].removed,
            Some(Removed {
                at: UnixTime::from_secs(T + 10),
                after: 4
            })
        );
    }

    #[test]
    fn the_administrator_is_set_once() {
        let desk = new_device("desk");
        assert_eq!(desk.administrator().unwrap(), None);
        desk.set_administrator(&device("laptop"), key(1)).unwrap();
        desk.set_administrator(&device("laptop"), key(1)).unwrap();
        assert_eq!(
            desk.administrator().unwrap(),
            Some((device("laptop"), key(1)))
        );
        assert!(matches!(
            desk.set_administrator(&device("nas"), key(2)),
            Err(SharedError::OtherSetup { .. })
        ));
        assert!(matches!(
            desk.set_administrator(&device("laptop"), key(2)),
            Err(SharedError::OtherSetup { .. })
        ));
    }

    #[test]
    fn invites_wait_until_used() {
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
        laptop.set_join_proof(&[3; 32]).unwrap();
        assert_eq!(laptop.join_proof().unwrap(), Some([3; 32]));
    }

    #[test]
    fn config_edits_replicate_and_the_newest_holds() {
        let mut laptop = new_device("laptop");
        laptop.set_administrator(&device("laptop"), key(1)).unwrap();
        let mut desk = new_device("desk");
        desk.set_administrator(&device("laptop"), key(1)).unwrap();
        desk.commit(UnixTime::from_secs(T), |writer| {
            writer.edit_config(
                &device("desk"),
                "sietch.toml",
                UnixTime::from_secs(T),
                Some("a"),
            )
        })
        .unwrap();
        laptop
            .commit(UnixTime::from_secs(T + 1), |writer| {
                writer.edit_config(
                    &device("desk"),
                    "sietch.toml",
                    UnixTime::from_secs(T + 1),
                    Some("b"),
                )
            })
            .unwrap();
        replicate(&desk, &mut laptop, 1);
        replicate(&laptop, &mut desk, 1);
        for shared in [&desk, &laptop] {
            let holding = shared.effective_config(&device("desk")).unwrap();
            assert_eq!(holding["sietch.toml"].text.as_deref(), Some("b"));
            assert_eq!(holding["sietch.toml"].editor, device("laptop"));
            assert_eq!(shared.config_edits(&device("desk")).unwrap().len(), 2);
        }
        desk.set_config_seen("sietch.toml", Some("b")).unwrap();
        assert_eq!(desk.config_seen().unwrap()["sietch.toml"], "b");
        desk.set_config_seen("sietch.toml", None).unwrap();
        assert!(desk.config_seen().unwrap().is_empty());
    }

    #[test]
    fn a_first_version_database_is_upgraded() {
        let conn = Connection::open_in_memory().unwrap();
        conn.execute_batch(MIGRATIONS[0]).unwrap();
        conn.pragma_update(None, "user_version", 1).unwrap();
        let shared = Shared::init(conn, device("desk"), "0").unwrap();
        assert!(shared.members().unwrap().is_empty());
        assert!(shared.config_seen().unwrap().is_empty());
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
