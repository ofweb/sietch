//! Doing a job: a backup, a cleanup or a restore. Runs in a worker process,
//! so cancelling a job can stop it at once.

use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::Instant;

use serde::{Deserialize, Serialize};
use sietch_config::Loaded;
use sietch_proto::{Failure, JobResult, PlanCleanup, ProgressView, RunSummary, Unreadable};
use sietch_repo::{BackupRequest, Destination, Progress, Repo};
use sietch_rules::EvalContext;
use sietch_sched::JobKind;
use sietch_store::{NewRun, Shared};
use sietch_types::{DestinationId, DeviceId, PlanId, Retention, UnixTime};
use sietch_walk::Walker;

/// What the daemon sends a worker on its stdin: one JSON line. The daemon
/// keeps stdin open; when it closes, the worker stops.
#[derive(Serialize, Deserialize)]
pub struct WorkerInput {
    pub job: JobKind,
    /// The device the job's runs are recorded as, and its snapshots' host.
    pub device: DeviceId,
    pub destination: DestinationId,
    /// The destination's repository password. It travels over a pipe, never
    /// through a file or the command line.
    pub password: String,
    /// The daemon's time, for the snapshot and for retention.
    pub now: UnixTime,
    /// For another device's cleanup: its plan's retention.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub retention: Option<Retention>,
    pub config_dir: PathBuf,
    pub home: String,
    /// Where `shared.db` is.
    pub data_dir: PathBuf,
}

/// The name of the shared database in the data folder.
pub const SHARED_DB: &str = "shared.db";

/// Opens this device's `shared.db`.
pub fn open_shared(data_dir: &Path, device: DeviceId) -> Result<Shared, Failure> {
    Shared::open(&data_dir.join(SHARED_DB), device, env!("CARGO_PKG_VERSION"))
        .map_err(|err| crate::failure("can't open the shared database", &err))
}

/// What a worker prints on its stdout: JSON lines.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum WorkerOutput {
    Progress(ProgressView),
    Done(Box<JobResult>),
    Failed(Failure),
}

fn loaded(input: &WorkerInput) -> Result<Loaded, Failure> {
    let files = crate::read_sources(&input.config_dir, &input.home)?;
    crate::load(&input.config_dir, &input.home, &files, None)
}

/// Opens a configured destination's repository.
pub(crate) fn open(
    loaded: &Loaded,
    home: &str,
    id: &DestinationId,
    password: &str,
) -> Result<Repo, Failure> {
    let dest = loaded
        .config
        .destination
        .get(id)
        .ok_or_else(|| Failure::new(format!("there is no destination `{id}`")))?;
    let storage = dest
        .storage(home)
        .map_err(|problem| Failure::new(format!("destination `{id}`: {problem}")))?;
    Destination::from_config(&storage)
        .open(password)
        .map_err(|err| crate::failure(format!("can't open destination `{id}`"), &err))
}

fn plan_config<'a>(
    loaded: &'a Loaded,
    plan: &PlanId,
) -> Result<&'a sietch_config::PlanConfig, Failure> {
    loaded
        .config
        .plan
        .get(plan)
        .ok_or_else(|| Failure::new(format!("there is no plan `{plan}` in the config")))
}

/// Records a run in the catalog: the files its snapshot holds that the
/// plan's last run didn't, and the ones it no longer holds.
fn catalog(
    input: &WorkerInput,
    repo: Repo,
    summary: &RunSummary,
    finished: UnixTime,
) -> Result<u64, Failure> {
    let listed = repo
        .listing(&summary.backup.snapshot)
        .map_err(|err| crate::failure("can't list the snapshot", &err))?;
    let mut shared = open_shared(&input.data_dir, input.device.clone())?;
    let stored =
        |err: sietch_store::SharedError| crate::failure("the shared database failed", &err);
    let current = shared.current_versions(&summary.plan).map_err(stored)?;
    let changes = sietch_catalog::diff(current, listed);
    let run = NewRun {
        plan: summary.plan.clone(),
        destination: summary.destination.clone(),
        snapshot: summary.backup.snapshot.clone(),
        started_at: input.now,
        finished_at: finished,
        partial: summary.backup.errors > 0 || !summary.unreadable.is_empty(),
    };
    let (number, _) = shared
        .commit(finished, |writer| writer.add_run(&run, &changes))
        .map_err(stored)?;
    Ok(number)
}

/// Does the job, reporting how far it has got through `progress`.
pub fn execute(input: &WorkerInput, progress: &Arc<Progress>) -> Result<JobResult, Failure> {
    let started = Instant::now();
    let loaded = loaded(input)?;
    let dest = &input.destination;
    match &input.job {
        JobKind::Run { plan } => {
            plan_config(&loaded, plan)?;
            let engine = &loaded.engine;
            let index = engine
                .plan_index(plan)
                .ok_or_else(|| Failure::new(format!("the rules don't know plan `{plan}`")))?;
            let roots = engine.roots().paths;
            let context = EvalContext { now: input.now };
            let selection = Walker::new(engine, context, None).select(&roots, index);
            if selection.paths.is_empty() {
                return Err(Failure::new(format!(
                    "plan `{plan}` selects nothing to back up; `sietch preview --plan {plan}` \
                     shows why"
                )));
            }
            let failed = || format!("can't back up plan `{plan}` to `{dest}`");
            let repo = open(&loaded, &input.home, dest, &input.password).map_err(|f| Failure {
                message: failed(),
                causes: std::iter::once(f.message).chain(f.causes).collect(),
            })?;
            let request = BackupRequest {
                plan: plan.clone(),
                roots: selection.roots.clone(),
                paths: selection.paths,
                time: Some(input.now),
                host: Some(input.device.to_string()),
            };
            let (backup, repo) = repo
                .backup_keeping(&request, progress)
                .map_err(|err| crate::failure(failed(), &err))?;
            let mut summary = RunSummary {
                plan: plan.clone(),
                destination: dest.clone(),
                backup,
                run: None,
                unreadable: selection
                    .unreadable
                    .into_iter()
                    .map(|(path, error)| Unreadable { path, error })
                    .collect(),
            };
            let elapsed = i64::try_from(started.elapsed().as_secs()).unwrap_or(i64::MAX);
            let finished = UnixTime::from_secs(input.now.as_secs().saturating_add(elapsed));
            summary.run = Some(
                catalog(input, repo, &summary, finished).map_err(|f| Failure {
                    message: format!(
                        "plan `{plan}` is backed up as snapshot {}, but it can't go in the catalog",
                        summary.backup.snapshot
                    ),
                    causes: std::iter::once(f.message).chain(f.causes).collect(),
                })?,
            );
            Ok(JobResult::Run(summary))
        }
        JobKind::Cleanup {
            plan,
            device,
            dry_run,
            ..
        } => {
            let retention = match input.retention {
                Some(retention) => retention,
                None => plan_config(&loaded, plan)?.retention.ok_or_else(|| {
                    Failure::new(format!(
                        "plan `{plan}` has no retention, so cleanup would remove nothing"
                    ))
                })?,
            };
            let host = device.as_ref().unwrap_or(&input.device);
            open(&loaded, &input.home, dest, &input.password)?
                .cleanup(plan, host.as_str(), &retention, input.now, *dry_run)
                .map(|cleanup| {
                    JobResult::Cleanup(PlanCleanup {
                        plan: plan.clone(),
                        destination: dest.clone(),
                        retention,
                        cleanup,
                    })
                })
                .map_err(|err| {
                    crate::failure(format!("can't clean up plan `{plan}` in `{dest}`"), &err)
                })
        }
        JobKind::Restore {
            snapshot,
            plan,
            paths,
            to,
            ..
        } => open(&loaded, &input.home, dest, &input.password)?
            .restore(snapshot, plan.as_ref(), paths, Path::new(to))
            .map(JobResult::Restore)
            .map_err(|err| crate::failure(format!("can't restore `{snapshot}`"), &err)),
    }
}
