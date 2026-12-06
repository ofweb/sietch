//! The storage interface every destination goes through (ADR 0008).
//!
//! It mirrors the planned `storage` world of `sietch:plugin@1`: plain paths,
//! no directories of their own, and nothing restic-specific. Restic's layout
//! is mapped onto it by the backend adapter, and sietch's records live beside
//! it under `sietch/`.

use std::{fmt, io::Read, ops::Range};

use sietch_types::ByteSize;

/// A file's place in a destination: relative, `/`-separated, and the same on
/// every platform, so a folder written on one computer reads on another.
///
/// The empty path is the destination's root, and only makes sense to
/// [`Storage::list`]. Names starting with `.` are reserved for a plugin's own
/// use (the `local` plugin's half-written files), so they are never valid here
/// and never listed.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct StoragePath(String);

impl StoragePath {
    pub const ROOT: Self = Self(String::new());

    pub fn new(path: impl Into<String>) -> Result<Self, StorageError> {
        let path = path.into();
        if !path.is_empty() {
            for name in path.split('/') {
                if let Err(reason) = check_name(name) {
                    return Err(StorageError::InvalidPath { path, reason });
                }
            }
        }
        Ok(Self(path))
    }

    /// The path of `name` inside this one.
    pub fn join(&self, name: &str) -> Result<Self, StorageError> {
        if self.0.is_empty() {
            Self::new(name)
        } else {
            Self::new(format!("{}/{name}", self.0))
        }
    }

    pub fn as_str(&self) -> &str {
        &self.0
    }

    pub fn is_root(&self) -> bool {
        self.0.is_empty()
    }

    /// The last name in the path; empty for the root.
    pub fn file_name(&self) -> &str {
        self.0.rsplit('/').next().unwrap_or_default()
    }

    /// The names from the root down.
    pub fn names(&self) -> impl Iterator<Item = &str> {
        self.0.split('/').filter(|name| !name.is_empty())
    }
}

fn check_name(name: &str) -> Result<(), &'static str> {
    if name.is_empty() {
        Err("it has an empty name (`//`, or a `/` at either end)")
    } else if name.starts_with('.') {
        Err("names starting with `.` are reserved")
    } else if name.contains(['\\', '\0', ':']) {
        Err("names can't contain `\\`, `:` or NUL")
    } else {
        Ok(())
    }
}

impl fmt::Display for StoragePath {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        if self.0.is_empty() {
            f.write_str("/")
        } else {
            f.write_str(&self.0)
        }
    }
}

/// A file found by [`Storage::list`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Entry {
    pub path: StoragePath,
    pub size: u64,
}

/// What a destination reports about itself.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct StorageInfo {
    /// Whether these credentials can remove files. Add-only credentials keep
    /// a device that is broken into from deleting backups (ADR 0008).
    pub can_delete: bool,
    /// Space taken by the destination's files, when the provider can say.
    pub used: Option<ByteSize>,
}

#[derive(Debug, thiserror::Error)]
pub enum StorageError {
    #[error("`{path}` isn't a valid storage path: {reason}")]
    InvalidPath { path: String, reason: &'static str },
    #[error("`{0}` doesn't exist")]
    NotFound(StoragePath),
    #[error("{operation} `{path}` failed")]
    Io {
        operation: &'static str,
        path: String,
        #[source]
        source: std::io::Error,
    },
}

/// A destination's files.
///
/// Every destination is a storage plugin, and this is the plugin interface as
/// Rust sees it: the native `local` plugin implements it directly, and WASM
/// plugins will through the plugin host. Implementations must be safe to call
/// from several threads at once, since rustic reads and writes packs in
/// parallel.
///
/// Readers never see half a file: a file appears whole when [`write`]
/// returns, or not at all.
///
/// [`write`]: Storage::write
pub trait Storage: Send + Sync {
    /// Where the files are, for messages (`local:/mnt/usb/sietch`).
    fn location(&self) -> String;

    /// Makes the destination ready to be written. Creating one that already
    /// exists succeeds and changes nothing.
    fn create(&self) -> Result<(), StorageError>;

    fn info(&self) -> Result<StorageInfo, StorageError>;

    /// Every file under `dir`, at any depth, in no particular order. A `dir`
    /// that doesn't exist has no files: like object stores, a destination
    /// has no empty folders.
    fn list(&self, dir: &StoragePath) -> Result<Vec<Entry>, StorageError>;

    /// Reads a file, or the part of it in `range`. A range past the end
    /// yields the bytes that exist.
    fn read(
        &self,
        path: &StoragePath,
        range: Option<Range<u64>>,
    ) -> Result<Box<dyn Read + Send>, StorageError>;

    /// Writes a whole file, replacing any file already at `path`.
    fn write(&self, path: &StoragePath, data: &mut dyn Read) -> Result<(), StorageError>;

    /// Removes a file. Removing one that doesn't exist succeeds, so an
    /// interrupted cleanup can simply run again.
    fn remove(&self, path: &StoragePath) -> Result<(), StorageError>;
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn paths_are_relative_and_slash_separated() {
        let path = StoragePath::new("data/ab/abcdef").unwrap();
        assert_eq!(path.file_name(), "abcdef");
        assert_eq!(path.names().collect::<Vec<_>>(), ["data", "ab", "abcdef"]);
        assert_eq!(
            StoragePath::ROOT.join("keys").unwrap().join("k1").unwrap(),
            StoragePath::new("keys/k1").unwrap()
        );
        assert!(StoragePath::ROOT.is_root());
        assert_eq!(StoragePath::ROOT.to_string(), "/");
    }

    #[test]
    fn paths_that_could_escape_or_differ_by_platform_are_refused() {
        for bad in [
            "/abs",
            "trailing/",
            "a//b",
            "..",
            "a/../b",
            ".",
            ".tmp",
            "a\\b",
            "C:",
            "nul\0",
        ] {
            let err = StoragePath::new(bad).unwrap_err();
            assert!(
                matches!(err, StorageError::InvalidPath { .. }),
                "{bad:?} gave {err}"
            );
        }
    }
}
