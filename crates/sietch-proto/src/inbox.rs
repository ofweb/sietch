//! What needs looking at, across every device: the web UI's Inbox and
//! `sietch inbox`. Until alerts arrive (M9) it is worked out from each
//! device's status each time.

use serde::{Deserialize, Serialize};
use sietch_types::{DeviceId, PlanId, UnixTime};

use crate::{Failure, InTheWay, Unreadable};

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "ts", derive(ts_rs::TS))]
pub struct InboxView {
    pub now: UnixTime,
    /// The most pressing first: broken config, failing plans, then stale
    /// ones.
    pub items: Vec<InboxItem>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "ts", derive(ts_rs::TS))]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum InboxItem {
    /// This device's config can't be read.
    ConfigProblem { device: DeviceId, problem: Failure },
    /// A plan's latest runs failed.
    PlanFailed {
        device: DeviceId,
        plan: PlanId,
        failures: u32,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        last_success: Option<UnixTime>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        error: Option<Failure>,
    },
    /// A plan has gone a day past due without a success.
    PlanStale {
        device: DeviceId,
        plan: PlanId,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        last_success: Option<UnixTime>,
    },
    /// A receive on this device couldn't run.
    ReceiveFailed {
        receive: String,
        from: DeviceId,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        at: Option<UnixTime>,
        error: Failure,
    },
    /// A receive left files where it is, or couldn't fetch or remove some.
    ReceiveInTheWay {
        receive: String,
        from: DeviceId,
        #[serde(default, skip_serializing_if = "Vec::is_empty")]
        in_the_way: Vec<InTheWay>,
        #[serde(default, skip_serializing_if = "Vec::is_empty")]
        failed: Vec<Unreadable>,
    },
    /// A device hasn't been heard from for a while.
    DeviceStale {
        device: DeviceId,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        seen_at: Option<UnixTime>,
    },
}
