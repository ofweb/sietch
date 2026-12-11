//! Signing in to Google Drive: OAuth for an installed app, with a loopback
//! redirect and PKCE, asking only for the `drive.file` scope (ADR 0012).
//!
//! The browser sends the person back to a port on 127.0.0.1 that only this
//! process listens on, with a code that is worth nothing without the
//! verifier this process keeps. The refresh token it gets is handed back to
//! the caller once, and never written anywhere by sietch.

use std::{
    io::{BufRead as _, BufReader, Write as _},
    net::{TcpListener, TcpStream},
    sync::atomic::{AtomicBool, Ordering},
    time::{Duration, Instant},
};

use base64::Engine as _;
use secrecy::{ExposeSecret, SecretString};
use serde::Deserialize;
use sha2::{Digest as _, Sha256};

use crate::gdrive::DriveEndpoints;

/// Only the files sietch creates or is given: nothing else in the Drive.
pub const DRIVE_SCOPE: &str = "https://www.googleapis.com/auth/drive.file";

/// A sign-in waiting for the browser to come back.
pub struct SignIn {
    endpoints: DriveEndpoints,
    client_id: String,
    listener: TcpListener,
    redirect: String,
    verifier: String,
    state: String,
    url: String,
}

#[derive(Debug, Deserialize)]
struct Tokens {
    refresh_token: Option<String>,
    scope: Option<String>,
}

impl SignIn {
    /// Listens on a free port of 127.0.0.1 and makes the address to open in
    /// a browser.
    pub fn start(endpoints: DriveEndpoints, client_id: &str) -> Result<Self, String> {
        let listener = TcpListener::bind("127.0.0.1:0")
            .map_err(|err| format!("can't listen for the browser's answer: {err}"))?;
        let port = listener
            .local_addr()
            .map_err(|err| format!("can't listen for the browser's answer: {err}"))?
            .port();
        let redirect = format!("http://127.0.0.1:{port}/");
        let verifier = random_text(48)?;
        let state = random_text(16)?;
        let challenge = base64_url(&Sha256::digest(verifier.as_bytes()));
        let url = format!(
            "{}?{}",
            endpoints.auth,
            [
                ("client_id", client_id),
                ("redirect_uri", redirect.as_str()),
                ("response_type", "code"),
                ("scope", DRIVE_SCOPE),
                ("code_challenge", challenge.as_str()),
                ("code_challenge_method", "S256"),
                // A refresh token, every time: the person may sign in again
                // after revoking the last one.
                ("access_type", "offline"),
                ("prompt", "consent"),
                ("state", state.as_str()),
            ]
            .iter()
            .map(|(key, value)| format!("{key}={}", encode(value)))
            .collect::<Vec<_>>()
            .join("&")
        );
        Ok(Self {
            endpoints,
            client_id: client_id.to_owned(),
            listener,
            redirect,
            verifier,
            state,
            url,
        })
    }

    /// Where the person signs in.
    pub fn url(&self) -> &str {
        &self.url
    }

    /// Waits up to `timeout` for the browser to come back, and trades its
    /// code for a refresh token.
    pub fn finish(
        self,
        client_secret: &SecretString,
        timeout: Duration,
    ) -> Result<SecretString, String> {
        let never = AtomicBool::new(false);
        self.finish_cancellable(client_secret, timeout, &never)
    }

    /// Waits up to `timeout` (stopping early when `cancelled` becomes true)
    /// for the browser to come back, and trades its code for a refresh token.
    pub fn finish_cancellable(
        self,
        client_secret: &SecretString,
        timeout: Duration,
        cancelled: &AtomicBool,
    ) -> Result<SecretString, String> {
        let deadline = Instant::now() + timeout;
        self.listener
            .set_nonblocking(true)
            .map_err(|err| format!("can't wait for the browser: {err}"))?;
        let code = loop {
            if cancelled.load(Ordering::Relaxed) {
                return Err("sign-in was superseded by a newer sign-in attempt".to_owned());
            }
            match self.listener.accept() {
                Ok((stream, _)) => {
                    if let Some(answer) = self.answer(stream)? {
                        break answer;
                    }
                }
                Err(err) if err.kind() == std::io::ErrorKind::WouldBlock => {
                    if Instant::now() > deadline {
                        return Err("nobody signed in in time; run it again".to_owned());
                    }
                    std::thread::sleep(Duration::from_millis(50));
                }
                Err(err) => return Err(format!("can't wait for the browser: {err}")),
            }
        };
        self.exchange(&code, client_secret)
    }

    /// Reads one request from the browser: the code, or `None` for one
    /// that isn't the answer (a favicon).
    fn answer(&self, stream: TcpStream) -> Result<Option<String>, String> {
        let _ = stream.set_nonblocking(false);
        let _ = stream.set_read_timeout(Some(Duration::from_secs(10)));
        let mut reader = BufReader::new(&stream);
        let mut line = String::new();
        if reader.read_line(&mut line).is_err() {
            return Ok(None);
        }
        // Drain the headers, so the browser gets its answer.
        let mut header = String::new();
        while reader.read_line(&mut header).is_ok_and(|n| n > 2) {
            header.clear();
        }
        let target = line.split_whitespace().nth(1).unwrap_or_default();
        let query = target.split_once('?').map_or("", |(_, query)| query);
        let field = |name: &str| {
            query
                .split('&')
                .filter_map(|pair| pair.split_once('='))
                .find(|(key, _)| *key == name)
                .map(|(_, value)| decode(value))
        };
        let respond = |status: &str, text: &str| {
            let body = format!(
                "<!doctype html><meta charset=utf-8><title>sietch</title>\
                 <p style=\"font-family:sans-serif\">{text}</p>"
            );
            let _ = write!(
                &stream,
                "HTTP/1.1 {status}\r\nContent-Type: text/html; charset=utf-8\r\n\
                 Content-Length: {}\r\nConnection: close\r\n\r\n{body}",
                body.len()
            );
        };
        if field("code").is_none() && field("error").is_none() {
            respond("404 Not Found", "Nothing here.");
            return Ok(None);
        }
        if field("state").as_deref() != Some(self.state.as_str()) {
            respond("400 Bad Request", "This answer isn't for this sign-in.");
            return Err("the browser came back from another sign-in; run it again".to_owned());
        }
        if let Some(error) = field("error") {
            respond(
                "200 OK",
                "sietch wasn't allowed in. You can close this tab.",
            );
            return Err(format!("Google didn't allow sietch in: {error}"));
        }
        respond(
            "200 OK",
            "sietch is signed in to Google Drive. You can close this tab.",
        );
        Ok(field("code"))
    }

    fn exchange(&self, code: &str, client_secret: &SecretString) -> Result<SecretString, String> {
        let response = self
            .endpoints
            .agent()
            .post(&self.endpoints.token)
            .send_form([
                ("client_id", self.client_id.as_str()),
                ("client_secret", client_secret.expose_secret()),
                ("code", code),
                ("code_verifier", self.verifier.as_str()),
                ("redirect_uri", self.redirect.as_str()),
                ("grant_type", "authorization_code"),
            ])
            .map_err(|err| format!("can't reach Google's sign-in: {err}"))?;
        let status = response.status().as_u16();
        let mut body = response.into_body();
        if status != 200 {
            let text = body.read_to_string().unwrap_or_default();
            return Err(format!(
                "Google's sign-in refused the code ({status}): {}",
                text.trim()
            ));
        }
        let tokens: Tokens = body
            .read_json()
            .map_err(|err| format!("Google's sign-in answered oddly: {err}"))?;
        if let Some(scope) = &tokens.scope
            && !scope.split(' ').any(|granted| granted == DRIVE_SCOPE)
        {
            return Err(format!(
                "Google granted `{scope}`, not access to sietch's own files; sign in again and \
                 allow it"
            ));
        }
        tokens
            .refresh_token
            .map(SecretString::from)
            .ok_or_else(|| "Google's sign-in sent no refresh token; sign in again".to_owned())
    }
}

fn random_text(bytes: usize) -> Result<String, String> {
    let mut raw = vec![0_u8; bytes];
    getrandom::fill(&mut raw).map_err(|err| format!("no randomness: {err}"))?;
    Ok(base64_url(&raw))
}

fn base64_url(bytes: &[u8]) -> String {
    base64::engine::general_purpose::URL_SAFE_NO_PAD.encode(bytes)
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

fn decode(text: &str) -> String {
    let bytes = text.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut i = 0;
    while i < bytes.len() {
        match bytes[i] {
            b'+' => out.push(b' '),
            b'%' if i + 2 < bytes.len() => {
                match std::str::from_utf8(&bytes[i + 1..i + 3])
                    .ok()
                    .and_then(|hex| u8::from_str_radix(hex, 16).ok())
                {
                    Some(byte) => {
                        out.push(byte);
                        i += 2;
                    }
                    None => out.push(b'%'),
                }
            }
            byte => out.push(byte),
        }
        i += 1;
    }
    String::from_utf8_lossy(&out).into_owned()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::fake_gdrive::{CLIENT_ID, CLIENT_SECRET, FakeDrive, REFRESH_TOKEN};

    /// What a browser does: follows the sign-in page's redirect back.
    fn browse(url: &str) {
        let agent = ureq::Agent::config_builder()
            .proxy(None)
            .build()
            .new_agent();
        agent.get(url).call().unwrap();
    }

    #[test]
    fn a_sign_in_asks_for_sietchs_own_files_and_returns_a_refresh_token() {
        let drive = FakeDrive::start();
        let endpoints = DriveEndpoints::at(drive.url());
        let sign_in = SignIn::start(endpoints, CLIENT_ID).unwrap();
        let url = sign_in.url().to_owned();
        assert!(url.contains("drive.file"), "{url}");
        let browser = std::thread::spawn(move || browse(&url));
        let token = sign_in
            .finish(&SecretString::from(CLIENT_SECRET), Duration::from_secs(10))
            .unwrap();
        browser.join().unwrap();
        assert_eq!(token.expose_secret(), REFRESH_TOKEN);
    }

    #[test]
    fn a_sign_in_nobody_finishes_gives_up() {
        let drive = FakeDrive::start();
        let sign_in = SignIn::start(DriveEndpoints::at(drive.url()), CLIENT_ID).unwrap();
        let err = sign_in
            .finish(
                &SecretString::from(CLIENT_SECRET),
                Duration::from_millis(100),
            )
            .unwrap_err();
        assert!(err.contains("in time"), "{err}");
    }
}
