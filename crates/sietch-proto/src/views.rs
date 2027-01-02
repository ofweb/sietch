//! What the daemon shows: plans, jobs, destinations.

use std::fmt;

use serde::{Deserialize, Serialize};
use sietch_sched::{Blocked, Conditions, JobKind, Next};
use sietch_types::{
    ByteSize, DestinationId, DeviceId, JobId, JobPriority, PlanId, Retention, UnixTime,
};

use crate::{BackupSummary, CleanupSummary, RestoreSummary, SnapshotInfo};

/// An error for people: what failed, then why, outermost first.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "ts", derive(ts_rs::TS))]
pub struct Failure {
    pub message: String,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub causes: Vec<String>,
}

impl Failure {
    pub fn new(message: impl Into<String>) -> Self {
        Self {
            message: message.into(),
            causes: Vec::new(),
        }
    }

    /// The message and its causes on one line.
    pub fn one_line(&self) -> String {
        let mut text = self.message.clone();
        for cause in &self.causes {
            text.push_str(": ");
            text.push_str(cause);
        }
        text
    }
}

impl fmt::Display for Failure {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.message)
    }
}

/// The state of the device and each of its plans.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[cfg_attr(feature = "ts", derive(ts_rs::TS))]
pub struct StatusView {
    pub now: UnixTime,
    /// This device, as the catalog knows it.
    pub device: DeviceId,
    /// Jobs wait until the device has read its own records, so its next
    /// ones follow on.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub reading_own_records: bool,
    /// Another device's status, from its records: when the latest was
    /// written.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub other_device: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub seen_at: Option<UnixTime>,
    /// The other device hasn't been heard from for a while.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub stale: bool,
    pub paused: bool,
    pub conditions: Conditions,
    pub plans: Vec<PlanView>,
    /// The config can't be read: the daemon keeps using the last one that
    /// could, if any.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub config_problem: Option<Failure>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[cfg_attr(feature = "ts", derive(ts_rs::TS))]
pub struct PlanView {
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub disconnected: bool,
    pub plan: PlanId,
    pub destination: DestinationId,
    pub schedule: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub last_attempt: Option<UnixTime>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub last_success: Option<UnixTime>,
    /// Failed runs since the last success.
    pub failures: u32,
    pub next: Next,
    /// Its waiting or running job.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub job: Option<JobView>,
    /// Why its last run failed, if it did.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub last_error: Option<Failure>,
    /// It has gone a day past due without a success.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub stale: bool,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[cfg_attr(feature = "ts", derive(ts_rs::TS))]
pub struct QueueView {
    pub paused: bool,
    pub running: Vec<JobView>,
    /// In the order they'll start.
    pub waiting: Vec<JobView>,
    /// Newest first.
    pub finished: Vec<JobView>,
}

/// Where a job is in its life.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[cfg_attr(feature = "ts", derive(ts_rs::TS))]
#[serde(rename_all = "snake_case")]
pub enum JobState {
    Waiting,
    Running,
    /// Finished, and did everything.
    Succeeded,
    /// Finished, but some files couldn't be read.
    Incomplete,
    Failed,
    Cancelled,
}

impl JobState {
    pub const ALL: [Self; 6] = [
        Self::Waiting,
        Self::Running,
        Self::Succeeded,
        Self::Incomplete,
        Self::Failed,
        Self::Cancelled,
    ];

    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Waiting => "waiting",
            Self::Running => "running",
            Self::Succeeded => "succeeded",
            Self::Incomplete => "incomplete",
            Self::Failed => "failed",
            Self::Cancelled => "cancelled",
        }
    }

    pub const fn is_finished(self) -> bool {
        !matches!(self, Self::Waiting | Self::Running)
    }
}

impl fmt::Display for JobState {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.as_str())
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[cfg_attr(feature = "ts", derive(ts_rs::TS))]
pub struct JobView {
    pub id: JobId,
    #[serde(flatten)]
    pub kind: JobKind,
    pub priority: JobPriority,
    pub queued_as: JobPriority,
    pub state: JobState,
    /// Waiting: its position within its priority, from 1.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub position: Option<usize>,
    /// Waiting: why it hasn't started.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub blocked: Option<Blocked>,
    /// It was running when the daemon stopped, and starts again.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub interrupted: bool,
    /// Running: someone cancelled it, and it's stopping.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub cancelling: bool,
    pub created_at: UnixTime,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub started_at: Option<UnixTime>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub finished_at: Option<UnixTime>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub progress: Option<ProgressView>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub result: Option<JobResult>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub error: Option<Failure>,
}

/// How far a running job has got.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "ts", derive(ts_rs::TS))]
pub struct ProgressView {
    pub files_read: u64,
    pub bytes_read: ByteSize,
    /// The path being read.
    pub current: String,
}

/// What a finished job did.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "ts", derive(ts_rs::TS))]
#[serde(tag = "result", rename_all = "snake_case")]
pub enum JobResult {
    Run(RunSummary),
    Cleanup(PlanCleanup),
    Restore(RestoreSummary),
    Receive(crate::ReceiveSummary),
    Check(CheckSummary),
}

/// How a check of this device's repository in a destination went: it
/// passed, or the job failed with what it found.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "ts", derive(ts_rs::TS))]
pub struct CheckSummary {
    pub destination: DestinationId,
    pub snapshots: u64,
    /// Every pack was read back, not only the index and the snapshots'
    /// structure.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub read_data: bool,
    /// Things that are odd but don't harm what's stored, such as data no
    /// snapshot uses that cleanup hasn't marked yet.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub warnings: Vec<String>,
    /// Explicit add-only protection status reported by the storage plugin
    /// (e.g. Backblaze B2 key without `deleteFiles`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub add_only: Option<bool>,
}

impl JobResult {
    /// Whether some files couldn't be read.
    pub fn is_incomplete(&self) -> bool {
        match self {
            Self::Run(run) => run.backup.errors > 0 || !run.unreadable.is_empty(),
            Self::Receive(receive) => !receive.failed.is_empty(),
            Self::Cleanup(_) | Self::Restore(_) | Self::Check(_) => false,
        }
    }
}

/// How a plan's run went.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "ts", derive(ts_rs::TS))]
pub struct RunSummary {
    pub plan: PlanId,
    pub destination: DestinationId,
    #[serde(flatten)]
    pub backup: BackupSummary,
    /// The run's number in the catalog: this device's runs count up from 1.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub run: Option<u64>,
    /// The run changed or lost a large share of the plan's files, so it's
    /// held: cleanup keeps everything before it until it's released.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub held: Option<sietch_catalog::Hold>,
    /// Paths the walk couldn't read, so the snapshot is without them.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub unreadable: Vec<Unreadable>,
}

/// How a plan's cleanup went, or would go.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "ts", derive(ts_rs::TS))]
pub struct PlanCleanup {
    pub plan: PlanId,
    pub destination: DestinationId,
    pub retention: Retention,
    #[serde(flatten)]
    pub cleanup: CleanupSummary,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "ts", derive(ts_rs::TS))]
pub struct Unreadable {
    pub path: String,
    pub error: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "ts", derive(ts_rs::TS))]
pub struct DestinationView {
    pub name: DestinationId,
    pub plugin: String,
    /// The plugin's settings, as written in the config.
    pub settings: serde_json::Map<String, serde_json::Value>,
    pub location: String,
    /// `ready`, `empty` or `unreachable`.
    pub state: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub problem: Option<String>,
    /// Explicit add-only protection status reported by the storage plugin
    /// (e.g. Backblaze B2 key without `deleteFiles`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub add_only: Option<bool>,
    /// Non-blocking warning from the storage plugin (e.g. B2 key includes
    /// `deleteFiles`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub add_only_warning: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "ts", derive(ts_rs::TS))]
pub struct ListedSnapshot {
    pub destination: DestinationId,
    #[serde(flatten)]
    pub snapshot: SnapshotInfo,
}
