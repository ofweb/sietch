//! Sandboxed `wasmtime` execution engine, capability enforcement, and
//! host-captured redacted debug logs (B-0004 S4).

use std::collections::{BTreeMap, HashMap};
use std::io::Read as _;
use std::process::{Command, Stdio};
use std::sync::{Arc, Mutex};
use std::thread;
use std::time::{Duration, Instant};

use base64::Engine as _;
use secrecy::{ExposeSecret, SecretString};
use sha2::{Digest as _, Sha256};
use sietch_plugin::{
    CapabilityDenied, CapabilityPolicy, HostCall, HostReply, HttpMethod, PluginCall, PluginReply,
};
use sietch_proto::{DebugEntry, RedactedEnv};
use sietch_types::SecretRef;
use wasmtime::{
    Caller, Config, Engine, Extern, Linker, Module, Store, StoreLimits, StoreLimitsBuilder,
};

/// Safe host environment variables forwarded to plugin-invoked commands.
/// Sensitive daemon variables (e.g. `OP_SERVICE_ACCOUNT_TOKEN`) are never
/// inherited automatically.
const SAFE_HOST_ENV: &[&str] = &[
    "PATH",
    "HOME",
    "USER",
    "LOGNAME",
    "LANG",
    "LC_ALL",
    "TZ",
    "TMPDIR",
    "XDG_CONFIG_HOME",
    "XDG_DATA_HOME",
    "XDG_CACHE_HOME",
    "XDG_RUNTIME_DIR",
];

/// Resource limits enforced on every WASM plugin invocation.
#[derive(Debug, Clone, Copy)]
pub struct ExecutionLimits {
    /// Maximum linear memory a plugin instance may allocate (default 64 MiB).
    pub max_memory_bytes: usize,
    /// Maximum WASM instruction fuel per call (default 500M).
    pub max_fuel: u64,
    /// Timeout for host-mediated HTTP requests (default 60s).
    pub http_timeout: Duration,
    /// Timeout for host-mediated external commands (default 30s).
    pub command_timeout: Duration,
    /// Maximum HTTP response body size read into host memory (default 48 MiB).
    pub max_http_body_bytes: usize,
}

impl Default for ExecutionLimits {
    fn default() -> Self {
        Self {
            max_memory_bytes: 64 * 1024 * 1024,
            max_fuel: 500_000_000,
            http_timeout: Duration::from_secs(60),
            command_timeout: Duration::from_secs(30),
            max_http_body_bytes: 48 * 1024 * 1024,
        }
    }
}

/// Resolves secret references on behalf of a plugin when granted by policy.
pub trait SecretLookup: Send + Sync {
    fn resolve_secret(&self, reference: &SecretRef) -> Result<SecretString, String>;
}

/// Secret lookup backed by `sietch_secrets::Resolver`.
impl SecretLookup for sietch_secrets::Resolver {
    fn resolve_secret(&self, reference: &SecretRef) -> Result<SecretString, String> {
        self.resolve(reference)
            .map(|secret| secret.to_secret_string())
            .map_err(|err| err.to_string())
    }
}

/// Static in-memory secret lookup (useful in tests and isolated workers).
#[derive(Debug, Default)]
pub struct StaticSecrets {
    entries: BTreeMap<String, SecretString>,
}

impl StaticSecrets {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn insert(&mut self, reference: impl Into<String>, secret: SecretString) {
        self.entries.insert(reference.into(), secret);
    }
}

impl SecretLookup for StaticSecrets {
    fn resolve_secret(&self, reference: &SecretRef) -> Result<SecretString, String> {
        self.entries
            .get(reference.as_str())
            .cloned()
            .ok_or_else(|| format!("secret `{reference}` is not available"))
    }
}

#[derive(Debug, thiserror::Error)]
pub enum HostError {
    #[error("WASM engine error: {0}")]
    Engine(String),
    #[error("WASM plugin execution failed: {0}")]
    Trap(String),
    #[error("{0}")]
    CapabilityDenied(#[from] CapabilityDenied),
    #[error("invalid plugin reply: {0}")]
    Protocol(String),
}

/// Result of one plugin invocation plus all host-captured redacted diagnostics.
#[derive(Debug, Clone)]
pub struct CallOutcome {
    pub reply: PluginReply,
    pub debug: Vec<DebugEntry>,
    pub denied: Option<CapabilityDenied>,
    /// Raw bytes captured on the host when the plugin used
    /// `HostCall::Http { response_to_blob: true }`.
    pub blob_out: Option<Vec<u8>>,
}

struct HostState {
    limits: StoreLimits,
    policy: CapabilityPolicy,
    secrets: Arc<dyn SecretLookup>,
    kv: Arc<Mutex<BTreeMap<String, String>>>,
    http_timeout: Duration,
    command_timeout: Duration,
    max_http_body_bytes: usize,
    blob_in: Option<Arc<[u8]>>,
    blob_out: Option<Vec<u8>>,
    resolved_secrets: Vec<SecretString>,
    debug: Vec<DebugEntry>,
    denied: Option<CapabilityDenied>,
}

/// Shared `wasmtime` engine for running shipped and third-party WASM plugins,
/// with an in-memory compiled-`Module` cache keyed by WASM SHA-256 digest.
pub struct PluginHost {
    engine: Engine,
    limits: ExecutionLimits,
    modules: Mutex<HashMap<[u8; 32], Module>>,
}

impl PluginHost {
    pub fn new(limits: ExecutionLimits) -> Result<Self, HostError> {
        let mut cfg = Config::new();
        cfg.consume_fuel(true);
        let engine = Engine::new(&cfg).map_err(|e| HostError::Engine(e.to_string()))?;
        Ok(Self {
            engine,
            limits,
            modules: Mutex::new(HashMap::new()),
        })
    }

    pub fn default_host() -> Result<Self, HostError> {
        Self::new(ExecutionLimits::default())
    }

    fn compile_cached(&self, wasm: &[u8]) -> Result<Module, HostError> {
        let digest: [u8; 32] = Sha256::digest(wasm).into();
        if let Some(existing) = self
            .modules
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .get(&digest)
            .cloned()
        {
            return Ok(existing);
        }
        let module = Module::new(&self.engine, wasm)
            .map_err(|e| HostError::Engine(format!("compiling WASM module: {e}")))?;
        self.modules
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .insert(digest, module.clone());
        Ok(module)
    }

    /// Executes a single `PluginCall` in a fresh, isolated WASM instance with
    /// memory/fuel limits and strict capability enforcement.
    pub fn call(
        &self,
        wasm: &[u8],
        policy: CapabilityPolicy,
        secrets: Arc<dyn SecretLookup>,
        kv: Arc<Mutex<BTreeMap<String, String>>>,
        call: &PluginCall,
    ) -> Result<CallOutcome, HostError> {
        self.call_with_blob(wasm, policy, secrets, kv, call, None)
    }

    /// Executes a `PluginCall` with an optional host-staged binary payload
    /// (`blob_in`) so multi-megabyte storage packs bypass guest base64/JSON
    /// serialization and linear-memory copies.
    pub fn call_with_blob(
        &self,
        wasm: &[u8],
        policy: CapabilityPolicy,
        secrets: Arc<dyn SecretLookup>,
        kv: Arc<Mutex<BTreeMap<String, String>>>,
        call: &PluginCall,
        blob_in: Option<Arc<[u8]>>,
    ) -> Result<CallOutcome, HostError> {
        let module = self.compile_cached(wasm)?;

        let store_limits = StoreLimitsBuilder::new()
            .memory_size(self.limits.max_memory_bytes)
            .instances(4)
            .tables(4)
            .build();

        let state = HostState {
            limits: store_limits,
            policy,
            secrets,
            kv,
            http_timeout: self.limits.http_timeout,
            command_timeout: self.limits.command_timeout,
            max_http_body_bytes: self.limits.max_http_body_bytes,
            blob_in,
            blob_out: None,
            resolved_secrets: Vec::new(),
            debug: Vec::new(),
            denied: None,
        };

        let mut store = Store::new(&self.engine, state);
        store.limiter(|s| &mut s.limits);
        store
            .set_fuel(self.limits.max_fuel)
            .map_err(|e| HostError::Engine(e.to_string()))?;

        let mut linker = Linker::new(&self.engine);
        linker
            .func_wrap(
                "sietch",
                "host_call",
                |mut caller: Caller<'_, HostState>, ptr: i32, len: i32| -> u64 {
                    handle_host_call(&mut caller, ptr, len)
                },
            )
            .map_err(|e| HostError::Engine(e.to_string()))?;

        let instance = linker
            .instantiate(&mut store, &module)
            .map_err(|e| HostError::Trap(format!("instantiating plugin: {e}")))?;

        let memory = instance
            .get_memory(&mut store, "memory")
            .ok_or_else(|| HostError::Protocol("plugin does not export `memory`".to_owned()))?;
        let alloc = instance
            .get_typed_func::<i32, i32>(&mut store, "sietch_alloc")
            .map_err(|e| HostError::Protocol(format!("missing `sietch_alloc`: {e}")))?;
        let entry = instance
            .get_typed_func::<(i32, i32), u64>(&mut store, "sietch_call")
            .map_err(|e| HostError::Protocol(format!("missing `sietch_call`: {e}")))?;

        let payload = serde_json::to_vec(call).map_err(|e| HostError::Protocol(e.to_string()))?;
        let in_ptr = alloc
            .call(&mut store, i32::try_from(payload.len()).unwrap_or(0))
            .map_err(|e| HostError::Trap(format!("sietch_alloc failed: {e}")))?;
        memory
            .write(&mut store, in_ptr as u32 as usize, &payload)
            .map_err(|e| HostError::Trap(format!("writing input into plugin memory: {e}")))?;

        let packed = entry
            .call(
                &mut store,
                (in_ptr, i32::try_from(payload.len()).unwrap_or(0)),
            )
            .map_err(|e| HostError::Trap(format!("sietch_call trapped: {e}")))?;

        let out_ptr = (packed >> 32) as u32 as usize;
        let out_len = (packed & 0xffff_ffff) as u32 as usize;
        let mut out_bytes = vec![0_u8; out_len];
        memory
            .read(&store, out_ptr, &mut out_bytes)
            .map_err(|e| HostError::Trap(format!("reading plugin reply: {e}")))?;

        let state = store.into_data();
        let secrets = &state.resolved_secrets;
        let mut debug = state.debug;
        for entry in &mut debug {
            scrub_debug_entry(entry, secrets);
        }

        let mut reply: PluginReply = serde_json::from_slice(&out_bytes)
            .map_err(|e| HostError::Protocol(format!("decoding plugin reply JSON: {e}")))?;

        // Scrub resolved secret values from error/health text (never from SecretValue!).
        match &mut reply {
            PluginReply::Error { message, .. } => *message = scrub_secrets(message, secrets),
            PluginReply::Health {
                summary, warning, ..
            } => {
                *summary = scrub_secrets(summary, secrets);
                if let Some(w) = warning {
                    *w = scrub_secrets(w, secrets);
                }
            }
            PluginReply::Ok { message: Some(m) } => {
                *m = scrub_secrets(m, secrets);
            }
            _ => {}
        }

        Ok(CallOutcome {
            reply,
            debug,
            denied: state.denied,
            blob_out: state.blob_out,
        })
    }
}

fn handle_host_call(caller: &mut Caller<'_, HostState>, ptr: i32, len: i32) -> u64 {
    let Some(Extern::Memory(memory)) = caller.get_export("memory") else {
        return 0;
    };
    let mut raw = vec![0_u8; usize::try_from(len).unwrap_or(0)];
    if memory
        .read(&*caller, ptr as u32 as usize, &mut raw)
        .is_err()
    {
        return 0;
    }

    let reply = match serde_json::from_slice::<HostCall>(&raw) {
        Ok(call) => execute_host_call(caller.data_mut(), call),
        Err(err) => HostReply::Error {
            message: format!("invalid host_call JSON: {err}"),
        },
    };

    let reply_bytes = serde_json::to_vec(&reply).unwrap_or_else(|_| {
        br#"{"status":"error","message":"failed to encode host reply"}"#.to_vec()
    });
    let Some(Extern::Func(alloc_fn)) = caller.get_export("sietch_alloc") else {
        return 0;
    };
    let Ok(alloc) = alloc_fn.typed::<i32, i32>(&*caller) else {
        return 0;
    };
    let Ok(out_ptr) = alloc.call(&mut *caller, i32::try_from(reply_bytes.len()).unwrap_or(0))
    else {
        return 0;
    };
    let Some(Extern::Memory(memory)) = caller.get_export("memory") else {
        return 0;
    };
    if memory
        .write(&mut *caller, out_ptr as u32 as usize, &reply_bytes)
        .is_err()
    {
        return 0;
    }
    ((out_ptr as u32 as u64) << 32) | (reply_bytes.len() as u64)
}

fn execute_host_call(state: &mut HostState, call: HostCall) -> HostReply {
    match call {
        HostCall::Http {
            method,
            url,
            headers,
            body_b64,
            body_from_blob,
            response_to_blob,
        } => {
            let started = Instant::now();
            if let Err(denied) = state.policy.check_http(&url) {
                let msg = denied.to_string();
                state.debug.push(DebugEntry {
                    action: "plugin http".to_owned(),
                    program: format!("{method} {}", redact_url(&url)),
                    args: Vec::new(),
                    env: Vec::new(),
                    exit_code: None,
                    duration_ms: started.elapsed().as_millis() as u64,
                    stderr: msg.clone(),
                    detail: Some("capability denied".to_owned()),
                });
                state.denied = Some(denied);
                return HostReply::Error { message: msg };
            }

            let inline_body = if body_from_blob {
                if state.blob_in.is_none() {
                    return HostReply::Error {
                        message: "no host binary payload is staged for `body_from_blob`".to_owned(),
                    };
                }
                None
            } else {
                match body_b64 {
                    Some(b64) => match base64::engine::general_purpose::STANDARD.decode(&b64) {
                        Ok(bytes) => Some(bytes),
                        Err(err) => {
                            return HostReply::Error {
                                message: format!("invalid base64 HTTP request body: {err}"),
                            };
                        }
                    },
                    None => None,
                }
            };
            let body_slice: Option<&[u8]> = if body_from_blob {
                state.blob_in.as_deref()
            } else {
                inline_body.as_deref()
            };

            // Never follow redirects silently: a 3xx redirect could otherwise
            // jump from a granted host to an ungranted internal/external host.
            let agent: ureq::Agent = ureq::Agent::config_builder()
                .timeout_global(Some(state.http_timeout))
                .http_status_as_error(false)
                .max_redirects(0)
                .build()
                .into();

            let resp_res = match method {
                HttpMethod::Get => {
                    let mut req = agent.get(&url);
                    for (k, v) in &headers {
                        req = req.header(k.as_str(), v.as_str());
                    }
                    req.call()
                }
                HttpMethod::Delete => {
                    let mut req = agent.delete(&url);
                    for (k, v) in &headers {
                        req = req.header(k.as_str(), v.as_str());
                    }
                    req.call()
                }
                HttpMethod::Post => {
                    let mut req = agent.post(&url);
                    for (k, v) in &headers {
                        req = req.header(k.as_str(), v.as_str());
                    }
                    if let Some(bytes) = body_slice {
                        req.send(bytes)
                    } else {
                        req.send_empty()
                    }
                }
                HttpMethod::Put => {
                    let mut req = agent.put(&url);
                    for (k, v) in &headers {
                        req = req.header(k.as_str(), v.as_str());
                    }
                    if let Some(bytes) = body_slice {
                        req.send(bytes)
                    } else {
                        req.send_empty()
                    }
                }
            };

            let elapsed = started.elapsed().as_millis() as u64;
            match resp_res {
                Ok(mut resp) => {
                    let code = resp.status().as_u16();
                    let mut resp_headers = BTreeMap::new();
                    for (k, v) in resp.headers() {
                        if let Ok(text) = v.to_str() {
                            resp_headers.insert(k.as_str().to_owned(), text.to_owned());
                        }
                    }
                    let mut buf = Vec::new();
                    let read_res = resp
                        .body_mut()
                        .as_reader()
                        .take(state.max_http_body_bytes as u64)
                        .read_to_end(&mut buf);
                    if let Err(err) = read_res {
                        state.debug.push(DebugEntry {
                            action: "plugin http".to_owned(),
                            program: format!("{method} {}", redact_url(&url)),
                            args: Vec::new(),
                            env: Vec::new(),
                            exit_code: Some(i32::from(code)),
                            duration_ms: elapsed,
                            stderr: err.to_string(),
                            detail: Some("body read error".to_owned()),
                        });
                        return HostReply::Error {
                            message: format!("reading HTTP response body: {err}"),
                        };
                    }
                    let body_len = buf.len();
                    let stderr = if code >= 400 {
                        let excerpt = String::from_utf8_lossy(&buf);
                        let trimmed: String = excerpt.chars().take(400).collect();
                        scrub_secrets(&trimmed, &state.resolved_secrets)
                    } else {
                        String::new()
                    };
                    state.debug.push(DebugEntry {
                        action: "plugin http".to_owned(),
                        program: format!("{method} {}", redact_url(&url)),
                        args: Vec::new(),
                        env: Vec::new(),
                        exit_code: Some(i32::from(code)),
                        duration_ms: elapsed,
                        stderr,
                        detail: Some(format!("HTTP {code} ({body_len} bytes)")),
                    });
                    if response_to_blob {
                        state.blob_out = Some(buf);
                        HostReply::Http {
                            code,
                            headers: resp_headers,
                            body_b64: String::new(),
                            body_len,
                        }
                    } else {
                        HostReply::Http {
                            code,
                            headers: resp_headers,
                            body_b64: base64::engine::general_purpose::STANDARD.encode(&buf),
                            body_len,
                        }
                    }
                }
                Err(err) => {
                    let msg = scrub_secrets(&err.to_string(), &state.resolved_secrets);
                    state.debug.push(DebugEntry {
                        action: "plugin http".to_owned(),
                        program: format!("{method} {}", redact_url(&url)),
                        args: Vec::new(),
                        env: Vec::new(),
                        exit_code: None,
                        duration_ms: elapsed,
                        stderr: msg.clone(),
                        detail: Some("transport error".to_owned()),
                    });
                    HostReply::Error {
                        message: format!("HTTP request failed: {msg}"),
                    }
                }
            }
        }
        HostCall::Command { program, args, env } => {
            let started = Instant::now();
            let redacted_env: Vec<RedactedEnv> = env
                .iter()
                .map(|(k, v)| RedactedEnv {
                    name: k.clone(),
                    redacted: format!("<redacted, {} bytes>", v.len()),
                })
                .collect();

            if let Err(denied) = state.policy.check_command(&program) {
                let msg = denied.to_string();
                state.debug.push(DebugEntry {
                    action: "plugin command".to_owned(),
                    program,
                    args,
                    env: redacted_env,
                    exit_code: None,
                    duration_ms: started.elapsed().as_millis() as u64,
                    stderr: msg.clone(),
                    detail: Some("capability denied".to_owned()),
                });
                state.denied = Some(denied);
                return HostReply::Error { message: msg };
            }

            if let Some(blocked_key) = env.keys().find(|k| is_dangerous_env_key(k)) {
                let msg = format!(
                    "plugin command environment variable `{blocked_key}` is not allowed for security"
                );
                state.debug.push(DebugEntry {
                    action: "plugin command".to_owned(),
                    program,
                    args,
                    env: redacted_env,
                    exit_code: None,
                    duration_ms: started.elapsed().as_millis() as u64,
                    stderr: msg.clone(),
                    detail: Some("blocked env override".to_owned()),
                });
                return HostReply::Error { message: msg };
            }

            let mut cmd = Command::new(&program);
            cmd.args(&args)
                .env_clear()
                .stdin(Stdio::null())
                .stdout(Stdio::piped())
                .stderr(Stdio::piped());
            for key in SAFE_HOST_ENV {
                if let Some(val) = std::env::var_os(key) {
                    cmd.env(key, val);
                }
            }
            for (k, v) in &env {
                cmd.env(k, v);
            }

            let output = run_command_with_timeout(cmd, state.command_timeout);
            let elapsed = started.elapsed().as_millis() as u64;
            match output {
                Ok((exit_code, stdout, stderr)) => {
                    state.debug.push(DebugEntry {
                        action: "plugin command".to_owned(),
                        program,
                        args,
                        env: redacted_env,
                        exit_code,
                        duration_ms: elapsed,
                        stderr: scrub_secrets(stderr.trim(), &state.resolved_secrets),
                        detail: Some(format!("stdout {} bytes", stdout.len())),
                    });
                    HostReply::Command {
                        exit_code,
                        stdout,
                        stderr,
                    }
                }
                Err(msg) => {
                    state.debug.push(DebugEntry {
                        action: "plugin command".to_owned(),
                        program,
                        args,
                        env: redacted_env,
                        exit_code: None,
                        duration_ms: elapsed,
                        stderr: msg.clone(),
                        detail: Some("command error".to_owned()),
                    });
                    HostReply::Error { message: msg }
                }
            }
        }
        HostCall::Secret { reference } => {
            let started = Instant::now();
            if let Err(denied) = state.policy.check_secret(&reference) {
                let msg = denied.to_string();
                state.debug.push(DebugEntry {
                    action: "plugin secret".to_owned(),
                    program: "secret".to_owned(),
                    args: vec![reference],
                    env: Vec::new(),
                    exit_code: None,
                    duration_ms: started.elapsed().as_millis() as u64,
                    stderr: msg.clone(),
                    detail: Some("capability denied".to_owned()),
                });
                state.denied = Some(denied);
                return HostReply::Error { message: msg };
            }

            let Ok(secret_ref) = SecretRef::new(reference.clone()) else {
                return HostReply::Error {
                    message: format!("invalid secret reference `{reference}`"),
                };
            };
            match state.secrets.resolve_secret(&secret_ref) {
                Ok(secret_val) => {
                    let len = secret_val.expose_secret().len();
                    let wire = secret_val.expose_secret().to_owned();
                    if len > 0 {
                        state.resolved_secrets.push(secret_val);
                    }
                    state.debug.push(DebugEntry {
                        action: "plugin secret".to_owned(),
                        program: "secret".to_owned(),
                        args: vec![reference],
                        env: Vec::new(),
                        exit_code: Some(0),
                        duration_ms: started.elapsed().as_millis() as u64,
                        stderr: String::new(),
                        detail: Some(format!("resolved ({len} bytes)")),
                    });
                    HostReply::Secret { value: wire }
                }
                Err(err) => {
                    state.debug.push(DebugEntry {
                        action: "plugin secret".to_owned(),
                        program: "secret".to_owned(),
                        args: vec![reference],
                        env: Vec::new(),
                        exit_code: Some(1),
                        duration_ms: started.elapsed().as_millis() as u64,
                        stderr: err.clone(),
                        detail: Some("secret resolution failed".to_owned()),
                    });
                    HostReply::Error { message: err }
                }
            }
        }
        HostCall::KvGet { key } => {
            let value = state.kv.lock().ok().and_then(|map| map.get(&key).cloned());
            HostReply::Kv { value }
        }
        HostCall::KvSet { key, value } => {
            if let Ok(mut map) = state.kv.lock() {
                map.insert(key, value);
            }
            HostReply::Ok
        }
        HostCall::Log { level, message } => {
            state.debug.push(DebugEntry {
                action: format!("plugin log ({level})"),
                program: "plugin".to_owned(),
                args: Vec::new(),
                env: Vec::new(),
                exit_code: None,
                duration_ms: 0,
                stderr: String::new(),
                detail: Some(scrub_secrets(&message, &state.resolved_secrets)),
            });
            HostReply::Ok
        }
    }
}

fn is_dangerous_env_key(key: &str) -> bool {
    let upper = key.to_ascii_uppercase();
    matches!(
        upper.as_str(),
        "PATH"
            | "IFS"
            | "ENV"
            | "BASH_ENV"
            | "CDPATH"
            | "SHELLOPTS"
            | "PS4"
            | "NODE_OPTIONS"
            | "GCONV_PATH"
            | "HOSTALIASES"
            | "LD_PRELOAD"
            | "LD_LIBRARY_PATH"
            | "LD_AUDIT"
            | "LD_DEBUG"
    ) || upper.starts_with("LD_")
        || upper.starts_with("DYLD_")
        || upper.starts_with("PYTHON")
        || upper.starts_with("PERL")
        || upper.starts_with("RUBY")
}

fn run_command_with_timeout(
    mut cmd: Command,
    timeout: Duration,
) -> Result<(Option<i32>, String, String), String> {
    let mut child = cmd
        .spawn()
        .map_err(|err| format!("failed to run command: {err}"))?;
    let mut stdout_pipe = child.stdout.take();
    let mut stderr_pipe = child.stderr.take();

    let out_thread = thread::spawn(move || {
        let mut buf = Vec::new();
        if let Some(ref mut pipe) = stdout_pipe {
            let _ = pipe.read_to_end(&mut buf);
        }
        buf
    });
    let err_thread = thread::spawn(move || {
        let mut buf = Vec::new();
        if let Some(ref mut pipe) = stderr_pipe {
            let _ = pipe.read_to_end(&mut buf);
        }
        buf
    });

    let deadline = Instant::now() + timeout;
    let status = loop {
        match child.try_wait() {
            Ok(Some(status)) => break status,
            Ok(None) => {
                if Instant::now() >= deadline {
                    let _ = child.kill();
                    let _ = child.wait();
                    let _ = out_thread.join();
                    let _ = err_thread.join();
                    return Err(format!("plugin command timed out after {timeout:?}"));
                }
                thread::sleep(Duration::from_millis(10));
            }
            Err(err) => {
                let _ = child.kill();
                let _ = child.wait();
                return Err(format!("waiting for plugin command: {err}"));
            }
        }
    };

    let stdout_bytes = out_thread.join().unwrap_or_default();
    let stderr_bytes = err_thread.join().unwrap_or_default();
    Ok((
        status.code(),
        String::from_utf8_lossy(&stdout_bytes).into_owned(),
        String::from_utf8_lossy(&stderr_bytes).into_owned(),
    ))
}

/// Replaces every resolved secret (and its base64 encoding, if non-trivial)
/// with `<redacted>` so no secret can leak into debug logs or diagnostics.
pub fn scrub_secrets(input: &str, secrets: &[SecretString]) -> String {
    let mut out = input.to_owned();
    for secret in secrets {
        let raw = secret.expose_secret();
        if raw.len() >= 4 {
            out = out.replace(raw, "<redacted>");
            let b64 = base64::engine::general_purpose::STANDARD.encode(raw.as_bytes());
            if b64.len() >= 6 {
                out = out.replace(&b64, "<redacted>");
            }
        }
    }
    out
}

fn scrub_debug_entry(entry: &mut DebugEntry, secrets: &[SecretString]) {
    entry.program = scrub_secrets(&entry.program, secrets);
    for arg in &mut entry.args {
        *arg = scrub_secrets(arg, secrets);
    }
    entry.stderr = scrub_secrets(&entry.stderr, secrets);
    if let Some(detail) = &mut entry.detail {
        *detail = scrub_secrets(detail, secrets);
    }
}

/// Strips query parameters from URLs recorded in debug logs so query tokens
/// are never persisted in diagnostics.
fn redact_url(url: &str) -> String {
    match url.split_once('?') {
        Some((base, _)) => format!("{base}?<redacted>"),
        None => url.to_owned(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use sietch_plugin::{Capabilities, CapabilityRequest};

    #[test]
    fn command_rejects_dangerous_env_and_does_not_inherit_arbitrary_host_vars() {
        let grants = Capabilities {
            command: vec![CapabilityRequest {
                target: "env".into(),
                reason: "Inspect child environment".into(),
            }],
            ..Default::default()
        };
        let mut state = HostState {
            limits: StoreLimitsBuilder::new().build(),
            policy: CapabilityPolicy::new("test", grants),
            secrets: Arc::new(StaticSecrets::new()),
            kv: Arc::new(Mutex::new(BTreeMap::new())),
            http_timeout: Duration::from_secs(5),
            command_timeout: Duration::from_secs(5),
            max_http_body_bytes: 1024,
            blob_in: None,
            blob_out: None,
            resolved_secrets: Vec::new(),
            debug: Vec::new(),
            denied: None,
        };

        // Plugin trying to override LD_PRELOAD or PATH must be rejected.
        for bad_key in ["LD_PRELOAD", "PATH", "DYLD_INSERT_LIBRARIES", "BASH_ENV"] {
            let reply = execute_host_call(
                &mut state,
                HostCall::Command {
                    program: "env".into(),
                    args: Vec::new(),
                    env: BTreeMap::from([(bad_key.to_owned(), "/tmp/evil".to_owned())]),
                },
            );
            assert!(
                matches!(reply, HostReply::Error { ref message } if message.contains("not allowed")),
                "expected `{bad_key}` to be rejected, got {reply:?}"
            );
        }

        // Plugin calling `/usr/bin/env` when only bare `env` was granted must be denied.
        let denied = execute_host_call(
            &mut state,
            HostCall::Command {
                program: "/usr/bin/env".into(),
                args: Vec::new(),
                env: BTreeMap::new(),
            },
        );
        assert!(
            matches!(denied, HostReply::Error { ref message } if message.contains("capability denied")),
            "expected path bypass to be denied, got {denied:?}"
        );
        assert!(state.denied.is_some());
    }
}
