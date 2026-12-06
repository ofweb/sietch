//! Cleanup: removing the snapshots a plan's retention doesn't keep, then the
//! data only they used.

use std::collections::BTreeMap;

use rustic_core::{KeepOptions, PruneOptions, repofile::SnapshotFile};
use sietch_types::{ByteSize, PlanId, Retention, UnixTime};

use crate::{
    repo::{Repo, RepoError},
    snapshots::{SnapshotInfo, info, plan_of},
};

/// How a cleanup went, or would go.
#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize)]
pub struct CleanupSummary {
    pub kept: Vec<SnapshotInfo>,
    pub removed: Vec<SnapshotInfo>,
    /// Data no snapshot uses any more, marked now and deleted by a cleanup
    /// a day or more later: a backup running meanwhile may still be about
    /// to use it.
    pub marked: ByteSize,
    /// Data marked by an earlier cleanup and deleted now.
    pub deleted: ByteSize,
    /// Nothing was changed: this is what a cleanup would do.
    pub dry_run: bool,
}

fn keep_options(retention: &Retention) -> KeepOptions {
    let count = |n: Option<u32>| n.map(|n| i32::try_from(n).unwrap_or(i32::MAX));
    KeepOptions::default()
        .keep_last(count(retention.last))
        .keep_hourly(count(retention.hourly))
        .keep_daily(count(retention.daily))
        .keep_weekly(count(retention.weekly))
        .keep_monthly(count(retention.monthly))
        .keep_yearly(count(retention.yearly))
}

impl Repo {
    /// Removes `plan`'s snapshots that `retention` doesn't keep, judged at
    /// `now`, each host's snapshots on their own. Then the data only they
    /// used is marked, and data marked a day ago deleted: rustic's
    /// two-phase prune, safe while other devices back up (ADR 0005).
    pub fn cleanup(
        self,
        plan: &PlanId,
        retention: &Retention,
        now: UnixTime,
        dry_run: bool,
    ) -> Result<CleanupSummary, RepoError> {
        if retention == &Retention::default() {
            return Err(RepoError::KeepsNothing);
        }
        let now = crate::backup::time_of(now)?;
        let snapshots = self
            .rustic_ref()
            .get_matching_snapshots(|snap| plan_of(snap).as_ref() == Some(plan))
            .map_err(|err| self.error(&err))?;
        let mut by_host: BTreeMap<String, Vec<SnapshotFile>> = BTreeMap::new();
        for snap in snapshots {
            by_host.entry(snap.hostname.clone()).or_default().push(snap);
        }
        let keep = keep_options(retention);
        let mut summary = CleanupSummary {
            kept: Vec::new(),
            removed: Vec::new(),
            marked: ByteSize::ZERO,
            deleted: ByteSize::ZERO,
            dry_run,
        };
        let mut remove = Vec::new();
        for snaps in by_host.into_values() {
            for judged in keep.apply(snaps, &now).map_err(|err| self.error(&err))? {
                if judged.keep {
                    summary.kept.push(info(&judged.snapshot));
                } else {
                    remove.push(judged.snapshot.id);
                    summary.removed.push(info(&judged.snapshot));
                }
            }
        }
        summary.kept.sort_by_key(|snap| snap.time);
        summary.removed.sort_by_key(|snap| snap.time);
        if dry_run {
            return Ok(summary);
        }

        let repo = self.rustic_ref();
        if !remove.is_empty() {
            repo.delete_snapshots(&remove)
                .map_err(|err| self.error(&err))?;
        }
        let prune = repo
            .prune_plan(&PruneOptions::default())
            .map_err(|err| self.error(&err))?;
        // Unused data is marked by marking the packs holding it, or by
        // repacking what's still used out of them.
        summary.marked = ByteSize::from_bytes(
            prune
                .stats
                .size
                .values()
                .map(|size| size.remove + size.repackrm)
                .sum(),
        );
        summary.deleted = ByteSize::from_bytes(prune.stats.size_to_delete.remove);
        repo.prune(&PruneOptions::default(), prune)
            .map_err(|err| self.error(&err))?;
        Ok(summary)
    }
}

// Not on Windows yet: backups take `/`-separated paths until M12 (ADR 0007).
#[cfg(all(test, not(windows)))]
mod tests {
    use std::{fs, sync::Arc};

    use super::*;
    use crate::{BackupRequest, Destination, LocalStorage, Progress};

    const HOUR: i64 = 3600;
    const DAY: i64 = 24 * HOUR;
    /// 2026-12-06 12:00 UTC.
    const NOON: i64 = 1_796_558_400;

    #[test]
    fn retention_keeps_exactly_what_it_says() {
        let dir = tempfile::tempdir().unwrap();
        let src = dir.path().join("src");
        fs::create_dir(&src).unwrap();
        let src = src.to_str().unwrap().to_owned();
        let dest = Destination::new(Arc::new(LocalStorage::new(dir.path().join("dest"))));
        dest.init("pw", None).unwrap();
        let plan = PlanId::new("docs").unwrap();

        // Four snapshots a day, at 00, 06, 12 and 18, for ten days up to
        // today's noon, each with a file of its own that later ones drop.
        let mut times = Vec::new();
        for day in (0..10).rev() {
            for hour in [0, 6, 12, 18] {
                let time = NOON - day * DAY - 12 * HOUR + hour * HOUR;
                if time <= NOON {
                    times.push(time);
                }
            }
        }
        for (n, &time) in times.iter().enumerate() {
            let file = format!("{src}/file-{n}");
            fs::write(
                &file,
                format!("only in snapshot {n} {}", "x".repeat(n * 1000)),
            )
            .unwrap();
            let request = BackupRequest {
                plan: plan.clone(),
                roots: vec![src.clone()],
                paths: vec![file.clone()],
                time: Some(UnixTime::from_secs(time)),
            };
            dest.open("pw")
                .unwrap()
                .backup(&request, &Arc::new(Progress::default()))
                .unwrap();
            fs::remove_file(&file).unwrap();
        }
        assert_eq!(times.len(), 39);
        // An old snapshot of another plan, which this plan's retention
        // mustn't touch.
        let other = PlanId::new("other").unwrap();
        fs::write(format!("{src}/other"), "another plan's").unwrap();
        let request = BackupRequest {
            plan: other.clone(),
            roots: vec![src.clone()],
            paths: vec![format!("{src}/other")],
            time: Some(UnixTime::from_secs(times[0])),
        };
        dest.open("pw")
            .unwrap()
            .backup(&request, &Arc::new(Progress::default()))
            .unwrap();

        // The last 2, plus the newest of each of the last 4 days.
        let retention = Retention {
            last: Some(2),
            daily: Some(4),
            ..Retention::default()
        };
        let expected: Vec<i64> = vec![
            NOON - 3 * DAY + 6 * HOUR,
            NOON - 2 * DAY + 6 * HOUR,
            NOON - DAY + 6 * HOUR,
            NOON - 6 * HOUR,
            NOON,
        ];
        let kept_times = |summary: &CleanupSummary| -> Vec<i64> {
            summary
                .kept
                .iter()
                .map(|snap| snap.time.as_secs())
                .collect()
        };

        let now = UnixTime::from_secs(NOON + HOUR);
        let dry = dest
            .open("pw")
            .unwrap()
            .cleanup(&plan, &retention, now, true)
            .unwrap();
        assert_eq!(kept_times(&dry), expected);
        assert_eq!(dry.removed.len(), 39 - 5);
        assert_eq!(dest.open("pw").unwrap().snapshots(None).unwrap().len(), 40);

        let done = dest
            .open("pw")
            .unwrap()
            .cleanup(&plan, &retention, now, false)
            .unwrap();
        assert_eq!(kept_times(&done), expected);
        assert!(done.marked > ByteSize::ZERO, "unused data is marked");
        let left: Vec<i64> = dest
            .open("pw")
            .unwrap()
            .snapshots(Some(&plan))
            .unwrap()
            .iter()
            .map(|snap| snap.time.as_secs())
            .collect();
        assert_eq!(left, expected);
        let others = dest.open("pw").unwrap().snapshots(Some(&other)).unwrap();
        assert_eq!(others.len(), 1);

        // The repository is whole, to rustic and to plain restic.
        dest.open("pw")
            .unwrap()
            .rustic_ref()
            .check(rustic_core::CheckOptions::default().read_data(true))
            .unwrap()
            .is_ok()
            .unwrap();
        crate::testing::restic_check(&dir.path().join("dest"), "pw");
    }

    #[test]
    fn a_retention_that_keeps_nothing_is_refused() {
        let dir = tempfile::tempdir().unwrap();
        let dest = Destination::new(Arc::new(LocalStorage::new(dir.path().join("dest"))));
        let repo = dest.init("pw", None).unwrap();
        let err = repo
            .cleanup(
                &PlanId::new("docs").unwrap(),
                &Retention::default(),
                UnixTime::from_secs(NOON),
                false,
            )
            .err()
            .unwrap();
        assert!(matches!(err, RepoError::KeepsNothing), "{err}");
    }
}
