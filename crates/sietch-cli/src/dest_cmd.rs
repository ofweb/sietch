//! `sietch dest`: the places backups go.

use clap::{Args, Subcommand};
use exn::Exn;
use sietch_proto::{Request, Response};
use sietch_types::{DestinationId, DeviceId, SecretRef};

use crate::client::{answer, unexpected};
use crate::table::Table;
use crate::{CliError, Env};

#[derive(Debug, Subcommand)]
pub enum DestCommand {
    /// List destinations: their plugin, settings, and whether they're
    /// reachable and hold a repository.
    Ls(LsArgs),
    /// Create the repository in a destination.
    Init(InitArgs),
    /// Add a folder (a disk or a mounted share) as a destination.
    Add(AddArgs),
    /// Remove a destination from the config. Its repository stays.
    Rm(RmArgs),
    /// Print the password that opens a device's repository in a
    /// destination, and where it is, for plain restic.
    Password(PasswordArgs),
}

#[derive(Debug, Args)]
pub struct PasswordArgs {
    /// The destination, as named in the config.
    pub destination: DestinationId,
    /// Another device's repository, opened with the key it gave this
    /// device; this device's own if not given.
    #[arg(long)]
    pub device: Option<DeviceId>,
    /// Print JSON instead of text.
    #[arg(long)]
    pub json: bool,
}

#[derive(Debug, Args)]
pub struct LsArgs {
    /// Print JSON instead of text.
    #[arg(long)]
    pub json: bool,
}

#[derive(Debug, Args)]
pub struct InitArgs {
    /// The destination, as named in the config.
    pub destination: DestinationId,
    /// Use new chunker settings even though another destination couldn't
    /// be checked for its own. Only for when that one holds no repository.
    #[arg(long)]
    pub new_chunker_params: bool,
    /// Print JSON instead of text.
    #[arg(long)]
    pub json: bool,
}

#[derive(Debug, Args)]
pub struct AddArgs {
    /// A name for it, like `usb` or `nas`.
    pub destination: DestinationId,
    /// The folder backups go in: absolute, or starting with `~/`.
    #[arg(long)]
    pub path: String,
    /// Where this device's repository password is kept, like
    /// `op://vault/sietch-usb/password` or `env://USB_PASSWORD`
    /// [default: one derived from the device key; `sietch dest password`
    /// shows it]
    #[arg(long)]
    pub password: Option<SecretRef>,
    /// Print JSON instead of text.
    #[arg(long)]
    pub json: bool,
}

#[derive(Debug, Args)]
pub struct RmArgs {
    /// The destination, as named in the config.
    pub destination: DestinationId,
    /// Print JSON instead of text.
    #[arg(long)]
    pub json: bool,
}

impl DestCommand {
    pub fn request(&self) -> Request {
        match self {
            Self::Ls(_) => Request::DestList,
            Self::Init(args) => Request::DestInit {
                destination: args.destination.clone(),
                new_chunker_params: args.new_chunker_params,
            },
            Self::Add(args) => Request::DestAdd {
                destination: args.destination.clone(),
                path: args.path.clone(),
                password: args.password.clone(),
            },
            Self::Rm(args) => Request::DestRemove {
                destination: args.destination.clone(),
            },
            Self::Password(args) => Request::DestPassword {
                destination: args.destination.clone(),
                device: args.device.clone(),
            },
        }
    }

    fn json(&self) -> bool {
        match self {
            Self::Ls(args) => args.json,
            Self::Init(args) => args.json,
            Self::Add(args) => args.json,
            Self::Rm(args) => args.json,
            Self::Password(args) => args.json,
        }
    }
}

pub fn run(env: &Env, command: &DestCommand) -> Result<(), Exn<CliError>> {
    let response = answer(env, command.request())?;
    match (&response, command) {
        (Response::Destinations { destinations }, _) => {
            if command.json() {
                return crate::print_json(destinations);
            }
            if destinations.is_empty() {
                println!("No destinations yet: `sietch dest add` adds one.");
                return Ok(());
            }
            let mut table = Table::new(["NAME", "PLUGIN", "SETTINGS", "STATE"]);
            for dest in destinations {
                let settings = dest
                    .settings
                    .iter()
                    .map(|(key, value)| match value {
                        serde_json::Value::String(text) => {
                            format!("{key}={}", sietch_rules::tilde(text, &env.home))
                        }
                        other => format!("{key}={other}"),
                    })
                    .collect::<Vec<_>>()
                    .join(" ");
                let state = match &dest.problem {
                    Some(problem) => format!("{}: {problem}", dest.state),
                    None => dest.state.clone(),
                };
                table.row([dest.name.to_string(), dest.plugin.clone(), settings, state]);
            }
            print!("{}", table.render());
        }
        (_, _) if command.json() => return crate::print_json(&response),
        (
            Response::Initialised {
                destination,
                location,
                chunker_polynomial,
                chunker_params_from,
                ..
            },
            _,
        ) => {
            println!("Created a repository in `{destination}` ({location}).");
            match chunker_params_from {
                Some(source) => println!(
                    "Chunker polynomial {chunker_polynomial}, the same as `{source}`'s, so files \
                     deduplicate between them."
                ),
                None => println!(
                    "Chunker polynomial {chunker_polynomial} (new); destinations initialised \
                     later reuse it."
                ),
            }
        }
        (Response::ConfigChanged { file }, DestCommand::Add(args)) => println!(
            "Added destination `{}` to {file}; `sietch dest init {}` creates its repository.",
            args.destination, args.destination
        ),
        (
            Response::Password {
                location, password, ..
            },
            _,
        ) => {
            // The password alone on stdout, so it pipes into
            // `restic --password-command`; where to point restic on stderr.
            eprintln!("Repository: {location}");
            println!("{password}");
        }
        (Response::ConfigChanged { file }, DestCommand::Rm(args)) => println!(
            "Removed destination `{}` from {file}; its repository is still there.",
            args.destination
        ),
        _ => return Err(unexpected(&response)),
    }
    Ok(())
}
