//! Directory-sized local observations. No file contents or unbacked paths
//! are published to the shared catalog.
use crate::Paths;
use sietch_proto::{
    CatalogEntry, Failure, LocalEntry, LocalFiles, LocalState, LocationStatus, Response,
};
use sietch_rules::{EvalContext, FileKind, PlanMask, Verdict, is_within};
use sietch_types::UnixTime;
use sietch_walk::{PathInfo, Walker};
use std::collections::BTreeMap;

const PAGE: usize = 200;

pub(crate) fn retention(plan: &sietch_config::PlanConfig) -> String {
    plan.retention
        .map_or_else(|| "Keep all snapshots".into(), |r| format!("Keep {r}"))
}

fn observations(paths: &Paths) -> Result<sietch_store::Store, Failure> {
    sietch_store::Store::open(&paths.data_dir.join("local.db"))
        .map_err(|e| crate::failure("Cannot open local comparisons", &e))
}

fn compare(
    info: &PathInfo,
    saved: Option<&CatalogEntry>,
    store: &sietch_store::Store,
    device: &sietch_types::DeviceId,
) -> LocalState {
    if info.kind == FileKind::Dir {
        return LocalState::Folder;
    }
    let Some(saved) = saved else {
        return LocalState::New;
    };
    if info.kind.as_str() != saved.kind.as_str() || info.size != saved.size {
        LocalState::Changed
    } else if info.kind != FileKind::File || info.mtime.is_none() || saved.mtime.is_none() {
        LocalState::Unknown
    } else if info.mtime != saved.mtime {
        LocalState::Changed
    } else {
        match store.comparison(device, saved) {
            Ok(None) => LocalState::NoChangeDetected,
            Ok(Some((stamp, equal)))
                if std::fs::symlink_metadata(&info.path)
                    .ok()
                    .and_then(|m| sietch_os::file_stamp(&m))
                    .as_ref()
                    == Some(&stamp) =>
            {
                if equal {
                    LocalState::Verified
                } else {
                    LocalState::Changed
                }
            }
            _ => LocalState::Unknown,
        }
    }
}

fn current(state: LocalState) -> bool {
    matches!(state, LocalState::Verified | LocalState::NoChangeDetected)
}

fn aggregate(locations: &[LocationStatus]) -> LocalState {
    match locations.first() {
        None => LocalState::Unknown,
        Some(first) if locations.iter().all(|l| l.state == first.state) => first.state,
        Some(_) if locations.iter().all(|l| current(l.state)) => LocalState::NoChangeDetected,
        Some(_) => LocalState::Partial,
    }
}

pub(crate) fn list(
    paths: &Paths,
    folder: &str,
    offset: usize,
    now: UnixTime,
) -> Result<Response, Failure> {
    let loaded = super::loaded(paths)?;
    let folder = super::absolute(folder, &paths.home)?;
    crate::volume::require_path(&loaded.config, &folder)?;
    let device = crate::device_id(&loaded.config);
    let db = crate::open_shared(&paths.data_dir, device.clone())?;
    let stored = |err| crate::failure("Cannot read the local catalog", &err);
    let store = observations(paths)?;

    let mut latest: BTreeMap<String, Vec<CatalogEntry>> = BTreeMap::new();
    for entry in db.ls(&device, &folder, None).map_err(stored)? {
        latest.entry(entry.path.clone()).or_default().push(entry);
    }
    let read_error = |err| crate::failure(format!("Cannot list {folder}"), &err);
    let mut children = std::fs::read_dir(&folder)
        .map_err(read_error)?
        .map(|entry| {
            entry
                .map_err(read_error)?
                .path()
                .into_os_string()
                .into_string()
                .map_err(|_| Failure::new("This folder contains a filename that is not UTF-8"))
        })
        .collect::<Result<Vec<_>, _>>()?;
    let skipped = crate::volume::unavailable_sources(&loaded.config);
    // Desktop automounters often remove the mount directory on eject.
    children.extend(
        skipped
            .iter()
            .filter(|mount| {
                std::path::Path::new(mount).parent() == Some(std::path::Path::new(&folder))
            })
            .cloned(),
    );
    children.sort();
    children.dedup();
    let total = children.len();
    let more = children.len().saturating_sub(offset) > PAGE;
    let ctx = EvalContext { now };
    let engine = &loaded.engine;
    let roots = engine.roots().paths;
    let walker = Walker::new(engine, ctx, None);
    let mut entries = Vec::new();
    for path in children.into_iter().skip(offset).take(PAGE) {
        let saved = latest.remove(&path).unwrap_or_default();
        if skipped.contains(&path) {
            let absent = loaded
                .config
                .plan
                .values()
                .filter_map(|p| p.source_volume.as_ref())
                .any(|v| v.mount == path && crate::volume::absent(v));
            entries.push(LocalEntry {
                explanation: sietch_rules::Explanation {
                    path,
                    kind: Some(FileKind::Dir),
                    ..Default::default()
                },
                state: if absent {
                    LocalState::Disconnected
                } else {
                    LocalState::Unreadable
                },
                saved,
                original: None,
                locations: Vec::new(),
            });
            continue;
        }
        let chain = walker.chain(&path);
        let info = chain.last().expect("a path always has a leaf");
        let metas: Vec<_> = chain.iter().map(PathInfo::meta).collect();
        let explanation = engine.explain(&metas, &ctx);
        let original = db.copy_source(&path).map_err(stored)?;
        let mut locations = Vec::new();
        let state = if !info.exists {
            LocalState::Unreadable
        } else if original.is_some() {
            LocalState::Received
        } else if explanation.verdict == Verdict::Excluded {
            LocalState::Excluded
        } else if explanation.verdict == Verdict::NotSelected {
            LocalState::NoRule
        } else if !roots.iter().any(|r| is_within(&path, r))
            || chain
                .iter()
                .any(|part| part.kind == FileKind::Symlink && part.path != path)
        {
            LocalState::OutsideRoots
        } else {
            for route in &explanation.plans {
                let plan = &route.plan;
                let destination = loaded.config.plan[plan].destination.clone();
                let entry = saved
                    .iter()
                    .find(|e| e.plan == *plan && e.destination == destination);
                locations.push(LocationStatus {
                    retention: retention(&loaded.config.plan[plan]),
                    plan: plan.clone(),
                    destination,
                    state: compare(info, entry, &store, &device),
                });
            }
            aggregate(&locations)
        };
        entries.push(LocalEntry {
            original,
            explanation,
            state,
            locations,
            saved,
        });
    }
    crate::volume::require_path(&loaded.config, &folder)?;
    if skipped != crate::volume::unavailable_sources(&loaded.config) {
        return Err(Failure::new(
            "A drive changed during the scan. Refresh to try again.",
        ));
    }
    Ok(Response::LocalFiles(LocalFiles {
        folder,
        total,
        warnings: Vec::new(),
        scanned: now,
        entries,
        more,
    }))
}

/// Diff the same paths the worker selects, without uploading or publishing
/// observations. Only complete walks can report local deletions.
pub(crate) fn changes(
    paths: &Paths,
    offset: usize,
    filter: Option<LocalState>,
    cancelled: &(dyn Fn() -> bool + Sync),
    now: UnixTime,
) -> Result<Response, Failure> {
    let files = crate::settings::local_files(&paths.config_dir, &paths.home)?;
    let loaded = crate::settings::load_files(&files, &paths.home)?;
    let device = crate::device_id(&loaded.config);
    let db = crate::open_shared(&paths.data_dir, device.clone())?;
    let stored = |err| crate::failure("Cannot read the local catalog", &err);
    let store = observations(paths)?;
    let copies = db.copy_targets().map_err(stored)?;
    let mut baseline: BTreeMap<String, Vec<CatalogEntry>> = BTreeMap::new();
    for entry in db.live_baseline().map_err(stored)? {
        baseline.entry(entry.path.clone()).or_default().push(entry);
    }
    let engine = &loaded.engine;
    let ctx = EvalContext { now };
    let skipped = crate::volume::unavailable_sources(&loaded.config);
    let walker = Walker::new(engine, ctx, None)
        .skipping(&skipped)
        .cancellable(cancelled);
    let roots = engine.roots().paths;
    let mut warnings = Vec::new();
    let mut plans = PlanMask::EMPTY;
    let mut available = Vec::new();
    for (index, plan) in engine.plans().iter().enumerate() {
        let config = &loaded.config.plan[plan];
        if let Err(failure) = crate::volume::require(config.source_volume.as_ref()) {
            warnings.push(format!("{plan} · {}", failure.one_line()));
            continue;
        }
        plans = plans.union(PlanMask::single(index));
        available.push(plan);
    }
    let selection = if plans.is_empty() {
        sietch_walk::Selection::default()
    } else {
        walker.select_any(&roots, plans)
    };
    if cancelled() {
        return Err(Failure::new("Scan cancelled"));
    }
    if selection.paths.is_empty() && warnings.is_empty() && selection.unreadable.is_empty() {
        warnings.push("No paths are selected. Check the rules and scan roots.".to_owned());
    }
    let complete = selection.unreadable.is_empty();
    if !complete {
        warnings.push(format!(
            "{} unreadable paths. Deletions could not be checked.",
            selection.unreadable.len()
        ));
    }
    let mut observed: std::collections::BTreeSet<_> = selection.paths.into_iter().collect();
    if complete {
        for (path, versions) in &baseline {
            if cancelled() {
                return Err(Failure::new("Scan cancelled"));
            }
            if versions
                .iter()
                .all(|v| v.kind == sietch_catalog::FileKind::Dir)
                || observed.contains(path)
                || skipped.iter().any(|mount| is_within(path, mount))
            {
                continue;
            }
            if roots.iter().any(|r| is_within(path, r))
                && std::fs::symlink_metadata(path)
                    .is_err_and(|e| e.kind() == std::io::ErrorKind::NotFound)
            {
                observed.insert(path.clone());
            }
        }
    }
    let mut entries = Vec::new();
    let mut total = 0;
    for path in observed {
        if cancelled() {
            return Err(Failure::new("Scan cancelled"));
        }
        if copies.contains(&path) {
            continue;
        }
        let chain = walker.chain(&path);
        let info = chain.last().expect("a path always has a leaf");
        if info.kind == FileKind::Dir {
            continue;
        }
        let saved = baseline.remove(&path).unwrap_or_default();
        let metas: Vec<_> = chain.iter().map(PathInfo::meta).collect();
        let explanation = engine.explain(&metas, &ctx);
        if explanation.verdict != Verdict::Included {
            continue;
        }
        let mut locations = Vec::new();
        for route in &explanation.plans {
            if !available.contains(&&route.plan) {
                continue;
            }
            let destination = loaded.config.plan[&route.plan].destination.clone();
            let entry = saved
                .iter()
                .find(|e| e.plan == route.plan && e.destination == destination);
            let state = if info.exists {
                compare(info, entry, &store, &device)
            } else if entry.is_some()
                && complete
                && std::fs::symlink_metadata(&path)
                    .is_err_and(|e| e.kind() == std::io::ErrorKind::NotFound)
            {
                LocalState::Deleted
            } else {
                LocalState::Unknown
            };
            locations.push(LocationStatus {
                retention: retention(&loaded.config.plan[&route.plan]),
                plan: route.plan.clone(),
                destination,
                state,
            });
        }
        let state = aggregate(&locations);
        if locations.is_empty()
            || current(state)
            || filter.is_some_and(|f| f != state && !locations.iter().any(|l| l.state == f))
        {
            continue;
        }
        if total >= offset && entries.len() < PAGE {
            entries.push(LocalEntry {
                original: None,
                explanation,
                state,
                locations,
                saved,
            });
        }
        total += 1;
    }
    if files != crate::settings::local_files(&paths.config_dir, &paths.home)? {
        return Err(Failure::new(
            "Configuration changed during the scan. Refresh to try again.",
        ));
    }
    if skipped != crate::volume::unavailable_sources(&loaded.config) {
        return Err(Failure::new(
            "A drive changed during the scan. Refresh to try again.",
        ));
    }
    for plan in available {
        crate::volume::require(loaded.config.plan[plan].source_volume.as_ref())?;
    }
    Ok(Response::LocalFiles(LocalFiles {
        folder: String::new(),
        entries,
        scanned: now,
        more: total > offset.saturating_add(PAGE),
        total,
        warnings,
    }))
}

struct CompareReader {
    local: std::fs::File,
    equal: bool,
}
impl std::io::Write for CompareReader {
    fn write(&mut self, bytes: &[u8]) -> std::io::Result<usize> {
        use std::io::Read;
        let mut buf = [0u8; 16384];
        for chunk in bytes.chunks(buf.len()) {
            if !self.equal {
                break;
            }
            let part = &mut buf[..chunk.len()];
            match self.local.read_exact(part) {
                Ok(()) => self.equal = part == chunk,
                Err(err) if err.kind() == std::io::ErrorKind::UnexpectedEof => self.equal = false,
                Err(err) => return Err(err),
            }
        }
        Ok(bytes.len())
    }
    fn flush(&mut self) -> std::io::Result<()> {
        Ok(())
    }
}

pub(crate) fn verify(
    paths: &Paths,
    secrets: &sietch_secrets::Resolver,
    path: &str,
    plan: &sietch_types::PlanId,
) -> Result<Response, Failure> {
    use std::io::Read;
    let loaded = super::loaded(paths)?;
    let config = loaded
        .config
        .plan
        .get(plan)
        .ok_or_else(|| super::unknown_plan(&loaded.config, plan))?;
    crate::volume::require(config.source_volume.as_ref())?;
    let path = super::absolute(path, &paths.home)?;
    crate::volume::require_path(&loaded.config, &path)?;
    let device = crate::device_id(&loaded.config);
    let db = crate::open_shared(&paths.data_dir, device.clone())?;
    let latest = || {
        db.runs(&device, Some(plan))
            .map_err(|e| crate::failure("Cannot read runs", &e))?
            .into_iter()
            .next()
            .filter(|run| run.destination == config.destination)
            .ok_or_else(|| Failure::new("No current snapshot for this location"))
    };
    let run = latest()?;
    let version = db
        .history(&device, &path, Some(plan))
        .map_err(|e| crate::failure("Cannot read the file history", &e))?
        .into_iter()
        .find(|v| v.until_run.is_none() && v.destination == config.destination)
        .ok_or_else(|| Failure::new("No current saved version of this file"))?;
    let failed = |err| crate::failure("Cannot read the local file", &err);
    let before = std::fs::symlink_metadata(&path).map_err(failed)?;
    if !before.is_file() {
        return Err(Failure::new("Only regular files can be compared"));
    }
    let mut reader = CompareReader {
        local: std::fs::File::open(&path).map_err(failed)?,
        equal: true,
    };
    let of = super::DumpOf {
        snapshot: run.snapshot.clone(),
        path: path.clone(),
        format: sietch_proto::DumpFormat::Raw,
        owner: None,
        destination: Some(config.destination.clone()),
    };
    super::dumping(paths, secrets, &of)?
        .write_to(&mut reader)
        .map_err(|e| crate::failure("Cannot compare the saved file", &e))?;
    let equal = reader.equal && reader.local.read(&mut [0]).map_err(failed)? == 0;
    crate::volume::require(config.source_volume.as_ref())?;
    crate::volume::require_path(&loaded.config, &path)?;
    if latest()?.run != run.run
        || !sietch_os::unchanged(&before, &reader.local.metadata().map_err(failed)?)
        || !sietch_os::unchanged(&before, &std::fs::symlink_metadata(&path).map_err(failed)?)
    {
        return Err(Failure::new(
            "The file or snapshot changed during verification. Try again.",
        ));
    }
    if let Some(stamp) = sietch_os::file_stamp(&before) {
        observations(paths)?
            .record_comparison(&device, &version, &stamp, equal)
            .map_err(|e| crate::failure("Cannot save the local comparison", &e))?;
    }
    Ok(Response::FileVerified {
        equal,
        run: run.run,
    })
}
