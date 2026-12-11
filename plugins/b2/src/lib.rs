//! Shipped Backblaze B2 storage WASM plugin with add-only ransomware
//! protection (B-0004 S3).

use std::collections::BTreeMap;

use serde::{Deserialize, Serialize};
use sietch_plugin_sdk::{
    HttpMethod, PluginCall, PluginReply, StorageListEntry, b64_decode, b64_encode, dispatch, http,
    http_download_blob, http_upload_blob, kv_get, kv_set, secret,
};

const SESSION_KV_KEY: &str = "b2:session:v1";
const UPLOAD_URL_KV_KEY: &str = "b2:upload_url:v1";

#[unsafe(no_mangle)]
pub extern "C" fn sietch_call(ptr: i32, len: i32) -> u64 {
    dispatch(ptr, len, handle)
}

#[derive(Debug, Clone, Serialize, Deserialize)]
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

#[derive(Debug, Clone, Serialize, Deserialize)]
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
    #[serde(rename = "lifecycleRules", default)]
    lifecycle_rules: Vec<LifecycleRule>,
    #[serde(rename = "fileLockConfiguration", default)]
    file_lock_configuration: Option<FileLockConfiguration>,
}

#[derive(Deserialize)]
struct LifecycleRule {
    #[serde(rename = "daysFromHidingToDeleting", default)]
    days_from_hiding_to_deleting: Option<u64>,
    #[serde(rename = "daysFromUploadingToHiding", default)]
    days_from_uploading_to_hiding: Option<u64>,
}

#[derive(Deserialize)]
struct FileLockConfiguration {
    #[serde(rename = "isClientAuthorizedToRead", default)]
    is_client_authorized_to_read: bool,
    #[serde(default)]
    value: Option<FileLockValue>,
}

#[derive(Deserialize)]
struct FileLockValue {
    #[serde(rename = "isFileLockEnabled", default)]
    is_file_lock_enabled: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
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

#[derive(Debug, Clone, Serialize, Deserialize)]
struct Session {
    cache_key: String,
    auth: AuthResponse,
    bucket_id: String,
    bucket_name: String,
    prefix: String,
    add_only: bool,
    retention_verified: bool,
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

    fn health_summary(&self) -> String {
        if self.add_only && self.retention_verified {
            format!(
                "Add-only (protected against ransomware): connected to b2://{}/{}",
                self.bucket_name, self.prefix
            )
        } else if self.add_only {
            format!(
                "Add-only key (no deleteFiles; verify bucket lifecycle rule or Object Lock): connected to b2://{}/{}",
                self.bucket_name, self.prefix
            )
        } else {
            format!(
                "Connected to b2://{}/{} (deleteFiles enabled)",
                self.bucket_name, self.prefix
            )
        }
    }
}

struct ParsedSettings {
    bucket_name: String,
    key_id: String,
    app_key_ref: String,
    prefix: String,
    api_base: String,
    cache_key: String,
}

fn parse_settings(settings: &BTreeMap<String, String>) -> Result<ParsedSettings, String> {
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
        .ok_or_else(|| "B2 destination requires `app_key` (a secret reference)".to_owned())?
        .to_owned();
    let prefix = settings
        .get("prefix")
        .map(|s| s.trim().trim_matches('/').to_owned())
        .unwrap_or_else(|| "sietch".to_owned());
    let api_base = settings
        .get("api_url")
        .filter(|s| !s.trim().is_empty())
        .map(|s| s.trim_end_matches('/').to_owned())
        .unwrap_or_else(|| "https://api.backblazeb2.com".to_owned());
    let cache_key = format!("{api_base}|{bucket_name}|{prefix}|{key_id}|{app_key_ref}");
    Ok(ParsedSettings {
        bucket_name,
        key_id,
        app_key_ref,
        prefix,
        api_base,
        cache_key,
    })
}

fn authorize_cached(
    settings: &BTreeMap<String, String>,
    inspect_bucket: bool,
    force_refresh: bool,
) -> Result<Session, String> {
    let cfg = parse_settings(settings)?;
    if !force_refresh
        && let Ok(Some(raw)) = kv_get(SESSION_KV_KEY)
        && let Ok(cached) = serde_json::from_str::<Session>(&raw)
        && cached.cache_key == cfg.cache_key
        && (!inspect_bucket || cached.retention_verified || cached.warning.is_some())
    {
        return Ok(cached);
    }

    let app_key = secret(&cfg.app_key_ref)?;
    let basic = b64_encode(format!("{}:{app_key}", cfg.key_id).as_bytes());
    let mut headers = BTreeMap::new();
    headers.insert("Authorization".to_owned(), format!("Basic {basic}"));

    let url = format!("{}/b2api/v2/b2_authorize_account", cfg.api_base);
    let (code, _, body) = http(HttpMethod::Get, &url, headers, None)?;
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
    let has_list_buckets = caps.iter().any(|c| c == "listBuckets");
    let add_only = has_write && !has_delete;

    let allowed_bucket_id = auth.allowed.as_ref().and_then(|allowed| {
        allowed
            .bucket_id
            .as_ref()
            .filter(|_| {
                allowed
                    .bucket_name
                    .as_deref()
                    .is_none_or(|n| n == cfg.bucket_name)
            })
            .cloned()
    });

    let bucket_info = if allowed_bucket_id.is_none() || (inspect_bucket && has_list_buckets) {
        fetch_bucket(&auth, &cfg.bucket_name, allowed_bucket_id.as_deref()).ok()
    } else {
        None
    };

    let bucket_id = match (&allowed_bucket_id, &bucket_info) {
        (_, Some(b)) => b.bucket_id.clone(),
        (Some(id), None) => id.clone(),
        (None, None) => {
            // Re-run fetch_bucket to surface the exact error message.
            fetch_bucket(&auth, &cfg.bucket_name, None)?.bucket_id
        }
    };

    let retention_verified = bucket_info.as_ref().is_some_and(bucket_has_retention);

    let warning = if has_delete {
        Some(
            "Warning: this B2 application key includes `deleteFiles` and can permanently delete backups. \
             Create a per-device key without `deleteFiles` for add-only ransomware protection."
                .to_owned(),
        )
    } else if !has_write {
        Some("Warning: this B2 key does not include `writeFiles` capability.".to_owned())
    } else if inspect_bucket && !retention_verified {
        Some(
            "Key cannot delete files, but no bucket lifecycle rule or Object Lock was verified on this bucket. \
             Configure a bucket lifecycle rule or Object Lock in Backblaze B2 so hidden versions cannot expire immediately."
                .to_owned(),
        )
    } else {
        None
    };

    let session = Session {
        cache_key: cfg.cache_key,
        auth,
        bucket_id,
        bucket_name: cfg.bucket_name,
        prefix: cfg.prefix,
        add_only,
        retention_verified,
        warning,
    };
    if let Ok(encoded) = serde_json::to_string(&session) {
        let _ = kv_set(SESSION_KV_KEY, &encoded);
    }
    Ok(session)
}

fn bucket_has_retention(bucket: &BucketItem) -> bool {
    let has_lifecycle = bucket.lifecycle_rules.iter().any(|rule| {
        rule.days_from_hiding_to_deleting.is_some_and(|d| d > 0)
            || rule.days_from_uploading_to_hiding.is_some_and(|d| d > 0)
    });
    let has_lock = bucket.file_lock_configuration.as_ref().is_some_and(|cfg| {
        cfg.is_client_authorized_to_read
            && cfg.value.as_ref().is_some_and(|v| v.is_file_lock_enabled)
    });
    has_lifecycle || has_lock
}

fn fetch_bucket(
    auth: &AuthResponse,
    bucket_name: &str,
    bucket_id: Option<&str>,
) -> Result<BucketItem, String> {
    let mut headers = BTreeMap::new();
    headers.insert("Authorization".to_owned(), auth.authorization_token.clone());
    headers.insert("Content-Type".to_owned(), "application/json".to_owned());
    let mut payload = serde_json::json!({
        "accountId": auth.account_id,
        "bucketName": bucket_name,
    });
    if let Some(id) = bucket_id {
        payload["bucketId"] = serde_json::Value::String(id.to_owned());
    }
    let body_bytes = serde_json::to_vec(&payload).map_err(|e| e.to_string())?;
    let url = format!(
        "{}/b2api/v2/b2_list_buckets",
        auth.api_url.trim_end_matches('/')
    );
    let (code, _, body) = http(HttpMethod::Post, &url, headers, Some(&body_bytes))?;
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
        .ok_or_else(|| {
            format!("B2 bucket `{bucket_name}` was not found or not accessible to this key")
        })
}

fn handle(call: PluginCall) -> PluginReply {
    match call {
        PluginCall::Health { settings } => match authorize_cached(&settings, true, true) {
            Ok(session) => PluginReply::Health {
                ok: true,
                summary: session.health_summary(),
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
        PluginCall::StorageInfo { settings } => match authorize_cached(&settings, true, false) {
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
        PluginCall::StorageCreate { settings } => match authorize_cached(&settings, false, false) {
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
            Ok(from_blob) => PluginReply::StorageData {
                data_b64: String::new(),
                from_blob,
            },
            Err((message, not_found)) => PluginReply::Error { message, not_found },
        },
        PluginCall::StorageWrite {
            settings,
            path,
            data_b64,
            blob_len,
            blob_sha1,
        } => match b2_write(&settings, &path, &data_b64, blob_len, blob_sha1.as_deref()) {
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
    let mut session = authorize_cached(settings, false, false)?;
    let full_prefix = if prefix.trim_matches('/').is_empty() {
        session.full_name("")
    } else {
        format!("{}/", session.full_name(prefix).trim_end_matches('/'))
    };
    let mut entries = Vec::new();
    let mut start_name: Option<String> = None;
    let mut retried_auth = false;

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
        let (code, _, body) = http(HttpMethod::Post, &url, headers, Some(&body_bytes))?;
        if code == 401 && !retried_auth {
            retried_auth = true;
            session = authorize_cached(settings, false, true)?;
            continue;
        }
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
) -> Result<bool, (String, bool)> {
    let mut session = authorize_cached(settings, false, false).map_err(|e| (e, false))?;
    let mut retried_auth = false;

    loop {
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
        let empty_probe = match (range_start, range_end) {
            (Some(start), Some(end)) if end <= start => {
                // Zero-byte probe (e.g. checking if `config` exists): ask for byte 0.
                headers.insert("Range".to_owned(), "bytes=0-0".to_owned());
                true
            }
            (Some(start), Some(end)) => {
                headers.insert("Range".to_owned(), format!("bytes={start}-{}", end - 1));
                false
            }
            (Some(start), None) => {
                headers.insert("Range".to_owned(), format!("bytes={start}-"));
                false
            }
            (None, _) => false,
        };
        let (code, _, _len) =
            http_download_blob(HttpMethod::Get, &url, headers).map_err(|e| (e, false))?;
        if code == 401 && !retried_auth {
            retried_auth = true;
            session = authorize_cached(settings, false, true).map_err(|e| (e, false))?;
            continue;
        }
        if code == 404 {
            return Err((format!("`{path}` does not exist in B2"), true));
        }
        if code == 416 || (empty_probe && (code == 200 || code == 206)) {
            return Ok(false);
        }
        if code != 200 && code != 206 {
            return Err((format!("B2 download `{path}` failed (HTTP {code})"), false));
        }
        return Ok(true);
    }
}

fn get_upload_url(
    session: &Session,
    force_refresh: bool,
) -> Result<UploadUrlResponse, (u16, String)> {
    if !force_refresh
        && let Ok(Some(raw)) = kv_get(UPLOAD_URL_KV_KEY)
        && let Ok(cached) = serde_json::from_str::<UploadUrlResponse>(&raw)
    {
        return Ok(cached);
    }

    let mut headers = BTreeMap::new();
    headers.insert(
        "Authorization".to_owned(),
        session.auth.authorization_token.clone(),
    );
    headers.insert("Content-Type".to_owned(), "application/json".to_owned());
    let payload = serde_json::json!({ "bucketId": session.bucket_id });
    let body_bytes = serde_json::to_vec(&payload).map_err(|e| (0, e.to_string()))?;
    let url = format!(
        "{}/b2api/v2/b2_get_upload_url",
        session.auth.api_url.trim_end_matches('/')
    );
    let (code, _, body) =
        http(HttpMethod::Post, &url, headers, Some(&body_bytes)).map_err(|e| (0, e))?;
    if code != 200 {
        return Err((
            code,
            format!(
                "B2 b2_get_upload_url failed (HTTP {code}): {}",
                String::from_utf8_lossy(&body).trim()
            ),
        ));
    }
    let upload: UploadUrlResponse =
        serde_json::from_slice(&body).map_err(|e| (0, format!("invalid upload url JSON: {e}")))?;
    if let Ok(encoded) = serde_json::to_string(&upload) {
        let _ = kv_set(UPLOAD_URL_KV_KEY, &encoded);
    }
    Ok(upload)
}

fn b2_write(
    settings: &BTreeMap<String, String>,
    path: &str,
    data_b64: &str,
    blob_len: Option<u64>,
    blob_sha1: Option<&str>,
) -> Result<(), String> {
    let mut session = authorize_cached(settings, false, false)?;
    let use_blob = blob_len.is_some();
    let inline_data = if use_blob {
        None
    } else {
        Some(b64_decode(data_b64)?)
    };
    let sha1 = match blob_sha1 {
        Some(hex) => hex.to_owned(),
        None => sha1_hex(inline_data.as_deref().unwrap_or(&[])),
    };
    let full = session.full_name(path);

    let mut force_refresh_upload = false;
    let mut retried_auth = false;

    for _attempt in 0..3 {
        let upload = match get_upload_url(&session, force_refresh_upload) {
            Ok(u) => u,
            Err((401, _)) if !retried_auth => {
                retried_auth = true;
                force_refresh_upload = true;
                session = authorize_cached(settings, false, true)?;
                continue;
            }
            Err((_, msg)) => return Err(msg),
        };

        let mut up_headers = BTreeMap::new();
        up_headers.insert("Authorization".to_owned(), upload.authorization_token);
        up_headers.insert("X-Bz-File-Name".to_owned(), percent_encode_path(&full));
        up_headers.insert("Content-Type".to_owned(), "b2/x-auto".to_owned());
        up_headers.insert("X-Bz-Content-Sha1".to_owned(), sha1.clone());

        let (up_code, _, up_body) = if use_blob {
            http_upload_blob(HttpMethod::Post, &upload.upload_url, up_headers)?
        } else {
            http(
                HttpMethod::Post,
                &upload.upload_url,
                up_headers,
                inline_data.as_deref(),
            )?
        };
        if up_code == 200 {
            return Ok(());
        }
        if (up_code == 401 || up_code >= 500) && !force_refresh_upload {
            force_refresh_upload = true;
            if up_code == 401 && !retried_auth {
                retried_auth = true;
                session = authorize_cached(settings, false, true)?;
            }
            continue;
        }
        return Err(format!(
            "B2 upload `{path}` failed (HTTP {up_code}): {}",
            String::from_utf8_lossy(&up_body).trim()
        ));
    }
    Err(format!("B2 upload `{path}` failed after retries"))
}

/// Hides obsolete files (`b2_hide_file`) so add-only keys without `deleteFiles`
/// succeed cleanly while B2 lifecycle rules protect history against ransomware.
fn b2_hide(settings: &BTreeMap<String, String>, path: &str) -> Result<(), String> {
    let mut session = authorize_cached(settings, false, false)?;
    let full = session.full_name(path);
    let mut retried_auth = false;

    loop {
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
        let (code, _, body) = http(HttpMethod::Post, &url, headers, Some(&body_bytes))?;
        if code == 401 && !retried_auth {
            retried_auth = true;
            session = authorize_cached(settings, false, true)?;
            continue;
        }
        if code == 200 {
            return Ok(());
        }
        let text = String::from_utf8_lossy(&body);
        if code == 400 && (text.contains("already_hidden") || text.contains("no_such_file")) {
            return Ok(());
        }
        return Err(format!(
            "B2 b2_hide_file `{path}` failed (HTTP {code}): {}",
            text.trim()
        ));
    }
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

/// Minimal pure-Rust SHA-1 fallback when a caller sends inline `data_b64`
/// without a host-precomputed `blob_sha1`.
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
