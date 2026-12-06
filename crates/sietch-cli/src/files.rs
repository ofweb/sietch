//! Finding, reading and writing the config files.

use std::fs;
use std::path::{Path, PathBuf};

use exn::{Exn, ResultExt};
use sietch_config::{Config, Loaded, Source};
use sietch_rules::tilde;

use crate::CliError;

/// The config folder and the files in it, read into memory.
#[derive(Debug)]
pub struct ConfigFiles {
    pub dir: PathBuf,
    pub home: String,
    /// Absolute path and text of `sietch.toml`, then `conf.d/*.toml` by name.
    pub files: Vec<(PathBuf, String)>,
}

/// Where the config lives: `--config`, then `$XDG_CONFIG_HOME/sietch`, then
/// `~/.config/sietch`.
pub fn config_dir(flag: Option<&Path>, home: &str) -> PathBuf {
    if let Some(dir) = flag {
        return dir.to_owned();
    }
    match std::env::var_os("XDG_CONFIG_HOME") {
        Some(base) if !base.is_empty() => PathBuf::from(base).join("sietch"),
        _ => Path::new(home).join(".config/sietch"),
    }
}

pub fn home_dir() -> Result<String, Exn<CliError>> {
    match std::env::var("HOME") {
        Ok(home) if home.starts_with('/') => Ok(home.trim_end_matches('/').to_owned()),
        _ => exn::bail!(CliError::new(
            "$HOME must be set to an absolute path, so `~` in rules means something"
        )),
    }
}

impl ConfigFiles {
    pub fn read(dir: &Path, home: String) -> Result<Self, Exn<CliError>> {
        let main = dir.join("sietch.toml");
        let text = fs::read_to_string(&main).or_raise(|| {
            CliError::new(format!(
                "can't read {}; create it with your plans and rules",
                display(&main, &home)
            ))
        })?;
        let mut files = vec![(main, text)];

        let conf_d = dir.join("conf.d");
        if conf_d.is_dir() {
            let entries = fs::read_dir(&conf_d)
                .or_raise(|| CliError::new(format!("can't list {}", display(&conf_d, &home))))?;
            let mut extra = Vec::new();
            for entry in entries {
                let path = entry
                    .or_raise(|| CliError::new(format!("can't list {}", display(&conf_d, &home))))?
                    .path();
                if path.extension().is_some_and(|ext| ext == "toml") {
                    extra.push(path);
                }
            }
            extra.sort();
            for path in extra {
                let text = fs::read_to_string(&path)
                    .or_raise(|| CliError::new(format!("can't read {}", display(&path, &home))))?;
                files.push((path, text));
            }
        }
        Ok(Self {
            dir: dir.to_owned(),
            home,
            files,
        })
    }

    /// How messages name a config file: relative to the config folder.
    pub fn name(&self, path: &Path) -> String {
        path.strip_prefix(&self.dir).map_or_else(
            |_| display(path, &self.home),
            |p| p.to_string_lossy().into_owned(),
        )
    }

    /// Parses and validates the files as they are.
    pub fn load(&self) -> Result<Loaded, Exn<CliError>> {
        self.load_with(None)
    }

    /// Parses and validates the files, with `replace` standing in for one of
    /// them: how an edit is checked before it's written.
    pub fn load_with(&self, replace: Option<(&Path, &str)>) -> Result<Loaded, Exn<CliError>> {
        let names: Vec<String> = self.files.iter().map(|(p, _)| self.name(p)).collect();
        let sources: Vec<Source<'_>> = self
            .files
            .iter()
            .zip(&names)
            .map(|((path, text), name)| Source {
                name,
                text: match replace {
                    Some((target, new)) if target == path => new,
                    _ => text,
                },
            })
            .collect();
        Config::load(&sources, &self.home).map_err(|problems| {
            Exn::new(CliError::new(format!(
                "the config has problems:\n{}",
                indent(&problems.to_string())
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
pub fn write_atomic(path: &Path, text: &str, home: &str) -> Result<(), Exn<CliError>> {
    let tmp = path.with_extension("toml.tmp");
    let fail = || CliError::new(format!("can't write {}", display(path, home)));
    fs::write(&tmp, text).or_raise(fail)?;
    fs::rename(&tmp, path).or_raise(fail)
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
