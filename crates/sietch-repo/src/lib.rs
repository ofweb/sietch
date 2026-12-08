//! Destinations and the restic repositories in them.
//!
//! This is the only crate that uses `rustic_core` (ADR 0005), and every
//! destination is reached through the [`Storage`] interface (ADR 0008).

mod backend;
mod backup;
mod check;
mod cleanup;
mod dump;
#[cfg(feature = "fake-gdrive")]
pub mod fake_gdrive;
mod gdrive;
mod listing;
mod local;
mod oauth;
mod readers;
mod records;
mod repo;
mod snapshots;
mod storage;
#[cfg(test)]
mod testing;

pub use backup::{BackupRequest, PLAN_TAG, Progress};
pub use check::Checked;
pub use dump::{Dumped, Dumping};
pub use gdrive::{DriveEndpoints, DriveSettings, DriveStorage};
pub use local::LocalStorage;
pub use oauth::{DRIVE_SCOPE, SignIn};
pub use readers::ReaderKey;
pub use records::{DeviceRecords, JOIN_FILE, PUBLIC_KEY_FILE, READERS_DIR, RECORDS_DIR};
pub use repo::{ChunkerParams, Destination, Repo, RepoError, State};
pub use sietch_proto::{BackupSummary, CleanupSummary, RestoreSummary, SnapshotInfo};
pub use snapshots::RestoreHow;
pub use storage::{Entry, Storage, StorageError, StorageInfo, StoragePath, Within};
