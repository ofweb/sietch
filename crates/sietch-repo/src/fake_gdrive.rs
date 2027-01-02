//! A fake Google Drive, for tests: the part of Drive's v3 API and Google's
//! OAuth that the `gdrive` storage and `sietch dest sign-in` use, in memory,
//! on a port of this computer.
//!
//! It answers like Drive does where sietch depends on it: queries by name,
//! parent, type and `trashed`, ordered by creation and paged; resumable
//! uploads that report how much they have; ranged reads; trashing; access
//! tokens from a refresh token; and an upload limit that refuses uploads
//! with `userRateLimitExceeded` once a number of bytes went in, as Drive
//! does at its daily limit.

use std::{
    collections::{BTreeMap, HashMap},
    path::Path,
    sync::{Arc, Mutex},
    thread::JoinHandle,
};

use serde_json::{Value, json};
use sha2::{Digest as _, Sha256};
use tiny_http::{Header, Method, Request, Response, Server};

use crate::gdrive::{DriveEndpoints, DriveSettings};

pub const CLIENT_ID: &str = "fake-client.apps.googleusercontent.com";
pub const CLIENT_SECRET: &str = "fake-client-secret";
/// The refresh token the fake accepts until it is revoked.
pub const REFRESH_TOKEN: &str = "fake-refresh-token";
const FOLDER_TYPE: &str = "application/vnd.google-apps.folder";

#[derive(Debug, Clone)]
struct FakeFile {
    name: String,
    parent: String,
    folder: bool,
    data: Vec<u8>,
    trashed: bool,
    /// Order of creation, for `orderBy=createdTime`.
    created: u64,
}

#[derive(Debug)]
struct Upload {
    name: String,
    parent: String,
    data: Vec<u8>,
}

#[derive(Debug, Default)]
struct State {
    files: BTreeMap<String, FakeFile>,
    uploads: HashMap<String, Upload>,
    next: u64,
    revoked: bool,
    reader_revoked: bool,
    /// Bytes still allowed in, when limited.
    upload_budget: Option<u64>,
    uploaded: u64,
    /// Statuses to answer the next API requests with, before serving them.
    failures: Vec<u16>,
    page_size: Option<usize>,
    /// Sign-ins in progress: code → PKCE challenge.
    codes: HashMap<String, String>,
    /// Requests by method and kind, for tests that count them.
    requests: BTreeMap<String, u64>,
}

/// A running fake Drive. Stops when dropped.
pub struct FakeDrive {
    url: String,
    state: Arc<Mutex<State>>,
    server: Arc<Server>,
    thread: Option<JoinHandle<()>>,
}

impl FakeDrive {
    pub fn start() -> Self {
        let server = Arc::new(Server::http("127.0.0.1:0").expect("a free port"));
        let port = server.server_addr().to_ip().expect("an IP address").port();
        let url = format!("http://127.0.0.1:{port}");
        let state = Arc::new(Mutex::new(State::default()));
        let thread = {
            let server = server.clone();
            let state = state.clone();
            let url = url.clone();
            std::thread::spawn(move || {
                for request in server.incoming_requests() {
                    serve(&url, &state, request);
                }
            })
        };
        Self {
            url,
            state,
            server,
            thread: Some(thread),
        }
    }

    pub fn url(&self) -> &str {
        &self.url
    }

    /// What a `gdrive` storage needs to use this fake, for `folder`.
    pub fn settings(&self, folder: &str) -> DriveSettings {
        DriveSettings {
            folder: folder.to_owned(),
            client_id: CLIENT_ID.to_owned(),
            client_secret: secrecy::SecretString::from(CLIENT_SECRET),
            refresh_token: secrecy::SecretString::from(REFRESH_TOKEN),
            endpoints: DriveEndpoints::at(&self.url),
        }
    }

    pub fn reader_settings(&self, folder: &str) -> DriveSettings {
        DriveSettings {
            refresh_token: secrecy::SecretString::from("fixture-reader"),
            ..self.settings(folder)
        }
    }

    pub fn revoke_reader(&self) {
        self.state().reader_revoked = true;
    }

    fn state(&self) -> std::sync::MutexGuard<'_, State> {
        self.state.lock().expect("fake drive state")
    }

    /// Refuses uploads once `bytes` more went in, as Drive's daily limit
    /// does; `None` lifts the limit, as the next day does.
    pub fn limit_uploads(&self, bytes: Option<u64>) {
        self.state().upload_budget = bytes;
    }

    /// Bytes uploaded so far.
    pub fn uploaded(&self) -> u64 {
        self.state().uploaded
    }

    /// Answers the next API requests with these statuses first.
    pub fn fail_next(&self, statuses: &[u16]) {
        self.state().failures.extend(statuses);
    }

    /// Lists at most this many files per page.
    pub fn page_size(&self, size: usize) {
        self.state().page_size = Some(size);
    }

    /// The refresh token stops working, as when access is revoked.
    pub fn revoke(&self) {
        self.state().revoked = true;
    }

    /// How many requests of a kind (`list`, `upload`, `read`, ...) came in.
    pub fn requests(&self, kind: &str) -> u64 {
        self.state().requests.get(kind).copied().unwrap_or(0)
    }

    /// Every file, as `(path, size, trashed)`, paths from My Drive down.
    pub fn files(&self) -> Vec<(String, u64, bool)> {
        let state = self.state();
        let mut files: Vec<_> = state
            .files
            .iter()
            .filter(|(_, file)| !file.folder)
            .map(|(id, file)| (path_of(&state, id), file.data.len() as u64, file.trashed))
            .collect();
        files.sort();
        files
    }

    /// Copies the files below `folder` that aren't trashed into `to`, as a
    /// plain folder: how a test hands a repository to plain restic.
    pub fn copy_to(&self, folder: &str, to: &Path) {
        let state = self.state();
        let prefix = format!("{folder}/");
        for (id, file) in &state.files {
            if file.folder || is_trashed(&state, id) {
                continue;
            }
            let path = path_of(&state, id);
            let Some(relative) = path.strip_prefix(&prefix) else {
                continue;
            };
            let local = to.join(relative);
            std::fs::create_dir_all(local.parent().expect("a parent")).expect("a folder");
            std::fs::write(local, &file.data).expect("a copy");
        }
    }
}

impl Drop for FakeDrive {
    fn drop(&mut self) {
        self.server.unblock();
        if let Some(thread) = self.thread.take() {
            let _ = thread.join();
        }
    }
}

fn path_of(state: &State, id: &str) -> String {
    let mut names = Vec::new();
    let mut current = id;
    while let Some(file) = state.files.get(current) {
        names.push(file.name.as_str());
        current = &file.parent;
    }
    names.reverse();
    names.join("/")
}

/// Trashed itself, or inside a trashed folder.
fn is_trashed(state: &State, id: &str) -> bool {
    let mut current = id;
    while let Some(file) = state.files.get(current) {
        if file.trashed {
            return true;
        }
        current = &file.parent;
    }
    false
}

type Answer = Response<std::io::Cursor<Vec<u8>>>;

fn json_answer(status: u16, body: &Value) -> Answer {
    Response::from_data(body.to_string().into_bytes())
        .with_status_code(status)
        .with_header(header("Content-Type", "application/json"))
}

fn error(status: u16, reason: &str, message: &str) -> Answer {
    json_answer(
        status,
        &json!({"error": {"code": status, "message": message, "errors": [{"reason": reason, "message": message}]}}),
    )
}

fn header(name: &str, value: &str) -> Header {
    Header::from_bytes(name.as_bytes(), value.as_bytes()).expect("a valid header")
}

fn serve(url: &str, state: &Mutex<State>, mut request: Request) {
    let mut body = Vec::new();
    let _ = request.as_reader().read_to_end(&mut body);
    let (path, query) = match request.url().split_once('?') {
        Some((path, query)) => (path.to_owned(), parse_query(query)),
        None => (request.url().to_owned(), HashMap::new()),
    };
    let headers: HashMap<String, String> = request
        .headers()
        .iter()
        .map(|h| {
            (
                h.field.as_str().as_str().to_ascii_lowercase(),
                h.value.as_str().to_owned(),
            )
        })
        .collect();
    let method = request.method().clone();
    let mut state = state.lock().expect("fake drive state");
    let answer = answer(url, &mut state, &method, &path, &query, &headers, &body);
    drop(state);
    let _ = request.respond(answer);
}

fn answer(
    url: &str,
    state: &mut State,
    method: &Method,
    path: &str,
    query: &HashMap<String, String>,
    headers: &HashMap<String, String>,
    body: &[u8],
) -> Answer {
    match (method, path) {
        (Method::Post, "/token") => return token(state, body),
        (Method::Get, "/auth") => return authorize(state, query),
        _ => {}
    }
    let authorized = headers
        .get("authorization")
        .is_some_and(|value| value.starts_with("Bearer access-"));
    let reader = headers
        .get("authorization")
        .is_some_and(|s| s == "Bearer access-reader");
    if reader && state.reader_revoked {
        return error(401, "authError", "Reader revoked");
    }
    if reader && method != &Method::Get {
        return error(403, "insufficientPermissions", "Read only");
    }
    if !authorized || state.revoked {
        return error(401, "authError", "Invalid Credentials");
    }
    if !state.failures.is_empty() {
        let status = state.failures.remove(0);
        return match status {
            403 => error(403, "userRateLimitExceeded", "User rate limit exceeded."),
            status => error(status, "backendError", "Backend Error"),
        };
    }
    let kind = match (method, path) {
        (Method::Get, "/drive/v3/files") => "list",
        (Method::Post, "/upload/drive/v3/files") | (Method::Put, _) => "upload",
        (Method::Get, _) => "read",
        _ => "change",
    };
    *state.requests.entry(kind.to_owned()).or_default() += 1;
    match (method, path) {
        (Method::Get, "/drive/v3/about") => {
            json_answer(200, &json!({"user": {"displayName": "Fake"}}))
        }
        (Method::Get, "/drive/v3/files") => list(state, query),
        (Method::Post, "/drive/v3/files") => {
            let meta: Value = serde_json::from_slice(body).unwrap_or_default();
            let folder = meta["mimeType"] == FOLDER_TYPE;
            let id = add(state, &meta, folder, Vec::new());
            json_answer(200, &json!({"id": id}))
        }
        (Method::Post, "/upload/drive/v3/files") => {
            if state.upload_budget == Some(0) {
                return error(403, "userRateLimitExceeded", "User rate limit exceeded.");
            }
            let meta: Value = serde_json::from_slice(body).unwrap_or_default();
            state.next += 1;
            let session = format!("s{}", state.next);
            state.uploads.insert(
                session.clone(),
                Upload {
                    name: meta["name"].as_str().unwrap_or_default().to_owned(),
                    parent: meta["parents"][0].as_str().unwrap_or("root").to_owned(),
                    data: Vec::new(),
                },
            );
            json_answer(200, &json!({})).with_header(header(
                "Location",
                &format!("{url}/upload/session/{session}"),
            ))
        }
        (Method::Put, path) if path.starts_with("/upload/session/") => {
            let session = path.trim_start_matches("/upload/session/").to_owned();
            upload(state, &session, headers, body)
        }
        (Method::Patch, path) if path.starts_with("/drive/v3/files/") => {
            let id = path.trim_start_matches("/drive/v3/files/");
            let change: Value = serde_json::from_slice(body).unwrap_or_default();
            match state.files.get_mut(id) {
                Some(file) => {
                    if let Some(trashed) = change["trashed"].as_bool() {
                        file.trashed = trashed;
                    }
                    json_answer(200, &json!({"id": id}))
                }
                None => error(404, "notFound", "File not found"),
            }
        }
        (Method::Get, path) if path.starts_with("/drive/v3/files/") => {
            let id = path.trim_start_matches("/drive/v3/files/");
            match state.files.get(id) {
                Some(file) if query.get("alt").map(String::as_str) == Some("media") => {
                    media(&file.data, headers.get("range"))
                }
                Some(file) => json_answer(200, &json!({"id": id, "name": file.name})),
                None => error(404, "notFound", "File not found"),
            }
        }
        _ => error(404, "notFound", "No such endpoint in the fake Drive"),
    }
}

fn add(state: &mut State, meta: &Value, folder: bool, data: Vec<u8>) -> String {
    state.next += 1;
    let id = format!("f{}", state.next);
    let file = FakeFile {
        name: meta["name"].as_str().unwrap_or_default().to_owned(),
        parent: meta["parents"][0].as_str().unwrap_or("root").to_owned(),
        folder,
        data,
        trashed: false,
        created: state.next,
    };
    state.files.insert(id.clone(), file);
    id
}

fn upload(
    state: &mut State,
    session: &str,
    headers: &HashMap<String, String>,
    body: &[u8],
) -> Answer {
    let Some(have) = state.uploads.get(session).map(|u| u.data.len() as u64) else {
        return error(404, "notFound", "No such upload");
    };
    // `bytes <first>-<last>/<total or *>`, or `bytes */<total>`.
    let range = headers.get("content-range").cloned().unwrap_or_default();
    let range = range.trim_start_matches("bytes ");
    let (span, total) = range.split_once('/').unwrap_or((range, "*"));
    let total: Option<u64> = total.parse().ok();
    if span != "*" {
        let first: u64 = span
            .split('-')
            .next()
            .and_then(|f| f.parse().ok())
            .unwrap_or(u64::MAX);
        if first != have {
            return incomplete(have);
        }
        if let Some(budget) = state.upload_budget {
            if body.len() as u64 > budget {
                state.upload_budget = Some(0);
                return error(403, "userRateLimitExceeded", "User rate limit exceeded.");
            }
            state.upload_budget = Some(budget - body.len() as u64);
        }
        state.uploaded += body.len() as u64;
        state
            .uploads
            .get_mut(session)
            .expect("an upload")
            .data
            .extend_from_slice(body);
    }
    let have = have + if span == "*" { 0 } else { body.len() as u64 };
    if total == Some(have) {
        let upload = state.uploads.remove(session).expect("an upload");
        let meta = json!({"name": upload.name, "parents": [upload.parent]});
        let id = add(state, &meta, false, upload.data);
        return json_answer(200, &json!({"id": id}));
    }
    incomplete(have)
}

fn incomplete(have: u64) -> Answer {
    let response = Response::from_data(Vec::new()).with_status_code(308);
    if have == 0 {
        response
    } else {
        response.with_header(header("Range", &format!("bytes=0-{}", have - 1)))
    }
}

fn media(data: &[u8], range: Option<&String>) -> Answer {
    let Some(range) = range else {
        return Response::from_data(data.to_vec());
    };
    let span = range.trim_start_matches("bytes=");
    let (first, last) = span.split_once('-').unwrap_or((span, ""));
    let first: usize = first.parse().unwrap_or(0);
    let last: usize = last.parse().unwrap_or(usize::MAX);
    if first >= data.len() {
        return error(416, "requestedRangeNotSatisfiable", "Range not satisfiable");
    }
    let last = last.min(data.len() - 1);
    Response::from_data(data[first..=last].to_vec()).with_status_code(206)
}

fn token(state: &mut State, body: &[u8]) -> Answer {
    let form = parse_query(&String::from_utf8_lossy(body));
    let field = |name: &str| form.get(name).map(String::as_str).unwrap_or_default();
    if field("client_id") != CLIENT_ID || field("client_secret") != CLIENT_SECRET {
        return json_answer(401, &json!({"error": "invalid_client"}));
    }
    match field("grant_type") {
        "refresh_token" if field("refresh_token") == "fixture-reader" && !state.reader_revoked => {
            json_answer(
                200,
                &json!({"access_token": "access-reader", "expires_in": 3599}),
            )
        }
        "refresh_token" if field("refresh_token") == REFRESH_TOKEN && !state.revoked => {
            state.next += 1;
            json_answer(
                200,
                &json!({"access_token": format!("access-{}", state.next), "expires_in": 3599}),
            )
        }
        "authorization_code" => {
            let Some(challenge) = state.codes.remove(field("code")) else {
                return json_answer(400, &json!({"error": "invalid_grant"}));
            };
            let verified = base64_url(&Sha256::digest(field("code_verifier").as_bytes()));
            if verified != challenge {
                return json_answer(
                    400,
                    &json!({"error": "invalid_grant", "error_description": "code_verifier"}),
                );
            }
            state.revoked = false;
            state.next += 1;
            json_answer(
                200,
                &json!({
                    "access_token": format!("access-{}", state.next),
                    "expires_in": 3599,
                    "refresh_token": REFRESH_TOKEN,
                    "scope": "https://www.googleapis.com/auth/drive.file",
                }),
            )
        }
        _ => json_answer(400, &json!({"error": "invalid_grant"})),
    }
}

/// Where a person would sign in: the fake allows at once and sends the
/// browser back to sietch with a code, if it asked for the right things.
fn authorize(state: &mut State, query: &HashMap<String, String>) -> Answer {
    let field = |name: &str| query.get(name).cloned().unwrap_or_default();
    let fine = field("client_id") == CLIENT_ID
        && field("scope") == "https://www.googleapis.com/auth/drive.file"
        && field("response_type") == "code"
        && field("code_challenge_method") == "S256"
        && field("access_type") == "offline"
        && field("redirect_uri").starts_with("http://127.0.0.1:");
    if !fine {
        return Response::from_data(format!("bad sign-in request: {query:?}").into_bytes())
            .with_status_code(400);
    }
    state.next += 1;
    let code = format!("code-{}", state.next);
    state.codes.insert(code.clone(), field("code_challenge"));
    let back = format!(
        "{}?code={code}&state={}",
        field("redirect_uri"),
        encode(&field("state"))
    );
    Response::from_data(Vec::new())
        .with_status_code(302)
        .with_header(header("Location", &back))
}

fn list(state: &State, query: &HashMap<String, String>) -> Answer {
    let q = query.get("q").cloned().unwrap_or_default();
    let filter = Filter::parse(&q);
    let mut found: Vec<(&String, &FakeFile)> = state
        .files
        .iter()
        .filter(|(_, file)| filter.matches(file))
        .collect();
    found.sort_by_key(|(_, file)| file.created);
    if query.get("orderBy").map(String::as_str) == Some("createdTime desc") {
        found.reverse();
    }
    let page_size = state.page_size.unwrap_or(1000).min(
        query
            .get("pageSize")
            .and_then(|s| s.parse().ok())
            .unwrap_or(100),
    );
    let start: usize = query
        .get("pageToken")
        .and_then(|token| token.parse().ok())
        .unwrap_or(0);
    let page: Vec<Value> = found
        .iter()
        .skip(start)
        .take(page_size)
        .map(|(id, file)| {
            let mut value = json!({
                "id": id,
                "name": file.name,
                "mimeType": if file.folder { FOLDER_TYPE } else { "application/octet-stream" },
                "parents": [file.parent],
            });
            if !file.folder {
                value["size"] = json!(file.data.len().to_string());
            }
            value
        })
        .collect();
    let mut body = json!({"files": page});
    if start + page_size < found.len() {
        body["nextPageToken"] = json!((start + page_size).to_string());
    }
    json_answer(200, &body)
}

/// The queries the `gdrive` storage sends: a name, parents, a type and
/// `trashed = false`, joined by `and`, parents by `or`.
#[derive(Debug, Default)]
struct Filter {
    name: Option<String>,
    parents: Vec<String>,
    folder: Option<bool>,
}

impl Filter {
    fn parse(q: &str) -> Self {
        let mut filter = Self::default();
        let mut rest = q;
        while let Some(start) = rest.find('\'') {
            let before = rest[..start].trim_end();
            let (value, after) = unquote(&rest[start + 1..]);
            let after_trimmed = after.trim_start();
            if after_trimmed.starts_with("in parents") {
                filter.parents.push(value);
            } else if before.ends_with("name =") {
                filter.name = Some(value);
            } else if before.ends_with("mimeType =") {
                filter.folder = Some(value == FOLDER_TYPE);
            } else if before.ends_with("mimeType !=") {
                filter.folder = Some(value != FOLDER_TYPE);
            }
            rest = after;
        }
        filter
    }

    fn matches(&self, file: &FakeFile) -> bool {
        !file.trashed
            && self.name.as_ref().is_none_or(|name| *name == file.name)
            && (self.parents.is_empty() || self.parents.contains(&file.parent))
            && self.folder.is_none_or(|folder| folder == file.folder)
    }
}

/// The quoted value at the start of `text` (after its opening quote), and
/// what follows the closing quote.
fn unquote(text: &str) -> (String, &str) {
    let mut value = String::new();
    let mut chars = text.char_indices();
    while let Some((i, c)) = chars.next() {
        match c {
            '\\' => {
                if let Some((_, next)) = chars.next() {
                    value.push(next);
                }
            }
            '\'' => return (value, &text[i + 1..]),
            c => value.push(c),
        }
    }
    (value, "")
}

fn parse_query(query: &str) -> HashMap<String, String> {
    query
        .split('&')
        .filter_map(|pair| pair.split_once('='))
        .map(|(key, value)| (decode(key), decode(value)))
        .collect()
}

fn decode(text: &str) -> String {
    let bytes = text.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut i = 0;
    while i < bytes.len() {
        match bytes[i] {
            b'+' => out.push(b' '),
            b'%' if i + 2 < bytes.len() => {
                let hex = std::str::from_utf8(&bytes[i + 1..i + 3]).unwrap_or("");
                match u8::from_str_radix(hex, 16) {
                    Ok(byte) => {
                        out.push(byte);
                        i += 2;
                    }
                    Err(_) => out.push(b'%'),
                }
            }
            byte => out.push(byte),
        }
        i += 1;
    }
    String::from_utf8_lossy(&out).into_owned()
}

fn encode(text: &str) -> String {
    text.bytes()
        .map(|byte| match byte {
            b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'-' | b'_' | b'.' | b'~' => {
                (byte as char).to_string()
            }
            byte => format!("%{byte:02X}"),
        })
        .collect()
}

fn base64_url(bytes: &[u8]) -> String {
    use base64::Engine as _;
    base64::engine::general_purpose::URL_SAFE_NO_PAD.encode(bytes)
}
