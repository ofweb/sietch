//! What needs looking at, across every device: the web UI's Inbox and
//! `sietch inbox`. Failing plans, held runs and failed checks come from the
//! alerts each device publishes ([ADR 0017](../../.workflow/decisions/adr/0017-held-runs-and-alerts.md));
//! the rest is worked out from each device's status.

use serde::{Deserialize, Serialize};
use sietch_catalog::Hold;
use sietch_types::{DestinationId, DeviceId, PlanId, UnixTime};

use crate::{Failure, InTheWay, Unreadable};

/// What an alert is about.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
#[cfg_attr(feature = "ts", derive(ts_rs::TS))]
#[serde(rename_all = "snake_case")]
pub enum AlertKind {
    /// A plan's runs fail; the subject is the plan.
    PlanFailed,
    /// A run is held; the subject is its number.
    RunHeld,
    /// A destination's check failed; the subject is the destination.
    CheckFailed,
}

impl AlertKind {
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::PlanFailed => "plan_failed",
            Self::RunHeld => "run_held",
            Self::CheckFailed => "check_failed",
        }
    }

    pub fn parse(text: &str) -> Option<Self> {
        Some(match text {
            "plan_failed" => Self::PlanFailed,
            "run_held" => Self::RunHeld,
            "check_failed" => Self::CheckFailed,
            _ => return None,
        })
    }
}

/// A problem a device published: one per kind and subject, counted rather
/// than repeated, until it's resolved. One that comes back after that
/// starts again from its new first time.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "ts", derive(ts_rs::TS))]
pub struct Alert {
    pub device: DeviceId,
    pub kind: AlertKind,
    pub subject: String,
    pub first_at: UnixTime,
    pub last_at: UnixTime,
    /// How many times it was raised since `first_at`.
    pub count: u32,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub resolved_at: Option<UnixTime>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub error: Option<Failure>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "ts", derive(ts_rs::TS))]
pub struct InboxView {
    pub now: UnixTime,
    /// The device answering: only it can release its held runs.
    pub device: DeviceId,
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
        /// When the first of these failures was.
        since: UnixTime,
        failures: u32,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        last_success: Option<UnixTime>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        error: Option<Failure>,
    },
    /// A run changed or lost a large share of its plan's files, so cleanup
    /// keeps everything before it until it's released.
    RunHeld {
        device: DeviceId,
        plan: PlanId,
        run: u64,
        started_at: UnixTime,
        #[serde(flatten)]
        hold: Hold,
    },
    /// A destination's check found a problem with the device's repository.
    CheckFailed {
        device: DeviceId,
        destination: DestinationId,
        at: UnixTime,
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
