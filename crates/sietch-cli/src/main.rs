//! The `sietch` CLI and daemon entry point.

mod cleanup_cmd;
mod dest_cmd;
mod explain_cmd;
mod files;
mod preview_cmd;
mod rules_cmd;
mod run_cmd;
mod snapshots_cmd;
mod table;

use std::path::PathBuf;
use std::process::ExitCode;

use clap::{Parser, Subcommand};
use exn::{Exn, Frame};
use sietch_rules::EvalContext;
use sietch_types::UnixTime;
use thiserror::Error;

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
    /// List destinations and create their repositories.
    #[command(subcommand)]
    Dest(dest_cmd::DestCommand),
    /// Show every rule that matches a path, the one that decides, and the
    /// plans it goes to.
    Explain(explain_cmd::ExplainArgs),
    /// Apply the rules to your files and show the result as a tree.
    Preview(preview_cmd::PreviewArgs),
    /// List and change rules.
    #[command(subcommand)]
    Rules(rules_cmd::RulesCommand),
    /// Back up what a plan's rules select, now.
    Run(run_cmd::RunArgs),
    /// List snapshots: when each backup was made, of what, and where.
    Snapshots(snapshots_cmd::SnapshotsArgs),
    /// Get files back from a snapshot, into a new folder.
    Restore(snapshots_cmd::RestoreArgs),
}

/// An error for people: a message, with causes attached by `exn`.
#[derive(Debug, Error)]
#[error("{0}")]
pub struct CliError(String);

impl CliError {
    pub fn new(message: impl Into<String>) -> Self {
        Self(message.into())
    }
}

/// What commands need from the environment.
pub struct Env {
    config_dir: PathBuf,
    home: String,
    now: UnixTime,
}

impl Env {
    pub fn read_config(&self) -> Result<ConfigFiles, Exn<CliError>> {
        ConfigFiles::read(&self.config_dir, self.home.clone())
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

pub fn print_json<T: serde::Serialize>(value: &T) -> Result<(), Exn<CliError>> {
    let text = serde_json::to_string_pretty(value)
        .map_err(|err| Exn::new(CliError::new(format!("can't write JSON: {err}"))))?;
    println!("{text}");
    Ok(())
}

fn run(cli: Cli) -> Result<ExitCode, Exn<CliError>> {
    let Some(command) = cli.command else {
        use clap::CommandFactory;
        Cli::command()
            .print_help()
            .map_err(|err| Exn::new(CliError::new(err.to_string())))?;
        println!();
        return Ok(ExitCode::SUCCESS);
    };
    let home = files::home_dir()?;
    let env = Env {
        config_dir: files::config_dir(cli.config.as_deref(), &home),
        home,
        now: UnixTime::from_secs(
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .map_or(0, |d| d.as_secs() as i64),
        ),
    };
    match command {
        Command::Cleanup(args) => cleanup_cmd::run(&env, &args).map(|()| ExitCode::SUCCESS),
        Command::Dest(command) => dest_cmd::run(&env, command).map(|()| ExitCode::SUCCESS),
        Command::Explain(args) => explain_cmd::run(&env, &args).map(|()| ExitCode::SUCCESS),
        Command::Preview(args) => preview_cmd::run(&env, &args).map(|()| ExitCode::SUCCESS),
        Command::Rules(command) => rules_cmd::run(&env, command),
        Command::Run(args) => run_cmd::run(&env, &args),
        Command::Snapshots(args) => {
            snapshots_cmd::snapshots(&env, &args).map(|()| ExitCode::SUCCESS)
        }
        Command::Restore(args) => snapshots_cmd::restore(&env, &args).map(|()| ExitCode::SUCCESS),
    }
}

/// Prints a problem that doesn't stop the command, and what caused it.
pub fn warn(err: &Exn<CliError>) {
    eprintln!("warning: {err}");
    causes(err);
}

/// Prints an error and what caused it, outermost first.
fn report(err: &Exn<CliError>) {
    eprintln!("error: {err}");
    causes(err);
}

fn causes(err: &Exn<CliError>) {
    let mut frame: &Frame = err.frame();
    while let Some(cause) = frame.children().first() {
        eprintln!("  caused by: {}", cause.error());
        frame = cause;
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
