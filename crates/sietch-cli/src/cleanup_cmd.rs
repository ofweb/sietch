//! `sietch cleanup <plan>`: remove the snapshots the plan's retention
//! doesn't keep.

use clap::Args;
use exn::{Exn, ResultExt};
use sietch_repo::SnapshotInfo;
use sietch_secrets::{Env as SecretEnv, Resolver};
use sietch_types::PlanId;

use crate::dest_cmd::open_repo;
use crate::{CliError, Env, count};

#[derive(Debug, Args)]
pub struct CleanupArgs {
    /// The plan to clean up, as named in the config.
    plan: PlanId,
    /// Only show what would be removed.
    #[arg(long)]
    dry_run: bool,
    /// Print JSON instead of text.
    #[arg(long)]
    json: bool,
}

pub fn run(env: &Env, args: &CleanupArgs) -> Result<(), Exn<CliError>> {
    let config = env.read_config()?.load()?.config;
    let plan = &args.plan;
    let Some(plan_config) = config.plan.get(plan) else {
        let known: Vec<String> = config.plan.keys().map(ToString::to_string).collect();
        exn::bail!(CliError::new(format!(
            "there is no plan `{plan}`; plans: {}",
            if known.is_empty() {
                "none yet".to_owned()
            } else {
                known.join(", ")
            }
        )));
    };
    let Some(retention) = &plan_config.retention else {
        exn::bail!(CliError::new(format!(
            "plan `{plan}` has no retention, so cleanup would remove nothing; add one, like \
             `retention = {{ daily = 7, weekly = 4 }}`"
        )));
    };
    let dest = &plan_config.destination;
    let secrets = Resolver::new(SecretEnv::process());
    let summary = open_repo(env, &config, dest, &secrets)?
        .cleanup(plan, retention, env.now, args.dry_run)
        .or_raise(|| CliError::new(format!("can't clean up plan `{plan}` in `{dest}`")))?;

    if args.json {
        return crate::print_json(&summary);
    }
    let short = |snap: &SnapshotInfo| snap.id.chars().take(8).collect::<String>();
    let verb = if args.dry_run {
        "Would remove"
    } else {
        "Removed"
    };
    println!(
        "{verb} {} of plan `{plan}` in `{dest}`, keeping {} ({retention}).",
        count(summary.removed.len() as u64, "snapshot"),
        count(summary.kept.len() as u64, "snapshot"),
    );
    for snap in &summary.removed {
        println!(
            "  {} {}",
            short(snap),
            crate::snapshots_cmd::local_time(snap.time)
        );
    }
    if !args.dry_run {
        println!(
            "Marked {} no snapshot uses for deletion by a later cleanup; deleted {} marked earlier.",
            summary.marked.human(),
            summary.deleted.human()
        );
    }
    Ok(())
}
