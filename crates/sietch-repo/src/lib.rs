//! Destinations and the restic repositories in them.
//!
//! This is the only crate that uses `rustic_core` (ADR 0005), and every
//! destination is reached through the [`Storage`] interface (ADR 0008).

mod backend;
mod backup;
mod cleanup;
mod local;
mod repo;
mod snapshots;
mod storage;
#[cfg(test)]
mod testing;

pub use backup::{BackupRequest, BackupSummary, PLAN_TAG, Progress};
pub use cleanup::CleanupSummary;
pub use local::LocalStorage;
pub use repo::{ChunkerParams, Destination, Repo, RepoError, State};
pub use snapshots::{RestoreSummary, SnapshotInfo};
pub use storage::{Entry, Storage, StorageError, StorageInfo, StoragePath};
