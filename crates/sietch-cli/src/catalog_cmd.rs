//! `sietch sync`, `sietch ls` and `sietch history`: the catalog every
//! device keeps of what it backed up, read from the destinations.

use std::process::ExitCode;

use clap::Args;
use exn::Exn;
use sietch_catalog::FileKind;
use sietch_proto::{Request, Response};
use sietch_types::{DeviceId, PlanId};

use crate::client::{answer, unexpected};
use crate::snapshots_cmd::local_time;
use crate::table::Table;
use crate::{CliError, Env};

#[derive(Debug, Args)]
pub struct SyncArgs {
    /// Print JSON instead of text.
    #[arg(long)]
    pub json: bool,
}

#[derive(Debug, Args)]
pub struct LsArgs {
    /// The folder to list [default: /]
    path: Option<String>,
    /// Only what this plan backed up.
    #[arg(long)]
    plan: Option<PlanId>,
    /// Another device's catalog [default: this device]
    #[arg(long)]
    device: Option<DeviceId>,
    /// What this run held, as `sietch runs` numbers it, instead of the
    /// latest.
    #[arg(long, conflicts_with = "plan")]
    run: Option<u64>,
    /// Print JSON instead of text.
    #[arg(long)]
    pub json: bool,
}

#[derive(Debug, Args)]
pub struct HistoryArgs {
    /// The file or folder.
    path: String,
    /// Only this plan's versions.
    #[arg(long)]
    plan: Option<PlanId>,
    /// Another device's catalog [default: this device]
    #[arg(long)]
    device: Option<DeviceId>,
    /// Print JSON instead of text.
    #[arg(long)]
    pub json: bool,
}

impl SyncArgs {
    pub const fn request(&self) -> Request {
        Request::Sync
    }
}

impl LsArgs {
    pub fn request(&self, home: &str) -> Result<Request, Exn<CliError>> {
        Ok(Request::Ls {
            path: self
                .path
                .as_deref()
                .map(|path| crate::explain_cmd::absolute(path, home))
                .transpose()?,
            plan: self.plan.clone(),
            device: self.device.clone(),
            run: self.run,
        })
    }
}

impl HistoryArgs {
    pub fn request(&self, home: &str) -> Result<Request, Exn<CliError>> {
        Ok(Request::History {
            path: crate::explain_cmd::absolute(&self.path, home)?,
            plan: self.plan.clone(),
            device: self.device.clone(),
        })
    }
}

/// Fails when a destination or a device's records had a problem, so a
/// script notices.
pub fn sync(env: &Env, args: &SyncArgs) -> Result<ExitCode, Exn<CliError>> {
    let response = answer(env, args.request())?;
    let Response::Synced { destinations } = response else {
        return Err(unexpected(&response));
    };
    let troubled = destinations.iter().any(|dest| {
        dest.problem.is_some() || dest.devices.iter().any(|device| device.problem.is_some())
    });
    if args.json {
        crate::print_json(&destinations)?;
    } else if destinations.is_empty() {
        println!("No destinations yet: `sietch dest add` adds one.");
    } else {
        let mut table = Table::new(["DEST", "DEVICE", "RECORD", "READ", "PROBLEM"]);
        for dest in &destinations {
            let name = dest.destination.to_string();
            if let Some(problem) = &dest.problem {
                table.row([
                    name.clone(),
                    String::new(),
                    String::new(),
                    String::new(),
                    std::iter::once(problem.message.as_str())
                        .chain(problem.causes.iter().map(String::as_str))
                        .collect::<Vec<_>>()
                        .join(": "),
                ]);
            }
            for device in &dest.devices {
                table.row([
                    name.clone(),
                    device.device.to_string(),
                    device
                        .position
                        .map_or_else(|| "-".to_owned(), |p| p.to_string()),
                    device.applied.to_string(),
                    device
                        .problem
                        .clone()
                        .or_else(|| device.ignored.as_ref().map(|why| format!("ignored: {why}")))
                        .unwrap_or_default(),
                ]);
            }
            if dest.published > 0 {
                println!(
                    "{}: wrote {}",
                    dest.destination,
                    crate::count(dest.published, "record")
                );
            }
        }
        print!("{}", table.render());
    }
    Ok(if troubled {
        ExitCode::FAILURE
    } else {
        ExitCode::SUCCESS
    })
}

fn name_in(folder: &str, path: &str) -> String {
    let name = path
        .strip_prefix(folder)
        .unwrap_or(path)
        .trim_start_matches('/');
    if name.is_empty() {
        path.to_owned()
    } else {
        name.to_owned()
    }
}

pub fn ls(env: &Env, args: &LsArgs) -> Result<(), Exn<CliError>> {
    let response = answer(env, args.request(&env.home)?)?;
    let Response::Listing {
        device,
        path,
        entries,
    } = response
    else {
        return Err(unexpected(&response));
    };
    if args.json {
        return crate::print_json(&entries);
    }
    if entries.is_empty() {
        println!("The catalog of `{device}` has nothing in {path}.");
        return Ok(());
    }
    let mut table = Table::new(["NAME", "SIZE", "MODIFIED", "PLAN", "SINCE RUN"]);
    for entry in &entries {
        let mut name = name_in(&path, &entry.path);
        let size = if entry.kind == FileKind::Dir {
            name.push('/');
            String::new()
        } else {
            entry.size.human()
        };
        table.row([
            name,
            size,
            entry.mtime.map(local_time).unwrap_or_default(),
            entry.plan.to_string(),
            entry.since_run.to_string(),
        ]);
    }
    print!("{}", table.render());
    Ok(())
}

pub fn history(env: &Env, args: &HistoryArgs) -> Result<(), Exn<CliError>> {
    let response = answer(env, args.request(&env.home)?)?;
    let Response::History {
        device,
        path,
        versions,
    } = response
    else {
        return Err(unexpected(&response));
    };
    if args.json {
        return crate::print_json(&versions);
    }
    if versions.is_empty() {
        println!("The catalog of `{device}` has no version of {path}.");
        return Ok(());
    }
    let mut table = Table::new([
        "PLAN", "FROM", "UNTIL", "SIZE", "MODIFIED", "CONTENT", "SNAPSHOT",
    ]);
    for version in &versions {
        table.row([
            version.plan.to_string(),
            format!("run {} {}", version.since_run, local_time(version.since)),
            match (version.until_run, version.until) {
                (Some(run), Some(at)) => format!("run {run} {}", local_time(at)),
                (Some(run), None) => format!("run {run}"),
                _ => "now".to_owned(),
            },
            if version.kind == FileKind::Dir {
                String::new()
            } else {
                version.size.human()
            },
            version.mtime.map(local_time).unwrap_or_default(),
            version
                .content
                .as_deref()
                .map(|c| c.chars().take(8).collect())
                .unwrap_or_default(),
            version.snapshot.chars().take(8).collect(),
        ]);
    }
    print!("{}", table.render());
    Ok(())
}
