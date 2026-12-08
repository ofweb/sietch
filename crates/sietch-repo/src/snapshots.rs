//! Listing snapshots and getting files back out of them.

use std::path::{Path, PathBuf};

use rustic_core::{LocalDestination, LsOptions, RestoreOptions, repofile::SnapshotFile};
use sietch_proto::{RestoreSummary, SnapshotInfo};
use sietch_types::{ByteSize, PlanId, UnixTime};

use crate::{
    backup::PLAN_TAG,
    repo::{Repo, RepoError},
};

pub(crate) fn plan_of(snap: &SnapshotFile) -> Option<PlanId> {
    snap.tags
        .iter()
        .find_map(|tag| tag.strip_prefix(PLAN_TAG))
        .and_then(|plan| PlanId::new(plan).ok())
}

pub(crate) fn info(snap: &SnapshotFile) -> SnapshotInfo {
    let summary = snap.summary.clone().unwrap_or_default();
    SnapshotInfo {
        id: snap.id.to_string(),
        time: UnixTime::from_secs(snap.time.timestamp().as_second()),
        host: snap.hostname.clone(),
        plan: plan_of(snap),
        paths: snap.paths.iter().cloned().collect(),
        files: summary.total_files_processed,
        size: ByteSize::from_bytes(summary.total_bytes_processed),
        added: ByteSize::from_bytes(summary.data_added),
    }
}

/// How a restore writes into its folder.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct RestoreHow {
    /// Write over files that are there.
    pub overwrite: bool,
    /// Each path goes straight into the folder under its own name, instead
    /// of at its full original path below it.
    pub flat: bool,
}

impl Repo {
    /// The repository's snapshots, oldest first; only `plan`'s if given.
    pub fn snapshots(&self, plan: Option<&PlanId>) -> Result<Vec<SnapshotInfo>, RepoError> {
        let mut snaps = self
            .rustic_ref()
            .get_matching_snapshots(|snap| {
                plan.is_none_or(|plan| plan_of(snap).as_ref() == Some(plan))
            })
            .map_err(|err| self.error(&err))?;
        snaps.sort_by(|a, b| a.time.cmp(&b.time));
        Ok(snaps.iter().map(info).collect())
    }

    /// Restores `paths` (all of the snapshot if none) from the snapshot
    /// `which` (an id, a unique id prefix, or `latest`, of `plan` if given)
    /// into `to`, each at its full original path below it, or under its
    /// own name with `flat`. Unless `overwrite`, nothing is written over:
    /// `to` must be empty or not exist yet, or with `flat` nothing of the
    /// same name may be in it; with it, files that differ are replaced and
    /// nothing else is removed.
    ///
    /// Contents, modification times, modes and symlinks are restored;
    /// ownership isn't, so the files belong to whoever restores them.
    pub fn restore(
        self,
        which: &str,
        plan: Option<&PlanId>,
        paths: &[String],
        to: &Path,
        how: RestoreHow,
    ) -> Result<RestoreSummary, RepoError> {
        let RestoreHow { overwrite, flat } = how;
        let not_empty = std::fs::read_dir(to).map(|mut dir| dir.next().is_some());
        if !overwrite && !flat && matches!(not_empty, Ok(true)) {
            return Err(RepoError::TargetNotEmpty(to.to_path_buf()));
        }
        let snap = self
            .rustic_ref()
            .get_snapshot_from_str(which, |snap| {
                plan.is_none_or(|plan| plan_of(snap).as_ref() == Some(plan))
            })
            .map_err(|_| RepoError::NoSnapshot(which.to_owned()))?;
        let paths: Vec<String> = if paths.is_empty() {
            snap.paths.iter().cloned().collect()
        } else {
            paths.to_vec()
        };

        let location = self.location().to_owned();
        let failed = |err: Box<rustic_core::RusticError>| RepoError::Rustic {
            location: location.clone(),
            message: err.display_log(),
        };
        let repo = self.into_rustic().to_indexed().map_err(failed)?;
        let opts = RestoreOptions::default().no_ownership(true);
        let mut summary = RestoreSummary {
            snapshot: snap.id.to_string(),
            files: 0,
            dirs: 0,
            size: ByteSize::ZERO,
        };
        for path in &paths {
            let node = repo
                .node_from_snapshot_and_path(&snap, path)
                .map_err(|_| RepoError::NotInSnapshot(path.clone()))?;
            let target: PathBuf = if flat {
                let name = path
                    .trim_end_matches('/')
                    .rsplit('/')
                    .next()
                    .unwrap_or_default();
                if name.is_empty() {
                    return Err(RepoError::NotInSnapshot(path.clone()));
                }
                to.join(name)
            } else {
                to.join(path.trim_start_matches('/'))
            };
            if flat && !overwrite && std::fs::symlink_metadata(&target).is_ok() {
                return Err(RepoError::TargetExists(target));
            }
            let dest = LocalDestination::new(&target.to_string_lossy(), true, !node.is_dir())
                .map_err(failed)?;
            let ls = repo
                .ls(&node, &LsOptions::default().recursive(true))
                .map_err(failed)?;
            let plan = repo
                .prepare_restore(&opts, ls.clone(), &dest, false)
                .map_err(failed)?;
            summary.files += plan.stats.files.restore;
            summary.dirs += plan.stats.dirs.restore;
            summary.size = ByteSize::from_bytes(summary.size.as_bytes() + plan.restore_size);
            repo.restore(plan, &opts, ls, &dest).map_err(failed)?;
        }
        Ok(summary)
    }
}

// Not on Windows yet: backups take `/`-separated paths until M13 (ADR 0007).
#[cfg(all(test, not(windows)))]
mod tests {
    use std::{fs, sync::Arc, time::SystemTime};

    use super::*;
    use crate::{BackupRequest, Destination, LocalStorage, Progress};

    #[test]
    fn restored_files_match_their_source_with_times_and_symlinks() {
        let dir = tempfile::tempdir().unwrap();
        let src = dir.path().join("home/Documents");
        fs::create_dir_all(src.join("taxes")).unwrap();
        fs::write(src.join("notes.txt"), "remember the milk").unwrap();
        let noise: Vec<u8> = (0..2_000_000u32)
            .map(|i| (i.wrapping_mul(2_654_435_761) >> 11) as u8)
            .collect();
        fs::write(src.join("taxes/scan.pdf"), &noise).unwrap();
        std::os::unix::fs::symlink("../notes.txt", src.join("taxes/link")).unwrap();
        let old = SystemTime::UNIX_EPOCH + std::time::Duration::from_secs(1_500_000_000);
        fs::File::options()
            .write(true)
            .open(src.join("notes.txt"))
            .unwrap()
            .set_modified(old)
            .unwrap();

        let dest = Destination::new(Arc::new(LocalStorage::new(dir.path().join("dest"))));
        let src_str = src.to_str().unwrap().to_owned();
        let plan = PlanId::new("docs").unwrap();
        let request = BackupRequest {
            plan: plan.clone(),
            roots: vec![src_str.clone()],
            paths: ["notes.txt", "taxes", "taxes/scan.pdf", "taxes/link"]
                .iter()
                .map(|p| format!("{src_str}/{p}"))
                .collect(),
            time: Some(UnixTime::from_secs(1_700_000_000)),
            host: None,
        };
        let backup = dest
            .init("pw", None)
            .unwrap()
            .backup(&request, &Arc::new(Progress::default()))
            .unwrap();

        let listed = dest.open("pw").unwrap().snapshots(Some(&plan)).unwrap();
        assert_eq!(listed.len(), 1);
        assert_eq!(listed[0].id, backup.snapshot);
        assert_eq!(listed[0].plan.as_ref(), Some(&plan));
        assert_eq!(listed[0].time, UnixTime::from_secs(1_700_000_000));
        assert_eq!(listed[0].files, 3, "two files and a symlink");
        let other = PlanId::new("other").unwrap();
        assert!(
            dest.open("pw")
                .unwrap()
                .snapshots(Some(&other))
                .unwrap()
                .is_empty()
        );

        let to = dir.path().join("restored");
        let summary = dest
            .open("pw")
            .unwrap()
            .restore("latest", Some(&plan), &[], &to, RestoreHow::default())
            .unwrap();
        assert_eq!(
            summary.files, 2,
            "files with contents; the symlink is only made"
        );
        let copy = to.join(src.strip_prefix("/").unwrap());
        for file in ["notes.txt", "taxes/scan.pdf"] {
            assert_eq!(
                fs::read(copy.join(file)).unwrap(),
                fs::read(src.join(file)).unwrap(),
                "{file}"
            );
            assert_eq!(
                fs::metadata(copy.join(file)).unwrap().modified().unwrap(),
                fs::metadata(src.join(file)).unwrap().modified().unwrap(),
                "{file}"
            );
        }
        assert_eq!(
            fs::read_link(copy.join("taxes/link")).unwrap(),
            PathBuf::from("../notes.txt")
        );

        // One path, by id prefix, into another folder.
        let one = dir.path().join("one");
        dest.open("pw")
            .unwrap()
            .restore(
                &backup.snapshot[..8],
                None,
                &[format!("{src_str}/taxes/scan.pdf")],
                &one,
                RestoreHow::default(),
            )
            .unwrap();
        let scan = one
            .join(src.strip_prefix("/").unwrap())
            .join("taxes/scan.pdf");
        assert_eq!(fs::read(scan).unwrap(), noise);

        // Flat: a file and a folder straight into a folder with things in
        // it, and never over what's there.
        let flat = RestoreHow {
            flat: true,
            ..RestoreHow::default()
        };
        let mine = dir.path().join("mine");
        fs::create_dir_all(&mine).unwrap();
        fs::write(mine.join("keep.txt"), "mine").unwrap();
        let picked = [
            format!("{src_str}/taxes/scan.pdf"),
            format!("{src_str}/taxes"),
        ];
        let restored = dest
            .open("pw")
            .unwrap()
            .restore("latest", None, &picked[..1], &mine, flat)
            .unwrap();
        assert_eq!(restored.files, 1);
        assert_eq!(fs::read(mine.join("scan.pdf")).unwrap(), noise);
        dest.open("pw")
            .unwrap()
            .restore("latest", None, &picked[1..], &mine, flat)
            .unwrap();
        assert_eq!(fs::read(mine.join("taxes/scan.pdf")).unwrap(), noise);
        assert_eq!(fs::read_to_string(mine.join("keep.txt")).unwrap(), "mine");
        let err = dest
            .open("pw")
            .unwrap()
            .restore("latest", None, &picked[..1], &mine, flat)
            .err()
            .unwrap();
        assert!(matches!(err, RepoError::TargetExists(_)), "{err}");

        // Nothing is restored over existing files.
        let err = dest
            .open("pw")
            .unwrap()
            .restore("latest", None, &[], &to, RestoreHow::default())
            .err()
            .unwrap();
        assert!(matches!(err, RepoError::TargetNotEmpty(_)), "{err}");
        let err = dest
            .open("pw")
            .unwrap()
            .restore(
                "latest",
                Some(&other),
                &[],
                &dir.path().join("x"),
                RestoreHow::default(),
            )
            .err()
            .unwrap();
        assert!(matches!(err, RepoError::NoSnapshot(_)), "{err}");
    }
}
