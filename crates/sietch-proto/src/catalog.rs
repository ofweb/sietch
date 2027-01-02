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
    /// Where the run that backed this version up went.
    pub destination: DestinationId,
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
    /// The snapshot of the run it was first backed up in, and where it is.
    pub snapshot: String,
    pub destination: DestinationId,
    /// The run that no longer had it, unchanged; `None` while it's current.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub until_run: Option<u64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub until: Option<UnixTime>,
}

/// One run of a plan, as the catalog has it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "ts", derive(ts_rs::TS))]
pub struct RunView {
    /// The run's number: each device's runs count up from 1, across its
    /// plans.
    pub run: u64,
    pub plan: PlanId,
    pub destination: DestinationId,
    pub snapshot: String,
    pub started_at: UnixTime,
    pub finished_at: UnixTime,
    /// Some files couldn't be read, so the snapshot is without them.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub partial: bool,
    pub files: u64,
    pub size: ByteSize,
    pub files_new: u64,
    pub files_changed: u64,
    pub files_removed: u64,
    /// Held for changing or losing a large share of the plan's files.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub held: Option<HeldRun>,
}

/// Why a run is held, and whether it was released.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "ts", derive(ts_rs::TS))]
pub struct HeldRun {
    #[serde(flatten)]
    pub hold: sietch_catalog::Hold,
    /// Released: cleanup goes by the plan's retention again.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub released_at: Option<UnixTime>,
}

/// How a path differs between two runs.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "ts", derive(ts_rs::TS))]
#[serde(rename_all = "snake_case")]
pub enum Difference {
    Added,
    Removed,
    Changed,
}

/// A path that differs between two runs: the version each had.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "ts", derive(ts_rs::TS))]
pub struct FileDifference {
    pub path: String,
    pub difference: Difference,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub before: Option<FileVersion>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub after: Option<FileVersion>,
}

/// Two runs of a plan compared below a path.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "ts", derive(ts_rs::TS))]
pub struct Comparison {
    pub device: DeviceId,
    pub path: String,
    pub from: RunView,
    pub to: RunView,
    /// Sorted by path.
    pub differences: Vec<FileDifference>,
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

/// Live observations never leave this computer's administrative session.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "ts", derive(ts_rs::TS))]
pub struct LocalFiles {
    pub folder: String,
    pub scanned: UnixTime,
    pub warnings: Vec<String>,
    pub total: usize,
    pub entries: Vec<LocalEntry>,
    pub more: bool,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "ts", derive(ts_rs::TS))]
pub struct LocalEntry {
    pub original: Option<(DeviceId, String)>,
    pub explanation: sietch_rules::Explanation,
    pub state: LocalState,
    pub locations: Vec<LocationStatus>,
    pub saved: Vec<CatalogEntry>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "ts", derive(ts_rs::TS))]
pub struct LocationStatus {
    pub retention: String,
    pub plan: PlanId,
    pub destination: DestinationId,
    pub state: LocalState,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "ts", derive(ts_rs::TS))]
#[serde(rename_all = "snake_case")]
pub enum LocalState {
    Verified,
    Disconnected,
    Deleted,
    NoRule,
    Excluded,
    OutsideRoots,
    Received,
    Unreadable,
    Folder,
    New,
    Changed,
    NoChangeDetected,
    Unknown,
    Partial,
}
