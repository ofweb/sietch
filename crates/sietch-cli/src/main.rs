//! The `sietch` CLI and daemon entry point.

mod files;
mod rules_cmd;
mod table;

use std::path::PathBuf;
use std::process::ExitCode;

use clap::{Parser, Subcommand};
use exn::{Exn, Frame};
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
    /// List and change rules.
    #[command(subcommand)]
    Rules(rules_cmd::RulesCommand),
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
}

impl Env {
    pub fn read_config(&self) -> Result<ConfigFiles, Exn<CliError>> {
        ConfigFiles::read(&self.config_dir, self.home.clone())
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
    };
    match command {
        Command::Rules(command) => rules_cmd::run(&env, command).map(|()| ExitCode::SUCCESS),
    }
}

/// Prints an error and what caused it, outermost first.
fn report(err: &Exn<CliError>) {
    eprintln!("error: {err}");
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
