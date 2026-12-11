//! The `gdrive` storage: a folder in Google Drive (ADR 0012).
//!
//! Built in until the plugin host exists (ADR 0008), on Drive's v3 REST API
//! with a blocking client, since the storage interface is blocking. Drive
//! has folders and file ids, not paths: every file lives under one folder
//! sietch creates in My Drive, and folders along a path are made on demand
//! and remembered by id. With the `drive.file` scope sietch sees only the
//! files it created, so nothing else in the Drive is ever listed or touched.

use std::{
    collections::{HashMap, HashSet},
    io::{self, Read},
    ops::Range,
    sync::Mutex,
    time::{Duration, Instant},
};

use secrecy::{ExposeSecret, SecretString};
use serde::Deserialize;
use serde_json::json;
use ureq::{Agent, Body, http::Response};

use crate::storage::{Entry, Storage, StorageError, StorageInfo, StoragePath};

const FOLDER_TYPE: &str = "application/vnd.google-apps.folder";
/// Uploads go in chunks of this size, a multiple of the 256 KiB Drive asks
/// for: an interrupted chunk is sent again, not the whole file.
const CHUNK: usize = 8 * 1024 * 1024;
/// Parents asked about in one listing query.
const PARENTS_PER_QUERY: usize = 40;
const ATTEMPTS: u32 = 7;
/// Data packs start at this size, against rustic's 32 MiB: Drive takes a
/// few new files a second, and lists a thousand at a time.
const PACK_SIZE: u64 = 128 * 1024 * 1024;

/// Where Drive's API is: Google's, or a fake server in tests.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DriveEndpoints {
    /// Serves `/drive/v3/...` and `/upload/drive/v3/...`.
    pub api: String,
    /// The OAuth token endpoint.
    pub token: String,
    /// Where a person signs in and allows access.
    pub auth: String,
    /// The first wait before a request is retried; each retry doubles it.
    pub retry_delay: Duration,
}

impl DriveEndpoints {
    pub fn google() -> Self {
        Self {
            api: "https://www.googleapis.com".to_owned(),
            token: "https://oauth2.googleapis.com/token".to_owned(),
            auth: "https://accounts.google.com/o/oauth2/v2/auth".to_owned(),
            retry_delay: Duration::from_secs(1),
        }
    }

    /// Google's, or the fake server `SIETCH_TEST_GDRIVE_URL` names: how
    /// end-to-end tests reach one.
    pub fn from_env() -> Self {
        std::env::var("SIETCH_TEST_GDRIVE_URL")
            .map_or_else(|_| Self::google(), |url| Self::at(&url))
    }

    /// A fake server's: everything under `base`, retried at once.
    pub fn at(base: &str) -> Self {
        let base = base.trim_end_matches('/');
        Self {
            api: base.to_owned(),
            token: format!("{base}/token"),
            auth: format!("{base}/auth"),
            retry_delay: Duration::from_millis(5),
        }
    }

    fn is_loopback(&self) -> bool {
        ["http://127.0.0.1", "http://localhost", "http://[::1]"]
            .iter()
            .any(|local| self.api.starts_with(local))
    }

    /// The HTTP client for these endpoints: statuses are answers, not
    /// errors, redirects aren't followed, and a fake server on this computer
    /// isn't reached through a proxy.
    pub(crate) fn agent(&self) -> Agent {
        // Drive answers an unfinished upload with 308, which isn't a
        // redirect there.
        let mut config = Agent::config_builder()
            .http_status_as_error(false)
            .max_redirects(0)
            .timeout_connect(Some(Duration::from_secs(30)))
            .timeout_per_read(Some(Duration::from_secs(120)))
            .timeout_per_write(Some(Duration::from_secs(120)));
        if self.is_loopback() {
            config = config.proxy(None);
        }
        config.build().new_agent()
    }
}

/// What a `gdrive` destination needs to reach its folder, secrets resolved.
#[derive(Clone)]
pub struct DriveSettings {
    /// The folder's name in My Drive.
    pub folder: String,
    pub client_id: String,
    pub client_secret: SecretString,
    pub refresh_token: SecretString,
    pub endpoints: DriveEndpoints,
}

impl std::fmt::Debug for DriveSettings {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("DriveSettings")
            .field("folder", &self.folder)
            .field("client_id", &self.client_id)
            .field("endpoints", &self.endpoints)
            .finish_non_exhaustive()
    }
}

/// A folder in Google Drive.
pub struct DriveStorage {
    settings: DriveSettings,
    agent: Agent,
    token: Mutex<Option<(String, Instant)>>,
    /// Folder ids by path; the empty path is the destination's folder.
    /// Held while a folder is looked up or made, so this process never
    /// makes the same folder twice.
    folders: Mutex<HashMap<String, String>>,
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
struct File {
    id: String,
    name: String,
    mime_type: String,
    #[serde(default, deserialize_with = "size")]
    size: u64,
    #[serde(default)]
    parents: Vec<String>,
}

/// Drive sends sizes as strings.
fn size<'de, D: serde::Deserializer<'de>>(de: D) -> Result<u64, D::Error> {
    let text = String::deserialize(de)?;
    text.parse().map_err(serde::de::Error::custom)
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
struct FileList {
    #[serde(default)]
    files: Vec<File>,
    next_page_token: Option<String>,
}

#[derive(Debug, Deserialize)]
struct Token {
    access_token: String,
    expires_in: Option<u64>,
}

/// Drive's error body: `{"error": {"code", "message", "errors": [{"reason"}]}}`.
#[derive(Debug, Default, Deserialize)]
struct ErrorBody {
    #[serde(default)]
    error: ErrorDetail,
}

#[derive(Debug, Default, Deserialize)]
struct ErrorDetail {
    #[serde(default)]
    message: String,
    #[serde(default)]
    errors: Vec<ErrorReason>,
}

#[derive(Debug, Deserialize)]
struct ErrorReason {
    #[serde(default)]
    reason: String,
}

/// What became of a request.
enum Outcome {
    Done(Response<Body>),
    /// Worth sending again after a wait.
    Retry(String),
    Failed(String),
}

impl DriveStorage {
    pub fn new(settings: DriveSettings) -> Self {
        Self {
            agent: settings.endpoints.agent(),
            settings,
            token: Mutex::new(None),
            folders: Mutex::new(HashMap::new()),
        }
    }

    /// Moves the destination's whole folder to Drive's trash.
    pub fn trash_folder(&self) -> Result<(), StorageError> {
        if let Some(id) = self.folder(&[], false)? {
            self.trash(&id, "")?;
            self.folders.lock().expect("folders lock").clear();
        }
        Ok(())
    }

    fn api(&self, path: &str) -> String {
        format!("{}{path}", self.settings.endpoints.api)
    }

    fn access_token(&self) -> Result<String, String> {
        let mut cached = self.token.lock().expect("token lock");
        if let Some((token, until)) = &*cached
            && Instant::now() < *until
        {
            return Ok(token.clone());
        }
        let token = refresh(&self.agent, &self.settings)?;
        let lifetime = Duration::from_secs(token.expires_in.unwrap_or(3600).saturating_sub(60));
        *cached = Some((token.access_token.clone(), Instant::now() + lifetime));
        Ok(token.access_token)
    }

    fn forget_token(&self) {
        *self.token.lock().expect("token lock") = None;
    }

    /// Sends a request built by `send`, with a fresh access token, again
    /// after a wait while Drive is busy or limits the rate, and once more
    /// after a 401 with a new token. 404 is an answer, for the caller.
    fn call(
        &self,
        operation: &'static str,
        path: &str,
        send: impl Fn(&str) -> Result<Response<Body>, ureq::Error>,
    ) -> Result<Response<Body>, StorageError> {
        let mut delay = self.settings.endpoints.retry_delay;
        let mut last = String::new();
        let mut refreshed = false;
        for attempt in 0..ATTEMPTS {
            if attempt > 0 {
                std::thread::sleep(delay);
                delay *= 2;
            }
            let token = self
                .access_token()
                .map_err(|problem| failed(operation, path, problem))?;
            let outcome = match send(&token) {
                Ok(response) => judge(response),
                Err(err) => Outcome::Retry(err.to_string()),
            };
            match outcome {
                Outcome::Done(response) if response.status() == 401 && !refreshed => {
                    refreshed = true;
                    self.forget_token();
                }
                Outcome::Done(response) if response.status() == 401 => {
                    return Err(failed(
                        operation,
                        path,
                        "Google Drive refused the sign-in: sign in again with `sietch dest \
                         sign-in`"
                            .to_owned(),
                    ));
                }
                Outcome::Done(response) => return Ok(response),
                Outcome::Retry(problem) => last = problem,
                Outcome::Failed(problem) => return Err(failed(operation, path, problem)),
            }
        }
        Err(failed(operation, path, last))
    }

    /// The folder at `names` below the destination's folder, made if
    /// `create` and missing.
    fn folder(&self, names: &[&str], create: bool) -> Result<Option<String>, StorageError> {
        let mut folders = self.folders.lock().expect("folders lock");
        let mut path = String::new();
        let mut id = match folders.get("") {
            Some(id) => id.clone(),
            None => {
                let found = match self.child("root", &self.settings.folder, true)? {
                    Some(found) => found.id,
                    None if create => self.make_folder("root", &self.settings.folder)?,
                    None => return Ok(None),
                };
                folders.insert(String::new(), found.clone());
                found
            }
        };
        for name in names {
            if !path.is_empty() {
                path.push('/');
            }
            path.push_str(name);
            id = match folders.get(&path) {
                Some(id) => id.clone(),
                None => {
                    let found = match self.child(&id, name, true)? {
                        Some(found) => found.id,
                        None if create => self.make_folder(&id, name)?,
                        None => return Ok(None),
                    };
                    folders.insert(path.clone(), found.clone());
                    found
                }
            };
        }
        Ok(Some(id))
    }

    /// Children of `parent` named `name`: folders oldest first, so every
    /// device settles on the same one; files newest first, so a file being
    /// replaced reads as its new version.
    fn children(&self, parent: &str, name: &str, folders: bool) -> Result<Vec<File>, StorageError> {
        let kind = if folders { "=" } else { "!=" };
        let query = format!(
            "name = '{}' and '{}' in parents and trashed = false and mimeType {kind} '{FOLDER_TYPE}'",
            quote(name),
            quote(parent)
        );
        let order = if folders {
            "createdTime"
        } else {
            "createdTime desc"
        };
        let mut files = Vec::new();
        let mut page: Option<String> = None;
        loop {
            let response = self.call("looking up", name, |token| {
                let mut request = self
                    .agent
                    .get(self.api("/drive/v3/files"))
                    .header("Authorization", format!("Bearer {token}"))
                    .query("q", &query)
                    .query("orderBy", order)
                    .query("spaces", "drive")
                    .query("pageSize", "1000")
                    .query(
                        "fields",
                        "nextPageToken,files(id,name,mimeType,size,parents)",
                    );
                if let Some(page) = &page {
                    request = request.query("pageToken", page);
                }
                request.call()
            })?;
            let list: FileList = read_json(response, "looking up", name)?;
            files.extend(list.files);
            match list.next_page_token {
                Some(next) => page = Some(next),
                None => return Ok(files),
            }
        }
    }

    fn child(&self, parent: &str, name: &str, folder: bool) -> Result<Option<File>, StorageError> {
        Ok(self.children(parent, name, folder)?.into_iter().next())
    }

    /// Makes a folder. Another device may make the same one at the same
    /// moment: the oldest wins, and a younger one of ours goes to the trash.
    fn make_folder(&self, parent: &str, name: &str) -> Result<String, StorageError> {
        let response = self.call("making folder", name, |token| {
            self.agent
                .post(self.api("/drive/v3/files"))
                .header("Authorization", format!("Bearer {token}"))
                .query("fields", "id")
                .send_json(json!({"name": name, "mimeType": FOLDER_TYPE, "parents": [parent]}))
        })?;
        let made: IdOnly = read_json(response, "making folder", name)?;
        let oldest = self
            .child(parent, name, true)?
            .map_or_else(|| made.id.clone(), |found| found.id);
        if oldest != made.id {
            self.trash(&made.id, name)?;
        }
        Ok(oldest)
    }

    fn trash(&self, id: &str, path: &str) -> Result<(), StorageError> {
        let response = self.call("removing", path, |token| {
            self.agent
                .patch(self.api(&format!("/drive/v3/files/{id}")))
                .header("Authorization", format!("Bearer {token}"))
                .query("fields", "id")
                .send_json(json!({"trashed": true}))
        })?;
        match response.status().as_u16() {
            404 => Ok(()),
            _ => expect_success(response, "removing", path).map(drop),
        }
    }

    /// The parent folder of `path` and its own name.
    fn parent_of<'a>(
        &self,
        path: &'a StoragePath,
        create: bool,
    ) -> Result<Option<(String, &'a str)>, StorageError> {
        let names: Vec<&str> = path.names().collect();
        let Some((name, parents)) = names.split_last() else {
            return Err(StorageError::InvalidPath {
                path: String::new(),
                reason: "the destination's root isn't a file",
            });
        };
        Ok(self.folder(parents, create)?.map(|id| (id, *name)))
    }

    fn find(&self, path: &StoragePath) -> Result<Option<File>, StorageError> {
        match self.parent_of(path, false)? {
            Some((parent, name)) => self.child(&parent, name, false),
            None => Ok(None),
        }
    }

    /// Uploads `data` as a new file in `parent`, in chunks, sending a chunk
    /// again where Drive says it stopped.
    fn upload(
        &self,
        parent: &str,
        name: &str,
        path: &StoragePath,
        data: &mut dyn Read,
    ) -> Result<String, StorageError> {
        let response = self.call("writing", path.as_str(), |token| {
            self.agent
                .post(self.api("/upload/drive/v3/files"))
                .header("Authorization", format!("Bearer {token}"))
                .header("X-Upload-Content-Type", "application/octet-stream")
                .query("uploadType", "resumable")
                .query("fields", "id")
                .send_json(json!({"name": name, "parents": [parent]}))
        })?;
        let response = expect_success(response, "writing", path.as_str())?;
        let session = response
            .headers()
            .get("location")
            .and_then(|value| value.to_str().ok())
            .map(str::to_owned)
            .ok_or_else(|| {
                failed(
                    "writing",
                    path.as_str(),
                    "Google Drive started no upload".to_owned(),
                )
            })?;

        let read_chunk = |data: &mut dyn Read| -> Result<Vec<u8>, StorageError> {
            let mut chunk = Vec::with_capacity(CHUNK);
            data.take(CHUNK as u64)
                .read_to_end(&mut chunk)
                .map_err(|source| StorageError::Io {
                    operation: "reading what to write to",
                    path: path.to_string(),
                    source,
                })?;
            Ok(chunk)
        };
        let mut offset = 0u64;
        let mut current = read_chunk(data)?;
        loop {
            let next = if current.len() == CHUNK {
                read_chunk(data)?
            } else {
                Vec::new()
            };
            let total = next.is_empty().then(|| offset + current.len() as u64);
            if let Some(id) = self.send_chunk(&session, offset, &current, total, path)? {
                return Ok(id);
            }
            offset += current.len() as u64;
            current = next;
        }
    }

    /// Sends one chunk, and the rest of it again while Drive has taken only
    /// part. The id once the last chunk is in.
    fn send_chunk(
        &self,
        session: &str,
        offset: u64,
        chunk: &[u8],
        total: Option<u64>,
        path: &StoragePath,
    ) -> Result<Option<String>, StorageError> {
        let total_text = total.map_or_else(|| "*".to_owned(), |t| t.to_string());
        let mut sent = 0usize;
        loop {
            let rest = &chunk[sent..];
            let range = if rest.is_empty() {
                format!("bytes */{total_text}")
            } else {
                let start = offset + sent as u64;
                format!(
                    "bytes {start}-{}/{total_text}",
                    start + rest.len() as u64 - 1
                )
            };
            let response = self.call("writing", path.as_str(), |token| {
                self.agent
                    .put(session)
                    .header("Authorization", format!("Bearer {token}"))
                    .header("Content-Range", &range)
                    .send(rest)
            })?;
            match response.status().as_u16() {
                200 | 201 => {
                    let made: IdOnly = read_json(response, "writing", path.as_str())?;
                    return Ok(Some(made.id));
                }
                308 => {
                    // Drive says how much of the file it has: `bytes=0-<last>`.
                    let have = response
                        .headers()
                        .get("range")
                        .and_then(|value| value.to_str().ok())
                        .and_then(|value| value.rsplit('-').next())
                        .and_then(|last| last.parse::<u64>().ok())
                        .map_or(0, |last| last + 1);
                    let end = offset + chunk.len() as u64;
                    if have >= end {
                        return Ok(None);
                    }
                    if have < offset + sent as u64 && sent > 0 {
                        return Err(failed(
                            "writing",
                            path.as_str(),
                            "Google Drive lost part of an upload".to_owned(),
                        ));
                    }
                    sent = usize::try_from(have.saturating_sub(offset)).unwrap_or(0);
                }
                _ => {
                    expect_success(response, "writing", path.as_str())?;
                    return Ok(None);
                }
            }
        }
    }
}

#[derive(Debug, Deserialize)]
struct IdOnly {
    id: String,
}

impl Storage for DriveStorage {
    fn location(&self) -> String {
        format!("gdrive:{}", self.settings.folder)
    }

    fn create(&self) -> Result<(), StorageError> {
        self.folder(&[], true).map(drop)
    }

    fn info(&self) -> Result<StorageInfo, StorageError> {
        let response = self.call("reaching", "Google Drive", |token| {
            self.agent
                .get(self.api("/drive/v3/about"))
                .header("Authorization", format!("Bearer {token}"))
                .query("fields", "user")
                .call()
        })?;
        expect_success(response, "reaching", "Google Drive")?;
        Ok(StorageInfo {
            // Removing moves files to Drive's trash, which empties itself
            // after 30 days.
            can_delete: true,
            used: None,
            add_only: None,
            add_only_warning: None,
        })
    }

    fn list(&self, dir: &StoragePath) -> Result<Vec<Entry>, StorageError> {
        let names: Vec<&str> = dir.names().collect();
        let Some(start) = self.folder(&names, false)? else {
            return Ok(Vec::new());
        };
        let mut prefixes: HashMap<String, String> =
            HashMap::from([(start, dir.as_str().to_owned())]);
        let mut pending: Vec<String> = prefixes.keys().cloned().collect();
        let mut seen = HashSet::new();
        let mut entries = Vec::new();
        while !pending.is_empty() {
            let batch: Vec<String> = pending
                .drain(..pending.len().min(PARENTS_PER_QUERY))
                .collect();
            let parents: Vec<String> = batch
                .iter()
                .map(|id| format!("'{}' in parents", quote(id)))
                .collect();
            let query = format!("({}) and trashed = false", parents.join(" or "));
            let mut page: Option<String> = None;
            loop {
                let response = self.call("listing", dir.as_str(), |token| {
                    let mut request = self
                        .agent
                        .get(self.api("/drive/v3/files"))
                        .header("Authorization", format!("Bearer {token}"))
                        .query("q", &query)
                        .query("spaces", "drive")
                        .query("pageSize", "1000")
                        .query(
                            "fields",
                            "nextPageToken,files(id,name,mimeType,size,parents)",
                        );
                    if let Some(page) = &page {
                        request = request.query("pageToken", page);
                    }
                    request.call()
                })?;
                let list: FileList = read_json(response, "listing", dir.as_str())?;
                for file in list.files {
                    let Some(prefix) = file
                        .parents
                        .iter()
                        .find_map(|parent| prefixes.get(parent))
                        .cloned()
                    else {
                        continue;
                    };
                    let path = if prefix.is_empty() {
                        file.name.clone()
                    } else {
                        format!("{prefix}/{}", file.name)
                    };
                    // Names that aren't valid storage paths aren't sietch's.
                    let Ok(path) = StoragePath::new(path) else {
                        continue;
                    };
                    if file.mime_type == FOLDER_TYPE {
                        prefixes.insert(file.id.clone(), path.as_str().to_owned());
                        pending.push(file.id);
                    } else if seen.insert(path.clone()) {
                        entries.push(Entry {
                            path,
                            size: file.size,
                        });
                    }
                }
                match list.next_page_token {
                    Some(next) => page = Some(next),
                    None => break,
                }
            }
        }
        Ok(entries)
    }

    fn read(
        &self,
        path: &StoragePath,
        range: Option<Range<u64>>,
    ) -> Result<Box<dyn Read + Send>, StorageError> {
        let file = self
            .find(path)?
            .ok_or_else(|| StorageError::NotFound(path.clone()))?;
        let range = match range {
            Some(range) if range.start >= range.end.min(file.size) => {
                return Ok(Box::new(io::empty()));
            }
            Some(range) => Some(format!(
                "bytes={}-{}",
                range.start,
                range.end.min(file.size) - 1
            )),
            None if file.size == 0 => return Ok(Box::new(io::empty())),
            None => None,
        };
        let response = self.call("reading", path.as_str(), |token| {
            let mut request = self
                .agent
                .get(self.api(&format!("/drive/v3/files/{}", file.id)))
                .header("Authorization", format!("Bearer {token}"))
                .query("alt", "media");
            if let Some(range) = &range {
                request = request.header("Range", range);
            }
            request.call()
        })?;
        if response.status() == 404 {
            return Err(StorageError::NotFound(path.clone()));
        }
        let response = expect_success(response, "reading", path.as_str())?;
        Ok(Box::new(response.into_body().into_reader()))
    }

    /// Drive shows a file once its upload is complete, so readers never see
    /// half of one. A file already there goes to the trash after the new
    /// one is in.
    fn write(&self, path: &StoragePath, data: &mut dyn Read) -> Result<(), StorageError> {
        let (parent, name) = self
            .parent_of(path, true)?
            .expect("a folder that is made exists");
        let old = self.children(&parent, name, false)?;
        let id = self.upload(&parent, name, path, data)?;
        for file in old.into_iter().filter(|file| file.id != id) {
            self.trash(&file.id, path.as_str())?;
        }
        Ok(())
    }

    fn pack_size(&self) -> Option<u64> {
        Some(PACK_SIZE)
    }

    /// Moves the file to Drive's trash: a mistake, or a device broken into,
    /// can be undone for 30 days.
    fn remove(&self, path: &StoragePath) -> Result<(), StorageError> {
        let Some((parent, name)) = self.parent_of(path, false)? else {
            return Ok(());
        };
        for file in self.children(&parent, name, false)? {
            self.trash(&file.id, path.as_str())?;
        }
        Ok(())
    }
}

/// Exchanges the refresh token for an access token.
fn refresh(agent: &Agent, settings: &DriveSettings) -> Result<Token, String> {
    let response = agent
        .post(&settings.endpoints.token)
        .send_form([
            ("client_id", settings.client_id.as_str()),
            ("client_secret", settings.client_secret.expose_secret()),
            ("refresh_token", settings.refresh_token.expose_secret()),
            ("grant_type", "refresh_token"),
        ])
        .map_err(|err| format!("can't reach Google's sign-in: {err}"))?;
    let status = response.status().as_u16();
    let mut body = response.into_body();
    if status != 200 {
        let text = body.read_to_string().unwrap_or_default();
        return Err(if text.contains("invalid_grant") {
            "Google Drive's sign-in has expired or was revoked: sign in again with `sietch dest \
             sign-in`"
                .to_owned()
        } else {
            format!(
                "Google's sign-in refused the token ({status}): {}",
                text.trim()
            )
        });
    }
    body.read_json()
        .map_err(|err| format!("Google's sign-in answered oddly: {err}"))
}

/// Sorts an answer into done, worth retrying, and failed.
fn judge(response: Response<Body>) -> Outcome {
    let status = response.status().as_u16();
    if status < 400 || status == 401 || status == 404 {
        return Outcome::Done(response);
    }
    let text = response.into_body().read_to_string().unwrap_or_default();
    let body: ErrorBody = serde_json::from_str(&text).unwrap_or_default();
    let reasons: Vec<&str> = body
        .error
        .errors
        .iter()
        .map(|e| e.reason.as_str())
        .collect();
    let message = if body.error.message.is_empty() {
        text.trim().to_owned()
    } else {
        body.error.message.clone()
    };
    let limited = reasons.iter().any(|reason| {
        matches!(
            *reason,
            "rateLimitExceeded" | "userRateLimitExceeded" | "uploadLimitExceeded"
        )
    });
    match status {
        403 if reasons.contains(&"storageQuotaExceeded") => {
            Outcome::Failed("Google Drive is full".to_owned())
        }
        403 | 429 if limited || status == 429 => Outcome::Retry(format!(
            "Google Drive limits how much is sent: its daily upload limit (750 GB) or its \
             request rate was reached ({message}). What was uploaded is kept, and the next run \
             carries on"
        )),
        500..=599 => Outcome::Retry(format!("Google Drive had a problem ({status}): {message}")),
        _ => Outcome::Failed(format!("Google Drive refused ({status}): {message}")),
    }
}

fn expect_success(
    response: Response<Body>,
    operation: &'static str,
    path: &str,
) -> Result<Response<Body>, StorageError> {
    let status = response.status().as_u16();
    if (200..300).contains(&status) {
        return Ok(response);
    }
    let text = response.into_body().read_to_string().unwrap_or_default();
    Err(failed(
        operation,
        path,
        format!("Google Drive answered {status}: {}", text.trim()),
    ))
}

fn read_json<T: serde::de::DeserializeOwned>(
    response: Response<Body>,
    operation: &'static str,
    path: &str,
) -> Result<T, StorageError> {
    expect_success(response, operation, path)?
        .into_body()
        .read_json()
        .map_err(|err| {
            failed(
                operation,
                path,
                format!("Google Drive answered oddly: {err}"),
            )
        })
}

fn failed(operation: &'static str, path: &str, problem: String) -> StorageError {
    StorageError::Io {
        operation,
        path: format!("gdrive:{path}"),
        source: io::Error::other(problem),
    }
}

/// Quotes a value for a Drive query.
fn quote(value: &str) -> String {
    value.replace('\\', "\\\\").replace('\'', "\\'")
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::fake_gdrive::FakeDrive;

    fn path(path: &str) -> StoragePath {
        StoragePath::new(path).unwrap()
    }

    fn read(storage: &DriveStorage, file: &str, range: Option<Range<u64>>) -> Vec<u8> {
        let mut out = Vec::new();
        storage
            .read(&path(file), range)
            .unwrap()
            .read_to_end(&mut out)
            .unwrap();
        out
    }

    fn listed(storage: &DriveStorage, dir: &str) -> Vec<(String, u64)> {
        let mut entries: Vec<_> = storage
            .list(&path(dir))
            .unwrap()
            .into_iter()
            .map(|e| (e.path.as_str().to_owned(), e.size))
            .collect();
        entries.sort();
        entries
    }

    #[test]
    fn files_live_in_folders_under_the_destinations_folder() {
        let drive = FakeDrive::start();
        let storage = DriveStorage::new(drive.settings("sietch"));
        assert_eq!(listed(&storage, ""), []);
        storage.create().unwrap();
        storage.create().unwrap();
        storage.info().unwrap();
        storage
            .write(&path("laptop/data/ab/abc"), &mut &b"pack"[..])
            .unwrap();
        storage
            .write(&path("laptop/config"), &mut &b"cfg"[..])
            .unwrap();
        storage
            .write(&path("sietch/laptop/1.rec"), &mut &b"record"[..])
            .unwrap();
        assert_eq!(
            listed(&storage, ""),
            [
                ("laptop/config".to_owned(), 3),
                ("laptop/data/ab/abc".to_owned(), 4),
                ("sietch/laptop/1.rec".to_owned(), 6),
            ]
        );
        assert_eq!(
            listed(&storage, "laptop/data"),
            [("laptop/data/ab/abc".to_owned(), 4)]
        );
        assert_eq!(listed(&storage, "nowhere"), []);
        assert_eq!(read(&storage, "laptop/data/ab/abc", None), b"pack");
        assert_eq!(read(&storage, "laptop/data/ab/abc", Some(1..3)), b"ac");
        assert_eq!(read(&storage, "laptop/data/ab/abc", Some(2..99)), b"ck");
        assert_eq!(read(&storage, "laptop/data/ab/abc", Some(4..9)), b"");
        assert_eq!(read(&storage, "laptop/config", Some(0..0)), b"");
        assert!(matches!(
            storage.read(&path("laptop/missing"), None),
            Err(StorageError::NotFound(_))
        ));

        // A second process finds the same folders, and makes none again.
        let other = DriveStorage::new(drive.settings("sietch"));
        other
            .write(&path("laptop/keys/k"), &mut &b"key"[..])
            .unwrap();
        let folders = drive
            .files()
            .into_iter()
            .filter(|(p, _, _)| p == "sietch/laptop/keys/k")
            .count();
        assert_eq!(folders, 1);
        assert_eq!(read(&storage, "laptop/keys/k", None), b"key");
    }

    #[test]
    fn replacing_and_removing_send_files_to_the_trash() {
        let drive = FakeDrive::start();
        let storage = DriveStorage::new(drive.settings("sietch"));
        storage.write(&path("a/f"), &mut &b"one"[..]).unwrap();
        storage.write(&path("a/f"), &mut &b"two!"[..]).unwrap();
        assert_eq!(read(&storage, "a/f", None), b"two!");
        assert_eq!(listed(&storage, "a"), [("a/f".to_owned(), 4)]);
        storage.remove(&path("a/f")).unwrap();
        storage.remove(&path("a/f")).unwrap();
        storage.remove(&path("b/never")).unwrap();
        assert_eq!(listed(&storage, ""), []);
        assert_eq!(
            drive.files(),
            [
                ("sietch/a/f".to_owned(), 3, true),
                ("sietch/a/f".to_owned(), 4, true),
            ]
        );
    }

    #[test]
    fn large_files_go_up_in_chunks_and_empty_ones_too() {
        let drive = FakeDrive::start();
        let storage = DriveStorage::new(drive.settings("sietch"));
        let big: Vec<u8> = (0..2 * CHUNK + 1234).map(|i| (i % 251) as u8).collect();
        storage.write(&path("big"), &mut big.as_slice()).unwrap();
        // One request starts the upload, then one per chunk.
        assert_eq!(drive.requests("upload"), 4);
        assert_eq!(read(&storage, "big", None), big);
        let exact = vec![9_u8; CHUNK];
        storage
            .write(&path("exact"), &mut exact.as_slice())
            .unwrap();
        assert_eq!(read(&storage, "exact", None).len(), CHUNK);
        storage.write(&path("empty"), &mut &b""[..]).unwrap();
        assert_eq!(read(&storage, "empty", None), b"");
        assert_eq!(listed(&storage, "").len(), 3);
    }

    #[test]
    fn busy_answers_are_retried_and_long_listings_paged() {
        let drive = FakeDrive::start();
        let storage = DriveStorage::new(drive.settings("sietch"));
        drive.fail_next(&[503, 429, 403]);
        storage.write(&path("f"), &mut &b"x"[..]).unwrap();
        drive.page_size(2);
        for i in 0..5 {
            storage
                .write(&path(&format!("d/{i}")), &mut &b"y"[..])
                .unwrap();
        }
        assert_eq!(listed(&storage, "").len(), 6);
    }

    #[test]
    fn the_daily_limit_and_a_revoked_sign_in_say_what_happened() {
        let drive = FakeDrive::start();
        let storage = DriveStorage::new(drive.settings("sietch"));
        storage.create().unwrap();
        drive.limit_uploads(Some(2));
        let err = storage
            .write(&path("f"), &mut &b"too much"[..])
            .unwrap_err();
        let message = format!("{:?}", err);
        assert!(message.contains("daily upload limit"), "{message}");
        drive.limit_uploads(None);
        storage.write(&path("f"), &mut &b"next day"[..]).unwrap();

        drive.revoke();
        let fresh = DriveStorage::new(drive.settings("sietch"));
        let message = format!("{:?}", fresh.info().unwrap_err());
        assert!(message.contains("sign-in"), "{message}");
    }

    // Not on Windows yet: backups take `/`-separated paths until M13 (ADR 0007).
    #[cfg(unix)]
    #[test]
    fn plain_restic_reads_a_repository_backed_up_to_drive() {
        use std::{fs, sync::Arc};

        use sietch_types::PlanId;

        use crate::{BackupRequest, Destination, Progress};

        let drive = FakeDrive::start();
        let dir = tempfile::tempdir().unwrap();
        let src = dir.path().join("home");
        fs::create_dir_all(src.join("docs")).unwrap();
        fs::write(src.join("docs/a.txt"), "on drive").unwrap();
        let src = src.to_str().unwrap().to_owned();

        let storage: Arc<dyn Storage> = Arc::new(DriveStorage::new(drive.settings("sietch")));
        let place = Destination::new(storage);
        let dest = place
            .device(&sietch_types::DeviceId::new("laptop").unwrap())
            .unwrap();
        let repo = dest.init("pw", None).unwrap();
        assert_eq!(repo.datapack_size(), Some(128 * 1024 * 1024));
        repo.backup(
            &BackupRequest {
                plan: PlanId::new("docs").unwrap(),
                roots: vec![src.clone()],
                paths: vec![format!("{src}/docs/a.txt")],
                time: None,
                host: Some("laptop".to_owned()),
            },
            &Arc::new(Progress::default()),
        )
        .unwrap();
        assert_eq!(dest.open("pw").unwrap().snapshots(None).unwrap().len(), 1);

        let copy = dir.path().join("copy");
        drive.copy_to("sietch/laptop", &copy);
        crate::testing::restic_check(&copy, "pw");
    }
}
