//! Finding, reading and writing the config files.

use std::fs;
use std::path::{Path, PathBuf};

use er::*;
use sietch_config::Loaded;
use sietch_rules::tilde;

use sietch_proto::{Request, Response};
use sietch_types::DeviceId;

use crate::client::{answer, unexpected};
use crate::{CliError, Env};

/// The config folder and the files in it, read into memory.
#[derive(Debug)]
pub struct ConfigFiles {
    pub dir: PathBuf,
    pub home: String,
    /// Absolute path and text of `sietch.toml`, then `conf.d/*.toml` by name.
    pub files: Vec<(PathBuf, String)>,
    /// Another device's config, as it published it: to look at, not to
    /// change.
    pub remote: Option<DeviceId>,
}

impl ConfigFiles {
    pub fn read(dir: &Path, home: String) -> ErResult<Self, CliError> {
        let files = sietch_daemon::read_sources(dir, &home).map_err(crate::client::failure)?;
        Ok(Self {
            dir: dir.to_owned(),
            home,
            files,
            remote: None,
        })
    }

    /// Another device's config files, from the daemon.
    pub fn read_remote(env: &Env, device: &DeviceId) -> ErResult<Self, CliError> {
        let response = answer(
            env,
            Request::ConfigShow {
                device: Some(device.clone()),
            },
        )?;
        let Response::Config(view) = response else {
            return Err(unexpected(&response));
        };
        // Names only: nothing is read or written there.
        let dir = PathBuf::from(format!("/{device}"));
        Ok(Self {
            files: view
                .files
                .into_iter()
                .map(|file| (dir.join(file.path), file.text))
                .collect(),
            dir,
            home: view.home,
            remote: Some(view.device),
        })
    }

    /// Writes one of this device's files. Another device's settings are
    /// its own: they're changed on it.
    pub fn save(&self, path: &Path, text: &str) -> ErResult<(), CliError> {
        match &self.remote {
            None => write_atomic(path, text, &self.home),
            Some(device) => er_bail!(CliError::new(format!(
                "`{device}`'s settings are its own: change them on `{device}`"
            ))),
        }
    }

    /// How messages name a config file: relative to the config folder.
    pub fn name(&self, path: &Path) -> String {
        path.strip_prefix(&self.dir).map_or_else(
            |_| display(path, &self.home),
            |p| p.to_string_lossy().into_owned(),
        )
    }

    /// Parses and validates the files as they are.
    pub fn load(&self) -> ErResult<Loaded, CliError> {
        self.load_with(None)
    }

    /// Parses and validates the files, with `replace` standing in for one of
    /// them: how an edit is checked before it's written.
    pub fn load_with(&self, replace: Option<(&Path, &str)>) -> ErResult<Loaded, CliError> {
        sietch_daemon::load(&self.dir, &self.home, &self.files, replace).map_err(|failure| {
            er_new!(CliError::new(format!(
                "{}:\n{}",
                failure.message,
                indent(&failure.causes.join("\n"))
            )))
        })
    }

    /// The path of the file a rule origin names.
    pub fn path_named(&self, name: &str) -> Option<&Path> {
        self.files
            .iter()
            .map(|(p, _)| p.as_path())
            .find(|p| self.name(p) == name)
    }

    pub fn text_of(&self, path: &Path) -> Option<&str> {
        self.files
            .iter()
            .find(|(p, _)| p == path)
            .map(|(_, t)| t.as_str())
    }
}

/// Writes `text` to `path` by renaming a temporary file over it, so a crash
/// never leaves half a config.
pub fn write_atomic(path: &Path, text: &str, home: &str) -> ErResult<(), CliError> {
    let tmp = path.with_extension("toml.tmp");
    let fail = || CliError::new(format!("can't write {}", display(path, home)));
    fs::write(&tmp, text).er(fail)?;
    fs::rename(&tmp, path).er(fail)
}

pub fn display(path: &Path, home: &str) -> String {
    tilde(&path.to_string_lossy(), home)
}

pub fn indent(text: &str) -> String {
    text.lines()
        .map(|line| format!("  {line}"))
        .collect::<Vec<_>>()
        .join("\n")
}
