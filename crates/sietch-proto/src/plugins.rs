//! Protocol views for shipped and third-party WASM plugins, capability
//! consent, embedded guides, and live plugin tests (B-0004).

use serde::{Deserialize, Serialize};
use sietch_plugin::{Capabilities, FieldSpec, PluginKind};
use sietch_types::PluginId;

use crate::DebugEntry;

/// Live check of a CLI binary required by a plugin manifest.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "ts", derive(ts_rs::TS))]
pub struct PluginPrereqView {
    pub binary: String,
    pub reason: String,
    pub found: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub path: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub version: Option<String>,
}

/// Complete view of one shipped or third-party plugin, its prerequisites,
/// onboarding fields, and requested vs. granted capabilities.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "ts", derive(ts_rs::TS))]
pub struct PluginView {
    pub id: PluginId,
    pub name: String,
    pub version: String,
    pub kind: PluginKind,
    pub summary: String,
    pub shipped: bool,
    pub enabled: bool,
    /// True when `[plugin.<id>]` is explicitly recorded in config.
    pub explicitly_configured: bool,
    /// True when the plugin cannot run until the user explicitly approves its
    /// requested capabilities (new third-party install or expanded update).
    pub needs_consent: bool,
    /// Capabilities newly added by an update that are awaiting explicit approval.
    #[serde(default)]
    pub pending_expanded: Vec<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub source: Option<String>,
    /// Secret URI scheme handled when `kind == SecretProvider`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub scheme: Option<String>,
    #[serde(default)]
    pub prerequisites: Vec<PluginPrereqView>,
    #[serde(default)]
    pub fields: Vec<FieldSpec>,
    pub requested: Capabilities,
    pub granted: Capabilities,
}

/// All shipped and installed third-party plugins known to the daemon.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "ts", derive(ts_rs::TS))]
pub struct PluginsView {
    pub plugins: Vec<PluginView>,
}

/// Embedded Markdown setup guide for any shipped or third-party plugin.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "ts", derive(ts_rs::TS))]
pub struct PluginGuideView {
    pub plugin: PluginId,
    pub name: String,
    pub markdown: String,
}

/// Result of installing, enabling, disabling, or updating a plugin.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "ts", derive(ts_rs::TS))]
pub struct PluginMutationView {
    pub plugin: PluginView,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub file: Option<String>,
    /// Newly requested capabilities discovered during an update (when non-empty,
    /// the plugin is blocked until re-enabled with `approve_grants: true`).
    #[serde(default)]
    pub expanded: Vec<String>,
}

/// Result of a live plugin test (`sietch plugin test`), including host-captured
/// redacted diagnostics and any capability denial.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "ts", derive(ts_rs::TS))]
pub struct PluginTestView {
    pub plugin: PluginId,
    pub ok: bool,
    pub summary: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub add_only: Option<bool>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub warning: Option<String>,
    #[serde(default)]
    pub vaults: Vec<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub capability_denied: Option<String>,
    #[serde(default)]
    pub logs: Vec<DebugEntry>,
    pub markdown: String,
}
