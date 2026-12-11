//! Shipped WASM plugins embedded directly inside the `sietch` binary (B-0004 S1).

use sietch_plugin::{
    Capabilities, CapabilityRequest, FieldSpec, PluginKind, PluginManifest, PrereqSpec,
};

/// One shipped plugin: its manifest, compiled WASM bytes, and embedded Markdown guide.
#[derive(Debug, Clone)]
pub struct ShippedPlugin {
    pub manifest: PluginManifest,
    pub wasm: &'static [u8],
    pub guide: &'static str,
}

const B2_WASM: &[u8] = include_bytes!(concat!(env!("OUT_DIR"), "/b2.wasm"));
const ONE_PASSWORD_WASM: &[u8] = include_bytes!(concat!(env!("OUT_DIR"), "/1password.wasm"));
const GDRIVE_WASM: &[u8] = include_bytes!(concat!(env!("OUT_DIR"), "/gdrive.wasm"));
const NTFY_WASM: &[u8] = include_bytes!(concat!(env!("OUT_DIR"), "/ntfy.wasm"));

const B2_GUIDE: &str = include_str!("../../../docs/backblaze-b2.md");
const ONE_PASSWORD_GUIDE: &str = include_str!("../../../docs/1password.md");
const GDRIVE_GUIDE: &str = include_str!("../../../docs/google-drive.md");
const NTFY_GUIDE: &str = include_str!("../../../docs/ntfy.md");

/// Returns all shipped WASM plugins embedded in this build.
pub fn shipped_plugins() -> Vec<ShippedPlugin> {
    vec![
        b2_plugin(),
        one_password_plugin(),
        gdrive_plugin(),
        ntfy_plugin(),
    ]
}

/// Finds a shipped plugin by id (`b2`, `1password`, `gdrive`, `ntfy`).
pub fn shipped_plugin(id: &str) -> Option<ShippedPlugin> {
    match id {
        "b2" => Some(b2_plugin()),
        "1password" => Some(one_password_plugin()),
        "gdrive" => Some(gdrive_plugin()),
        "ntfy" => Some(ntfy_plugin()),
        _ => None,
    }
}

fn b2_plugin() -> ShippedPlugin {
    ShippedPlugin {
        manifest: PluginManifest {
            id: "b2".to_owned(),
            name: "Backblaze B2".to_owned(),
            version: env!("CARGO_PKG_VERSION").to_owned(),
            kind: PluginKind::Storage,
            summary: "Off-site object storage with add-only ransomware protection via per-device B2 application keys."
                .to_owned(),
            wasm: "b2.wasm".to_owned(),
            scheme: None,
            prerequisites: Vec::new(),
            fields: vec![
                FieldSpec {
                    key: "bucket".to_owned(),
                    label: "Bucket name".to_owned(),
                    required: true,
                    secret: false,
                    placeholder: Some("my-sietch-backups".to_owned()),
                    hint: Some("Private Backblaze B2 bucket with a lifecycle rule keeping hidden versions.".to_owned()),
                    default_value: None,
                },
                FieldSpec {
                    key: "prefix".to_owned(),
                    label: "Folder prefix".to_owned(),
                    required: false,
                    secret: false,
                    placeholder: Some("sietch".to_owned()),
                    hint: Some("Optional prefix inside the bucket (defaults to `sietch`).".to_owned()),
                    default_value: Some("sietch".to_owned()),
                },
                FieldSpec {
                    key: "key_id".to_owned(),
                    label: "Application key ID".to_owned(),
                    required: true,
                    secret: false,
                    placeholder: Some("005a1b2c3d4e5f0000000001".to_owned()),
                    hint: Some("Per-device key ID created without deleteFiles capability.".to_owned()),
                    default_value: None,
                },
                FieldSpec {
                    key: "app_key".to_owned(),
                    label: "Application key (secret reference)".to_owned(),
                    required: true,
                    secret: true,
                    placeholder: Some("keychain://b2-app-key".to_owned()),
                    hint: Some("Secret reference (`keychain://...` or `op://...`) to the B2 application key.".to_owned()),
                    default_value: None,
                },
            ],
            capabilities: Capabilities {
                http: vec![CapabilityRequest {
                    target: "*.backblazeb2.com".to_owned(),
                    reason: "Authorize B2 keys and upload, download, list, and hide backup files."
                        .to_owned(),
                }],
                command: Vec::new(),
                secrets: vec![CapabilityRequest {
                    target: "*".to_owned(),
                    reason: "Read the configured B2 application key secret reference.".to_owned(),
                }],
                files: Vec::new(),
                sign_in: None,
            },
        },
        wasm: B2_WASM,
        guide: B2_GUIDE,
    }
}

fn one_password_plugin() -> ShippedPlugin {
    ShippedPlugin {
        manifest: PluginManifest {
            id: "1password".to_owned(),
            name: "1Password".to_owned(),
            version: env!("CARGO_PKG_VERSION").to_owned(),
            kind: PluginKind::SecretProvider,
            summary: "Read `op://` secret references through the 1Password CLI using a service account token."
                .to_owned(),
            wasm: "1password.wasm".to_owned(),
            scheme: Some("op".to_owned()),
            prerequisites: vec![PrereqSpec {
                binary: "op".to_owned(),
                version_args: vec!["--version".to_owned()],
                reason: "1Password CLI reads secrets from your vaults.".to_owned(),
            }],
            fields: vec![
                FieldSpec {
                    key: "token".to_owned(),
                    label: "Service account token".to_owned(),
                    required: true,
                    secret: true,
                    placeholder: Some("keychain://1password-service-account".to_owned()),
                    hint: Some("Stored encrypted in your OS credential store (`keychain://`).".to_owned()),
                    default_value: None,
                },
                FieldSpec {
                    key: "vault".to_owned(),
                    label: "Default vault".to_owned(),
                    required: false,
                    secret: false,
                    placeholder: Some("sietch".to_owned()),
                    hint: Some("Suggested vault name during destination onboarding.".to_owned()),
                    default_value: None,
                },
            ],
            capabilities: Capabilities {
                http: Vec::new(),
                command: vec![CapabilityRequest {
                    target: "op".to_owned(),
                    reason: "Run the 1Password CLI (`op vault list`, `op read`) to verify vaults and read secrets."
                        .to_owned(),
                }],
                secrets: vec![CapabilityRequest {
                    target: "keychain://*".to_owned(),
                    reason: "Read the sealed 1Password service-account token from your OS credential store."
                        .to_owned(),
                }],
                files: Vec::new(),
                sign_in: None,
            },
        },
        wasm: ONE_PASSWORD_WASM,
        guide: ONE_PASSWORD_GUIDE,
    }
}

fn gdrive_plugin() -> ShippedPlugin {
    ShippedPlugin {
        manifest: PluginManifest {
            id: "gdrive".to_owned(),
            name: "Google Drive".to_owned(),
            version: env!("CARGO_PKG_VERSION").to_owned(),
            kind: PluginKind::Storage,
            summary:
                "Store encrypted backups in a Google Drive folder using your own OAuth client."
                    .to_owned(),
            wasm: "gdrive.wasm".to_owned(),
            scheme: None,
            prerequisites: Vec::new(),
            fields: vec![
                FieldSpec {
                    key: "folder".to_owned(),
                    label: "Folder name".to_owned(),
                    required: false,
                    secret: false,
                    placeholder: Some("sietch".to_owned()),
                    hint: Some("Folder created in My Drive (defaults to `sietch`).".to_owned()),
                    default_value: Some("sietch".to_owned()),
                },
                FieldSpec {
                    key: "client_id".to_owned(),
                    label: "OAuth Client ID".to_owned(),
                    required: true,
                    secret: false,
                    placeholder: Some("1234567890-abc.apps.googleusercontent.com".to_owned()),
                    hint: Some("From your Google Cloud Desktop OAuth client.".to_owned()),
                    default_value: None,
                },
                FieldSpec {
                    key: "client_secret".to_owned(),
                    label: "OAuth Client Secret".to_owned(),
                    required: true,
                    secret: true,
                    placeholder: Some("keychain://gdrive-client-secret".to_owned()),
                    hint: Some("Secret reference to your OAuth client secret.".to_owned()),
                    default_value: None,
                },
                FieldSpec {
                    key: "token".to_owned(),
                    label: "Refresh token".to_owned(),
                    required: false,
                    secret: true,
                    placeholder: Some("keychain://gdrive-token".to_owned()),
                    hint: Some("Obtained automatically by signing in with Google.".to_owned()),
                    default_value: None,
                },
            ],
            capabilities: Capabilities {
                http: vec![
                    CapabilityRequest {
                        target: "oauth2.googleapis.com".to_owned(),
                        reason: "Exchange your OAuth refresh token for short-lived access tokens."
                            .to_owned(),
                    },
                    CapabilityRequest {
                        target: "www.googleapis.com".to_owned(),
                        reason: "Upload, download, list, and remove backup files in Google Drive."
                            .to_owned(),
                    },
                ],
                command: Vec::new(),
                secrets: vec![CapabilityRequest {
                    target: "*".to_owned(),
                    reason: "Read your Google OAuth client secret and refresh token references."
                        .to_owned(),
                }],
                files: Vec::new(),
                sign_in: Some(
                    "Open a browser sign-in flow to authorize your Google Drive account."
                        .to_owned(),
                ),
            },
        },
        wasm: GDRIVE_WASM,
        guide: GDRIVE_GUIDE,
    }
}

fn ntfy_plugin() -> ShippedPlugin {
    ShippedPlugin {
        manifest: PluginManifest {
            id: "ntfy".to_owned(),
            name: "ntfy".to_owned(),
            version: env!("CARGO_PKG_VERSION").to_owned(),
            kind: PluginKind::Notifier,
            summary:
                "Send backup alerts and check warnings to an ntfy.sh or self-hosted ntfy topic."
                    .to_owned(),
            wasm: "ntfy.wasm".to_owned(),
            scheme: None,
            prerequisites: Vec::new(),
            fields: vec![
                FieldSpec {
                    key: "server".to_owned(),
                    label: "Server URL".to_owned(),
                    required: false,
                    secret: false,
                    placeholder: Some("https://ntfy.sh".to_owned()),
                    hint: Some("Defaults to https://ntfy.sh.".to_owned()),
                    default_value: Some("https://ntfy.sh".to_owned()),
                },
                FieldSpec {
                    key: "topic".to_owned(),
                    label: "Topic".to_owned(),
                    required: true,
                    secret: false,
                    placeholder: Some("my-sietch-alerts".to_owned()),
                    hint: Some("Topic name to publish notifications to.".to_owned()),
                    default_value: None,
                },
                FieldSpec {
                    key: "token".to_owned(),
                    label: "Access token (optional)".to_owned(),
                    required: false,
                    secret: true,
                    placeholder: Some("keychain://ntfy-token".to_owned()),
                    hint: Some(
                        "Optional secret reference for authenticated ntfy topics.".to_owned(),
                    ),
                    default_value: None,
                },
            ],
            capabilities: Capabilities {
                http: vec![CapabilityRequest {
                    target: "ntfy.sh".to_owned(),
                    reason: "Send alert notifications to your ntfy topic.".to_owned(),
                }],
                command: Vec::new(),
                secrets: vec![CapabilityRequest {
                    target: "*".to_owned(),
                    reason: "Read an optional ntfy access token secret reference.".to_owned(),
                }],
                files: Vec::new(),
                sign_in: None,
            },
        },
        wasm: NTFY_WASM,
        guide: NTFY_GUIDE,
    }
}
