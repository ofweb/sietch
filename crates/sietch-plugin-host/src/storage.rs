//! Adapts any `storage`-world WASM plugin (such as `b2` or a third-party S3
//! plugin) to [`sietch_repo::Storage`] (ADR-0008).

use std::collections::BTreeMap;
use std::io::{Cursor, Read};
use std::ops::Range;
use std::sync::{Arc, Mutex};

use base64::Engine as _;
use sietch_plugin::{CapabilityPolicy, PluginCall, PluginReply};
use sietch_proto::DebugEntry;
use sietch_repo::{Entry, Storage, StorageError, StorageInfo, StoragePath};

use crate::runtime::{CallOutcome, HostError, PluginHost, SecretLookup};

/// A `sietch_repo::Storage` backed by a sandboxed WASM storage plugin.
pub struct WasmStorage {
    host: Arc<PluginHost>,
    wasm: Arc<[u8]>,
    policy: CapabilityPolicy,
    settings: BTreeMap<String, String>,
    location: String,
    secrets: Arc<dyn SecretLookup>,
    kv: Arc<Mutex<BTreeMap<String, String>>>,
    pack_size: Option<u64>,
}

impl WasmStorage {
    pub fn new(
        host: Arc<PluginHost>,
        wasm: Arc<[u8]>,
        policy: CapabilityPolicy,
        settings: BTreeMap<String, String>,
        location: String,
        secrets: Arc<dyn SecretLookup>,
    ) -> Self {
        Self {
            host,
            wasm,
            policy,
            settings,
            location,
            secrets,
            kv: Arc::new(Mutex::new(BTreeMap::new())),
            // Object stores benefit from larger 16 MiB packs (fewer HTTP requests).
            pack_size: Some(16 * 1024 * 1024),
        }
    }

    /// Runs the plugin's `Health` check and returns both reply and host-captured
    /// redacted debug logs.
    pub fn check_health(&self) -> Result<CallOutcome, HostError> {
        self.invoke(&PluginCall::Health {
            settings: self.settings.clone(),
        })
    }

    fn invoke(&self, call: &PluginCall) -> Result<CallOutcome, HostError> {
        self.host.call(
            &self.wasm,
            self.policy.clone(),
            Arc::clone(&self.secrets),
            Arc::clone(&self.kv),
            call,
        )
    }

    fn map_err(op: &'static str, path: impl Into<String>, msg: String) -> StorageError {
        StorageError::Io {
            operation: op,
            path: path.into(),
            source: std::io::Error::other(msg),
        }
    }

    /// Formats the host debug log into a compact suffix when an operation fails.
    fn format_failure(message: String, debug: &[DebugEntry]) -> String {
        if let Some(last) = debug.iter().rev().find(|d| !d.stderr.is_empty())
            && !message.contains(&last.stderr)
        {
            return format!("{message} ({})", last.stderr);
        }
        message
    }
}

impl Storage for WasmStorage {
    fn location(&self) -> String {
        self.location.clone()
    }

    fn create(&self) -> Result<(), StorageError> {
        let outcome = self
            .invoke(&PluginCall::StorageCreate {
                settings: self.settings.clone(),
            })
            .map_err(|e| Self::map_err("creating", &self.location, e.to_string()))?;
        match outcome.reply {
            PluginReply::Ok { .. } => Ok(()),
            PluginReply::Error { message, .. } => Err(Self::map_err(
                "creating",
                &self.location,
                Self::format_failure(message, &outcome.debug),
            )),
            other => Err(Self::map_err(
                "creating",
                &self.location,
                format!("unexpected storage create reply: {other:?}"),
            )),
        }
    }

    fn info(&self) -> Result<StorageInfo, StorageError> {
        let outcome = self
            .invoke(&PluginCall::StorageInfo {
                settings: self.settings.clone(),
            })
            .map_err(|e| Self::map_err("inspecting", &self.location, e.to_string()))?;
        match outcome.reply {
            PluginReply::StorageInfo {
                add_only, warning, ..
            } => Ok(StorageInfo {
                can_delete: !add_only.unwrap_or(false),
                used: None,
                add_only,
                add_only_warning: warning,
            }),
            PluginReply::Error { message, .. } => Err(Self::map_err(
                "inspecting",
                &self.location,
                Self::format_failure(message, &outcome.debug),
            )),
            other => Err(Self::map_err(
                "inspecting",
                &self.location,
                format!("unexpected storage info reply: {other:?}"),
            )),
        }
    }

    fn list(&self, dir: &StoragePath) -> Result<Vec<Entry>, StorageError> {
        let outcome = self
            .invoke(&PluginCall::StorageList {
                settings: self.settings.clone(),
                prefix: dir.as_str().to_owned(),
            })
            .map_err(|e| Self::map_err("listing", dir.to_string(), e.to_string()))?;
        match outcome.reply {
            PluginReply::StorageList { entries } => {
                let mut out = Vec::with_capacity(entries.len());
                for item in entries {
                    if let Ok(path) = StoragePath::new(item.path) {
                        out.push(Entry {
                            path,
                            size: item.size,
                        });
                    }
                }
                Ok(out)
            }
            PluginReply::Error { message, .. } => Err(Self::map_err(
                "listing",
                dir.to_string(),
                Self::format_failure(message, &outcome.debug),
            )),
            other => Err(Self::map_err(
                "listing",
                dir.to_string(),
                format!("unexpected storage list reply: {other:?}"),
            )),
        }
    }

    fn read(
        &self,
        path: &StoragePath,
        range: Option<Range<u64>>,
    ) -> Result<Box<dyn Read + Send>, StorageError> {
        let outcome = self
            .invoke(&PluginCall::StorageRead {
                settings: self.settings.clone(),
                path: path.as_str().to_owned(),
                range_start: range.as_ref().map(|r| r.start),
                range_end: range.as_ref().map(|r| r.end),
            })
            .map_err(|e| Self::map_err("reading", path.to_string(), e.to_string()))?;
        match outcome.reply {
            PluginReply::StorageData { data_b64 } => {
                let bytes = base64::engine::general_purpose::STANDARD
                    .decode(&data_b64)
                    .map_err(|e| Self::map_err("reading", path.to_string(), e.to_string()))?;
                Ok(Box::new(Cursor::new(bytes)))
            }
            PluginReply::Error {
                not_found: true, ..
            } => Err(StorageError::NotFound(path.clone())),
            PluginReply::Error { message, .. } => Err(Self::map_err(
                "reading",
                path.to_string(),
                Self::format_failure(message, &outcome.debug),
            )),
            other => Err(Self::map_err(
                "reading",
                path.to_string(),
                format!("unexpected storage read reply: {other:?}"),
            )),
        }
    }

    fn write(&self, path: &StoragePath, data: &mut dyn Read) -> Result<(), StorageError> {
        let mut buf = Vec::new();
        data.read_to_end(&mut buf)
            .map_err(|e| Self::map_err("reading input for", path.to_string(), e.to_string()))?;
        let data_b64 = base64::engine::general_purpose::STANDARD.encode(&buf);
        let outcome = self
            .invoke(&PluginCall::StorageWrite {
                settings: self.settings.clone(),
                path: path.as_str().to_owned(),
                data_b64,
            })
            .map_err(|e| Self::map_err("writing", path.to_string(), e.to_string()))?;
        match outcome.reply {
            PluginReply::Ok { .. } => Ok(()),
            PluginReply::Error { message, .. } => Err(Self::map_err(
                "writing",
                path.to_string(),
                Self::format_failure(message, &outcome.debug),
            )),
            other => Err(Self::map_err(
                "writing",
                path.to_string(),
                format!("unexpected storage write reply: {other:?}"),
            )),
        }
    }

    fn remove(&self, path: &StoragePath) -> Result<(), StorageError> {
        let outcome = self
            .invoke(&PluginCall::StorageRemove {
                settings: self.settings.clone(),
                path: path.as_str().to_owned(),
            })
            .map_err(|e| Self::map_err("removing", path.to_string(), e.to_string()))?;
        match outcome.reply {
            PluginReply::Ok { .. } => Ok(()),
            PluginReply::Error {
                not_found: true, ..
            } => Ok(()),
            PluginReply::Error { message, .. } => Err(Self::map_err(
                "removing",
                path.to_string(),
                Self::format_failure(message, &outcome.debug),
            )),
            other => Err(Self::map_err(
                "removing",
                path.to_string(),
                format!("unexpected storage remove reply: {other:?}"),
            )),
        }
    }

    fn pack_size(&self) -> Option<u64> {
        self.pack_size
    }
}
