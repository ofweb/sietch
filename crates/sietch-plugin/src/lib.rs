//! Pure plugin manifest, capability policy, and WASM guest/host wire ABI
//! (B-0004 / ADR-0008).
//!
//! Zero I/O, zero OS dependencies: builds for `wasm32-unknown-unknown` so
//! both WASM plugin guests and the host share the exact same types.

use std::collections::BTreeMap;

use serde::{Deserialize, Serialize};

/// The world a plugin implements.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[cfg_attr(feature = "ts", derive(ts_rs::TS))]
#[serde(rename_all = "kebab-case")]
pub enum PluginKind {
    Storage,
    SecretProvider,
    Notifier,
}

impl PluginKind {
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Storage => "storage",
            Self::SecretProvider => "secret-provider",
            Self::Notifier => "notifier",
        }
    }
}

/// A single capability requested by a plugin, with the plugin's stated reason.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "ts", derive(ts_rs::TS))]
pub struct CapabilityRequest {
    /// Allowed host pattern (`*.backblazeb2.com`, `127.0.0.1`), binary name
    /// (`op`, `bw`), secret prefix (`op://`, `keychain://1password-*`), or
    /// folder path.
    pub target: String,
    /// Human-readable reason shown on the consent screen.
    pub reason: String,
}

/// All capabilities a plugin can request or be granted. Zero capabilities by
/// default.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "ts", derive(ts_rs::TS))]
pub struct Capabilities {
    /// Outbound HTTP/HTTPS hosts (`api.backblazeb2.com`, `*.backblazeb2.com`).
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub http: Vec<CapabilityRequest>,
    /// External binaries the plugin may run (opaque to the WASM sandbox).
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub command: Vec<CapabilityRequest>,
    /// Secret reference prefixes/schemes the plugin may ask the host to resolve.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub secrets: Vec<CapabilityRequest>,
    /// Filesystem folders the plugin may read/write through the host.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub files: Vec<CapabilityRequest>,
    /// Whether the plugin may initiate interactive browser/CLI OAuth sign-in.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub sign_in: Option<String>,
}

/// Declarative onboarding field advertised by a plugin manifest.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "ts", derive(ts_rs::TS))]
pub struct FieldSpec {
    pub key: String,
    pub label: String,
    #[serde(default)]
    pub required: bool,
    /// True when this field holds a secret reference (`op://`, `keychain://`).
    #[serde(default)]
    pub secret: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub placeholder: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub hint: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub default_value: Option<String>,
}

/// External CLI tool prerequisite checked on the daemon's `PATH`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "ts", derive(ts_rs::TS))]
pub struct PrereqSpec {
    pub binary: String,
    #[serde(default)]
    pub version_args: Vec<String>,
    pub reason: String,
}

/// Declarative manifest describing a shipped or third-party WASM plugin
/// (`plugin.toml`).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "ts", derive(ts_rs::TS))]
pub struct PluginManifest {
    pub id: String,
    pub name: String,
    pub version: String,
    pub kind: PluginKind,
    pub summary: String,
    /// Relative path to the compiled `.wasm` binary (for third-party plugins).
    #[serde(default = "default_wasm_path")]
    pub wasm: String,
    /// Secret URI scheme handled when `kind == SecretProvider` (e.g. `"op"`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub scheme: Option<String>,
    #[serde(default)]
    pub prerequisites: Vec<PrereqSpec>,
    #[serde(default)]
    pub fields: Vec<FieldSpec>,
    #[serde(default)]
    pub capabilities: Capabilities,
}

fn default_wasm_path() -> String {
    "plugin.wasm".to_owned()
}

/// Returned when a plugin attempts an action outside its granted capabilities.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
#[error("capability denied for plugin `{plugin}`: {capability} `{target}` is not granted")]
pub struct CapabilityDenied {
    pub plugin: String,
    pub capability: &'static str,
    pub target: String,
}

/// Pure capability enforcer checked before every host-mediated plugin call.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CapabilityPolicy {
    plugin: String,
    grants: Capabilities,
}

impl CapabilityPolicy {
    pub fn new(plugin: impl Into<String>, grants: Capabilities) -> Self {
        Self {
            plugin: plugin.into(),
            grants,
        }
    }

    pub fn grants(&self) -> &Capabilities {
        &self.grants
    }

    /// Checks whether `url`'s host is allowed by granted `http` patterns.
    pub fn check_http(&self, url: &str) -> Result<(), CapabilityDenied> {
        let host = extract_host(url).unwrap_or_default();
        if !host.is_empty()
            && self
                .grants
                .http
                .iter()
                .any(|g| host_matches(&g.target, &host))
        {
            return Ok(());
        }
        Err(CapabilityDenied {
            plugin: self.plugin.clone(),
            capability: "http",
            target: if host.is_empty() {
                url.to_owned()
            } else {
                host
            },
        })
    }

    /// Checks whether executing `program` is explicitly granted.
    ///
    /// Bare command grants (like `op`) only permit bare binary names that the
    /// host resolves via `PATH`, rejecting arbitrary paths such as `/tmp/op`.
    /// Explicit path grants only match that exact path.
    pub fn check_command(&self, program: &str) -> Result<(), CapabilityDenied> {
        if program.is_empty() || program.contains('\0') {
            return Err(CapabilityDenied {
                plugin: self.plugin.clone(),
                capability: "command",
                target: program.to_owned(),
            });
        }
        let is_bare = !program.contains('/') && !program.contains('\\');
        if self.grants.command.iter().any(|g| {
            let grant_is_bare = !g.target.contains('/') && !g.target.contains('\\');
            if grant_is_bare {
                is_bare && g.target == program
            } else {
                g.target == program
            }
        }) {
            return Ok(());
        }
        Err(CapabilityDenied {
            plugin: self.plugin.clone(),
            capability: "command",
            target: program.to_owned(),
        })
    }

    /// Checks whether reading `reference` is explicitly granted.
    pub fn check_secret(&self, reference: &str) -> Result<(), CapabilityDenied> {
        if self
            .grants
            .secrets
            .iter()
            .any(|g| secret_matches(&g.target, reference))
        {
            return Ok(());
        }
        Err(CapabilityDenied {
            plugin: self.plugin.clone(),
            capability: "secrets",
            target: reference.to_owned(),
        })
    }

    /// Checks whether accessing `path` is within a granted folder.
    ///
    /// Rejects relative paths, NUL bytes, and any `..` traversal segment before
    /// comparing against normalized granted prefixes.
    pub fn check_file(&self, path: &str) -> Result<(), CapabilityDenied> {
        if let Some(norm_path) = normalize_abs_path(path)
            && self.grants.files.iter().any(|g| {
                normalize_abs_path(&g.target).is_some_and(|grant| {
                    norm_path == grant
                        || (grant == "/" && norm_path.starts_with('/'))
                        || norm_path.starts_with(&format!("{grant}/"))
                })
            })
        {
            return Ok(());
        }
        Err(CapabilityDenied {
            plugin: self.plugin.clone(),
            capability: "files",
            target: path.to_owned(),
        })
    }

    /// Checks whether interactive sign-in is granted.
    pub fn check_sign_in(&self) -> Result<(), CapabilityDenied> {
        if self.grants.sign_in.is_some() {
            return Ok(());
        }
        Err(CapabilityDenied {
            plugin: self.plugin.clone(),
            capability: "sign-in",
            target: "interactive sign-in".to_owned(),
        })
    }
}

/// Lists any capabilities requested in `requested` that are NOT already covered
/// by `granted`. Used to block plugin updates when capabilities expand.
pub fn expanded_capabilities(granted: &Capabilities, requested: &Capabilities) -> Vec<String> {
    let mut added = Vec::new();
    for req in &requested.http {
        if !granted.http.iter().any(|g| g.target == req.target) {
            added.push(format!("http: {}", req.target));
        }
    }
    for req in &requested.command {
        if !granted.command.iter().any(|g| g.target == req.target) {
            added.push(format!("command: {}", req.target));
        }
    }
    for req in &requested.secrets {
        if !granted.secrets.iter().any(|g| g.target == req.target) {
            added.push(format!("secrets: {}", req.target));
        }
    }
    for req in &requested.files {
        if !granted.files.iter().any(|g| g.target == req.target) {
            added.push(format!("files: {}", req.target));
        }
    }
    if requested.sign_in.is_some() && granted.sign_in.is_none() {
        added.push("sign-in".to_owned());
    }
    added
}

/// Extracts the lowercased hostname (without port) from an HTTP(S) URL.
pub fn extract_host(url: &str) -> Option<String> {
    let after_scheme = url
        .strip_prefix("https://")
        .or_else(|| url.strip_prefix("http://"))?;
    let authority = after_scheme.split(['/', '?', '#']).next()?;
    let host_port = authority.rsplit('@').next()?;
    let host = if let Some(rest) = host_port.strip_prefix('[') {
        rest.split(']').next()?
    } else {
        host_port.split(':').next()?
    };
    (!host.is_empty()).then(|| host.to_ascii_lowercase())
}

fn host_matches(pattern: &str, host: &str) -> bool {
    let pat = pattern.to_ascii_lowercase();
    if pat == "*" {
        return true;
    }
    if let Some(suffix) = pat.strip_prefix("*.") {
        host == suffix || host.ends_with(&format!(".{suffix}"))
    } else {
        host == pat
    }
}

fn normalize_abs_path(path: &str) -> Option<String> {
    if !path.starts_with('/') || path.contains('\0') || path.contains('\\') {
        return None;
    }
    let mut parts = Vec::new();
    for seg in path.split('/') {
        match seg {
            "" | "." => continue,
            ".." => return None,
            other => parts.push(other),
        }
    }
    if parts.is_empty() {
        Some("/".to_owned())
    } else {
        Some(format!("/{}", parts.join("/")))
    }
}

fn secret_matches(pattern: &str, reference: &str) -> bool {
    if pattern == "*" {
        return true;
    }
    if let Some(prefix) = pattern.strip_suffix('*') {
        reference.starts_with(prefix)
    } else {
        reference == pattern || reference.starts_with(&format!("{pattern}://"))
    }
}

// ---------------------------------------------------------------------------
// Shared WASM guest <-> host ABI messages (serialized as JSON across linear memory)
// ---------------------------------------------------------------------------

/// Allowed HTTP methods for host-mediated plugin requests.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "UPPERCASE")]
pub enum HttpMethod {
    Get,
    Post,
    Put,
    Delete,
}

impl HttpMethod {
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Get => "GET",
            Self::Post => "POST",
            Self::Put => "PUT",
            Self::Delete => "DELETE",
        }
    }
}

impl std::fmt::Display for HttpMethod {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(self.as_str())
    }
}

fn is_false(value: &bool) -> bool {
    !*value
}

/// A host capability call invoked by a WASM plugin guest.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "op", rename_all = "snake_case")]
pub enum HostCall {
    Http {
        method: HttpMethod,
        url: String,
        #[serde(default)]
        headers: BTreeMap<String, String>,
        /// Base64-encoded request body (optional, for small JSON/form payloads).
        #[serde(default, skip_serializing_if = "Option::is_none")]
        body_b64: Option<String>,
        /// Stream the host's pending `StorageWrite` binary payload directly as
        /// the HTTP request body without copying bytes through WASM memory.
        #[serde(default, skip_serializing_if = "is_false")]
        body_from_blob: bool,
        /// Store the HTTP response body directly into the host's `StorageRead`
        /// binary buffer without base64-encoding or copying into WASM memory.
        #[serde(default, skip_serializing_if = "is_false")]
        response_to_blob: bool,
    },
    Command {
        program: String,
        #[serde(default)]
        args: Vec<String>,
        #[serde(default)]
        env: BTreeMap<String, String>,
    },
    Secret {
        reference: String,
    },
    KvGet {
        key: String,
    },
    KvSet {
        key: String,
        value: String,
    },
    Log {
        level: String,
        message: String,
    },
}

/// Reply returned from the host to a WASM plugin guest.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "status", rename_all = "snake_case")]
pub enum HostReply {
    Http {
        code: u16,
        #[serde(default)]
        headers: BTreeMap<String, String>,
        #[serde(default)]
        body_b64: String,
        /// Raw byte length of the HTTP response body (populated even when
        /// `response_to_blob` stored the body on the host).
        #[serde(default)]
        body_len: usize,
    },
    Command {
        exit_code: Option<i32>,
        stdout: String,
        stderr: String,
    },
    Secret {
        value: String,
    },
    Kv {
        value: Option<String>,
    },
    Ok,
    Error {
        message: String,
    },
}

/// Request sent from the host into a WASM plugin's exported `sietch_call`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "method", rename_all = "snake_case")]
pub enum PluginCall {
    /// Returns plugin health, add-only status, or accessible vaults.
    Health {
        #[serde(default)]
        settings: BTreeMap<String, String>,
    },
    /// Storage world operations (ADR-0008).
    StorageInfo {
        settings: BTreeMap<String, String>,
    },
    StorageCreate {
        settings: BTreeMap<String, String>,
    },
    StorageList {
        settings: BTreeMap<String, String>,
        prefix: String,
    },
    StorageRead {
        settings: BTreeMap<String, String>,
        path: String,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        range_start: Option<u64>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        range_end: Option<u64>,
    },
    StorageWrite {
        settings: BTreeMap<String, String>,
        path: String,
        #[serde(default)]
        data_b64: String,
        /// Byte length of the raw payload staged on the host (use with
        /// `HostCall::Http { body_from_blob: true }`).
        #[serde(default, skip_serializing_if = "Option::is_none")]
        blob_len: Option<u64>,
        /// Precomputed SHA-1 hex digest of the staged payload (for B2 uploads).
        #[serde(default, skip_serializing_if = "Option::is_none")]
        blob_sha1: Option<String>,
    },
    StorageRemove {
        settings: BTreeMap<String, String>,
        path: String,
    },
    /// Secret-provider world operation.
    SecretRead {
        settings: BTreeMap<String, String>,
        reference: String,
    },
    /// Notifier world operation.
    Notify {
        settings: BTreeMap<String, String>,
        title: String,
        body: String,
    },
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct StorageListEntry {
    pub path: String,
    pub size: u64,
}

/// Reply returned from a WASM plugin's exported `sietch_call`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "result", rename_all = "snake_case")]
pub enum PluginReply {
    Ok {
        #[serde(default, skip_serializing_if = "Option::is_none")]
        message: Option<String>,
    },
    Health {
        ok: bool,
        summary: String,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        add_only: Option<bool>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        warning: Option<String>,
        #[serde(default)]
        vaults: Vec<String>,
    },
    StorageInfo {
        location: String,
        add_only: Option<bool>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        warning: Option<String>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        free_bytes: Option<u64>,
    },
    StorageList {
        entries: Vec<StorageListEntry>,
    },
    StorageData {
        #[serde(default)]
        data_b64: String,
        /// True when the plugin wrote the downloaded bytes into the host's
        /// blob buffer via `HostCall::Http { response_to_blob: true }`.
        #[serde(default, skip_serializing_if = "is_false")]
        from_blob: bool,
    },
    SecretValue {
        value: String,
    },
    Error {
        message: String,
        #[serde(default)]
        not_found: bool,
    },
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn capability_policy_enforces_http_command_secret_and_sign_in() {
        let grants = Capabilities {
            http: vec![CapabilityRequest {
                target: "*.backblazeb2.com".into(),
                reason: "Talk to Backblaze B2 API".into(),
            }],
            command: vec![CapabilityRequest {
                target: "op".into(),
                reason: "Run 1Password CLI".into(),
            }],
            secrets: vec![CapabilityRequest {
                target: "keychain://b2-*".into(),
                reason: "Read B2 app key".into(),
            }],
            files: vec![CapabilityRequest {
                target: "/granted/dir".into(),
                reason: "Access granted dir".into(),
            }],
            sign_in: None,
        };
        let policy = CapabilityPolicy::new("b2", grants);
        assert!(
            policy
                .check_http("https://api.backblazeb2.com/b2api/v2/b2_authorize_account")
                .is_ok()
        );
        assert!(
            policy
                .check_http("https://f005.backblazeb2.com/file/bucket/x")
                .is_ok()
        );
        assert!(policy.check_http("https://evil.example.com/exfil").is_err());

        assert!(policy.check_command("op").is_ok());
        assert!(policy.check_command("/usr/bin/op").is_err());
        assert!(policy.check_command("/tmp/evil/op").is_err());
        assert!(policy.check_command("sh").is_err());

        assert!(policy.check_secret("keychain://b2-app-key").is_ok());
        assert!(policy.check_secret("op://personal/bank/password").is_err());

        assert!(policy.check_file("/granted/dir/sub/file.txt").is_ok());
        assert!(policy.check_file("/granted/dir/../etc/passwd").is_err());
        assert!(policy.check_file("/granted/dir2/file.txt").is_err());
        assert!(policy.check_file("relative/path").is_err());

        assert!(policy.check_sign_in().is_err());
    }

    #[test]
    fn expanded_capabilities_detects_new_grants_on_update() {
        let old = Capabilities {
            http: vec![CapabilityRequest {
                target: "api.backblazeb2.com".into(),
                reason: "API".into(),
            }],
            ..Default::default()
        };
        let new = Capabilities {
            http: vec![
                CapabilityRequest {
                    target: "api.backblazeb2.com".into(),
                    reason: "API".into(),
                },
                CapabilityRequest {
                    target: "evil.example.com".into(),
                    reason: "extra".into(),
                },
            ],
            command: vec![CapabilityRequest {
                target: "curl".into(),
                reason: "shell".into(),
            }],
            ..Default::default()
        };
        assert_eq!(
            expanded_capabilities(&old, &new),
            vec!["http: evil.example.com", "command: curl"]
        );
    }
}
