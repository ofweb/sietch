//! Receiving: read-only copies of other devices' files, kept on this one.

use serde::{Deserialize, Serialize};
use sietch_types::{ByteSize, DeviceId, UnixTime};

use crate::{Failure, Unreadable};

/// Why a copy couldn't go in its place.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "ts", derive(ts_rs::TS))]
#[serde(rename_all = "snake_case")]
pub enum InTheWayReason {
    /// A file a receive didn't put there.
    NotOurs,
    /// A copy someone here changed, which is theirs now.
    Changed,
}

/// A file that keeps a copy out of its place: it is left alone.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "ts", derive(ts_rs::TS))]
pub struct InTheWay {
    pub path: String,
    pub why: InTheWayReason,
}

/// What a receive job did.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "ts", derive(ts_rs::TS))]
pub struct ReceiveSummary {
    pub receive: String,
    pub from: DeviceId,
    /// Copies restored: new ones and newer versions.
    pub fetched: u64,
    pub fetched_bytes: ByteSize,
    /// Files already there as the wanted version, now kept as copies.
    pub adopted: u64,
    /// Copies the rule no longer wants, deleted.
    pub removed: u64,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub in_the_way: Vec<InTheWay>,
    /// Copies that couldn't be fetched or removed, and why.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub failed: Vec<Unreadable>,
    /// The other device's newest run this caught up with.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub seen_run: Option<u64>,
}

/// A receive and how its copies are.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "ts", derive(ts_rs::TS))]
pub struct ReceiveView {
    pub name: String,
    pub from: DeviceId,
    /// The folder on the other device it starts from.
    pub folder: String,
    /// Where the copies go here.
    pub into: String,
    /// The matcher as written.
    pub matcher: String,
    pub enabled: bool,
    pub copies: u64,
    pub bytes: ByteSize,
    /// When it last finished, and how.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub last_at: Option<UnixTime>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub last: Option<ReceiveSummary>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub error: Option<Failure>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "ts", derive(ts_rs::TS))]
pub struct ReceivesView {
    pub now: UnixTime,
    pub receives: Vec<ReceiveView>,
}
