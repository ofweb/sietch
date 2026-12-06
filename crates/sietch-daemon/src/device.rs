//! Who this device is: its id, and the key it signs its records with.

use std::fs::{self, OpenOptions};
use std::io::{ErrorKind, Write};
use std::path::{Path, PathBuf};

use sietch_catalog::DeviceKey;
use sietch_config::Config;
use sietch_proto::Failure;
use sietch_types::DeviceId;

/// The key file's name, in the config folder.
pub const KEY_FILE: &str = "device.key";

/// The device id: the config's `[device] id`, or else the hostname's.
pub fn device_id(config: &Config) -> DeviceId {
    config
        .device
        .id
        .clone()
        .unwrap_or_else(|| DeviceId::from_hostname(&sietch_os::hostname()))
}

/// The device's signing key, made the first time it's needed. It sits with
/// the config rather than with the data, so deleting the data and syncing
/// again leaves the device the same one. It is the one secret sietch keeps
/// on disk: it only signs records and can't read any backup.
pub fn device_key(config_dir: &Path) -> Result<DeviceKey, Failure> {
    let path = config_dir.join(KEY_FILE);
    match fs::read_to_string(&path) {
        Ok(text) => {
            return DeviceKey::from_file(&text).map_err(|err| problem(&path, &err));
        }
        Err(err) if err.kind() == ErrorKind::NotFound => {}
        Err(err) => return Err(problem(&path, &err)),
    }
    let mut seed = [0_u8; 32];
    getrandom::fill(&mut seed)
        .map_err(|err| Failure::new(format!("can't make a device key: {err}")))?;
    let key = DeviceKey::from_seed(seed);
    match create_private(&path) {
        Ok(mut file) => {
            file.write_all(key.to_file().as_bytes())
                .and_then(|()| file.sync_all())
                .map_err(|err| problem(&path, &err))?;
            Ok(key)
        }
        // Another process made it first: use theirs.
        Err(err) if err.kind() == ErrorKind::AlreadyExists => {
            let text = fs::read_to_string(&path).map_err(|err| problem(&path, &err))?;
            DeviceKey::from_file(&text).map_err(|err| problem(&path, &err))
        }
        Err(err) => Err(problem(&path, &err)),
    }
}

fn create_private(path: &PathBuf) -> std::io::Result<fs::File> {
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent)?;
    }
    let mut options = OpenOptions::new();
    options.write(true).create_new(true);
    #[cfg(unix)]
    std::os::unix::fs::OpenOptionsExt::mode(&mut options, 0o600);
    options.open(path)
}

fn problem(path: &Path, err: &dyn std::error::Error) -> Failure {
    crate::failure(format!("the device key {}", path.display()), err)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_key_is_made_once_and_kept_private() {
        let dir = tempfile::tempdir().unwrap();
        let config = dir.path().join("config");
        let key = device_key(&config).unwrap();
        assert_eq!(device_key(&config).unwrap().public(), key.public());
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let mode = fs::metadata(config.join(KEY_FILE))
                .unwrap()
                .permissions()
                .mode();
            assert_eq!(mode & 0o777, 0o600);
        }
        fs::write(config.join(KEY_FILE), "something else\n").unwrap();
        let err = device_key(&config).err().unwrap();
        assert!(err.causes[0].contains("not a sietch device key"), "{err:?}");
    }

    #[test]
    fn the_config_names_the_device() {
        let mut config = Config::default();
        assert_eq!(
            device_id(&config),
            DeviceId::from_hostname(&sietch_os::hostname())
        );
        config.device.id = Some(DeviceId::new("laptop").unwrap());
        assert_eq!(device_id(&config).as_str(), "laptop");
    }
}
