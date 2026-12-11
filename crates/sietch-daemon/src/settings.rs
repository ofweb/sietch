//! Settings as records ([ADR 0011](../../.workflow/decisions/adr/0011-devices-and-read-keys.md)):
//! each device publishes its config files when they change, so every other
//! device can see how it is set up. Nobody changes another device's
//! settings: they are its own.

use std::collections::BTreeMap;
use std::path::Path;

use sietch_config::{Config, Loaded, Source};
use sietch_proto::Failure;
use sietch_store::Shared;
use sietch_types::{DeviceId, UnixTime};

use crate::config;

/// The main config file, which every device has.
pub const MAIN: &str = "sietch.toml";

fn shared_failed(err: &sietch_store::SharedError) -> Failure {
    crate::failure("the shared database failed", err)
}

/// Whether `path` names a config file: `sietch.toml`, or a `.toml` file
/// directly in `conf.d/`. Edits from elsewhere are never written outside
/// these.
pub fn is_config_path(path: &str) -> bool {
    path == MAIN
        || path.strip_prefix("conf.d/").is_some_and(|name| {
            name.len() > ".toml".len()
                && name.ends_with(".toml")
                && !name.starts_with('.')
                && !name.contains(['/', '\\'])
        })
}

/// This device's config files, by name, as they are on disk. Empty when
/// there's no `sietch.toml` yet.
pub fn local_files(dir: &Path, home: &str) -> Result<BTreeMap<String, String>, Failure> {
    if !dir.join(MAIN).exists() {
        return Ok(BTreeMap::new());
    }
    Ok(config::read_sources(dir, home)?
        .into_iter()
        .map(|(path, text)| (config::name(dir, &path, home), text))
        .collect())
}

/// Loads config files given by name, `sietch.toml` first as a device reads
/// them.
pub fn load_files(files: &BTreeMap<String, String>, home: &str) -> Result<Loaded, Failure> {
    let mut sources: Vec<Source<'_>> = files
        .iter()
        .map(|(name, text)| Source { name, text })
        .collect();
    sources.sort_by_key(|source| (source.name != MAIN, source.name));
    if sources.first().is_none_or(|first| first.name != MAIN) {
        return Err(Failure::new("there is no sietch.toml"));
    }
    Config::load(&sources, home).map_err(|problems| Failure {
        message: "the config has problems".to_owned(),
        causes: problems.to_string().lines().map(str::to_owned).collect(),
    })
}

/// Checks that `files` are a config `device` can use: they load, and they
/// name the device as it is.
pub fn check_files(
    files: &BTreeMap<String, String>,
    home: &str,
    device: &DeviceId,
) -> Result<Loaded, Failure> {
    let loaded = load_files(files, home)?;
    let named = crate::device_id(&loaded.config);
    if &named != device {
        return Err(Failure::new(format!(
            "it would make `{device}` another device, `{named}`; a device's id is changed on \
             the device itself"
        )));
    }
    Ok(loaded)
}

/// Publishes this device's config files that changed since it last did,
/// and that the ones gone are gone.
pub fn publish(shared: &mut Shared, dir: &Path, home: &str, now: UnixTime) -> Result<(), Failure> {
    let local = local_files(dir, home)?;
    if local.is_empty() {
        return Ok(());
    }
    let this = shared.device().clone();
    let published: BTreeMap<String, String> = shared
        .config_files(&this)
        .map_err(|e| shared_failed(&e))?
        .into_iter()
        .map(|(path, _, text)| (path, text))
        .collect();
    let mut changes: Vec<(&str, Option<&str>)> = local
        .iter()
        .filter(|(path, text)| published.get(*path) != Some(*text))
        .map(|(path, text)| (path.as_str(), Some(text.as_str())))
        .collect();
    changes.extend(
        published
            .keys()
            .filter(|path| !local.contains_key(*path))
            .map(|path| (path.as_str(), None)),
    );
    if changes.is_empty() {
        return Ok(());
    }
    shared
        .commit(now, |writer| {
            for (path, text) in &changes {
                writer.set_config_file(path, now, *text)?;
            }
            Ok(())
        })
        .map_err(|e| shared_failed(&e))?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_config_files_can_be_named() {
        for good in ["sietch.toml", "conf.d/work.toml"] {
            assert!(is_config_path(good), "{good}");
        }
        for bad in [
            "other.toml",
            "conf.d/.toml",
            "conf.d/.hidden.toml",
            "conf.d/a/b.toml",
            "conf.d/x.txt",
            "../sietch.toml",
            "conf.d/..\\x.toml",
        ] {
            assert!(!is_config_path(bad), "{bad}");
        }
    }

    #[test]
    fn changed_files_are_published_once() {
        let dir = tempfile::tempdir().unwrap();
        let home = dir.path().to_str().unwrap();
        let config = dir.path().join("config");
        std::fs::create_dir_all(config.join("conf.d")).unwrap();
        let mut shared = Shared::open_in_memory(DeviceId::new("desk").unwrap(), "0").unwrap();
        shared.start_new_device().unwrap();
        let now = UnixTime::from_secs(1_767_571_200);

        // No config yet: nothing to publish.
        publish(&mut shared, &config, home, now).unwrap();
        assert!(shared.outbox(0).unwrap().is_empty());

        std::fs::write(config.join(MAIN), "[device]\nid = \"desk\"\n").unwrap();
        std::fs::write(config.join("conf.d/work.toml"), "# work\n").unwrap();
        publish(&mut shared, &config, home, now).unwrap();
        let this = DeviceId::new("desk").unwrap();
        let files = shared.config_files(&this).unwrap();
        assert_eq!(
            files.iter().map(|(p, _, _)| p.as_str()).collect::<Vec<_>>(),
            ["conf.d/work.toml", "sietch.toml"]
        );
        let records = shared.outbox(0).unwrap().len();
        publish(&mut shared, &config, home, now).unwrap();
        assert_eq!(shared.outbox(0).unwrap().len(), records);

        std::fs::remove_file(config.join("conf.d/work.toml")).unwrap();
        publish(&mut shared, &config, home, now).unwrap();
        assert_eq!(shared.config_files(&this).unwrap().len(), 1);
    }
}
