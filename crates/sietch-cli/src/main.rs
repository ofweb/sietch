//! The `sietch` CLI and daemon entry point.

use std::process::ExitCode;

use clap::{Parser, Subcommand};
use exn::Exn;
use thiserror::Error;

/// Backup manager built on restic and rclone.
#[derive(Debug, Parser)]
#[command(name = "sietch", version, about, long_about = None)]
struct Cli {
    #[command(subcommand)]
    command: Option<Command>,
}

#[derive(Debug, Subcommand)]
enum Command {}

#[derive(Debug, Error)]
enum CliError {
    #[error("command failed: {0}")]
    Command(String),
}

fn run(cli: Cli) -> Result<(), Exn<CliError>> {
    match cli.command {
        None => {
            use clap::CommandFactory;
            Cli::command()
                .print_help()
                .map_err(|err| Exn::new(CliError::Command(err.to_string())))?;
            println!();
            Ok(())
        }
    }
}

fn main() -> ExitCode {
    let cli = Cli::parse();
    match run(cli) {
        Ok(()) => ExitCode::SUCCESS,
        Err(err) => {
            eprintln!("{err:?}");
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
