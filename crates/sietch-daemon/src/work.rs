//! Doing a job: a backup, a cleanup or a restore. Runs in a worker process,
//! so cancelling a job can stop it at once.

use std::path::{Path, PathBuf};
use std::sync::Arc;

use serde::{Deserialize, Serialize};
use sietch_config::Loaded;
use sietch_proto::{Failure, JobResult, PlanCleanup, ProgressView, RunSummary, Unreadable};
use sietch_repo::{BackupRequest, Destination, Progress, Repo};
use sietch_rules::EvalContext;
use sietch_sched::JobKind;
use sietch_types::{DestinationId, PlanId, UnixTime};
use sietch_walk::Walker;

/// What the daemon sends a worker on its stdin: one JSON line. The daemon
/// keeps stdin open; when it closes, the worker stops.
#[derive(Serialize, Deserialize)]
pub struct WorkerInput {
    pub job: JobKind,
    pub destination: DestinationId,
    /// The destination's repository password. It travels over a pipe, never
    /// through a file or the command line.
    pub password: String,
    /// The daemon's time, for the snapshot and for retention.
    pub now: UnixTime,
    pub config_dir: PathBuf,
    pub home: String,
}

/// What a worker prints on its stdout: JSON lines.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum WorkerOutput {
    Progress(ProgressView),
    Done(JobResult),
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

/// Does the job, reporting how far it has got through `progress`.
pub fn execute(input: &WorkerInput, progress: &Arc<Progress>) -> Result<JobResult, Failure> {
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
            };
            let backup = repo
                .backup(&request, progress)
                .map_err(|err| crate::failure(failed(), &err))?;
            Ok(JobResult::Run(RunSummary {
                plan: plan.clone(),
                destination: dest.clone(),
                backup,
                unreadable: selection
                    .unreadable
                    .into_iter()
                    .map(|(path, error)| Unreadable { path, error })
                    .collect(),
            }))
        }
        JobKind::Cleanup { plan, dry_run } => {
            let retention = plan_config(&loaded, plan)?.retention.ok_or_else(|| {
                Failure::new(format!(
                    "plan `{plan}` has no retention, so cleanup would remove nothing"
                ))
            })?;
            open(&loaded, &input.home, dest, &input.password)?
                .cleanup(plan, &retention, input.now, *dry_run)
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
