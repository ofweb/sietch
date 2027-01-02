//! Reading the config files.

use std::fs;
use std::path::{Path, PathBuf};

use sietch_config::{Config, Loaded, Source};
use sietch_proto::Failure;
use sietch_rules::tilde;

fn display(path: &Path, home: &str) -> String {
    tilde(&path.to_string_lossy(), home)
}

/// `sietch.toml`, then `conf.d/*.toml` by name: each file's path and text.
pub fn read_sources(dir: &Path, home: &str) -> Result<Vec<(PathBuf, String)>, Failure> {
    let main = dir.join("sietch.toml");
    // A new computer has no config yet: that is an empty one, which the
    // first destination and plan are added to.
    let text = match fs::read_to_string(&main) {
        Ok(text) => text,
        Err(err) if err.kind() == std::io::ErrorKind::NotFound => String::new(),
        Err(err) => {
            return Err(crate::failure(
                format!("can't read {}", display(&main, home)),
                &err,
            ));
        }
    };
    let mut files = vec![(main, text)];

    let conf_d = dir.join("conf.d");
    if conf_d.is_dir() {
        let cant_list = |err: std::io::Error| {
            crate::failure(format!("can't list {}", display(&conf_d, home)), &err)
        };
        let mut extra = Vec::new();
        for entry in fs::read_dir(&conf_d).map_err(cant_list)? {
            let path = entry.map_err(cant_list)?.path();
            if path.extension().is_some_and(|ext| ext == "toml") {
                extra.push(path);
            }
        }
        extra.sort();
        for path in extra {
            let text = fs::read_to_string(&path).map_err(|err| {
                crate::failure(format!("can't read {}", display(&path, home)), &err)
            })?;
            files.push((path, text));
        }
    }
    Ok(files)
}

/// How messages name a config file: relative to the config folder.
pub fn name(dir: &Path, path: &Path, home: &str) -> String {
    path.strip_prefix(dir).map_or_else(
        |_| display(path, home),
        |p| p.to_string_lossy().into_owned(),
    )
}

/// Parses and validates config files, with `replace` standing in for one of
/// them: how an edit is checked before it's written. Each problem is a cause.
pub fn load(
    dir: &Path,
    home: &str,
    files: &[(PathBuf, String)],
    replace: Option<(&Path, &str)>,
) -> Result<Loaded, Failure> {
    let names: Vec<String> = files.iter().map(|(p, _)| name(dir, p, home)).collect();
    let sources: Vec<Source<'_>> = files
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
    Config::load(&sources, home).map_err(|problems| Failure {
        message: "the config has problems".to_owned(),
        causes: problems.to_string().lines().map(str::to_owned).collect(),
    })
}

pub(crate) fn check_writable(path: &Path) -> Result<(), Failure> {
    if path.is_symlink() {
        return Err(Failure::new(format!(
            "`{}` is a read-only configuration link. Edit its source instead.",
            path.display()
        )));
    }
    Ok(())
}

/// Writes `text` to `path` by renaming a temporary file over it, so a crash
/// never leaves half a config.
pub fn write_atomic(path: &Path, text: &str, home: &str) -> Result<(), Failure> {
    check_writable(path)?;
    let tmp = path.with_extension("toml.tmp");
    let fail =
        |err: std::io::Error| crate::failure(format!("can't write {}", display(path, home)), &err);
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent).map_err(fail)?;
    }
    fs::write(&tmp, text).map_err(fail)?;
    fs::rename(&tmp, path).map_err(fail)
}
