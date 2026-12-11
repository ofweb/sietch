//! `sietch dest`: the places backups go.

use clap::{Args, Subcommand};
use er::*;
use sietch_proto::{
    PasswordChange, PendingSecretAction, PendingSecretResult, Request, Response, SignInAction,
    SignInStatusView,
};
use std::collections::BTreeMap;
use std::time::Duration;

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
    /// Sign in to a `gdrive` destination's Google account in the browser
    /// through the daemon's secret providers.
    SignIn(SignInArgs),
    /// Print the embedded setup guide for a destination plugin (e.g. `gdrive`).
    Guide(GuideArgs),
    /// Update settings or secret references on an existing destination without
    /// hand-editing `sietch.toml`.
    Set(SetArgs),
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
    /// `b2`: Backblaze B2 bucket name.
    #[arg(long)]
    pub bucket: Option<String>,
    /// `b2`: folder prefix inside the bucket [default: sietch].
    #[arg(long)]
    pub prefix: Option<String>,
    /// `b2`: per-device application key ID (without `deleteFiles`).
    #[arg(long)]
    pub key_id: Option<String>,
    /// `b2`: secret reference to the B2 application key (`keychain://...` or `op://...`).
    #[arg(long)]
    pub app_key: Option<SecretRef>,
    /// `b2`: optional B2 API URL override.
    #[arg(long)]
    pub api_url: Option<String>,
    /// Extra plugin setting as `key=value` (repeatable, for third-party storage plugins).
    #[arg(long = "set", value_name = "KEY=VALUE")]
    pub set: Vec<String>,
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
    /// Print only the refresh token on stdout (for scripting).
    #[arg(long)]
    pub raw: bool,
    /// Save the refresh token into this computer's credential store
    /// (`keychain://<dest>-token`) and update the destination automatically.
    #[arg(long)]
    pub save: bool,
}

#[derive(Debug, Args)]
pub struct GuideArgs {
    /// Storage plugin name (for example `gdrive` or `local`).
    pub plugin: PluginId,
}

#[derive(Debug, Args)]
pub struct SetArgs {
    /// The destination, as named in the config.
    pub destination: DestinationId,
    /// Update `local` path.
    #[arg(long)]
    pub path: Option<String>,
    /// Update `gdrive` folder name in My Drive.
    #[arg(long)]
    pub folder: Option<String>,
    /// Update `gdrive` OAuth client ID.
    #[arg(long)]
    pub client_id: Option<String>,
    /// Update `gdrive` OAuth client secret reference.
    #[arg(long)]
    pub client_secret: Option<SecretRef>,
    /// Update `gdrive` refresh token reference.
    #[arg(long)]
    pub token: Option<SecretRef>,
    /// Update `b2` bucket name.
    #[arg(long)]
    pub bucket: Option<String>,
    /// Update `b2` folder prefix.
    #[arg(long)]
    pub prefix: Option<String>,
    /// Update `b2` application key ID.
    #[arg(long)]
    pub key_id: Option<String>,
    /// Update `b2` application key secret reference.
    #[arg(long)]
    pub app_key: Option<SecretRef>,
    /// Update `b2` optional API URL override.
    #[arg(long)]
    pub api_url: Option<String>,
    /// Extra plugin setting as `key=value` (repeatable).
    #[arg(long = "set", value_name = "KEY=VALUE")]
    pub set: Vec<String>,
    /// Update repository password secret reference.
    #[arg(long)]
    pub password: Option<SecretRef>,
    /// Clear the explicit password reference (derive from `device.key` instead).
    #[arg(long, conflicts_with = "password")]
    pub clear_password: bool,
    /// Print JSON instead of text.
    #[arg(long)]
    pub json: bool,
}

impl SetArgs {
    fn settings(&self) -> BTreeMap<String, String> {
        let mut map: BTreeMap<String, String> = [
            ("path", self.path.clone()),
            ("folder", self.folder.clone()),
            ("client_id", self.client_id.clone()),
            (
                "client_secret",
                self.client_secret.as_ref().map(ToString::to_string),
            ),
            ("token", self.token.as_ref().map(ToString::to_string)),
            ("bucket", self.bucket.clone()),
            ("prefix", self.prefix.clone()),
            ("key_id", self.key_id.clone()),
            ("app_key", self.app_key.as_ref().map(ToString::to_string)),
            ("api_url", self.api_url.clone()),
        ]
        .into_iter()
        .filter_map(|(key, value)| Some((key.to_owned(), value?)))
        .collect();
        for pair in &self.set {
            if let Some((k, v)) = pair.split_once('=') {
                map.insert(k.trim().to_owned(), v.trim().to_owned());
            }
        }
        map
    }

    fn password_change(&self) -> PasswordChange {
        if self.clear_password {
            PasswordChange::Clear
        } else if let Some(reference) = &self.password {
            PasswordChange::Set(reference.clone())
        } else {
            PasswordChange::Keep
        }
    }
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
        let mut map: BTreeMap<String, String> = [
            ("path", self.path.clone()),
            ("folder", self.folder.clone()),
            ("client_id", self.client_id.clone()),
            (
                "client_secret",
                self.client_secret.as_ref().map(ToString::to_string),
            ),
            ("token", self.token.as_ref().map(ToString::to_string)),
            ("bucket", self.bucket.clone()),
            ("prefix", self.prefix.clone()),
            ("key_id", self.key_id.clone()),
            ("app_key", self.app_key.as_ref().map(ToString::to_string)),
            ("api_url", self.api_url.clone()),
        ]
        .into_iter()
        .filter_map(|(key, value)| Some((key.to_owned(), value?)))
        .collect();
        for pair in &self.set {
            if let Some((k, v)) = pair.split_once('=') {
                map.insert(k.trim().to_owned(), v.trim().to_owned());
            }
        }
        map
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
            Self::SignIn(args) => Request::DestSignIn(SignInAction::Start {
                destination: Some(args.destination.clone()),
                client_id: None,
                client_secret: None,
            }),
            Self::Guide(args) => Request::DestGuide {
                plugin: args.plugin.clone(),
            },
            Self::Set(args) => Request::DestSet {
                destination: args.destination.clone(),
                settings: args.settings(),
                password: args.password_change(),
            },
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
            Self::Set(args) => args.json,
            Self::SignIn(_) | Self::Guide(_) => false,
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
                let mut state = match &dest.problem {
                    Some(problem) => format!("{}: {problem}", dest.state),
                    None => dest.state.clone(),
                };
                if dest.add_only == Some(true) {
                    state.push_str(" (add-only)");
                } else if let Some(warn) = &dest.add_only_warning {
                    state.push_str(&format!(" ({warn})"));
                }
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
        (Response::ConfigChanged { file }, DestCommand::Set(args)) => {
            println!("Updated destination `{}` in {file}.", args.destination)
        }
        (Response::DestGuide { markdown, .. }, DestCommand::Guide(_)) => {
            print!("{markdown}");
        }
        (Response::ConfigChanged { file }, DestCommand::Rm(args)) => println!(
            "Removed destination `{}` from {file}; its repository is still there.",
            args.destination
        ),
        _ => return Err(unexpected(&response)),
    }
    Ok(())
}

/// Signs in to Google Drive through the daemon's secret providers.
fn sign_in(env: &Env, args: &SignInArgs) -> ErResult<(), CliError> {
    let id = &args.destination;
    let response = answer(
        env,
        Request::DestSignIn(SignInAction::Start {
            destination: Some(id.clone()),
            client_id: None,
            client_secret: None,
        }),
    )?;
    let Response::SignInStatus(SignInStatusView::Started {
        session_id,
        auth_url,
    }) = response
    else {
        return Err(unexpected(&response));
    };

    if !args.raw {
        eprintln!(
            "Sign in to the Google account for `{id}`, and allow sietch to see the files it \
             creates:\n\n    {auth_url}\n"
        );
    } else {
        eprintln!("{auth_url}");
    }
    if !args.no_browser
        && sietch_os::has_graphical_session()
        && sietch_os::open_in_browser(&auth_url).is_err()
    {
        eprintln!("(No browser opened: open the address above.)");
    }

    let secret_id = loop {
        std::thread::sleep(Duration::from_millis(150));
        let poll = answer(
            env,
            Request::DestSignIn(SignInAction::Poll {
                session_id: session_id.clone(),
            }),
        )?;
        match poll {
            Response::SignInStatus(
                SignInStatusView::Waiting { .. } | SignInStatusView::Started { .. },
            ) => {
                continue;
            }
            Response::SignInStatus(SignInStatusView::Ready { secret_id, .. }) => break secret_id,
            Response::SignInStatus(SignInStatusView::Failed { error, .. }) => {
                return Err(er_new!(CliError::new(error)));
            }
            other => return Err(unexpected(&other)),
        }
    };

    if args.save {
        let cred_name = format!("{id}-token");
        let saved = answer(
            env,
            Request::PendingSecret(PendingSecretAction::Save {
                secret_id,
                name: cred_name,
            }),
        )?;
        let Response::PendingSecret(PendingSecretResult::Saved { reference, .. }) = saved else {
            return Err(unexpected(&saved));
        };
        let mut settings = BTreeMap::new();
        settings.insert("token".to_owned(), reference.to_string());
        let updated = answer(
            env,
            Request::DestSet {
                destination: id.clone(),
                settings,
                password: PasswordChange::Keep,
            },
        )?;
        let Response::ConfigChanged { file } = updated else {
            return Err(unexpected(&updated));
        };
        if !args.raw {
            println!("Saved refresh token as `{reference}` and updated `{id}` in {file}.");
        } else {
            println!("{reference}");
        }
        return Ok(());
    }

    let revealed = answer(
        env,
        Request::PendingSecret(PendingSecretAction::Reveal { secret_id }),
    )?;
    let Response::PendingSecret(PendingSecretResult::Revealed { value, .. }) = revealed else {
        return Err(unexpected(&revealed));
    };
    if !args.raw {
        eprintln!(
            "Signed in. The token below lets this device reach `{id}`: keep it in your password \
             manager and point `token` at it (`sietch dest set {id} --token op://...`).\n"
        );
    }
    println!("{}", value.expose());
    Ok(())
}
