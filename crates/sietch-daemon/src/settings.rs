//! Settings as records ([ADR 0011](../../docs/adr/0011-joining-members-and-settings.md)):
//! each device publishes its config files when they change, and writes the
//! edits of its files that hold, its own or the administrator's, whichever
//! is newest.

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

/// What syncing the settings did.
#[derive(Debug, Default)]
pub struct SettingsSync {
    /// Files written from edits made elsewhere.
    pub written: Vec<String>,
    pub problem: Option<Failure>,
}

/// Publishes this device's own edits, then writes the ones that hold.
pub fn sync(shared: &mut Shared, dir: &Path, home: &str, now: UnixTime) -> SettingsSync {
    let mut done = SettingsSync::default();
    if let Err(problem) =
        publish(shared, dir, home, now).and_then(|()| apply(shared, dir, home, &mut done))
    {
        done.problem = Some(problem);
    }
    done
}

/// Makes each file that changed here since it was last published or
/// written an edit.
fn publish(shared: &mut Shared, dir: &Path, home: &str, now: UnixTime) -> Result<(), Failure> {
    let local = local_files(dir, home)?;
    if local.is_empty() {
        return Ok(());
    }
    let seen = shared.config_seen().map_err(|e| shared_failed(&e))?;
    let mut changes: Vec<(String, Option<String>)> = local
        .iter()
        .filter(|(path, text)| seen.get(*path) != Some(*text))
        .map(|(path, text)| (path.clone(), Some(text.clone())))
        .collect();
    changes.extend(
        seen.keys()
            .filter(|path| !local.contains_key(*path))
            .map(|path| (path.clone(), None)),
    );
    if changes.is_empty() {
        return Ok(());
    }
    let this = shared.device().clone();
    shared
        .commit(now, |writer| {
            for (path, text) in &changes {
                writer.edit_config(&this, path, now, text.as_deref())?;
            }
            Ok(())
        })
        .map_err(|e| shared_failed(&e))?;
    for (path, text) in &changes {
        shared
            .set_config_seen(path, text.as_deref())
            .map_err(|e| shared_failed(&e))?;
    }
    Ok(())
}

/// Writes the edits of this device's files that hold and differ from what
/// is here, if the config still loads with them.
fn apply(
    shared: &mut Shared,
    dir: &Path,
    home: &str,
    done: &mut SettingsSync,
) -> Result<(), Failure> {
    let local = local_files(dir, home)?;
    if local.is_empty() {
        return Ok(());
    }
    let this = shared.device().clone();
    let holding = shared
        .effective_config(&this)
        .map_err(|e| shared_failed(&e))?;
    let mut new = local.clone();
    let mut changed = Vec::new();
    for (path, edit) in holding {
        if new.get(&path) == edit.text.as_ref() {
            continue;
        }
        if !is_config_path(&path) || (path == MAIN && edit.text.is_none()) {
            return Err(Failure::new(format!(
                "`{}` changed `{path}` for this device, which isn't a config file it can \
                 change; nothing was written",
                edit.editor
            )));
        }
        match &edit.text {
            Some(text) => new.insert(path.clone(), text.clone()),
            None => new.remove(&path),
        };
        changed.push((path, edit.editor));
    }
    if changed.is_empty() {
        return Ok(());
    }
    let editors: Vec<String> = changed.iter().map(|(_, e)| format!("`{e}`")).collect();
    check_files(&new, home, &this).map_err(|failure| Failure {
        message: format!(
            "the settings {} made for this device don't work here, so they weren't written",
            editors.join(", ")
        ),
        causes: std::iter::once(failure.message)
            .chain(failure.causes)
            .collect(),
    })?;
    for (path, editor) in changed {
        let file = dir.join(&path);
        match new.get(&path) {
            Some(text) => {
                if let Some(parent) = file.parent() {
                    std::fs::create_dir_all(parent)
                        .map_err(|err| crate::failure("can't make conf.d", &err))?;
                }
                config::write_atomic(&file, text, home)?;
            }
            None => std::fs::remove_file(&file)
                .map_err(|err| crate::failure(format!("can't remove {path}"), &err))?,
        }
        shared
            .set_config_seen(&path, new.get(&path).map(String::as_str))
            .map_err(|e| shared_failed(&e))?;
        eprintln!("settings: `{editor}` changed {path}");
        done.written.push(path);
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_config_files_can_be_named() {
        for ok in ["sietch.toml", "conf.d/work.toml", "conf.d/a.b.toml"] {
            assert!(is_config_path(ok), "{ok}");
        }
        for bad in [
            "conf.d/.toml",
            "conf.d/.hidden.toml",
            "conf.d/../sietch.toml",
            "conf.d/sub/x.toml",
            "../x.toml",
            "/etc/x.toml",
            "conf.d/x.txt",
            "device.key",
        ] {
            assert!(!is_config_path(bad), "{bad}");
        }
    }

    fn device(id: &str) -> DeviceId {
        DeviceId::new(id).unwrap()
    }

    fn shared(id: &str) -> Shared {
        let mut shared = Shared::open_in_memory(device(id), "0").unwrap();
        shared.start_new_device().unwrap();
        shared
    }

    /// Applies `from`'s records to `to`.
    fn replicate(from: &Shared, to: &mut Shared) {
        let at = to
            .position(from.device())
            .unwrap()
            .map_or(0, |p| p.sequence);
        for record in from.outbox(at + 1).unwrap() {
            to.apply(&record.header, &record.body).unwrap();
        }
    }

    #[test]
    fn local_edits_are_published_and_newer_ones_from_elsewhere_written() {
        let dir = tempfile::tempdir().unwrap();
        let home = "/home/u";
        let main = dir.path().join(MAIN);
        let at = UnixTime::from_secs;
        let key = sietch_catalog::DeviceKey::from_seed([1; 32]).public();
        std::fs::write(&main, "[device]\nid = \"desk\"\n").unwrap();
        let mut desk = shared("desk");
        let mut laptop = shared("laptop");
        for shared in [&desk, &laptop] {
            shared.set_administrator(&device("laptop"), key).unwrap();
        }
        assert!(sync(&mut desk, dir.path(), home, at(10)).problem.is_none());
        let edits = desk.config_edits(&device("desk")).unwrap();
        assert_eq!(edits.len(), 1);
        assert_eq!(edits[0].edited_at, at(10));
        // Nothing changed: no new edit.
        sync(&mut desk, dir.path(), home, at(20));
        assert_eq!(
            desk.config_edits(&device("desk")).unwrap()[0].edited_at,
            at(10)
        );

        // The administrator edits the desk's sietch.toml; the desk writes it.
        let edit = |laptop: &mut Shared, when: i64, text: &str| {
            laptop
                .commit(at(when), |writer| {
                    writer.edit_config(&device("desk"), MAIN, at(when), Some(text))
                })
                .unwrap();
        };
        let theirs = "[device]\nid = \"desk\"\n# from the laptop\n";
        edit(&mut laptop, 30, theirs);
        replicate(&laptop, &mut desk);
        let done = sync(&mut desk, dir.path(), home, at(40));
        assert!(done.problem.is_none(), "{done:?}");
        assert_eq!(done.written, [MAIN]);
        assert_eq!(std::fs::read_to_string(&main).unwrap(), theirs);
        // Writing it isn't an edit of the desk's own.
        assert_eq!(desk.config_edits(&device("desk")).unwrap().len(), 2);

        // A later local edit holds over an older one from the laptop.
        let mine = "[device]\nid = \"desk\"\n# mine\n";
        std::fs::write(&main, mine).unwrap();
        edit(&mut laptop, 45, "[device]\nid = \"desk\"\n# older\n");
        replicate(&laptop, &mut desk);
        let done = sync(&mut desk, dir.path(), home, at(50));
        assert!(done.written.is_empty(), "{done:?}");
        assert_eq!(std::fs::read_to_string(&main).unwrap(), mine);

        // An edit that would rename the device isn't written.
        edit(&mut laptop, 60, "[device]\nid = \"other\"\n");
        replicate(&laptop, &mut desk);
        let done = sync(&mut desk, dir.path(), home, at(70));
        let problem = done.problem.unwrap();
        assert!(problem.message.contains("`laptop`"), "{problem:?}");
        assert_eq!(std::fs::read_to_string(&main).unwrap(), mine);

        // A file removed here is published as removed.
        std::fs::create_dir_all(dir.path().join("conf.d")).unwrap();
        std::fs::write(dir.path().join("conf.d/x.toml"), "").unwrap();
        edit(&mut laptop, 75, "[device]\nid = \"desk\"\n# mine\n");
        replicate(&laptop, &mut desk);
        sync(&mut desk, dir.path(), home, at(80));
        std::fs::remove_file(dir.path().join("conf.d/x.toml")).unwrap();
        sync(&mut desk, dir.path(), home, at(90));
        let removed = desk
            .config_edits(&device("desk"))
            .unwrap()
            .into_iter()
            .find(|e| e.path == "conf.d/x.toml")
            .unwrap();
        assert_eq!((removed.edited_at, removed.text), (at(90), None));
    }
}
