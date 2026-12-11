//! Third-party WASM plugin installation, local dev loading, and staged
//! update capability-expansion checks (B-0004 S2).

use std::fs;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

use serde::{Deserialize, Serialize};
use sha2::{Digest as _, Sha256};
use sietch_plugin::{Capabilities, PluginManifest, expanded_capabilities};
use sietch_types::PluginId;

use crate::shipped::shipped_plugin;

/// Structured errors returned by the third-party plugin installer.
#[derive(Debug, thiserror::Error)]
pub enum InstallError {
    #[error("{0}")]
    InvalidSource(String),
    #[error("{0}")]
    InvalidManifest(String),
    #[error("plugin `{0}` is not installed")]
    NotInstalled(String),
    #[error(
        "plugin `{0}` is already installed (use `sietch plugin update {0}` or remove it first)"
    )]
    AlreadyInstalled(String),
    #[error("plugin id `{0}` is reserved by a shipped sietch plugin")]
    ReservedId(String),
    #[error("git command failed: {0}")]
    Git(String),
    #[error("{context}: {source}")]
    Io {
        context: String,
        #[source]
        source: std::io::Error,
    },
}

impl InstallError {
    fn io(context: impl Into<String>, source: std::io::Error) -> Self {
        Self::Io {
            context: context.into(),
            source,
        }
    }
}

/// Source metadata saved beside an installed third-party plugin (`.source.json`).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PluginSourceMeta {
    /// Original source (`git+https://...#<ref>` or `dev:/abs/path`).
    pub source: String,
    /// True when installed from a local folder (`sietch plugin dev <dir>`).
    pub dev: bool,
    /// Pinned git tag or commit when installed from git.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub pinned_ref: Option<String>,
    /// Resolved 40-char git commit SHA recorded at install/update time.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub resolved_commit: Option<String>,
    /// Lowercase SHA-256 hex digest of the installed `.wasm` binary.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub wasm_sha256: Option<String>,
}

/// An installed third-party plugin loaded from `<data_dir>/plugins/<id>/`
/// (or `<id>.pending/` while awaiting expanded-capability approval).
#[derive(Debug, Clone)]
pub struct InstalledPlugin {
    pub manifest: PluginManifest,
    pub meta: PluginSourceMeta,
    pub wasm_path: PathBuf,
    pub guide: String,
}

impl InstalledPlugin {
    /// Reads the plugin's `.wasm` binary from disk.
    pub fn read_wasm(&self) -> Result<Vec<u8>, InstallError> {
        fs::read(&self.wasm_path).map_err(|err| {
            InstallError::io(
                format!(
                    "could not read WASM binary `{}` for plugin `{}`",
                    self.wasm_path.display(),
                    self.manifest.id
                ),
                err,
            )
        })
    }
}

/// Result of updating a third-party plugin from its source.
#[derive(Debug, Clone)]
pub struct UpdateOutcome {
    pub plugin: InstalledPlugin,
    /// Capabilities newly requested by the updated manifest that were not
    /// previously granted. Non-empty means the update stays staged in
    /// `<id>.pending/` and execution stays blocked until approved.
    pub expanded: Vec<String>,
    /// True when the update was left staged in `<id>.pending/` awaiting
    /// explicit capability approval rather than overwriting the active plugin.
    pub staged_pending: bool,
}

/// Directory storing third-party plugins under `data_dir`.
pub fn plugins_dir(data_dir: &Path) -> PathBuf {
    data_dir.join("plugins")
}

fn active_dir(data_dir: &Path, id: &str) -> PathBuf {
    plugins_dir(data_dir).join(id)
}

fn pending_dir(data_dir: &Path, id: &str) -> PathBuf {
    plugins_dir(data_dir).join(format!("{id}.pending"))
}

/// Installs a third-party plugin from a pinned git URL (`git+https://...#<ref>`)
/// or a local folder (`dev = true` or `dev:<dir>`).
///
/// The plugin is NOT enabled automatically; the caller must display its
/// requested capabilities and wait for explicit user approval.
pub fn install_plugin(
    data_dir: &Path,
    source: &str,
    dev: bool,
) -> Result<InstalledPlugin, InstallError> {
    let trimmed = source.trim();
    if trimmed.is_empty() {
        return Err(InstallError::InvalidSource(
            "plugin source cannot be empty".to_owned(),
        ));
    }

    if dev || trimmed.starts_with("dev:") {
        let raw_dir = trimmed.strip_prefix("dev:").unwrap_or(trimmed);
        let dir = PathBuf::from(raw_dir);
        let canonical = fs::canonicalize(&dir).map_err(|err| {
            InstallError::io(
                format!("local plugin folder `{}` is not readable", dir.display()),
                err,
            )
        })?;
        if !canonical.is_dir() {
            return Err(InstallError::InvalidSource(format!(
                "`{}` is not a directory",
                canonical.display()
            )));
        }
        let meta = PluginSourceMeta {
            source: format!("dev:{}", canonical.display()),
            dev: true,
            pinned_ref: None,
            resolved_commit: None,
            wasm_sha256: None,
        };
        install_from_dir(data_dir, &canonical, meta, InstallTarget::Fresh)
    } else {
        install_from_git(data_dir, trimmed, InstallTarget::Fresh)
    }
}

/// Re-fetches an installed third-party plugin into a staging directory
/// (`<id>.pending/`) and checks whether any capabilities expanded relative to
/// `granted`.
///
/// - If capabilities did NOT expand, the staged directory replaces `<id>/`
///   immediately.
/// - If capabilities expanded, the existing `<id>/` is left untouched and the
///   new version remains staged in `<id>.pending/` until [`promote_pending`] is
///   called after explicit user approval.
pub fn update_installed(
    data_dir: &Path,
    id: &str,
    granted: &Capabilities,
) -> Result<UpdateOutcome, InstallError> {
    let existing =
        load_installed(data_dir, id)?.ok_or_else(|| InstallError::NotInstalled(id.to_owned()))?;
    let staging = pending_dir(data_dir, id);
    if staging.exists() {
        let _ = fs::remove_dir_all(&staging);
    }

    let staged = if existing.meta.dev {
        let dir = existing
            .meta
            .source
            .strip_prefix("dev:")
            .unwrap_or(&existing.meta.source);
        install_from_dir(
            data_dir,
            Path::new(dir),
            existing.meta.clone(),
            InstallTarget::Pending(id),
        )?
    } else {
        install_from_git(data_dir, &existing.meta.source, InstallTarget::Pending(id))?
    };

    if staged.manifest.id != id {
        let _ = fs::remove_dir_all(&staging);
        return Err(InstallError::InvalidManifest(format!(
            "updated plugin manifest changed id from `{id}` to `{}`",
            staged.manifest.id
        )));
    }

    let expanded = expanded_capabilities(granted, &staged.manifest.capabilities);
    if expanded.is_empty() {
        let active = promote_pending(data_dir, id)?;
        Ok(UpdateOutcome {
            plugin: active,
            expanded,
            staged_pending: false,
        })
    } else {
        Ok(UpdateOutcome {
            plugin: staged,
            expanded,
            staged_pending: true,
        })
    }
}

/// Loads a pending staged update from `<data_dir>/plugins/<id>.pending/`, if any.
pub fn load_pending(data_dir: &Path, id: &str) -> Result<Option<InstalledPlugin>, InstallError> {
    load_from_dir(&pending_dir(data_dir, id))
}

/// Promotes a staged `<id>.pending/` update into `<id>/` once the user has
/// explicitly approved its capabilities.
pub fn promote_pending(data_dir: &Path, id: &str) -> Result<InstalledPlugin, InstallError> {
    let staging = pending_dir(data_dir, id);
    if !staging.is_dir() {
        return load_installed(data_dir, id)?
            .ok_or_else(|| InstallError::NotInstalled(id.to_owned()));
    }
    let active = active_dir(data_dir, id);
    let backup = plugins_dir(data_dir).join(format!("{id}.prev"));
    if backup.exists() {
        let _ = fs::remove_dir_all(&backup);
    }
    let had_active = active.exists();
    if had_active {
        fs::rename(&active, &backup).map_err(|err| {
            InstallError::io(
                format!("backing up active plugin dir `{}`", active.display()),
                err,
            )
        })?;
    }
    if let Err(err) = fs::rename(&staging, &active) {
        if had_active {
            let _ = fs::rename(&backup, &active);
        }
        return Err(InstallError::io(
            format!("promoting staged plugin `{}`", active.display()),
            err,
        ));
    }
    if backup.exists() {
        let _ = fs::remove_dir_all(&backup);
    }
    load_installed(data_dir, id)?.ok_or_else(|| InstallError::NotInstalled(id.to_owned()))
}

/// Lists all installed third-party plugins under `<data_dir>/plugins/`.
pub fn list_installed(data_dir: &Path) -> Vec<InstalledPlugin> {
    let root = plugins_dir(data_dir);
    let Ok(entries) = fs::read_dir(&root) else {
        return Vec::new();
    };
    let mut out = Vec::new();
    for entry in entries.flatten() {
        if entry.path().is_dir()
            && let Some(name) = entry.file_name().to_str()
            && !name.ends_with(".pending")
            && !name.ends_with(".prev")
            && let Ok(Some(plugin)) = load_installed(data_dir, name)
        {
            out.push(plugin);
        }
    }
    out.sort_by(|a, b| a.manifest.id.cmp(&b.manifest.id));
    out
}

/// Loads one installed third-party plugin by id from `<data_dir>/plugins/<id>/`.
pub fn load_installed(data_dir: &Path, id: &str) -> Result<Option<InstalledPlugin>, InstallError> {
    load_from_dir(&active_dir(data_dir, id))
}

fn load_from_dir(dir: &Path) -> Result<Option<InstalledPlugin>, InstallError> {
    let manifest_path = dir.join("plugin.toml");
    if !manifest_path.is_file() {
        return Ok(None);
    }
    let manifest_text = fs::read_to_string(&manifest_path)
        .map_err(|e| InstallError::io(format!("reading `{}`", manifest_path.display()), e))?;
    let manifest: PluginManifest = toml::from_str(&manifest_text).map_err(|e| {
        InstallError::InvalidManifest(format!("parsing `{}`: {e}", manifest_path.display()))
    })?;
    let meta_path = dir.join(".source.json");
    let meta: PluginSourceMeta = if meta_path.is_file() {
        let text = fs::read_to_string(&meta_path)
            .map_err(|e| InstallError::io(format!("reading `{}`", meta_path.display()), e))?;
        serde_json::from_str(&text).map_err(|e| {
            InstallError::InvalidManifest(format!("parsing `{}`: {e}", meta_path.display()))
        })?
    } else {
        PluginSourceMeta {
            source: dir.display().to_string(),
            dev: true,
            pinned_ref: None,
            resolved_commit: None,
            wasm_sha256: None,
        }
    };
    let wasm_path = dir.join(&manifest.wasm);
    let guide_path = dir.join("guide.md");
    let guide = if guide_path.is_file() {
        fs::read_to_string(&guide_path).unwrap_or_default()
    } else {
        format!("# {}\n\n{}\n", manifest.name, manifest.summary)
    };
    Ok(Some(InstalledPlugin {
        manifest,
        meta,
        wasm_path,
        guide,
    }))
}

/// Removes an installed third-party plugin's active and staged files from disk.
pub fn remove_installed(data_dir: &Path, id: &str) -> Result<bool, InstallError> {
    let active = active_dir(data_dir, id);
    let pending = pending_dir(data_dir, id);
    let mut removed = false;
    if pending.exists() {
        fs::remove_dir_all(&pending).map_err(|e| {
            InstallError::io(
                format!("removing staged plugin directory `{}`", pending.display()),
                e,
            )
        })?;
        removed = true;
    }
    if active.exists() {
        fs::remove_dir_all(&active).map_err(|e| {
            InstallError::io(
                format!("removing plugin directory `{}`", active.display()),
                e,
            )
        })?;
        removed = true;
    }
    Ok(removed)
}

#[derive(Clone, Copy)]
enum InstallTarget<'a> {
    Fresh,
    Pending(&'a str),
}

fn validate_git_ref(pinned_ref: &str) -> Result<(), InstallError> {
    if pinned_ref.is_empty() {
        return Err(InstallError::InvalidSource(
            "git plugin pin after `#` cannot be empty".to_owned(),
        ));
    }
    if pinned_ref.starts_with('-')
        || pinned_ref.contains("..")
        || pinned_ref
            .chars()
            .any(|c| c.is_whitespace() || c.is_control())
    {
        return Err(InstallError::InvalidSource(format!(
            "invalid git ref `{pinned_ref}`: must be a tag, branch, or commit SHA (cannot start with `-` or contain spaces/`..`)"
        )));
    }
    Ok(())
}

fn install_from_git(
    data_dir: &Path,
    source: &str,
    target: InstallTarget<'_>,
) -> Result<InstalledPlugin, InstallError> {
    let normalized = source.strip_prefix("git+").unwrap_or(source);
    let Some((repo_url, pinned_ref)) = normalized.split_once('#') else {
        return Err(InstallError::InvalidSource(
            "git plugin URLs must be pinned to a tag or commit with `#<tag-or-commit>` \
             (for example `git+https://github.com/example/sietch-plugin-s3#v0.1.0`)"
                .to_owned(),
        ));
    };
    validate_git_ref(pinned_ref)?;
    if !(repo_url.starts_with("https://")
        || repo_url.starts_with("http://")
        || repo_url.starts_with("file://")
        || Path::new(repo_url).is_dir())
    {
        return Err(InstallError::InvalidSource(format!(
            "unsupported git plugin URL `{repo_url}`: use `git+https://...#<tag-or-commit>`"
        )));
    }

    let tmp_root = data_dir.join(".tmp-plugin-install");
    let _ = fs::create_dir_all(&tmp_root);
    let clone_dir = tmp_root.join(format!(
        "clone-{}",
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map_or(0, |d| d.as_nanos())
    ));

    let clone = Command::new("git")
        .args(["clone", "--quiet", "--", repo_url])
        .arg(&clone_dir)
        .stdin(Stdio::null())
        .output()
        .map_err(|e| InstallError::Git(format!("running `git clone`: {e}")))?;
    if !clone.status.success() {
        let _ = fs::remove_dir_all(&clone_dir);
        return Err(InstallError::Git(format!(
            "git clone failed: {}",
            String::from_utf8_lossy(&clone.stderr).trim()
        )));
    }

    let checkout = Command::new("git")
        .current_dir(&clone_dir)
        .args(["checkout", "--detach", "--quiet", pinned_ref])
        .stdin(Stdio::null())
        .output()
        .map_err(|e| InstallError::Git(format!("running `git checkout`: {e}")))?;
    if !checkout.status.success() {
        let _ = fs::remove_dir_all(&clone_dir);
        return Err(InstallError::Git(format!(
            "git checkout `{pinned_ref}` failed: {}",
            String::from_utf8_lossy(&checkout.stderr).trim()
        )));
    }

    let resolved_commit = Command::new("git")
        .current_dir(&clone_dir)
        .args(["rev-parse", "HEAD"])
        .stdin(Stdio::null())
        .output()
        .ok()
        .filter(|o| o.status.success())
        .map(|o| String::from_utf8_lossy(&o.stdout).trim().to_owned())
        .filter(|s| !s.is_empty());

    let meta = PluginSourceMeta {
        source: source.to_owned(),
        dev: false,
        pinned_ref: Some(pinned_ref.to_owned()),
        resolved_commit,
        wasm_sha256: None,
    };
    let res = install_from_dir(data_dir, &clone_dir, meta, target);
    let _ = fs::remove_dir_all(&clone_dir);
    res
}

fn install_from_dir(
    data_dir: &Path,
    src_dir: &Path,
    mut meta: PluginSourceMeta,
    target: InstallTarget<'_>,
) -> Result<InstalledPlugin, InstallError> {
    let manifest_path = src_dir.join("plugin.toml");
    if !manifest_path.is_file() {
        return Err(InstallError::InvalidManifest(format!(
            "plugin folder `{}` does not contain `plugin.toml`",
            src_dir.display()
        )));
    }
    let manifest_text = fs::read_to_string(&manifest_path)
        .map_err(|e| InstallError::io("reading `plugin.toml`", e))?;
    let manifest: PluginManifest = toml::from_str(&manifest_text)
        .map_err(|e| InstallError::InvalidManifest(format!("invalid `plugin.toml`: {e}")))?;

    PluginId::new(manifest.id.clone()).map_err(|e| {
        InstallError::InvalidManifest(format!("invalid plugin id `{}`: {e}", manifest.id))
    })?;
    if manifest.id == "local" || shipped_plugin(&manifest.id).is_some() {
        return Err(InstallError::ReservedId(manifest.id));
    }
    if manifest.wasm.contains("..") || manifest.wasm.starts_with('/') {
        return Err(InstallError::InvalidManifest(format!(
            "plugin `wasm` path `{}` must be a relative path inside the plugin folder",
            manifest.wasm
        )));
    }

    let src_wasm = src_dir.join(&manifest.wasm);
    if !src_wasm.is_file() {
        return Err(InstallError::InvalidManifest(format!(
            "compiled WASM module `{}` not found in `{}`",
            manifest.wasm,
            src_dir.display()
        )));
    }
    let wasm_bytes = fs::read(&src_wasm)
        .map_err(|e| InstallError::io(format!("reading `{}`", src_wasm.display()), e))?;
    if !wasm_bytes.starts_with(b"\0asm") {
        return Err(InstallError::InvalidManifest(format!(
            "`{}` is not a valid WebAssembly binary (missing `\\0asm` header)",
            src_wasm.display()
        )));
    }
    meta.wasm_sha256 = Some(hex::encode(Sha256::digest(&wasm_bytes)));

    let dest_dir = match target {
        InstallTarget::Fresh => {
            let dir = active_dir(data_dir, &manifest.id);
            if dir.exists() {
                return Err(InstallError::AlreadyInstalled(manifest.id));
            }
            dir
        }
        InstallTarget::Pending(id) => pending_dir(data_dir, id),
    };
    fs::create_dir_all(&dest_dir).map_err(|e| {
        InstallError::io(format!("creating plugin dir `{}`", dest_dir.display()), e)
    })?;

    fs::write(dest_dir.join("plugin.toml"), &manifest_text)
        .map_err(|e| InstallError::io("writing `plugin.toml`", e))?;

    let dest_wasm = dest_dir.join(&manifest.wasm);
    if let Some(parent) = dest_wasm.parent() {
        fs::create_dir_all(parent).map_err(|e| InstallError::io("creating wasm parent dir", e))?;
    }
    fs::write(&dest_wasm, &wasm_bytes).map_err(|e| InstallError::io("writing WASM binary", e))?;

    let src_guide = src_dir.join("guide.md");
    let guide = if src_guide.is_file() {
        let text = fs::read_to_string(&src_guide).unwrap_or_default();
        let _ = fs::write(dest_dir.join("guide.md"), &text);
        text
    } else {
        format!("# {}\n\n{}\n", manifest.name, manifest.summary)
    };

    let meta_json = serde_json::to_string_pretty(&meta)
        .map_err(|e| InstallError::InvalidManifest(e.to_string()))?;
    fs::write(dest_dir.join(".source.json"), meta_json)
        .map_err(|e| InstallError::io("writing `.source.json`", e))?;

    Ok(InstalledPlugin {
        manifest,
        meta,
        wasm_path: dest_wasm,
        guide,
    })
}
