//! `sietch runs`, `sietch compare` and `sietch dump`: getting things back
//! from any run of any device.

use clap::{Args, Subcommand, ValueEnum};
use exn::Exn;
use sietch_catalog::FileKind;
use sietch_proto::{Difference, DumpFormat, Request, Response};
use sietch_types::{DestinationId, DeviceId, PlanId};

use crate::client::{answer, unexpected};
use crate::snapshots_cmd::local_time;
use crate::table::Table;
use crate::{CliError, Env};

#[derive(Debug, Args)]
#[command(args_conflicts_with_subcommands = true)]
pub struct RunsArgs {
    #[command(subcommand)]
    pub command: Option<RunsCommand>,
    /// Only this plan's runs.
    #[arg(long)]
    plan: Option<PlanId>,
    /// Another device's runs [default: this device]
    #[arg(long)]
    device: Option<DeviceId>,
    /// Print JSON instead of text.
    #[arg(long)]
    pub json: bool,
}

#[derive(Debug, Subcommand)]
pub enum RunsCommand {
    /// Release a held run: cleanup goes by the plan's retention again, and
    /// its alert is resolved. Only the device that made the run can.
    Release(ReleaseArgs),
}

#[derive(Debug, Args)]
pub struct ReleaseArgs {
    /// The run, as `sietch runs` numbers it.
    pub run: u64,
    /// Print JSON instead of text.
    #[arg(long)]
    pub json: bool,
}

impl RunsArgs {
    pub fn request(&self) -> Request {
        match &self.command {
            Some(RunsCommand::Release(args)) => Request::RunRelease { run: args.run },
            None => Request::Runs {
                plan: self.plan.clone(),
                device: self.device.clone(),
            },
        }
    }
}

pub fn runs(env: &Env, args: &RunsArgs) -> Result<(), Exn<CliError>> {
    if let Some(RunsCommand::Release(release)) = &args.command {
        let response = answer(env, args.request())?;
        let Response::Released { run } = response else {
            return Err(unexpected(&response));
        };
        if release.json {
            return crate::print_json(&run);
        }
        println!(
            "Released run {} of plan `{}`: cleanup goes by the plan's retention again.",
            run.run, run.plan
        );
        return Ok(());
    }
    let response = answer(env, args.request())?;
    let Response::Runs { device, runs } = response else {
        return Err(unexpected(&response));
    };
    if args.json {
        return crate::print_json(&runs);
    }
    if runs.is_empty() {
        println!("The catalog of `{device}` has no runs yet.");
        return Ok(());
    }
    let mut table = Table::new([
        "RUN", "PLAN", "STARTED", "DEST", "FILES", "SIZE", "NEW", "CHANGED", "REMOVED", "SNAPSHOT",
    ]);
    for run in &runs {
        let mut number = run.run.to_string();
        if run.partial {
            number.push_str(" (partial)");
        }
        match run.held {
            Some(held) if held.released_at.is_none() => number.push_str(" (held)"),
            Some(_) => number.push_str(" (released)"),
            None => {}
        }
        table.row([
            number,
            run.plan.to_string(),
            local_time(run.started_at),
            run.destination.to_string(),
            run.files.to_string(),
            run.size.human(),
            run.files_new.to_string(),
            run.files_changed.to_string(),
            run.files_removed.to_string(),
            run.snapshot.chars().take(8).collect(),
        ]);
    }
    print!("{}", table.render());
    Ok(())
}

#[derive(Debug, Args)]
pub struct CompareArgs {
    /// The folder (or file) to compare.
    path: String,
    /// The earlier run, as `sietch runs` numbers it.
    #[arg(long)]
    from: u64,
    /// The later run, of the same plan.
    #[arg(long)]
    to: u64,
    /// Another device's runs [default: this device]
    #[arg(long)]
    device: Option<DeviceId>,
    /// Print JSON instead of text.
    #[arg(long)]
    pub json: bool,
}

impl CompareArgs {
    pub fn request(&self, home: &str) -> Result<Request, Exn<CliError>> {
        Ok(Request::Compare {
            path: crate::explain_cmd::absolute(&self.path, home)?,
            from: self.from,
            to: self.to,
            device: self.device.clone(),
        })
    }
}

pub fn compare(env: &Env, args: &CompareArgs) -> Result<(), Exn<CliError>> {
    let response = answer(env, args.request(&env.home)?)?;
    let Response::Compared(comparison) = response else {
        return Err(unexpected(&response));
    };
    if args.json {
        return crate::print_json(&comparison);
    }
    let (from, to) = (&comparison.from, &comparison.to);
    println!(
        "{} from run {} ({}) to run {} ({}):",
        comparison.path,
        from.run,
        local_time(from.started_at),
        to.run,
        local_time(to.started_at)
    );
    if comparison.differences.is_empty() {
        println!("nothing changed.");
        return Ok(());
    }
    let mut table = Table::new(["", "PATH", "BEFORE", "AFTER"]);
    let size = |version: Option<&sietch_proto::FileVersion>| {
        version
            .filter(|v| v.kind != FileKind::Dir)
            .map(|v| v.size.human())
            .unwrap_or_default()
    };
    for difference in &comparison.differences {
        let mut path = difference.path.clone();
        let is_dir = difference
            .after
            .as_ref()
            .or(difference.before.as_ref())
            .is_some_and(|v| v.kind == FileKind::Dir);
        if is_dir {
            path.push('/');
        }
        table.row([
            match difference.difference {
                Difference::Added => "+",
                Difference::Removed => "-",
                Difference::Changed => "~",
            }
            .to_owned(),
            path,
            size(difference.before.as_ref()),
            size(difference.after.as_ref()),
        ]);
    }
    print!("{}", table.render());
    let count = |which: Difference| {
        comparison
            .differences
            .iter()
            .filter(|d| d.difference == which)
            .count() as u64
    };
    println!(
        "{} added, {} removed, {} changed",
        count(Difference::Added),
        count(Difference::Removed),
        count(Difference::Changed)
    );
    Ok(())
}

#[derive(Debug, Clone, Copy, ValueEnum)]
enum Format {
    /// A file as it is, a folder as a zip.
    Auto,
    /// A file's contents.
    Raw,
    Zip,
    Tar,
}

#[derive(Debug, Args)]
pub struct DumpArgs {
    /// The snapshot: its id, the start of it, or `latest`.
    snapshot: String,
    /// The file or folder, by its original path.
    path: String,
    /// The file to write.
    #[arg(short, long, value_name = "FILE")]
    output: String,
    #[arg(long, value_enum, default_value = "auto")]
    format: Format,
    /// Another device's snapshot, read with the key it gave this device.
    #[arg(long)]
    device: Option<DeviceId>,
    /// The destination the snapshot is in [default: the only one]
    #[arg(long)]
    dest: Option<DestinationId>,
    /// Print JSON instead of text.
    #[arg(long)]
    pub json: bool,
}

impl DumpArgs {
    pub fn request(&self, home: &str) -> Result<Request, Exn<CliError>> {
        Ok(Request::Dump {
            snapshot: self.snapshot.clone(),
            path: crate::explain_cmd::absolute(&self.path, home)?,
            to: crate::explain_cmd::absolute(&self.output, home)?,
            format: match self.format {
                Format::Auto => DumpFormat::Auto,
                Format::Raw => DumpFormat::Raw,
                Format::Zip => DumpFormat::Zip,
                Format::Tar => DumpFormat::Tar,
            },
            device: self.device.clone(),
            destination: self.dest.clone(),
        })
    }
}

pub fn dump(env: &Env, args: &DumpArgs) -> Result<(), Exn<CliError>> {
    let response = answer(env, args.request(&env.home)?)?;
    let Response::Dumped(dumped) = response else {
        return Err(unexpected(&response));
    };
    if args.json {
        return crate::print_json(&dumped);
    }
    let what = match dumped.format {
        DumpFormat::Zip => " as a zip",
        DumpFormat::Tar => " as a tar",
        DumpFormat::Auto | DumpFormat::Raw => "",
    };
    println!(
        "wrote {} ({}) from snapshot {}{what} to {}",
        crate::count(dumped.files, "file"),
        dumped.size.human(),
        dumped.snapshot.chars().take(8).collect::<String>(),
        dumped.to
    );
    Ok(())
}
