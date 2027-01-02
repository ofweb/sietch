//! Doing a job: a backup, a cleanup, a restore, a receive or a check. Runs
//! in a worker process, so cancelling a job can stop it at once.

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::Instant;

use serde::{Deserialize, Serialize};
use sietch_config::Loaded;
use sietch_proto::{
    CheckSummary, Failure, JobResult, PlanCleanup, ProgressView, RunSummary, Unreadable,
};
use sietch_repo::{BackupRequest, Progress, Repo, RestoreHow};
use sietch_rules::EvalContext;
use sietch_sched::JobKind;
use sietch_store::{NewRun, Shared};
use sietch_types::{DestinationId, DeviceId, PlanId, UnixTime};
use sietch_walk::Walker;

use crate::access;

/// What the daemon sends a worker on its stdin: one JSON line. The daemon
/// keeps stdin open; when it closes, the worker stops.
#[derive(Serialize, Deserialize)]
pub struct WorkerInput {
    pub job: JobKind,
    /// The device the job's runs are recorded as, and its snapshots' host.
    pub device: DeviceId,
    pub destination: DestinationId,
    /// The password the config names for this device's repository, if
    /// it names one. It travels over a pipe, never through a file or the
    /// command line. Without it, the worker derives the password from the
    /// device key.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub password: Option<String>,
    /// The secrets reaching the destination takes, by reference, sent the
    /// same way.
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub storage_secrets: BTreeMap<String, String>,
    /// The daemon's time, for the snapshot and for retention.
    pub now: UnixTime,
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

/// Opens `owner`'s repository in the job's destination: this device's if
/// `owner` is `None`.
pub(crate) fn open(
    input: &WorkerInput,
    loaded: &Loaded,
    owner: Option<&DeviceId>,
) -> Result<Repo, Failure> {
    open_in(input, loaded, &input.destination, owner)
}

/// Opens `owner`'s repository in destination `id`: this device's if `owner`
/// is `None`.
pub(crate) fn open_in(
    input: &WorkerInput,
    loaded: &Loaded,
    id: &DestinationId,
    owner: Option<&DeviceId>,
) -> Result<Repo, Failure> {
    let dest = loaded
        .config
        .destination
        .get(id)
        .ok_or_else(|| Failure::new(format!("there is no destination `{id}`")))?;
    let owner = owner.unwrap_or(&input.device);
    let secret = |reference: &sietch_types::SecretRef| {
        input
            .storage_secrets
            .get(reference.as_str())
            .cloned()
            .map(sietch_secrets::SecretString::from)
            .ok_or_else(|| format!("the daemon sent no `{reference}`"))
    };
    let place = access::place(
        id,
        dest,
        &loaded.config,
        &input.home,
        &input.data_dir,
        &secret,
    )?;
    let password = match (&input.password, owner == &input.device) {
        (Some(password), true) => sietch_secrets::Secret::new(password.clone()),
        (None, true) => access::derived_password(&crate::device_key(&input.config_dir)?, owner),
        (_, false) => access::read_key(
            id,
            &place,
            owner,
            &input.device,
            &crate::device_key(&input.config_dir)?,
        )?,
    };
    access::repository(id, &place, owner)?
        .open(password.expose_secret())
        .map_err(|err| crate::failure(access::open_failed(id, owner, &input.device), &err))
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

/// When a run is held, as the config's `[safety]` says.
fn hold_rule(loaded: &Loaded) -> sietch_catalog::HoldRule {
    let safety = loaded.config.safety.unwrap_or_default();
    sietch_catalog::HoldRule {
        share: safety.share,
        files: safety.files,
    }
}

/// Records a run in the catalog: the files its snapshot holds that the
/// plan's last run didn't, and the ones it no longer holds. A run that
/// changed or lost too much of the plan is held in the same record.
fn catalog(
    input: &WorkerInput,
    repo: Repo,
    summary: &mut RunSummary,
    finished: UnixTime,
    rule: sietch_catalog::HoldRule,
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
    let hold = sietch_catalog::hold(&changes.counts, rule);
    let (number, _) = shared
        .commit(finished, |writer| {
            let number = writer.add_run(&run, &changes)?;
            if let Some(hold) = &hold {
                writer.hold_run(number, &summary.plan, hold, finished)?;
            }
            Ok(number)
        })
        .map_err(stored)?;
    summary.held = hold;
    Ok(number)
}

/// Does the job, reporting how far it has got through `progress`.
pub fn execute(input: &WorkerInput, progress: &Arc<Progress>) -> Result<JobResult, Failure> {
    let started = Instant::now();
    let loaded = loaded(input)?;
    let dest = &input.destination;
    match &input.job {
        JobKind::Run { plan } => {
            let source = plan_config(&loaded, plan)?.source_volume.as_ref();
            crate::volume::require(source)?;
            let engine = &loaded.engine;
            let index = engine
                .plan_index(plan)
                .ok_or_else(|| Failure::new(format!("the rules don't know plan `{plan}`")))?;
            let roots = engine.roots().paths;
            let context = EvalContext { now: input.now };
            let skipped = crate::volume::unavailable_sources(&loaded.config);
            let db = open_shared(&input.data_dir, input.device.clone())?;
            if !skipped.is_empty() {
                let current = db
                    .current_versions(plan)
                    .map_err(|err| crate::failure("Cannot check previous source paths", &err))?;
                for mount in &skipped {
                    // A confirmed split explicitly moves the old history out of
                    // this plan. Otherwise never infer removals on an absent drive.
                    let split = engine.rules().any(|rule| {
                        rule.enabled
                            && rule.if_routed_to.as_ref() == Some(plan)
                            && rule.to_remove.contains(plan)
                            && rule.matcher
                                == sietch_rules::MatcherSpec::Expr(format!("path:{mount}"))
                            && rule.to_add.iter().any(|to| {
                                loaded
                                    .config
                                    .plan
                                    .get(to)
                                    .and_then(|p| p.source_volume.as_ref())
                                    .is_some_and(|v| v.mount == *mount)
                            })
                    });
                    if !split
                        && current
                            .iter()
                            .any(|item| sietch_rules::is_within(&item.version.path, mount))
                    {
                        return Err(Failure::new(format!(
                            "Plan `{plan}` also uses {mount}. Connect the drive or split this plan before backing up."
                        )));
                    }
                }
            }
            let mut selection = Walker::new(engine, context, None)
                .skipping(&skipped)
                .select(&roots, index);
            // Copies other devices' files are already backed up where they
            // come from.
            let copies = db
                .copy_targets()
                .map_err(|err| crate::failure("the shared database failed", &err))?;
            let intos: Vec<&str> = loaded.receives.iter().map(|r| r.into.as_str()).collect();
            crate::receiving::skip_copies(&mut selection.paths, &copies, &intos);
            if selection.paths.is_empty() {
                return Err(Failure::new(format!(
                    "plan `{plan}` selects nothing to back up; `sietch preview --plan {plan}` \
                     shows why"
                )));
            }
            let failed = || format!("can't back up plan `{plan}` to `{dest}`");
            let repo = open(input, &loaded, None).map_err(|f| Failure {
                message: failed(),
                causes: std::iter::once(f.message).chain(f.causes).collect(),
            })?;
            crate::volume::require(source)?;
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
            crate::volume::require(source)?;
            let mut summary = RunSummary {
                plan: plan.clone(),
                destination: dest.clone(),
                backup,
                run: None,
                held: None,
                unreadable: selection
                    .unreadable
                    .into_iter()
                    .map(|(path, error)| Unreadable { path, error })
                    .collect(),
            };
            let elapsed = i64::try_from(started.elapsed().as_secs()).unwrap_or(i64::MAX);
            let finished = UnixTime::from_secs(input.now.as_secs().saturating_add(elapsed));
            let rule = hold_rule(&loaded);
            summary.run = Some(catalog(input, repo, &mut summary, finished, rule).map_err(
                |f| Failure {
                    message: format!(
                        "plan `{plan}` is backed up as snapshot {}, but it can't go in the catalog",
                        summary.backup.snapshot
                    ),
                    causes: std::iter::once(f.message).chain(f.causes).collect(),
                },
            )?);
            Ok(JobResult::Run(summary))
        }
        JobKind::Cleanup { plan, dry_run } => {
            let retention = plan_config(&loaded, plan)?.retention.ok_or_else(|| {
                Failure::new(format!(
                    "plan `{plan}` has no retention, so cleanup would remove nothing"
                ))
            })?;
            // A held run keeps everything before it, until it's released.
            let held_since = open_shared(&input.data_dir, input.device.clone())?
                .held_since(&input.device, plan)
                .map_err(|err| crate::failure("the shared database failed", &err))?;
            // The repository is this device's own; the host filter keeps a
            // snapshot some other computer wrote into it out of reach.
            open(input, &loaded, None)?
                .cleanup(
                    plan,
                    input.device.as_str(),
                    &retention,
                    input.now,
                    *dry_run,
                    held_since,
                )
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
            device,
            plan,
            paths,
            to,
            overwrite,
            flat,
            ..
        } => open(input, &loaded, device.as_ref())?
            .restore(
                snapshot,
                plan.as_ref(),
                paths,
                Path::new(to),
                RestoreHow {
                    overwrite: *overwrite,
                    flat: *flat,
                },
            )
            .map(JobResult::Restore)
            .map_err(|err| crate::failure(format!("can't restore `{snapshot}`"), &err)),
        JobKind::Receive { receive, .. } => {
            crate::receiving::receive(input, &loaded, receive).map(JobResult::Receive)
        }
        JobKind::Check {
            destination,
            read_data,
        } => {
            let mut checked = open(input, &loaded, None)?
                .check(*read_data)
                .map_err(|err| crate::failure(format!("can't check `{destination}`"), &err))?;
            if !checked.errors.is_empty() {
                return Err(Failure {
                    message: format!(
                        "the check of this device's repository in `{destination}` found problems"
                    ),
                    causes: checked.errors,
                });
            }
            let mut add_only = None;
            if let Some(dest_cfg) = loaded.config.destination.get(destination)
                && !matches!(dest_cfg.plugin.as_str(), "local" | "gdrive")
            {
                let secret = |reference: &sietch_types::SecretRef| {
                    input
                        .storage_secrets
                        .get(reference.as_str())
                        .cloned()
                        .map(sietch_secrets::SecretString::from)
                        .ok_or_else(|| format!("the daemon sent no `{reference}`"))
                };
                if let Ok(place) = access::place(
                    destination,
                    dest_cfg,
                    &loaded.config,
                    &input.home,
                    &input.data_dir,
                    &secret,
                ) && let Ok(info) = place.storage().info()
                {
                    add_only = info.add_only;
                    if let Some(warning) = info.add_only_warning {
                        checked.warnings.push(warning);
                    }
                }
            }
            Ok(JobResult::Check(CheckSummary {
                destination: destination.clone(),
                snapshots: checked.snapshots,
                read_data: *read_data,
                warnings: checked.warnings,
                add_only,
            }))
        }
    }
}
