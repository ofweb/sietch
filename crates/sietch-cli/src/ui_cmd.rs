//! `sietch ui`, `sietch inbox` and `sietch plans add`: the web UI's way in,
//! what needs looking at, and a first plan.

use clap::{Args, Subcommand};
use exn::Exn;
use sietch_proto::{InboxItem, Request, Response};
use sietch_types::{DestinationId, PlanId};

use crate::client::{answer, unexpected};
use crate::status_cmd::relative;
use crate::{CliError, Env, print_json};

#[derive(Debug, Args)]
pub struct UiArgs {
    /// Print the sign-in link instead of opening a browser.
    #[arg(long)]
    pub no_browser: bool,
}

impl UiArgs {
    pub const fn request(&self) -> Request {
        Request::UiLink
    }
}

/// Opens the web UI, signed in. The link works once, for a few minutes.
pub fn ui(env: &Env, args: &UiArgs) -> Result<(), Exn<CliError>> {
    let response = answer(env, args.request())?;
    let Response::UiLink { url } = response else {
        return Err(unexpected(&response));
    };
    if args.no_browser {
        println!("{url}");
        return Ok(());
    }
    if let Err(err) = sietch_os::open_in_browser(&url) {
        eprintln!("can't open a browser ({err}); open this link, once:");
    }
    println!("{url}");
    Ok(())
}

#[derive(Debug, Args)]
pub struct InboxArgs {
    /// Print JSON instead of text.
    #[arg(long)]
    pub json: bool,
}

impl InboxArgs {
    pub const fn request(&self) -> Request {
        Request::Inbox
    }
}

pub fn inbox(env: &Env, args: &InboxArgs) -> Result<(), Exn<CliError>> {
    let response = answer(env, args.request())?;
    let Response::Inbox(inbox) = response else {
        return Err(unexpected(&response));
    };
    if args.json {
        return print_json(&inbox);
    }
    if inbox.items.is_empty() {
        println!("Nothing needs looking at.");
        return Ok(());
    }
    let since = |time: Option<sietch_types::UnixTime>| {
        time.map_or_else(
            || "never succeeded".to_owned(),
            |t| format!("last success {}", relative(t, inbox.now)),
        )
    };
    for item in &inbox.items {
        match item {
            InboxItem::ConfigProblem { device, problem } => {
                println!("{device}: the config can't be read: {}", problem.one_line());
            }
            InboxItem::PlanFailed {
                device,
                plan,
                failures,
                last_success,
                error,
                ..
            } => {
                let error = error
                    .as_ref()
                    .map(|e| format!(": {}", e.one_line()))
                    .unwrap_or_default();
                println!(
                    "{device}: plan `{plan}` failed {} ({}){error}",
                    crate::count(u64::from(*failures), "time"),
                    since(*last_success)
                );
            }
            InboxItem::RunHeld {
                device,
                plan,
                run,
                started_at,
                hold,
            } => {
                let release = if device == &inbox.device {
                    format!("`sietch runs release {run}` releases it")
                } else {
                    format!("`{device}` can release it")
                };
                println!(
                    "{device}: run {run} of plan `{plan}` ({}) is held: {} of {} files changed \
                     or went ({}%). Cleanup keeps every snapshot before it; {release}.",
                    relative(*started_at, inbox.now),
                    hold.changed + hold.removed,
                    hold.before,
                    hold.percent()
                );
            }
            InboxItem::CheckFailed {
                device,
                destination,
                at,
                error,
            } => {
                let error = error
                    .as_ref()
                    .map(|e| format!(": {}", e.one_line()))
                    .unwrap_or_default();
                println!(
                    "{device}: the check of `{destination}` failed {}{error}",
                    relative(*at, inbox.now)
                );
            }
            InboxItem::PlanStale {
                device,
                plan,
                last_success,
            } => println!(
                "{device}: plan `{plan}` is overdue ({})",
                since(*last_success)
            ),
            InboxItem::ReceiveFailed {
                receive,
                from,
                at,
                error,
            } => println!(
                "receive `{receive}` from `{from}` failed{}: {}",
                at.map(|t| format!(" {}", relative(t, inbox.now)))
                    .unwrap_or_default(),
                error.one_line()
            ),
            InboxItem::ReceiveInTheWay {
                receive,
                from,
                in_the_way,
                failed,
            } => {
                println!("receive `{receive}` from `{from}` needs looking at:");
                for entry in in_the_way {
                    println!(
                        "  left {} alone: {}",
                        sietch_rules::tilde(&entry.path, &env.home),
                        crate::jobs::in_the_way(entry.why)
                    );
                }
                for entry in failed {
                    println!(
                        "  couldn't receive {}: {}",
                        sietch_rules::tilde(&entry.path, &env.home),
                        entry.error
                    );
                }
            }
            InboxItem::DeviceStale { device, seen_at } => println!(
                "{device}: not heard from {}",
                seen_at.map_or_else(
                    || "yet".to_owned(),
                    |t| format!("since {}", relative(t, inbox.now))
                )
            ),
        }
    }
    Ok(())
}

#[derive(Debug, Subcommand)]
pub enum PlansCommand {
    /// Add a plan that backs up folders to a destination on a schedule.
    Add(PlanAddArgs),
}

#[derive(Debug, Args)]
pub struct PlanAddArgs {
    /// The plan's name, such as `documents`.
    pub plan: PlanId,
    /// Where its backups go.
    #[arg(long = "dest")]
    pub destination: DestinationId,
    /// When it runs: `hourly`, `daily 03:00`, `every 6h`, `manual`, ...
    #[arg(long, default_value = "daily")]
    pub schedule: String,
    /// A folder to back up, such as `~/Documents`; repeat for more. Each
    /// becomes a rule including it in the plan.
    #[arg(long = "folder", value_name = "FOLDER")]
    pub folders: Vec<String>,
}

impl PlansCommand {
    pub fn request(&self) -> Request {
        match self {
            Self::Add(args) => Request::PlanAdd {
                plan: args.plan.clone(),
                destination: args.destination.clone(),
                schedule: args.schedule.clone(),
                folders: args.folders.clone(),
            },
        }
    }
}

pub fn plans(env: &Env, command: &PlansCommand) -> Result<(), Exn<CliError>> {
    let response = answer(env, command.request())?;
    let Response::ConfigChanged { file } = response else {
        return Err(unexpected(&response));
    };
    let PlansCommand::Add(args) = command;
    println!("Added plan `{}` to {file}.", args.plan);
    Ok(())
}
