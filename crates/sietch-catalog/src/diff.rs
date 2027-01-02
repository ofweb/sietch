//! A run's file versions: what changed between the plan's current versions
//! and the snapshot the run made.

use std::collections::HashMap;

use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use sietch_types::UnixTime;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum FileKind {
    File,
    Dir,
    Symlink,
    /// Devices, pipes and sockets: recorded, never read.
    Other,
}

impl FileKind {
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::File => "file",
            Self::Dir => "dir",
            Self::Symlink => "symlink",
            Self::Other => "other",
        }
    }

    pub fn parse(text: &str) -> Option<Self> {
        Some(match text {
            "file" => Self::File,
            "dir" => Self::Dir,
            "symlink" => Self::Symlink,
            "other" => Self::Other,
            _ => return None,
        })
    }
}

/// What a file holds, by its chunks: equal content has an equal hash in
/// every destination of a setup, as they share chunker parameters.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct ContentHash(pub [u8; 32]);

impl ContentHash {
    pub fn of_chunks<'a>(ids: impl IntoIterator<Item = &'a [u8]>) -> Self {
        let mut hash = Sha256::new();
        for id in ids {
            hash.update(id);
        }
        Self(hash.finalize().into())
    }
}

/// A path in a snapshot.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Listed {
    /// Absolute and `/`-separated.
    pub path: String,
    pub kind: FileKind,
    pub size: u64,
    pub mtime: Option<UnixTime>,
    /// Files only.
    pub content: Option<ContentHash>,
}

/// A plan's current version of a path, and the run it is current since.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Current {
    pub since_run: u64,
    pub version: Listed,
}

/// Counts of files: everything but folders.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Counts {
    /// In the snapshot.
    pub files: u64,
    /// Their total size.
    pub bytes: u64,
    pub files_new: u64,
    pub files_changed: u64,
    pub files_removed: u64,
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct FileChanges {
    /// New versions, current from this run on.
    pub opened: Vec<Listed>,
    /// Versions this run ended: the path and the run they were current
    /// since. A changed path is both closed and opened.
    pub closed: Vec<(String, u64)>,
    pub counts: Counts,
}

/// The versions a run opens and closes, given the plan's current versions
/// and the run's snapshot.
pub fn diff(current: Vec<Current>, listed: Vec<Listed>) -> FileChanges {
    let mut current: HashMap<String, Current> = current
        .into_iter()
        .map(|current| (current.version.path.clone(), current))
        .collect();
    let mut changes = FileChanges::default();
    for version in listed {
        let is_file = version.kind != FileKind::Dir;
        if is_file {
            changes.counts.files += 1;
            changes.counts.bytes += version.size;
        }
        match current.remove(&version.path) {
            Some(old) if old.version == version => {}
            Some(old) => {
                match (old.version.kind != FileKind::Dir, is_file) {
                    (true, true) => changes.counts.files_changed += 1,
                    (true, false) => changes.counts.files_removed += 1,
                    (false, true) => changes.counts.files_new += 1,
                    (false, false) => {}
                }
                changes.closed.push((old.version.path, old.since_run));
                changes.opened.push(version);
            }
            None => {
                if is_file {
                    changes.counts.files_new += 1;
                }
                changes.opened.push(version);
            }
        }
    }
    for (path, gone) in current {
        if gone.version.kind != FileKind::Dir {
            changes.counts.files_removed += 1;
        }
        changes.closed.push((path, gone.since_run));
    }
    changes.closed.sort();
    changes
}

#[cfg(test)]
mod tests {
    use super::*;

    fn file(path: &str, content: &[u8]) -> Listed {
        Listed {
            path: path.to_owned(),
            kind: FileKind::File,
            size: content.len() as u64,
            mtime: Some(UnixTime::from_secs(100)),
            content: Some(ContentHash::of_chunks([content])),
        }
    }

    fn dir(path: &str) -> Listed {
        Listed {
            path: path.to_owned(),
            kind: FileKind::Dir,
            size: 0,
            mtime: Some(UnixTime::from_secs(100)),
            content: None,
        }
    }

    fn since(run: u64, version: Listed) -> Current {
        Current {
            since_run: run,
            version,
        }
    }

    #[test]
    fn a_first_run_opens_everything() {
        let changes = diff(
            vec![],
            vec![dir("/d"), file("/d/a", b"aa"), file("/d/b", b"b")],
        );
        assert_eq!(changes.opened.len(), 3);
        assert!(changes.closed.is_empty());
        assert_eq!(
            changes.counts,
            Counts {
                files: 2,
                bytes: 3,
                files_new: 2,
                files_changed: 0,
                files_removed: 0
            }
        );
    }

    #[test]
    fn changed_new_unchanged_and_removed_files() {
        let current = vec![
            since(1, dir("/d")),
            since(1, file("/d/same", b"s")),
            since(1, file("/d/edited", b"old")),
            since(2, file("/d/gone", b"g")),
            since(1, dir("/d/old-folder")),
        ];
        let listed = vec![
            dir("/d"),
            file("/d/same", b"s"),
            file("/d/edited", b"new"),
            file("/d/added", b"n"),
        ];
        let changes = diff(current, listed);
        let opened: Vec<_> = changes.opened.iter().map(|v| v.path.as_str()).collect();
        assert_eq!(opened, ["/d/edited", "/d/added"]);
        assert_eq!(
            changes.closed,
            [
                ("/d/edited".to_owned(), 1),
                ("/d/gone".to_owned(), 2),
                ("/d/old-folder".to_owned(), 1)
            ]
        );
        assert_eq!(
            (
                changes.counts.files_new,
                changes.counts.files_changed,
                changes.counts.files_removed
            ),
            (1, 1, 1)
        );
        assert_eq!(changes.counts.files, 3);
    }

    #[test]
    fn replacing_a_file_with_a_directory_counts_as_a_removal_and_back_as_an_addition() {
        let removed = diff(vec![since(1, file("/a", b"x"))], vec![dir("/a")]);
        assert_eq!(removed.counts.files_removed, 1);
        assert_eq!(removed.counts.files_changed, 0);
        let added = diff(vec![since(2, dir("/a"))], vec![file("/a", b"x")]);
        assert_eq!(added.counts.files_new, 1);
        assert_eq!(added.counts.files_changed, 0);
    }

    #[test]
    fn a_touched_file_or_a_new_kind_is_a_new_version() {
        let mut touched = file("/a", b"x");
        touched.mtime = Some(UnixTime::from_secs(200));
        let changes = diff(vec![since(1, file("/a", b"x"))], vec![touched]);
        assert_eq!(changes.counts.files_changed, 1);

        let link = Listed {
            kind: FileKind::Symlink,
            content: None,
            ..file("/a", b"")
        };
        let changes = diff(vec![since(1, file("/a", b"x"))], vec![link]);
        assert_eq!(changes.closed.len(), 1);
        assert_eq!(changes.opened[0].kind, FileKind::Symlink);
    }

    #[test]
    fn content_hashes_follow_the_chunks() {
        let ab = ContentHash::of_chunks([&b"a"[..], b"b"]);
        assert_eq!(ab, ContentHash::of_chunks([&b"a"[..], b"b"]));
        assert_ne!(ab, ContentHash::of_chunks([&b"b"[..], b"a"]));
        for kind in [
            FileKind::File,
            FileKind::Dir,
            FileKind::Symlink,
            FileKind::Other,
        ] {
            assert_eq!(FileKind::parse(kind.as_str()), Some(kind));
        }
    }
}
