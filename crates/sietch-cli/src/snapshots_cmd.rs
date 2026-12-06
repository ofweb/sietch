//! `sietch snapshots` and `sietch restore`: what's been backed up, and
//! getting it back.

use std::path::PathBuf;

use clap::Args;
use exn::{Exn, ResultExt};
use serde::Serialize;
use sietch_config::Config;
use sietch_repo::SnapshotInfo;
use sietch_rules::tilde;
use sietch_secrets::{Env as SecretEnv, Resolver};
use sietch_types::{DestinationId, PlanId, UnixTime};

use crate::dest_cmd::open_repo;
use crate::table::Table;
use crate::{CliError, Env, count};

#[derive(Debug, Args)]
pub struct SnapshotsArgs {
    /// Only this plan's snapshots (in its destination, unless --dest says
    /// otherwise).
    #[arg(long)]
    plan: Option<PlanId>,
    /// Only this destination's snapshots.
    #[arg(long)]
    dest: Option<DestinationId>,
    /// Print JSON instead of text.
    #[arg(long)]
    json: bool,
}

#[derive(Debug, Args)]
pub struct RestoreArgs {
    /// The snapshot: its id, the start of it, or `latest` (with --plan, the
    /// plan's latest).
    snapshot: String,
    /// What to restore, by its original path; all of the snapshot if none.
    paths: Vec<String>,
    /// The folder to restore into, which must be empty or not exist yet.
    /// Each path is restored at its full original path below it.
    #[arg(long, value_name = "FOLDER")]
    to: PathBuf,
    /// The plan the snapshot belongs to.
    #[arg(long)]
    plan: Option<PlanId>,
    /// The destination to restore from [default: the plan's, or the only
    /// one]
    #[arg(long)]
    dest: Option<DestinationId>,
    /// Print JSON instead of text.
    #[arg(long)]
    json: bool,
}

/// The destinations a command looks at: the one asked for, the plan's, or
/// all of them.
fn destinations(
    config: &Config,
    plan: Option<&PlanId>,
    dest: Option<&DestinationId>,
) -> Result<Vec<DestinationId>, Exn<CliError>> {
    if let Some(dest) = dest {
        return Ok(vec![dest.clone()]);
    }
    if let Some(plan) = plan {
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
        return Ok(vec![plan_config.destination.clone()]);
    }
    Ok(config.destination.keys().cloned().collect())
}

#[derive(Serialize)]
struct Listed {
    destination: DestinationId,
    #[serde(flatten)]
    snapshot: SnapshotInfo,
}

pub fn snapshots(env: &Env, args: &SnapshotsArgs) -> Result<(), Exn<CliError>> {
    let config = env.read_config()?.load()?.config;
    let dests = destinations(&config, args.plan.as_ref(), args.dest.as_ref())?;
    let secrets = Resolver::new(SecretEnv::process());
    let mut listed = Vec::new();
    for id in &dests {
        // With several destinations, one that's away doesn't hide the
        // others' snapshots.
        let snapshots = open_repo(env, &config, id, &secrets).and_then(|repo| {
            repo.snapshots(args.plan.as_ref())
                .or_raise(|| CliError::new(format!("can't list snapshots in `{id}`")))
        });
        match snapshots {
            Ok(snapshots) => listed.extend(snapshots.into_iter().map(|snapshot| Listed {
                destination: id.clone(),
                snapshot,
            })),
            Err(err) if dests.len() > 1 => crate::warn(&err),
            Err(err) => return Err(err),
        }
    }
    listed.sort_by_key(|entry| entry.snapshot.time);

    if args.json {
        return crate::print_json(&listed);
    }
    if listed.is_empty() {
        println!("No snapshots yet: `sietch run <plan>` makes one.");
        return Ok(());
    }
    let mut table = Table::new([
        "ID", "TIME", "PLAN", "DEST", "HOST", "FILES", "SIZE", "PATHS",
    ]);
    for entry in &listed {
        let snap = &entry.snapshot;
        table.row([
            snap.id.chars().take(8).collect(),
            local_time(snap.time),
            snap.plan
                .as_ref()
                .map(ToString::to_string)
                .unwrap_or_default(),
            entry.destination.to_string(),
            snap.host.clone(),
            snap.files.to_string(),
            snap.size.human(),
            snap.paths
                .iter()
                .map(|path| tilde(path, &env.home))
                .collect::<Vec<_>>()
                .join(" "),
        ]);
    }
    print!("{}", table.render());
    Ok(())
}

pub fn restore(env: &Env, args: &RestoreArgs) -> Result<(), Exn<CliError>> {
    let config = env.read_config()?.load()?.config;
    let dests = destinations(&config, args.plan.as_ref(), args.dest.as_ref())?;
    let [dest] = dests.as_slice() else {
        exn::bail!(CliError::new(
            "say which destination to restore from, with --dest or --plan"
        ));
    };
    let mut paths = Vec::new();
    for path in &args.paths {
        paths.push(crate::explain_cmd::absolute(path, &env.home)?);
    }
    let to = std::path::absolute(&args.to)
        .or_raise(|| CliError::new(format!("can't find the folder {}", args.to.display())))?;

    let secrets = Resolver::new(SecretEnv::process());
    let summary = open_repo(env, &config, dest, &secrets)?
        .restore(&args.snapshot, args.plan.as_ref(), &paths, &to)
        .or_raise(|| CliError::new(format!("can't restore `{}`", args.snapshot)))?;
    if args.json {
        return crate::print_json(&summary);
    }
    let short: String = summary.snapshot.chars().take(8).collect();
    println!(
        "Restored {} and {} ({}) from snapshot {short} into {}",
        count(summary.files, "file"),
        count(summary.dirs, "folder"),
        summary.size.human(),
        tilde(&to.to_string_lossy(), &env.home)
    );
    Ok(())
}

/// A time as the person reading it lives it.
pub fn local_time(time: UnixTime) -> String {
    jiff::Timestamp::from_second(time.as_secs()).map_or_else(
        |_| time.as_secs().to_string(),
        |ts| {
            ts.to_zoned(jiff::tz::TimeZone::system())
                .strftime("%Y-%m-%d %H:%M")
                .to_string()
        },
    )
}
