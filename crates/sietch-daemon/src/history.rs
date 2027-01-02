//! Config history: every change the daemon makes to this device's config
//! files is written here first, with the files as they were before it, so
//! any change can be undone.
//!
//! It lives in the config folder (`.history/<id>.json`), next to what it's
//! the history of, so it's kept as long as the config is, and copied with
//! it. sietch reads config only from `sietch.toml` and `conf.d/`, so it's
//! never read as config.

use std::collections::BTreeMap;
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::Mutex;

use serde::{Deserialize, Serialize};
use sietch_proto::{ConfigChange, Failure};
use sietch_types::UnixTime;

use crate::config;
use crate::settings;

/// How many changes are kept; older ones go.
const KEEP: usize = 200;

/// Config writes happen on the core and on threads of their own; one at a
/// time, so each change's "before" is what the previous one left.
static WRITING: Mutex<()> = Mutex::new(());

#[derive(Debug, Serialize, Deserialize)]
struct Entry {
    #[serde(flatten)]
    change: ConfigChange,
    /// Every config file as it was before the change, by name.
    before: BTreeMap<String, String>,
}

fn folder(dir: &Path) -> PathBuf {
    dir.join(".history")
}

fn entry_path(dir: &Path, id: u64) -> PathBuf {
    folder(dir).join(format!("{id}.json"))
}

fn ids(dir: &Path) -> Vec<u64> {
    let mut ids: Vec<u64> = fs::read_dir(folder(dir))
        .into_iter()
        .flatten()
        .flatten()
        .filter_map(|entry| {
            entry
                .file_name()
                .to_str()?
                .strip_suffix(".json")?
                .parse()
                .ok()
        })
        .collect();
    ids.sort_unstable();
    ids
}

fn read(dir: &Path, id: u64) -> Result<Entry, Failure> {
    let path = entry_path(dir, id);
    let text = fs::read_to_string(&path).map_err(|err| match err.kind() {
        std::io::ErrorKind::NotFound => {
            Failure::new(format!("there's no change #{id} in the config history"))
        }
        _ => crate::failure(format!("can't read change #{id}"), &err),
    })?;
    serde_json::from_str(&text)
        .map_err(|err| crate::failure(format!("change #{id} can't be read"), &err))
}

/// One file to write (`Some`) or remove (`None`), by name.
pub type Write = (String, Option<String>);

/// Records the change, then makes it: `writes` are relative to the config
/// folder and already checked. Files whose text doesn't change are left
/// out; with none left, nothing is written or recorded (`None`).
pub fn save(
    dir: &Path,
    home: &str,
    writes: Vec<Write>,
    summary: String,
    now: UnixTime,
) -> Result<Option<ConfigChange>, Failure> {
    let _writing = WRITING
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    let before = settings::local_files(dir, home)?;
    let writes: Vec<Write> = writes
        .into_iter()
        .filter(|(name, text)| before.get(name) != text.as_ref())
        .collect();
    if writes.is_empty() {
        return Ok(None);
    }
    // Check the whole batch before recording history or changing any files.
    for (name, _) in &writes {
        config::check_writable(&dir.join(name))?;
    }
    let change = ConfigChange {
        id: ids(dir).last().map_or(1, |last| last + 1),
        at: now,
        summary,
        files: writes.iter().map(|(name, _)| name.clone()).collect(),
    };
    let entry = Entry {
        change: change.clone(),
        before,
    };
    let text = serde_json::to_string_pretty(&entry)
        .map_err(|err| crate::failure("can't write the config history", &err))?;
    fs::create_dir_all(folder(dir))
        .map_err(|err| crate::failure("can't make the config history folder", &err))?;
    fs::write(entry_path(dir, change.id), text)
        .map_err(|err| crate::failure("can't write the config history", &err))?;

    for (name, text) in &writes {
        let path = dir.join(name);
        match text {
            Some(text) => config::write_atomic(&path, text, home)?,
            None => fs::remove_file(&path).or_else(|err| match err.kind() {
                std::io::ErrorKind::NotFound => Ok(()),
                _ => Err(crate::failure(format!("can't remove {name}"), &err)),
            })?,
        }
    }

    let all = ids(dir);
    for old in &all[..all.len().saturating_sub(KEEP)] {
        let _ = fs::remove_file(entry_path(dir, *old));
    }
    Ok(Some(change))
}

/// The answer when a save changed nothing.
pub fn unchanged() -> Failure {
    Failure::new("nothing to save: the files already say that")
}

/// The changes, newest first.
pub fn list(dir: &Path) -> Result<Vec<ConfigChange>, Failure> {
    ids(dir)
        .into_iter()
        .rev()
        .map(|id| read(dir, id).map(|entry| entry.change))
        .collect()
}

/// What putting the config back as it was before change `id` writes: each
/// file as it was then, and `conf.d` files that didn't exist then removed.
/// The change it describes and its writes.
pub fn reverting(dir: &Path, home: &str, id: u64) -> Result<(ConfigChange, Vec<Write>), Failure> {
    let entry = read(dir, id)?;
    let now = settings::local_files(dir, home)?;
    let mut writes: Vec<Write> = now
        .keys()
        .filter(|name| !entry.before.contains_key(*name) && *name != settings::MAIN)
        .map(|name| (name.clone(), None))
        .collect();
    writes.extend(
        entry
            .before
            .into_iter()
            .map(|(name, text)| (name, Some(text))),
    );
    Ok((entry.change, writes))
}

/// The config files `writes` would leave, by name.
pub fn after(current: &BTreeMap<String, String>, writes: &[Write]) -> BTreeMap<String, String> {
    let mut files = current.clone();
    for (name, text) in writes {
        match text {
            Some(text) => files.insert(name.clone(), text.clone()),
            None => files.remove(name),
        };
    }
    files
}

#[cfg(all(test, unix))]
mod tests {
    use super::*;

    #[test]
    fn managed_config_blocks_the_whole_edit_before_history_is_written() {
        let temp = tempfile::tempdir().unwrap();
        let dir = temp.path();
        fs::create_dir(dir.join("conf.d")).unwrap();
        fs::write(dir.join(settings::MAIN), "# original").unwrap();
        let source = dir.join("declarative");
        fs::write(&source, "# managed").unwrap();
        let name = "conf.d/nixos.toml";
        std::os::unix::fs::symlink(&source, dir.join(name)).unwrap();
        for change in [Some("# edit".to_owned()), None] {
            let writes = vec![
                (settings::MAIN.into(), Some("# changed".into())),
                (name.into(), change),
            ];
            let error = save(
                dir,
                "/home/user",
                writes,
                "edit".into(),
                UnixTime::from_secs(1),
            )
            .unwrap_err();
            assert!(error.message.contains(name));
            assert!(dir.join(name).is_symlink());
            assert_eq!(
                fs::read_to_string(dir.join(settings::MAIN)).unwrap(),
                "# original"
            );
            assert!(list(dir).unwrap().is_empty());
        }
    }
}
