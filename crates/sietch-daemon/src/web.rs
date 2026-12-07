//! The web UI over HTTP on 127.0.0.1: the embedded app, `POST /api/request`
//! (the same envelope as the unix socket, answered with the final reply),
//! and the `/api/events` WebSocket of [`Change`]s.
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
use sietch_proto::{Change, Envelope, Failure, PROTOCOL, Reply};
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
    codes: Mutex<HashMap<String, Instant>>,
}

impl UiAuth {
    pub fn new(addr: SocketAddr, session: String) -> Self {
        Self {
            addr,
            session,
            codes: Mutex::new(HashMap::new()),
        }
    }

    /// A link that signs a browser in, once, for a few minutes.
    pub fn link(&self) -> Result<String, Failure> {
        let mut bytes = [0_u8; 16];
        getrandom::fill(&mut bytes)
            .map_err(|err| Failure::new(format!("can't make a sign-in link: {err}")))?;
        let code = hex::encode(bytes);
        let mut codes = self.codes.lock().unwrap_or_else(|e| e.into_inner());
        codes.retain(|_, expires| *expires > Instant::now());
        codes.insert(code.clone(), Instant::now() + LINK_LIFETIME);
        Ok(format!("http://{}/login?code={code}", self.addr))
    }

    fn redeem(&self, code: &str) -> bool {
        let mut codes = self.codes.lock().unwrap_or_else(|e| e.into_inner());
        codes
            .remove(code)
            .is_some_and(|expires| expires > Instant::now())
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
    if !shared.auth.redeem(&query.code) {
        return plain(
            StatusCode::FORBIDDEN,
            "This sign-in link has been used or has expired. Run `sietch ui` again.",
        );
    }
    let cookie = format!(
        "{COOKIE}={}; HttpOnly; SameSite=Strict; Path=/; Max-Age=31536000",
        shared.auth.session
    );
    ([(header::SET_COOKIE, cookie)], Redirect::to("/")).into_response()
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
        let link = auth.link().unwrap();
        let code = link.split("code=").nth(1).unwrap();
        assert!(link.starts_with("http://127.0.0.1:7457/login?code="));
        assert!(auth.redeem(code));
        assert!(!auth.redeem(code));
        assert!(!auth.redeem("made-up"));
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
