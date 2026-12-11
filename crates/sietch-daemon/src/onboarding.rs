//! Daemon handlers for B-0003: embedded destination guides, `dest set`,
//! in-flow Google OAuth loopback sign-in, 10-minute ephemeral pending secret
//! sessions (writable auto-save + read-only exact-match verification),
//! recovery summary, and secret-aware invite inspection.

use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use sietch_config::{Invite, Loaded, Storage};
use sietch_proto::{
    DebugEntry, Failure, InviteDestinationView, InviteSecretCheck, JoinInspectView,
    PendingSecretAction, PendingSecretResult, RecoveryItem, RecoverySummaryView, RecoveryTier,
    RedactedEnv, Response, SignInAction, SignInStatusView, format_debug_markdown,
};
use sietch_repo::{DriveEndpoints, SignIn};
use sietch_secrets::{
    CommandTrace, ExposeSecret, Resolver, SecretString, scrub_secrets, store_credential,
};
use sietch_types::{DestinationId, DeviceId, PluginId, SecretRef, UnixTime};

use crate::{Paths, config, history, secrets_ops};

const GDRIVE_GUIDE: &str = include_str!("../../../docs/google-drive.md");
const LOCAL_GUIDE: &str = "# Folder destination\n\n\
Back up to any mounted local folder, external USB disk, or network share.\n\n\
1. Choose a path whose parent folder exists (for example `/run/media/me/usb/sietch` or `~/backups`).\n\
2. Pick how to store this computer's repository password (in your password manager, or derived from `device.key`).\n";

/// How long an ephemeral in-memory secret stays available for copy & exact-match verification.
const PENDING_TTL: Duration = Duration::from_secs(10 * 60);

struct PendingSecret {
    value: SecretString,
    expires_at: Instant,
}

enum OAuthState {
    Waiting,
    Ready {
        secret_id: String,
        bytes: u32,
        logs: Vec<DebugEntry>,
        markdown: String,
    },
    Failed {
        error: String,
        logs: Vec<DebugEntry>,
        markdown: String,
    },
}

struct OAuthSession {
    auth_url: String,
    created_at: Instant,
    state: OAuthState,
}

/// In-memory onboarding session state owned by the daemon (never persisted to disk).
#[derive(Default)]
pub struct OnboardingState {
    pending: Mutex<HashMap<String, PendingSecret>>,
    oauth: Mutex<HashMap<String, OAuthSession>>,
}

impl OnboardingState {
    pub fn new() -> Self {
        Self::default()
    }

    fn random_id() -> Result<String, Failure> {
        let mut bytes = [0_u8; 16];
        getrandom::fill(&mut bytes)
            .map_err(|err| Failure::new(format!("can't generate session id: {err}")))?;
        Ok(hex::encode(bytes))
    }

    fn stage_secret(&self, secret: SecretString) -> Result<(String, u32), Failure> {
        let id = Self::random_id()?;
        let bytes = u32::try_from(secret.expose_secret().len()).unwrap_or(u32::MAX);
        let mut map = self.pending.lock().unwrap_or_else(|e| e.into_inner());
        let now = Instant::now();
        map.retain(|_, item| item.expires_at > now);
        map.insert(
            id.clone(),
            PendingSecret {
                value: secret,
                expires_at: now + PENDING_TTL,
            },
        );
        Ok((id, bytes))
    }

    pub fn handle_sign_in(
        self: &Arc<Self>,
        loaded: Option<&Loaded>,
        home: &str,
        resolver: &Arc<Resolver>,
        action: SignInAction,
    ) -> Result<SignInStatusView, Failure> {
        match action {
            SignInAction::Poll { session_id } => {
                let mut map = self.oauth.lock().unwrap_or_else(|e| e.into_inner());
                let now = Instant::now();
                map.retain(|_, s| now.saturating_duration_since(s.created_at) < PENDING_TTL);
                let Some(session) = map.get(&session_id) else {
                    return Err(Failure::new(
                        "that Google sign-in session expired or does not exist; start sign-in again",
                    ));
                };
                Ok(match &session.state {
                    OAuthState::Waiting => SignInStatusView::Waiting {
                        session_id,
                        auth_url: session.auth_url.clone(),
                    },
                    OAuthState::Ready {
                        secret_id,
                        bytes,
                        logs,
                        markdown,
                    } => SignInStatusView::Ready {
                        session_id,
                        secret_id: secret_id.clone(),
                        bytes: *bytes,
                        logs: logs.clone(),
                        markdown: markdown.clone(),
                    },
                    OAuthState::Failed {
                        error,
                        logs,
                        markdown,
                    } => SignInStatusView::Failed {
                        session_id,
                        error: error.clone(),
                        logs: logs.clone(),
                        markdown: markdown.clone(),
                    },
                })
            }
            SignInAction::Start {
                destination,
                client_id,
                client_secret,
            } => {
                let (cid, csecret_ref) = if let Some(dest_id) = destination {
                    let loaded = loaded.ok_or_else(|| {
                        Failure::new("no configuration loaded; pass client_id and client_secret")
                    })?;
                    let dest = loaded.config.destination.get(&dest_id).ok_or_else(|| {
                        Failure::new(format!("there is no destination `{dest_id}`"))
                    })?;
                    match dest.storage(home).map_err(Failure::new)? {
                        Storage::Gdrive(drive) => (drive.client_id, drive.client_secret),
                        Storage::Local { .. } => {
                            return Err(Failure::new(format!(
                                "destination `{dest_id}` is not a Google Drive destination"
                            )));
                        }
                    }
                } else {
                    let cid = client_id
                        .filter(|s| !s.trim().is_empty())
                        .ok_or_else(|| Failure::new("`client_id` is required to sign in"))?;
                    let csecret_ref = client_secret.ok_or_else(|| {
                        Failure::new("`client_secret` secret reference is required to sign in")
                    })?;
                    (cid, csecret_ref)
                };

                let traced = resolver.resolve_traced(&csecret_ref);
                let mut initial_logs: Vec<DebugEntry> =
                    traced.traces.into_iter().map(convert_trace).collect();
                let resolved_secret = match traced.secret {
                    Ok(secret) => secret.to_secret_string(),
                    Err(err) => {
                        return Err(Failure::new(format!(
                            "couldn't resolve client secret `{csecret_ref}` before sign-in: {err}"
                        )));
                    }
                };

                let endpoints = DriveEndpoints::from_env();
                let token_endpoint = endpoints.token.clone();
                let sign_in = SignIn::start(endpoints, &cid).map_err(Failure::new)?;
                let auth_url = sign_in.url().to_owned();
                let session_id = Self::random_id()?;

                {
                    let mut map = self.oauth.lock().unwrap_or_else(|e| e.into_inner());
                    map.insert(
                        session_id.clone(),
                        OAuthSession {
                            auth_url: auth_url.clone(),
                            created_at: Instant::now(),
                            state: OAuthState::Waiting,
                        },
                    );
                }

                let state_ref = Arc::clone(self);
                let sid_bg = session_id.clone();
                std::thread::spawn(move || {
                    let started = Instant::now();
                    let result = sign_in.finish(&resolved_secret, Duration::from_secs(300));
                    let duration_ms =
                        u64::try_from(started.elapsed().as_millis()).unwrap_or(u64::MAX);
                    let mut map = state_ref.oauth.lock().unwrap_or_else(|e| e.into_inner());
                    let Some(session) = map.get_mut(&sid_bg) else {
                        return;
                    };
                    match result {
                        Ok(refresh_token) => {
                            let bytes = u32::try_from(refresh_token.expose_secret().len())
                                .unwrap_or(u32::MAX);
                            initial_logs.push(DebugEntry {
                                action: "Google OAuth token exchange".to_owned(),
                                program: "POST".to_owned(),
                                args: vec![token_endpoint],
                                env: vec![RedactedEnv {
                                    name: "client_secret".to_owned(),
                                    redacted: format!(
                                        "[redacted, {} bytes]",
                                        resolved_secret.expose_secret().len()
                                    ),
                                }],
                                exit_code: Some(200),
                                duration_ms,
                                stderr: String::new(),
                                detail: Some(format!(
                                    "Received refresh token ({bytes} bytes, held in memory for 10m)"
                                )),
                            });
                            let summary = format!(
                                "Signed in to Google Drive; refresh token received ({bytes} bytes)."
                            );
                            let markdown = format_debug_markdown(
                                "Google Drive sign-in",
                                &summary,
                                &initial_logs,
                            );
                            match state_ref.stage_secret(refresh_token) {
                                Ok((secret_id, bytes)) => {
                                    session.state = OAuthState::Ready {
                                        secret_id,
                                        bytes,
                                        logs: initial_logs,
                                        markdown,
                                    };
                                }
                                Err(err) => {
                                    session.state = OAuthState::Failed {
                                        error: err.one_line(),
                                        logs: initial_logs,
                                        markdown,
                                    };
                                }
                            }
                        }
                        Err(err) => {
                            let clean = scrub_secrets(&err, &[resolved_secret.expose_secret()]);
                            initial_logs.push(DebugEntry {
                                action: "Google OAuth token exchange".to_owned(),
                                program: "POST".to_owned(),
                                args: vec![token_endpoint],
                                env: vec![RedactedEnv {
                                    name: "client_secret".to_owned(),
                                    redacted: format!(
                                        "[redacted, {} bytes]",
                                        resolved_secret.expose_secret().len()
                                    ),
                                }],
                                exit_code: None,
                                duration_ms,
                                stderr: clean.clone(),
                                detail: None,
                            });
                            let markdown = format_debug_markdown(
                                "Google Drive sign-in failed",
                                &clean,
                                &initial_logs,
                            );
                            session.state = OAuthState::Failed {
                                error: clean,
                                logs: initial_logs,
                                markdown,
                            };
                        }
                    }
                });

                Ok(SignInStatusView::Started {
                    session_id,
                    auth_url,
                })
            }
        }
    }

    pub fn handle_pending(
        &self,
        paths: &Paths,
        resolver: &Resolver,
        action: PendingSecretAction,
    ) -> Result<PendingSecretResult, Failure> {
        match action {
            PendingSecretAction::Generate { label: _ } => {
                let password = generate_strong_password()?;
                let (secret_id, bytes) = self.stage_secret(password)?;
                Ok(PendingSecretResult::Staged { secret_id, bytes })
            }
            PendingSecretAction::Stage { label: _, value } => {
                if value.is_empty() {
                    return Err(Failure::new("secret value cannot be empty"));
                }
                let (secret_id, bytes) = self.stage_secret(SecretString::from(value))?;
                Ok(PendingSecretResult::Staged { secret_id, bytes })
            }
            PendingSecretAction::Save { secret_id, name } => {
                let pending = self.take_secret(&secret_id)?;
                let bytes = u32::try_from(pending.expose_secret().len()).unwrap_or(u32::MAX);
                let dir = secrets_ops::credentials_dir(paths);
                match store_credential(&dir, &name, &pending, resolver.env(), resolver.timeout()) {
                    Ok(trace) => {
                        resolver.forget();
                        let reference = SecretRef::new(format!("keychain://{name}"))
                            .map_err(|err| Failure::new(err.to_string()))?;
                        let logs = vec![convert_trace(trace)];
                        let summary =
                            format!("Saved `{reference}` ({bytes} bytes) and wiped from memory.");
                        let markdown = format_debug_markdown("Save secret", &summary, &logs);
                        Ok(PendingSecretResult::Saved {
                            reference,
                            bytes,
                            logs,
                            markdown,
                        })
                    }
                    Err(err) => {
                        // Put it back so the user can still copy/save elsewhere if sealing failed.
                        let mut map = self.pending.lock().unwrap_or_else(|e| e.into_inner());
                        map.insert(
                            secret_id,
                            PendingSecret {
                                value: pending,
                                expires_at: Instant::now() + PENDING_TTL,
                            },
                        );
                        Err(Failure::new(err.0))
                    }
                }
            }
            PendingSecretAction::Reveal { secret_id } => {
                let secret = self.peek_secret(&secret_id)?;
                let value = secret.expose_secret().to_owned();
                let bytes = u32::try_from(value.len()).unwrap_or(u32::MAX);
                Ok(PendingSecretResult::Revealed {
                    secret_id,
                    value,
                    bytes,
                })
            }
            PendingSecretAction::Verify {
                secret_id,
                reference,
            } => {
                let expected = self.peek_secret(&secret_id)?;
                let expected_bytes =
                    u32::try_from(expected.expose_secret().len()).unwrap_or(u32::MAX);
                let traced = resolver.resolve_traced(&reference);
                let mut logs: Vec<DebugEntry> =
                    traced.traces.into_iter().map(convert_trace).collect();
                for entry in &mut logs {
                    entry.stderr = scrub_secrets(&entry.stderr, &[expected.expose_secret()]);
                }
                match traced.secret {
                    Ok(resolved) => {
                        let resolved_bytes = u32::try_from(resolved.len()).unwrap_or(u32::MAX);
                        let matched = constant_time_eq(
                            resolved.expose_secret().as_bytes(),
                            expected.expose_secret().as_bytes(),
                        );
                        if matched {
                            let _ = self.take_secret(&secret_id);
                            let summary = format!(
                                "Exact match verified for `{reference}` ({resolved_bytes} bytes); in-memory copy cleared."
                            );
                            let markdown =
                                format_debug_markdown("Verify secret exact match", &summary, &logs);
                            Ok(PendingSecretResult::Verified {
                                matched: true,
                                reference,
                                resolved_bytes: Some(resolved_bytes),
                                expected_bytes,
                                error: None,
                                logs,
                                markdown,
                            })
                        } else {
                            let msg = format!(
                                "Value at `{reference}` does not match (resolved {resolved_bytes} bytes, expected {expected_bytes} bytes). Check that you copied the full value."
                            );
                            let markdown =
                                format_debug_markdown("Verify secret exact match", &msg, &logs);
                            Ok(PendingSecretResult::Verified {
                                matched: false,
                                reference,
                                resolved_bytes: Some(resolved_bytes),
                                expected_bytes,
                                error: Some(msg),
                                logs,
                                markdown,
                            })
                        }
                    }
                    Err(err) => {
                        let msg = scrub_secrets(&err.to_string(), &[expected.expose_secret()]);
                        let markdown =
                            format_debug_markdown("Verify secret exact match", &msg, &logs);
                        Ok(PendingSecretResult::Verified {
                            matched: false,
                            reference,
                            resolved_bytes: None,
                            expected_bytes,
                            error: Some(msg),
                            logs,
                            markdown,
                        })
                    }
                }
            }
        }
    }

    fn peek_secret(&self, secret_id: &str) -> Result<SecretString, Failure> {
        let mut map = self.pending.lock().unwrap_or_else(|e| e.into_inner());
        let now = Instant::now();
        map.retain(|_, item| item.expires_at > now);
        map.get(secret_id)
            .map(|item| SecretString::from(item.value.expose_secret().to_owned()))
            .ok_or_else(|| {
                Failure::new(
                    "this temporary secret expired (10 minute limit) or was already cleared; generate or sign in again",
                )
            })
    }

    fn take_secret(&self, secret_id: &str) -> Result<SecretString, Failure> {
        let mut map = self.pending.lock().unwrap_or_else(|e| e.into_inner());
        let now = Instant::now();
        map.retain(|_, item| item.expires_at > now);
        map.remove(secret_id)
            .map(|item| item.value)
            .ok_or_else(|| {
                Failure::new(
                    "this temporary secret expired (10 minute limit) or was already cleared; generate or sign in again",
                )
            })
    }
}

pub fn dest_guide(plugin: &PluginId) -> Result<Response, Failure> {
    let markdown = match plugin.as_str() {
        "gdrive" => GDRIVE_GUIDE.to_owned(),
        "local" => LOCAL_GUIDE.to_owned(),
        other => {
            return Err(Failure::new(format!(
                "no setup guide is available for plugin `{other}` (available: gdrive, local)"
            )));
        }
    };
    Ok(Response::DestGuide {
        plugin: plugin.clone(),
        markdown,
    })
}

pub fn dest_set(
    paths: &Paths,
    now: UnixTime,
    destination: &DestinationId,
    settings: &BTreeMap<String, String>,
    password: Option<&SecretRef>,
    clear_password: bool,
) -> Result<Response, Failure> {
    let files = config::read_sources(&paths.config_dir, &paths.home)?;
    let Some((path, text)) = files
        .iter()
        .find(|(_, text)| sietch_config::defines_destination(text, destination.as_str()))
    else {
        return Err(Failure::new(format!(
            "there is no destination `{destination}` in the config"
        )));
    };
    let updated = sietch_config::update_destination(
        text,
        destination.as_str(),
        settings,
        password,
        clear_password,
    )
    .map_err(|err| Failure::new(err.to_string()))?;
    config::load(
        &paths.config_dir,
        &paths.home,
        &files,
        Some((path, &updated)),
    )?;
    let file = config::name(&paths.config_dir, path, &paths.home);
    history::save(
        &paths.config_dir,
        &paths.home,
        vec![(file.clone(), Some(updated))],
        format!("Updated destination `{destination}`"),
        now,
    )?;
    Ok(Response::ConfigChanged { file })
}

pub fn recovery_summary(
    device: &DeviceId,
    home: &str,
    loaded: Option<&Loaded>,
) -> RecoverySummaryView {
    let mut items = Vec::new();
    let Some(loaded) = loaded else {
        return RecoverySummaryView {
            device: device.clone(),
            items,
        };
    };

    for (dest_id, dest) in &loaded.config.destination {
        match &dest.password {
            None => {
                items.push(RecoveryItem {
                    label: format!("{dest_id} repository password"),
                    provider: "This computer (device.key)".to_owned(),
                    reference: "derived from device.key".to_owned(),
                    tier: RecoveryTier::LocalOnly,
                    destination: Some(dest_id.clone()),
                    derived_from_device_key: true,
                    note: "Stored only on this computer. Save a copy of this password in a password manager so you can restore backups if this computer is lost.".to_owned(),
                });
            }
            Some(pw) => {
                let (tier, provider, note) = classify_recovery_ref(pw, loaded);
                items.push(RecoveryItem {
                    label: format!("{dest_id} repository password"),
                    provider,
                    reference: pw.to_string(),
                    tier,
                    destination: Some(dest_id.clone()),
                    derived_from_device_key: false,
                    note,
                });
            }
        }

        if let Ok(Storage::Gdrive(drive)) = dest.storage(home) {
            let (tier, provider, note) = classify_recovery_ref(&drive.client_secret, loaded);
            items.push(RecoveryItem {
                label: format!("{dest_id} Google OAuth client secret"),
                provider,
                reference: drive.client_secret.to_string(),
                tier,
                destination: Some(dest_id.clone()),
                derived_from_device_key: false,
                note: format!("Client ID: `{}`. {note}", drive.client_id),
            });
            if let Some(token) = &drive.token {
                items.push(RecoveryItem {
                    label: format!("{dest_id} Google Drive sign-in token"),
                    provider: provider_label_for_scheme(token.scheme(), loaded),
                    reference: token.to_string(),
                    tier: RecoveryTier::Replaceable,
                    destination: Some(dest_id.clone()),
                    derived_from_device_key: false,
                    note: "Machine-local sign-in; if this computer is replaced, simply sign in to Google Drive again.".to_owned(),
                });
            }
        }
    }

    for (name, provider) in &loaded.config.secret_provider {
        if let Some(token) = &provider.token {
            items.push(RecoveryItem {
                label: format!("{name} service account token"),
                provider: provider_label_for_scheme(token.scheme(), loaded),
                reference: token.to_string(),
                tier: RecoveryTier::Replaceable,
                destination: None,
                derived_from_device_key: false,
                note: "Machine-local password-manager login; create a new service account token if this computer is replaced.".to_owned(),
            });
        }
    }

    RecoverySummaryView {
        device: device.clone(),
        items,
    }
}

pub fn join_inspect(
    home: &str,
    loaded: Option<&Loaded>,
    resolver: &Resolver,
    invite_text: &str,
) -> Result<JoinInspectView, Failure> {
    let invite = Invite::parse(invite_text)
        .map_err(|problem| Failure::new(format!("that isn't a sietch invite: {problem}")))?;

    let mut destinations = Vec::new();
    let mut checks = Vec::new();
    let mut missing_set = BTreeSet::new();

    for (dest_id, dest) in &invite.destination {
        let storage = dest.storage(home).ok();
        let needs_sign_in = matches!(&storage, Some(Storage::Gdrive(d)) if d.token.is_none());
        destinations.push(InviteDestinationView {
            name: dest_id.clone(),
            plugin: dest.plugin.clone(),
            needs_sign_in,
        });

        let mut refs: Vec<(&str, &SecretRef)> = Vec::new();
        if let Some(pw) = &dest.password {
            refs.push(("password", pw));
        }
        if let Some(Storage::Gdrive(drive)) = &storage {
            refs.push(("client_secret", &drive.client_secret));
            if let Some(token) = &drive.token {
                refs.push(("token", token));
            }
        }

        for (field, secret_ref) in refs {
            let scheme = secret_ref.scheme().to_owned();
            let provider_configured = scheme_is_configured(&scheme, loaded, resolver);
            let (resolvable, resolved_bytes, error) = if !provider_configured {
                missing_set.insert(scheme.clone());
                (
                    false,
                    None,
                    Some(format!(
                        "secret provider for `{scheme}://` is not configured on this computer yet"
                    )),
                )
            } else {
                match resolver.resolve(secret_ref) {
                    Ok(secret) => (
                        true,
                        Some(u32::try_from(secret.len()).unwrap_or(u32::MAX)),
                        None,
                    ),
                    Err(err) => (false, None, Some(err.to_string())),
                }
            };
            checks.push(InviteSecretCheck {
                destination: dest_id.clone(),
                field: field.to_owned(),
                reference: secret_ref.clone(),
                scheme,
                provider_configured,
                resolvable,
                resolved_bytes,
                error,
            });
        }
    }

    Ok(JoinInspectView {
        device: invite.device,
        from: invite.from,
        destinations,
        missing_providers: missing_set.into_iter().collect(),
        checks,
    })
}

fn scheme_is_configured(scheme: &str, loaded: Option<&Loaded>, resolver: &Resolver) -> bool {
    match scheme {
        "keychain" | "env" | "file" | "systemd-creds" => true,
        "op" => {
            loaded.is_some_and(|l| {
                l.config
                    .secret_provider
                    .values()
                    .any(|p| p.effective_scheme() == "op" && p.token.is_some())
            }) || resolver.env().var("OP_SERVICE_ACCOUNT_TOKEN").is_some()
        }
        other => loaded.is_some_and(|l| {
            l.config
                .secret_provider
                .values()
                .any(|p| p.effective_scheme() == other)
        }),
    }
}

fn classify_recovery_ref(reference: &SecretRef, loaded: &Loaded) -> (RecoveryTier, String, String) {
    let scheme = reference.scheme();
    let provider = provider_label_for_scheme(scheme, loaded);
    match scheme {
        "keychain" | "file" | "env" | "systemd-creds" => (
            RecoveryTier::LocalOnly,
            provider,
            "Kept only on this computer. Copy it to an off-machine password manager so you can still recover backups if this computer is lost.".to_owned(),
        ),
        _ => (
            RecoveryTier::OffMachine,
            provider,
            "Kept off this computer in your password manager.".to_owned(),
        ),
    }
}

fn provider_label_for_scheme(scheme: &str, loaded: &Loaded) -> String {
    if scheme == "keychain" {
        return "This computer's credential store".to_owned();
    }
    if let Some((name, _)) = loaded
        .config
        .secret_provider
        .iter()
        .find(|(_, p)| p.effective_scheme() == scheme)
    {
        return name.clone();
    }
    match scheme {
        "op" => "1Password".to_owned(),
        "env" => "Environment variable".to_owned(),
        "file" => "Local file".to_owned(),
        "systemd-creds" => "systemd-creds".to_owned(),
        other => other.to_owned(),
    }
}

fn generate_strong_password() -> Result<SecretString, Failure> {
    const ALPHABET: &[u8] = b"ABCDEFGHJKLMNPQRSTUVWXYZabcdefghijkmnopqrstuvwxyz23456789-_";
    let mut raw = [0_u8; 32];
    getrandom::fill(&mut raw)
        .map_err(|err| Failure::new(format!("couldn't generate password: {err}")))?;
    let mut out = String::with_capacity(32);
    for byte in raw {
        out.push(ALPHABET[usize::from(byte) % ALPHABET.len()] as char);
    }
    Ok(SecretString::from(out))
}

fn constant_time_eq(a: &[u8], b: &[u8]) -> bool {
    if a.len() != b.len() {
        return false;
    }
    a.iter()
        .zip(b.iter())
        .fold(0_u8, |diff, (x, y)| diff | (x ^ y))
        == 0
}

fn convert_trace(trace: CommandTrace) -> DebugEntry {
    DebugEntry {
        action: trace.action,
        program: trace.program,
        args: trace.args,
        env: trace
            .env
            .into_iter()
            .map(|e| RedactedEnv {
                name: e.name,
                redacted: e.redacted,
            })
            .collect(),
        exit_code: trace.exit_code,
        duration_ms: trace.duration_ms,
        stderr: trace.stderr,
        detail: trace.detail,
    }
}
