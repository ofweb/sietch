//! The records sietch keeps beside the repositories: `sietch/<device>/`
//! holds each device's records, the public keys they're signed with, and
//! the passwords to its repository it sealed for each reader, in
//! `readers/<reader>`. restic and rustic never look in the folder, and each
//! device's repository is in a folder of its own.

use std::collections::{BTreeMap, BTreeSet};
use std::io::Read;

use sietch_catalog::{Kind, file_name, parse_file_name};
use sietch_types::DeviceId;

use crate::Destination;
use crate::storage::{StorageError, StoragePath};

/// The folder records are in.
pub const RECORDS_DIR: &str = "sietch";
/// A device's public key, in its records folder.
pub const PUBLIC_KEY_FILE: &str = "device.pub";
/// A joining device's proof that it was invited, in its records folder.
pub const JOIN_FILE: &str = "join";
/// The folder of sealed read keys, in a device's records folder.
pub const READERS_DIR: &str = "readers";

/// One device's files in a destination.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct DeviceRecords {
    /// Each record's sequence, and whether it is a checkpoint.
    pub records: BTreeMap<u64, Kind>,
    pub public_key: bool,
    pub join: bool,
    /// The devices it sealed a read key for.
    pub readers: BTreeSet<DeviceId>,
}

impl DeviceRecords {
    /// The latest checkpoint, where a reader without a position starts.
    pub fn latest_checkpoint(&self) -> Option<u64> {
        self.records
            .iter()
            .rev()
            .find(|(_, kind)| **kind == Kind::Checkpoint)
            .map(|(sequence, _)| *sequence)
    }
}

fn reading(path: &StoragePath, source: std::io::Error) -> StorageError {
    StorageError::Io {
        operation: "reading",
        path: path.to_string(),
        source,
    }
}

fn device_dir(device: &DeviceId) -> Result<StoragePath, StorageError> {
    StoragePath::new(RECORDS_DIR)?.join(device.as_str())
}

fn reader_path(owner: &DeviceId, reader: &DeviceId) -> Result<StoragePath, StorageError> {
    device_dir(owner)?.join(READERS_DIR)?.join(reader.as_str())
}

impl Destination {
    /// Every device's records. Files that aren't records, and folders that
    /// aren't device ids, are left alone.
    pub fn list_records(&self) -> Result<BTreeMap<DeviceId, DeviceRecords>, StorageError> {
        let mut devices: BTreeMap<DeviceId, DeviceRecords> = BTreeMap::new();
        for entry in self.storage().list(&StoragePath::new(RECORDS_DIR)?)? {
            let mut names = entry.path.names().skip(1);
            let (Some(device), Some(name)) = (names.next(), names.next()) else {
                continue;
            };
            let Ok(device) = DeviceId::new(device) else {
                continue;
            };
            let rest = names.next();
            if let Some(reader) = rest {
                if name == READERS_DIR
                    && names.next().is_none()
                    && let Ok(reader) = DeviceId::new(reader)
                {
                    devices.entry(device).or_default().readers.insert(reader);
                }
                continue;
            }
            if name == PUBLIC_KEY_FILE {
                devices.entry(device).or_default().public_key = true;
            } else if name == JOIN_FILE {
                devices.entry(device).or_default().join = true;
            } else if let Some((sequence, kind)) = parse_file_name(name) {
                devices
                    .entry(device)
                    .or_default()
                    .records
                    .insert(sequence, kind);
            }
        }
        Ok(devices)
    }

    pub fn read_record(
        &self,
        device: &DeviceId,
        sequence: u64,
        kind: Kind,
    ) -> Result<Vec<u8>, StorageError> {
        let path = device_dir(device)?.join(&file_name(sequence, kind))?;
        let mut bytes = Vec::new();
        self.storage()
            .read(&path, None)?
            .read_to_end(&mut bytes)
            .map_err(|source| reading(&path, source))?;
        Ok(bytes)
    }

    pub fn write_record(
        &self,
        device: &DeviceId,
        sequence: u64,
        kind: Kind,
        bytes: &[u8],
    ) -> Result<(), StorageError> {
        let path = device_dir(device)?.join(&file_name(sequence, kind))?;
        self.storage().write(&path, &mut &bytes[..])
    }

    pub fn read_public_key(&self, device: &DeviceId) -> Result<String, StorageError> {
        self.read_device_file(device, PUBLIC_KEY_FILE)
    }

    pub fn write_public_key(&self, device: &DeviceId, text: &str) -> Result<(), StorageError> {
        self.write_device_file(device, PUBLIC_KEY_FILE, text)
    }

    pub fn read_join(&self, device: &DeviceId) -> Result<String, StorageError> {
        self.read_device_file(device, JOIN_FILE)
    }

    pub fn write_join(&self, device: &DeviceId, text: &str) -> Result<(), StorageError> {
        self.write_device_file(device, JOIN_FILE, text)
    }

    /// The read key `owner` sealed for `reader`.
    pub fn read_reader(
        &self,
        owner: &DeviceId,
        reader: &DeviceId,
    ) -> Result<Vec<u8>, StorageError> {
        let path = reader_path(owner, reader)?;
        let mut bytes = Vec::new();
        self.storage()
            .read(&path, None)?
            .read_to_end(&mut bytes)
            .map_err(|source| reading(&path, source))?;
        Ok(bytes)
    }

    pub fn write_reader(
        &self,
        owner: &DeviceId,
        reader: &DeviceId,
        sealed: &[u8],
    ) -> Result<(), StorageError> {
        self.storage()
            .write(&reader_path(owner, reader)?, &mut &sealed[..])
    }

    pub fn remove_reader(&self, owner: &DeviceId, reader: &DeviceId) -> Result<(), StorageError> {
        self.storage().remove(&reader_path(owner, reader)?)
    }

    fn read_device_file(&self, device: &DeviceId, name: &str) -> Result<String, StorageError> {
        let path = device_dir(device)?.join(name)?;
        let mut text = String::new();
        self.storage()
            .read(&path, None)?
            .read_to_string(&mut text)
            .map_err(|source| reading(&path, source))?;
        Ok(text)
    }

    fn write_device_file(
        &self,
        device: &DeviceId,
        name: &str,
        text: &str,
    ) -> Result<(), StorageError> {
        let path = device_dir(device)?.join(name)?;
        self.storage().write(&path, &mut text.as_bytes())
    }
}

#[cfg(test)]
mod tests {
    use std::sync::Arc;

    use super::*;
    use crate::LocalStorage;

    #[test]
    fn records_are_listed_by_device() {
        let dir = tempfile::tempdir().unwrap();
        let dest = Destination::new(Arc::new(LocalStorage::new(dir.path())));
        let laptop = DeviceId::new("laptop").unwrap();
        let desk = DeviceId::new("desk").unwrap();
        assert!(dest.list_records().unwrap().is_empty());

        dest.write_record(&laptop, 1, Kind::Checkpoint, b"one")
            .unwrap();
        dest.write_record(&laptop, 2, Kind::Delta, b"two").unwrap();
        dest.write_public_key(&laptop, "key\n").unwrap();
        dest.write_join(&desk, "proof\n").unwrap();
        dest.write_reader(&laptop, &desk, b"sealed").unwrap();
        dest.write_reader(&laptop, &laptop, b"own").unwrap();
        std::fs::create_dir_all(dir.path().join("sietch/laptop/readers/x")).unwrap();
        std::fs::write(dir.path().join("sietch/laptop/readers/x/deeper"), "").unwrap();
        dest.write_record(&desk, 21, Kind::Checkpoint, b"x")
            .unwrap();
        // Not records.
        std::fs::write(dir.path().join("sietch/laptop/notes.txt"), "").unwrap();
        std::fs::create_dir_all(dir.path().join("sietch/not a device")).unwrap();
        std::fs::write(
            dir.path().join("sietch/not a device/0000000000000001.rec"),
            "",
        )
        .unwrap();

        let listed = dest.list_records().unwrap();
        assert_eq!(listed.len(), 2);
        let records = &listed[&laptop];
        assert!(records.public_key);
        assert_eq!(
            records
                .records
                .iter()
                .map(|(s, k)| (*s, *k))
                .collect::<Vec<_>>(),
            [(1, Kind::Checkpoint), (2, Kind::Delta)]
        );
        assert_eq!(records.latest_checkpoint(), Some(1));
        assert_eq!(listed[&desk].latest_checkpoint(), Some(21));
        assert!(!listed[&desk].public_key);
        assert!(listed[&desk].join && !records.join);
        assert_eq!(dest.read_join(&desk).unwrap(), "proof\n");
        assert_eq!(
            records
                .readers
                .iter()
                .map(DeviceId::as_str)
                .collect::<Vec<_>>(),
            ["desk", "laptop"]
        );
        assert_eq!(dest.read_reader(&laptop, &desk).unwrap(), b"sealed");
        dest.remove_reader(&laptop, &desk).unwrap();
        assert!(matches!(
            dest.read_reader(&laptop, &desk),
            Err(StorageError::NotFound(_))
        ));

        assert_eq!(dest.read_record(&laptop, 2, Kind::Delta).unwrap(), b"two");
        assert_eq!(dest.read_public_key(&laptop).unwrap(), "key\n");
        assert!(matches!(
            dest.read_record(&laptop, 3, Kind::Delta),
            Err(StorageError::NotFound(_))
        ));
    }
}
