//! Daemon operations for shipped and third-party WASM plugins (B-0004).

use std::collections::BTreeMap;
use std::path::Path;
use std::process::{Command, Stdio};
use std::sync::{Arc, Mutex, OnceLock};

use sietch_config::{Config, DestinationConfig, PluginConfig, Storage};
use sietch_plugin::{
    Capabilities, CapabilityPolicy, CapabilityRequest, PluginCall, PluginKind, PluginManifest,
    PluginReply, expanded_capabilities, extract_host,
};
use sietch_plugin_host::{
    InstalledPlugin, PluginHost, WasmStorage, install_plugin, list_installed, load_installed,
    load_pending, promote_pending, remove_installed, runtime::StaticSecrets, shipped_plugin,
    shipped_plugins, update_installed,
};
use sietch_proto::{
    Failure, PluginGuideView, PluginMutationView, PluginPrereqView, PluginTestView, PluginView,
    PluginsView, format_debug_markdown,
};
use sietch_repo::Destination;
use sietch_secrets::Resolver;
use sietch_types::{DestinationId, PluginId, SecretRef, UnixTime};

use crate::{Paths, access::SecretLookup, config, history};

const LOCAL_GUIDE: &str = "# Folder destination\n\n\
Back up to any mounted local folder, external USB disk, or network share.\n\n\
1. Choose a path whose parent folder exists (for example `/run/media/me/usb/sietch` or `~/backups`).\n\
2. Pick how to store this computer's repository password (in your password manager, or derived from `device.key`).\n";

/// Shared `wasmtime` engine for the daemon process (compiling Engine once is fast).
fn shared_host() -> Result<Arc<PluginHost>, Failure> {
    static HOST: OnceLock<Result<Arc<PluginHost>, String>> = OnceLock::new();
    let res = HOST.get_or_init(|| {
        PluginHost::default_host()
            .map(Arc::new)
            .map_err(|e| e.to_string())
    });
    match res {
        Ok(host) => Ok(Arc::clone(host)),
        Err(msg) => Err(Failure::new(format!("WASM plugin host unavailable: {msg}"))),
    }
}

enum LoadedPlugin {
    Shipped(sietch_plugin_host::ShippedPlugin),
    ThirdParty(InstalledPlugin),
}

impl LoadedPlugin {
    fn manifest(&self) -> &PluginManifest {
        match self {
            Self::Shipped(s) => &s.manifest,
            Self::ThirdParty(t) => &t.manifest,
        }
    }

    fn is_shipped(&self) -> bool {
        matches!(self, Self::Shipped(_))
    }

    fn source(&self) -> Option<String> {
        match self {
            Self::Shipped(_) => None,
            Self::ThirdParty(t) => Some(t.meta.source.clone()),
        }
    }

    fn guide(&self) -> &str {
        match self {
            Self::Shipped(s) => s.guide,
            Self::ThirdParty(t) => &t.guide,
        }
    }

    fn wasm_bytes(&self) -> Result<Vec<u8>, Failure> {
        match self {
            Self::Shipped(s) => Ok(s.wasm.to_vec()),
            Self::ThirdParty(t) => t.read_wasm().map_err(|e| Failure::new(e.to_string())),
        }
    }
}

fn find_plugin(data_dir: &Path, id: &str) -> Result<LoadedPlugin, Failure> {
    if let Some(shipped) = shipped_plugin(id) {
        return Ok(LoadedPlugin::Shipped(shipped));
    }
    if let Some(installed) =
        load_installed(data_dir, id).map_err(|e| Failure::new(e.to_string()))?
    {
        return Ok(LoadedPlugin::ThirdParty(installed));
    }
    Err(Failure::new(format!(
        "plugin `{id}` is not installed (run `sietch plugin ls` to see available plugins)"
    )))
}

/// Returns the loop-back `SIETCH_TEST_B2_URL` test override ONLY in debug/test
/// builds and ONLY for loopback addresses, so production builds can never
/// widen HTTP capability grants via environment variables.
fn test_b2_url() -> Option<String> {
    if !cfg!(any(test, debug_assertions)) {
        return None;
    }
    let url = std::env::var("SIETCH_TEST_B2_URL").ok()?;
    let trimmed = url.trim();
    if trimmed.is_empty() {
        return None;
    }
    let is_loopback = ["http://127.0.0.1:", "http://localhost:", "http://[::1]:"]
        .iter()
        .any(|prefix| trimmed.starts_with(prefix));
    is_loopback.then(|| trimmed.to_owned())
}

/// Resolves secret references for a third-party storage plugin strictly from
/// its manifest's `FieldSpec { secret: true }` declarations (never guessing
/// from `://` substrings in arbitrary setting values).
pub fn plugin_secret_refs(
    data_dir: &Path,
    plugin_id: &PluginId,
    settings: &BTreeMap<String, String>,
) -> Result<Vec<(String, SecretRef)>, Failure> {
    let loaded = find_plugin(data_dir, plugin_id.as_str())?;
    let mut out = Vec::new();
    for field in &loaded.manifest().fields {
        if !field.secret {
            continue;
        }
        let Some(raw) = settings.get(&field.key).filter(|s| !s.trim().is_empty()) else {
            continue;
        };
        let reference = SecretRef::new(raw.clone()).map_err(|err| {
            Failure::new(format!(
                "plugin `{plugin_id}` setting `{}` must be a secret reference: {err}",
                field.key
            ))
        })?;
        out.push((field.key.clone(), reference));
    }
    Ok(out)
}

fn load_config_or_empty(paths: &Paths) -> Config {
    let Ok(files) = config::read_sources(&paths.config_dir, &paths.home) else {
        return Config::default();
    };
    config::load(&paths.config_dir, &paths.home, &files, None)
        .map(|l| l.config)
        .unwrap_or_default()
}

fn check_prereq(spec: &sietch_plugin::PrereqSpec) -> PluginPrereqView {
    let mut cmd = Command::new(&spec.binary);
    cmd.args(&spec.version_args)
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    match cmd.output() {
        Ok(out) => {
            let stdout = String::from_utf8_lossy(&out.stdout).trim().to_owned();
            let version = stdout
                .lines()
                .next()
                .map(str::to_owned)
                .filter(|s| !s.is_empty());
            let path = which_binary(&spec.binary);
            PluginPrereqView {
                binary: spec.binary.clone(),
                reason: spec.reason.clone(),
                found: out.status.success() || path.is_some(),
                path,
                version,
            }
        }
        Err(_) => PluginPrereqView {
            binary: spec.binary.clone(),
            reason: spec.reason.clone(),
            found: false,
            path: None,
            version: None,
        },
    }
}

fn which_binary(binary: &str) -> Option<String> {
    let path_var = std::env::var_os("PATH")?;
    for dir in std::env::split_paths(&path_var) {
        let candidate = dir.join(binary);
        if candidate.is_file() {
            return Some(candidate.display().to_string());
        }
    }
    None
}

fn build_plugin_view(
    data_dir: &Path,
    plugin: &LoadedPlugin,
    cfg: Option<&PluginConfig>,
) -> PluginView {
    let pending = if !plugin.is_shipped() && cfg.is_some_and(|c| c.pending_update) {
        load_pending(data_dir, &plugin.manifest().id).ok().flatten()
    } else {
        None
    };
    let manifest = pending
        .as_ref()
        .map_or_else(|| plugin.manifest(), |p| &p.manifest);
    let shipped = plugin.is_shipped();
    let id = PluginId::new(manifest.id.clone()).expect("validated plugin id");

    let (enabled, explicitly_configured, needs_consent, pending_expanded, granted) =
        match (shipped, cfg) {
            // Shipped plugin without explicit `[plugin.<id>]`: enabled by default for
            // zero-breakage upgrades, while `explicitly_configured = false` lets `/setup`
            // show the one-click capability summary and record explicit grants.
            (true, None) => (
                true,
                false,
                false,
                Vec::new(),
                manifest.capabilities.clone(),
            ),
            (true, Some(c)) => {
                let expanded = expanded_capabilities(&c.grants, &manifest.capabilities);
                let needs = c.pending_update;
                (
                    c.enabled && !needs,
                    true,
                    needs,
                    if needs { expanded } else { Vec::new() },
                    c.grants.clone(),
                )
            }
            (false, None) => {
                let expanded =
                    expanded_capabilities(&Capabilities::default(), &manifest.capabilities);
                (false, false, true, expanded, Capabilities::default())
            }
            (false, Some(c)) => {
                let expanded = expanded_capabilities(&c.grants, &manifest.capabilities);
                let needs = c.pending_update
                    || !expanded.is_empty()
                    || (!c.enabled && c.grants == Capabilities::default());
                (
                    c.enabled && !c.pending_update && expanded.is_empty(),
                    true,
                    needs,
                    expanded,
                    c.grants.clone(),
                )
            }
        };

    let prerequisites = manifest.prerequisites.iter().map(check_prereq).collect();

    PluginView {
        id,
        name: manifest.name.clone(),
        version: manifest.version.clone(),
        kind: manifest.kind,
        summary: manifest.summary.clone(),
        shipped,
        enabled,
        explicitly_configured,
        needs_consent,
        pending_expanded,
        source: plugin
            .source()
            .or_else(|| cfg.and_then(|c| c.source.clone())),
        scheme: manifest.scheme.clone(),
        prerequisites,
        fields: manifest.fields.clone(),
        requested: manifest.capabilities.clone(),
        granted,
    }
}

/// Lists all shipped and installed third-party plugins.
pub fn list(paths: &Paths) -> Result<PluginsView, Failure> {
    let cfg = load_config_or_empty(paths);
    let mut plugins = Vec::new();
    for shipped in shipped_plugins() {
        let lp = LoadedPlugin::Shipped(shipped);
        let id = PluginId::new(lp.manifest().id.clone()).expect("shipped id");
        plugins.push(build_plugin_view(&paths.data_dir, &lp, cfg.plugin.get(&id)));
    }
    for installed in list_installed(&paths.data_dir) {
        let lp = LoadedPlugin::ThirdParty(installed);
        let id = PluginId::new(lp.manifest().id.clone()).expect("installed id");
        plugins.push(build_plugin_view(&paths.data_dir, &lp, cfg.plugin.get(&id)));
    }
    Ok(PluginsView { plugins })
}

/// Installs a third-party plugin (never enables it before explicit capability consent).
pub fn install(
    paths: &Paths,
    now: UnixTime,
    source: &str,
    dev: bool,
) -> Result<PluginMutationView, Failure> {
    let installed =
        install_plugin(&paths.data_dir, source, dev).map_err(|e| Failure::new(e.to_string()))?;
    let id_str = installed.manifest.id.clone();
    let expanded =
        expanded_capabilities(&Capabilities::default(), &installed.manifest.capabilities);

    let file = edit_plugin_config(paths, now, &id_str, |text| {
        sietch_config::upsert_plugin(
            text,
            &id_str,
            false,
            Some(&installed.meta.source),
            &Capabilities::default(),
            false,
        )
    })?;

    let cfg = load_config_or_empty(paths);
    let id = PluginId::new(id_str).expect("validated id");
    let lp = LoadedPlugin::ThirdParty(installed);
    let plugin = build_plugin_view(&paths.data_dir, &lp, cfg.plugin.get(&id));
    Ok(PluginMutationView {
        plugin,
        file: Some(file),
        expanded,
    })
}

/// Enables a plugin and records its explicitly approved capability grants.
///
/// If a staged update awaits in `<id>.pending/`, it is promoted into `<id>/`
/// only after explicit approval (and matching `expected_grants` when supplied).
pub fn enable(
    paths: &Paths,
    now: UnixTime,
    id: &PluginId,
    approve_grants: bool,
    expected_grants: Option<&Capabilities>,
) -> Result<PluginMutationView, Failure> {
    let cfg = load_config_or_empty(paths);
    let existing = cfg.plugin.get(id);
    let mut loaded = find_plugin(&paths.data_dir, id.as_str())?;
    let pending = if !loaded.is_shipped() && existing.is_some_and(|c| c.pending_update) {
        load_pending(&paths.data_dir, id.as_str()).map_err(|e| Failure::new(e.to_string()))?
    } else {
        None
    };
    let manifest = pending
        .as_ref()
        .map_or_else(|| loaded.manifest(), |p| &p.manifest);

    if let Some(expected) = expected_grants
        && *expected != manifest.capabilities
    {
        return Err(Failure::new(format!(
            "plugin `{id}` changed its requested capabilities since you reviewed them; \
             refresh and review the updated permissions before approving"
        )));
    }

    let existing_grants = existing.map(|c| c.grants.clone()).unwrap_or_default();
    let expanded = expanded_capabilities(&existing_grants, &manifest.capabilities);

    if !loaded.is_shipped() && (!expanded.is_empty() || pending.is_some()) && !approve_grants {
        return Err(Failure::new(format!(
            "plugin `{id}` requests capabilities that require explicit approval ({}); \
             review them and pass `--approve` (or confirm in the UI)",
            expanded.join(", ")
        )));
    }

    let grants = if approve_grants || loaded.is_shipped() {
        manifest.capabilities.clone()
    } else {
        existing_grants
    };
    let source = pending
        .as_ref()
        .map(|p| p.meta.source.clone())
        .or_else(|| loaded.source())
        .or_else(|| existing.and_then(|c| c.source.clone()));

    if pending.is_some() {
        let promoted = promote_pending(&paths.data_dir, id.as_str())
            .map_err(|e| Failure::new(e.to_string()))?;
        loaded = LoadedPlugin::ThirdParty(promoted);
    }

    let file = edit_plugin_config(paths, now, id.as_str(), |text| {
        sietch_config::upsert_plugin(text, id.as_str(), true, source.as_deref(), &grants, false)
    })?;

    let cfg_after = load_config_or_empty(paths);
    let plugin = build_plugin_view(&paths.data_dir, &loaded, cfg_after.plugin.get(id));
    Ok(PluginMutationView {
        plugin,
        file: Some(file),
        expanded: Vec::new(),
    })
}

/// Disables a shipped or third-party plugin without removing it.
pub fn disable(paths: &Paths, now: UnixTime, id: &PluginId) -> Result<PluginMutationView, Failure> {
    let loaded = find_plugin(&paths.data_dir, id.as_str())?;
    let cfg = load_config_or_empty(paths);
    let existing = cfg.plugin.get(id);
    let grants = existing.map(|c| c.grants.clone()).unwrap_or_else(|| {
        if loaded.is_shipped() {
            loaded.manifest().capabilities.clone()
        } else {
            Capabilities::default()
        }
    });
    let source = loaded
        .source()
        .or_else(|| existing.and_then(|c| c.source.clone()));

    let file = edit_plugin_config(paths, now, id.as_str(), |text| {
        sietch_config::upsert_plugin(text, id.as_str(), false, source.as_deref(), &grants, false)
    })?;

    let cfg_after = load_config_or_empty(paths);
    let plugin = build_plugin_view(&paths.data_dir, &loaded, cfg_after.plugin.get(id));
    Ok(PluginMutationView {
        plugin,
        file: Some(file),
        expanded: Vec::new(),
    })
}

/// Updates an installed third-party plugin from its source; stages the update
/// in `<id>.pending/` and blocks execution if any capability expanded until
/// explicitly re-approved.
pub fn update(paths: &Paths, now: UnixTime, id: &PluginId) -> Result<PluginMutationView, Failure> {
    if shipped_plugin(id.as_str()).is_some() {
        return Err(Failure::new(format!(
            "plugin `{id}` is shipped with sietch and updates with the sietch binary"
        )));
    }
    let cfg = load_config_or_empty(paths);
    let existing = cfg.plugin.get(id);
    let granted = existing.map(|c| c.grants.clone()).unwrap_or_default();
    let outcome = update_installed(&paths.data_dir, id.as_str(), &granted)
        .map_err(|e| Failure::new(e.to_string()))?;

    let mut file = None;
    if outcome.staged_pending || !outcome.expanded.is_empty() {
        let f = edit_plugin_config(paths, now, id.as_str(), |text| {
            sietch_config::upsert_plugin(
                text,
                id.as_str(),
                false,
                Some(&outcome.plugin.meta.source),
                &granted,
                true,
            )
        })?;
        file = Some(f);
    }

    let cfg_after = load_config_or_empty(paths);
    let lp = LoadedPlugin::ThirdParty(outcome.plugin);
    let plugin = build_plugin_view(&paths.data_dir, &lp, cfg_after.plugin.get(id));
    Ok(PluginMutationView {
        plugin,
        file,
        expanded: outcome.expanded,
    })
}

/// Removes an installed third-party plugin and its config entry.
pub fn remove(
    paths: &Paths,
    now: UnixTime,
    id: &PluginId,
) -> Result<(PluginId, Option<String>), Failure> {
    if shipped_plugin(id.as_str()).is_some() {
        return Err(Failure::new(format!(
            "plugin `{id}` is shipped with sietch and cannot be removed; disable it instead"
        )));
    }
    let cfg = load_config_or_empty(paths);
    if let Some((dest_id, _)) = cfg.destination.iter().find(|(_, d)| d.plugin == *id) {
        return Err(Failure::new(format!(
            "destination `{dest_id}` still uses plugin `{id}`; remove that destination first"
        )));
    }

    let removed_files =
        remove_installed(&paths.data_dir, id.as_str()).map_err(|e| Failure::new(e.to_string()))?;
    let has_config = cfg.plugin.contains_key(id);
    if !removed_files && !has_config {
        return Err(Failure::new(format!("plugin `{id}` is not installed")));
    }

    let file = if has_config {
        Some(edit_plugin_config(paths, now, id.as_str(), |text| {
            sietch_config::remove_plugin(text, id.as_str())
        })?)
    } else {
        None
    };
    Ok((id.clone(), file))
}

/// Returns the embedded Markdown setup guide for any plugin (or `local`).
pub fn guide(paths: &Paths, id: &PluginId) -> Result<PluginGuideView, Failure> {
    if id.as_str() == "local" {
        return Ok(PluginGuideView {
            plugin: id.clone(),
            name: "Local folder".to_owned(),
            markdown: LOCAL_GUIDE.to_owned(),
        });
    }
    let loaded = find_plugin(&paths.data_dir, id.as_str())?;
    Ok(PluginGuideView {
        plugin: id.clone(),
        name: loaded.manifest().name.clone(),
        markdown: loaded.guide().to_owned(),
    })
}

/// Runs a live sandboxed health test on a plugin with host-captured redacted
/// diagnostics.
pub fn test_plugin(
    paths: &Paths,
    secrets: &Arc<Resolver>,
    id: &PluginId,
    settings: &BTreeMap<String, String>,
) -> Result<PluginTestView, Failure> {
    let loaded = find_plugin(&paths.data_dir, id.as_str())?;
    let cfg = load_config_or_empty(paths);
    let view = build_plugin_view(&paths.data_dir, &loaded, cfg.plugin.get(id));

    if !view.enabled {
        let why = if view.needs_consent && !view.pending_expanded.is_empty() {
            format!(
                "plugin `{id}` is blocked awaiting approval for capabilities: {}",
                view.pending_expanded.join(", ")
            )
        } else if view.needs_consent {
            format!("plugin `{id}` has not been approved yet; review and enable it first")
        } else {
            format!("plugin `{id}` is disabled; enable it first")
        };
        return Err(Failure::new(why));
    }

    let mut effective_settings = settings.clone();
    let mut effective_grants = view.granted.clone();

    if id.as_str() == "b2"
        && !effective_settings.contains_key("api_url")
        && let Some(test_url) = test_b2_url()
    {
        if let Some(host) = extract_host(&test_url) {
            effective_grants.http.push(CapabilityRequest {
                target: host,
                reason: "SIETCH_TEST_B2_URL loopback test override".to_owned(),
            });
        }
        effective_settings.insert("api_url".to_owned(), test_url);
    }

    let host = shared_host()?;
    let wasm = loaded.wasm_bytes()?;
    let policy = CapabilityPolicy::new(id.as_str(), effective_grants);
    let outcome = host
        .call(
            &wasm,
            policy,
            Arc::clone(secrets) as Arc<dyn sietch_plugin_host::SecretLookup>,
            Arc::new(Mutex::new(BTreeMap::new())),
            &PluginCall::Health {
                settings: effective_settings,
            },
        )
        .map_err(|e| Failure::new(e.to_string()))?;

    let summary = match &outcome.reply {
        PluginReply::Health { summary, .. } => summary.clone(),
        PluginReply::Ok { message } => message.clone().unwrap_or_else(|| "OK".to_owned()),
        PluginReply::Error { message, .. } => message.clone(),
        other => format!("unexpected plugin reply: {other:?}"),
    };
    let markdown = format_debug_markdown(&format!("Plugin test: {id}"), &summary, &outcome.debug);
    let capability_denied = outcome.denied.as_ref().map(ToString::to_string);

    match outcome.reply {
        PluginReply::Health {
            ok,
            summary,
            add_only,
            warning,
            vaults,
        } => Ok(PluginTestView {
            plugin: id.clone(),
            ok: ok && capability_denied.is_none(),
            summary,
            add_only,
            warning,
            vaults,
            capability_denied,
            logs: outcome.debug,
            markdown,
        }),
        PluginReply::Ok { message } => Ok(PluginTestView {
            plugin: id.clone(),
            ok: capability_denied.is_none(),
            summary: message.unwrap_or_else(|| "OK".to_owned()),
            add_only: None,
            warning: None,
            vaults: Vec::new(),
            capability_denied,
            logs: outcome.debug,
            markdown,
        }),
        PluginReply::Error { message, .. } => Ok(PluginTestView {
            plugin: id.clone(),
            ok: false,
            summary: message,
            add_only: None,
            warning: None,
            vaults: Vec::new(),
            capability_denied,
            logs: outcome.debug,
            markdown,
        }),
        other => Ok(PluginTestView {
            plugin: id.clone(),
            ok: false,
            summary: format!("unexpected plugin reply: {other:?}"),
            add_only: None,
            warning: None,
            vaults: Vec::new(),
            capability_denied,
            logs: outcome.debug,
            markdown,
        }),
    }
}

/// Checks whether a shipped plugin is explicitly disabled in config.
pub fn ensure_shipped_enabled(config: &Config, id: &str) -> Result<(), Failure> {
    if let Ok(pid) = PluginId::new(id)
        && let Some(cfg) = config.plugin.get(&pid)
        && (!cfg.enabled || cfg.pending_update)
    {
        return Err(Failure::new(format!(
            "plugin `{id}` is disabled; enable it on the Plugins page or with `sietch plugin enable {id}`"
        )));
    }
    Ok(())
}

/// Opens a WASM-backed storage destination (`b2` or third-party storage plugin)
/// through the sandboxed `wasmtime` plugin host.
pub fn open_wasm_storage(
    dest_id: &DestinationId,
    config: &Config,
    dest: &DestinationConfig,
    data_dir: &Path,
    storage: &Storage,
    secret: SecretLookup<'_>,
) -> Result<Destination, Failure> {
    let plugin_id = &dest.plugin;
    let loaded = find_plugin(data_dir, plugin_id.as_str())?;
    if loaded.manifest().kind != PluginKind::Storage {
        return Err(Failure::new(format!(
            "destination `{dest_id}`: plugin `{plugin_id}` is a `{}` plugin, not a storage plugin",
            loaded.manifest().kind.as_str()
        )));
    }

    let view = build_plugin_view(data_dir, &loaded, config.plugin.get(plugin_id));
    if !view.enabled {
        let why = if view.needs_consent && !view.pending_expanded.is_empty() {
            format!(
                "destination `{dest_id}`: plugin `{plugin_id}` is blocked awaiting capability approval ({})",
                view.pending_expanded.join(", ")
            )
        } else if view.needs_consent {
            format!(
                "destination `{dest_id}`: plugin `{plugin_id}` requires capability approval before running"
            )
        } else {
            format!(
                "destination `{dest_id}`: plugin `{plugin_id}` is disabled; enable it to use this destination"
            )
        };
        return Err(Failure::new(why));
    }

    // Pre-resolve every secret reference needed by this storage so `WasmStorage`
    // is self-contained across rustic's worker threads and in `sietch worker`.
    let mut static_secrets = StaticSecrets::new();
    for secret_ref in storage.secrets() {
        let val = secret(secret_ref)
            .map_err(|msg| Failure::new(format!("destination `{dest_id}`: {msg}")))?;
        static_secrets.insert(secret_ref.as_str(), val);
    }
    if let Storage::Plugin(ps) = storage {
        for (_, secret_ref) in plugin_secret_refs(data_dir, &ps.plugin, &ps.settings)? {
            let val = secret(&secret_ref)
                .map_err(|msg| Failure::new(format!("destination `{dest_id}`: {msg}")))?;
            static_secrets.insert(secret_ref.as_str(), val);
        }
    }

    let mut grants = view.granted;
    let (settings, location) = match storage {
        Storage::B2(b2) => {
            let mut map = BTreeMap::from([
                ("bucket".to_owned(), b2.bucket.clone()),
                ("prefix".to_owned(), b2.prefix.clone()),
                ("key_id".to_owned(), b2.key_id.clone()),
                ("app_key".to_owned(), b2.app_key.to_string()),
            ]);
            let api_url = b2.api_url.clone().or_else(test_b2_url);
            if let Some(url) = api_url {
                // Allow the loopback test server host ONLY when coming from
                // `test_b2_url()` (debug/test builds); manual `api_url` in
                // config still respects the plugin's granted `http` hosts.
                if b2.api_url.is_none()
                    && let Some(host) = extract_host(&url)
                {
                    grants.http.push(CapabilityRequest {
                        target: host,
                        reason: "SIETCH_TEST_B2_URL loopback test override".to_owned(),
                    });
                }
                map.insert("api_url".to_owned(), url);
            }
            let loc = if b2.prefix.is_empty() {
                format!("b2://{}", b2.bucket)
            } else {
                format!("b2://{}/{}", b2.bucket, b2.prefix)
            };
            (map, loc)
        }
        Storage::Plugin(ps) => {
            let loc = format!("{}:{}", ps.plugin, dest_id);
            (ps.settings.clone(), loc)
        }
        _ => {
            return Err(Failure::new(format!(
                "destination `{dest_id}` is not a WASM storage plugin"
            )));
        }
    };

    let host = shared_host()?;
    let wasm = loaded.wasm_bytes()?;
    let wasm_storage = WasmStorage::new(
        host,
        Arc::from(wasm),
        CapabilityPolicy::new(plugin_id.as_str(), grants),
        settings,
        location,
        Arc::new(static_secrets),
    );
    Ok(Destination::new(Arc::new(wasm_storage)))
}

/// Resolves a secret reference through an enabled third-party `secret-provider`
/// WASM plugin, returning the secret value and redacted debug entries.
pub fn resolve_via_secret_plugin(
    paths: &Paths,
    secrets: &Arc<Resolver>,
    plugin_id: &str,
    settings: &BTreeMap<String, String>,
    reference: &SecretRef,
) -> Result<(sietch_secrets::SecretString, Vec<sietch_proto::DebugEntry>), Failure> {
    let loaded = find_plugin(&paths.data_dir, plugin_id)?;
    if loaded.manifest().kind != PluginKind::SecretProvider {
        return Err(Failure::new(format!(
            "plugin `{plugin_id}` is not a secret-provider plugin"
        )));
    }
    let cfg = load_config_or_empty(paths);
    let pid = PluginId::new(plugin_id).map_err(|e| Failure::new(e.to_string()))?;
    let view = build_plugin_view(&paths.data_dir, &loaded, cfg.plugin.get(&pid));
    if !view.enabled {
        return Err(Failure::new(format!(
            "secret-provider plugin `{plugin_id}` is not enabled"
        )));
    }
    let host = shared_host()?;
    let wasm = loaded.wasm_bytes()?;
    let outcome = host
        .call(
            &wasm,
            CapabilityPolicy::new(plugin_id, view.granted),
            Arc::clone(secrets) as Arc<dyn sietch_plugin_host::SecretLookup>,
            Arc::new(Mutex::new(BTreeMap::new())),
            &PluginCall::SecretRead {
                settings: settings.clone(),
                reference: reference.to_string(),
            },
        )
        .map_err(|e| Failure::new(e.to_string()))?;
    match outcome.reply {
        PluginReply::SecretValue { value } => {
            Ok((sietch_secrets::SecretString::from(value), outcome.debug))
        }
        PluginReply::Error { message, .. } => Err(Failure::new(message)),
        other => Err(Failure::new(format!(
            "unexpected secret plugin reply: {other:?}"
        ))),
    }
}

fn edit_plugin_config(
    paths: &Paths,
    now: UnixTime,
    plugin_id: &str,
    edit: impl FnOnce(&str) -> Result<String, sietch_config::EditError>,
) -> Result<String, Failure> {
    let files = config::read_sources(&paths.config_dir, &paths.home)?;
    let existing = files
        .iter()
        .find(|(_, text)| sietch_config::defines_plugin(text, plugin_id));

    let (target_path, before_text) = match existing {
        Some((path, text)) => (path.clone(), text.as_str()),
        None => {
            let main = paths.config_dir.join("sietch.toml");
            let text = files
                .iter()
                .find(|(p, _)| *p == main)
                .map(|(_, t)| t.as_str())
                .unwrap_or("");
            (main, text)
        }
    };

    let file = config::name(&paths.config_dir, &target_path, &paths.home);
    let after_text = edit(before_text)
        .map_err(|e| Failure::new(format!("updating plugin `{plugin_id}` in {file}: {e}")))?;

    config::load(
        &paths.config_dir,
        &paths.home,
        &files,
        Some((&target_path, &after_text)),
    )?;

    history::save(
        &paths.config_dir,
        &paths.home,
        vec![(file.clone(), Some(after_text))],
        format!("Updated plugin `{plugin_id}`"),
        now,
    )?;

    Ok(file)
}
