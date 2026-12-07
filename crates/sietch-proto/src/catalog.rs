//! What the catalog answers: the files the latest runs hold, and every
//! version of a path.

use serde::{Deserialize, Serialize};
use sietch_catalog::FileKind;
use sietch_types::{ByteSize, DestinationId, DeviceId, PlanId, UnixTime};

use crate::Failure;

/// A path as a plan's latest run holds it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "ts", derive(ts_rs::TS))]
pub struct CatalogEntry {
    pub plan: PlanId,
    pub path: String,
    pub kind: FileKind,
    pub size: ByteSize,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub mtime: Option<UnixTime>,
    /// The run this version was first backed up in, and when it started.
    pub since_run: u64,
    pub since: UnixTime,
}

/// One version of a path: what it was, and from which run until which run
/// it was current.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "ts", derive(ts_rs::TS))]
pub struct FileVersion {
    pub plan: PlanId,
    pub path: String,
    pub kind: FileKind,
    pub size: ByteSize,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub mtime: Option<UnixTime>,
    /// A hash of the content's chunks: equal for equal content.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub content: Option<String>,
    pub since_run: u64,
    pub since: UnixTime,
    /// The snapshot of the run it was first backed up in.
    pub snapshot: String,
    /// The run that no longer had it, unchanged; `None` while it's current.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub until_run: Option<u64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub until: Option<UnixTime>,
}

/// What `sync` did with one destination.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "ts", derive(ts_rs::TS))]
pub struct DestinationSync {
    pub destination: DestinationId,
    /// This device's records written to it.
    pub published: u64,
    /// Each device whose records it holds.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub devices: Vec<DeviceSync>,
    /// Why it couldn't be read or written; the other destinations still
    /// were.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub problem: Option<Failure>,
}

/// What `sync` did with one device's records in one destination.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "ts", derive(ts_rs::TS))]
pub struct DeviceSync {
    pub device: DeviceId,
    /// The last record applied, after the sync.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub position: Option<u64>,
    /// Records applied in this sync.
    pub applied: u64,
    /// Why the next record wasn't applied: the device's records stop
    /// there until it is resolved.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub problem: Option<String>,
    /// Why the device's records (or the latest of them) don't count: it
    /// isn't a member of the setup, or it was removed. Not a problem to
    /// fix on this device.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub ignored: Option<String>,
}
