//! The devices this one is paired with, directly or through another, and
//! when each was last heard from.

use serde::{Deserialize, Serialize};
use sietch_types::{DeviceId, UnixTime};

/// Every device this one knows of.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "ts", derive(ts_rs::TS))]
pub struct DevicesView {
    pub now: UnixTime,
    pub devices: Vec<DeviceView>,
    /// Invites this device made that weren't used yet.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub invited: Vec<DeviceId>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "ts", derive(ts_rs::TS))]
pub struct DeviceView {
    pub device: DeviceId,
    /// The device whose word it is trusted on: this one for a device it
    /// paired with itself.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub via: Option<DeviceId>,
    /// The device answering.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub this: bool,
    /// When its latest record was written.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub seen_at: Option<UnixTime>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub sietch_version: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub removed_at: Option<UnixTime>,
    /// The devices that removed it.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub removed_by: Vec<DeviceId>,
    /// It hasn't been heard from for a while: it may be off, or broken.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub stale: bool,
    pub plans: u32,
    /// Plans whose latest run failed.
    pub failing: u32,
    /// Plans that haven't succeeded for a while after they were due.
    pub stale_plans: u32,
}

/// A device's config files: this device's as they are on disk, another's
/// as it last published them.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "ts", derive(ts_rs::TS))]
pub struct ConfigView {
    pub device: DeviceId,
    /// What `~` stands for in them, here.
    pub home: String,
    /// `sietch.toml` first, then `conf.d/` by name.
    pub files: Vec<ConfigFileView>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "ts", derive(ts_rs::TS))]
pub struct ConfigFileView {
    /// Relative to the config folder: `sietch.toml`, `conf.d/work.toml`.
    pub path: String,
    pub text: String,
    /// When another device's file was published.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub edited_at: Option<UnixTime>,
}
