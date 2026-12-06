//! `sietch dest`: the places backups go.

use clap::{Args, Subcommand};
use exn::{Exn, ResultExt};
use serde::Serialize;
use sietch_config::{Config, DestinationConfig};
use sietch_repo::{Destination, Repo, State};
use sietch_secrets::{Env as SecretEnv, Resolver};
use sietch_types::DestinationId;

use crate::table::Table;
use crate::{CliError, Env};

#[derive(Debug, Subcommand)]
pub enum DestCommand {
    /// List destinations: their plugin, settings, and whether they're
    /// reachable and hold a repository.
    Ls(LsArgs),
    /// Create the repository in a destination.
    Init(InitArgs),
}

#[derive(Debug, Args)]
pub struct LsArgs {
    /// Print JSON instead of text.
    #[arg(long)]
    json: bool,
}

#[derive(Debug, Args)]
pub struct InitArgs {
    /// The destination, as named in the config.
    destination: DestinationId,
    /// Use new chunker settings even though another destination couldn't
    /// be checked for its own. Only for when that one holds no repository.
    #[arg(long)]
    new_chunker_params: bool,
    /// Print JSON instead of text.
    #[arg(long)]
    json: bool,
}

pub fn run(env: &Env, command: DestCommand) -> Result<(), Exn<CliError>> {
    let config = env.read_config()?.load()?.config;
    match command {
        DestCommand::Ls(args) => ls(env, &config, &args),
        DestCommand::Init(args) => init(env, &config, &args),
    }
}

pub fn destination(
    env: &Env,
    id: &DestinationId,
    dest: &DestinationConfig,
) -> Result<Destination, Exn<CliError>> {
    let storage = dest
        .storage(&env.home)
        .map_err(|problem| Exn::new(CliError::new(format!("destination `{id}`: {problem}"))))?;
    Ok(Destination::from_config(&storage))
}

/// Opens a configured destination's repository with its password.
pub fn open_repo(
    env: &Env,
    config: &Config,
    id: &DestinationId,
    secrets: &Resolver,
) -> Result<Repo, Exn<CliError>> {
    let Some(dest) = config.destination.get(id) else {
        let known: Vec<String> = config.destination.keys().map(ToString::to_string).collect();
        exn::bail!(CliError::new(format!(
            "there is no destination `{id}`; destinations: {}",
            if known.is_empty() {
                "none yet".to_owned()
            } else {
                known.join(", ")
            }
        )));
    };
    let failed = || CliError::new(format!("can't open destination `{id}`"));
    let password = secrets.resolve(&dest.password).or_raise(failed)?;
    destination(env, id, dest)?
        .open(password.expose())
        .or_raise(failed)
}

#[derive(Serialize)]
struct Listed<'a> {
    name: &'a DestinationId,
    plugin: String,
    settings: &'a toml::Table,
    location: String,
    state: &'static str,
    #[serde(skip_serializing_if = "Option::is_none")]
    problem: Option<String>,
}

fn ls(env: &Env, config: &Config, args: &LsArgs) -> Result<(), Exn<CliError>> {
    let mut listed = Vec::new();
    for (id, dest) in &config.destination {
        let (state, problem) = match destination(env, id, dest)?.state() {
            State::Ready => ("ready", None),
            State::Empty => ("empty", None),
            State::Unreachable(err) => ("unreachable", Some(error_chain(&err))),
        };
        listed.push(Listed {
            name: id,
            plugin: dest.plugin.to_string(),
            settings: &dest.settings,
            location: destination(env, id, dest)?.location(),
            state,
            problem,
        });
    }
    if args.json {
        return crate::print_json(&listed);
    }
    if listed.is_empty() {
        println!("No destinations yet: add a [destination.<name>] to the config.");
        return Ok(());
    }
    let mut table = Table::new(["NAME", "PLUGIN", "SETTINGS", "STATE"]);
    for entry in &listed {
        let settings = entry
            .settings
            .iter()
            .map(|(key, value)| match value {
                toml::Value::String(text) => {
                    format!("{key}={}", sietch_rules::tilde(text, &env.home))
                }
                other => format!("{key}={other}"),
            })
            .collect::<Vec<_>>()
            .join(" ");
        let state = match &entry.problem {
            Some(problem) => format!("{}: {problem}", entry.state),
            None => entry.state.to_owned(),
        };
        table.row([
            entry.name.to_string(),
            entry.plugin.clone(),
            settings,
            state,
        ]);
    }
    print!("{}", table.render());
    Ok(())
}

fn init(env: &Env, config: &Config, args: &InitArgs) -> Result<(), Exn<CliError>> {
    let id = &args.destination;
    let Some(dest) = config.destination.get(id) else {
        let known: Vec<String> = config.destination.keys().map(ToString::to_string).collect();
        exn::bail!(CliError::new(format!(
            "there is no destination `{id}`; destinations: {}",
            if known.is_empty() {
                "none yet".to_owned()
            } else {
                known.join(", ")
            }
        )));
    };
    let target = destination(env, id, dest)?;
    if let State::Ready = target.state() {
        exn::bail!(CliError::new(format!(
            "destination `{id}` already holds a repository ({}); nothing changed",
            target.location()
        )));
    }

    let secrets = Resolver::new(SecretEnv::process());
    let (like_name, like) = chunker_source(env, config, id, &secrets, args.new_chunker_params)?;
    let password = secrets
        .resolve(&dest.password)
        .or_raise(|| CliError::new(format!("can't initialise destination `{id}`")))?;
    let repo = target
        .init(password.expose(), like.as_ref())
        .or_raise(|| CliError::new(format!("can't initialise destination `{id}`")))?;

    let params = repo.chunker_params();
    if args.json {
        #[derive(Serialize)]
        struct Output<'a> {
            destination: &'a DestinationId,
            location: &'a str,
            version: u32,
            chunker_polynomial: &'a str,
            chunker_params_from: Option<&'a DestinationId>,
        }
        return crate::print_json(&Output {
            destination: id,
            location: repo.location(),
            version: repo.version(),
            chunker_polynomial: &params.polynomial,
            chunker_params_from: like_name.as_ref(),
        });
    }
    println!("Created a repository in `{id}` ({}).", repo.location());
    match like_name {
        Some(source) => println!(
            "Chunker polynomial {}, the same as `{source}`'s, so files deduplicate between them.",
            params.polynomial
        ),
        None => println!(
            "Chunker polynomial {} (new); destinations initialised later reuse it.",
            params.polynomial
        ),
    }
    Ok(())
}

/// Every destination of a setup shares chunker settings (ADR 0005): the
/// first other destination that already holds a repository lends its own.
/// If one can't be checked, guessing could split the setup in two, so that
/// needs `--new-chunker-params`.
fn chunker_source(
    env: &Env,
    config: &Config,
    target: &DestinationId,
    secrets: &Resolver,
    new_params: bool,
) -> Result<(Option<DestinationId>, Option<Repo>), Exn<CliError>> {
    let mut unchecked = Vec::new();
    for (id, dest) in config.destination.iter().filter(|(id, _)| *id != target) {
        match destination(env, id, dest)?.state() {
            State::Ready => {
                let password = secrets.resolve(&dest.password).or_raise(|| {
                    CliError::new(format!("can't open `{id}` to reuse its chunker settings"))
                })?;
                let repo = destination(env, id, dest)?
                    .open(password.expose())
                    .or_raise(|| {
                        CliError::new(format!("can't open `{id}` to reuse its chunker settings"))
                    })?;
                return Ok((Some(id.clone()), Some(repo)));
            }
            State::Empty => {}
            State::Unreachable(_) => unchecked.push(id.to_string()),
        }
    }
    if !unchecked.is_empty() && !new_params {
        exn::bail!(CliError::new(format!(
            "can't reach {} to reuse its chunker settings; connect it and try again, or pass \
             --new-chunker-params if it holds no repository",
            unchecked
                .iter()
                .map(|name| format!("`{name}`"))
                .collect::<Vec<_>>()
                .join(", ")
        )));
    }
    Ok((None, None))
}

/// An error and its causes on one line, for a table cell.
fn error_chain(err: &dyn std::error::Error) -> String {
    let mut text = err.to_string();
    let mut source = err.source();
    while let Some(cause) = source {
        text.push_str(": ");
        text.push_str(&cause.to_string());
        source = cause.source();
    }
    text
}
