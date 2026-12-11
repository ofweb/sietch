//! Resolves secret references into memory using `secrecy` (ADR 0018).
//!
//! Config only holds references (`keychain://...`, `op://sietch/usb/password`,
//! `env://...`, `file://...`, `systemd-creds://...`); values are looked up on
//! demand, kept in memory briefly in zeroizing `SecretString`s, and never
//! written to disk in plaintext. Errors and redacted debug traces name the
//! reference and byte length, never the secret value.

use std::{
    collections::{BTreeMap, HashMap},
    ffi::{OsStr, OsString},
    fmt,
    io::{self, Read, Write},
    path::{Path, PathBuf},
    process::{Command, Stdio},
    sync::{Arc, Mutex},
    thread,
    time::{Duration, Instant},
};

pub use secrecy::{ExposeSecret, SecretBox, SecretString};
use sietch_types::SecretRef;
use zeroize::Zeroizing;

/// A resolved secret backed by `secrecy::SecretString`. Its memory is zeroized
/// when the last copy is dropped, and it never prints its value in `Debug`.
#[derive(Clone)]
pub struct Secret(Arc<SecretString>);

impl Secret {
    /// Wraps a newly created or resolved secret string.
    pub fn new(value: impl Into<String>) -> Self {
        Self(Arc::new(SecretString::from(value.into())))
    }

    /// Wraps an existing `SecretString`.
    pub fn from_secret(secret: SecretString) -> Self {
        Self(Arc::new(secret))
    }

    /// Exposes the secret string at the immediate sink.
    pub fn expose_secret(&self) -> &str {
        self.0.expose_secret()
    }

    /// Copies the secret into a standalone `SecretString`.
    pub fn to_secret_string(&self) -> SecretString {
        SecretString::from(self.0.expose_secret().to_owned())
    }

    /// Byte length of the secret value.
    pub fn len(&self) -> usize {
        self.0.expose_secret().len()
    }

    pub fn is_empty(&self) -> bool {
        self.0.expose_secret().is_empty()
    }
}

impl fmt::Debug for Secret {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("Secret(…)")
    }
}

/// Redacted environment variable metadata captured for diagnostics.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RedactedEnvVar {
    pub name: String,
    pub redacted: String,
}

/// Redacted execution trace of a single external command or secret lookup.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CommandTrace {
    pub action: String,
    pub program: String,
    pub args: Vec<String>,
    pub env: Vec<RedactedEnvVar>,
    pub exit_code: Option<i32>,
    pub duration_ms: u64,
    pub stderr: String,
    pub detail: Option<String>,
}

/// Replaces every non-empty secret value occurring in `text` with `[REDACTED]`.
pub fn scrub_secrets(text: &str, secrets: &[&str]) -> String {
    let mut out = text.to_owned();
    for secret in secrets {
        if !secret.is_empty() {
            out = out.replace(secret, "[REDACTED]");
        }
    }
    out
}

/// The environment providers see: the process's own, with overrides on top.
///
/// Overrides reach `env://` and the programs providers run (`PATH` included,
/// so tests can put fake programs first) without touching the process's
/// environment, which isn't safe to change once threads run.
#[derive(Debug, Clone, Default)]
pub struct Env {
    overrides: BTreeMap<OsString, OsString>,
}

impl Env {
    pub fn process() -> Self {
        Self::default()
    }

    pub fn set(mut self, name: impl Into<OsString>, value: impl Into<OsString>) -> Self {
        self.overrides.insert(name.into(), value.into());
        self
    }

    pub fn var(&self, name: &str) -> Option<OsString> {
        self.overrides
            .get(OsStr::new(name))
            .cloned()
            .or_else(|| std::env::var_os(name))
    }

    fn home(&self) -> Option<OsString> {
        self.var("HOME").or_else(|| self.var("USERPROFILE"))
    }

    /// Finds an executable on this environment's `PATH`.
    pub fn find_on_path(&self, program: &str) -> Option<PathBuf> {
        let path_var = self.var("PATH")?;
        for dir in std::env::split_paths(&path_var) {
            let candidate = dir.join(program);
            if is_executable(&candidate) {
                return Some(candidate);
            }
        }
        None
    }
}

fn is_executable(path: &Path) -> bool {
    let Ok(meta) = std::fs::metadata(path) else {
        return false;
    };
    if !meta.is_file() {
        return false;
    }
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        meta.permissions().mode() & 0o111 != 0
    }
    #[cfg(not(unix))]
    {
        true
    }
}

#[derive(Debug, thiserror::Error)]
#[error("can't read secret `{reference}`: {problem}")]
pub struct SecretError {
    pub reference: SecretRef,
    pub problem: Problem,
}

/// Why a secret couldn't be read. None of these carry the value, or output
/// that could hold it.
#[derive(Debug, thiserror::Error)]
pub enum Problem {
    #[error("there's no provider for `{0}://` (built in: keychain, env, file, op, systemd-creds)")]
    UnknownScheme(String),
    #[error("the environment variable `{0}` isn't set")]
    MissingVar(String),
    #[error("`file://` needs an absolute path or one starting with `~/`")]
    RelativePath,
    #[error("there's no home folder to expand `~` in (HOME isn't set)")]
    NoHome,
    #[error("invalid credential name `{0}` (use letters, digits, `.`, `_`, or `-`)")]
    InvalidCredentialName(String),
    #[error("the native OS credential store directory is not configured")]
    NoCredentialStore,
    #[error("credential `{0}` is not stored in this computer's credential store")]
    MissingCredential(String),
    #[error("reading `{path}` failed: {source}")]
    Read {
        path: String,
        #[source]
        source: io::Error,
    },
    #[error("running `{program}` failed: {source}")]
    Spawn {
        program: &'static str,
        #[source]
        source: io::Error,
    },
    #[error("`{program}` failed ({status}): {stderr}")]
    Failed {
        program: &'static str,
        status: String,
        stderr: String,
    },
    #[error("`{program}` didn't answer within {timeout:?}")]
    TimedOut {
        program: &'static str,
        timeout: Duration,
    },
    #[error("cannot resolve provider bootstrap token `{reference}`: {message}")]
    BootstrapToken { reference: String, message: String },
    #[error("the value isn't valid UTF-8")]
    NotUnicode,
    #[error("the value is empty")]
    Empty,
}

/// Outcome of a traced secret lookup (`sietch secrets test`).
#[derive(Debug)]
pub struct TracedResolve {
    pub secret: Result<Secret, SecretError>,
    pub duration_ms: u64,
    pub traces: Vec<CommandTrace>,
}

/// A vault returned by `op vault list --format=json`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct VaultInfo {
    pub id: String,
    pub name: String,
}

/// Result of checking 1Password CLI + service account connectivity.
#[derive(Debug)]
pub struct OnePasswordHealth {
    pub ok: bool,
    pub op_path: Option<String>,
    pub op_version: Option<String>,
    pub vaults: Vec<VaultInfo>,
    pub error: Option<String>,
    pub traces: Vec<CommandTrace>,
}

/// Validates a credential name for `keychain://<name>`.
pub fn validate_credential_name(name: &str) -> Result<(), Problem> {
    if name.is_empty()
        || name.len() > 128
        || name == "."
        || name == ".."
        || !name
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'.' | b'_' | b'-'))
    {
        return Err(Problem::InvalidCredentialName(name.to_owned()));
    }
    Ok(())
}

/// Seals a secret into `<credentials_dir>/<name>.cred` via
/// `systemd-creds encrypt --user` without ever writing plaintext to disk.
pub fn store_credential(
    credentials_dir: &Path,
    name: &str,
    value: &SecretString,
    env: &Env,
    timeout: Duration,
) -> Result<CommandTrace, Box<(String, CommandTrace)>> {
    if let Err(err) = validate_credential_name(name) {
        let trace = CommandTrace {
            action: "store credential".to_owned(),
            program: "systemd-creds".to_owned(),
            args: Vec::new(),
            env: Vec::new(),
            exit_code: None,
            duration_ms: 0,
            stderr: err.to_string(),
            detail: None,
        };
        return Err(Box::new((err.to_string(), trace)));
    }
    if value.expose_secret().is_empty() {
        let trace = CommandTrace {
            action: "store credential".to_owned(),
            program: "systemd-creds".to_owned(),
            args: Vec::new(),
            env: Vec::new(),
            exit_code: None,
            duration_ms: 0,
            stderr: "secret value cannot be empty".to_owned(),
            detail: None,
        };
        return Err(Box::new(("secret value cannot be empty".to_owned(), trace)));
    }
    if let Err(err) = std::fs::create_dir_all(credentials_dir) {
        let msg = format!(
            "can't create credential directory {}: {err}",
            credentials_dir.display()
        );
        let trace = CommandTrace {
            action: "store credential".to_owned(),
            program: "systemd-creds".to_owned(),
            args: Vec::new(),
            env: Vec::new(),
            exit_code: None,
            duration_ms: 0,
            stderr: msg.clone(),
            detail: None,
        };
        return Err(Box::new((msg, trace)));
    }
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let _ = std::fs::set_permissions(credentials_dir, std::fs::Permissions::from_mode(0o700));
    }

    let final_path = credentials_dir.join(format!("{name}.cred"));
    let tmp_path = credentials_dir.join(format!(".{name}.cred.tmp.{}", std::process::id()));
    let name_arg = format!("--name={name}");
    let tmp_str = tmp_path.to_string_lossy().into_owned();
    let args = ["encrypt", "--user", &name_arg, "-", &tmp_str];

    let started = Instant::now();
    let run = run_program_with_io(
        env,
        timeout,
        "systemd-creds",
        &args,
        &[],
        Some(value.expose_secret().as_bytes()),
    );
    let duration_ms = u64::try_from(started.elapsed().as_millis()).unwrap_or(u64::MAX);
    let secrets_to_scrub = [value.expose_secret()];

    match run {
        Ok((exit_code, _stdout, stderr)) if exit_code == Some(0) => {
            #[cfg(unix)]
            {
                use std::os::unix::fs::PermissionsExt;
                let _ = std::fs::set_permissions(&tmp_path, std::fs::Permissions::from_mode(0o600));
            }
            if let Err(err) = std::fs::rename(&tmp_path, &final_path) {
                let _ = std::fs::remove_file(&tmp_path);
                let msg = format!("can't save sealed credential: {err}");
                let trace = CommandTrace {
                    action: "systemd-creds encrypt".to_owned(),
                    program: "systemd-creds".to_owned(),
                    args: args.iter().map(|s| (*s).to_owned()).collect(),
                    env: vec![RedactedEnvVar {
                        name: "stdin".to_owned(),
                        redacted: format!("[redacted, {} bytes]", value.expose_secret().len()),
                    }],
                    exit_code,
                    duration_ms,
                    stderr: msg.clone(),
                    detail: None,
                };
                return Err(Box::new((msg, trace)));
            }
            Ok(CommandTrace {
                action: "systemd-creds encrypt".to_owned(),
                program: "systemd-creds".to_owned(),
                args: vec![
                    "encrypt".to_owned(),
                    "--user".to_owned(),
                    name_arg,
                    "-".to_owned(),
                    final_path.to_string_lossy().into_owned(),
                ],
                env: vec![RedactedEnvVar {
                    name: "stdin".to_owned(),
                    redacted: format!("[redacted, {} bytes]", value.expose_secret().len()),
                }],
                exit_code,
                duration_ms,
                stderr: scrub_secrets(&String::from_utf8_lossy(&stderr), &secrets_to_scrub)
                    .trim()
                    .to_owned(),
                detail: Some(format!("Sealed to keychain://{name}")),
            })
        }
        Ok((exit_code, _stdout, stderr)) => {
            let _ = std::fs::remove_file(&tmp_path);
            let scrubbed = scrub_secrets(&String::from_utf8_lossy(&stderr), &secrets_to_scrub)
                .trim()
                .to_owned();
            let msg = format!(
                "`systemd-creds encrypt --user` failed (exit {:?}): {}. \
                 If `systemd-creds --user` is unavailable on this host, use `env://` or `file://` secret references instead.",
                exit_code,
                if scrubbed.is_empty() {
                    "no error output"
                } else {
                    &scrubbed
                }
            );
            let trace = CommandTrace {
                action: "systemd-creds encrypt".to_owned(),
                program: "systemd-creds".to_owned(),
                args: vec![
                    "encrypt".to_owned(),
                    "--user".to_owned(),
                    name_arg,
                    "-".to_owned(),
                    final_path.to_string_lossy().into_owned(),
                ],
                env: vec![RedactedEnvVar {
                    name: "stdin".to_owned(),
                    redacted: format!("[redacted, {} bytes]", value.expose_secret().len()),
                }],
                exit_code,
                duration_ms,
                stderr: scrubbed,
                detail: None,
            };
            Err(Box::new((msg, trace)))
        }
        Err(err) => {
            let _ = std::fs::remove_file(&tmp_path);
            let msg = format!(
                "could not run `systemd-creds encrypt --user`: {err}. \
                 Use `env://` or `file://` secret references if `systemd-creds` is unavailable."
            );
            let trace = CommandTrace {
                action: "systemd-creds encrypt".to_owned(),
                program: "systemd-creds".to_owned(),
                args: vec!["encrypt".to_owned(), "--user".to_owned(), name_arg],
                env: Vec::new(),
                exit_code: None,
                duration_ms,
                stderr: err.to_string(),
                detail: None,
            };
            Err(Box::new((msg, trace)))
        }
    }
}

/// Removes `<credentials_dir>/<name>.cred`. Returns `true` if a file existed.
pub fn remove_credential(credentials_dir: &Path, name: &str) -> Result<bool, Problem> {
    validate_credential_name(name)?;
    let path = credentials_dir.join(format!("{name}.cred"));
    match std::fs::remove_file(&path) {
        Ok(()) => Ok(true),
        Err(err) if err.kind() == io::ErrorKind::NotFound => Ok(false),
        Err(source) => Err(Problem::Read {
            path: path.to_string_lossy().into_owned(),
            source,
        }),
    }
}

/// Lists credential names stored under `credentials_dir` (never reads values).
pub fn list_credentials(credentials_dir: &Path) -> Vec<String> {
    let Ok(entries) = std::fs::read_dir(credentials_dir) else {
        return Vec::new();
    };
    let mut names: Vec<String> = entries
        .filter_map(Result::ok)
        .filter_map(|entry| {
            let file_name = entry.file_name().into_string().ok()?;
            file_name.strip_suffix(".cred").map(ToOwned::to_owned)
        })
        .filter(|name| !name.starts_with('.') && validate_credential_name(name).is_ok())
        .collect();
    names.sort();
    names
}

type Clock = Box<dyn Fn() -> Instant + Send + Sync>;

/// Resolves references, remembering values for a short while.
pub struct Resolver {
    env: Env,
    credentials_dir: Option<PathBuf>,
    provider_tokens: Mutex<HashMap<String, SecretRef>>,
    ttl: Duration,
    timeout: Duration,
    now: Clock,
    cache: Mutex<HashMap<SecretRef, (Instant, Secret)>>,
}

impl Resolver {
    pub fn new(env: Env) -> Self {
        Self {
            env,
            credentials_dir: None,
            provider_tokens: Mutex::default(),
            // Long enough that one job asks each provider once, short enough
            // that a changed password is picked up by the next job.
            ttl: Duration::from_secs(5 * 60),
            // `op` goes over the network; a hung request shouldn't hang a job.
            timeout: Duration::from_secs(60),
            now: Box::new(Instant::now),
            cache: Mutex::default(),
        }
    }

    #[must_use]
    pub fn with_credentials_dir(mut self, dir: impl Into<PathBuf>) -> Self {
        self.credentials_dir = Some(dir.into());
        self
    }

    #[must_use]
    pub fn with_ttl(mut self, ttl: Duration) -> Self {
        self.ttl = ttl;
        self
    }

    #[must_use]
    pub fn with_timeout(mut self, timeout: Duration) -> Self {
        self.timeout = timeout;
        self
    }

    /// Replaces the clock the cache ages by, for tests.
    #[must_use]
    pub fn with_clock(mut self, now: impl Fn() -> Instant + Send + Sync + 'static) -> Self {
        self.now = Box::new(now);
        self
    }

    /// Configures a bootstrap token reference for a scheme (for example `"op"`
    /// -> `keychain://1password-service-account`).
    pub fn set_provider_token(&self, scheme: &str, token: Option<SecretRef>) {
        let mut map = self
            .provider_tokens
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        match token {
            Some(reference) => {
                map.insert(scheme.to_owned(), reference);
            }
            None => {
                map.remove(scheme);
            }
        }
        self.forget();
    }

    pub fn credentials_dir(&self) -> Option<&Path> {
        self.credentials_dir.as_deref()
    }

    pub fn env(&self) -> &Env {
        &self.env
    }

    pub fn timeout(&self) -> Duration {
        self.timeout
    }

    pub fn resolve(&self, reference: &SecretRef) -> Result<Secret, SecretError> {
        let now = (self.now)();
        if let Some((at, secret)) = self.cache().get(reference)
            && now.saturating_duration_since(*at) < self.ttl
        {
            return Ok(secret.clone());
        }
        // Not under the lock: a slow provider mustn't hold up other secrets.
        let mut traces = Vec::new();
        let secret = self
            .lookup(reference, &mut traces)
            .map_err(|problem| SecretError {
                reference: reference.clone(),
                problem,
            })?;
        self.cache()
            .insert(reference.clone(), (now, secret.clone()));
        Ok(secret)
    }

    /// Resolves `reference` bypassing cache and capturing redacted debug
    /// traces for `sietch secrets test` and the UI.
    pub fn resolve_traced(&self, reference: &SecretRef) -> TracedResolve {
        let started = Instant::now();
        let mut traces = Vec::new();
        let secret = self
            .lookup(reference, &mut traces)
            .map_err(|problem| SecretError {
                reference: reference.clone(),
                problem,
            });
        let duration_ms = u64::try_from(started.elapsed().as_millis()).unwrap_or(u64::MAX);
        if let Ok(resolved) = &secret {
            let now = (self.now)();
            self.cache()
                .insert(reference.clone(), (now, resolved.clone()));
        }
        TracedResolve {
            secret,
            duration_ms,
            traces,
        }
    }

    /// Verifies `op` availability and runs `op vault list --format=json` using
    /// either `token_ref` (if configured) or `OP_SERVICE_ACCOUNT_TOKEN` from
    /// the environment, returning accessible vaults and full redacted traces.
    pub fn check_1password_health(&self, token_ref: Option<&SecretRef>) -> OnePasswordHealth {
        let mut traces = Vec::new();
        let Some(op_path) = self.env.find_on_path("op") else {
            let path_val = self
                .env
                .var("PATH")
                .map(|v| v.to_string_lossy().into_owned())
                .unwrap_or_default();
            traces.push(CommandTrace {
                action: "check prerequisite `op`".to_owned(),
                program: "op".to_owned(),
                args: vec!["--version".to_owned()],
                env: vec![RedactedEnvVar {
                    name: "PATH".to_owned(),
                    redacted: path_val,
                }],
                exit_code: None,
                duration_ms: 0,
                stderr: "`op` was not found on the daemon's PATH".to_owned(),
                detail: None,
            });
            return OnePasswordHealth {
                ok: false,
                op_path: None,
                op_version: None,
                vaults: Vec::new(),
                error: Some(
                    "1Password CLI (`op`) was not found on the daemon's PATH. Install `op` and ensure the daemon can see it."
                        .to_owned(),
                ),
                traces,
            };
        };

        let op_path_str = op_path.to_string_lossy().into_owned();
        let ver_started = Instant::now();
        let op_version =
            match run_program_with_io(&self.env, self.timeout, "op", &["--version"], &[], None) {
                Ok((code, stdout, stderr)) => {
                    let version = String::from_utf8_lossy(&stdout).trim().to_owned();
                    let dur = u64::try_from(ver_started.elapsed().as_millis()).unwrap_or(u64::MAX);
                    traces.push(CommandTrace {
                        action: "op --version".to_owned(),
                        program: op_path_str.clone(),
                        args: vec!["--version".to_owned()],
                        env: Vec::new(),
                        exit_code: code,
                        duration_ms: dur,
                        stderr: String::from_utf8_lossy(&stderr).trim().to_owned(),
                        detail: (!version.is_empty()).then(|| format!("version {version}")),
                    });
                    (!version.is_empty()).then_some(version)
                }
                Err(err) => {
                    let dur = u64::try_from(ver_started.elapsed().as_millis()).unwrap_or(u64::MAX);
                    traces.push(CommandTrace {
                        action: "op --version".to_owned(),
                        program: op_path_str.clone(),
                        args: vec!["--version".to_owned()],
                        env: Vec::new(),
                        exit_code: None,
                        duration_ms: dur,
                        stderr: err.to_string(),
                        detail: None,
                    });
                    return OnePasswordHealth {
                        ok: false,
                        op_path: Some(op_path_str),
                        op_version: None,
                        vaults: Vec::new(),
                        error: Some(format!("failed to run `op --version`: {err}")),
                        traces,
                    };
                }
            };

        // Resolve bootstrap token if provided, else fall back to env var.
        let mut extra_env: Vec<(&str, SecretString)> = Vec::new();
        let mut env_meta: Vec<RedactedEnvVar> = Vec::new();
        if let Some(reference) = token_ref {
            match self.lookup(reference, &mut traces) {
                Ok(secret) => {
                    env_meta.push(RedactedEnvVar {
                        name: "OP_SERVICE_ACCOUNT_TOKEN".to_owned(),
                        redacted: format!("[redacted, {} bytes from {reference}]", secret.len()),
                    });
                    extra_env.push(("OP_SERVICE_ACCOUNT_TOKEN", secret.to_secret_string()));
                }
                Err(err) => {
                    return OnePasswordHealth {
                        ok: false,
                        op_path: Some(op_path_str),
                        op_version,
                        vaults: Vec::new(),
                        error: Some(format!(
                            "couldn't read 1Password service account token `{reference}`: {err}"
                        )),
                        traces,
                    };
                }
            }
        } else if let Some(env_token) = self.env.var("OP_SERVICE_ACCOUNT_TOKEN") {
            let len = env_token.len();
            env_meta.push(RedactedEnvVar {
                name: "OP_SERVICE_ACCOUNT_TOKEN".to_owned(),
                redacted: format!("[redacted, {len} bytes from env]"),
            });
        } else {
            return OnePasswordHealth {
                ok: false,
                op_path: Some(op_path_str),
                op_version,
                vaults: Vec::new(),
                error: Some(
                    "no 1Password service account token is configured yet. Paste your `ops_...` token to connect."
                        .to_owned(),
                ),
                traces,
            };
        }

        let extra_refs: Vec<(&str, &str)> = extra_env
            .iter()
            .map(|(k, v)| (*k, v.expose_secret()))
            .collect();
        let scrub_values: Vec<&str> = extra_refs.iter().map(|(_, v)| *v).collect();
        let args = ["vault", "list", "--format=json"];
        let started = Instant::now();
        match run_program_with_io(&self.env, self.timeout, "op", &args, &extra_refs, None) {
            Ok((code, stdout, stderr)) => {
                let duration_ms = u64::try_from(started.elapsed().as_millis()).unwrap_or(u64::MAX);
                let stderr_clean = scrub_secrets(&String::from_utf8_lossy(&stderr), &scrub_values)
                    .trim()
                    .to_owned();
                if code == Some(0) {
                    let parsed = parse_op_vaults(&stdout);
                    match parsed {
                        Ok(vaults) => {
                            traces.push(CommandTrace {
                                action: "op vault list".to_owned(),
                                program: op_path_str.clone(),
                                args: args.iter().map(|s| (*s).to_owned()).collect(),
                                env: env_meta,
                                exit_code: code,
                                duration_ms,
                                stderr: stderr_clean,
                                detail: Some(format!("{} vault(s) accessible", vaults.len())),
                            });
                            OnePasswordHealth {
                                ok: true,
                                op_path: Some(op_path_str),
                                op_version,
                                vaults,
                                error: None,
                                traces,
                            }
                        }
                        Err(parse_err) => {
                            traces.push(CommandTrace {
                                action: "op vault list".to_owned(),
                                program: op_path_str.clone(),
                                args: args.iter().map(|s| (*s).to_owned()).collect(),
                                env: env_meta,
                                exit_code: code,
                                duration_ms,
                                stderr: stderr_clean,
                                detail: Some(parse_err.clone()),
                            });
                            OnePasswordHealth {
                                ok: false,
                                op_path: Some(op_path_str),
                                op_version,
                                vaults: Vec::new(),
                                error: Some(parse_err),
                                traces,
                            }
                        }
                    }
                } else {
                    traces.push(CommandTrace {
                        action: "op vault list".to_owned(),
                        program: op_path_str.clone(),
                        args: args.iter().map(|s| (*s).to_owned()).collect(),
                        env: env_meta,
                        exit_code: code,
                        duration_ms,
                        stderr: stderr_clean.clone(),
                        detail: None,
                    });
                    let msg = if stderr_clean.is_empty() {
                        format!("`op vault list` failed with exit code {code:?}")
                    } else {
                        format!(
                            "`op vault list` failed: {}",
                            first_line(stderr_clean.as_bytes())
                        )
                    };
                    OnePasswordHealth {
                        ok: false,
                        op_path: Some(op_path_str),
                        op_version,
                        vaults: Vec::new(),
                        error: Some(msg),
                        traces,
                    }
                }
            }
            Err(err) => {
                let duration_ms = u64::try_from(started.elapsed().as_millis()).unwrap_or(u64::MAX);
                traces.push(CommandTrace {
                    action: "op vault list".to_owned(),
                    program: op_path_str.clone(),
                    args: args.iter().map(|s| (*s).to_owned()).collect(),
                    env: env_meta,
                    exit_code: None,
                    duration_ms,
                    stderr: err.to_string(),
                    detail: None,
                });
                OnePasswordHealth {
                    ok: false,
                    op_path: Some(op_path_str),
                    op_version,
                    vaults: Vec::new(),
                    error: Some(format!("failed to run `op vault list`: {err}")),
                    traces,
                }
            }
        }
    }

    /// Drops every remembered value.
    pub fn forget(&self) {
        self.cache().clear();
    }

    fn cache(&self) -> std::sync::MutexGuard<'_, HashMap<SecretRef, (Instant, Secret)>> {
        // A panic elsewhere can't leave the map half-changed, so a poisoned
        // lock is still usable.
        self.cache
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
    }

    fn provider_token(&self, scheme: &str) -> Option<SecretRef> {
        self.provider_tokens
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .get(scheme)
            .cloned()
    }

    fn lookup(
        &self,
        reference: &SecretRef,
        traces: &mut Vec<CommandTrace>,
    ) -> Result<Secret, Problem> {
        let target = reference
            .as_str()
            .split_once("://")
            .map(|(_, target)| target)
            .unwrap_or_default();
        let value = match reference.scheme() {
            "env" => {
                let started = Instant::now();
                let res = self
                    .env
                    .var(target)
                    .ok_or_else(|| Problem::MissingVar(target.to_owned()))
                    .and_then(|v| v.into_string().map_err(|_| Problem::NotUnicode));
                let dur = u64::try_from(started.elapsed().as_millis()).unwrap_or(u64::MAX);
                traces.push(CommandTrace {
                    action: format!("read env://{target}"),
                    program: "env".to_owned(),
                    args: vec![target.to_owned()],
                    env: Vec::new(),
                    exit_code: Some(if res.is_ok() { 0 } else { 1 }),
                    duration_ms: dur,
                    stderr: res
                        .as_ref()
                        .err()
                        .map(ToString::to_string)
                        .unwrap_or_default(),
                    detail: res
                        .as_ref()
                        .ok()
                        .map(|v| format!("resolved {} bytes", v.len())),
                });
                res?
            }
            "file" => {
                let started = Instant::now();
                let path = self.file_path(target)?;
                let bytes =
                    Zeroizing::new(std::fs::read(&path).map_err(|source| Problem::Read {
                        path: path.clone(),
                        source,
                    })?);
                let text_val = without_newline(text(bytes)?);
                let dur = u64::try_from(started.elapsed().as_millis()).unwrap_or(u64::MAX);
                traces.push(CommandTrace {
                    action: format!("read file://{target}"),
                    program: "file".to_owned(),
                    args: vec![path],
                    env: Vec::new(),
                    exit_code: Some(0),
                    duration_ms: dur,
                    stderr: String::new(),
                    detail: Some(format!("resolved {} bytes", text_val.len())),
                });
                text_val
            }
            "keychain" => {
                validate_credential_name(target)?;
                let dir = self
                    .credentials_dir
                    .as_deref()
                    .ok_or(Problem::NoCredentialStore)?;
                let path = dir.join(format!("{target}.cred"));
                if !path.is_file() {
                    return Err(Problem::MissingCredential(target.to_owned()));
                }
                let name_arg = format!("--name={target}");
                let path_str = path.to_string_lossy().into_owned();
                let bytes = self.run_traced(
                    "systemd-creds",
                    &["decrypt", "--user", &name_arg, &path_str, "-"],
                    &[],
                    &[],
                    traces,
                )?;
                without_newline(text(bytes)?)
            }
            "op" => {
                let mut extra_env_owned: Vec<(&str, SecretString)> = Vec::new();
                let mut env_meta = Vec::new();
                if let Some(token_ref) = self.provider_token("op")
                    && token_ref.scheme() != "op"
                {
                    let token =
                        self.lookup(&token_ref, traces)
                            .map_err(|err| Problem::BootstrapToken {
                                reference: token_ref.to_string(),
                                message: err.to_string(),
                            })?;
                    env_meta.push(RedactedEnvVar {
                        name: "OP_SERVICE_ACCOUNT_TOKEN".to_owned(),
                        redacted: format!("[redacted, {} bytes from {token_ref}]", token.len()),
                    });
                    extra_env_owned.push(("OP_SERVICE_ACCOUNT_TOKEN", token.to_secret_string()));
                } else if let Some(val) = self.env.var("OP_SERVICE_ACCOUNT_TOKEN") {
                    env_meta.push(RedactedEnvVar {
                        name: "OP_SERVICE_ACCOUNT_TOKEN".to_owned(),
                        redacted: format!("[redacted, {} bytes from env]", val.len()),
                    });
                }
                let extra_refs: Vec<(&str, &str)> = extra_env_owned
                    .iter()
                    .map(|(k, v)| (*k, v.expose_secret()))
                    .collect();
                let bytes = self.run_traced(
                    "op",
                    &["read", "--no-newline", reference.as_str()],
                    &extra_refs,
                    &env_meta,
                    traces,
                )?;
                without_newline(text(bytes)?)
            }
            "systemd-creds" => {
                let bytes = self.run_traced("systemd-creds", &["cat", target], &[], &[], traces)?;
                without_newline(text(bytes)?)
            }
            other => return Err(Problem::UnknownScheme(other.to_owned())),
        };
        if value.is_empty() {
            return Err(Problem::Empty);
        }
        // Scrub the resolved secret value from every captured trace stderr just
        // in case a buggy tool echoed part of it.
        for trace in traces.iter_mut() {
            trace.stderr = scrub_secrets(&trace.stderr, &[value.as_str()]);
        }
        Ok(Secret::new(value))
    }

    fn file_path(&self, target: &str) -> Result<String, Problem> {
        if let Some(drive_path) = windows_drive_path(target) {
            Ok(drive_path.to_owned())
        } else if target.starts_with('/') {
            Ok(target.to_owned())
        } else if let Some(rest) = target.strip_prefix("~/") {
            let home = self.env.home().ok_or(Problem::NoHome)?;
            Ok(format!(
                "{}/{rest}",
                home.to_string_lossy().trim_end_matches('/')
            ))
        } else {
            Err(Problem::RelativePath)
        }
    }

    fn run_traced(
        &self,
        program: &'static str,
        args: &[&str],
        extra_env: &[(&str, &str)],
        env_meta: &[RedactedEnvVar],
        traces: &mut Vec<CommandTrace>,
    ) -> Result<Zeroizing<Vec<u8>>, Problem> {
        let started = Instant::now();
        let scrub_values: Vec<&str> = extra_env.iter().map(|(_, v)| *v).collect();
        match run_program_with_io(&self.env, self.timeout, program, args, extra_env, None) {
            Ok((code, stdout, stderr)) => {
                let duration_ms = u64::try_from(started.elapsed().as_millis()).unwrap_or(u64::MAX);
                let scrubbed_stderr =
                    scrub_secrets(&String::from_utf8_lossy(&stderr), &scrub_values);
                if code == Some(0) {
                    traces.push(CommandTrace {
                        action: format!("{program} {}", args.first().copied().unwrap_or_default())
                            .trim()
                            .to_owned(),
                        program: program.to_owned(),
                        args: args.iter().map(|s| (*s).to_owned()).collect(),
                        env: env_meta.to_vec(),
                        exit_code: code,
                        duration_ms,
                        stderr: scrubbed_stderr.trim().to_owned(),
                        detail: Some(format!("resolved {} bytes", stdout.len())),
                    });
                    Ok(stdout)
                } else {
                    traces.push(CommandTrace {
                        action: format!("{program} {}", args.first().copied().unwrap_or_default())
                            .trim()
                            .to_owned(),
                        program: program.to_owned(),
                        args: args.iter().map(|s| (*s).to_owned()).collect(),
                        env: env_meta.to_vec(),
                        exit_code: code,
                        duration_ms,
                        stderr: scrubbed_stderr.trim().to_owned(),
                        detail: None,
                    });
                    Err(Problem::Failed {
                        program,
                        status: code
                            .map_or_else(|| "signal".to_owned(), |c| format!("exit status: {c}")),
                        stderr: first_line(scrubbed_stderr.as_bytes()),
                    })
                }
            }
            Err(RunError::Spawn(source)) => {
                let duration_ms = u64::try_from(started.elapsed().as_millis()).unwrap_or(u64::MAX);
                traces.push(CommandTrace {
                    action: format!("{program} {}", args.first().copied().unwrap_or_default())
                        .trim()
                        .to_owned(),
                    program: program.to_owned(),
                    args: args.iter().map(|s| (*s).to_owned()).collect(),
                    env: env_meta.to_vec(),
                    exit_code: None,
                    duration_ms,
                    stderr: source.to_string(),
                    detail: None,
                });
                Err(Problem::Spawn { program, source })
            }
            Err(RunError::TimedOut(timeout)) => {
                let duration_ms = u64::try_from(started.elapsed().as_millis()).unwrap_or(u64::MAX);
                traces.push(CommandTrace {
                    action: format!("{program} {}", args.first().copied().unwrap_or_default())
                        .trim()
                        .to_owned(),
                    program: program.to_owned(),
                    args: args.iter().map(|s| (*s).to_owned()).collect(),
                    env: env_meta.to_vec(),
                    exit_code: None,
                    duration_ms,
                    stderr: format!("timed out after {timeout:?}"),
                    detail: None,
                });
                Err(Problem::TimedOut { program, timeout })
            }
        }
    }
}

#[derive(Debug, thiserror::Error)]
enum RunError {
    #[error("{0}")]
    Spawn(#[from] io::Error),
    #[error("timed out after {0:?}")]
    TimedOut(Duration),
}

type ProgramOutput = (Option<i32>, Zeroizing<Vec<u8>>, Zeroizing<Vec<u8>>);

fn run_program_with_io(
    env: &Env,
    timeout: Duration,
    program: &str,
    args: &[&str],
    extra_env: &[(&str, &str)],
    stdin_bytes: Option<&[u8]>,
) -> Result<ProgramOutput, RunError> {
    let mut cmd = Command::new(program);
    cmd.args(args)
        .envs(&env.overrides)
        .envs(extra_env.iter().copied())
        .stdin(if stdin_bytes.is_some() {
            Stdio::piped()
        } else {
            Stdio::null()
        })
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    let mut child = cmd.spawn()?;
    if let Some(bytes) = stdin_bytes
        && let Some(mut stdin) = child.stdin.take()
    {
        let _ = stdin.write_all(bytes);
    }
    let stdout = drain(child.stdout.take());
    let stderr = drain(child.stderr.take());
    let deadline = Instant::now() + timeout;
    let status = loop {
        match child.try_wait() {
            Ok(Some(status)) => break status,
            Ok(None) if Instant::now() < deadline => thread::sleep(Duration::from_millis(10)),
            Ok(None) => {
                let _ = child.kill();
                let _ = child.wait();
                return Err(RunError::TimedOut(timeout));
            }
            Err(source) => return Err(RunError::Spawn(source)),
        }
    };
    let stdout = stdout.join().unwrap_or_default();
    let stderr = stderr.join().unwrap_or_default();
    Ok((status.code(), stdout, stderr))
}

fn parse_op_vaults(stdout: &[u8]) -> Result<Vec<VaultInfo>, String> {
    let text = std::str::from_utf8(stdout)
        .map_err(|_| "`op vault list` returned non-UTF-8 output".to_owned())?
        .trim();
    if text.is_empty() || text == "null" {
        return Ok(Vec::new());
    }
    let value: serde_json::Value = serde_json::from_str(text)
        .map_err(|err| format!("couldn't parse `op vault list --format=json` output: {err}"))?;
    let Some(items) = value.as_array() else {
        return Err("expected a JSON array from `op vault list --format=json`".to_owned());
    };
    let mut vaults = Vec::with_capacity(items.len());
    for item in items {
        let id = item
            .get("id")
            .and_then(serde_json::Value::as_str)
            .unwrap_or_default()
            .to_owned();
        let name = item
            .get("name")
            .and_then(serde_json::Value::as_str)
            .unwrap_or(&id)
            .to_owned();
        if !name.is_empty() || !id.is_empty() {
            vaults.push(VaultInfo { id, name });
        }
    }
    Ok(vaults)
}

/// On Windows, `file:///C:/Users/me/pw` names `C:/Users/me/pw`, as file URLs
/// do.
fn windows_drive_path(target: &str) -> Option<&str> {
    let path = target.strip_prefix('/')?;
    let bytes = path.as_bytes();
    let drive =
        bytes.len() >= 3 && bytes[0].is_ascii_alphabetic() && bytes[1] == b':' && bytes[2] == b'/';
    (cfg!(windows) && drive).then_some(path)
}

fn drain(pipe: Option<impl Read + Send + 'static>) -> thread::JoinHandle<Zeroizing<Vec<u8>>> {
    thread::spawn(move || {
        let mut out = Zeroizing::new(Vec::new());
        if let Some(mut pipe) = pipe {
            let _ = pipe.read_to_end(&mut out);
        }
        out
    })
}

fn text(bytes: Zeroizing<Vec<u8>>) -> Result<String, Problem> {
    String::from_utf8(bytes.to_vec()).map_err(|err| {
        // The rejected bytes are the secret, so they're wiped too.
        drop(Zeroizing::new(err.into_bytes()));
        Problem::NotUnicode
    })
}

/// Files and programs end their output with a newline that isn't part of
/// the secret.
fn without_newline(mut value: String) -> String {
    if value.ends_with('\n') {
        value.pop();
        if value.ends_with('\r') {
            value.pop();
        }
    }
    value
}

fn first_line(stderr: &[u8]) -> String {
    let text = String::from_utf8_lossy(stderr);
    let line = text
        .lines()
        .find(|line| !line.trim().is_empty())
        .unwrap_or("no error output");
    line.chars().take(300).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn reference(s: &str) -> SecretRef {
        SecretRef::new(s).unwrap()
    }

    fn file_reference(path: &std::path::Path) -> SecretRef {
        let path = path.to_str().unwrap().replace('\\', "/");
        let slash = if path.starts_with('/') { "" } else { "/" };
        reference(&format!("file://{slash}{path}"))
    }

    #[test]
    fn env_references_read_variables() {
        let resolver = Resolver::new(Env::process().set("SIETCH_TEST_PW", "hunter2"));
        let secret = resolver
            .resolve(&reference("env://SIETCH_TEST_PW"))
            .unwrap();
        assert_eq!(secret.expose_secret(), "hunter2");
        assert_eq!(format!("{secret:?}"), "Secret(…)");

        let err = resolver
            .resolve(&reference("env://SIETCH_TEST_UNSET_PW"))
            .unwrap_err();
        assert_eq!(
            err.to_string(),
            "can't read secret `env://SIETCH_TEST_UNSET_PW`: the environment variable `SIETCH_TEST_UNSET_PW` isn't set"
        );
    }

    #[test]
    fn file_references_read_files_without_their_last_newline() {
        let dir = tempfile::tempdir().unwrap();
        std::fs::write(dir.path().join("pw"), "s3cret\r\n").unwrap();
        std::fs::write(dir.path().join("empty"), "\n").unwrap();
        let home = dir.path().to_str().unwrap();
        let resolver = Resolver::new(Env::process().set("HOME", home));

        let absolute = file_reference(&dir.path().join("pw"));
        assert_eq!(
            resolver.resolve(&absolute).unwrap().expose_secret(),
            "s3cret"
        );
        assert_eq!(
            resolver
                .resolve(&reference("file://~/pw"))
                .unwrap()
                .expose_secret(),
            "s3cret"
        );

        let empty = resolver.resolve(&reference("file://~/empty")).unwrap_err();
        assert!(matches!(empty.problem, Problem::Empty), "{empty}");
        let missing = resolver.resolve(&reference("file://~/nope")).unwrap_err();
        assert!(
            missing
                .to_string()
                .starts_with("can't read secret `file://~/nope`: reading")
        );
        let relative = resolver.resolve(&reference("file://pw")).unwrap_err();
        assert!(
            matches!(relative.problem, Problem::RelativePath),
            "{relative}"
        );
    }

    #[test]
    fn unknown_schemes_say_what_is_built_in() {
        let err = Resolver::new(Env::process())
            .resolve(&reference("vault://kv/b2"))
            .unwrap_err();
        assert_eq!(
            err.to_string(),
            "can't read secret `vault://kv/b2`: there's no provider for `vault://` (built in: keychain, env, file, op, systemd-creds)"
        );
    }

    #[test]
    fn values_are_remembered_until_they_expire() {
        let dir = tempfile::tempdir().unwrap();
        let file = dir.path().join("pw");
        std::fs::write(&file, "first").unwrap();
        let start = Instant::now();
        let elapsed = Arc::new(Mutex::new(Duration::ZERO));
        let clock = elapsed.clone();
        let resolver = Resolver::new(Env::process())
            .with_ttl(Duration::from_secs(60))
            .with_clock(move || start + *clock.lock().unwrap());
        let pw = file_reference(&file);

        assert_eq!(resolver.resolve(&pw).unwrap().expose_secret(), "first");
        std::fs::write(&file, "second").unwrap();
        *elapsed.lock().unwrap() = Duration::from_secs(59);
        assert_eq!(resolver.resolve(&pw).unwrap().expose_secret(), "first");
        *elapsed.lock().unwrap() = Duration::from_secs(61);
        assert_eq!(resolver.resolve(&pw).unwrap().expose_secret(), "second");

        std::fs::write(&file, "third").unwrap();
        resolver.forget();
        assert_eq!(resolver.resolve(&pw).unwrap().expose_secret(), "third");
    }

    #[test]
    fn scrubs_secret_values_from_diagnostics() {
        let text = "error: invalid token ops_secret123 in request (also ops_secret123)";
        assert_eq!(
            scrub_secrets(text, &["ops_secret123", ""]),
            "error: invalid token [REDACTED] in request (also [REDACTED])"
        );
    }

    #[test]
    fn validates_credential_names() {
        assert!(validate_credential_name("1password-service-account").is_ok());
        assert!(validate_credential_name("gdrive_refresh.1").is_ok());
        assert!(validate_credential_name("").is_err());
        assert!(validate_credential_name("../escape").is_err());
        assert!(validate_credential_name("a/b").is_err());
    }
}
