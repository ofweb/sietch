//! What the web UI's event socket sends: what changed, so the browser
//! fetches it again, and job progress, which carries its data.

use serde::{Deserialize, Serialize};
use sietch_types::JobId;

use crate::ProgressView;

/// Something the daemon knows changed.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "ts", derive(ts_rs::TS))]
#[serde(tag = "change", rename_all = "snake_case")]
pub enum Change {
    /// Plans' status: a run started or ended, the config changed.
    Status,
    Queue,
    /// Devices, or what other devices published.
    Devices,
    Destinations,
    Config,
    Progress {
        job: JobId,
        progress: ProgressView,
    },
    /// Changes were missed: fetch everything again.
    Lagged,
}
