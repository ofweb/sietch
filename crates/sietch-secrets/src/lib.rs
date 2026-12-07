//! Resolves secret references into memory.
//!
//! Config only holds references (`op://sietch/usb/password`); the values are
//! looked up when a job needs them, kept in memory for a short while so a
//! provider isn't asked on every file, and never written to disk. Errors name
//! the reference, never the value.
//!
//! Built in so far: `env://`, `file://`, `op://` (1Password, through `op read`
//! with a service account token) and `systemd-creds://`. The OS keychain
//! comes with each platform, and other schemes with plugins.

use std::{
    collections::{BTreeMap, HashMap},
    ffi::{OsStr, OsString},
    fmt,
    io::{self, Read},
    process::{Command, Stdio},
    sync::{Arc, Mutex},
    thread,
    time::{Duration, Instant},
};

use sietch_types::SecretRef;
use zeroize::Zeroizing;

/// A resolved secret. Its memory is wiped when the last copy is dropped, and
/// it never shows in `Debug` output or logs.
#[derive(Clone)]
pub struct Secret(Arc<Zeroizing<String>>);

impl Secret {
    /// A secret sietch made rather than looked up, like a password derived
    /// from the device key.
    pub fn new(value: String) -> Self {
        Self(Arc::new(Zeroizing::new(value)))
    }

    /// The value, for handing straight to whatever needs it.
    pub fn expose(&self) -> &str {
        &self.0
    }
}

impl fmt::Debug for Secret {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("Secret(…)")
    }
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

    fn var(&self, name: &str) -> Option<OsString> {
        self.overrides
            .get(OsStr::new(name))
            .cloned()
            .or_else(|| std::env::var_os(name))
    }

    fn home(&self) -> Option<OsString> {
        self.var("HOME").or_else(|| self.var("USERPROFILE"))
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
    #[error("there's no provider for `{0}://` (built in: env, file, op, systemd-creds)")]
    UnknownScheme(String),
    #[error("the environment variable `{0}` isn't set")]
    MissingVar(String),
    #[error("`file://` needs an absolute path or one starting with `~/`")]
    RelativePath,
    #[error("there's no home folder to expand `~` in (HOME isn't set)")]
    NoHome,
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
    #[error("the value isn't valid UTF-8")]
    NotUnicode,
    #[error("the value is empty")]
    Empty,
}

type Clock = Box<dyn Fn() -> Instant + Send + Sync>;

/// Resolves references, remembering values for a short while.
pub struct Resolver {
    env: Env,
    ttl: Duration,
    timeout: Duration,
    now: Clock,
    cache: Mutex<HashMap<SecretRef, (Instant, Secret)>>,
}

impl Resolver {
    pub fn new(env: Env) -> Self {
        Self {
            env,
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

    pub fn resolve(&self, reference: &SecretRef) -> Result<Secret, SecretError> {
        let now = (self.now)();
        if let Some((at, secret)) = self.cache().get(reference)
            && now.saturating_duration_since(*at) < self.ttl
        {
            return Ok(secret.clone());
        }
        // Not under the lock: a slow provider mustn't hold up other secrets.
        let secret = self.lookup(reference).map_err(|problem| SecretError {
            reference: reference.clone(),
            problem,
        })?;
        self.cache()
            .insert(reference.clone(), (now, secret.clone()));
        Ok(secret)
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

    fn lookup(&self, reference: &SecretRef) -> Result<Secret, Problem> {
        let target = reference
            .as_str()
            .split_once("://")
            .map(|(_, target)| target)
            .unwrap_or_default();
        let value = match reference.scheme() {
            "env" => self
                .env
                .var(target)
                .ok_or_else(|| Problem::MissingVar(target.to_owned()))?
                .into_string()
                .map_err(|_| Problem::NotUnicode)?,
            "file" => {
                let path = self.file_path(target)?;
                let bytes = Zeroizing::new(
                    std::fs::read(&path).map_err(|source| Problem::Read { path, source })?,
                );
                without_newline(text(bytes)?)
            }
            "op" => without_newline(text(
                self.run("op", &["read", "--no-newline", reference.as_str()])?,
            )?),
            "systemd-creds" => without_newline(text(self.run("systemd-creds", &["cat", target])?)?),
            other => return Err(Problem::UnknownScheme(other.to_owned())),
        };
        if value.is_empty() {
            return Err(Problem::Empty);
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

    /// Runs a provider's program and returns what it printed. Only its
    /// error output goes into messages; what it printed may be the secret.
    fn run(&self, program: &'static str, args: &[&str]) -> Result<Zeroizing<Vec<u8>>, Problem> {
        let mut child = Command::new(program)
            .args(args)
            .envs(&self.env.overrides)
            .stdin(Stdio::null())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()
            .map_err(|source| Problem::Spawn { program, source })?;
        let stdout = drain(child.stdout.take());
        let stderr = drain(child.stderr.take());
        let deadline = Instant::now() + self.timeout;
        let status = loop {
            match child.try_wait() {
                Ok(Some(status)) => break status,
                Ok(None) if Instant::now() < deadline => thread::sleep(Duration::from_millis(10)),
                Ok(None) => {
                    let _ = child.kill();
                    let _ = child.wait();
                    // The readers are left to finish on their own: anything
                    // the program started may still hold its output open.
                    return Err(Problem::TimedOut {
                        program,
                        timeout: self.timeout,
                    });
                }
                Err(source) => return Err(Problem::Spawn { program, source }),
            }
        };
        let stdout = stdout.join().unwrap_or_default();
        let stderr = stderr.join().unwrap_or_default();
        if status.success() {
            Ok(stdout)
        } else {
            Err(Problem::Failed {
                program,
                status: status.to_string(),
                stderr: first_line(&stderr),
            })
        }
    }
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

    /// The `file://` reference for a path on this platform: `file:///tmp/pw`,
    /// or `file:///C:/Users/me/pw` on Windows.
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
        assert_eq!(secret.expose(), "hunter2");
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
        assert_eq!(resolver.resolve(&absolute).unwrap().expose(), "s3cret");
        assert_eq!(
            resolver
                .resolve(&reference("file://~/pw"))
                .unwrap()
                .expose(),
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
            "can't read secret `vault://kv/b2`: there's no provider for `vault://` (built in: env, file, op, systemd-creds)"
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

        assert_eq!(resolver.resolve(&pw).unwrap().expose(), "first");
        std::fs::write(&file, "second").unwrap();
        *elapsed.lock().unwrap() = Duration::from_secs(59);
        assert_eq!(resolver.resolve(&pw).unwrap().expose(), "first");
        *elapsed.lock().unwrap() = Duration::from_secs(61);
        assert_eq!(resolver.resolve(&pw).unwrap().expose(), "second");

        std::fs::write(&file, "third").unwrap();
        resolver.forget();
        assert_eq!(resolver.resolve(&pw).unwrap().expose(), "third");
    }
}
