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
        self.invoke_with_blob(call, None)
    }

    fn invoke_with_blob(
        &self,
        call: &PluginCall,
        blob_in: Option<Arc<[u8]>>,
    ) -> Result<CallOutcome, HostError> {
        self.host.call_with_blob(
            &self.wasm,
            self.policy.clone(),
            Arc::clone(&self.secrets),
            Arc::clone(&self.kv),
            call,
            blob_in,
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
            PluginReply::StorageData {
                data_b64,
                from_blob,
            } => {
                let bytes = if from_blob {
                    outcome.blob_out.unwrap_or_default()
                } else if data_b64.is_empty() {
                    Vec::new()
                } else {
                    base64::engine::general_purpose::STANDARD
                        .decode(&data_b64)
                        .map_err(|e| Self::map_err("reading", path.to_string(), e.to_string()))?
                };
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
        let blob_len = buf.len() as u64;
        let blob_sha1 = sha1_hex(&buf);
        let blob: Arc<[u8]> = Arc::from(buf);
        let outcome = self
            .invoke_with_blob(
                &PluginCall::StorageWrite {
                    settings: self.settings.clone(),
                    path: path.as_str().to_owned(),
                    data_b64: String::new(),
                    blob_len: Some(blob_len),
                    blob_sha1: Some(blob_sha1),
                },
                Some(blob),
            )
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

/// Computes the SHA-1 hex digest of `data` natively on the host without
/// copying large storage packs through WASM linear memory.
fn sha1_hex(data: &[u8]) -> String {
    let mut h0: u32 = 0x6745_2301;
    let mut h1: u32 = 0xEFCD_AB89;
    let mut h2: u32 = 0x98BA_DCFE;
    let mut h3: u32 = 0x1032_5476;
    let mut h4: u32 = 0xC3D2_E1F0;

    let total_len = data.len();
    let bit_len = (total_len as u64).wrapping_mul(8);
    let mut full_blocks = data.chunks_exact(64);
    for block in &mut full_blocks {
        sha1_compress(block, &mut h0, &mut h1, &mut h2, &mut h3, &mut h4);
    }

    let rem = full_blocks.remainder();
    let mut tail = [0_u8; 128];
    tail[..rem.len()].copy_from_slice(rem);
    tail[rem.len()] = 0x80;
    let tail_blocks = if rem.len() < 56 { 64 } else { 128 };
    tail[tail_blocks - 8..tail_blocks].copy_from_slice(&bit_len.to_be_bytes());
    for block in tail[..tail_blocks].chunks_exact(64) {
        sha1_compress(block, &mut h0, &mut h1, &mut h2, &mut h3, &mut h4);
    }
    format!("{h0:08x}{h1:08x}{h2:08x}{h3:08x}{h4:08x}")
}

fn sha1_compress(
    block: &[u8],
    h0: &mut u32,
    h1: &mut u32,
    h2: &mut u32,
    h3: &mut u32,
    h4: &mut u32,
) {
    let mut w = [0_u32; 80];
    for i in 0..16 {
        w[i] = u32::from_be_bytes([
            block[i * 4],
            block[i * 4 + 1],
            block[i * 4 + 2],
            block[i * 4 + 3],
        ]);
    }
    for i in 16..80 {
        w[i] = (w[i - 3] ^ w[i - 8] ^ w[i - 14] ^ w[i - 16]).rotate_left(1);
    }
    let (mut a, mut b, mut c, mut d, mut e) = (*h0, *h1, *h2, *h3, *h4);
    for (i, &word) in w.iter().enumerate() {
        let (f, k) = match i {
            0..=19 => ((b & c) | ((!b) & d), 0x5A82_7999),
            20..=39 => (b ^ c ^ d, 0x6ED9_EBA1),
            40..=59 => ((b & c) | (b & d) | (c & d), 0x8F1B_BCDC),
            _ => (b ^ c ^ d, 0xCA62_C1D6),
        };
        let temp = a
            .rotate_left(5)
            .wrapping_add(f)
            .wrapping_add(e)
            .wrapping_add(k)
            .wrapping_add(word);
        e = d;
        d = c;
        c = b.rotate_left(30);
        b = a;
        a = temp;
    }
    *h0 = h0.wrapping_add(a);
    *h1 = h1.wrapping_add(b);
    *h2 = h2.wrapping_add(c);
    *h3 = h3.wrapping_add(d);
    *h4 = h4.wrapping_add(e);
}
