//! Checks: that a repository holds everything its index and snapshots
//! say, and optionally that every pack reads back as it was written.

use rustic_core::CheckOptions;

use crate::repo::{Repo, RepoError};

/// What a check found.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Checked {
    pub snapshots: u64,
    /// Problems with what's stored.
    pub errors: Vec<String>,
    /// Oddities that harm nothing stored.
    pub warnings: Vec<String>,
}

impl Repo {
    /// Checks the repository's index and every snapshot's structure, and
    /// with `read_data` reads every pack back.
    pub fn check(&self, read_data: bool) -> Result<Checked, RepoError> {
        let repo = self.rustic_ref();
        let snapshots = repo
            .get_all_snapshots()
            .map_err(|err| self.error(&err))?
            .len();
        let results = repo
            .check(CheckOptions::default().read_data(read_data))
            .map_err(|err| self.error(&err))?;
        let mut checked = Checked {
            snapshots: snapshots as u64,
            ..Checked::default()
        };
        for (level, finding) in results.0 {
            // rustic_core doesn't export the level's type, only its Debug.
            if format!("{level:?}") == "Warn" {
                checked.warnings.push(finding.to_string());
            } else {
                checked.errors.push(finding.to_string());
            }
        }
        Ok(checked)
    }
}

// Not on Windows yet: backups take `/`-separated paths until M13 (ADR 0007).
#[cfg(all(test, not(windows)))]
mod tests {
    use std::{fs, sync::Arc};

    use sietch_types::{PlanId, UnixTime};

    use crate::{BackupRequest, Destination, LocalStorage, Progress};

    #[test]
    fn a_whole_repository_passes_and_a_damaged_one_does_not() {
        let dir = tempfile::tempdir().unwrap();
        let src = dir.path().join("src");
        fs::create_dir(&src).unwrap();
        fs::write(src.join("a"), "some data to keep".repeat(100)).unwrap();
        let dest = Destination::new(Arc::new(LocalStorage::new(dir.path().join("dest"))));
        let repo = dest.init("pw", None).unwrap();
        let src = src.to_str().unwrap().to_owned();
        let request = BackupRequest {
            plan: PlanId::new("docs").unwrap(),
            roots: vec![src.clone()],
            paths: vec![src],
            time: Some(UnixTime::from_secs(1_796_558_400)),
            host: Some("laptop".into()),
        };
        repo.backup(&request, &Arc::new(Progress::default()))
            .unwrap();

        let checked = dest.open("pw").unwrap().check(true).unwrap();
        assert_eq!(checked.snapshots, 1);
        assert!(checked.errors.is_empty(), "{:?}", checked.errors);

        // Damage every data pack.
        for entry in walk(&dir.path().join("dest/data")) {
            let mut bytes = fs::read(&entry).unwrap();
            bytes[0] ^= 0xff;
            fs::write(&entry, bytes).unwrap();
        }
        let checked = dest.open("pw").unwrap().check(true).unwrap();
        assert!(!checked.errors.is_empty());
    }

    fn walk(dir: &std::path::Path) -> Vec<std::path::PathBuf> {
        let mut files = Vec::new();
        for entry in fs::read_dir(dir).unwrap() {
            let path = entry.unwrap().path();
            if path.is_dir() {
                files.extend(walk(&path));
            } else {
                files.push(path);
            }
        }
        files
    }
}
