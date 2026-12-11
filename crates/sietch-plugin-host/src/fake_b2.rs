//! In-process fake Backblaze B2 Native API v2 server for fast, deterministic
//! add-only ransomware-protection and plugin integration tests (B-0004 S3).

use std::collections::BTreeMap;
use std::sync::{
    Arc, Mutex,
    atomic::{AtomicBool, Ordering},
};
use std::thread::{self, JoinHandle};

use base64::Engine as _;
use serde_json::{Value, json};
use tiny_http::{Header, Method, Request, Response, Server, StatusCode};

/// One stored file version inside the fake B2 bucket.
#[derive(Debug, Clone)]
pub struct StoredVersion {
    pub file_id: String,
    pub hidden: bool,
    pub data: Vec<u8>,
}

#[derive(Debug, Default)]
struct State {
    bucket_name: String,
    bucket_id: String,
    key_id: String,
    app_key: String,
    add_only: bool,
    lifecycle_rules: bool,
    next_id: u64,
    /// Version history per full file name (newest last).
    versions: BTreeMap<String, Vec<StoredVersion>>,
    delete_attempts_blocked: usize,
    hide_calls: usize,
    authorize_calls: usize,
}

/// Running fake Backblaze B2 HTTP server on `127.0.0.1:<ephemeral>`.
pub struct FakeB2 {
    url: String,
    state: Arc<Mutex<State>>,
    stop: Arc<AtomicBool>,
    handle: Option<JoinHandle<()>>,
}

impl FakeB2 {
    pub fn start(bucket: &str, key_id: &str, app_key: &str, add_only: bool) -> Self {
        Self::start_with_lifecycle(bucket, key_id, app_key, add_only, add_only)
    }

    pub fn start_with_lifecycle(
        bucket: &str,
        key_id: &str,
        app_key: &str,
        add_only: bool,
        lifecycle_rules: bool,
    ) -> Self {
        let server = Server::http("127.0.0.1:0").expect("bind FakeB2 on loopback");
        let addr = server.server_addr().to_ip().expect("IPv4 addr");
        let url = format!("http://{addr}");
        let state = Arc::new(Mutex::new(State {
            bucket_name: bucket.to_owned(),
            bucket_id: "bkt-sietch-test-001".to_owned(),
            key_id: key_id.to_owned(),
            app_key: app_key.to_owned(),
            add_only,
            lifecycle_rules,
            next_id: 1,
            versions: BTreeMap::new(),
            delete_attempts_blocked: 0,
            hide_calls: 0,
            authorize_calls: 0,
        }));
        let stop = Arc::new(AtomicBool::new(false));

        let thread_state = Arc::clone(&state);
        let thread_stop = Arc::clone(&stop);
        let thread_url = url.clone();
        let handle = thread::spawn(move || {
            while !thread_stop.load(Ordering::Relaxed) {
                let Ok(Some(req)) = server.recv_timeout(std::time::Duration::from_millis(25))
                else {
                    continue;
                };
                handle_request(req, &thread_state, &thread_url);
            }
        });

        Self {
            url,
            state,
            stop,
            handle: Some(handle),
        }
    }

    /// Base URL (`http://127.0.0.1:<port>`).
    pub fn url(&self) -> &str {
        &self.url
    }

    /// Number of `b2_hide_file` calls received.
    pub fn hide_calls(&self) -> usize {
        self.state.lock().unwrap().hide_calls
    }

    /// Number of `b2_authorize_account` calls received.
    pub fn authorize_calls(&self) -> usize {
        self.state.lock().unwrap().authorize_calls
    }

    /// Number of `b2_delete_file_version` calls blocked due to add-only key.
    pub fn delete_attempts_blocked(&self) -> usize {
        self.state.lock().unwrap().delete_attempts_blocked
    }

    /// Returns total stored file versions (including hidden versions retained
    /// until the bucket lifecycle rule expires).
    pub fn total_versions(&self) -> usize {
        self.state
            .lock()
            .unwrap()
            .versions
            .values()
            .map(Vec::len)
            .sum()
    }

    /// Returns number of hidden markers currently stored in version history.
    pub fn hidden_markers(&self) -> usize {
        self.state
            .lock()
            .unwrap()
            .versions
            .values()
            .flat_map(|v| v.iter())
            .filter(|ver| ver.hidden)
            .count()
    }

    /// Returns the names of currently visible files.
    pub fn visible_files(&self) -> Vec<String> {
        self.state
            .lock()
            .unwrap()
            .versions
            .iter()
            .filter_map(|(name, vers)| vers.last().and_then(|v| (!v.hidden).then(|| name.clone())))
            .collect()
    }
}

impl Drop for FakeB2 {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::Relaxed);
        if let Some(handle) = self.handle.take() {
            let _ = handle.join();
        }
    }
}

fn respond_json(req: Request, status: u16, value: Value) {
    let body = serde_json::to_vec(&value).unwrap();
    let header = Header::from_bytes("Content-Type", "application/json").unwrap();
    let _ = req.respond(
        Response::from_data(body)
            .with_status_code(StatusCode(status))
            .with_header(header),
    );
}

fn header_val(req: &Request, name: &str) -> Option<String> {
    req.headers()
        .iter()
        .find(|h| h.field.as_str().as_str().eq_ignore_ascii_case(name))
        .map(|h| h.value.as_str().to_owned())
}

fn handle_request(mut req: Request, state: &Arc<Mutex<State>>, base_url: &str) {
    let url = req.url().to_owned();
    let path = url.split('?').next().unwrap_or(&url).to_owned();

    if path == "/b2api/v2/b2_authorize_account" {
        let Some(auth) = header_val(&req, "Authorization") else {
            respond_json(
                req,
                401,
                json!({"code": "unauthorized", "message": "missing auth"}),
            );
            return;
        };
        let Some(b64) = auth.strip_prefix("Basic ") else {
            respond_json(
                req,
                401,
                json!({"code": "unauthorized", "message": "expected basic"}),
            );
            return;
        };
        let decoded = base64::engine::general_purpose::STANDARD
            .decode(b64.trim())
            .ok()
            .and_then(|b| String::from_utf8(b).ok())
            .unwrap_or_default();
        let mut st = state.lock().unwrap();
        st.authorize_calls += 1;
        let expected = format!("{}:{}", st.key_id, st.app_key);
        if decoded != expected {
            respond_json(
                req,
                401,
                json!({"code": "bad_auth_token", "message": "invalid key_id or app_key"}),
            );
            return;
        }
        let mut caps = vec!["listBuckets", "listFiles", "readFiles", "writeFiles"];
        if !st.add_only {
            caps.push("deleteFiles");
        }
        respond_json(
            req,
            200,
            json!({
                "accountId": "acct-sietch-test",
                "authorizationToken": "tok-sietch-test",
                "apiUrl": base_url,
                "downloadUrl": base_url,
                "allowed": {
                    "capabilities": caps,
                    "bucketId": st.bucket_id,
                    "bucketName": st.bucket_name,
                }
            }),
        );
        return;
    }

    if path == "/b2api/v2/b2_list_buckets" {
        let st = state.lock().unwrap();
        let rules = if st.lifecycle_rules {
            json!([{
                "fileNamePrefix": "",
                "daysFromHidingToDeleting": 30,
                "daysFromUploadingToHiding": null
            }])
        } else {
            json!([])
        };
        respond_json(
            req,
            200,
            json!({
                "buckets": [{
                    "bucketId": st.bucket_id,
                    "bucketName": st.bucket_name,
                    "lifecycleRules": rules,
                }]
            }),
        );
        return;
    }

    if path == "/b2api/v2/b2_get_upload_url" {
        let st = state.lock().unwrap();
        respond_json(
            req,
            200,
            json!({
                "bucketId": st.bucket_id,
                "uploadUrl": format!("{base_url}/b2api/v2/b2_upload_file"),
                "authorizationToken": "up-tok-sietch-test",
            }),
        );
        return;
    }

    if path == "/b2api/v2/b2_upload_file" && *req.method() == Method::Post {
        let Some(raw_name) = header_val(&req, "X-Bz-File-Name") else {
            respond_json(
                req,
                400,
                json!({"code": "bad_request", "message": "missing file name"}),
            );
            return;
        };
        let file_name = percent_decode(&raw_name);
        let mut body = Vec::new();
        let _ = req.as_reader().read_to_end(&mut body);
        let mut st = state.lock().unwrap();
        let id = format!("fver-{}", st.next_id);
        st.next_id += 1;
        let len = body.len();
        st.versions
            .entry(file_name.clone())
            .or_default()
            .push(StoredVersion {
                file_id: id.clone(),
                hidden: false,
                data: body,
            });
        respond_json(
            req,
            200,
            json!({
                "fileId": id,
                "fileName": file_name,
                "contentLength": len,
            }),
        );
        return;
    }

    if path == "/b2api/v2/b2_list_file_names" {
        let mut body = Vec::new();
        let _ = req.as_reader().read_to_end(&mut body);
        let payload: Value = serde_json::from_slice(&body).unwrap_or_default();
        let prefix = payload
            .get("prefix")
            .and_then(Value::as_str)
            .unwrap_or_default();
        let st = state.lock().unwrap();
        let mut files = Vec::new();
        for (name, vers) in &st.versions {
            if !name.starts_with(prefix) {
                continue;
            }
            if let Some(latest) = vers.last()
                && !latest.hidden
            {
                files.push(json!({
                    "fileId": latest.file_id,
                    "fileName": name,
                    "contentLength": latest.data.len(),
                    "action": "upload",
                }));
            }
        }
        respond_json(req, 200, json!({ "files": files, "nextFileName": null }));
        return;
    }

    if path == "/b2api/v2/b2_hide_file" {
        let mut body = Vec::new();
        let _ = req.as_reader().read_to_end(&mut body);
        let payload: Value = serde_json::from_slice(&body).unwrap_or_default();
        let file_name = payload
            .get("fileName")
            .and_then(Value::as_str)
            .unwrap_or_default()
            .to_owned();
        let mut st = state.lock().unwrap();
        st.hide_calls += 1;
        let already_hidden = st
            .versions
            .get(&file_name)
            .and_then(|v| v.last())
            .is_none_or(|v| v.hidden);
        if already_hidden {
            respond_json(
                req,
                400,
                json!({"code": "already_hidden", "message": "file already hidden or absent"}),
            );
            return;
        }
        let id = format!("fver-{}", st.next_id);
        st.next_id += 1;
        st.versions
            .entry(file_name.clone())
            .or_default()
            .push(StoredVersion {
                file_id: id.clone(),
                hidden: true,
                data: Vec::new(),
            });
        respond_json(
            req,
            200,
            json!({
                "fileId": id,
                "fileName": file_name,
                "action": "hide",
            }),
        );
        return;
    }

    if path == "/b2api/v2/b2_delete_file_version" {
        let mut st = state.lock().unwrap();
        if st.add_only {
            st.delete_attempts_blocked += 1;
            respond_json(
                req,
                401,
                json!({"code": "unauthorized", "message": "application key lacks deleteFiles capability"}),
            );
            return;
        }
        respond_json(req, 200, json!({ "deleted": true }));
        return;
    }

    if let Some(rest) = path.strip_prefix("/file/") {
        let Some((bucket, file_name)) = rest.split_once('/') else {
            respond_json(req, 404, json!({"code": "not_found"}));
            return;
        };
        let range_hdr = header_val(&req, "Range");
        let st = state.lock().unwrap();
        if bucket != st.bucket_name {
            respond_json(req, 404, json!({"code": "not_found"}));
            return;
        }
        let decoded_name = percent_decode(file_name);
        let Some(latest) = st
            .versions
            .get(&decoded_name)
            .and_then(|v| v.last())
            .filter(|v| !v.hidden)
        else {
            respond_json(req, 404, json!({"code": "not_found"}));
            return;
        };
        let bytes = &latest.data;
        if let Some(range) = range_hdr.and_then(|r| r.strip_prefix("bytes=").map(str::to_owned)) {
            let (s_str, e_str) = range.split_once('-').unwrap_or((&range, ""));
            let start: usize = s_str.parse().unwrap_or(0);
            if start >= bytes.len() {
                if bytes.is_empty() && start == 0 {
                    let _ = req
                        .respond(Response::from_data(Vec::new()).with_status_code(StatusCode(200)));
                } else {
                    let _ = req
                        .respond(Response::from_data(Vec::new()).with_status_code(StatusCode(416)));
                }
                return;
            }
            let end_inclusive = if e_str.is_empty() {
                bytes.len().saturating_sub(1)
            } else {
                e_str
                    .parse::<usize>()
                    .unwrap_or(bytes.len().saturating_sub(1))
                    .min(bytes.len().saturating_sub(1))
            };
            let slice = bytes[start..=end_inclusive].to_vec();
            let _ = req.respond(Response::from_data(slice).with_status_code(StatusCode(206)));
        } else {
            let _ =
                req.respond(Response::from_data(bytes.clone()).with_status_code(StatusCode(200)));
        }
        return;
    }

    respond_json(req, 404, json!({"code": "not_found", "path": path}));
}

fn percent_decode(input: &str) -> String {
    let bytes = input.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i] == b'%'
            && i + 2 < bytes.len()
            && let Ok(hex) = std::str::from_utf8(&bytes[i + 1..i + 3])
            && let Ok(val) = u8::from_str_radix(hex, 16)
        {
            out.push(val);
            i += 3;
            continue;
        }
        out.push(bytes[i]);
        i += 1;
    }
    String::from_utf8_lossy(&out).into_owned()
}
