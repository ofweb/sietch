//! The devices in a setup: who is a member, who administers it, and when
//! each was last heard from.

use serde::{Deserialize, Serialize};
use sietch_types::{DeviceId, Role, UnixTime};

/// Every device this one knows of.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct DevicesView {
    pub now: UnixTime,
    /// `None` until a device has invited another.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub administrator: Option<DeviceId>,
    pub devices: Vec<DeviceView>,
    /// On the administrator: invites not used yet.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub invited: Vec<DeviceId>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct DeviceView {
    pub device: DeviceId,
    /// Its place in the member list; `None` before the setup has one.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub role: Option<Role>,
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
/// as the edits that hold have them.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ConfigView {
    pub device: DeviceId,
    /// What `~` stands for in them, here.
    pub home: String,
    /// `sietch.toml` first, then `conf.d/` by name.
    pub files: Vec<ConfigFileView>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ConfigFileView {
    /// Relative to the config folder: `sietch.toml`, `conf.d/work.toml`.
    pub path: String,
    pub text: String,
    /// Who made the edit that holds, for another device's file.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub edited_by: Option<DeviceId>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub edited_at: Option<UnixTime>,
}
