//! Protocol views for native OS credentials, secret providers, live health
//! checks, reference testing, and redacted debug logs (B-0002 / PDR-0002).

use std::fmt::{self, Write as _};

use serde::{Deserialize, Serialize};
use sietch_types::SecretRef;
use zeroize::Zeroize;

use crate::{CredsHealth, ToolCheck};

/// Redacted wire wrapper for secrets sent from a client to the daemon
/// (ADR-0018). Never prints its value in `Debug`, zeroizes on drop, and
/// serializes transparently as a JSON string for the protocol and web UI.
#[derive(Clone, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "ts", derive(ts_rs::TS))]
#[cfg_attr(feature = "ts", ts(type = "string"))]
#[serde(transparent)]
pub struct WireSecret(String);

impl WireSecret {
    pub fn new(value: impl Into<String>) -> Self {
        Self(value.into())
    }

    pub fn expose(&self) -> &str {
        &self.0
    }

    pub fn is_empty(&self) -> bool {
        self.0.is_empty()
    }

    pub fn into_inner(mut self) -> String {
        std::mem::take(&mut self.0)
    }
}

impl fmt::Debug for WireSecret {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "WireSecret(<redacted, {} bytes>)", self.0.len())
    }
}

impl Drop for WireSecret {
    fn drop(&mut self) {
        self.0.zeroize();
    }
}

/// Redacted environment variable metadata shown in debug logs (never values).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "ts", derive(ts_rs::TS))]
pub struct RedactedEnv {
    pub name: String,
    pub redacted: String,
}

/// One redacted execution step captured by the host/daemon.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "ts", derive(ts_rs::TS))]
pub struct DebugEntry {
    pub action: String,
    pub program: String,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub args: Vec<String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub env: Vec<RedactedEnv>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub exit_code: Option<i32>,
    pub duration_ms: u64,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub stderr: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub detail: Option<String>,
}

/// A vault accessible to a password-manager service account.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "ts", derive(ts_rs::TS))]
pub struct VaultView {
    pub id: String,
    pub name: String,
}

/// A configured secret provider (never carries plaintext bootstrap tokens).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "ts", derive(ts_rs::TS))]
pub struct SecretProviderView {
    pub name: String,
    pub kind: String,
    pub scheme: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub token_ref: Option<SecretRef>,
    pub has_token: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub vault: Option<String>,
    pub writable: bool,
}

/// Complete view of secret stores and configured providers for this computer.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "ts", derive(ts_rs::TS))]
pub struct SecretsView {
    /// `"keychain"` or the name of a configured provider.
    pub default_provider: String,
    pub keychain: CredsHealth,
    /// Names of credentials sealed in `keychain://` (never their values).
    pub stored_credentials: Vec<String>,
    pub providers: Vec<SecretProviderView>,
    /// Live status of the `op` binary on the daemon's `PATH`.
    pub one_password_cli: ToolCheck,
    /// Embedded Markdown setup guide (`docs/1password.md`).
    pub one_password_guide: String,
}

/// Outcome of a live secret-provider health check.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "ts", derive(ts_rs::TS))]
#[serde(tag = "status", rename_all = "snake_case")]
pub enum SecretHealthStatus {
    Connected {
        #[serde(default)]
        vaults: Vec<VaultView>,
    },
    Failed {
        error: String,
    },
}

/// Result of a live provider health check (`sietch secrets health`).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "ts", derive(ts_rs::TS))]
pub struct SecretHealthView {
    pub provider: String,
    pub summary: String,
    #[serde(flatten)]
    pub outcome: SecretHealthStatus,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub cli_path: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub cli_version: Option<String>,
    #[serde(default)]
    pub logs: Vec<DebugEntry>,
    pub markdown: String,
}

impl SecretHealthView {
    pub fn is_ok(&self) -> bool {
        matches!(self.outcome, SecretHealthStatus::Connected { .. })
    }
}

/// Outcome of testing a secret reference through the daemon.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "ts", derive(ts_rs::TS))]
#[serde(tag = "status", rename_all = "snake_case")]
pub enum SecretTestOutcome {
    Resolved { bytes: u32 },
    Failed { error: String },
}

/// Result of testing a secret reference through the daemon (`sietch secrets test`).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "ts", derive(ts_rs::TS))]
pub struct SecretTestView {
    pub reference: SecretRef,
    #[serde(flatten)]
    pub outcome: SecretTestOutcome,
    pub duration_ms: u64,
    #[serde(default)]
    pub logs: Vec<DebugEntry>,
    pub markdown: String,
}

impl SecretTestView {
    pub fn is_ok(&self) -> bool {
        matches!(self.outcome, SecretTestOutcome::Resolved { .. })
    }
}

/// Formats redacted debug entries into copyable Markdown.
pub fn format_debug_markdown(title: &str, summary: &str, entries: &[DebugEntry]) -> String {
    let mut out = String::new();
    let _ = writeln!(out, "## {title}");
    let _ = writeln!(out);
    let _ = writeln!(out, "{summary}");
    if !entries.is_empty() {
        let _ = writeln!(out);
        let _ = writeln!(out, "### Debug log (redacted)");
        for entry in entries {
            let cmd = if entry.args.is_empty() {
                entry.program.clone()
            } else {
                format!("{} {}", entry.program, entry.args.join(" "))
            };
            let exit = entry
                .exit_code
                .map_or_else(|| "none".to_owned(), |c| c.to_string());
            let _ = writeln!(
                out,
                "- **{}**: `{cmd}` (exit `{exit}`, {} ms)",
                entry.action, entry.duration_ms
            );
            for env in &entry.env {
                let _ = writeln!(out, "  - env `{}` = `{}`", env.name, env.redacted);
            }
            if let Some(detail) = &entry.detail {
                let _ = writeln!(out, "  - detail: {detail}");
            }
            if !entry.stderr.trim().is_empty() {
                let _ = writeln!(out, "  ```text\n  {}\n  ```", entry.stderr.trim());
            }
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn wire_secret_redacts_debug() {
        let secret = WireSecret::new("super-secret-token");
        let dbg = format!("{secret:?}");
        assert!(!dbg.contains("super-secret-token"));
        assert!(dbg.contains("<redacted"));
    }

    #[test]
    fn formats_redacted_debug_markdown() {
        let md = format_debug_markdown(
            "Secret check",
            "Resolved (35 bytes)",
            &[DebugEntry {
                action: "op read".into(),
                program: "/usr/bin/op".into(),
                args: vec!["read".into(), "op://sietch/drive/secret".into()],
                env: vec![RedactedEnv {
                    name: "OP_SERVICE_ACCOUNT_TOKEN".into(),
                    redacted: "[redacted, 94 bytes]".into(),
                }],
                exit_code: Some(0),
                duration_ms: 120,
                stderr: String::new(),
                detail: Some("resolved 35 bytes".into()),
            }],
        );
        assert!(md.contains("## Secret check"));
        assert!(md.contains("OP_SERVICE_ACCOUNT_TOKEN"));
        assert!(md.contains("[redacted, 94 bytes]"));
        assert!(md.contains("120 ms"));
    }
}
