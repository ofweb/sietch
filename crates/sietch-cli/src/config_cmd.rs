//! `sietch config`: a device's config files, shown or replaced. Another
//! device's are as the edits that hold have them; replacing them takes the
//! setup's administrator.

use std::io::Read as _;
use std::path::PathBuf;

use clap::{Args, Subcommand};
use exn::{Exn, ResultExt};
use sietch_proto::{Request, Response};
use sietch_types::DeviceId;

use crate::client::{answer, unexpected};
use crate::{CliError, Env};

#[derive(Debug, Subcommand)]
pub enum ConfigCommand {
    /// Print a device's config files.
    Show(ShowArgs),
    /// Replace one of a device's config files, or add one, if the config
    /// still loads with it.
    Set(SetArgs),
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
    /// Another device's; this one's if not given.
    #[arg(long)]
    pub device: Option<DeviceId>,
    /// Read the new text from this file [default: standard input].
    #[arg(long, group = "from")]
    pub file: Option<PathBuf>,
    /// The new text itself.
    #[arg(long, group = "from")]
    pub text: Option<String>,
}

impl ConfigCommand {
    pub fn request(&self) -> Result<Request, Exn<CliError>> {
        Ok(match self {
            Self::Show(args) => Request::ConfigShow {
                device: args.device.clone(),
            },
            Self::Set(args) => {
                let text = match (&args.text, &args.file) {
                    (Some(text), _) => text.clone(),
                    (None, Some(file)) => std::fs::read_to_string(file)
                        .or_raise(|| CliError::new(format!("can't read {}", file.display())))?,
                    (None, None) => {
                        let mut text = String::new();
                        std::io::stdin()
                            .read_to_string(&mut text)
                            .or_raise(|| CliError::new("can't read standard input"))?;
                        text
                    }
                };
                Request::ConfigSet {
                    device: args.device.clone(),
                    path: args.path.clone(),
                    text,
                }
            }
        })
    }
}

pub fn run(env: &Env, command: &ConfigCommand) -> Result<(), Exn<CliError>> {
    let response = answer(env, command.request()?)?;
    match (command, response) {
        (ConfigCommand::Show(args), Response::Config(mut view)) => {
            if let Some(path) = &args.path {
                view.files.retain(|file| &file.path == path);
                if view.files.is_empty() {
                    exn::bail!(CliError::new(format!("`{}` has no {path}", view.device)));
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
                if let (Some(by), Some(at)) = (&file.edited_by, file.edited_at) {
                    println!(
                        "# edited by `{by}`, {}",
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
        (ConfigCommand::Set(_), Response::ConfigChanged { file }) => {
            println!("Saved {file}.");
            Ok(())
        }
        (_, other) => Err(unexpected(&other)),
    }
}
