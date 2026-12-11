//! `sietch dest`: the places backups go.

use clap::{Args, Subcommand};
use er::*;
use sietch_proto::{Request, Response};
use std::collections::BTreeMap;
use std::time::Duration;

use sietch_config::Storage;
use sietch_repo::{DriveEndpoints, SignIn};
use sietch_types::{DestinationId, DeviceId, PluginId, SecretRef};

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
    /// Add a destination: a folder (a disk or a mounted share) with
    /// `--path`, or a folder in Google Drive with `--plugin gdrive`.
    Add(AddArgs),
    /// Sign in to a `gdrive` destination's Google account in the browser,
    /// and print the token to keep where `token` points.
    SignIn(SignInArgs),
    /// Remove a destination from the config. Its repository stays.
    Rm(RmArgs),
    /// Print the password that opens a device's repository in a
    /// destination, and where it is, for plain restic.
    Password(PasswordArgs),
    /// Check this device's repository in a destination: that everything it
    /// holds is there. Destinations are checked weekly on their own (`check`
    /// in the destination's config).
    Check(CheckArgs),
}

#[derive(Debug, Args)]
pub struct CheckArgs {
    /// The destination, as named in the config.
    pub destination: DestinationId,
    /// Read every pack back too, not only the index and the snapshots'
    /// structure. Reads everything stored.
    #[arg(long)]
    pub read_data: bool,
    /// Follow the check to the end.
    #[arg(long)]
    pub wait: bool,
    /// Print JSON instead of text.
    #[arg(long)]
    pub json: bool,
}

impl CheckArgs {
    pub fn request(&self) -> Request {
        crate::jobs::enqueue(
            sietch_sched::JobKind::Check {
                destination: self.destination.clone(),
                read_data: self.read_data,
            },
            None,
            self.wait,
        )
    }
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
    /// A name for it, like `usb`, `nas` or `drive`.
    pub destination: DestinationId,
    /// The storage plugin: `local` for a folder, `gdrive` for Google Drive.
    #[arg(long, default_value = "local")]
    pub plugin: PluginId,
    /// `local`: the folder backups go in, absolute or starting with `~/`.
    #[arg(long)]
    pub path: Option<String>,
    /// `gdrive`: the folder sietch makes in My Drive [default: sietch]
    #[arg(long)]
    pub folder: Option<String>,
    /// `gdrive`: the OAuth client ID sietch signs in as.
    #[arg(long)]
    pub client_id: Option<String>,
    /// `gdrive`: where that client's secret is kept, like
    /// `op://vault/sietch-drive/client-secret`.
    #[arg(long)]
    pub client_secret: Option<SecretRef>,
    /// `gdrive`: where this device's sign-in token is kept, once `sietch
    /// dest sign-in` has printed it.
    #[arg(long)]
    pub token: Option<SecretRef>,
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
pub struct SignInArgs {
    /// The `gdrive` destination, as named in the config.
    pub destination: DestinationId,
    /// Only print the address to open, instead of opening a browser.
    #[arg(long)]
    pub no_browser: bool,
}

#[derive(Debug, Args)]
pub struct RmArgs {
    /// The destination, as named in the config.
    pub destination: DestinationId,
    /// Print JSON instead of text.
    #[arg(long)]
    pub json: bool,
}

impl AddArgs {
    fn settings(&self) -> BTreeMap<String, String> {
        [
            ("path", self.path.clone()),
            ("folder", self.folder.clone()),
            ("client_id", self.client_id.clone()),
            (
                "client_secret",
                self.client_secret.as_ref().map(ToString::to_string),
            ),
            ("token", self.token.as_ref().map(ToString::to_string)),
        ]
        .into_iter()
        .filter_map(|(key, value)| Some((key.to_owned(), value?)))
        .collect()
    }
}

impl DestCommand {
    /// What this command asks the daemon; `sign-in` runs here instead,
    /// where the browser is.
    pub fn request(&self) -> Option<Request> {
        Some(match self {
            Self::Ls(_) => Request::DestList,
            Self::Init(args) => Request::DestInit {
                destination: args.destination.clone(),
                new_chunker_params: args.new_chunker_params,
            },
            Self::Add(args) => Request::DestAdd {
                destination: args.destination.clone(),
                plugin: args.plugin.clone(),
                settings: args.settings(),
                password: args.password.clone(),
            },
            Self::SignIn(_) => return None,
            Self::Rm(args) => Request::DestRemove {
                destination: args.destination.clone(),
            },
            Self::Password(args) => Request::DestPassword {
                destination: args.destination.clone(),
                device: args.device.clone(),
            },
            Self::Check(args) => args.request(),
        })
    }

    fn json(&self) -> bool {
        match self {
            Self::Ls(args) => args.json,
            Self::Init(args) => args.json,
            Self::Add(args) => args.json,
            Self::Rm(args) => args.json,
            Self::Password(args) => args.json,
            Self::Check(args) => args.json,
            Self::SignIn(_) => false,
        }
    }
}

pub fn run(env: &Env, command: &DestCommand) -> ErResult<(), CliError> {
    let request = match command {
        DestCommand::SignIn(args) => return sign_in(env, args),
        command => command
            .request()
            .expect("every other command asks the daemon"),
    };
    let response = answer(env, request)?;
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

/// Signs in to Google Drive here, where the browser is: the token never
/// passes through the daemon, and sietch never writes it anywhere.
fn sign_in(env: &Env, args: &SignInArgs) -> ErResult<(), CliError> {
    let loaded = env.read_config()?.load()?;
    let id = &args.destination;
    let dest = loaded
        .config
        .destination
        .get(id)
        .er(|| CliError::new(format!("there is no destination `{id}`")))?;
    let storage = dest
        .storage(&env.home)
        .er_val(|problem: String| format!("destination `{id}`: {problem}"))?;
    let Storage::Gdrive(drive) = storage else {
        er_bail!(CliError::new(format!(
            "destination `{id}` isn't in Google Drive: only `gdrive` destinations sign in"
        )));
    };
    let secret = sietch_secrets::Resolver::new(sietch_secrets::Env::process())
        .resolve(&drive.client_secret)
        .er(|| CliError::new(format!("can't read `{}`", drive.client_secret)))?;
    let sign_in = SignIn::start(DriveEndpoints::from_env(), &drive.client_id)
        .er_val(|problem: String| problem)?;
    eprintln!(
        "Sign in to the Google account for `{id}`, and allow sietch to see the files it \
         creates:\n\n    {}\n",
        sign_in.url()
    );
    if !args.no_browser && sietch_os::open_in_browser(sign_in.url()).is_err() {
        eprintln!("(No browser opened: open the address above.)");
    }
    let token = sign_in
        .finish(&secret.to_secret_string(), Duration::from_secs(300))
        .er_val(|problem: String| problem)?;
    eprintln!(
        "Signed in. The token below lets this device reach `{id}`: keep it in your password \
         manager and point `token` at it (`token = \"op://...\"` in [destination.{id}]). sietch \
         doesn't store it.\n"
    );
    println!("{}", secrecy::ExposeSecret::expose_secret(&token));
    Ok(())
}
