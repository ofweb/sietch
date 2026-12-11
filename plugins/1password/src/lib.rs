//! Shipped 1Password secret-provider WASM plugin (B-0004 S1).

use std::collections::BTreeMap;

use sietch_plugin_sdk::{PluginCall, PluginReply, command, dispatch, secret};

#[unsafe(no_mangle)]
pub extern "C" fn sietch_call(ptr: i32, len: i32) -> u64 {
    dispatch(ptr, len, handle)
}

fn op_env(settings: &BTreeMap<String, String>) -> Result<BTreeMap<String, String>, String> {
    let mut env = BTreeMap::new();
    if let Some(token_ref) = settings.get("token").filter(|s| !s.trim().is_empty()) {
        let token = secret(token_ref)?;
        env.insert("OP_SERVICE_ACCOUNT_TOKEN".to_owned(), token);
    }
    Ok(env)
}

fn handle(call: PluginCall) -> PluginReply {
    match call {
        PluginCall::Health { settings } => {
            let env = match op_env(&settings) {
                Ok(env) => env,
                Err(message) => {
                    return PluginReply::Health {
                        ok: false,
                        summary: message,
                        add_only: None,
                        warning: None,
                        vaults: Vec::new(),
                    };
                }
            };
            match command("op", &["vault", "list", "--format=json"], env) {
                Ok((Some(0), stdout, _)) => {
                    let vaults = serde_json::from_str::<Vec<serde_json::Value>>(&stdout)
                        .unwrap_or_default()
                        .into_iter()
                        .filter_map(|v| {
                            v.get("name")
                                .and_then(|n| n.as_str())
                                .map(ToOwned::to_owned)
                        })
                        .collect::<Vec<_>>();
                    PluginReply::Health {
                        ok: true,
                        summary: format!(
                            "Connected to 1Password ({} vault(s) accessible)",
                            vaults.len()
                        ),
                        add_only: None,
                        warning: None,
                        vaults,
                    }
                }
                Ok((code, _, stderr)) => PluginReply::Health {
                    ok: false,
                    summary: format!("`op vault list` failed (exit {code:?}): {}", stderr.trim()),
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
        PluginCall::SecretRead {
            settings,
            reference,
        } => {
            let env = match op_env(&settings) {
                Ok(env) => env,
                Err(message) => {
                    return PluginReply::Error {
                        message,
                        not_found: false,
                    };
                }
            };
            match command("op", &["read", "--no-newline", &reference], env) {
                Ok((Some(0), stdout, _)) => PluginReply::SecretValue {
                    value: stdout.trim_end_matches(['\r', '\n']).to_owned(),
                },
                Ok((code, _, stderr)) => PluginReply::Error {
                    message: format!("`op read` failed (exit {code:?}): {}", stderr.trim()),
                    not_found: false,
                },
                Err(message) => PluginReply::Error {
                    message,
                    not_found: false,
                },
            }
        }
        _ => PluginReply::Error {
            message: "unsupported call for 1password plugin".to_owned(),
            not_found: false,
        },
    }
}
