//! Where sietch keeps things on this device.

use std::path::{Path, PathBuf};

use sietch_proto::Failure;

/// Whether this invocation uses the user's default XDG setup or custom
/// redirected paths (e.g. `--config`, `SIETCH_CONFIG_DIR`, `SIETCH_HOME`, or
/// `SIETCH_UI_LISTEN`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PathSetup {
    Default,
    Custom,
}

/// The folders and files of one sietch setup on a device.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Paths {
    /// `sietch.toml` and `conf.d/`.
    pub config_dir: PathBuf,
    /// `$HOME`, which `~` in the config means.
    pub home: String,
    /// `local.db` and the daemon's lock.
    pub data_dir: PathBuf,
    /// The socket clients reach the daemon through.
    pub socket: PathBuf,
    /// Whether this invocation targets the user's default setup or a custom
    /// redirected sandbox (which must never touch the user's systemd units).
    pub setup: PathSetup,
}

fn var(name: &str) -> Option<PathBuf> {
    std::env::var_os(name)
        .filter(|v| !v.is_empty())
        .map(PathBuf::from)
}

impl Paths {
    /// From the environment, with `config` from `--config`:
    ///
    /// - config: `--config`, `$SIETCH_CONFIG_DIR`, `$XDG_CONFIG_HOME/sietch`
    ///   or `~/.config/sietch`;
    /// - data: `$SIETCH_HOME`, `$XDG_DATA_HOME/sietch` or
    ///   `~/.local/share/sietch`;
    /// - socket: `$XDG_RUNTIME_DIR/sietch/sietch.sock`, or in the data
    ///   folder without a runtime folder.
    pub fn from_env(config: Option<&Path>) -> Result<Self, Failure> {
        let home = match std::env::var("HOME") {
            Ok(home) if home.starts_with('/') => home.trim_end_matches('/').to_owned(),
            _ => {
                return Err(Failure::new(
                    "$HOME must be set to an absolute path, so `~` in rules means something",
                ));
            }
        };
        let config_dir = config.map(Path::to_owned).unwrap_or_else(|| {
            var("XDG_CONFIG_HOME").map_or_else(
                || Path::new(&home).join(".config/sietch"),
                |base| base.join("sietch"),
            )
        });
        let data_dir = var("SIETCH_HOME").unwrap_or_else(|| {
            var("XDG_DATA_HOME").map_or_else(
                || Path::new(&home).join(".local/share/sietch"),
                |base| base.join("sietch"),
            )
        });
        let socket = var("XDG_RUNTIME_DIR")
            .map_or_else(|| data_dir.clone(), |run| run.join("sietch"))
            .join("sietch.sock");
        let setup = if config.is_some()
            || var("SIETCH_CONFIG_DIR").is_some()
            || var("SIETCH_HOME").is_some()
            || var("SIETCH_UI_LISTEN").is_some()
        {
            PathSetup::Custom
        } else {
            PathSetup::Default
        };
        Ok(Self {
            config_dir,
            home,
            data_dir,
            socket,
            setup,
        })
    }
}
