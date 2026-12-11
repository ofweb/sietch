//! Third-party WASM plugin installation, local dev loading, and update
//! capability-expansion checks (B-0004 S2).

use std::fs;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

use serde::{Deserialize, Serialize};
use sietch_plugin::{Capabilities, PluginManifest, expanded_capabilities};
use sietch_types::PluginId;

use crate::shipped::shipped_plugin;

/// Source metadata saved beside an installed third-party plugin.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PluginSourceMeta {
    /// Original source (`git+https://...#<ref>` or `dev:/abs/path`).
    pub source: String,
    /// True when installed from a local folder (`sietch plugin dev <dir>`).
    pub dev: bool,
    /// Pinned git tag or commit when installed from git.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub pinned_ref: Option<String>,
}

/// An installed third-party plugin loaded from `<data_dir>/plugins/<id>/`.
#[derive(Debug, Clone)]
pub struct InstalledPlugin {
    pub manifest: PluginManifest,
    pub meta: PluginSourceMeta,
    pub wasm_path: PathBuf,
    pub guide: String,
}

impl InstalledPlugin {
    /// Reads the plugin's `.wasm` binary from disk.
    pub fn read_wasm(&self) -> Result<Vec<u8>, String> {
        fs::read(&self.wasm_path).map_err(|err| {
            format!(
                "could not read WASM binary `{}` for plugin `{}`: {err}",
                self.wasm_path.display(),
                self.manifest.id
            )
        })
    }
}

/// Result of updating a third-party plugin from its source.
#[derive(Debug, Clone)]
pub struct UpdateOutcome {
    pub plugin: InstalledPlugin,
    /// Capabilities newly requested by the updated manifest that were not
    /// previously granted. Non-empty means execution must stay blocked until
    /// the user explicitly approves the expanded grant.
    pub expanded: Vec<String>,
}

/// Directory storing third-party plugins under `data_dir`.
pub fn plugins_dir(data_dir: &Path) -> PathBuf {
    data_dir.join("plugins")
}

/// Installs a third-party plugin from a pinned git URL (`git+https://...#<ref>`)
/// or a local folder (`dev = true` or `dev:<dir>`).
///
/// The plugin is NOT enabled automatically; the caller must display its
/// requested capabilities and wait for explicit user approval.
pub fn install_plugin(data_dir: &Path, source: &str, dev: bool) -> Result<InstalledPlugin, String> {
    let trimmed = source.trim();
    if trimmed.is_empty() {
        return Err("plugin source cannot be empty".to_owned());
    }

    if dev || trimmed.starts_with("dev:") {
        let raw_dir = trimmed.strip_prefix("dev:").unwrap_or(trimmed);
        let dir = PathBuf::from(raw_dir);
        let canonical = fs::canonicalize(&dir).map_err(|err| {
            format!(
                "local plugin folder `{}` is not readable: {err}",
                dir.display()
            )
        })?;
        if !canonical.is_dir() {
            return Err(format!("`{}` is not a directory", canonical.display()));
        }
        let meta = PluginSourceMeta {
            source: format!("dev:{}", canonical.display()),
            dev: true,
            pinned_ref: None,
        };
        install_from_dir(data_dir, &canonical, meta, false)
    } else {
        install_from_git(data_dir, trimmed, false)
    }
}

/// Re-fetches an installed third-party plugin from its saved source and checks
/// whether any capabilities expanded relative to `granted`.
pub fn update_installed(
    data_dir: &Path,
    id: &str,
    granted: &Capabilities,
) -> Result<UpdateOutcome, String> {
    let existing = load_installed(data_dir, id)?
        .ok_or_else(|| format!("third-party plugin `{id}` is not installed"))?;
    let updated = if existing.meta.dev {
        let dir = existing
            .meta
            .source
            .strip_prefix("dev:")
            .unwrap_or(&existing.meta.source);
        install_from_dir(data_dir, Path::new(dir), existing.meta.clone(), true)?
    } else {
        install_from_git(data_dir, &existing.meta.source, true)?
    };
    if updated.manifest.id != id {
        return Err(format!(
            "updated plugin manifest changed id from `{id}` to `{}`",
            updated.manifest.id
        ));
    }
    let expanded = expanded_capabilities(granted, &updated.manifest.capabilities);
    Ok(UpdateOutcome {
        plugin: updated,
        expanded,
    })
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
            && let Ok(Some(plugin)) = load_installed(data_dir, name)
        {
            out.push(plugin);
        }
    }
    out.sort_by(|a, b| a.manifest.id.cmp(&b.manifest.id));
    out
}

/// Loads one installed third-party plugin by id.
pub fn load_installed(data_dir: &Path, id: &str) -> Result<Option<InstalledPlugin>, String> {
    let dir = plugins_dir(data_dir).join(id);
    let manifest_path = dir.join("plugin.toml");
    if !manifest_path.is_file() {
        return Ok(None);
    }
    let manifest_text = fs::read_to_string(&manifest_path)
        .map_err(|e| format!("reading `{}`: {e}", manifest_path.display()))?;
    let manifest: PluginManifest = toml::from_str(&manifest_text)
        .map_err(|e| format!("parsing `{}`: {e}", manifest_path.display()))?;
    let meta_path = dir.join(".source.json");
    let meta: PluginSourceMeta = if meta_path.is_file() {
        let text = fs::read_to_string(&meta_path)
            .map_err(|e| format!("reading `{}`: {e}", meta_path.display()))?;
        serde_json::from_str(&text)
            .map_err(|e| format!("parsing `{}`: {e}", meta_path.display()))?
    } else {
        PluginSourceMeta {
            source: dir.display().to_string(),
            dev: true,
            pinned_ref: None,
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

/// Removes an installed third-party plugin's files from disk.
pub fn remove_installed(data_dir: &Path, id: &str) -> Result<bool, String> {
    let dir = plugins_dir(data_dir).join(id);
    if !dir.exists() {
        return Ok(false);
    }
    fs::remove_dir_all(&dir)
        .map_err(|e| format!("removing plugin directory `{}`: {e}", dir.display()))?;
    Ok(true)
}

fn install_from_git(
    data_dir: &Path,
    source: &str,
    allow_overwrite: bool,
) -> Result<InstalledPlugin, String> {
    let normalized = source.strip_prefix("git+").unwrap_or(source);
    let Some((repo_url, pinned_ref)) = normalized.split_once('#') else {
        return Err(
            "git plugin URLs must be pinned to a tag or commit with `#<tag-or-commit>` \
             (for example `git+https://github.com/example/sietch-plugin-s3#v0.1.0`)"
                .to_owned(),
        );
    };
    if pinned_ref.trim().is_empty() {
        return Err("git plugin pin after `#` cannot be empty".to_owned());
    }
    if !(repo_url.starts_with("https://")
        || repo_url.starts_with("http://")
        || repo_url.starts_with("file://")
        || Path::new(repo_url).is_dir())
    {
        return Err(format!(
            "unsupported git plugin URL `{repo_url}`: use `git+https://...#<tag-or-commit>`"
        ));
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
        .args(["clone", "--quiet", repo_url])
        .arg(&clone_dir)
        .stdin(Stdio::null())
        .output()
        .map_err(|e| format!("running `git clone`: {e}"))?;
    if !clone.status.success() {
        let _ = fs::remove_dir_all(&clone_dir);
        return Err(format!(
            "git clone failed: {}",
            String::from_utf8_lossy(&clone.stderr).trim()
        ));
    }

    let checkout = Command::new("git")
        .current_dir(&clone_dir)
        .args(["checkout", "--quiet", pinned_ref])
        .stdin(Stdio::null())
        .output()
        .map_err(|e| format!("running `git checkout`: {e}"))?;
    if !checkout.status.success() {
        let _ = fs::remove_dir_all(&clone_dir);
        return Err(format!(
            "git checkout `{pinned_ref}` failed: {}",
            String::from_utf8_lossy(&checkout.stderr).trim()
        ));
    }

    let meta = PluginSourceMeta {
        source: source.to_owned(),
        dev: false,
        pinned_ref: Some(pinned_ref.to_owned()),
    };
    let res = install_from_dir(data_dir, &clone_dir, meta, allow_overwrite);
    let _ = fs::remove_dir_all(&clone_dir);
    res
}

fn install_from_dir(
    data_dir: &Path,
    src_dir: &Path,
    meta: PluginSourceMeta,
    allow_overwrite: bool,
) -> Result<InstalledPlugin, String> {
    let manifest_path = src_dir.join("plugin.toml");
    if !manifest_path.is_file() {
        return Err(format!(
            "plugin folder `{}` does not contain `plugin.toml`",
            src_dir.display()
        ));
    }
    let manifest_text =
        fs::read_to_string(&manifest_path).map_err(|e| format!("reading `plugin.toml`: {e}"))?;
    let manifest: PluginManifest =
        toml::from_str(&manifest_text).map_err(|e| format!("invalid `plugin.toml`: {e}"))?;

    PluginId::new(manifest.id.clone())
        .map_err(|e| format!("invalid plugin id `{}`: {e}", manifest.id))?;
    if manifest.id == "local" || shipped_plugin(&manifest.id).is_some() {
        return Err(format!(
            "plugin id `{}` is reserved by a shipped sietch plugin",
            manifest.id
        ));
    }
    if manifest.wasm.contains("..") || manifest.wasm.starts_with('/') {
        return Err(format!(
            "plugin `wasm` path `{}` must be a relative path inside the plugin folder",
            manifest.wasm
        ));
    }

    let src_wasm = src_dir.join(&manifest.wasm);
    if !src_wasm.is_file() {
        return Err(format!(
            "compiled WASM module `{}` not found in `{}`",
            manifest.wasm,
            src_dir.display()
        ));
    }
    let wasm_bytes =
        fs::read(&src_wasm).map_err(|e| format!("reading `{}`: {e}", src_wasm.display()))?;
    if !wasm_bytes.starts_with(b"\0asm") {
        return Err(format!(
            "`{}` is not a valid WebAssembly binary (missing `\\0asm` header)",
            src_wasm.display()
        ));
    }

    let dest_dir = plugins_dir(data_dir).join(&manifest.id);
    if dest_dir.exists() && !allow_overwrite {
        return Err(format!(
            "plugin `{}` is already installed (use `sietch plugin update {}` or remove it first)",
            manifest.id, manifest.id
        ));
    }
    fs::create_dir_all(&dest_dir)
        .map_err(|e| format!("creating plugin dir `{}`: {e}", dest_dir.display()))?;

    fs::write(dest_dir.join("plugin.toml"), &manifest_text)
        .map_err(|e| format!("writing `plugin.toml`: {e}"))?;

    let dest_wasm = dest_dir.join(&manifest.wasm);
    if let Some(parent) = dest_wasm.parent() {
        fs::create_dir_all(parent).map_err(|e| format!("creating wasm parent dir: {e}"))?;
    }
    fs::write(&dest_wasm, &wasm_bytes).map_err(|e| format!("writing WASM binary: {e}"))?;

    let src_guide = src_dir.join("guide.md");
    let guide = if src_guide.is_file() {
        let text = fs::read_to_string(&src_guide).unwrap_or_default();
        let _ = fs::write(dest_dir.join("guide.md"), &text);
        text
    } else {
        format!("# {}\n\n{}\n", manifest.name, manifest.summary)
    };

    let meta_json = serde_json::to_string_pretty(&meta).map_err(|e| e.to_string())?;
    fs::write(dest_dir.join(".source.json"), meta_json)
        .map_err(|e| format!("writing `.source.json`: {e}"))?;

    Ok(InstalledPlugin {
        manifest,
        meta,
        wasm_path: dest_wasm,
        guide,
    })
}
