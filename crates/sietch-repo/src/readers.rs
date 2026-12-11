//! Each device's repository is in a folder of the destination named after
//! the device, and other devices read it with keys of their own: a restic
//! key file per reader, whose password the owner seals to the reader in
//! `sietch/<owner>/readers/<reader>`
//! ([ADR 0011](../../.workflow/decisions/adr/0011-devices-and-read-keys.md)).
//!
//! restic has no read-only keys: any key opens the master key, which both
//! reads and writes. What a reader can't do is sign the owner's records,
//! and the owner's records say which snapshots are its own.

use std::io::Read;
use std::sync::Arc;

use rustic_core::KeyOptions;
use sietch_types::DeviceId;

use crate::records::RECORDS_DIR;
use crate::repo::{Destination, Repo, RepoError};
use crate::storage::{StorageError, StoragePath, Within};

/// The user name on a reader's key file; its host name is the reader.
const READER: &str = "sietch reader";

/// A reader's key file in a repository.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ReaderKey {
    pub file: StoragePath,
    pub reader: DeviceId,
}

impl Destination {
    /// The repository of `device`: the destination's folder named after it.
    pub fn device(&self, device: &DeviceId) -> Result<Self, StorageError> {
        if device.as_str() == RECORDS_DIR {
            return Err(StorageError::InvalidPath {
                path: device.to_string(),
                reason: "a device can't be called `sietch`: that folder holds the records",
            });
        }
        let folder = StoragePath::new(device.as_str())?;
        Ok(Self::new(Arc::new(Within::new(
            self.storage().clone(),
            folder,
        ))))
    }

    /// The readers' key files in this repository. Key files that aren't
    /// sietch's, like the owner's own, are left out.
    pub fn reader_keys(&self) -> Result<Vec<ReaderKey>, StorageError> {
        let mut found = Vec::new();
        for entry in self.storage().list(&StoragePath::new("keys")?)? {
            let mut text = Vec::new();
            self.storage()
                .read(&entry.path, None)?
                .read_to_end(&mut text)
                .map_err(|source| StorageError::Io {
                    operation: "reading",
                    path: entry.path.to_string(),
                    source,
                })?;
            let Ok(key) = serde_json::from_slice::<KeyInfo>(&text) else {
                continue;
            };
            if key.username.as_deref() != Some(READER) {
                continue;
            }
            if let Some(Ok(reader)) = key.hostname.map(DeviceId::new) {
                found.push(ReaderKey {
                    file: entry.path,
                    reader,
                });
            }
        }
        found.sort_by(|a, b| (&a.reader, &a.file).cmp(&(&b.reader, &b.file)));
        Ok(found)
    }

    /// Removes every key file `reader` has; returns how many there were.
    pub fn remove_reader_keys(&self, reader: &DeviceId) -> Result<usize, StorageError> {
        let mut removed = 0;
        for key in self.reader_keys()? {
            if &key.reader == reader {
                self.storage().remove(&key.file)?;
                removed += 1;
            }
        }
        Ok(removed)
    }
}

#[derive(serde::Deserialize)]
struct KeyInfo {
    hostname: Option<String>,
    username: Option<String>,
}

impl Repo {
    /// Adds a key file that opens this repository with `password`, for
    /// `reader`.
    pub fn add_reader_key(&self, reader: &DeviceId, password: &str) -> Result<(), RepoError> {
        let options = KeyOptions::default()
            .hostname(reader.as_str().to_owned())
            .username(READER.to_owned())
            .with_created(true);
        self.rustic_ref()
            .add_key(password, &options)
            .map_err(|err| self.error(&err))?;
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::LocalStorage;

    #[test]
    fn readers_open_the_repository_with_keys_of_their_own() {
        let dir = tempfile::tempdir().unwrap();
        let nas = Destination::new(Arc::new(LocalStorage::new(dir.path())));
        let laptop = DeviceId::new("laptop").unwrap();
        let desk = DeviceId::new("desk").unwrap();
        let phone = DeviceId::new("phone").unwrap();
        let own = nas.device(&laptop).unwrap();
        let repo = own.init("laptop's", None).unwrap();
        assert!(dir.path().join("laptop/config").is_file());
        assert!(own.reader_keys().unwrap().is_empty());

        repo.add_reader_key(&desk, "desk's").unwrap();
        repo.add_reader_key(&phone, "phone's").unwrap();
        let keys = own.reader_keys().unwrap();
        assert_eq!(
            keys.iter().map(|k| k.reader.as_str()).collect::<Vec<_>>(),
            ["desk", "phone"]
        );
        let read = own.open("desk's").unwrap();
        assert_eq!(read.master_key(), repo.master_key());

        assert_eq!(own.remove_reader_keys(&desk).unwrap(), 1);
        assert!(matches!(
            own.open("desk's"),
            Err(RepoError::WrongPassword { .. })
        ));
        own.open("phone's").unwrap();
        own.open("laptop's").unwrap();
        assert_eq!(own.remove_reader_keys(&desk).unwrap(), 0);

        // Another device's repository beside it.
        let theirs = nas.device(&desk).unwrap();
        theirs.init("desk's own", Some(&repo)).unwrap();
        assert!(theirs.reader_keys().unwrap().is_empty());
        assert!(nas.device(&DeviceId::new("sietch").unwrap()).is_err());
    }
}
