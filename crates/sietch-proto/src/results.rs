//! What jobs produce: the summaries of backups, restores and cleanups, and
//! the snapshots listed.

use serde::{Deserialize, Serialize};
use sietch_types::{ByteSize, PlanId, UnixTime};

/// How a backup went.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "ts", derive(ts_rs::TS))]
pub struct BackupSummary {
    pub snapshot: String,
    pub parent: Option<String>,
    pub host: String,
    pub paths: Vec<String>,
    pub files_new: u64,
    pub files_changed: u64,
    pub files_unmodified: u64,
    pub dirs: u64,
    /// Files opened and read: new and changed ones.
    pub files_read: u64,
    pub bytes_read: ByteSize,
    /// What the destination grew by, before compression.
    pub data_added: ByteSize,
    /// Selected paths that disappeared before they were backed up.
    pub vanished: u64,
    /// Paths that couldn't be read for another reason.
    pub errors: u64,
}

/// One snapshot, as sietch shows it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "ts", derive(ts_rs::TS))]
pub struct SnapshotInfo {
    pub id: String,
    pub time: UnixTime,
    pub host: String,
    /// The plan it was made for, from its `sietch:plan=` tag. Snapshots
    /// made by plain restic have none.
    pub plan: Option<PlanId>,
    pub paths: Vec<String>,
    pub files: u64,
    pub size: ByteSize,
    /// What the destination grew by when it was made.
    pub added: ByteSize,
}

/// How a restore went.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "ts", derive(ts_rs::TS))]
pub struct RestoreSummary {
    pub snapshot: String,
    pub files: u64,
    pub dirs: u64,
    pub size: ByteSize,
}

/// How `dump` writes what it reads.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "ts", derive(ts_rs::TS))]
#[serde(rename_all = "snake_case")]
pub enum DumpFormat {
    /// A file as it is, a folder as a zip.
    #[default]
    Auto,
    /// A file's contents; a folder can't be.
    Raw,
    Zip,
    Tar,
}

/// What `dump` wrote.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "ts", derive(ts_rs::TS))]
pub struct DumpSummary {
    pub snapshot: String,
    pub to: String,
    pub format: DumpFormat,
    pub files: u64,
    /// The files' size, before any archive around them.
    pub size: ByteSize,
}

/// How a cleanup went, or would go.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "ts", derive(ts_rs::TS))]
pub struct CleanupSummary {
    pub kept: Vec<SnapshotInfo>,
    pub removed: Vec<SnapshotInfo>,
    /// Snapshots the retention doesn't keep, kept because they're from
    /// before a held run that isn't released yet.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub held: Vec<SnapshotInfo>,
    /// Data no snapshot uses any more, marked now and deleted by a cleanup
    /// a day or more later: a backup running meanwhile may still be about
    /// to use it.
    pub marked: ByteSize,
    /// Data marked by an earlier cleanup and deleted now.
    pub deleted: ByteSize,
    /// Nothing was changed: this is what a cleanup would do.
    pub dry_run: bool,
}
