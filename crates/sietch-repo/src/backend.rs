//! Adapts a [`Storage`] to rustic's backend traits, so restic repositories
//! live on any storage plugin.
//!
//! The layout is restic's, so plain `restic` reads the result: `config`,
//! `keys/<id>`, `snapshots/<id>`, `index/<id>` and `data/<first two hex
//! digits>/<id>`. sietch's records sit beside them under `sietch/`, which
//! restic ignores and this adapter never touches.

use std::{io::Read, sync::Arc};

use bytes::Bytes;
use rustic_core::{
    BytesList, ErrorKind, FileType, Id, ReadBackend, RusticError, RusticResult, WriteBackend,
};

use crate::storage::{Storage, StorageError, StoragePath};

pub(crate) struct StorageBackend {
    storage: Arc<dyn Storage>,
}

impl StorageBackend {
    pub(crate) fn new(storage: Arc<dyn Storage>) -> Self {
        Self { storage }
    }

    fn read_all(
        &self,
        path: &StoragePath,
        range: Option<std::ops::Range<u64>>,
    ) -> RusticResult<Bytes> {
        let reader = self
            .storage
            .read(path, range)
            .map_err(|err| self.error(err))?;
        self.drain(path, reader)
    }

    fn drain(&self, path: &StoragePath, mut reader: Box<dyn Read + Send>) -> RusticResult<Bytes> {
        let mut data = Vec::new();
        reader.read_to_end(&mut data).map_err(|err| {
            self.error(StorageError::Io {
                operation: "reading",
                path: path.to_string(),
                source: err,
            })
        })?;
        Ok(Bytes::from(data))
    }

    fn error(&self, err: StorageError) -> Box<RusticError> {
        let kind = match err {
            StorageError::InvalidPath { .. } => ErrorKind::Internal,
            StorageError::NotFound(_) | StorageError::Io { .. } => ErrorKind::Backend,
        };
        RusticError::with_source(kind, "Storage at `{location}` failed.", err)
            .attach_context("location", self.storage.location())
    }
}

fn dir(tpe: FileType) -> StoragePath {
    StoragePath::new(tpe.dirname()).expect("restic's folder names are valid paths")
}

fn path(tpe: FileType, id: &Id) -> StoragePath {
    let hex = id.to_hex();
    let hex = hex.as_str();
    let path = match tpe {
        FileType::Config => "config".to_owned(),
        FileType::Pack => format!("data/{}/{hex}", &hex[..2]),
        _ => format!("{}/{hex}", tpe.dirname()),
    };
    StoragePath::new(path).expect("restic's file names are valid paths")
}

impl ReadBackend for StorageBackend {
    fn location(&self) -> String {
        self.storage.location()
    }

    fn list_with_size(&self, tpe: FileType) -> RusticResult<Vec<(Id, u32)>> {
        if tpe == FileType::Config {
            // There's one config, named `config` rather than by its hash;
            // rustic lists it under the empty id when it exists.
            let config = path(tpe, &Id::default());
            return match self.storage.read(&config, None) {
                Ok(reader) => {
                    let len = self.drain(&config, reader)?.len();
                    Ok(vec![(Id::default(), size(len as u64)?)])
                }
                Err(StorageError::NotFound(_)) => Ok(Vec::new()),
                Err(err) => Err(self.error(err)),
            };
        }
        let mut ids = Vec::new();
        for entry in self
            .storage
            .list(&dir(tpe))
            .map_err(|err| self.error(err))?
        {
            // Anything not named like restic's files isn't part of the
            // repository; restic skips it the same way.
            if let Some(id) = Id::parse_some(entry.path.file_name(), tpe) {
                ids.push((id, size(entry.size)?));
            }
        }
        Ok(ids)
    }

    fn read_full(&self, tpe: FileType, id: &Id) -> RusticResult<Bytes> {
        self.read_all(&path(tpe, id), None)
    }

    fn read_partial(
        &self,
        tpe: FileType,
        id: &Id,
        _cacheable: bool,
        offset: u32,
        length: u32,
    ) -> RusticResult<Bytes> {
        let start = u64::from(offset);
        let data = self.read_all(&path(tpe, id), Some(start..start + u64::from(length)))?;
        if data.len() != length as usize {
            return Err(RusticError::new(
                ErrorKind::Backend,
                "`{path}` ended early: wanted {length} bytes from {offset}, got {got}.",
            )
            .attach_context("path", path(tpe, id).to_string())
            .attach_context("length", length.to_string())
            .attach_context("offset", offset.to_string())
            .attach_context("got", data.len().to_string()));
        }
        Ok(data)
    }

    fn warmup_path(&self, tpe: FileType, id: &Id) -> String {
        path(tpe, id).to_string()
    }
}

impl WriteBackend for StorageBackend {
    fn create(&self) -> RusticResult<()> {
        self.storage.create().map_err(|err| self.error(err))
    }

    fn write_bytes(
        &self,
        tpe: FileType,
        id: &Id,
        _cacheable: bool,
        content: BytesList,
    ) -> RusticResult<()> {
        self.storage
            .write(&path(tpe, id), &mut content.reader())
            .map_err(|err| self.error(err))
    }

    fn remove(&self, tpe: FileType, id: &Id, _cacheable: bool) -> RusticResult<()> {
        self.storage
            .remove(&path(tpe, id))
            .map_err(|err| self.error(err))
    }
}

/// rustic counts file sizes in `u32`; restic's packs stay far below that.
fn size(bytes: u64) -> RusticResult<u32> {
    u32::try_from(bytes).map_err(|_| {
        RusticError::new(
            ErrorKind::Backend,
            "A repository file of {bytes} bytes is too large to be restic's.",
        )
        .attach_context("bytes", bytes.to_string())
    })
}

#[cfg(test)]
mod tests {
    use std::{fs, path::Path, process::Command};

    use rustic_core::{
        BackupOptions, CheckOptions, ConfigOptions, Credentials, KeyOptions, PathList, Repository,
        RepositoryBackends, RepositoryOptions, SnapshotOptions,
    };

    use super::*;
    use crate::LocalStorage;

    const PASSWORD: &str = "correct horse";

    fn source(root: &Path) {
        fs::create_dir_all(root.join("docs/taxes")).unwrap();
        fs::write(root.join("docs/notes.txt"), "remember the milk\n").unwrap();
        fs::write(root.join("docs/taxes/2026.csv"), "income,1\n".repeat(5000)).unwrap();
        // Big and varied enough to make several chunks and read packs in
        // parts.
        let noise: Vec<u8> = (0..3_000_000u32)
            .map(|i| (i.wrapping_mul(2_654_435_761) >> 13) as u8)
            .collect();
        fs::write(root.join("docs/photo.raw"), noise).unwrap();
    }

    /// Runs plain restic against the repository, if it is installed. CI sets
    /// `SIETCH_REQUIRE_RESTIC` so a missing restic fails there instead of
    /// skipping.
    fn restic(repo: &Path, args: &[&str]) -> Option<String> {
        let output = match Command::new("restic")
            .arg("--repo")
            .arg(repo)
            .args(args)
            .env("RESTIC_PASSWORD", PASSWORD)
            .env("RESTIC_CACHE_DIR", repo.with_extension("cache"))
            .output()
        {
            Ok(output) => output,
            Err(err) if std::env::var_os("SIETCH_REQUIRE_RESTIC").is_none() => {
                eprintln!("skipping the plain restic check: {err}");
                return None;
            }
            Err(err) => panic!("restic is required here: {err}"),
        };
        assert!(
            output.status.success(),
            "restic {args:?} failed:\n{}{}",
            String::from_utf8_lossy(&output.stdout),
            String::from_utf8_lossy(&output.stderr)
        );
        Some(String::from_utf8_lossy(&output.stdout).into_owned())
    }

    #[test]
    fn a_repository_written_through_storage_is_restics() {
        let dir = tempfile::tempdir().unwrap();
        let src = dir.path().join("src");
        source(&src);
        let dest = dir.path().join("dest");
        let storage: Arc<dyn Storage> = Arc::new(LocalStorage::new(&dest));
        let backends =
            RepositoryBackends::new(Arc::new(StorageBackend::new(storage.clone())), None);
        let credentials = Credentials::password(PASSWORD);

        let repo = Repository::new(&RepositoryOptions::default(), &backends)
            .unwrap()
            .init(
                &credentials,
                &KeyOptions::default(),
                &ConfigOptions::default(),
            )
            .unwrap()
            .to_indexed_ids()
            .unwrap();
        let snapshot = repo
            .backup(
                &BackupOptions::default(),
                &PathList::from_string(src.to_str().unwrap()).unwrap(),
                SnapshotOptions::default()
                    .host(Some("laptop".to_owned()))
                    .to_snapshot()
                    .unwrap(),
            )
            .unwrap();
        // sietch's records share the folder, and neither restic nor rustic
        // may mind them.
        storage
            .write(
                &StoragePath::new("sietch/laptop/1.rec").unwrap(),
                &mut &b"record"[..],
            )
            .unwrap();

        // Opened again from scratch, as another run or computer would.
        let repo = Repository::new(&RepositoryOptions::default(), &backends)
            .unwrap()
            .open(&credentials)
            .unwrap();
        repo.check(CheckOptions::default().read_data(true))
            .unwrap()
            .is_ok()
            .unwrap();
        assert_eq!(repo.get_all_snapshots().unwrap().len(), 1);

        if restic(&dest, &["check", "--read-data"]).is_some() {
            let listed = restic(&dest, &["snapshots", "--json"]).unwrap();
            assert!(listed.contains(&snapshot.id.to_string()), "{listed}");
            let restored = dir.path().join("restored");
            restic(
                &dest,
                &["restore", "latest", "--target", restored.to_str().unwrap()],
            )
            .unwrap();
            let copy = restored.join(src.strip_prefix("/").unwrap());
            for file in ["docs/notes.txt", "docs/taxes/2026.csv", "docs/photo.raw"] {
                assert_eq!(
                    fs::read(copy.join(file)).unwrap(),
                    fs::read(src.join(file)).unwrap(),
                    "{file}"
                );
            }
        }
    }

    #[test]
    fn restic_layout_maps_to_paths() {
        let id: Id = "4bd04f9e94db5bf5ff8fd7c4fbec4bd2e3b4f6b8a77b6f0a7ac55c8f6ab3a3b1"
            .parse()
            .unwrap();
        let hex = id.to_hex();
        assert_eq!(path(FileType::Config, &id).as_str(), "config");
        assert_eq!(
            path(FileType::Key, &id).as_str(),
            format!("keys/{}", hex.as_str())
        );
        assert_eq!(
            path(FileType::Snapshot, &id).as_str(),
            format!("snapshots/{}", hex.as_str())
        );
        assert_eq!(
            path(FileType::Index, &id).as_str(),
            format!("index/{}", hex.as_str())
        );
        assert_eq!(
            path(FileType::Pack, &id).as_str(),
            format!("data/4b/{}", hex.as_str())
        );
    }
}
