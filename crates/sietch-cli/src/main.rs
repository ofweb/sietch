//! The `sietch` CLI and daemon entry point.

mod back_cmd;
mod catalog_cmd;
mod cleanup_cmd;
mod client;
mod config_cmd;
mod daemon_cmd;
mod dest_cmd;
mod devices_cmd;
mod doctor_cmd;
mod explain_cmd;
mod files;
mod jobs;
mod plugin_cmd;
mod preview_cmd;
mod queue_cmd;
mod receive_cmd;
mod rules_cmd;
mod run_cmd;
mod secrets_cmd;
mod snapshots_cmd;
mod status_cmd;
mod table;
mod ui_cmd;

use std::path::PathBuf;

use sietch_daemon::Paths;
use std::process::ExitCode;

use clap::{Parser, Subcommand};
use er::*;
use sietch_rules::EvalContext;
use sietch_types::UnixTime;

use crate::files::ConfigFiles;

/// Backup manager built on restic and rclone.
#[derive(Debug, Parser)]
#[command(name = "sietch", version, about, long_about = None)]
struct Cli {
    /// Config folder holding sietch.toml and conf.d/ [default:
    /// $XDG_CONFIG_HOME/sietch or ~/.config/sietch]
    #[arg(long, global = true, env = "SIETCH_CONFIG_DIR", value_name = "DIR")]
    config: Option<PathBuf>,

    #[command(subcommand)]
    command: Option<Command>,
}

#[derive(Debug, Subcommand)]
enum Command {
    /// Remove the snapshots a plan's retention doesn't keep, and the data
    /// only they used.
    Cleanup(cleanup_cmd::CleanupArgs),
    /// Run the daemon, or install it as a service.
    Daemon(daemon_cmd::DaemonArgs),
    /// List, add and remove destinations, and create their repositories.
    #[command(subcommand)]
    Dest(dest_cmd::DestCommand),
    /// Show every rule that matches a path, the one that decides, and the
    /// plans it goes to.
    Explain(explain_cmd::ExplainArgs),
    /// Browse live files and see which plans cover them.
    Files(ui_cmd::FilesArgs),
    /// Enroll a removable source or destination by its filesystem UUID.
    Drive(ui_cmd::DriveArgs),
    /// Compare a local file with its saved bytes.
    VerifyFile(ui_cmd::VerifyArgs),
    /// Show local changes waiting for backup.
    Changes(ui_cmd::ChangesArgs),
    /// Preview a path rule. Pass --apply to save it and queue the plan.
    Protect(ui_cmd::ProtectArgs),
    /// Apply the rules to your files and show the result as a tree.
    Preview(preview_cmd::PreviewArgs),
    /// List and change rules.
    Rules(rules_cmd::RulesArgs),
    /// Back up what a plan's rules select, now.
    Run(run_cmd::RunArgs),
    /// List snapshots: when each backup was made, of what, and where.
    Snapshots(snapshots_cmd::SnapshotsArgs),
    /// Get files back from a snapshot, into a new folder or in place.
    Restore(snapshots_cmd::RestoreArgs),
    /// Each plan: its last run, its next run, and what it waits for.
    Status(status_cmd::StatusArgs),
    /// Read every device's catalog from the destinations, and write this
    /// device's.
    Sync(catalog_cmd::SyncArgs),
    /// List a folder as the latest backups have it, or as one run did,
    /// from the catalog.
    Ls(catalog_cmd::LsArgs),
    /// A device's runs, newest first, from the catalog.
    Runs(back_cmd::RunsArgs),
    /// What changed in a folder between two runs, from the catalog.
    Compare(back_cmd::CompareArgs),
    /// Write a file as it was, or a folder as a zip or tar, from a
    /// snapshot.
    Dump(back_cmd::DumpArgs),
    /// Every backed-up version of a file or folder, from the catalog.
    History(catalog_cmd::HistoryArgs),
    /// What runs, what waits, and in which order; change it.
    Queue(queue_cmd::QueueArgs),
    /// Invite another computer to the setup: writes an invite file to take
    /// to it.
    Invite(devices_cmd::InviteArgs),
    /// Join the setup an invite is for.
    Join(devices_cmd::JoinArgs),
    /// The devices in the setup; take one out.
    Devices(devices_cmd::DevicesArgs),
    /// Show or replace a device's config files.
    #[command(subcommand)]
    Config(config_cmd::ConfigCommand),
    /// Open the web UI in a browser, signed in.
    #[command(alias = "open")]
    Ui(ui_cmd::UiArgs),
    /// Check system health and print redacted diagnostics.
    Doctor(doctor_cmd::DoctorArgs),
    /// Manage shipped and third-party WASM plugins and capability grants.
    #[command(subcommand)]
    Plugin(plugin_cmd::PluginCommand),
    /// Manage the OS credential store, password managers, and test secret
    /// references.
    #[command(subcommand)]
    Secrets(secrets_cmd::SecretsCommand),
    /// What needs looking at, on every device: failing and overdue plans,
    /// devices not heard from.
    Inbox(ui_cmd::InboxArgs),
    /// Add plans.
    #[command(subcommand)]
    Plans(ui_cmd::PlansCommand),
    /// Keep copies of another device's files here, up to date with its
    /// backups; list and stop receives.
    Receive(receive_cmd::ReceiveArgs),
    /// Copy a file or folder of another device's here, once, from its
    /// latest backup.
    Copy(receive_cmd::CopyArgs),
    /// Does one job for the daemon; not for people.
    #[command(hide = true)]
    Worker,
}

#[cfg(test)]
impl Command {
    /// The request this command sends the daemon, if it talks to it: the
    /// same `request()` each command's `run` sends. `preview` and `explain`
    /// work it out here, without a daemon, and give the daemon's request
    /// for the same answer.
    fn request(&self, home: &str) -> ErResult<Option<sietch_proto::Request>, CliError> {
        Ok(Some(match self {
            Self::Run(args) => args.request(),
            Self::Cleanup(args) => args.request(),
            Self::Restore(args) => args.request(home)?,
            Self::Status(args) => args.request(),
            Self::Queue(args) => args.request(),
            Self::Dest(command) => return Ok(command.request()),
            Self::Snapshots(args) => args.request(),
            Self::Sync(args) => args.request(),
            Self::Ls(args) => args.request(home)?,
            Self::Runs(args) => args.request(),
            Self::Compare(args) => args.request(home)?,
            Self::Dump(args) => args.request(home)?,
            Self::History(args) => args.request(home)?,
            Self::Invite(args) => args.request(),
            Self::Join(args) => args.request()?,
            Self::Devices(args) => args.request(),
            Self::Config(command) => command.request()?,
            Self::Ui(args) => args.request(),
            Self::Doctor(args) => args.request(),
            Self::Plugin(command) => command.request(),
            Self::Secrets(command) => command.request(),
            Self::Inbox(args) => args.request(),
            Self::Plans(command) => command.request(),
            Self::Receive(args) => args.request(home)?,
            Self::Copy(args) => args.test_request(home)?,
            Self::Protect(args) => args.request(home)?,
            Self::Changes(args) => args.request(),
            Self::VerifyFile(args) => args.request(home)?,
            Self::Drive(args) => args.request(),
            Self::Files(args) => args.request(home)?,
            Self::Explain(args) => args.request(home)?,
            Self::Preview(args) => args.request(home)?,
            Self::Daemon(_) | Self::Rules(_) | Self::Worker => return Ok(None),
        }))
    }
}

/// An error for people: a message, with what caused it below it in the
/// tree.
///
/// A plain message rather than typed fields because the CLI only shows it;
/// nothing branches on it. Display is the bare message so `error:` lines
/// read as sentences, not as Rust values.
#[derive(Er)]
#[er(fmt_display = "{0}")]
pub struct CliError(pub String);

/// What commands need from the environment.
pub struct Env {
    paths: Paths,
    home: String,
    now: UnixTime,
}

impl Env {
    pub fn read_config(&self) -> ErResult<ConfigFiles, CliError> {
        ConfigFiles::read(&self.paths.config_dir, self.home.clone())
    }

    /// The clock, read once so every path in a command sees the same time.
    pub const fn eval_context(&self) -> EvalContext {
        EvalContext { now: self.now }
    }
}

/// `1 file`, `2 files`.
pub fn count(n: u64, noun: &str) -> String {
    if n == 1 {
        format!("1 {noun}")
    } else {
        format!("{n} {noun}s")
    }
}

pub fn print_json<T: serde::Serialize>(value: &T) -> ErResult<(), CliError> {
    let text = serde_json::to_string_pretty(value).er(|| CliError::new("can't write JSON"))?;
    println!("{text}");
    Ok(())
}

fn run(cli: Cli) -> ErResult<ExitCode, CliError> {
    let Some(command) = cli.command else {
        use clap::CommandFactory;
        Cli::command()
            .print_help()
            .er(|| CliError::new("can't print the help"))?;
        println!();
        return Ok(ExitCode::SUCCESS);
    };
    if let Command::Worker = command {
        return Ok(sietch_daemon::worker_main());
    }
    let paths = Paths::from_env(cli.config.as_deref()).map_err(client::failure)?;
    let env = Env {
        home: paths.home.clone(),
        paths,
        now: UnixTime::from_secs(
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .map_or(0, |d| d.as_secs() as i64),
        ),
    };
    match command {
        Command::Cleanup(args) => cleanup_cmd::run(&env, &args),
        Command::Daemon(args) => daemon_cmd::run(&env, &args).map(|()| ExitCode::SUCCESS),
        Command::Dest(dest_cmd::DestCommand::Check(args)) => {
            jobs::queue(&env, args.request(), args.json)
        }
        Command::Dest(command) => dest_cmd::run(&env, &command).map(|()| ExitCode::SUCCESS),
        Command::Protect(args) => ui_cmd::protect(&env, &args).map(|()| ExitCode::SUCCESS),
        Command::Changes(args) => ui_cmd::list_files(&env, args.request(), args.json, args.offset)
            .map(|()| ExitCode::SUCCESS),
        Command::VerifyFile(args) => ui_cmd::verify(&env, &args),
        Command::Drive(args) => ui_cmd::drive(&env, &args).map(|()| ExitCode::SUCCESS),
        Command::Files(args) => ui_cmd::files(&env, &args).map(|()| ExitCode::SUCCESS),
        Command::Explain(args) => explain_cmd::run(&env, &args).map(|()| ExitCode::SUCCESS),
        Command::Preview(args) => preview_cmd::run(&env, &args).map(|()| ExitCode::SUCCESS),
        Command::Rules(command) => rules_cmd::run(&env, command),
        Command::Run(args) => run_cmd::run(&env, &args),
        Command::Snapshots(args) => {
            snapshots_cmd::snapshots(&env, &args).map(|()| ExitCode::SUCCESS)
        }
        Command::Restore(args) => snapshots_cmd::restore(&env, &args),
        Command::Status(args) => status_cmd::run(&env, &args).map(|()| ExitCode::SUCCESS),
        Command::Sync(args) => catalog_cmd::sync(&env, &args),
        Command::Ls(args) => catalog_cmd::ls(&env, &args).map(|()| ExitCode::SUCCESS),
        Command::Runs(args) => back_cmd::runs(&env, &args).map(|()| ExitCode::SUCCESS),
        Command::Compare(args) => back_cmd::compare(&env, &args).map(|()| ExitCode::SUCCESS),
        Command::Dump(args) => back_cmd::dump(&env, &args).map(|()| ExitCode::SUCCESS),
        Command::History(args) => catalog_cmd::history(&env, &args).map(|()| ExitCode::SUCCESS),
        Command::Queue(args) => queue_cmd::run(&env, &args),
        Command::Invite(args) => devices_cmd::invite(&env, &args).map(|()| ExitCode::SUCCESS),
        Command::Join(args) => devices_cmd::join(&env, &args).map(|()| ExitCode::SUCCESS),
        Command::Devices(args) => devices_cmd::devices(&env, &args).map(|()| ExitCode::SUCCESS),
        Command::Config(command) => config_cmd::run(&env, &command).map(|()| ExitCode::SUCCESS),
        Command::Ui(args) => ui_cmd::ui(&env, &args).map(|()| ExitCode::SUCCESS),
        Command::Doctor(args) => doctor_cmd::run(&env, &args).map(|()| ExitCode::SUCCESS),
        Command::Plugin(command) => plugin_cmd::run(&env, &command).map(|()| ExitCode::SUCCESS),
        Command::Secrets(command) => secrets_cmd::run(&env, &command).map(|()| ExitCode::SUCCESS),
        Command::Inbox(args) => ui_cmd::inbox(&env, &args).map(|()| ExitCode::SUCCESS),
        Command::Plans(command) => ui_cmd::plans(&env, &command).map(|()| ExitCode::SUCCESS),
        Command::Receive(args) => receive_cmd::run(&env, &args),
        Command::Copy(args) => receive_cmd::copy(&env, &args),
        Command::Worker => unreachable!("handled above"),
    }
}

/// Prints a problem that doesn't stop the command, and what caused it.
pub fn warn(err: &ErTree<CliError>) {
    eprintln!("warning: {}", err.top);
    causes(err);
}

/// Prints an error and what caused it, outermost first.
fn report(err: &ErTree<CliError>) {
    eprintln!("error: {}", err.top);
    causes(err);
}

/// Every error below the top one, in report order. Source locations are left
/// out: they help whoever debugs sietch, not whoever runs it.
fn causes(err: &ErTree<CliError>) {
    for item in err.er_walk_tree() {
        if let ErWalkItem::Error(entry) = item
            && entry.kind != ErEntryKind::Root
        {
            eprintln!("  caused by: {}", entry.error);
        }
    }
}

fn main() -> ExitCode {
    let cli = Cli::parse();
    match run(cli) {
        Ok(code) => code,
        Err(err) => {
            report(&err);
            ExitCode::FAILURE
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use clap::CommandFactory;

    /// Every request the daemon answers can be made from the CLI.
    #[test]
    fn every_request_has_a_command() {
        let commands = [
            "status",
            "queue",
            "queue ls",
            "run docs --wait --priority urgent",
            "cleanup docs --dry-run",
            "restore latest /home/u/a --to /tmp/x --plan docs",
            "restore latest /home/u/a --in-place --yes --device desk",
            "queue wait 3",
            "queue move 3 next",
            "queue prio 3 background",
            "queue cancel 3",
            "queue retry 3",
            "queue pause",
            "queue resume",
            "dest ls",
            "dest init usb --new-chunker-params",
            "dest add usb --path /mnt/usb --password env://PW",
            "dest add drive --plugin gdrive --client-id id --client-secret env://S --token env://T",
            "dest guide gdrive",
            "dest set drive --token env://T",
            "dest sign-in drive --no-browser",
            "dest rm usb",
            "dest password usb --device desk",
            "snapshots --plan docs --device desk",
            "sync",
            "ls ~/docs --plan docs --device desk",
            "ls ~/docs --run 3",
            "runs --plan docs --device desk",
            "runs release 3",
            "dest check usb --read-data --wait",
            "compare ~/docs --from 1 --to 3 --device desk",
            "dump latest ~/docs -o docs.zip --format zip --device desk --dest nas",
            "history /home/u/docs/a.txt",
            "invite desk --out -",
            "join Cargo.toml --path nas=/mnt/nas --password nas=env://PW",
            "join Cargo.toml --inspect",
            "devices",
            "devices rm desk",
            "config show --device desk",
            "config set sietch.toml --text x -m why",
            "config history",
            "config revert 3",
            "protect ~/docs/a.txt --plan docs",
            "changes",
            "verify-file ~/docs/a.txt --plan docs",
            "drive /mnt/card --plan docs",
            "files ~/docs",
            "preview ~/docs --plan docs",
            "explain ~/docs/a.txt",
            "plans add docs --dest usb --schedule hourly --folder ~/Documents",
            "inbox",
            "receive ls",
            "receive add desk:/home/anna/Pictures ~/Pictures --name photos --match name:*.jpg",
            "receive rm photos --keep",
            "receive run photos --wait",
            "copy desk:/home/anna/a.pdf ~/Downloads --wait",
            "ui --no-browser",
            "doctor",
            "secrets ls",
            "secrets setup 1password --vault sietch",
            "secrets default keychain",
            "secrets store my-secret --stdin",
            "secrets health 1password",
            "secrets test env://PW",
            "secrets rm 1password",
            "secrets generate repo-pw",
            "secrets recovery",
            "plugin ls",
            "plugin install git+https://example.com/sietch-s3#v0.1.0",
            "plugin dev ./my-plugin",
            "plugin enable b2 --approve",
            "plugin disable b2",
            "plugin update custom-s3",
            "plugin rm custom-s3",
            "plugin guide b2",
            "plugin test b2",
        ];
        let mut covered = std::collections::BTreeSet::new();
        for line in commands {
            let cli = Cli::try_parse_from(std::iter::once("sietch").chain(line.split(' ')))
                .unwrap_or_else(|err| panic!("{line}: {err}"));
            let request = cli
                .command
                .unwrap()
                .request("/home/u")
                .er_unwrap()
                .unwrap_or_else(|| panic!("`{line}` sends no request"));
            covered.insert(request.name());
        }
        let all: std::collections::BTreeSet<_> =
            sietch_proto::Request::NAMES.iter().copied().collect();
        assert_eq!(covered, all, "requests without a CLI command");
    }

    #[test]
    fn commands_build_the_requests_they_mean() {
        use sietch_proto::Request;
        let request = |line: &str| {
            Cli::try_parse_from(std::iter::once("sietch").chain(line.split(' ')))
                .unwrap()
                .command
                .unwrap()
                .request("/home/u")
                .er_unwrap()
                .unwrap()
        };
        assert_eq!(
            request("queue move 3 next"),
            Request::Move {
                job: sietch_types::JobId::new(3),
                to: sietch_sched::Move::Next
            }
        );
        let Request::Enqueue { job, wait, .. } =
            request("restore latest ~/a --to /tmp/x --plan docs --wait")
        else {
            panic!();
        };
        assert!(wait);
        let sietch_sched::JobKind::Restore { paths, to, .. } = job else {
            panic!();
        };
        assert_eq!(paths, ["/home/u/a"]);
        assert_eq!(to, "/tmp/x");
        let Request::Enqueue {
            job: sietch_sched::JobKind::Restore { to, overwrite, .. },
            ..
        } = request("restore abc ~/a --in-place --yes")
        else {
            panic!();
        };
        assert_eq!((to.as_str(), overwrite), ("/", true));
        let parse =
            |line: &str| Cli::try_parse_from(std::iter::once("sietch").chain(line.split(' ')));
        assert!(
            parse("restore abc --in-place --yes").is_err(),
            "in place, the paths are named"
        );
        assert!(parse("restore abc ~/a --in-place --to /tmp/x").is_err());
        assert_eq!(
            request("ls ~/docs --device desk"),
            Request::Ls {
                path: Some("/home/u/docs".to_owned()),
                plan: None,
                device: Some(sietch_types::DeviceId::new("desk").unwrap()),
                run: None,
            }
        );
        assert_eq!(
            request("ls"),
            Request::Ls {
                path: None,
                plan: None,
                device: None,
                run: None,
            }
        );
    }

    #[test]
    fn cli_definition_is_valid() {
        Cli::command().debug_assert();
    }

    #[test]
    fn help_and_version_parse() {
        let help = Cli::try_parse_from(["sietch", "--help"]);
        assert_eq!(
            help.unwrap_err().kind(),
            clap::error::ErrorKind::DisplayHelp
        );

        let version = Cli::try_parse_from(["sietch", "--version"]);
        assert_eq!(
            version.unwrap_err().kind(),
            clap::error::ErrorKind::DisplayVersion
        );
    }
}
