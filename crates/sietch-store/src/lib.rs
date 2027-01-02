//! `local.db`: this device's jobs and its queue.
//!
//! It's a cache of what this device did: losing it loses the queue and the
//! job log, never a backup. [`Shared`] is `shared.db`, every device's
//! catalog and status, rebuilt from the records in the destinations.

mod shared;

pub use shared::{
    CheckStatus, DeviceStatus, NewRun, OutboxRecord, PlanOutcome, PlanStatus, Position,
    ReceiveStatus, Refusal, SCHEMA, Shared, SharedError, Writer,
};

use std::path::Path;

use rusqlite::{Connection, OptionalExtension, params};
use serde::{Deserialize, Serialize};
use sietch_proto::JobState;
use sietch_sched::{Job, JobKind, Queue};
use sietch_types::{JobId, JobPriority, UnixTime};

/// Each entry upgrades the schema by one version; `PRAGMA user_version`
/// counts how many have run. Never edit one that has shipped.
const MIGRATIONS: &[&str] = &[
    r"
CREATE TABLE jobs (
    id          INTEGER PRIMARY KEY,
    kind        TEXT    NOT NULL,
    priority    TEXT    NOT NULL,
    queued_as   TEXT    NOT NULL,
    state       TEXT    NOT NULL,
    -- Order among waiting jobs; NULL once a job has started.
    position    INTEGER,
    interrupted INTEGER NOT NULL DEFAULT 0,
    created_at  INTEGER NOT NULL,
    started_at  INTEGER,
    finished_at INTEGER,
    summary     TEXT,
    error       TEXT
);
CREATE INDEX jobs_by_state ON jobs (state, position);
CREATE TABLE plans (
    plan         TEXT PRIMARY KEY,
    last_attempt INTEGER,
    last_success INTEGER,
    failures     INTEGER NOT NULL DEFAULT 0,
    last_cleanup INTEGER
);
CREATE TABLE settings (
    key   TEXT PRIMARY KEY,
    value TEXT NOT NULL
);
",
    r"
-- Plans' history moved to shared.db, so it survives a rebuild.
DROP TABLE plans;
",
    r"
CREATE TABLE file_comparison (
    device TEXT NOT NULL, plan TEXT NOT NULL, path TEXT NOT NULL,
    destination TEXT NOT NULL, since_run INTEGER NOT NULL,
    stamp TEXT NOT NULL, equal INTEGER NOT NULL,
    PRIMARY KEY (device, plan, path)
);
",
];

#[derive(Debug, thiserror::Error)]
pub enum StoreError {
    #[error("local database: {0}")]
    Sqlite(#[from] rusqlite::Error),
    #[error("local database: a stored {what} can't be read: {problem}")]
    Corrupt { what: &'static str, problem: String },
    #[error("local database is from a newer sietch (schema {found}, this one knows up to {known})")]
    TooNew { found: i64, known: i64 },
}

fn job_state(text: &str) -> Result<JobState, StoreError> {
    JobState::ALL
        .into_iter()
        .find(|s| s.as_str() == text)
        .ok_or_else(|| StoreError::Corrupt {
            what: "job state",
            problem: format!("unknown state `{text}`"),
        })
}

/// How a job ended.
#[derive(Debug, Clone, PartialEq)]
pub enum Outcome {
    Succeeded { summary: serde_json::Value },
    Incomplete { summary: serde_json::Value },
    Failed { error: String },
    Cancelled,
}

/// A job as the log keeps it.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct JobRecord {
    pub id: JobId,
    pub kind: JobKind,
    pub priority: JobPriority,
    pub queued_as: JobPriority,
    pub state: JobState,
    /// It was running when the daemon stopped, and starts again.
    pub interrupted: bool,
    pub created_at: UnixTime,
    pub started_at: Option<UnixTime>,
    pub finished_at: Option<UnixTime>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub summary: Option<serde_json::Value>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub error: Option<String>,
}

impl JobRecord {
    pub fn job(&self) -> Job {
        Job {
            id: self.id,
            kind: self.kind.clone(),
            priority: self.priority,
            queued_as: self.queued_as,
        }
    }
}

pub struct Store {
    conn: Connection,
}

/// Job ids are SQLite rowids: positive and within `i64`.
fn sql(id: JobId) -> i64 {
    id.get() as i64
}

fn time(secs: Option<i64>) -> Option<UnixTime> {
    secs.map(UnixTime::from_secs)
}

const JOB_COLUMNS: &str = "id, kind, priority, queued_as, state, interrupted, created_at, \
                           started_at, finished_at, summary, error";

fn priority(text: &str) -> Result<JobPriority, StoreError> {
    text.parse()
        .map_err(|err: sietch_types::TypeError| StoreError::Corrupt {
            what: "job priority",
            problem: err.to_string(),
        })
}

type RawJob = (
    i64,
    String,
    String,
    String,
    String,
    bool,
    i64,
    Option<i64>,
    Option<i64>,
    Option<String>,
    Option<String>,
);

fn raw_job(row: &rusqlite::Row<'_>) -> rusqlite::Result<RawJob> {
    Ok((
        row.get(0)?,
        row.get(1)?,
        row.get(2)?,
        row.get(3)?,
        row.get(4)?,
        row.get(5)?,
        row.get(6)?,
        row.get(7)?,
        row.get(8)?,
        row.get(9)?,
        row.get(10)?,
    ))
}

fn job_record(raw: RawJob) -> Result<JobRecord, StoreError> {
    let (id, kind, prio, queued_as, state, interrupted, created, started, finished, summary, error) =
        raw;
    let kind = serde_json::from_str(&kind).map_err(|err| StoreError::Corrupt {
        what: "job",
        problem: err.to_string(),
    })?;
    let summary = summary
        .map(|s| serde_json::from_str(&s))
        .transpose()
        .map_err(|err| StoreError::Corrupt {
            what: "job summary",
            problem: err.to_string(),
        })?;
    Ok(JobRecord {
        id: JobId::new(id as u64),
        kind,
        priority: priority(&prio)?,
        queued_as: priority(&queued_as)?,
        state: job_state(&state)?,
        interrupted,
        created_at: UnixTime::from_secs(created),
        started_at: time(started),
        finished_at: time(finished),
        summary,
        error,
    })
}

impl Store {
    /// Opens `local.db` at `path`, creating it and upgrading its schema.
    pub fn open(path: &Path) -> Result<Self, StoreError> {
        let conn = Connection::open(path)?;
        conn.pragma_update(None, "journal_mode", "WAL")?;
        // The queue must survive a power cut; WAL with NORMAL could lose the
        // last change, so every commit is synced.
        conn.pragma_update(None, "synchronous", "FULL")?;
        Self::init(conn)
    }

    pub fn open_in_memory() -> Result<Self, StoreError> {
        Self::init(Connection::open_in_memory()?)
    }

    fn init(mut conn: Connection) -> Result<Self, StoreError> {
        conn.busy_timeout(std::time::Duration::from_secs(5))?;
        let version: i64 = conn.pragma_query_value(None, "user_version", |row| row.get(0))?;
        let known = MIGRATIONS.len() as i64;
        if version > known {
            return Err(StoreError::TooNew {
                found: version,
                known,
            });
        }
        for (index, migration) in MIGRATIONS.iter().enumerate().skip(version as usize) {
            let tx = conn.transaction()?;
            tx.execute_batch(migration)?;
            tx.pragma_update(None, "user_version", index as i64 + 1)?;
            tx.commit()?;
        }
        Ok(Self { conn })
    }

    /// Local observations stay out of shared records and are disposable.
    pub fn record_comparison(
        &self,
        device: &sietch_types::DeviceId,
        entry: &sietch_proto::FileVersion,
        stamp: &str,
        equal: bool,
    ) -> Result<(), StoreError> {
        self.conn.execute(
            "INSERT OR REPLACE INTO file_comparison
            (device,plan,path,destination,since_run,stamp,equal) VALUES (?1,?2,?3,?4,?5,?6,?7)",
            params![
                device.as_str(),
                entry.plan.as_str(),
                entry.path,
                entry.destination.as_str(),
                entry.since_run as i64,
                stamp,
                equal
            ],
        )?;
        Ok(())
    }

    pub fn comparison(
        &self,
        device: &sietch_types::DeviceId,
        entry: &sietch_proto::CatalogEntry,
    ) -> Result<Option<(String, bool)>, StoreError> {
        Ok(self
            .conn
            .prepare_cached(
                "SELECT stamp,equal FROM file_comparison
            WHERE device=?1 AND plan=?2 AND path=?3 AND destination=?4 AND since_run=?5",
            )?
            .query_row(
                params![
                    device.as_str(),
                    entry.plan.as_str(),
                    entry.path,
                    entry.destination.as_str(),
                    entry.since_run as i64
                ],
                |r| Ok((r.get(0)?, r.get(1)?)),
            )
            .optional()?)
    }

    /// Adds a waiting job at the end of the stored order; the caller puts it
    /// in its queue and then saves the queue's order.
    pub fn add_job(
        &mut self,
        kind: &JobKind,
        priority: JobPriority,
        now: UnixTime,
    ) -> Result<Job, StoreError> {
        let kind_json = serde_json::to_string(kind).map_err(|err| StoreError::Corrupt {
            what: "job",
            problem: err.to_string(),
        })?;
        self.conn.execute(
            "INSERT INTO jobs (kind, priority, queued_as, state, position, created_at)
             VALUES (?1, ?2, ?2, 'waiting',
                     (SELECT COALESCE(MAX(position), 0) + 1 FROM jobs), ?3)",
            params![kind_json, priority.as_str(), now.as_secs()],
        )?;
        let id = JobId::new(self.conn.last_insert_rowid() as u64);
        Ok(Job::new(id, kind.clone(), priority))
    }

    /// Stores the order and priorities of the queue's waiting jobs.
    pub fn save_queue(&mut self, queue: &Queue) -> Result<(), StoreError> {
        let tx = self.conn.transaction()?;
        {
            let mut update = tx.prepare(
                "UPDATE jobs SET position = ?2, priority = ?3 WHERE id = ?1 AND state = 'waiting'",
            )?;
            for (position, (job, _)) in queue.waiting().enumerate() {
                update.execute(params![
                    sql(job.id),
                    position as i64 + 1,
                    job.priority.as_str()
                ])?;
            }
        }
        tx.execute(
            "INSERT INTO settings (key, value) VALUES ('paused', ?1)
             ON CONFLICT (key) DO UPDATE SET value = excluded.value",
            [if queue.is_paused() { "true" } else { "false" }],
        )?;
        tx.commit()?;
        Ok(())
    }

    pub fn job_started(&mut self, id: JobId, now: UnixTime) -> Result<(), StoreError> {
        self.conn.execute(
            "UPDATE jobs SET state = 'running', position = NULL, started_at = ?2 WHERE id = ?1",
            params![sql(id), now.as_secs()],
        )?;
        Ok(())
    }

    /// Records how a job ended; a cancelled waiting job ends here too.
    pub fn job_finished(
        &mut self,
        id: JobId,
        now: UnixTime,
        outcome: &Outcome,
    ) -> Result<(), StoreError> {
        let (state, summary, error) = match outcome {
            Outcome::Succeeded { summary } => {
                (JobState::Succeeded, Some(summary.to_string()), None)
            }
            Outcome::Incomplete { summary } => {
                (JobState::Incomplete, Some(summary.to_string()), None)
            }
            Outcome::Failed { error } => (JobState::Failed, None, Some(error.as_str())),
            Outcome::Cancelled => (JobState::Cancelled, None, None),
        };
        self.conn.execute(
            "UPDATE jobs SET state = ?2, position = NULL, finished_at = ?3, summary = ?4,
                             error = ?5
             WHERE id = ?1",
            params![sql(id), state.as_str(), now.as_secs(), summary, error],
        )?;
        Ok(())
    }

    /// The queue as it was left: waiting jobs in their order, and jobs that
    /// were running when the daemon stopped back at the front of their
    /// priority, marked interrupted.
    pub fn load_queue(&mut self, limit: usize) -> Result<Queue, StoreError> {
        let tx = self.conn.transaction()?;
        tx.execute(
            "UPDATE jobs SET state = 'waiting', interrupted = 1, started_at = NULL
             WHERE state = 'running'",
            [],
        )?;
        tx.commit()?;
        let mut queue = Queue::new(limit);
        let jobs = self.query_jobs(
            "WHERE state = 'waiting' ORDER BY interrupted DESC, position, id",
            [],
        )?;
        let mut interrupted = Vec::new();
        for record in jobs {
            if record.interrupted {
                interrupted.push(record.job());
            } else {
                queue.push(record.job());
            }
        }
        for job in interrupted.into_iter().rev() {
            queue.push_front(job);
        }
        queue.set_paused(self.paused()?);
        self.save_queue(&queue)?;
        Ok(queue)
    }

    fn paused(&self) -> Result<bool, StoreError> {
        let value: Option<String> = self
            .conn
            .query_row(
                "SELECT value FROM settings WHERE key = 'paused'",
                [],
                |row| row.get(0),
            )
            .optional()?;
        Ok(value.as_deref() == Some("true"))
    }

    fn query_jobs<P: rusqlite::Params>(
        &self,
        tail: &str,
        params: P,
    ) -> Result<Vec<JobRecord>, StoreError> {
        let mut stmt = self
            .conn
            .prepare(&format!("SELECT {JOB_COLUMNS} FROM jobs {tail}"))?;
        let rows = stmt.query_map(params, raw_job)?;
        rows.map(|row| job_record(row?)).collect()
    }

    pub fn job(&self, id: JobId) -> Result<Option<JobRecord>, StoreError> {
        Ok(self
            .query_jobs("WHERE id = ?1", [sql(id)])?
            .into_iter()
            .next())
    }

    /// Finished jobs, newest first.
    pub fn finished_jobs(&self, limit: usize) -> Result<Vec<JobRecord>, StoreError> {
        self.query_jobs(
            "WHERE state NOT IN ('waiting', 'running') ORDER BY finished_at DESC, id DESC LIMIT ?1",
            [limit as i64],
        )
    }

    /// The latest finished job that did `kind`'s work.
    pub fn last_finished(&self, kind: &JobKind) -> Result<Option<JobRecord>, StoreError> {
        let kind = serde_json::to_string(kind).map_err(|err| StoreError::Corrupt {
            what: "job",
            problem: err.to_string(),
        })?;
        Ok(self
            .query_jobs(
                "WHERE kind = ?1 AND state NOT IN ('waiting', 'running')
                 ORDER BY finished_at DESC, id DESC LIMIT 1",
                [kind],
            )?
            .into_iter()
            .next())
    }
}

#[cfg(test)]
mod tests {
    use sietch_sched::Move;

    use super::*;

    fn run(plan: &str) -> JobKind {
        JobKind::Run {
            plan: sietch_types::PlanId::new(plan).unwrap(),
        }
    }

    const T: UnixTime = UnixTime::from_secs(1_800_000_000);

    fn ids(queue: &Queue) -> Vec<u64> {
        queue.waiting().map(|(j, _)| j.id.get()).collect()
    }

    #[test]
    fn the_queue_survives_a_restart() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("local.db");
        {
            let mut store = Store::open(&path).unwrap();
            let mut queue = Queue::new(1);
            for plan in ["a", "b", "c"] {
                queue.push(store.add_job(&run(plan), JobPriority::Normal, T).unwrap());
            }
            let urgent = store
                .add_job(&run("d"), JobPriority::Background, T)
                .unwrap();
            queue.push(urgent.clone());
            queue.set_priority(urgent.id, JobPriority::Urgent).unwrap();
            queue.move_job(JobId::new(3), Move::Next).unwrap();
            queue.set_paused(true);
            store.save_queue(&queue).unwrap();
            assert_eq!(ids(&queue), [4, 3, 1, 2]);
        }
        let mut store = Store::open(&path).unwrap();
        let queue = store.load_queue(1).unwrap();
        assert_eq!(ids(&queue), [4, 3, 1, 2]);
        assert!(queue.is_paused());
        let raised = store.job(JobId::new(4)).unwrap().unwrap();
        assert_eq!(
            (raised.priority, raised.queued_as),
            (JobPriority::Urgent, JobPriority::Background)
        );
    }

    #[test]
    fn a_job_running_at_a_crash_starts_again_first() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("local.db");
        {
            let mut store = Store::open(&path).unwrap();
            let mut queue = Queue::new(1);
            for plan in ["a", "b", "c"] {
                queue.push(store.add_job(&run(plan), JobPriority::Normal, T).unwrap());
            }
            let started = queue.start_next(|_| None, |_| None).unwrap().id;
            store.job_started(started, T).unwrap();
            queue.move_job(JobId::new(3), Move::Next).unwrap();
            store.save_queue(&queue).unwrap();
            // The process dies here: job 1 is still `running` on disk.
        }
        let mut store = Store::open(&path).unwrap();
        let queue = store.load_queue(1).unwrap();
        assert_eq!(ids(&queue), [1, 3, 2]);
        let job = store.job(JobId::new(1)).unwrap().unwrap();
        assert!(job.interrupted);
        assert_eq!(job.state, JobState::Waiting);
        assert_eq!(job.started_at, None);
    }

    #[test]
    fn finished_jobs_keep_their_outcome() {
        let mut store = Store::open_in_memory().unwrap();
        let a = store.add_job(&run("a"), JobPriority::Normal, T).unwrap();
        let b = store.add_job(&run("b"), JobPriority::Normal, T).unwrap();
        let c = store.add_job(&run("c"), JobPriority::Normal, T).unwrap();
        store.job_started(a.id, T).unwrap();
        let summary = serde_json::json!({"files": 3});
        let later = UnixTime::from_secs(T.as_secs() + 60);
        store
            .job_finished(
                a.id,
                later,
                &Outcome::Succeeded {
                    summary: summary.clone(),
                },
            )
            .unwrap();
        store
            .job_finished(
                b.id,
                later,
                &Outcome::Failed {
                    error: "disk unplugged".into(),
                },
            )
            .unwrap();
        store
            .job_finished(c.id, later, &Outcome::Cancelled)
            .unwrap();
        let done = store.finished_jobs(10).unwrap();
        assert_eq!(
            done.iter()
                .map(|j| (j.id.get(), j.state))
                .collect::<Vec<_>>(),
            [
                (3, JobState::Cancelled),
                (2, JobState::Failed),
                (1, JobState::Succeeded)
            ]
        );
        assert_eq!(done[2].summary, Some(summary));
        assert_eq!(done[2].started_at, Some(T));
        assert_eq!(done[1].error.as_deref(), Some("disk unplugged"));
        let last = store.last_finished(&run("b")).unwrap().unwrap();
        assert_eq!(last.id, b.id);
        assert_eq!(store.last_finished(&run("z")).unwrap(), None);
        assert!(store.load_queue(1).unwrap().is_idle());
    }

    #[test]
    fn a_newer_schema_is_refused() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("local.db");
        Store::open(&path).unwrap();
        Connection::open(&path)
            .unwrap()
            .pragma_update(None, "user_version", 99)
            .unwrap();
        assert!(matches!(
            Store::open(&path),
            Err(StoreError::TooNew { found: 99, .. })
        ));
    }
}
