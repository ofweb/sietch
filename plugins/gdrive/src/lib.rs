//! Shipped Google Drive WASM plugin (B-0004 S1).

use std::collections::BTreeMap;

use sietch_plugin_sdk::{HttpMethod, PluginCall, PluginReply, dispatch, http, secret};

#[unsafe(no_mangle)]
pub extern "C" fn sietch_call(ptr: i32, len: i32) -> u64 {
    dispatch(ptr, len, handle)
}

fn handle(call: PluginCall) -> PluginReply {
    match call {
        PluginCall::Health { settings } | PluginCall::StorageInfo { settings } => {
            let folder = settings
                .get("folder")
                .cloned()
                .unwrap_or_else(|| "sietch".to_owned());
            let Some(client_id) = settings.get("client_id").filter(|s| !s.is_empty()) else {
                return PluginReply::Health {
                    ok: false,
                    summary: "Google Drive requires `client_id`".to_owned(),
                    add_only: None,
                    warning: None,
                    vaults: Vec::new(),
                };
            };
            let Some(secret_ref) = settings.get("client_secret").filter(|s| !s.is_empty()) else {
                return PluginReply::Health {
                    ok: false,
                    summary: "Google Drive requires `client_secret`".to_owned(),
                    add_only: None,
                    warning: None,
                    vaults: Vec::new(),
                };
            };
            let Some(token_ref) = settings.get("token").filter(|s| !s.is_empty()) else {
                return PluginReply::Health {
                    ok: false,
                    summary: "Not signed in to Google Drive yet (`token` is unset)".to_owned(),
                    add_only: None,
                    warning: None,
                    vaults: Vec::new(),
                };
            };
            let (client_secret, refresh_token) = match (secret(secret_ref), secret(token_ref)) {
                (Ok(s), Ok(t)) => (s, t),
                (Err(e), _) | (_, Err(e)) => {
                    return PluginReply::Health {
                        ok: false,
                        summary: e,
                        add_only: None,
                        warning: None,
                        vaults: Vec::new(),
                    };
                }
            };
            let token_url = settings
                .get("token_url")
                .cloned()
                .unwrap_or_else(|| "https://oauth2.googleapis.com/token".to_owned());
            let body = format!(
                "client_id={}&client_secret={}&refresh_token={}&grant_type=refresh_token",
                url_encode(client_id),
                url_encode(&client_secret),
                url_encode(&refresh_token),
            );
            let mut headers = BTreeMap::new();
            headers.insert(
                "Content-Type".to_owned(),
                "application/x-www-form-urlencoded".to_owned(),
            );
            match http(HttpMethod::Post, &token_url, headers, Some(body.as_bytes())) {
                Ok((200, _, _)) => PluginReply::Health {
                    ok: true,
                    summary: format!("Connected to Google Drive (My Drive/{folder})"),
                    add_only: Some(false),
                    warning: None,
                    vaults: Vec::new(),
                },
                Ok((code, _, resp)) => PluginReply::Health {
                    ok: false,
                    summary: format!(
                        "Google Drive token check failed (HTTP {code}): {}",
                        String::from_utf8_lossy(&resp).trim()
                    ),
                    add_only: None,
                    warning: None,
                    vaults: Vec::new(),
                },
                Err(message) => PluginReply::Health {
                    ok: false,
                    summary: message,
                    add_only: None,
                    warning: None,
                    vaults: Vec::new(),
                },
            }
        }
        _ => PluginReply::Error {
            message: "unsupported call for gdrive plugin".to_owned(),
            not_found: false,
        },
    }
}

fn url_encode(input: &str) -> String {
    let mut out = String::with_capacity(input.len());
    for b in input.bytes() {
        if b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_' | b'.' | b'~') {
            out.push(b as char);
        } else {
            out.push_str(&format!("%{b:02X}"));
        }
    }
    out
}
