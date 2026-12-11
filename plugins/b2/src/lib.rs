//! Shipped Backblaze B2 storage WASM plugin with add-only ransomware
//! protection (B-0004 S3).

use std::collections::BTreeMap;

use serde::Deserialize;
use sietch_plugin_sdk::{
    PluginCall, PluginReply, StorageListEntry, b64_decode, b64_encode, dispatch, http, secret,
};

#[unsafe(no_mangle)]
pub extern "C" fn sietch_call(ptr: i32, len: i32) -> u64 {
    dispatch(ptr, len, handle)
}

#[derive(Deserialize)]
struct AuthResponse {
    #[serde(rename = "authorizationToken")]
    authorization_token: String,
    #[serde(rename = "apiUrl")]
    api_url: String,
    #[serde(rename = "downloadUrl")]
    download_url: String,
    #[serde(rename = "accountId")]
    account_id: String,
    #[serde(default)]
    allowed: Option<Allowed>,
}

#[derive(Deserialize)]
struct Allowed {
    #[serde(default)]
    capabilities: Vec<String>,
    #[serde(rename = "bucketId", default)]
    bucket_id: Option<String>,
    #[serde(rename = "bucketName", default)]
    bucket_name: Option<String>,
}

#[derive(Deserialize)]
struct BucketsResponse {
    #[serde(default)]
    buckets: Vec<BucketItem>,
}

#[derive(Deserialize)]
struct BucketItem {
    #[serde(rename = "bucketId")]
    bucket_id: String,
    #[serde(rename = "bucketName")]
    bucket_name: String,
}

#[derive(Deserialize)]
struct UploadUrlResponse {
    #[serde(rename = "uploadUrl")]
    upload_url: String,
    #[serde(rename = "authorizationToken")]
    authorization_token: String,
}

#[derive(Deserialize)]
struct ListFilesResponse {
    #[serde(default)]
    files: Vec<B2File>,
    #[serde(rename = "nextFileName", default)]
    next_file_name: Option<String>,
}

#[derive(Deserialize)]
struct B2File {
    #[serde(rename = "fileName")]
    file_name: String,
    #[serde(rename = "contentLength", default)]
    content_length: u64,
    #[serde(default)]
    action: String,
}

struct Session {
    auth: AuthResponse,
    bucket_id: String,
    bucket_name: String,
    prefix: String,
    add_only: bool,
    warning: Option<String>,
}

impl Session {
    fn full_name(&self, rel: &str) -> String {
        let rel = rel.trim_start_matches('/');
        if self.prefix.is_empty() {
            rel.to_owned()
        } else if rel.is_empty() {
            format!("{}/", self.prefix)
        } else {
            format!("{}/{rel}", self.prefix)
        }
    }

    fn strip_prefix<'a>(&self, full: &'a str) -> Option<&'a str> {
        if self.prefix.is_empty() {
            Some(full.trim_start_matches('/'))
        } else {
            full.strip_prefix(&format!("{}/", self.prefix))
        }
    }
}

fn authorize(settings: &BTreeMap<String, String>) -> Result<Session, String> {
    let bucket_name = settings
        .get("bucket")
        .filter(|s| !s.trim().is_empty())
        .ok_or_else(|| "B2 destination requires `bucket`".to_owned())?
        .trim()
        .to_owned();
    let key_id = settings
        .get("key_id")
        .filter(|s| !s.trim().is_empty())
        .ok_or_else(|| "B2 destination requires `key_id`".to_owned())?
        .trim()
        .to_owned();
    let app_key_ref = settings
        .get("app_key")
        .filter(|s| !s.trim().is_empty())
        .ok_or_else(|| "B2 destination requires `app_key` (a secret reference)".to_owned())?;
    let prefix = settings
        .get("prefix")
        .map(|s| s.trim().trim_matches('/').to_owned())
        .unwrap_or_else(|| "sietch".to_owned());
    let api_base = settings
        .get("api_url")
        .filter(|s| !s.trim().is_empty())
        .map(|s| s.trim_end_matches('/').to_owned())
        .unwrap_or_else(|| "https://api.backblazeb2.com".to_owned());

    let app_key = secret(app_key_ref)?;
    let basic = b64_encode(format!("{key_id}:{app_key}").as_bytes());
    let mut headers = BTreeMap::new();
    headers.insert("Authorization".to_owned(), format!("Basic {basic}"));

    let url = format!("{api_base}/b2api/v2/b2_authorize_account");
    let (code, _, body) = http("GET", &url, headers, None)?;
    if code != 200 {
        return Err(format!(
            "Backblaze B2 authorization failed (HTTP {code}): {}",
            String::from_utf8_lossy(&body).trim()
        ));
    }
    let auth: AuthResponse =
        serde_json::from_slice(&body).map_err(|e| format!("invalid B2 auth response: {e}"))?;

    let caps = auth
        .allowed
        .as_ref()
        .map(|a| a.capabilities.as_slice())
        .unwrap_or(&[]);
    let has_delete = caps.iter().any(|c| c == "deleteFiles");
    let has_write = caps.iter().any(|c| c == "writeFiles");
    let add_only = has_write && !has_delete;
    let warning = if has_delete {
        Some(
            "Warning: this B2 application key includes `deleteFiles` and can permanently delete backups. \
             Create a per-device key without `deleteFiles` for add-only ransomware protection."
                .to_owned(),
        )
    } else if !has_write {
        Some("Warning: this B2 key does not include `writeFiles` capability.".to_owned())
    } else {
        None
    };

    let bucket_id = if let Some(allowed) = &auth.allowed
        && let Some(id) = &allowed.bucket_id
        && allowed
            .bucket_name
            .as_deref()
            .is_none_or(|n| n == bucket_name)
    {
        id.clone()
    } else {
        resolve_bucket_id(&auth, &bucket_name)?
    };

    Ok(Session {
        auth,
        bucket_id,
        bucket_name,
        prefix,
        add_only,
        warning,
    })
}

fn resolve_bucket_id(auth: &AuthResponse, bucket_name: &str) -> Result<String, String> {
    let mut headers = BTreeMap::new();
    headers.insert("Authorization".to_owned(), auth.authorization_token.clone());
    headers.insert("Content-Type".to_owned(), "application/json".to_owned());
    let payload = serde_json::json!({
        "accountId": auth.account_id,
        "bucketName": bucket_name,
    });
    let body_bytes = serde_json::to_vec(&payload).map_err(|e| e.to_string())?;
    let url = format!(
        "{}/b2api/v2/b2_list_buckets",
        auth.api_url.trim_end_matches('/')
    );
    let (code, _, body) = http("POST", &url, headers, Some(&body_bytes))?;
    if code != 200 {
        return Err(format!(
            "B2 b2_list_buckets failed (HTTP {code}): {}",
            String::from_utf8_lossy(&body).trim()
        ));
    }
    let resp: BucketsResponse =
        serde_json::from_slice(&body).map_err(|e| format!("invalid b2_list_buckets JSON: {e}"))?;
    resp.buckets
        .into_iter()
        .find(|b| b.bucket_name == bucket_name)
        .map(|b| b.bucket_id)
        .ok_or_else(|| {
            format!("B2 bucket `{bucket_name}` was not found or not accessible to this key")
        })
}

fn handle(call: PluginCall) -> PluginReply {
    match call {
        PluginCall::Health { settings } => match authorize(&settings) {
            Ok(session) => PluginReply::Health {
                ok: true,
                summary: if session.add_only {
                    format!(
                        "Add-only (protected against ransomware): connected to b2://{}/{}",
                        session.bucket_name, session.prefix
                    )
                } else {
                    format!(
                        "Connected to b2://{}/{} (deleteFiles enabled)",
                        session.bucket_name, session.prefix
                    )
                },
                add_only: Some(session.add_only),
                warning: session.warning,
                vaults: Vec::new(),
            },
            Err(message) => PluginReply::Health {
                ok: false,
                summary: message,
                add_only: None,
                warning: None,
                vaults: Vec::new(),
            },
        },
        PluginCall::StorageInfo { settings } => match authorize(&settings) {
            Ok(session) => PluginReply::StorageInfo {
                location: format!("b2://{}/{}", session.bucket_name, session.prefix),
                add_only: Some(session.add_only),
                warning: session.warning,
                free_bytes: None,
            },
            Err(message) => PluginReply::Error {
                message,
                not_found: false,
            },
        },
        PluginCall::StorageCreate { settings } => match authorize(&settings) {
            Ok(_) => PluginReply::Ok { message: None },
            Err(message) => PluginReply::Error {
                message,
                not_found: false,
            },
        },
        PluginCall::StorageList { settings, prefix } => match b2_list(&settings, &prefix) {
            Ok(entries) => PluginReply::StorageList { entries },
            Err(message) => PluginReply::Error {
                message,
                not_found: false,
            },
        },
        PluginCall::StorageRead {
            settings,
            path,
            range_start,
            range_end,
        } => match b2_read(&settings, &path, range_start, range_end) {
            Ok(data) => PluginReply::StorageData {
                data_b64: b64_encode(&data),
            },
            Err((message, not_found)) => PluginReply::Error { message, not_found },
        },
        PluginCall::StorageWrite {
            settings,
            path,
            data_b64,
        } => match b2_write(&settings, &path, &data_b64) {
            Ok(()) => PluginReply::Ok { message: None },
            Err(message) => PluginReply::Error {
                message,
                not_found: false,
            },
        },
        PluginCall::StorageRemove { settings, path } => match b2_hide(&settings, &path) {
            Ok(()) => PluginReply::Ok { message: None },
            Err(message) => PluginReply::Error {
                message,
                not_found: false,
            },
        },
        _ => PluginReply::Error {
            message: "unsupported call for b2 storage plugin".to_owned(),
            not_found: false,
        },
    }
}

fn b2_list(
    settings: &BTreeMap<String, String>,
    prefix: &str,
) -> Result<Vec<StorageListEntry>, String> {
    let session = authorize(settings)?;
    let full_prefix = if prefix.trim_matches('/').is_empty() {
        session.full_name("")
    } else {
        format!("{}/", session.full_name(prefix).trim_end_matches('/'))
    };
    let mut entries = Vec::new();
    let mut start_name: Option<String> = None;

    loop {
        let mut headers = BTreeMap::new();
        headers.insert(
            "Authorization".to_owned(),
            session.auth.authorization_token.clone(),
        );
        headers.insert("Content-Type".to_owned(), "application/json".to_owned());
        let mut payload = serde_json::json!({
            "bucketId": session.bucket_id,
            "prefix": full_prefix,
            "maxFileCount": 1000,
        });
        if let Some(next) = &start_name {
            payload["startFileName"] = serde_json::Value::String(next.clone());
        }
        let body_bytes = serde_json::to_vec(&payload).map_err(|e| e.to_string())?;
        let url = format!(
            "{}/b2api/v2/b2_list_file_names",
            session.auth.api_url.trim_end_matches('/')
        );
        let (code, _, body) = http("POST", &url, headers, Some(&body_bytes))?;
        if code != 200 {
            return Err(format!(
                "B2 b2_list_file_names failed (HTTP {code}): {}",
                String::from_utf8_lossy(&body).trim()
            ));
        }
        let resp: ListFilesResponse =
            serde_json::from_slice(&body).map_err(|e| format!("invalid list JSON: {e}"))?;
        for file in resp.files {
            if file.action == "hide" {
                continue;
            }
            if let Some(rel) = session.strip_prefix(&file.file_name)
                && !rel.is_empty()
            {
                entries.push(StorageListEntry {
                    path: rel.to_owned(),
                    size: file.content_length,
                });
            }
        }
        if let Some(next) = resp.next_file_name {
            start_name = Some(next);
        } else {
            break;
        }
    }
    Ok(entries)
}

fn b2_read(
    settings: &BTreeMap<String, String>,
    path: &str,
    range_start: Option<u64>,
    range_end: Option<u64>,
) -> Result<Vec<u8>, (String, bool)> {
    let session = authorize(settings).map_err(|e| (e, false))?;
    let full = session.full_name(path);
    let url = format!(
        "{}/file/{}/{}",
        session.auth.download_url.trim_end_matches('/'),
        session.bucket_name,
        full
    );
    let mut headers = BTreeMap::new();
    headers.insert(
        "Authorization".to_owned(),
        session.auth.authorization_token.clone(),
    );
    if let Some(start) = range_start {
        if let Some(end) = range_end {
            if end <= start {
                // Zero-byte probe (e.g. checking if `config` exists): ask for byte 0
                // and return empty slice on 200/206.
                headers.insert("Range".to_owned(), "bytes=0-0".to_owned());
            } else {
                headers.insert("Range".to_owned(), format!("bytes={start}-{}", end - 1));
            }
        } else {
            headers.insert("Range".to_owned(), format!("bytes={start}-"));
        }
    }
    let (code, _, body) = http("GET", &url, headers, None).map_err(|e| (e, false))?;
    if code == 404 {
        return Err((format!("`{path}` does not exist in B2"), true));
    }
    if code == 416 {
        return Ok(Vec::new());
    }
    if code != 200 && code != 206 {
        return Err((
            format!(
                "B2 download `{path}` failed (HTTP {code}): {}",
                String::from_utf8_lossy(&body).trim()
            ),
            false,
        ));
    }
    if let (Some(start), Some(end)) = (range_start, range_end)
        && end <= start
    {
        return Ok(Vec::new());
    }
    Ok(body)
}

fn b2_write(settings: &BTreeMap<String, String>, path: &str, data_b64: &str) -> Result<(), String> {
    let session = authorize(settings)?;
    let data = b64_decode(data_b64)?;
    let full = session.full_name(path);

    let mut headers = BTreeMap::new();
    headers.insert(
        "Authorization".to_owned(),
        session.auth.authorization_token.clone(),
    );
    headers.insert("Content-Type".to_owned(), "application/json".to_owned());
    let payload = serde_json::json!({ "bucketId": session.bucket_id });
    let body_bytes = serde_json::to_vec(&payload).map_err(|e| e.to_string())?;
    let url = format!(
        "{}/b2api/v2/b2_get_upload_url",
        session.auth.api_url.trim_end_matches('/')
    );
    let (code, _, body) = http("POST", &url, headers, Some(&body_bytes))?;
    if code != 200 {
        return Err(format!(
            "B2 b2_get_upload_url failed (HTTP {code}): {}",
            String::from_utf8_lossy(&body).trim()
        ));
    }
    let upload: UploadUrlResponse =
        serde_json::from_slice(&body).map_err(|e| format!("invalid upload url JSON: {e}"))?;

    let mut up_headers = BTreeMap::new();
    up_headers.insert("Authorization".to_owned(), upload.authorization_token);
    up_headers.insert("X-Bz-File-Name".to_owned(), percent_encode_path(&full));
    up_headers.insert("Content-Type".to_owned(), "b2/x-auto".to_owned());
    up_headers.insert("X-Bz-Content-Sha1".to_owned(), sha1_hex(&data));

    let (up_code, _, up_body) = http("POST", &upload.upload_url, up_headers, Some(&data))?;
    if up_code != 200 {
        return Err(format!(
            "B2 upload `{path}` failed (HTTP {up_code}): {}",
            String::from_utf8_lossy(&up_body).trim()
        ));
    }
    Ok(())
}

/// Hides obsolete files (`b2_hide_file`) so add-only keys without `deleteFiles`
/// succeed cleanly while B2 lifecycle rules protect history against ransomware.
fn b2_hide(settings: &BTreeMap<String, String>, path: &str) -> Result<(), String> {
    let session = authorize(settings)?;
    let full = session.full_name(path);
    let mut headers = BTreeMap::new();
    headers.insert(
        "Authorization".to_owned(),
        session.auth.authorization_token.clone(),
    );
    headers.insert("Content-Type".to_owned(), "application/json".to_owned());
    let payload = serde_json::json!({
        "bucketId": session.bucket_id,
        "fileName": full,
    });
    let body_bytes = serde_json::to_vec(&payload).map_err(|e| e.to_string())?;
    let url = format!(
        "{}/b2api/v2/b2_hide_file",
        session.auth.api_url.trim_end_matches('/')
    );
    let (code, _, body) = http("POST", &url, headers, Some(&body_bytes))?;
    if code == 200 {
        return Ok(());
    }
    let text = String::from_utf8_lossy(&body);
    if code == 400 && (text.contains("already_hidden") || text.contains("no_such_file")) {
        return Ok(());
    }
    Err(format!(
        "B2 b2_hide_file `{path}` failed (HTTP {code}): {}",
        text.trim()
    ))
}

fn percent_encode_path(path: &str) -> String {
    let mut out = String::with_capacity(path.len());
    for b in path.bytes() {
        if b.is_ascii_alphanumeric() || matches!(b, b'/' | b'-' | b'_' | b'.' | b'~') {
            out.push(b as char);
        } else {
            out.push_str(&format!("%{b:02X}"));
        }
    }
    out
}

/// Minimal pure-Rust SHA-1 (required by B2's `X-Bz-Content-Sha1` upload header).
fn sha1_hex(data: &[u8]) -> String {
    let mut h0: u32 = 0x6745_2301;
    let mut h1: u32 = 0xEFCD_AB89;
    let mut h2: u32 = 0x98BA_DCFE;
    let mut h3: u32 = 0x1032_5476;
    let mut h4: u32 = 0xC3D2_E1F0;

    let bit_len = (data.len() as u64).wrapping_mul(8);
    let mut padded = data.to_vec();
    padded.push(0x80);
    while padded.len() % 64 != 56 {
        padded.push(0);
    }
    padded.extend_from_slice(&bit_len.to_be_bytes());

    for chunk in padded.chunks_exact(64) {
        let mut w = [0_u32; 80];
        for i in 0..16 {
            w[i] = u32::from_be_bytes([
                chunk[i * 4],
                chunk[i * 4 + 1],
                chunk[i * 4 + 2],
                chunk[i * 4 + 3],
            ]);
        }
        for i in 16..80 {
            w[i] = (w[i - 3] ^ w[i - 8] ^ w[i - 14] ^ w[i - 16]).rotate_left(1);
        }
        let (mut a, mut b, mut c, mut d, mut e) = (h0, h1, h2, h3, h4);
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
        h0 = h0.wrapping_add(a);
        h1 = h1.wrapping_add(b);
        h2 = h2.wrapping_add(c);
        h3 = h3.wrapping_add(d);
        h4 = h4.wrapping_add(e);
    }
    format!("{h0:08x}{h1:08x}{h2:08x}{h3:08x}{h4:08x}")
}
