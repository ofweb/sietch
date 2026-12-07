//! `sietch snapshots` and `sietch restore`: what's been backed up, and
//! getting it back.

use std::path::PathBuf;
use std::process::ExitCode;

use clap::Args;
use exn::{Exn, ResultExt};
use sietch_proto::{Request, Response};
use sietch_rules::tilde;
use sietch_sched::JobKind;
use sietch_types::{DestinationId, DeviceId, PlanId, UnixTime};

use crate::client::{answer, exn, unexpected};
use crate::table::Table;
use crate::{CliError, Env};

#[derive(Debug, Args)]
pub struct SnapshotsArgs {
    /// Only this plan's snapshots (in its destination, unless --dest says
    /// otherwise).
    #[arg(long)]
    plan: Option<PlanId>,
    /// Only this destination's snapshots.
    #[arg(long)]
    dest: Option<DestinationId>,
    /// Another device's snapshots, from its repositories, read with the key
    /// it gave this device.
    #[arg(long)]
    device: Option<DeviceId>,
    /// Print JSON instead of text.
    #[arg(long)]
    pub json: bool,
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
    /// Restore another device's snapshot: from its repository in the
    /// destination, read with the key it gave this device.
    #[arg(long)]
    device: Option<DeviceId>,
    /// Follow the restore to the end.
    #[arg(long)]
    wait: bool,
    /// Print JSON instead of text.
    #[arg(long)]
    json: bool,
}

impl SnapshotsArgs {
    pub fn request(&self) -> Request {
        Request::Snapshots {
            plan: self.plan.clone(),
            destination: self.dest.clone(),
            device: self.device.clone(),
        }
    }
}

pub fn snapshots(env: &Env, args: &SnapshotsArgs) -> Result<(), Exn<CliError>> {
    let response = answer(env, args.request())?;
    let Response::Snapshots {
        snapshots: listed,
        problems,
    } = response
    else {
        return Err(unexpected(&response));
    };
    // With several destinations, one that's away doesn't hide the others'
    // snapshots.
    for problem in problems {
        crate::warn(&exn(problem));
    }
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

impl RestoreArgs {
    /// The request, with paths made absolute against the current folder.
    pub fn request(&self, home: &str) -> Result<Request, Exn<CliError>> {
        let mut paths = Vec::new();
        for path in &self.paths {
            paths.push(crate::explain_cmd::absolute(path, home)?);
        }
        let to = std::path::absolute(&self.to)
            .or_raise(|| CliError::new(format!("can't find the folder {}", self.to.display())))?;
        let job = JobKind::Restore {
            snapshot: self.snapshot.clone(),
            device: self.device.clone(),
            plan: self.plan.clone(),
            destination: self.dest.clone(),
            paths,
            to: to.to_string_lossy().into_owned(),
        };
        Ok(crate::jobs::enqueue(job, None, self.wait))
    }
}

pub fn restore(env: &Env, args: &RestoreArgs) -> Result<ExitCode, Exn<CliError>> {
    crate::jobs::queue(env, args.request(&env.home)?, args.json)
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
