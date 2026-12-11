//! `sietch ui`, `sietch inbox` and `sietch plans add`: the web UI's way in,
//! what needs looking at, and a first plan.

use std::io::{self, IsTerminal, Write};
use std::time::{Duration, Instant};

use clap::{Args, Subcommand};
use er::*;
use sietch_daemon::{Client, ClientError, PathSetup};
use sietch_proto::{InboxItem, Request, Response};
use sietch_types::{DestinationId, PlanId};

use crate::client::{answer, failure, unexpected};
use crate::daemon_cmd::{install_units_and_desktop, run_systemctl, write_install_files};
use crate::status_cmd::relative;
use crate::{CliError, Env, print_json};

#[derive(Debug, Args)]
pub struct UiArgs {
    /// Print the sign-in link instead of opening a browser.
    #[arg(long)]
    pub no_browser: bool,
    /// Skip confirmation prompts when installing, updating, or starting the
    /// systemd user service.
    #[arg(short = 'y', long)]
    pub yes: bool,
}

impl UiArgs {
    pub const fn request(&self) -> Request {
        Request::UiLink
    }
}

/// Opens the web UI, signed in. The link works once, for a few minutes.
pub fn ui(env: &Env, args: &UiArgs) -> ErResult<(), CliError> {
    let url = match request_ui_link(env, args.request()) {
        Ok(url) => url,
        Err(LinkError::NotRunning(socket_display)) => {
            if env.paths.setup == PathSetup::Custom {
                return Err(er_new!(CliError::new(format!(
                    "no daemon answers at {socket_display}"
                ))));
            }
            let interactive = io::stdin().is_terminal();
            match bootstrap_and_link(env, args, interactive) {
                Ok(url) => url,
                Err(err) => {
                    if !interactive {
                        sietch_os::notify(
                            "Sietch couldn't start",
                            "The backup daemon failed to start. Run `sietch doctor` or `sietch daemon logs` for details.",
                        );
                    }
                    return Err(err);
                }
            }
        }
        Err(LinkError::Other(err)) => return Err(err),
    };
    if args.no_browser || !sietch_os::has_graphical_session() {
        println!("{url}");
        return Ok(());
    }
    if let Err(err) = sietch_os::open_in_browser(&url) {
        eprintln!("can't open a browser ({err}); open this link, once:");
    }
    println!("{url}");
    Ok(())
}

enum LinkError {
    NotRunning(String),
    Other(ErTree<CliError>),
}

fn request_ui_link(env: &Env, request: Request) -> Result<String, LinkError> {
    match Client::new(&env.paths.socket).request(request, |_| {}) {
        Ok(Response::UiLink { url }) => Ok(url),
        Ok(other) => Err(LinkError::Other(unexpected(&other))),
        Err(ClientError::NotRunning { socket }) => Err(LinkError::NotRunning(
            crate::files::display(&socket, &env.home),
        )),
        Err(ClientError::Failed(failed)) => Err(LinkError::Other(failure(failed))),
        Err(err) => Err(LinkError::Other(er_new!(CliError::new(err.to_string())))),
    }
}

fn bootstrap_and_link(env: &Env, args: &UiArgs, interactive: bool) -> ErResult<String, CliError> {
    let exe = std::env::current_exe().er(|| CliError::new("can't find the sietch binary"))?;
    let probe = sietch_os::probe_systemd(&env.home, &exe);

    if !probe.available {
        let detail = probe
            .error
            .as_deref()
            .unwrap_or("systemd user services are not available on this system");
        return Err(er_new!(CliError::new(format!(
            "systemd user service is unavailable ({detail}).\nRun the daemon directly instead:\n  sietch daemon run"
        ))));
    }

    if !probe.service_installed || !probe.socket_installed {
        let unit_dir = crate::files::display(&sietch_os::systemd_user_dir(&env.home), &env.home);
        let app_dir = crate::files::display(&sietch_os::applications_dir(&env.home), &env.home);
        if !args.yes && !interactive {
            return Err(er_new!(CliError::new(
                "sietch's systemd user service is not installed yet.\nRun:\n  sietch daemon install\nor:\n  sietch ui --yes"
            )));
        }
        if !args.yes {
            println!("The sietch daemon isn't installed yet. Installing will:");
            println!("  1. Write sietch.socket and sietch.service in {unit_dir}");
            println!("  2. Write sietch.desktop and icon in {app_dir}");
            println!("  3. Run `systemctl --user daemon-reload`");
            println!("  4. Run `systemctl --user enable --now sietch.socket sietch.service`");
            if !confirm("Install and start sietch now?", true)? {
                return Err(er_new!(CliError::new(
                    "cancelled. Run `sietch daemon install` when ready."
                )));
            }
        }
        install_units_and_desktop(env, true)?;
    } else if probe.service_state == sietch_os::UnitState::Failed {
        eprintln!("sietch.service is in `failed` state (leaving existing unit files untouched).");
        if let Ok(status) = sietch_os::run_command(
            "systemctl",
            &["--user", "status", "--no-pager", "sietch.service"],
        ) {
            if !status.stdout.is_empty() {
                eprint!("{}", status.stdout);
            }
            if !status.stderr.is_empty() {
                eprint!("{}", status.stderr);
            }
        }
        if let Ok(logs) = sietch_os::daemon_journal_tail(20)
            && !logs.stdout.trim().is_empty()
        {
            eprintln!("\nRecent daemon logs:");
            eprint!("{}", logs.stdout);
        }
        if !args.yes && !interactive {
            return Err(er_new!(CliError::new(
                "sietch.service failed. Inspect with `sietch daemon logs` or `sietch doctor`, or retry with `sietch daemon restart`."
            )));
        }
        if !args.yes && !confirm("Restart sietch.service now?", false)? {
            return Err(er_new!(CliError::new(
                "exited without restarting. Run `sietch doctor` or `sietch daemon logs` to inspect."
            )));
        }
        run_systemctl(&["--user", "restart", "sietch.service"])?;
    } else if probe.exec_start_matches == Some(false) {
        let configured = probe.unit_exec_start.as_deref().unwrap_or("unknown");
        eprintln!(
            "sietch.service ExecStart points to `{configured}`, but this binary is `{}`.",
            exe.display()
        );
        if !args.yes && !interactive {
            return Err(er_new!(CliError::new(
                "sietch.service points to a different binary.\nRun:\n  sietch daemon install\n  sietch daemon restart"
            )));
        }
        if !args.yes
            && !confirm(
                "Update the unit to this binary, reload systemd, and restart sietch?",
                true,
            )?
        {
            return Err(er_new!(CliError::new(
                "cancelled. Run `sietch daemon install` to update the unit."
            )));
        }
        write_install_files(env)?;
        run_systemctl(&["--user", "daemon-reload"])?;
        run_systemctl(&["--user", "restart", "sietch.service"])?;
    } else {
        if !args.yes && !interactive {
            return Err(er_new!(CliError::new(format!(
                "sietch.service is `{}` and not answering.\nRun:\n  sietch daemon start",
                probe.service_state
            ))));
        }
        if !args.yes && !confirm("Start sietch.socket and sietch.service now?", true)? {
            return Err(er_new!(CliError::new(
                "cancelled. Run `sietch daemon start` when ready."
            )));
        }
        run_systemctl(&["--user", "start", "sietch.socket", "sietch.service"])?;
    }

    wait_for_ui_link(env, args.request(), Duration::from_secs(5))
}

fn wait_for_ui_link(env: &Env, request: Request, timeout: Duration) -> ErResult<String, CliError> {
    let deadline = Instant::now() + timeout;
    loop {
        match request_ui_link(env, request.clone()) {
            Ok(url) => return Ok(url),
            Err(LinkError::Other(err)) => return Err(err),
            Err(LinkError::NotRunning(_)) if Instant::now() < deadline => {
                std::thread::sleep(Duration::from_millis(100));
            }
            Err(LinkError::NotRunning(socket)) => {
                return Err(er_new!(CliError::new(format!(
                    "started sietch, but no daemon answered at {socket} within {}s; run `sietch doctor` or `sietch daemon logs`",
                    timeout.as_secs()
                ))));
            }
        }
    }
}

fn confirm(prompt: &str, default_yes: bool) -> ErResult<bool, CliError> {
    let suffix = if default_yes { "[Y/n]" } else { "[y/N]" };
    print!("{prompt} {suffix} ");
    io::stdout()
        .flush()
        .er(|| CliError::new("can't write prompt"))?;
    let mut line = String::new();
    io::stdin()
        .read_line(&mut line)
        .er(|| CliError::new("can't read response"))?;
    let trimmed = line.trim().to_ascii_lowercase();
    if trimmed.is_empty() {
        Ok(default_yes)
    } else {
        Ok(matches!(trimmed.as_str(), "y" | "yes"))
    }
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

pub fn inbox(env: &Env, args: &InboxArgs) -> ErResult<(), CliError> {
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

pub fn plans(env: &Env, command: &PlansCommand) -> ErResult<(), CliError> {
    let response = answer(env, command.request())?;
    let Response::ConfigChanged { file } = response else {
        return Err(unexpected(&response));
    };
    let PlansCommand::Add(args) = command;
    println!("Added plan `{}` to {file}.", args.plan);
    Ok(())
}
