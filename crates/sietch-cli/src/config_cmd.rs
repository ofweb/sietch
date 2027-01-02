//! `sietch config`: a device's config files, shown, or this device's
//! replaced. Another device's are as it last published them: its settings
//! are its own, changed on it.

use std::io::Read as _;
use std::path::PathBuf;

use clap::{Args, Subcommand};
use er::*;
use sietch_proto::{ConfigText, Request, Response};
use sietch_types::DeviceId;

use crate::client::{answer, unexpected};
use crate::table::Table;
use crate::{CliError, Env};

#[derive(Debug, Subcommand)]
pub enum ConfigCommand {
    /// Print a device's config files.
    Show(ShowArgs),
    /// Replace one of this device's config files, or add one, if the
    /// config still loads with it and no rule test starts failing.
    Set(SetArgs),
    /// The changes sietch made to this device's config, newest first.
    History(HistoryArgs),
    /// Put this device's config back as it was before a change (undo).
    Revert(RevertArgs),
}

#[derive(Debug, Args)]
pub struct HistoryArgs {
    /// Print JSON instead of a table.
    #[arg(long)]
    pub json: bool,
}

#[derive(Debug, Args)]
pub struct RevertArgs {
    /// Refuse if anything has changed since this edit.
    #[arg(long)]
    pub latest_only: bool,
    /// The change to undo, as `sietch config history` numbers it; changes
    /// after it are undone too.
    pub change: u64,
}

#[derive(Debug, Args)]
pub struct ShowArgs {
    /// Only this file: `sietch.toml` or `conf.d/<name>.toml`.
    pub path: Option<String>,
    /// Another device's; this one's if not given.
    #[arg(long)]
    pub device: Option<DeviceId>,
    /// Print JSON instead of text.
    #[arg(long)]
    pub json: bool,
}

#[derive(Debug, Args)]
#[command(group = clap::ArgGroup::new("from").required(false))]
pub struct SetArgs {
    /// `sietch.toml` or `conf.d/<name>.toml`.
    pub path: String,
    /// Read the new text from this file [default: standard input].
    #[arg(long, group = "from")]
    pub file: Option<PathBuf>,
    /// The new text itself.
    #[arg(long, group = "from")]
    pub text: Option<String>,
    /// What the change does, for the history [default: "Changed <file>"].
    #[arg(long, short = 'm')]
    pub message: Option<String>,
}

impl ConfigCommand {
    pub fn request(&self) -> ErResult<Request, CliError> {
        Ok(match self {
            Self::Show(args) => Request::ConfigShow {
                device: args.device.clone(),
            },
            Self::Set(args) => {
                let text = match (&args.text, &args.file) {
                    (Some(text), _) => text.clone(),
                    (None, Some(file)) => std::fs::read_to_string(file)
                        .er(|| CliError::new(format!("can't read {}", file.display())))?,
                    (None, None) => {
                        let mut text = String::new();
                        std::io::stdin()
                            .read_to_string(&mut text)
                            .er(|| CliError::new("can't read standard input"))?;
                        text
                    }
                };
                Request::ConfigSet {
                    files: vec![ConfigText {
                        path: args.path.clone(),
                        text,
                    }],
                    summary: args.message.clone(),
                }
            }
            Self::History(_) => Request::ConfigHistory,
            Self::Revert(args) => Request::ConfigRevert {
                change: args.change,
                latest_only: Some(args.latest_only),
            },
        })
    }
}

pub fn run(env: &Env, command: &ConfigCommand) -> ErResult<(), CliError> {
    let response = answer(env, command.request()?)?;
    match (command, response) {
        (ConfigCommand::Show(args), Response::Config(mut view)) => {
            if let Some(path) = &args.path {
                view.files.retain(|file| &file.path == path);
                if view.files.is_empty() {
                    er_bail!(CliError::new(format!("`{}` has no {path}", view.device)));
                }
            }
            if args.json {
                return crate::print_json(&view);
            }
            let several = view.files.len() > 1;
            for file in &view.files {
                if several {
                    println!("# ==> {} <==", file.path);
                }
                if let Some(at) = file.edited_at {
                    println!(
                        "# as `{}` published it, {}",
                        view.device,
                        crate::snapshots_cmd::local_time(at)
                    );
                }
                print!("{}", file.text);
                if !file.text.ends_with('\n') {
                    println!();
                }
            }
            Ok(())
        }
        (ConfigCommand::Set(_), Response::ConfigSaved(change)) => {
            println!(
                "Saved {} as change #{}.",
                change.files.join(", "),
                change.id
            );
            Ok(())
        }
        (ConfigCommand::Revert(_), Response::ConfigSaved(change)) => {
            println!("{} (change #{}).", change.summary, change.id);
            Ok(())
        }
        (ConfigCommand::History(args), Response::ConfigHistory { changes }) => {
            if args.json {
                return crate::print_json(&changes);
            }
            if changes.is_empty() {
                println!("No changes yet: sietch keeps the changes it makes to the config.");
                return Ok(());
            }
            let mut table = Table::new(["#", "WHEN", "CHANGE", "FILES"]);
            for change in &changes {
                table.row([
                    change.id.to_string(),
                    crate::snapshots_cmd::local_time(change.at),
                    change.summary.clone(),
                    change.files.join(", "),
                ]);
            }
            print!("{}", table.render());
            println!(
                "\n`sietch config revert <#>` puts the config back as it was before a change."
            );
            Ok(())
        }
        (_, other) => Err(unexpected(&other)),
    }
}
