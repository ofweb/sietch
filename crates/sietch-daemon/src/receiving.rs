//! A receive job, in the worker: brings a receive's copies up to date with
//! the device it receives from, from that device's backups, so it works
//! with that device off.

use std::collections::{BTreeMap, HashSet};
use std::path::Path;
use std::time::UNIX_EPOCH;

use sietch_catalog::{Held, InTheWay, OnDisk, Step, Wanted};
use sietch_config::{Loaded, Receive};
use sietch_proto::{Failure, InTheWayReason, ReceiveSummary, Unreadable};
use sietch_repo::RestoreHow;
use sietch_rules::{EvalContext, FileKind, FileMeta, MarkerSet, is_within};
use sietch_store::Shared;
use sietch_types::{ByteSize, DestinationId, DeviceId, PlanId, UnixTime};

use crate::work::{WorkerInput, open_in, open_shared};

fn stored(err: sietch_store::SharedError) -> Failure {
    crate::failure("the shared database failed", &err)
}

fn checksum(path: &Path) -> std::io::Result<[u8; 32]> {
    use sha2::{Digest, Sha256};
    use std::io::Read as _;
    let mut file = std::fs::File::open(path)?;
    let mut hash = Sha256::new();
    let mut buffer = [0; 16384];
    loop {
        let n = file.read(&mut buffer)?;
        if n == 0 {
            return Ok(hash.finalize().into());
        }
        hash.update(&buffer[..n]);
    }
}

/// What is at `path` now.
fn on_disk(path: impl AsRef<Path>) -> OnDisk {
    let path = path.as_ref();
    match std::fs::symlink_metadata(path) {
        Ok(meta) if meta.is_file() => OnDisk::File {
            sha256: match checksum(path) {
                Ok(hash) => hash,
                Err(_) => return OnDisk::Other,
            },
            size: meta.len(),
            mtime: meta
                .modified()
                .ok()
                .and_then(|t| t.duration_since(UNIX_EPOCH).ok())
                .and_then(|d| i64::try_from(d.as_secs()).ok())
                .map(UnixTime::from_secs),
        },
        Ok(_) => OnDisk::Other,
        Err(err) if err.kind() == std::io::ErrorKind::NotFound => OnDisk::Missing,
        // Inside something that isn't a folder, or unreadable: not ours
        // to touch either way.
        Err(_) => OnDisk::Other,
    }
}

/// The versions `receive` wants: of each path it matches, the newest
/// version any plan has. Only files are copied; folders follow from them.
fn wanted(shared: &Shared, receive: &Receive, now: UnixTime) -> Result<Vec<Wanted>, Failure> {
    let ctx = EvalContext { now };
    let mut newest: BTreeMap<String, Wanted> = BTreeMap::new();
    for (plan, current) in shared
        .files_below(&receive.spec.from, &receive.folder)
        .map_err(stored)?
    {
        let version = &current.version;
        if version.kind != sietch_catalog::FileKind::File {
            continue;
        }
        let meta = FileMeta {
            path: &version.path,
            kind: FileKind::File,
            size: ByteSize::from_bytes(version.size),
            mtime: version.mtime,
            markers: MarkerSet::EMPTY,
            gitignored: false,
        };
        if !receive.matcher.matches(&meta, &ctx) {
            continue;
        }
        let Some(target) = receive.target(&version.path) else {
            continue;
        };
        let want = Wanted {
            target: target.clone(),
            source: version.path.clone(),
            plan,
            since_run: current.since_run,
            size: version.size,
            mtime: version.mtime,
        };
        match newest.get(&target) {
            Some(have) if have.since_run >= want.since_run => {}
            _ => {
                newest.insert(target, want);
            }
        }
    }
    Ok(newest.into_values().collect())
}

fn read_only(path: &Path) -> std::io::Result<()> {
    let mut permissions = std::fs::metadata(path)?.permissions();
    permissions.set_readonly(true);
    std::fs::set_permissions(path, permissions)
}

/// Removes the folders between `path` and `into` that are empty now.
fn prune(path: &str, into: &str) {
    let mut dir = Path::new(path).parent();
    while let Some(here) = dir {
        if !here.starts_with(into) || here == Path::new(into) {
            break;
        }
        if std::fs::remove_dir(here).is_err() {
            break;
        }
        dir = here.parent();
    }
}

struct Doing<'a> {
    input: &'a WorkerInput,
    loaded: &'a Loaded,
    shared: &'a Shared,
    name: &'a str,
    from: &'a DeviceId,
    summary: ReceiveSummary,
}

impl Doing<'_> {
    fn failed(&mut self, path: &str, error: impl Into<String>) {
        self.summary.failed.push(Unreadable {
            path: path.to_owned(),
            error: error.into(),
        });
    }

    fn in_the_way(&mut self, path: &str, why: InTheWayReason) {
        self.summary.in_the_way.push(sietch_proto::InTheWay {
            path: path.to_owned(),
            why,
        });
    }

    fn keep(&mut self, copy: &Held) -> Result<(), Failure> {
        self.shared
            .keep_copy(self.name, self.from, copy)
            .map_err(stored)
    }

    /// Restores `wants`, all held by the latest run of one plan, and moves
    /// each into place.
    fn fetch(&mut self, plan: &PlanId, wants: Vec<Wanted>, into: &str) -> Result<(), Failure> {
        let fail_all = |doing: &mut Self, wants: &[Wanted], error: &Failure| {
            for want in wants {
                doing.failed(&want.target, error.one_line());
            }
        };
        let run = match self
            .shared
            .runs(self.from, Some(plan))
            .map_err(stored)?
            .into_iter()
            .next()
        {
            Some(run) => run,
            None => {
                let error = Failure::new(format!("`{}` has no run of plan `{plan}`", self.from));
                fail_all(self, &wants, &error);
                return Ok(());
            }
        };
        let destination: DestinationId = run.destination.clone();
        if !self.loaded.config.destination.contains_key(&destination) {
            let error = Failure::new(format!(
                "plan `{plan}` of `{}` goes to `{destination}`, which this computer doesn't have",
                self.from
            ));
            fail_all(self, &wants, &error);
            return Ok(());
        }
        // A fresh directory on the target filesystem keeps renames atomic
        // without claiming any existing files in the receive folder.
        let staging = match std::fs::create_dir_all(into).and_then(|()| {
            tempfile::Builder::new()
                .prefix(".sietch-receiving-")
                .tempdir_in(into)
        }) {
            Ok(dir) => dir,
            Err(err) => {
                let error = crate::failure(format!("can't stage copies in `{into}`"), &err);
                fail_all(self, &wants, &error);
                return Ok(());
            }
        };
        let sources: Vec<String> = wants.iter().map(|w| w.source.clone()).collect();
        let restored =
            open_in(self.input, self.loaded, &destination, Some(self.from)).and_then(|repo| {
                repo.restore(
                    &run.snapshot,
                    None,
                    &sources,
                    staging.path(),
                    RestoreHow::default(),
                )
                .map_err(|err| {
                    crate::failure(
                        format!("can't restore from `{}`'s run {}", self.from, run.run),
                        &err,
                    )
                })
            });
        if let Err(error) = restored {
            fail_all(self, &wants, &error);
            return Ok(());
        }
        for want in wants {
            let staged = staging.path().join(want.source.trim_start_matches('/'));
            let OnDisk::File {
                size,
                mtime,
                sha256,
            } = on_disk(&staged)
            else {
                self.failed(&want.target, "can't verify the restored copy");
                continue;
            };
            if let Err(err) = read_only(&staged) {
                self.failed(&want.target, format!("can't make it read-only: {err}"));
                continue;
            }
            // Something may have appeared there since the plan was made:
            // only a missing file, or the unchanged copy, may be replaced.
            let held = self
                .shared
                .copies(self.name)
                .map_err(stored)?
                .into_iter()
                .find(|c| c.target == want.target);
            let disk = on_disk(&want.target);
            let replaceable =
                disk == OnDisk::Missing || held.is_some_and(|copy| copy.unchanged(disk));
            if !replaceable {
                self.in_the_way(&want.target, InTheWayReason::NotOurs);
                continue;
            }
            let target = Path::new(&want.target);
            let moved = target
                .parent()
                .map_or(Ok(()), std::fs::create_dir_all)
                .and_then(|()| std::fs::rename(&staged, target));
            if let Err(err) = moved {
                self.failed(&want.target, err.to_string());
                continue;
            }
            self.summary.fetched += 1;
            self.summary.fetched_bytes =
                ByteSize::from_bytes(self.summary.fetched_bytes.as_bytes() + size);
            self.keep(&Held {
                target: want.target,
                source: want.source,
                size,
                mtime,
                sha256: Some(sha256),
            })?;
        }
        Ok(())
    }
}

/// Check only selected targets. An edited or unverifiable copy belongs in the backup.
pub fn unchanged_targets(paths: &[String], tracked: Vec<Held>) -> HashSet<String> {
    let selected: HashSet<_> = paths.iter().collect();
    tracked
        .into_iter()
        .filter(|copy| selected.contains(&copy.target) && copy.unchanged(on_disk(&copy.target)))
        .map(|copy| copy.target)
        .collect()
}

/// Takes the copies out of a backup's `paths`, and the folders in a
/// receive's folder that hold only copies: a folder there stays only on the
/// way to something of this device's own.
pub fn skip_copies(paths: &mut Vec<String>, copies: &HashSet<String>, intos: &[&str]) {
    if copies.is_empty() && intos.is_empty() {
        return;
    }
    let inside = |path: &str| intos.iter().any(|into| is_within(path, into));
    let parent = |path: &str| path.rsplit_once('/').map(|(up, _)| up.to_owned());
    // With the copies, so a folder of only copies isn't taken for empty.
    let parents: HashSet<String> = paths
        .iter()
        .filter(|path| inside(path))
        .filter_map(|path| parent(path))
        .collect();
    paths.retain(|path| !copies.contains(path));
    let mut keep = HashSet::new();
    for leaf in paths
        .iter()
        .filter(|path| inside(path) && !parents.contains(path.as_str()))
    {
        let mut at = Some(leaf.clone());
        while let Some(path) = at.filter(|path| inside(path)) {
            at = parent(&path);
            if !keep.insert(path) {
                break;
            }
        }
    }
    paths.retain(|path| !inside(path) || keep.contains(path));
}

/// Does the receive called `name`. A receive no longer in the config
/// removes the copies it left.
pub fn receive(
    input: &WorkerInput,
    loaded: &Loaded,
    name: &str,
) -> Result<ReceiveSummary, Failure> {
    let shared = open_shared(&input.data_dir, input.device.clone())?;
    let rule = loaded.receive(name);
    let status = shared.receive_status(name).map_err(stored)?;
    let from = match (rule, &status) {
        (Some(rule), _) => rule.spec.from.clone(),
        (None, Some(status)) => status.device.clone(),
        (None, None) => input.device.clone(),
    };
    let mut doing = Doing {
        input,
        loaded,
        shared: &shared,
        name,
        from: &from,
        summary: ReceiveSummary {
            receive: name.to_owned(),
            from: from.clone(),
            fetched: 0,
            fetched_bytes: ByteSize::ZERO,
            adopted: 0,
            removed: 0,
            in_the_way: Vec::new(),
            failed: Vec::new(),
            seen_run: shared.newest_run(&from).map_err(stored)?,
        },
    };
    // A receive that is turned off keeps its copies as they are.
    if rule.is_some_and(|rule| !rule.spec.enabled) {
        return Ok(doing.summary);
    }
    let wanted = match rule {
        Some(rule) => wanted(&shared, rule, input.now)?,
        None => Vec::new(),
    };
    let held = shared.copies(name).map_err(stored)?;
    let mut fetches: BTreeMap<PlanId, Vec<Wanted>> = BTreeMap::new();
    for step in sietch_catalog::steps(wanted, held, |path| on_disk(path)) {
        match step {
            Step::Fetch(want) => fetches.entry(want.plan.clone()).or_default().push(want),
            Step::Remove(copy) if !copy.unchanged(on_disk(&copy.target)) => {
                shared.forget_copy(&copy.target).map_err(stored)?;
            }
            Step::Remove(copy) => match std::fs::remove_file(&copy.target) {
                Ok(()) => {
                    shared.forget_copy(&copy.target).map_err(stored)?;
                    if let Some(rule) = rule {
                        prune(&copy.target, &rule.into);
                    }
                    doing.summary.removed += 1;
                }
                Err(err) if err.kind() == std::io::ErrorKind::NotFound => {
                    shared.forget_copy(&copy.target).map_err(stored)?;
                }
                Err(err) => doing.failed(&copy.target, err.to_string()),
            },
            Step::Forget(copy) => shared.forget_copy(&copy.target).map_err(stored)?,
            Step::InTheWay { target, why } => doing.in_the_way(
                &target,
                match why {
                    InTheWay::NotOurs => InTheWayReason::NotOurs,
                    InTheWay::Changed => InTheWayReason::Changed,
                },
            ),
        }
    }
    if let Some(rule) = rule {
        for (plan, wants) in fetches {
            doing.fetch(&plan, wants, &rule.into)?;
        }
    }
    doing.summary.in_the_way.sort_by(|a, b| a.path.cmp(&b.path));
    Ok(doing.summary)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn backups_skip_copies_and_folders_of_only_copies() {
        let mut paths: Vec<String> = [
            "/h/Documents",
            "/h/Documents/mine.txt",
            "/h/Documents/desk",
            "/h/Documents/desk/a.jpg",
            "/h/Documents/desk/trip",
            "/h/Documents/desk/trip/c.jpg",
            "/h/Documents/desk/odd",
            "/h/Documents/desk/odd/mine.jpg",
            "/h/Documents/desk/empty",
        ]
        .map(str::to_owned)
        .to_vec();
        let copies: HashSet<String> = ["/h/Documents/desk/a.jpg", "/h/Documents/desk/trip/c.jpg"]
            .map(str::to_owned)
            .into();
        skip_copies(&mut paths, &copies, &["/h/Documents/desk"]);
        assert_eq!(
            paths,
            [
                "/h/Documents",
                "/h/Documents/mine.txt",
                "/h/Documents/desk",
                "/h/Documents/desk/odd",
                "/h/Documents/desk/odd/mine.jpg",
                "/h/Documents/desk/empty",
            ]
        );
    }
}
