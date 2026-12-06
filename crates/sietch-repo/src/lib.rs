//! Destinations and the restic repositories in them.
//!
//! This is the only crate that uses `rustic_core` (ADR 0005), and every
//! destination is reached through the [`Storage`] interface (ADR 0008).

mod backend;
mod local;
mod repo;
mod storage;

pub use local::LocalStorage;
pub use repo::{ChunkerParams, Destination, Repo, RepoError, State};
pub use storage::{Entry, Storage, StorageError, StorageInfo, StoragePath};
