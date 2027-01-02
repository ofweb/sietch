//! Daemon handlers for B-0003: embedded destination guides, `dest set`,
//! in-flow Google OAuth loopback sign-in, 10-minute ephemeral pending secret
//! sessions (writable auto-save + read-only exact-match verification),
//! recovery summary, and secret-aware invite inspection.

use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use sietch_config::{Invite, Loaded, PasswordEdit, Storage};
use sietch_proto::{
    DebugEntry, Failure, InviteDestinationView, InviteSecretCheck, JoinInspectView, PasswordChange,
    PendingSecretAction, PendingSecretResult, RecoveryItem, RecoverySource, RecoverySummaryView,
    RecoveryTier, RedactedEnv, Response, SignInAction, SignInStatusView, WireSecret,
    format_debug_markdown,
};
use sietch_repo::{DriveEndpoints, SignIn};
use sietch_secrets::{
    ExposeSecret, Resolver, SecretString, list_credentials, scrub_secrets, store_credential,
};
use sietch_types::{DestinationId, DeviceId, PluginId, SecretRef, UnixTime};

use crate::{Paths, config, history, plugins_ops, secrets_ops};

/// How long an ephemeral in-memory secret stays available for copy & exact-match verification.
const PENDING_TTL: Duration = Duration::from_secs(10 * 60);

/// Maximum concurrent waiting Google OAuth loopback sign-in listeners.
const MAX_WAITING_OAUTH_SESSIONS: usize = 4;

struct PendingSecret {
    label: String,
    value: SecretString,
    revealed: bool,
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
    destination: Option<DestinationId>,
    auth_url: String,
    created_at: Instant,
    cancelled: Arc<AtomicBool>,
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

    fn stage_secret(&self, label: String, secret: SecretString) -> Result<(String, u32), Failure> {
        let id = Self::random_id()?;
        let bytes = u32::try_from(secret.expose_secret().len()).unwrap_or(u32::MAX);
        let mut map = self.pending.lock().unwrap_or_else(|e| e.into_inner());
        let now = Instant::now();
        map.retain(|_, item| item.expires_at > now);
        map.insert(
            id.clone(),
            PendingSecret {
                label,
                value: secret,
                revealed: false,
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
                let (cid, csecret_ref) = if let Some(dest_id) = destination.as_ref() {
                    let loaded = loaded.ok_or_else(|| {
                        Failure::new("no configuration loaded; pass client_id and client_secret")
                    })?;
                    let dest = loaded.config.destination.get(dest_id).ok_or_else(|| {
                        Failure::new(format!("there is no destination `{dest_id}`"))
                    })?;
                    match dest.storage(home).map_err(Failure::new)? {
                        Storage::Gdrive(drive) => (drive.client_id, drive.client_secret),
                        Storage::Local { .. } | Storage::B2(_) | Storage::Plugin(_) => {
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
                let mut initial_logs: Vec<DebugEntry> = traced
                    .traces
                    .into_iter()
                    .map(secrets_ops::convert_trace)
                    .collect();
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
                let cancelled = Arc::new(AtomicBool::new(false));
                let secret_label = destination
                    .as_ref()
                    .map_or_else(|| "gdrive-token".to_owned(), |d| format!("{d}-token"));

                {
                    let mut map = self.oauth.lock().unwrap_or_else(|e| e.into_inner());
                    let now = Instant::now();
                    map.retain(|_, s| {
                        let keep = now.saturating_duration_since(s.created_at) < PENDING_TTL;
                        if !keep {
                            s.cancelled.store(true, Ordering::Relaxed);
                        }
                        keep
                    });
                    // Cancel any prior waiting session for the same destination.
                    if let Some(dest_id) = destination.as_ref() {
                        for existing in map.values_mut() {
                            if matches!(existing.state, OAuthState::Waiting)
                                && existing.destination.as_ref() == Some(dest_id)
                            {
                                existing.cancelled.store(true, Ordering::Relaxed);
                                existing.state = OAuthState::Failed {
                                    error: "superseded by a newer sign-in attempt".to_owned(),
                                    logs: Vec::new(),
                                    markdown: String::new(),
                                };
                            }
                        }
                    }
                    // Enforce an upper bound on concurrent waiting loopback listeners.
                    let mut waiting: Vec<(String, Instant)> = map
                        .iter()
                        .filter(|(_, s)| matches!(s.state, OAuthState::Waiting))
                        .map(|(k, s)| (k.clone(), s.created_at))
                        .collect();
                    if waiting.len() >= MAX_WAITING_OAUTH_SESSIONS {
                        waiting.sort_by_key(|(_, created)| *created);
                        let to_cancel = waiting.len() + 1 - MAX_WAITING_OAUTH_SESSIONS;
                        for (old_id, _) in waiting.into_iter().take(to_cancel) {
                            if let Some(old) = map.get_mut(&old_id) {
                                old.cancelled.store(true, Ordering::Relaxed);
                                old.state = OAuthState::Failed {
                                    error:
                                        "cancelled because too many sign-in sessions were active"
                                            .to_owned(),
                                    logs: Vec::new(),
                                    markdown: String::new(),
                                };
                            }
                        }
                    }
                    map.insert(
                        session_id.clone(),
                        OAuthSession {
                            destination,
                            auth_url: auth_url.clone(),
                            created_at: now,
                            cancelled: Arc::clone(&cancelled),
                            state: OAuthState::Waiting,
                        },
                    );
                }

                let state_ref = Arc::clone(self);
                let sid_bg = session_id.clone();
                std::thread::spawn(move || {
                    let started = Instant::now();
                    let result = sign_in.finish_cancellable(
                        &resolved_secret,
                        Duration::from_secs(300),
                        &cancelled,
                    );
                    let duration_ms =
                        u64::try_from(started.elapsed().as_millis()).unwrap_or(u64::MAX);
                    let mut map = state_ref.oauth.lock().unwrap_or_else(|e| e.into_inner());
                    let Some(session) = map.get_mut(&sid_bg) else {
                        return;
                    };
                    if cancelled.load(Ordering::Relaxed) {
                        return;
                    }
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
                            match state_ref.stage_secret(secret_label, refresh_token) {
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
            PendingSecretAction::Generate { label } => {
                let password = generate_strong_password()?;
                let (secret_id, bytes) = self.stage_secret(label, password)?;
                Ok(PendingSecretResult::Staged { secret_id, bytes })
            }
            PendingSecretAction::Stage { label, value } => {
                if value.is_empty() {
                    return Err(Failure::new("secret value cannot be empty"));
                }
                let (secret_id, bytes) =
                    self.stage_secret(label, SecretString::from(value.into_inner()))?;
                Ok(PendingSecretResult::Staged { secret_id, bytes })
            }
            PendingSecretAction::Save { secret_id, name } => {
                let pending = self.take_pending(&secret_id)?;
                let bytes = u32::try_from(pending.value.expose_secret().len()).unwrap_or(u32::MAX);
                let dir = secrets_ops::credentials_dir(paths);
                match store_credential(
                    &dir,
                    &name,
                    &pending.value,
                    resolver.env(),
                    resolver.timeout(),
                ) {
                    Ok(trace) => {
                        resolver.forget();
                        let reference = SecretRef::new(format!("keychain://{name}"))
                            .map_err(|err| Failure::new(err.to_string()))?;
                        let logs = vec![secrets_ops::convert_trace(trace)];
                        let label_note = if pending.label.is_empty() {
                            String::new()
                        } else {
                            format!(" ({})", pending.label)
                        };
                        let summary = format!(
                            "Saved `{reference}`{label_note} ({bytes} bytes) and wiped from memory."
                        );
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
                        map.insert(secret_id, pending);
                        Err(Failure::new(err.message))
                    }
                }
            }
            PendingSecretAction::Reveal { secret_id } => {
                let value = self.reveal_once(&secret_id)?;
                let bytes = u32::try_from(value.expose().len()).unwrap_or(u32::MAX);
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
                let (label, expected) = self.peek_secret(&secret_id)?;
                let expected_bytes =
                    u32::try_from(expected.expose_secret().len()).unwrap_or(u32::MAX);
                let traced = resolver.resolve_traced(&reference);
                let mut logs: Vec<DebugEntry> = traced
                    .traces
                    .into_iter()
                    .map(secrets_ops::convert_trace)
                    .collect();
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
                            let _ = self.take_pending(&secret_id);
                            let label_note = if label.is_empty() {
                                String::new()
                            } else {
                                format!(" ({label})")
                            };
                            let summary = format!(
                                "Exact match verified for `{reference}`{label_note} ({resolved_bytes} bytes); in-memory copy cleared."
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

    fn reveal_once(&self, secret_id: &str) -> Result<WireSecret, Failure> {
        let mut map = self.pending.lock().unwrap_or_else(|e| e.into_inner());
        let now = Instant::now();
        map.retain(|_, item| item.expires_at > now);
        let Some(item) = map.get_mut(secret_id) else {
            return Err(Failure::new(
                "this temporary secret expired (10 minute limit) or was already cleared; generate or sign in again",
            ));
        };
        if item.revealed {
            return Err(Failure::new(
                "this temporary secret was already revealed once; verify it or generate a new one",
            ));
        }
        item.revealed = true;
        Ok(WireSecret::new(item.value.expose_secret().to_owned()))
    }

    fn peek_secret(&self, secret_id: &str) -> Result<(String, SecretString), Failure> {
        let mut map = self.pending.lock().unwrap_or_else(|e| e.into_inner());
        let now = Instant::now();
        map.retain(|_, item| item.expires_at > now);
        map.get(secret_id)
            .map(|item| {
                (
                    item.label.clone(),
                    SecretString::from(item.value.expose_secret().to_owned()),
                )
            })
            .ok_or_else(|| {
                Failure::new(
                    "this temporary secret expired (10 minute limit) or was already cleared; generate or sign in again",
                )
            })
    }

    fn take_pending(&self, secret_id: &str) -> Result<PendingSecret, Failure> {
        let mut map = self.pending.lock().unwrap_or_else(|e| e.into_inner());
        let now = Instant::now();
        map.retain(|_, item| item.expires_at > now);
        map.remove(secret_id).ok_or_else(|| {
            Failure::new(
                "this temporary secret expired (10 minute limit) or was already cleared; generate or sign in again",
            )
        })
    }
}

pub fn dest_guide(paths: &Paths, plugin: &PluginId) -> Result<Response, Failure> {
    let view = plugins_ops::guide(paths, plugin)?;
    Ok(Response::DestGuide {
        plugin: view.plugin,
        markdown: view.markdown,
    })
}

pub fn dest_set(
    paths: &Paths,
    now: UnixTime,
    destination: &DestinationId,
    settings: &BTreeMap<String, String>,
    password: &PasswordChange,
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
    let password_edit = match password {
        PasswordChange::Keep => PasswordEdit::Keep,
        PasswordChange::Set(reference) => PasswordEdit::Set(reference),
        PasswordChange::Clear => PasswordEdit::Clear,
    };
    let updated =
        sietch_config::update_destination(text, destination.as_str(), settings, password_edit)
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
    paths: &Paths,
    loaded: Option<&Loaded>,
) -> RecoverySummaryView {
    let mut items = Vec::new();
    let mut seen_keychain = BTreeSet::new();
    let record_keychain = |reference: &SecretRef, seen: &mut BTreeSet<String>| {
        if let Some(name) = reference.as_str().strip_prefix("keychain://") {
            seen.insert(name.to_owned());
        }
    };

    if let Some(loaded) = loaded {
        for (dest_id, dest) in &loaded.config.destination {
            match &dest.password {
                None => {
                    items.push(RecoveryItem {
                        label: format!("{dest_id} repository password"),
                        provider: "This computer (device.key)".to_owned(),
                        source: RecoverySource::DeviceKey,
                        tier: RecoveryTier::LocalOnly,
                        destination: Some(dest_id.clone()),
                        note: "Stored only on this computer. Save a copy of this password in a password manager so you can restore backups if this computer is lost.".to_owned(),
                    });
                }
                Some(pw) => {
                    record_keychain(pw, &mut seen_keychain);
                    let (tier, provider, note) = classify_recovery_ref(pw, loaded);
                    items.push(RecoveryItem {
                        label: format!("{dest_id} repository password"),
                        provider,
                        source: RecoverySource::Reference(pw.clone()),
                        tier,
                        destination: Some(dest_id.clone()),
                        note,
                    });
                }
            }

            if let Ok(storage) = dest.storage(&paths.home) {
                match storage {
                    Storage::Gdrive(drive) => {
                        record_keychain(&drive.client_secret, &mut seen_keychain);
                        let (tier, provider, note) =
                            classify_recovery_ref(&drive.client_secret, loaded);
                        items.push(RecoveryItem {
                            label: format!("{dest_id} Google OAuth client secret"),
                            provider,
                            source: RecoverySource::Reference(drive.client_secret.clone()),
                            tier,
                            destination: Some(dest_id.clone()),
                            note: format!("Client ID: `{}`. {note}", drive.client_id),
                        });
                        if let Some(token) = &drive.token {
                            record_keychain(token, &mut seen_keychain);
                            items.push(RecoveryItem {
                                label: format!("{dest_id} Google Drive sign-in token"),
                                provider: provider_label_for_scheme(token.scheme(), loaded),
                                source: RecoverySource::Reference(token.clone()),
                                tier: RecoveryTier::Replaceable,
                                destination: Some(dest_id.clone()),
                                note: "Machine-local sign-in; if this computer is replaced, simply sign in to Google Drive again.".to_owned(),
                            });
                        }
                    }
                    Storage::B2(b2) => {
                        record_keychain(&b2.app_key, &mut seen_keychain);
                        items.push(RecoveryItem {
                            label: format!("{dest_id} Backblaze B2 application key"),
                            provider: provider_label_for_scheme(b2.app_key.scheme(), loaded),
                            source: RecoverySource::Reference(b2.app_key.clone()),
                            tier: RecoveryTier::Replaceable,
                            destination: Some(dest_id.clone()),
                            note: format!(
                                "Per-device key `{}` for bucket `{}`; create a new per-device add-only key if this computer is replaced.",
                                b2.key_id, b2.bucket
                            ),
                        });
                    }
                    Storage::Plugin(ps) => {
                        if let Ok(secret_fields) = crate::plugins_ops::plugin_secret_refs(
                            &paths.data_dir,
                            &ps.plugin,
                            &ps.settings,
                        ) {
                            for (field_key, sref) in secret_fields {
                                record_keychain(&sref, &mut seen_keychain);
                                let (tier, provider, note) = classify_recovery_ref(&sref, loaded);
                                items.push(RecoveryItem {
                                    label: format!("{dest_id} ({}) {field_key}", ps.plugin),
                                    provider,
                                    source: RecoverySource::Reference(sref),
                                    tier,
                                    destination: Some(dest_id.clone()),
                                    note,
                                });
                            }
                        }
                    }
                    Storage::Local { .. } => {}
                }
            }
        }

        for (name, provider) in &loaded.config.secret_provider {
            if let Some(token) = &provider.token {
                record_keychain(token, &mut seen_keychain);
                items.push(RecoveryItem {
                    label: format!("{name} service account token"),
                    provider: provider_label_for_scheme(token.scheme(), loaded),
                    source: RecoverySource::Reference(token.clone()),
                    tier: RecoveryTier::Replaceable,
                    destination: None,
                    note: "Machine-local password-manager login; create a new service account token if this computer is replaced.".to_owned(),
                });
            }
        }
    }

    // Also report any host-bound sealed credentials in this computer's
    // credential store that are not already covered above.
    for name in list_credentials(&secrets_ops::credentials_dir(paths)) {
        if seen_keychain.contains(&name) {
            continue;
        }
        if let Ok(reference) = SecretRef::new(format!("keychain://{name}")) {
            items.push(RecoveryItem {
                label: format!("Sealed credential `{name}`"),
                provider: "This computer's credential store".to_owned(),
                source: RecoverySource::Reference(reference),
                tier: RecoveryTier::LocalOnly,
                destination: None,
                note: "Sealed to this computer's TPM2/host key and unreadable on another machine. Keep a copy off-machine if needed for recovery.".to_owned(),
            });
        }
    }

    RecoverySummaryView {
        device: device.clone(),
        items,
    }
}

pub fn join_inspect(
    paths: &Paths,
    loaded: Option<&Loaded>,
    resolver: &Resolver,
    invite_text: &str,
) -> Result<JoinInspectView, Failure> {
    let invite = Invite::parse(invite_text)
        .map_err(|problem| Failure::new(format!("that isn't a sietch invite: {problem}")))?;

    let mut destinations = Vec::new();
    let mut checks = Vec::new();
    let mut missing_set = BTreeSet::new();
    let mut checked = HashMap::new();

    for (dest_id, dest) in &invite.destination {
        let storage =
            Some(dest.storage(&paths.home).map_err(|why| {
                Failure::new(format!("Cannot inspect destination {dest_id}: {why}"))
            })?);
        let needs_sign_in = matches!(&storage, Some(Storage::Gdrive(d)) if d.token.is_none());
        destinations.push(InviteDestinationView {
            name: dest_id.clone(),
            plugin: dest.plugin.clone(),
            needs_sign_in,
        });

        let mut refs: Vec<(String, SecretRef)> = Vec::new();
        if let Some(pw) = &dest.password {
            refs.push(("password".to_owned(), pw.clone()));
        }
        match &storage {
            Some(Storage::Gdrive(drive)) => {
                refs.push(("client_secret".to_owned(), drive.client_secret.clone()));
                if let Some(token) = &drive.token {
                    refs.push(("token".to_owned(), token.clone()));
                }
            }
            Some(Storage::B2(b2)) => {
                refs.push(("app_key".to_owned(), b2.app_key.clone()));
            }
            Some(Storage::Plugin(ps)) => {
                let secret_fields = crate::plugins_ops::plugin_secret_refs(
                    &paths.data_dir,
                    &ps.plugin,
                    &ps.settings,
                )?;
                refs.extend(secret_fields);
            }
            _ => {}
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
                // Re-check the actual provider on retry, once per distinct
                // reference. A prior successful lookup can outlive approval.
                let result = checked.entry(secret_ref.clone()).or_insert_with(|| {
                    resolver
                        .resolve_traced(&secret_ref)
                        .secret
                        .map(|s| s.len())
                        .map_err(|e| e.to_string())
                });
                match result {
                    Ok(bytes) => (true, Some(u32::try_from(*bytes).unwrap_or(u32::MAX)), None),
                    Err(err) => (false, None, Some(err.to_string())),
                }
            };
            checks.push(InviteSecretCheck {
                destination: dest_id.clone(),
                field,
                reference: secret_ref,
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
                    .any(|p| p.effective_scheme() == "op")
            }) || resolver
                .env()
                .var("OP_SERVICE_ACCOUNT_TOKEN")
                .is_some_and(|s| !s.is_empty())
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
    const LEN: usize = 32;
    // Rejection threshold: largest multiple of ALPHABET.len() (59) <= 256 is 236,
    // avoiding modulo bias across the alphabet.
    let limit = u8::try_from((256 / ALPHABET.len()) * ALPHABET.len()).expect("fits in u8");
    let mut out = String::with_capacity(LEN);
    let mut buf = [0_u8; 48];
    while out.len() < LEN {
        getrandom::fill(&mut buf)
            .map_err(|err| Failure::new(format!("couldn't generate password: {err}")))?;
        for &byte in &buf {
            if byte < limit {
                out.push(ALPHABET[usize::from(byte) % ALPHABET.len()] as char);
                if out.len() == LEN {
                    break;
                }
            }
        }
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn pending_secret_reveal_is_strictly_one_time_and_verify_still_works() {
        let state = OnboardingState::new();
        let temp = tempfile::tempdir().unwrap();
        let paths = Paths {
            config_dir: temp.path().join("config"),
            data_dir: temp.path().join("data"),
            socket: temp.path().join("sietch.sock"),
            home: temp.path().to_string_lossy().into_owned(),
            setup: crate::PathSetup::Default,
        };
        let env = sietch_secrets::Env::default();
        let resolver = Resolver::new(env);

        let staged = state
            .handle_pending(
                &paths,
                &resolver,
                PendingSecretAction::Generate {
                    label: "usb-password".to_owned(),
                },
            )
            .unwrap();
        let PendingSecretResult::Staged { secret_id, bytes } = staged else {
            panic!("expected staged");
        };
        assert_eq!(bytes, 32);

        // First reveal succeeds.
        let first = state
            .handle_pending(
                &paths,
                &resolver,
                PendingSecretAction::Reveal {
                    secret_id: secret_id.clone(),
                },
            )
            .unwrap();
        let PendingSecretResult::Revealed { value, .. } = first else {
            panic!("expected revealed");
        };
        assert_eq!(value.expose().len(), 32);

        // Second reveal must fail.
        let second = state.handle_pending(
            &paths,
            &resolver,
            PendingSecretAction::Reveal {
                secret_id: secret_id.clone(),
            },
        );
        assert!(second.is_err(), "second reveal must be rejected");

        // Exact-match verify still works after the single reveal and clears the secret.
        let env_with_pw = sietch_secrets::Env::default().set("TEST_PW", value.expose());
        let resolver_verify = Resolver::new(env_with_pw);
        let verified = state
            .handle_pending(
                &paths,
                &resolver_verify,
                PendingSecretAction::Verify {
                    secret_id: secret_id.clone(),
                    reference: SecretRef::new("env://TEST_PW").unwrap(),
                },
            )
            .unwrap();
        assert!(matches!(
            verified,
            PendingSecretResult::Verified { matched: true, .. }
        ));

        // After exact match, the secret is wiped from memory.
        let after = state.handle_pending(
            &paths,
            &resolver_verify,
            PendingSecretAction::Verify {
                secret_id,
                reference: SecretRef::new("env://TEST_PW").unwrap(),
            },
        );
        assert!(after.is_err(), "secret must be wiped after verify");
    }
}
