//! Direct, read-only client for one enrolled repository. No daemon, admin
//! session, signing key or local backup configuration is required.
//! The caller supplies provider-enforced read-only credentials and a device
//! keystore callback. A restic reader key alone cannot enforce read-only access.
use secrecy::{ExposeSecret, SecretString};
use sietch_catalog::{PublicKey, RecordKey, read_key_context};
use sietch_proto::{CatalogEntry, DumpFormat, FileVersion};
use sietch_repo::{Destination, Entry, Storage, StorageError, StorageInfo, StoragePath};
use sietch_store::Shared;
use sietch_types::{DestinationId, DeviceId};
use std::io::{Read, Write};
use std::ops::Range;
use std::sync::Arc;

#[derive(Debug, thiserror::Error)]
pub enum Error {
    #[error("Storage unavailable: {0}")]
    Storage(#[from] StorageError),
    #[error("Cannot read repository: {0}")]
    Repository(#[from] sietch_repo::RepoError),
    #[error("Cannot load catalog: {0}")]
    Catalog(#[from] sietch_store::SharedError),
    #[error("Untrusted record: {0}")]
    Record(#[from] sietch_catalog::RecordError),
    #[error("Missing or outdated catalog records")]
    Incomplete,
    #[error("Unlock this device or renew its repository access")]
    Locked,
    #[error("The selected version is unavailable in this repository")]
    Unavailable,
}

/// Pinned during trusted enrollment. Never learn these keys from storage.
pub struct Enrollment {
    pub owner: DeviceId,
    pub reader: DeviceId,
    pub destination: DestinationId,
    pub signing: PublicKey,
}

pub struct Reader {
    grant: Enrollment,
    place: Destination,
    db: Shared,
    sequence: u64,
}

impl Reader {
    /// Build a fresh in-memory catalog, rejecting gaps, bad signatures and
    /// rollback below the sequence previously retained by the phone.
    pub fn refresh(
        grant: Enrollment,
        storage: Arc<dyn Storage>,
        minimum_sequence: u64,
        unlock: impl FnOnce(&[u8], &[u8]) -> Option<SecretString>,
    ) -> Result<Self, Error> {
        let place = Destination::new(Arc::new(ReadOnly(storage)));
        let owner = &grant.owner;
        let sealed = place.read_reader(owner, &grant.reader)?;
        let context = read_key_context(owner.as_str(), grant.reader.as_str());
        let password = unlock(&sealed, &context).ok_or(Error::Locked)?;
        let repo = place.device(owner)?.open(password.expose_secret())?;
        let key = RecordKey::derive(&repo.master_key());
        let mut db = Shared::open_in_memory(grant.reader.clone(), env!("CARGO_PKG_VERSION"))?;
        let records = place
            .list_records()?
            .remove(owner)
            .ok_or(Error::Incomplete)?;
        let start = records.latest_checkpoint().ok_or(Error::Incomplete)?;
        let mut sequence = None::<u64>;
        for (&number, &kind) in records.records.range(start..) {
            if sequence.is_some_and(|last| last.checked_add(1) != Some(number)) {
                return Err(Error::Incomplete);
            }
            let bytes = place.read_record(owner, number, kind)?;
            let (header, body) = sietch_catalog::open(&bytes, &key, &grant.signing)?;
            header.expect(owner, number, kind)?;
            db.apply(&header, &body)?;
            sequence = Some(number);
        }
        let sequence = sequence
            .filter(|n| *n >= minimum_sequence)
            .ok_or(Error::Incomplete)?;
        Ok(Self {
            grant,
            place,
            db,
            sequence,
        })
    }

    pub fn sequence(&self) -> u64 {
        self.sequence
    }

    pub fn list(&self, folder: &str) -> Result<Vec<CatalogEntry>, Error> {
        let mut entries = self.db.ls(&self.grant.owner, folder, None)?;
        entries.retain(|entry| entry.destination == self.grant.destination);
        Ok(entries)
    }

    pub fn versions(&self, path: &str) -> Result<Vec<FileVersion>, Error> {
        let mut versions = self.db.history(&self.grant.owner, path, None)?;
        versions.retain(|entry| entry.destination == self.grant.destination);
        Ok(versions)
    }

    /// Resolve the exact signed run again. Never accept a raw snapshot selector
    /// from the UI or substitute a newer version after cleanup.
    pub fn open(
        &self,
        path: &str,
        run: u64,
        output: impl Write,
        unlock: impl FnOnce(&[u8], &[u8]) -> Option<SecretString>,
    ) -> Result<(), Error> {
        let version = self
            .versions(path)?
            .into_iter()
            .find(|v| v.since_run == run && v.kind == sietch_catalog::FileKind::File)
            .ok_or(Error::Unavailable)?;
        if !matches!(version.snapshot.len(), 8 | 64)
            || !version.snapshot.bytes().all(|b| b.is_ascii_hexdigit())
        {
            return Err(Error::Unavailable);
        }
        let owner = &self.grant.owner;
        let sealed = self.place.read_reader(owner, &self.grant.reader)?;
        let context = read_key_context(owner.as_str(), self.grant.reader.as_str());
        let password = unlock(&sealed, &context).ok_or(Error::Locked)?;
        let repo = self.place.device(owner)?.open(password.expose_secret())?;
        // Existing records contain short snapshot IDs. In addition to
        // rustic's unique lookup, check the selected node against the
        // signed chunk list identity before exposing even one byte.
        let dump = repo.dumping(&version.snapshot, path, DumpFormat::Raw)?;
        let entry = dump.entry();
        if entry.kind != version.kind
            || entry.size != version.size.as_bytes()
            || version.content.is_none()
            || entry.content.map(|c| hex::encode(c.0)) != version.content
        {
            return Err(Error::Unavailable);
        }
        dump.write_to(output)?;
        Ok(())
    }
}

struct ReadOnly(Arc<dyn Storage>);
fn denied() -> StorageError {
    StorageError::Io {
        operation: "writing",
        path: "read-only repository".into(),
        source: std::io::ErrorKind::PermissionDenied.into(),
    }
}
impl Storage for ReadOnly {
    fn location(&self) -> String {
        self.0.location()
    }
    fn info(&self) -> Result<StorageInfo, StorageError> {
        let mut info = self.0.info()?;
        info.can_delete = false;
        Ok(info)
    }
    fn list(&self, dir: &StoragePath) -> Result<Vec<Entry>, StorageError> {
        self.0.list(dir)
    }
    fn read(
        &self,
        path: &StoragePath,
        range: Option<Range<u64>>,
    ) -> Result<Box<dyn Read + Send>, StorageError> {
        self.0.read(path, range)
    }
    fn create(&self) -> Result<(), StorageError> {
        Err(denied())
    }
    fn write(&self, _: &StoragePath, _: &mut dyn Read) -> Result<(), StorageError> {
        Err(denied())
    }
    fn remove(&self, _: &StoragePath) -> Result<(), StorageError> {
        Err(denied())
    }
}
