//! Destinations and the restic repositories in them.
//!
//! This is the only crate that uses `rustic_core` (ADR 0005), and every
//! destination is reached through the [`Storage`] interface (ADR 0008).

#[cfg_attr(
    not(test),
    expect(dead_code, reason = "repository commands use it from #15 on")
)]
mod backend;
mod local;
mod storage;

pub use local::LocalStorage;
pub use storage::{Entry, Storage, StorageError, StorageInfo, StoragePath};
