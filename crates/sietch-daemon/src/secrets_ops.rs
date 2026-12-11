//! Daemon handlers for B-0002: native OS credential store (`keychain://`),
//! secret-provider onboarding, live health checks, and traced reference tests.

use std::path::Path;
use std::sync::Arc;

use sietch_config::{Loaded, ProviderKind, SecretProviderConfig};
use sietch_os::{CredsBackendStatus, probe_systemd_creds, probe_tool};
use sietch_proto::{
    CredsHealth, CredsStatus, DebugEntry, Failure, RedactedEnv, Response, SecretHealthStatus,
    SecretHealthView, SecretProviderView, SecretTestOutcome, SecretTestView, SecretsView,
    ToolCheck, VaultView, WireSecret, format_debug_markdown,
};
use sietch_secrets::{
    CommandTrace, ExposeSecret, OnePasswordStatus, Resolver, SecretString, list_credentials,
    remove_credential, store_credential,
};
use sietch_types::{SecretRef, UnixTime};

use crate::{Paths, config, history};

const ONE_PASSWORD_GUIDE: &str = include_str!("../../../docs/1password.md");

/// Folder where sealed `keychain://` credentials live for this daemon.
pub fn credentials_dir(paths: &Paths) -> std::path::PathBuf {
    paths.data_dir.join("credentials")
}

/// Syncs every configured 1Password provider's bootstrap token reference into
/// `resolver`, keyed by each provider's unique `effective_scheme()`.
pub fn sync_provider_tokens(resolver: &Resolver, loaded: Option<&Loaded>) {
    let mut tokens = std::collections::HashMap::new();
    if let Some(loaded) = loaded {
        for provider in loaded.config.secret_provider.values() {
            if provider.kind == ProviderKind::OnePassword
                && let Some(token) = &provider.token
            {
                tokens.insert(provider.effective_scheme().to_owned(), token.clone());
            }
        }
    }
    resolver.set_provider_tokens(tokens);
}

pub(crate) fn convert_trace(trace: CommandTrace) -> DebugEntry {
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

fn creds_health() -> CredsHealth {
    let probe = probe_systemd_creds();
    CredsHealth {
        backend: probe.backend,
        status: match probe.status {
            CredsBackendStatus::Tpm2AndHost => CredsStatus::Tpm2AndHost,
            CredsBackendStatus::HostKeyOnly => CredsStatus::HostKeyOnly,
            CredsBackendStatus::Unavailable => CredsStatus::Unavailable,
        },
        detail: probe.detail,
        stderr: probe.stderr,
    }
}

pub fn list(paths: &Paths, loaded: Option<&Loaded>) -> SecretsView {
    let default_provider = loaded
        .and_then(|l| l.config.secrets.as_ref())
        .and_then(|s| s.default.as_ref())
        .map(|choice| choice.as_str().to_owned())
        .unwrap_or_else(|| "keychain".to_owned());
    let providers = loaded
        .map(|l| {
            l.config
                .secret_provider
                .iter()
                .map(|(name, cfg)| SecretProviderView {
                    name: name.clone(),
                    kind: cfg.kind.as_str().to_owned(),
                    scheme: cfg.effective_scheme().to_owned(),
                    token_ref: cfg.token.clone(),
                    has_token: cfg.token.is_some(),
                    vault: cfg.vault.clone(),
                    writable: cfg.writable,
                })
                .collect()
        })
        .unwrap_or_default();
    let op_probe = probe_tool(
        "op",
        &["--version"],
        false,
        Some("1Password CLI for `op://` secret references"),
    );
    SecretsView {
        default_provider,
        keychain: creds_health(),
        stored_credentials: list_credentials(&credentials_dir(paths)),
        providers,
        one_password_cli: ToolCheck {
            name: op_probe.name,
            required: op_probe.required,
            found: op_probe.found,
            path: op_probe.path,
            version: op_probe.version,
            note: op_probe.note,
        },
        one_password_guide: ONE_PASSWORD_GUIDE.to_owned(),
    }
}

pub fn store(
    paths: &Paths,
    resolver: &Resolver,
    name: &str,
    raw_value: WireSecret,
) -> Result<Response, Failure> {
    let secret = SecretString::from(raw_value.into_inner());
    let bytes = u32::try_from(secret.expose_secret().len()).unwrap_or(u32::MAX);
    let dir = credentials_dir(paths);
    match store_credential(&dir, name, &secret, resolver.env(), resolver.timeout()) {
        Ok(trace) => {
            resolver.forget();
            let reference = SecretRef::new(format!("keychain://{name}"))
                .map_err(|err| Failure::new(err.to_string()))?;
            let logs = vec![convert_trace(trace)];
            let summary = format!(
                "Sealed `{reference}` ({bytes} bytes) in this computer's credential store."
            );
            let markdown = format_debug_markdown("Store credential", &summary, &logs);
            Ok(Response::SecretStored {
                reference,
                bytes,
                logs,
                markdown,
            })
        }
        Err(err) => Err(Failure::new(err.message)),
    }
}

#[expect(
    clippy::too_many_arguments,
    reason = "maps directly to Request::SecretSetup fields"
)]
pub fn setup(
    paths: &Paths,
    resolver: &Arc<Resolver>,
    now: UnixTime,
    name: &str,
    kind: &str,
    token: Option<WireSecret>,
    token_ref: Option<SecretRef>,
    vault: Option<String>,
    writable: bool,
    make_default: bool,
) -> Result<Response, Failure> {
    validate_provider_name(name)?;
    let (main, files, loaded) = read_config_or_empty(paths)?;

    if name == "keychain" || kind == "keychain" {
        let updated = sietch_config::set_secret_default(&files[0].1, "keychain")
            .map_err(|err| Failure::new(err.to_string()))?;
        let file = save_main_config(
            paths,
            &main,
            &files,
            updated,
            "Set default secret store to keychain",
            now,
        )?;
        let summary = "Default secret store set to this computer's credential store (`keychain`).";
        return Ok(Response::SecretSetupResult {
            file,
            provider: "keychain".to_owned(),
            token_ref: None,
            logs: Vec::new(),
            markdown: format_debug_markdown("Secret store setup", summary, &[]),
        });
    }

    let mut logs = Vec::new();
    let existing = loaded
        .as_ref()
        .and_then(|l| l.config.secret_provider.get(name))
        .cloned();

    let effective_token_ref = if let Some(raw_token) = token.filter(|t| !t.is_empty()) {
        let secret = SecretString::from(raw_token.into_inner());
        let cred_name = format!("{name}-service-account");
        let dir = credentials_dir(paths);
        match store_credential(
            &dir,
            &cred_name,
            &secret,
            resolver.env(),
            resolver.timeout(),
        ) {
            Ok(trace) => {
                logs.push(convert_trace(trace));
                let reference = SecretRef::new(format!("keychain://{cred_name}"))
                    .map_err(|err| Failure::new(err.to_string()))?;
                Some(reference)
            }
            Err(err) => return Err(Failure::new(err.message)),
        }
    } else if token_ref.is_some() {
        token_ref
    } else {
        existing.as_ref().and_then(|e| e.token.clone())
    };

    let parsed_kind = ProviderKind::try_from(kind.to_owned()).map_err(Failure::new)?;
    let default_scheme = match &parsed_kind {
        ProviderKind::OnePassword => "op",
        ProviderKind::Plugin(id) => id.as_str(),
    };
    let scheme_taken = loaded.as_ref().is_some_and(|l| {
        l.config
            .secret_provider
            .iter()
            .any(|(other, p)| other != name && p.effective_scheme() == default_scheme)
    });
    let scheme = existing
        .as_ref()
        .and_then(|e| e.scheme.clone())
        .or_else(|| {
            if scheme_taken {
                let suffix = name.trim_start_matches("1password-");
                Some(format!("{default_scheme}-{suffix}"))
            } else {
                None
            }
        });
    let cfg = SecretProviderConfig {
        kind: parsed_kind,
        token: effective_token_ref.clone(),
        vault: vault.or_else(|| existing.as_ref().and_then(|e| e.vault.clone())),
        writable,
        scheme,
    };

    let mut updated = sietch_config::upsert_secret_provider(&files[0].1, name, &cfg)
        .map_err(|err| Failure::new(err.to_string()))?;
    if make_default {
        updated = sietch_config::set_secret_default(&updated, name)
            .map_err(|err| Failure::new(err.to_string()))?;
    }
    let file = save_main_config(
        paths,
        &main,
        &files,
        updated,
        &format!("Configured secret provider `{name}`"),
        now,
    )?;

    if cfg.kind == ProviderKind::OnePassword {
        resolver.set_provider_token(cfg.effective_scheme(), effective_token_ref.clone());
    }
    resolver.forget();

    let summary = format!(
        "Configured `{name}` ({}, {}).",
        cfg.kind.as_str(),
        if cfg.writable {
            "writable"
        } else {
            "read-only"
        }
    );
    let markdown = format_debug_markdown("Secret provider setup", &summary, &logs);
    Ok(Response::SecretSetupResult {
        file,
        provider: name.to_owned(),
        token_ref: effective_token_ref,
        logs,
        markdown,
    })
}

pub fn set_default(paths: &Paths, now: UnixTime, provider: &str) -> Result<Response, Failure> {
    let (main, files, loaded) = read_config_or_empty(paths)?;
    if provider != "keychain"
        && !loaded
            .as_ref()
            .is_some_and(|l| l.config.secret_provider.contains_key(provider))
    {
        return Err(Failure::new(format!(
            "secret provider `{provider}` is not configured (use `keychain` or configure it with `sietch secrets setup {provider}`)"
        )));
    }
    let updated = sietch_config::set_secret_default(&files[0].1, provider)
        .map_err(|err| Failure::new(err.to_string()))?;
    let file = save_main_config(
        paths,
        &main,
        &files,
        updated,
        &format!("Set default secret store to `{provider}`"),
        now,
    )?;
    Ok(Response::ConfigChanged { file })
}

pub fn health(
    paths: &Paths,
    loaded: Option<&Loaded>,
    resolver: &std::sync::Arc<Resolver>,
    provider: Option<&str>,
) -> SecretHealthView {
    let target = provider.map(ToOwned::to_owned).unwrap_or_else(|| {
        loaded
            .and_then(|l| l.config.secrets.as_ref())
            .and_then(|s| s.default.as_ref())
            .map(|c| c.as_str().to_owned())
            .unwrap_or_else(|| "keychain".to_owned())
    });

    if target == "keychain" {
        let creds = creds_health();
        let ok = creds.status != CredsStatus::Unavailable;
        let logs = vec![DebugEntry {
            action: "probe systemd-creds --user".to_owned(),
            program: "systemd-creds".to_owned(),
            args: vec![
                "encrypt".to_owned(),
                "--user".to_owned(),
                "--name=sietch-doctor-probe".to_owned(),
                "-".to_owned(),
                "-".to_owned(),
            ],
            env: Vec::new(),
            exit_code: Some(if ok { 0 } else { 1 }),
            duration_ms: 0,
            stderr: creds.stderr.clone().unwrap_or_default(),
            detail: Some(creds.detail.clone()),
        }];
        let summary = format!("{}: {}", creds.backend, creds.detail);
        let markdown = format_debug_markdown("Credential store health", &summary, &logs);
        let outcome = if ok {
            SecretHealthStatus::Connected { vaults: Vec::new() }
        } else {
            SecretHealthStatus::Failed {
                error: summary.clone(),
            }
        };
        return SecretHealthView {
            provider: "keychain".to_owned(),
            summary,
            outcome,
            cli_path: sietch_os::find_on_path("systemd-creds")
                .map(|p| p.to_string_lossy().into_owned()),
            cli_version: None,
            logs,
            markdown,
        };
    }

    let cfg = loaded.and_then(|l| l.config.secret_provider.get(&target));
    let kind = cfg.map_or(target.as_str(), |c| c.kind.as_str());
    if kind == "1password" || target == "1password" {
        if let Some(l) = loaded
            && let Err(disabled) =
                crate::plugins_ops::ensure_shipped_enabled(&l.config, "1password")
        {
            let summary = disabled.one_line();
            let markdown = format_debug_markdown("1Password health check", &summary, &[]);
            return SecretHealthView {
                provider: target,
                summary: summary.clone(),
                outcome: SecretHealthStatus::Failed { error: summary },
                cli_path: None,
                cli_version: None,
                logs: Vec::new(),
                markdown,
            };
        }
        let token_ref = cfg.and_then(|c| c.token.as_ref());
        let report = resolver.check_1password_health(token_ref);
        let logs: Vec<DebugEntry> = report.traces.into_iter().map(convert_trace).collect();
        let (summary, outcome) = match report.status {
            OnePasswordStatus::Connected { vaults } => {
                let vaults: Vec<VaultView> = vaults
                    .into_iter()
                    .map(|v| VaultView {
                        id: v.id,
                        name: v.name,
                    })
                    .collect();
                let summary = if vaults.is_empty() {
                    "Connected to 1Password (authenticated; 0 vaults currently visible to this service account).".to_owned()
                } else {
                    let names: Vec<&str> = vaults.iter().map(|v| v.name.as_str()).collect();
                    format!(
                        "Connected to 1Password ({} accessible vault{}: {}).",
                        vaults.len(),
                        if vaults.len() == 1 { "" } else { "s" },
                        names.join(", ")
                    )
                };
                (summary, SecretHealthStatus::Connected { vaults })
            }
            OnePasswordStatus::Failed { error } => {
                (error.clone(), SecretHealthStatus::Failed { error })
            }
        };
        let markdown = format_debug_markdown("1Password health check", &summary, &logs);
        return SecretHealthView {
            provider: target,
            summary,
            outcome,
            cli_path: report.op_path,
            cli_version: report.op_version,
            logs,
            markdown,
        };
    }

    if let Ok(plugin_id) = sietch_types::PluginId::new(kind) {
        let mut settings = std::collections::BTreeMap::new();
        if let Some(c) = cfg {
            if let Some(t) = &c.token {
                settings.insert("token".to_owned(), t.to_string());
            }
            if let Some(v) = &c.vault {
                settings.insert("vault".to_owned(), v.clone());
            }
        }
        if let Ok(tested) = crate::plugins_ops::test_plugin(paths, resolver, &plugin_id, &settings)
        {
            let outcome = if tested.ok {
                SecretHealthStatus::Connected {
                    vaults: tested
                        .vaults
                        .into_iter()
                        .map(|name| VaultView {
                            id: name.clone(),
                            name,
                        })
                        .collect(),
                }
            } else {
                SecretHealthStatus::Failed {
                    error: tested.summary.clone(),
                }
            };
            return SecretHealthView {
                provider: target,
                summary: tested.summary,
                outcome,
                cli_path: None,
                cli_version: None,
                logs: tested.logs,
                markdown: tested.markdown,
            };
        }
    }

    let summary = format!("No health check is available for provider `{target}` (kind `{kind}`).");
    let markdown = format_debug_markdown("Secret provider health", &summary, &[]);
    SecretHealthView {
        provider: target,
        summary: summary.clone(),
        outcome: SecretHealthStatus::Failed { error: summary },
        cli_path: None,
        cli_version: None,
        logs: Vec::new(),
        markdown,
    }
}

pub fn test_reference(
    paths: &Paths,
    loaded: Option<&Loaded>,
    resolver: &std::sync::Arc<Resolver>,
    reference: &SecretRef,
) -> SecretTestView {
    // If a third-party `secret-provider` plugin handles this URI scheme, run it
    // through the WASM plugin host with host-captured redacted diagnostics.
    if let Some(l) = loaded {
        let scheme = reference.scheme();
        if let Some((_, provider_cfg)) = l
            .config
            .secret_provider
            .iter()
            .find(|(_, p)| p.kind.as_str() != "1password" && p.effective_scheme() == scheme)
        {
            let started = std::time::Instant::now();
            let mut settings = std::collections::BTreeMap::new();
            if let Some(t) = &provider_cfg.token {
                settings.insert("token".to_owned(), t.to_string());
            }
            if let Some(v) = &provider_cfg.vault {
                settings.insert("vault".to_owned(), v.clone());
            }
            return match crate::plugins_ops::resolve_via_secret_plugin(
                paths,
                resolver,
                provider_cfg.kind.as_str(),
                &settings,
                reference,
            ) {
                Ok((secret, logs)) => {
                    use secrecy::ExposeSecret as _;
                    let bytes = u32::try_from(secret.expose_secret().len()).unwrap_or(u32::MAX);
                    let elapsed = started.elapsed().as_millis() as u64;
                    let summary =
                        format!("Resolved `{reference}` ({bytes} bytes) in {elapsed} ms.");
                    let markdown = format_debug_markdown("Secret reference test", &summary, &logs);
                    SecretTestView {
                        reference: reference.clone(),
                        outcome: SecretTestOutcome::Resolved { bytes },
                        duration_ms: elapsed,
                        logs,
                        markdown,
                    }
                }
                Err(failure) => {
                    let msg = failure.one_line();
                    let elapsed = started.elapsed().as_millis() as u64;
                    let markdown = format_debug_markdown("Secret reference test", &msg, &[]);
                    SecretTestView {
                        reference: reference.clone(),
                        outcome: SecretTestOutcome::Failed { error: msg },
                        duration_ms: elapsed,
                        logs: Vec::new(),
                        markdown,
                    }
                }
            };
        }
    }
    let traced = resolver.resolve_traced(reference);
    let logs: Vec<DebugEntry> = traced.traces.into_iter().map(convert_trace).collect();
    match traced.secret {
        Ok(secret) => {
            let bytes = u32::try_from(secret.len()).unwrap_or(u32::MAX);
            let summary = format!(
                "Resolved `{reference}` ({bytes} bytes) in {} ms.",
                traced.duration_ms
            );
            let markdown = format_debug_markdown("Secret reference test", &summary, &logs);
            SecretTestView {
                reference: reference.clone(),
                outcome: SecretTestOutcome::Resolved { bytes },
                duration_ms: traced.duration_ms,
                logs,
                markdown,
            }
        }
        Err(err) => {
            let msg = err.to_string();
            let markdown = format_debug_markdown("Secret reference test", &msg, &logs);
            SecretTestView {
                reference: reference.clone(),
                outcome: SecretTestOutcome::Failed { error: msg },
                duration_ms: traced.duration_ms,
                logs,
                markdown,
            }
        }
    }
}

pub fn remove(
    paths: &Paths,
    resolver: &Resolver,
    now: UnixTime,
    name: &str,
    credential: bool,
) -> Result<Response, Failure> {
    if credential {
        let removed = remove_credential(&credentials_dir(paths), name)
            .map_err(|err| Failure::new(err.to_string()))?;
        if !removed {
            return Err(Failure::new(format!(
                "no credential named `{name}` is stored in this computer's credential store"
            )));
        }
        resolver.forget();
        return Ok(Response::SecretRemoved {
            name: name.to_owned(),
            credential: true,
            file: None,
        });
    }

    let files = config::read_sources(&paths.config_dir, &paths.home)?;
    let Some((path, text)) = files
        .iter()
        .find(|(_, text)| sietch_config::defines_secret_provider(text, name))
    else {
        return Err(Failure::new(format!(
            "secret provider `{name}` is not configured"
        )));
    };
    let updated = sietch_config::remove_secret_provider(text, name)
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
        format!("Removed secret provider `{name}`"),
        now,
    )?;
    // Also clean up the default bootstrap credential sealed for this provider.
    let _ = remove_credential(&credentials_dir(paths), &format!("{name}-service-account"));
    if name == "1password" {
        resolver.set_provider_token("op", None);
    }
    resolver.forget();
    Ok(Response::SecretRemoved {
        name: name.to_owned(),
        credential: false,
        file: Some(file),
    })
}

fn validate_provider_name(name: &str) -> Result<(), Failure> {
    if name.is_empty()
        || name.len() > 64
        || !name
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_'))
    {
        return Err(Failure::new(format!(
            "invalid secret provider name `{name}` (use letters, digits, `-`, or `_`)"
        )));
    }
    Ok(())
}

type ConfigSnapshot = (
    std::path::PathBuf,
    Vec<(std::path::PathBuf, String)>,
    Option<Loaded>,
);

fn read_config_or_empty(paths: &Paths) -> Result<ConfigSnapshot, Failure> {
    let main = paths.config_dir.join("sietch.toml");
    let files = match config::read_sources(&paths.config_dir, &paths.home) {
        Ok(files) if !files.is_empty() => files,
        Ok(_) => vec![(main.clone(), String::new())],
        Err(_) if !main.exists() => vec![(main.clone(), String::new())],
        Err(err) => return Err(err),
    };
    let loaded = config::load(&paths.config_dir, &paths.home, &files, None).ok();
    Ok((main, files, loaded))
}

fn save_main_config(
    paths: &Paths,
    main: &Path,
    files: &[(std::path::PathBuf, String)],
    updated: String,
    summary: &str,
    now: UnixTime,
) -> Result<String, Failure> {
    config::load(
        &paths.config_dir,
        &paths.home,
        files,
        Some((main, &updated)),
    )?;
    if !paths.config_dir.exists() {
        std::fs::create_dir_all(&paths.config_dir)
            .map_err(|err| crate::failure("can't create the config folder", &err))?;
    }
    let file = config::name(&paths.config_dir, main, &paths.home);
    history::save(
        &paths.config_dir,
        &paths.home,
        vec![(file.clone(), Some(updated))],
        summary.to_owned(),
        now,
    )?;
    Ok(file)
}
