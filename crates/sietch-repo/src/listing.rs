//! What a snapshot holds, path by path, for the catalog.

use std::path::{Component, Path};

use rustic_core::{
    LsOptions,
    repofile::{Node, NodeType},
};
use sietch_catalog::{ContentHash, FileKind, Listed};
use sietch_types::UnixTime;

use crate::repo::{Repo, RepoError};

impl Repo {
    /// Every path in a snapshot, absolute and `/`-separated, folders
    /// included.
    pub fn listing(self, snapshot: &str) -> Result<Vec<Listed>, RepoError> {
        let location = self.location().to_owned();
        let rustic = |err: Box<rustic_core::RusticError>| RepoError::Rustic {
            location: location.clone(),
            message: err.display_log(),
        };
        let snap = self
            .rustic_ref()
            .get_snapshots(&[snapshot])
            .map_err(|_| RepoError::NoSnapshot(snapshot.to_owned()))?
            .pop()
            .ok_or_else(|| RepoError::NoSnapshot(snapshot.to_owned()))?;
        let repo = self.into_rustic().to_indexed_ids().map_err(&rustic)?;
        let root = repo
            .node_from_snapshot_and_path(&snap, "/")
            .map_err(&rustic)?;
        let mut listed = Vec::new();
        for item in repo
            .ls(&root, &LsOptions::default().recursive(true))
            .map_err(&rustic)?
        {
            let (path, node) = item.map_err(&rustic)?;
            listed.push(listed_of(&path, &node));
        }
        Ok(listed)
    }

    /// The repository's master key, which the records in it are encrypted
    /// with keys derived from: whoever can read the backups can read them.
    pub fn master_key(&self) -> Vec<u8> {
        let key = self.rustic_ref().key();
        [key.encrypt, key.mac.k, key.mac.r].concat()
    }
}

pub(crate) fn listed_of(path: &Path, node: &Node) -> Listed {
    let kind = match node.node_type {
        NodeType::File => FileKind::File,
        NodeType::Dir => FileKind::Dir,
        NodeType::Symlink { .. } => FileKind::Symlink,
        _ => FileKind::Other,
    };
    let content = (kind == FileKind::File).then(|| {
        let ids: Vec<_> = node
            .content
            .iter()
            .flatten()
            .map(|id| id.to_hex())
            .collect();
        ContentHash::of_chunks(ids.iter().map(|id| id.as_str().as_bytes()))
    });
    Listed {
        path: absolute(path),
        kind,
        size: if kind == FileKind::File {
            node.meta.size
        } else {
            0
        },
        mtime: node
            .meta
            .mtime
            .map(|mtime| UnixTime::from_secs(mtime.as_second())),
        content,
    }
}

/// `/` and the path's names joined with `/`, whatever the platform.
fn absolute(path: &Path) -> String {
    let mut absolute = String::new();
    for component in path.components() {
        if let Component::Normal(name) = component {
            absolute.push('/');
            absolute.push_str(&name.to_string_lossy());
        }
    }
    if absolute.is_empty() {
        absolute.push('/');
    }
    absolute
}
