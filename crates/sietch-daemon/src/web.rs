//! The web UI over HTTP on 127.0.0.1: the embedded app, `POST /api/request`
//! (the same envelope as the unix socket, answered with the final reply),
//! the `/api/events` WebSocket of [`Change`]s, and `/api/download` for
//! files and folders out of a snapshot.
//!
//! A browser signs in with a one-time link from `sietch ui`, which sets a
//! cookie derived from the device key. Requests must name this server in
//! `Host` (no DNS rebinding) and, for the API, come from its own `Origin`
//! (no other website can drive it).

use std::collections::HashMap;
use std::net::SocketAddr;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use axum::Router;
use axum::body::Bytes;
use axum::extract::ws::{Message, WebSocket, WebSocketUpgrade};
use axum::extract::{Query, State};
use axum::http::{HeaderMap, StatusCode, Uri, header};
use axum::response::{IntoResponse, Redirect, Response};
use axum::routing::{any, get, post};
use sietch_proto::{Change, DumpFormat, Envelope, Failure, PROTOCOL, Reply};
use sietch_types::{DestinationId, DeviceId};
use tokio::net::TcpListener;
use tokio::sync::{broadcast, mpsc};

use crate::core::{CoreMsg, CoreSender};

/// How long a sign-in link works.
const LINK_LIFETIME: Duration = Duration::from_secs(5 * 60);
const COOKIE: &str = "sietch_session";

/// Who may use the UI: the session cookie, and the one-time sign-in codes
/// handed out so far.
pub struct UiAuth {
    addr: SocketAddr,
    session: String,
    codes: Mutex<HashMap<String, (Instant, String)>>,
}

/// Where a one-time browser sign-in link redirects after authenticating.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Landing {
    Home,
    Setup,
}

impl Landing {
    pub const fn path(self) -> &'static str {
        match self {
            Self::Home => "/",
            Self::Setup => "/setup",
        }
    }
}

impl UiAuth {
    pub fn new(addr: SocketAddr, session: String) -> Self {
        Self {
            addr,
            session,
            codes: Mutex::new(HashMap::new()),
        }
    }

    /// A link that signs a browser in, once, for a few minutes, then lands
    /// at `landing`.
    pub fn link(&self, landing: Landing) -> Result<String, Failure> {
        let mut bytes = [0_u8; 16];
        getrandom::fill(&mut bytes)
            .map_err(|err| Failure::new(format!("can't make a sign-in link: {err}")))?;
        let code = hex::encode(bytes);
        let mut codes = self.codes.lock().unwrap_or_else(|e| e.into_inner());
        codes.retain(|_, (expires, _)| *expires > Instant::now());
        codes.insert(
            code.clone(),
            (Instant::now() + LINK_LIFETIME, landing.path().to_owned()),
        );
        Ok(format!("http://{}/login?code={code}", self.addr))
    }

    fn redeem(&self, code: &str) -> Option<String> {
        let mut codes = self.codes.lock().unwrap_or_else(|e| e.into_inner());
        codes
            .remove(code)
            .and_then(|(expires, next)| (expires > Instant::now()).then_some(next))
    }

    /// The `Host` values this server answers to.
    fn host_allowed(&self, host: &str) -> bool {
        let port = self.addr.port();
        [
            format!("127.0.0.1:{port}"),
            format!("localhost:{port}"),
            format!("[::1]:{port}"),
        ]
        .iter()
        .any(|allowed| allowed == host)
    }

    fn signed_in(&self, headers: &HeaderMap) -> bool {
        headers
            .get_all(header::COOKIE)
            .iter()
            .filter_map(|v| v.to_str().ok())
            .flat_map(|v| v.split(';'))
            .filter_map(|pair| pair.trim().split_once('='))
            .any(|(name, value)| name == COOKIE && constant_eq(value, &self.session))
    }
}

/// Compares without stopping at the first difference.
fn constant_eq(a: &str, b: &str) -> bool {
    a.len() == b.len()
        && a.bytes()
            .zip(b.bytes())
            .fold(0_u8, |diff, (x, y)| diff | (x ^ y))
            == 0
}

#[derive(Clone)]
struct Shared {
    auth: Arc<UiAuth>,
    to_core: CoreSender,
    changes: broadcast::Sender<Change>,
}

/// Serves the UI until the listener fails.
pub async fn serve(
    listener: TcpListener,
    auth: Arc<UiAuth>,
    to_core: CoreSender,
    changes: broadcast::Sender<Change>,
) {
    let shared = Shared {
        auth,
        to_core,
        changes,
    };
    let app = Router::new()
        .route("/login", get(login))
        .route("/api/request", post(request))
        .route("/api/events", get(events))
        .route("/api/download", get(download))
        .route("/api/{*rest}", any(not_found))
        .fallback(get(asset))
        .with_state(shared);
    if let Err(err) = axum::serve(listener, app).await {
        eprintln!("the web UI stopped: {err}");
    }
}

fn plain(status: StatusCode, text: &str) -> Response {
    (
        status,
        [(header::CONTENT_TYPE, "text/plain; charset=utf-8")],
        text.to_owned(),
    )
        .into_response()
}

/// Refuses requests that don't name this server: a website that points
/// its own name at 127.0.0.1 gets nothing.
fn check_host(shared: &Shared, headers: &HeaderMap) -> Result<(), Response> {
    let host = headers
        .get(header::HOST)
        .and_then(|h| h.to_str().ok())
        .unwrap_or_default();
    if shared.auth.host_allowed(host) {
        Ok(())
    } else {
        Err(plain(StatusCode::MISDIRECTED_REQUEST, "unknown host"))
    }
}

/// Refuses API calls from other websites, and from browsers that haven't
/// signed in.
fn check_api(shared: &Shared, headers: &HeaderMap) -> Result<(), Response> {
    check_host(shared, headers)?;
    let origin = headers
        .get(header::ORIGIN)
        .and_then(|h| h.to_str().ok())
        .unwrap_or_default();
    let same_origin = origin
        .strip_prefix("http://")
        .is_some_and(|host| shared.auth.host_allowed(host));
    if !same_origin {
        return Err(plain(
            StatusCode::FORBIDDEN,
            "cross-origin requests aren't allowed",
        ));
    }
    if !shared.auth.signed_in(headers) {
        let reply = Reply::Error(Failure::new(
            "this browser isn't signed in to sietch: run `sietch ui` on this computer",
        ));
        return Err((StatusCode::UNAUTHORIZED, axum::Json(reply)).into_response());
    }
    Ok(())
}

#[derive(serde::Deserialize)]
struct LoginQuery {
    code: String,
}

async fn login(
    State(shared): State<Shared>,
    headers: HeaderMap,
    Query(query): Query<LoginQuery>,
) -> Response {
    if let Err(response) = check_host(&shared, &headers) {
        return response;
    }
    let Some(next) = shared.auth.redeem(&query.code) else {
        return plain(
            StatusCode::FORBIDDEN,
            "This sign-in link has been used or has expired. Run `sietch ui` again.",
        );
    };
    let cookie = format!(
        "{COOKIE}={}; HttpOnly; SameSite=Strict; Path=/; Max-Age=31536000",
        shared.auth.session
    );
    ([(header::SET_COOKIE, cookie)], Redirect::to(&next)).into_response()
}

async fn request(State(shared): State<Shared>, headers: HeaderMap, body: Bytes) -> Response {
    if let Err(response) = check_api(&shared, &headers) {
        return response;
    }
    let reply = match serde_json::from_slice::<Envelope>(&body) {
        Ok(envelope) if envelope.protocol == PROTOCOL => ask(&shared, envelope).await,
        Ok(_) => Reply::Error(Failure::new(
            "sietch was upgraded since this page was loaded: reload it",
        )),
        Err(err) => Reply::Error(Failure::new(format!("can't read the request: {err}"))),
    };
    let status = match reply {
        Reply::Error(_) => StatusCode::UNPROCESSABLE_ENTITY,
        _ => StatusCode::OK,
    };
    (status, axum::Json(reply)).into_response()
}

/// The request's final reply; progress goes out on the event socket.
async fn ask(shared: &Shared, envelope: Envelope) -> Reply {
    let (reply, mut replies) = mpsc::unbounded_channel();
    let request = envelope.request;
    if shared
        .to_core
        .send(CoreMsg::Request { request, reply })
        .is_err()
    {
        return Reply::Error(Failure::new("the daemon is stopping"));
    }
    while let Some(reply) = replies.recv().await {
        if !matches!(reply, Reply::Event(_)) {
            return reply;
        }
    }
    Reply::Error(Failure::new("the daemon didn't answer"))
}

async fn events(
    State(shared): State<Shared>,
    headers: HeaderMap,
    upgrade: WebSocketUpgrade,
) -> Response {
    if let Err(response) = check_api(&shared, &headers) {
        return response;
    }
    let changes = shared.changes.subscribe();
    upgrade.on_upgrade(move |socket| forward(socket, changes))
}

async fn forward(mut socket: WebSocket, mut changes: broadcast::Receiver<Change>) {
    loop {
        let change = tokio::select! {
            change = changes.recv() => match change {
                Ok(change) => change,
                Err(broadcast::error::RecvError::Lagged(_)) => Change::Lagged,
                Err(broadcast::error::RecvError::Closed) => return,
            },
            message = socket.recv() => match message {
                Some(Ok(_)) => continue,
                _ => return,
            },
        };
        let Ok(text) = serde_json::to_string(&change) else {
            continue;
        };
        if socket.send(Message::Text(text.into())).await.is_err() {
            return;
        }
    }
}

#[derive(serde::Deserialize)]
struct DownloadQuery {
    snapshot: String,
    path: String,
    #[serde(default)]
    format: DumpFormat,
    device: Option<DeviceId>,
    destination: Option<DestinationId>,
}

/// A file as it was, or a folder as a zip or tar, streamed as it's read.
/// It's opened by following a link, which sends no `Origin`; the cookie
/// (SameSite=Strict) and `Sec-Fetch-Site` keep other websites out.
async fn download(
    State(shared): State<Shared>,
    headers: HeaderMap,
    Query(query): Query<DownloadQuery>,
) -> Response {
    if let Err(response) = check_host(&shared, &headers) {
        return response;
    }
    let fetched_from = headers
        .get("sec-fetch-site")
        .and_then(|h| h.to_str().ok())
        .unwrap_or("none");
    if !matches!(fetched_from, "same-origin" | "none") {
        return plain(StatusCode::FORBIDDEN, "cross-site downloads aren't allowed");
    }
    if !shared.auth.signed_in(&headers) {
        return plain(
            StatusCode::UNAUTHORIZED,
            "This browser isn't signed in to sietch: run `sietch ui` on this computer.",
        );
    }
    let (start, started) = tokio::sync::oneshot::channel();
    let (out, chunks) = mpsc::channel(4);
    let of = crate::ops::DumpOf {
        snapshot: query.snapshot,
        path: query.path,
        format: query.format,
        owner: query.device,
        destination: query.destination,
    };
    if shared
        .to_core
        .send(CoreMsg::Download { of, start, out })
        .is_err()
    {
        return plain(StatusCode::SERVICE_UNAVAILABLE, "the daemon is stopping");
    }
    let (format, name) = match started.await {
        Ok(Ok(found)) => found,
        Ok(Err(failure)) => {
            let text = std::iter::once(failure.message)
                .chain(failure.causes)
                .collect::<Vec<_>>()
                .join(": ");
            return plain(StatusCode::UNPROCESSABLE_ENTITY, &text);
        }
        Err(_) => return plain(StatusCode::INTERNAL_SERVER_ERROR, "the download stopped"),
    };
    let content_type = match format {
        DumpFormat::Zip => "application/zip",
        DumpFormat::Tar => "application/x-tar",
        DumpFormat::Auto | DumpFormat::Raw => "application/octet-stream",
    };
    (
        [
            (header::CONTENT_TYPE, content_type.to_owned()),
            (header::CONTENT_DISPOSITION, attachment(&name)),
            (header::CACHE_CONTROL, "no-store".to_owned()),
            (header::X_CONTENT_TYPE_OPTIONS, "nosniff".to_owned()),
        ],
        axum::body::Body::new(Chunks(chunks)),
    )
        .into_response()
}

/// `attachment` with the name kept to safe ASCII, and in full as UTF-8.
fn attachment(name: &str) -> String {
    let plain: String = name
        .chars()
        .map(|c| {
            if c.is_ascii_alphanumeric() || "._- ".contains(c) {
                c
            } else {
                '_'
            }
        })
        .collect();
    let encoded: String = name
        .bytes()
        .map(|b| {
            if b.is_ascii_alphanumeric() || b"._-".contains(&b) {
                (b as char).to_string()
            } else {
                format!("%{b:02X}")
            }
        })
        .collect();
    format!("attachment; filename=\"{plain}\"; filename*=UTF-8''{encoded}")
}

/// A response body from the bytes a dump sends; an error ends it as a
/// failed download.
struct Chunks(mpsc::Receiver<Result<Bytes, Failure>>);

impl axum::body::HttpBody for Chunks {
    type Data = Bytes;
    type Error = std::io::Error;

    fn poll_frame(
        mut self: std::pin::Pin<&mut Self>,
        cx: &mut std::task::Context<'_>,
    ) -> std::task::Poll<Option<Result<http_body::Frame<Bytes>, Self::Error>>> {
        self.0.poll_recv(cx).map(|chunk| {
            chunk.map(|chunk| {
                chunk
                    .map(http_body::Frame::data)
                    .map_err(|failure| std::io::Error::other(failure.message))
            })
        })
    }
}

/// Sends what's written to a download, a quarter of a MiB at a time.
pub struct ChannelWriter {
    out: mpsc::Sender<Result<Bytes, Failure>>,
    buf: Vec<u8>,
}

const CHUNK: usize = 256 * 1024;

impl ChannelWriter {
    pub fn new(out: mpsc::Sender<Result<Bytes, Failure>>) -> Self {
        Self {
            out,
            buf: Vec::with_capacity(CHUNK),
        }
    }

    fn send(&mut self) -> std::io::Result<()> {
        if self.buf.is_empty() {
            return Ok(());
        }
        let chunk = Bytes::from(std::mem::replace(&mut self.buf, Vec::with_capacity(CHUNK)));
        self.out.blocking_send(Ok(chunk)).map_err(|_| {
            std::io::Error::new(
                std::io::ErrorKind::BrokenPipe,
                "the browser stopped the download",
            )
        })
    }
}

impl std::io::Write for ChannelWriter {
    fn write(&mut self, data: &[u8]) -> std::io::Result<usize> {
        self.buf.extend_from_slice(data);
        if self.buf.len() >= CHUNK {
            self.send()?;
        }
        Ok(data.len())
    }

    fn flush(&mut self) -> std::io::Result<()> {
        self.send()
    }
}

async fn not_found() -> Response {
    plain(StatusCode::NOT_FOUND, "no such API route")
}

async fn asset(State(shared): State<Shared>, headers: HeaderMap, uri: Uri) -> Response {
    if let Err(response) = check_host(&shared, &headers) {
        return response;
    }
    let found = sietch_web::asset(uri.path());
    let hashed = found.is_some_and(|a| a.path.starts_with("assets/"));
    let asset = found.unwrap_or_else(sietch_web::index);
    let cache = if hashed {
        "public, max-age=31536000, immutable"
    } else {
        "no-cache"
    };
    (
        [
            (header::CONTENT_TYPE, asset.content_type),
            (header::CACHE_CONTROL, cache),
            (header::X_CONTENT_TYPE_OPTIONS, "nosniff"),
            (header::REFERRER_POLICY, "no-referrer"),
        ],
        asset.bytes,
    )
        .into_response()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn links_work_once() {
        let auth = UiAuth::new("127.0.0.1:7457".parse().unwrap(), "s".repeat(64));
        let link = auth.link(Landing::Setup).unwrap();
        let code = link.split("code=").nth(1).unwrap();
        assert!(link.starts_with("http://127.0.0.1:7457/login?code="));
        assert_eq!(auth.redeem(code).as_deref(), Some("/setup"));
        assert!(auth.redeem(code).is_none());
        assert!(auth.redeem("made-up").is_none());
    }

    #[test]
    fn only_this_server_and_its_cookie_count() {
        let auth = UiAuth::new("127.0.0.1:7457".parse().unwrap(), "secret".into());
        assert!(auth.host_allowed("localhost:7457"));
        assert!(!auth.host_allowed("evil.example:7457"));
        assert!(!auth.host_allowed("127.0.0.1:80"));
        let mut headers = HeaderMap::new();
        headers.insert(
            header::COOKIE,
            "a=b; sietch_session=secret".parse().unwrap(),
        );
        assert!(auth.signed_in(&headers));
        headers.insert(header::COOKIE, "sietch_session=secreT".parse().unwrap());
        assert!(!auth.signed_in(&headers));
    }
}
