//! Shipped ntfy notifier WASM plugin (B-0004 S1).

use std::collections::BTreeMap;

use sietch_plugin_sdk::{HttpMethod, PluginCall, PluginReply, dispatch, http, secret};

#[unsafe(no_mangle)]
pub extern "C" fn sietch_call(ptr: i32, len: i32) -> u64 {
    dispatch(ptr, len, handle)
}

fn send(settings: &BTreeMap<String, String>, title: &str, body: &str) -> Result<String, String> {
    let url = settings
        .get("topic_url")
        .filter(|s| !s.trim().is_empty())
        .ok_or_else(|| "ntfy requires `topic_url` (e.g. https://ntfy.sh/my-topic)".to_owned())?;
    let mut headers = BTreeMap::new();
    headers.insert("Title".to_owned(), title.to_owned());
    if let Some(token_ref) = settings.get("token").filter(|s| !s.trim().is_empty()) {
        let token = secret(token_ref)?;
        headers.insert("Authorization".to_owned(), format!("Bearer {token}"));
    }
    let (code, _, resp) = http(HttpMethod::Post, url, headers, Some(body.as_bytes()))?;
    if (200..300).contains(&code) {
        Ok(format!("Sent ntfy notification to {url} (HTTP {code})"))
    } else {
        Err(format!(
            "ntfy returned HTTP {code}: {}",
            String::from_utf8_lossy(&resp).trim()
        ))
    }
}

fn handle(call: PluginCall) -> PluginReply {
    match call {
        PluginCall::Health { settings } => {
            match send(
                &settings,
                "sietch test",
                "ntfy plugin connection check succeeded",
            ) {
                Ok(summary) => PluginReply::Health {
                    ok: true,
                    summary,
                    add_only: None,
                    warning: None,
                    vaults: Vec::new(),
                },
                Err(summary) => PluginReply::Health {
                    ok: false,
                    summary,
                    add_only: None,
                    warning: None,
                    vaults: Vec::new(),
                },
            }
        }
        PluginCall::Notify {
            settings,
            title,
            body,
        } => match send(&settings, &title, &body) {
            Ok(message) => PluginReply::Ok {
                message: Some(message),
            },
            Err(message) => PluginReply::Error {
                message,
                not_found: false,
            },
        },
        _ => PluginReply::Error {
            message: "unsupported call for ntfy plugin".to_owned(),
            not_found: false,
        },
    }
}
