//! The `local` storage plugin: a folder on a disk or a mounted share.
//!
//! It is native until the plugin host exists (ADR 0008), and implements the
//! same interface WASM plugins will.

use std::{
    fs::{self, File},
    io::{self, Read, Seek, SeekFrom},
    ops::Range,
    path::{Path, PathBuf},
    sync::atomic::{AtomicU64, Ordering},
};

use sietch_types::ByteSize;

use crate::storage::{Entry, Storage, StorageError, StorageInfo, StoragePath};

/// A destination folder.
#[derive(Debug)]
pub struct LocalStorage {
    root: PathBuf,
    pinned: Option<(File, String)>,
    /// With the process id, keeps half-written files' names apart. Two
    /// computers sharing the folder only clash when writing the same final
    /// name, which then holds the same content: restic names files by their
    /// hash, and each device writes only its own records.
    next_temp: AtomicU64,
}

impl LocalStorage {
    pub fn new(root: impl Into<PathBuf>) -> Self {
        Self {
            root: root.into(),
            pinned: None,
            next_temp: AtomicU64::new(0),
        }
    }

    /// Keep a verified mount alive while using its descriptor-relative path.
    pub fn pinned(root: PathBuf, handle: File, display: String) -> Self {
        Self {
            pinned: Some((handle, display)),
            ..Self::new(root)
        }
    }

    pub fn root(&self) -> &Path {
        &self.root
    }

    fn local_path(&self, path: &StoragePath) -> PathBuf {
        let mut local = self.root.clone();
        local.extend(path.names());
        local
    }

    fn walk(&self, dir: &StoragePath, entries: &mut Vec<Entry>) -> Result<(), StorageError> {
        let local = self.local_path(dir);
        let read_dir = match fs::read_dir(&local) {
            Ok(read_dir) => read_dir,
            Err(err) if err.kind() == io::ErrorKind::NotFound => return Ok(()),
            Err(err) => return Err(io_error("listing", &local, err)),
        };
        for entry in read_dir {
            let entry = entry.map_err(|err| io_error("listing", &local, err))?;
            // Names that aren't valid storage paths (half-written files,
            // anything a person or another tool left here) aren't the
            // destination's files.
            let Some(path) = entry.file_name().to_str().and_then(|n| dir.join(n).ok()) else {
                continue;
            };
            // Follows symlinks, so a folder linked in from elsewhere counts.
            let meta = fs::metadata(entry.path())
                .map_err(|err| io_error("listing", &entry.path(), err))?;
            if meta.is_dir() {
                self.walk(&path, entries)?;
            } else if meta.is_file() {
                entries.push(Entry {
                    path,
                    size: meta.len(),
                });
            }
        }
        Ok(())
    }

    fn write_temp(&self, temp: &Path, data: &mut dyn Read) -> io::Result<()> {
        let mut file = File::create_new(temp)?;
        io::copy(data, &mut file)?;
        file.sync_all()
    }
}

impl Storage for LocalStorage {
    fn location(&self) -> String {
        self.pinned.as_ref().map_or_else(
            || format!("local:{}", self.root.display()),
            |(_, path)| format!("local:{path}"),
        )
    }

    /// Makes the folder, but not its parents: a folder on a disk that isn't
    /// plugged in must not quietly become one on the system disk.
    fn create(&self) -> Result<(), StorageError> {
        if self.root.is_dir() {
            return Ok(());
        }
        fs::create_dir(&self.root).map_err(|err| io_error("creating", &self.root, err))
    }

    fn info(&self) -> Result<StorageInfo, StorageError> {
        // The folder may not be made yet, but the disk it goes on must be
        // there: an unplugged disk is unreachable, not an empty destination.
        if !self.root.is_dir() {
            let parent = self.root.parent().unwrap_or(&self.root);
            fs::read_dir(parent).map_err(|err| io_error("opening", parent, err))?;
        }
        let used = self
            .list(&StoragePath::ROOT)?
            .iter()
            .map(|entry| entry.size)
            .sum();
        Ok(StorageInfo {
            // Whoever can write a folder can delete from it: local folders
            // don't protect against ransomware (ADR 0008).
            can_delete: true,
            used: Some(ByteSize::from_bytes(used)),
            add_only: None,
            add_only_warning: None,
        })
    }

    fn list(&self, dir: &StoragePath) -> Result<Vec<Entry>, StorageError> {
        let mut entries = Vec::new();
        self.walk(dir, &mut entries)?;
        Ok(entries)
    }

    fn read(
        &self,
        path: &StoragePath,
        range: Option<Range<u64>>,
    ) -> Result<Box<dyn Read + Send>, StorageError> {
        let local = self.local_path(path);
        let mut file = replacing(|| File::open(&local)).map_err(|err| match err.kind() {
            io::ErrorKind::NotFound => StorageError::NotFound(path.clone()),
            _ => io_error("reading", &local, err),
        })?;
        match range {
            None => Ok(Box::new(file)),
            Some(range) => {
                file.seek(SeekFrom::Start(range.start))
                    .map_err(|err| io_error("reading", &local, err))?;
                Ok(Box::new(file.take(range.end.saturating_sub(range.start))))
            }
        }
    }

    fn write(&self, path: &StoragePath, data: &mut dyn Read) -> Result<(), StorageError> {
        let local = self.local_path(path);
        let dir = local.parent().unwrap_or(&self.root);
        fs::create_dir_all(dir).map_err(|err| io_error("creating", dir, err))?;
        // Written beside the final name, so the rename stays on one file
        // system and is atomic: readers see the whole file or none of it.
        let temp = dir.join(format!(
            ".{}.{}-{}.tmp",
            path.file_name(),
            std::process::id(),
            self.next_temp.fetch_add(1, Ordering::Relaxed)
        ));
        let written = self
            .write_temp(&temp, data)
            .and_then(|()| replacing(|| fs::rename(&temp, &local)));
        if let Err(err) = written {
            // Best effort: a leftover is skipped by `list` and harmless.
            let _ = fs::remove_file(&temp);
            return Err(io_error("writing", &local, err));
        }
        sync_dir(dir).map_err(|err| io_error("writing", &local, err))
    }

    fn remove(&self, path: &StoragePath) -> Result<(), StorageError> {
        let local = self.local_path(path);
        match fs::remove_file(&local) {
            Err(err) if err.kind() != io::ErrorKind::NotFound => {
                Err(io_error("removing", &local, err))
            }
            _ => Ok(()),
        }
    }
}

/// Runs `io` again while Windows refuses it because another writer is
/// replacing the same file: until the old file is gone, opening it or
/// renaming onto it is "access denied". Elsewhere it runs once.
fn replacing<T>(mut io: impl FnMut() -> io::Result<T>) -> io::Result<T> {
    let mut tries = 0;
    loop {
        match io() {
            Err(err)
                if cfg!(windows) && err.kind() == io::ErrorKind::PermissionDenied && tries < 50 =>
            {
                tries += 1;
                std::thread::sleep(std::time::Duration::from_millis(10));
            }
            done => return done,
        }
    }
}

/// Makes a rename durable: without it, a crash can lose a file that `write`
/// already reported as written.
#[cfg(unix)]
fn sync_dir(dir: &Path) -> io::Result<()> {
    File::open(dir)?.sync_all()
}

/// Windows can't open a directory as a file, and NTFS journals renames.
#[cfg(not(unix))]
fn sync_dir(_dir: &Path) -> io::Result<()> {
    Ok(())
}

fn io_error(operation: &'static str, path: &Path, source: io::Error) -> StorageError {
    StorageError::Io {
        operation,
        path: path.display().to_string(),
        source,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn path(path: &str) -> StoragePath {
        StoragePath::new(path).unwrap()
    }

    fn read(storage: &dyn Storage, at: &str, range: Option<Range<u64>>) -> Vec<u8> {
        let mut data = Vec::new();
        storage
            .read(&path(at), range)
            .unwrap()
            .read_to_end(&mut data)
            .unwrap();
        data
    }

    fn write(storage: &dyn Storage, at: &str, data: &[u8]) {
        storage.write(&path(at), &mut &data[..]).unwrap();
    }

    fn listed(storage: &dyn Storage, dir: &str) -> Vec<(String, u64)> {
        let mut entries: Vec<_> = storage
            .list(&path(dir))
            .unwrap()
            .into_iter()
            .map(|entry| (entry.path.as_str().to_owned(), entry.size))
            .collect();
        entries.sort();
        entries
    }

    /// What every storage plugin must do, independent of rustic.
    fn behaves_as_storage(storage: &dyn Storage) {
        storage.create().unwrap();
        storage.create().unwrap();
        assert_eq!(listed(storage, ""), []);

        write(storage, "config", b"cfg");
        write(storage, "data/ab/abcd", b"0123456789");
        write(storage, "sietch/laptop/1.rec", b"record");
        assert_eq!(
            listed(storage, ""),
            [
                ("config".to_owned(), 3),
                ("data/ab/abcd".to_owned(), 10),
                ("sietch/laptop/1.rec".to_owned(), 6),
            ]
        );
        assert_eq!(listed(storage, "data"), [("data/ab/abcd".to_owned(), 10)]);
        assert_eq!(listed(storage, "snapshots"), []);

        assert_eq!(read(storage, "data/ab/abcd", None), b"0123456789");
        assert_eq!(read(storage, "data/ab/abcd", Some(2..5)), b"234");
        assert_eq!(read(storage, "data/ab/abcd", Some(8..20)), b"89");
        assert!(matches!(
            storage.read(&path("keys/missing"), None),
            Err(StorageError::NotFound(missing)) if missing == path("keys/missing")
        ));

        write(storage, "config", b"replaced");
        assert_eq!(read(storage, "config", None), b"replaced");

        storage.remove(&path("data/ab/abcd")).unwrap();
        storage.remove(&path("data/ab/abcd")).unwrap();
        assert_eq!(listed(storage, "data"), []);

        let info = storage.info().unwrap();
        assert_eq!(info.used, Some(ByteSize::from_bytes(8 + 6)));
    }

    #[test]
    fn a_local_folder_behaves_as_storage() {
        let dir = tempfile::tempdir().unwrap();
        let storage = LocalStorage::new(dir.path().join("dest"));
        behaves_as_storage(&storage);
        assert!(storage.info().unwrap().can_delete);
        assert!(storage.location().starts_with("local:"));
    }

    #[test]
    fn half_written_files_are_never_listed_or_left_behind() {
        let dir = tempfile::tempdir().unwrap();
        let storage = LocalStorage::new(dir.path());
        storage.create().unwrap();

        struct Failing;
        impl Read for Failing {
            fn read(&mut self, _: &mut [u8]) -> io::Result<usize> {
                Err(io::Error::other("the source went away"))
            }
        }
        let err = storage
            .write(&path("data/ab/abcd"), &mut Failing)
            .unwrap_err();
        assert!(matches!(err, StorageError::Io { .. }), "{err}");
        assert_eq!(fs::read_dir(dir.path().join("data/ab")).unwrap().count(), 0);

        // A crash between writing and renaming leaves a dotted file behind,
        // and so do people and other tools; none of them are the
        // destination's files.
        fs::write(dir.path().join("data/ab/.abcd.1-0.tmp"), b"partial").unwrap();
        fs::write(dir.path().join(".DS_Store"), b"").unwrap();
        assert_eq!(listed(&storage, ""), []);
    }

    #[test]
    fn many_threads_write_and_read_at_once() {
        let dir = tempfile::tempdir().unwrap();
        let storage = LocalStorage::new(dir.path());
        storage.create().unwrap();
        std::thread::scope(|scope| {
            for thread in 0..8u8 {
                let storage = &storage;
                scope.spawn(move || {
                    for round in 0..20u8 {
                        let at = format!("data/{thread:02x}/{round:02x}");
                        let data = vec![thread ^ round; 1000 + usize::from(round)];
                        write(storage, &at, &data);
                        // Everyone also rewrites one shared name: readers
                        // must always see some writer's whole file.
                        write(storage, "config", &data);
                        assert_eq!(read(storage, &at, None), data);
                        let config = read(storage, "config", None);
                        assert!(config.len() >= 1000 && config.iter().all(|b| *b == config[0]));
                    }
                });
            }
        });
        assert_eq!(storage.list(&path("data")).unwrap().len(), 8 * 20);
    }
}
