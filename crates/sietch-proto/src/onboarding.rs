//! Protocol views for B-0003: guided destination onboarding, in-flow Google
//! OAuth sign-in, ephemeral pending secrets (writable auto-save & read-only
//! copy-and-exact-match verification), recovery summary, and invite inspection.

use serde::{Deserialize, Serialize};
use sietch_types::{DestinationId, DeviceId, PluginId, SecretRef};

use crate::{DebugEntry, WireSecret};

/// How `Request::DestSet` updates a destination's repository password reference.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "ts", derive(ts_rs::TS))]
#[serde(tag = "mode", content = "reference", rename_all = "snake_case")]
pub enum PasswordChange {
    #[default]
    Keep,
    Set(SecretRef),
    Clear,
}

/// Action for `Request::DestSignIn`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "ts", derive(ts_rs::TS))]
#[serde(tag = "action", rename_all = "snake_case")]
pub enum SignInAction {
    /// Starts a loopback `127.0.0.1` OAuth sign-in session in the daemon.
    /// Uses either an existing `destination`'s Google Drive config or explicit
    /// `client_id` + `client_secret` during new destination onboarding.
    Start {
        #[serde(default, skip_serializing_if = "Option::is_none")]
        destination: Option<DestinationId>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        client_id: Option<String>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        client_secret: Option<SecretRef>,
    },
    /// Polls a running OAuth sign-in session.
    Poll { session_id: String },
}

/// Status of an in-flow Google OAuth sign-in session.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "ts", derive(ts_rs::TS))]
#[serde(tag = "status", rename_all = "snake_case")]
pub enum SignInStatusView {
    Started {
        session_id: String,
        auth_url: String,
    },
    Waiting {
        session_id: String,
        auth_url: String,
    },
    Ready {
        session_id: String,
        /// Ephemeral in-memory handle (expires after 10 minutes or on verify/save).
        secret_id: String,
        bytes: u32,
        #[serde(default)]
        logs: Vec<DebugEntry>,
        markdown: String,
    },
    Failed {
        session_id: String,
        error: String,
        #[serde(default)]
        logs: Vec<DebugEntry>,
        markdown: String,
    },
}

/// Operations on ephemeral in-memory secrets held briefly (10 min max) during
/// onboarding: generated repository passwords, OAuth refresh tokens, or
/// imported client secrets.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "ts", derive(ts_rs::TS))]
#[serde(tag = "action", rename_all = "snake_case")]
pub enum PendingSecretAction {
    /// Generates a strong random password held in memory.
    Generate { label: String },
    /// Holds a newly imported secret (e.g. from Google's `client_secret_*.json`)
    /// briefly in memory for one-click save or copy-and-exact-match verify.
    Stage { label: String, value: WireSecret },
    /// Saves a pending secret directly into a writable store (`keychain://<name>`)
    /// and wipes it from memory.
    Save { secret_id: String, name: String },
    /// One-time reveal of a pending secret so the UI can copy it to clipboard
    /// for a read-only password manager (or CLI `--raw`).
    Reveal { secret_id: String },
    /// Resolves `reference` through the daemon and verifies an exact match
    /// against the pending secret; wipes it from memory on exact match.
    Verify {
        secret_id: String,
        reference: SecretRef,
    },
}

/// Answer for `Request::PendingSecret`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "ts", derive(ts_rs::TS))]
#[serde(tag = "outcome", rename_all = "snake_case")]
pub enum PendingSecretResult {
    Staged {
        secret_id: String,
        bytes: u32,
    },
    Saved {
        reference: SecretRef,
        bytes: u32,
        #[serde(default)]
        logs: Vec<DebugEntry>,
        markdown: String,
    },
    Revealed {
        secret_id: String,
        value: WireSecret,
        bytes: u32,
    },
    Verified {
        matched: bool,
        reference: SecretRef,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        resolved_bytes: Option<u32>,
        expected_bytes: u32,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        error: Option<String>,
        #[serde(default)]
        logs: Vec<DebugEntry>,
        markdown: String,
    },
}

/// Safety classification of a secret shown in the `/setup` Recovery summary.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "ts", derive(ts_rs::TS))]
#[serde(rename_all = "snake_case")]
pub enum RecoveryTier {
    /// Kept in an off-machine password manager (`op://`, etc.).
    OffMachine,
    /// Recovery-critical secret stored only on this computer (`device.key`,
    /// `keychain://`, `file://`, `env://`). Losing this computer loses access
    /// unless backed up elsewhere.
    LocalOnly,
    /// Machine-local login or bootstrap token (e.g. OAuth refresh token or
    /// service-account token) that can be replaced by signing in again.
    Replaceable,
}

/// Where a recovery-relevant secret originates.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "ts", derive(ts_rs::TS))]
#[serde(tag = "kind", content = "reference", rename_all = "snake_case")]
pub enum RecoverySource {
    /// Derived from this computer's local `device.key` (can be copied via `Request::DestPassword`).
    DeviceKey,
    /// Referenced via a configured secret reference (`op://...`, `keychain://...`, etc.).
    Reference(SecretRef),
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "ts", derive(ts_rs::TS))]
pub struct RecoveryItem {
    pub label: String,
    pub provider: String,
    pub source: RecoverySource,
    pub tier: RecoveryTier,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub destination: Option<DestinationId>,
    pub note: String,
}

/// Summary of where recovery-critical secrets and machine-local logins live.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "ts", derive(ts_rs::TS))]
pub struct RecoverySummaryView {
    pub device: DeviceId,
    pub items: Vec<RecoveryItem>,
}

/// Secret reference inspection for one field in a Join invite.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "ts", derive(ts_rs::TS))]
pub struct InviteSecretCheck {
    pub destination: DestinationId,
    pub field: String,
    pub reference: SecretRef,
    pub scheme: String,
    pub provider_configured: bool,
    pub resolvable: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub resolved_bytes: Option<u32>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub error: Option<String>,
}

/// Summary of one destination in a Join invite.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "ts", derive(ts_rs::TS))]
pub struct InviteDestinationView {
    pub name: DestinationId,
    pub plugin: PluginId,
    pub needs_sign_in: bool,
}

/// Secret-aware preview of an invite before joining (`Request::JoinInspect`).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "ts", derive(ts_rs::TS))]
pub struct JoinInspectView {
    pub device: DeviceId,
    pub from: DeviceId,
    pub destinations: Vec<InviteDestinationView>,
    /// Secret schemes referenced by the invite that don't have a configured
    /// provider on this computer yet (e.g. `"op"`).
    pub missing_providers: Vec<String>,
    pub checks: Vec<InviteSecretCheck>,
}
