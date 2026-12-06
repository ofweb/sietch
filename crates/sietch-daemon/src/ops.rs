//! Requests about destinations and the config, answered off the core: they
//! read disks and password managers, which can be slow.

use std::path::Path;

use sietch_config::{Config, DestinationConfig, Loaded};
use sietch_proto::{DestinationView, Failure, ListedSnapshot, Response};
use sietch_repo::{Destination, Repo, State};
use sietch_secrets::Resolver;
use sietch_types::{DestinationId, PlanId, SecretRef};

use crate::Paths;
use crate::config::{load, name, read_sources, write_atomic};

fn loaded(paths: &Paths) -> Result<Loaded, Failure> {
    let files = read_sources(&paths.config_dir, &paths.home)?;
    load(&paths.config_dir, &paths.home, &files, None)
}

fn unknown_destination(config: &Config, id: &DestinationId) -> Failure {
    let known: Vec<String> = config.destination.keys().map(ToString::to_string).collect();
    Failure::new(format!(
        "there is no destination `{id}`; destinations: {}",
        if known.is_empty() {
            "none yet".to_owned()
        } else {
            known.join(", ")
        }
    ))
}

pub(crate) fn unknown_plan(config: &Config, plan: &PlanId) -> Failure {
    let known: Vec<String> = config.plan.keys().map(ToString::to_string).collect();
    Failure::new(format!(
        "there is no plan `{plan}`; plans: {}",
        if known.is_empty() {
            "none yet".to_owned()
        } else {
            known.join(", ")
        }
    ))
}

fn destination(
    paths: &Paths,
    id: &DestinationId,
    dest: &DestinationConfig,
) -> Result<Destination, Failure> {
    let storage = dest
        .storage(&paths.home)
        .map_err(|problem| Failure::new(format!("destination `{id}`: {problem}")))?;
    Ok(Destination::from_config(&storage))
}

fn open(
    paths: &Paths,
    config: &Config,
    id: &DestinationId,
    secrets: &Resolver,
) -> Result<Repo, Failure> {
    let dest = config
        .destination
        .get(id)
        .ok_or_else(|| unknown_destination(config, id))?;
    let failed = || format!("can't open destination `{id}`");
    let password = secrets
        .resolve(&dest.password)
        .map_err(|err| crate::failure(failed(), &err))?;
    destination(paths, id, dest)?
        .open(password.expose())
        .map_err(|err| crate::failure(failed(), &err))
}

fn one_line(err: &dyn std::error::Error) -> String {
    crate::failure("", err).causes.join(": ")
}

fn settings_json(settings: &toml::Table) -> serde_json::Map<String, serde_json::Value> {
    settings
        .iter()
        .filter_map(|(key, value)| Some((key.clone(), serde_json::to_value(value).ok()?)))
        .collect()
}

pub fn dest_list(paths: &Paths) -> Result<Response, Failure> {
    let config = loaded(paths)?.config;
    let mut destinations = Vec::new();
    for (id, dest) in &config.destination {
        let target = destination(paths, id, dest)?;
        let (state, problem) = match target.state() {
            State::Ready => ("ready", None),
            State::Empty => ("empty", None),
            State::Unreachable(err) => ("unreachable", Some(one_line(&err))),
        };
        destinations.push(DestinationView {
            name: id.clone(),
            plugin: dest.plugin.to_string(),
            settings: settings_json(&dest.settings),
            location: target.location(),
            state: state.to_owned(),
            problem,
        });
    }
    Ok(Response::Destinations { destinations })
}

pub fn dest_init(
    paths: &Paths,
    secrets: &Resolver,
    id: &DestinationId,
    new_chunker_params: bool,
) -> Result<Response, Failure> {
    let config = loaded(paths)?.config;
    let dest = config
        .destination
        .get(id)
        .ok_or_else(|| unknown_destination(&config, id))?;
    let target = destination(paths, id, dest)?;
    if let State::Ready = target.state() {
        return Err(Failure::new(format!(
            "destination `{id}` already holds a repository ({}); nothing changed",
            target.location()
        )));
    }
    let (like_name, like) = chunker_source(paths, &config, id, secrets, new_chunker_params)?;
    let failed = || format!("can't initialise destination `{id}`");
    let password = secrets
        .resolve(&dest.password)
        .map_err(|err| crate::failure(failed(), &err))?;
    let repo = target
        .init(password.expose(), like.as_ref())
        .map_err(|err| crate::failure(failed(), &err))?;
    Ok(Response::Initialised {
        destination: id.clone(),
        location: repo.location().to_owned(),
        version: repo.version(),
        chunker_polynomial: repo.chunker_params().polynomial,
        chunker_params_from: like_name,
    })
}

/// Every destination of a setup shares chunker settings (ADR 0005): the
/// first other destination that already holds a repository lends its own.
/// If one can't be checked, guessing could split the setup in two, so that
/// needs `new_params`.
fn chunker_source(
    paths: &Paths,
    config: &Config,
    target: &DestinationId,
    secrets: &Resolver,
    new_params: bool,
) -> Result<(Option<DestinationId>, Option<Repo>), Failure> {
    let mut unchecked = Vec::new();
    for (id, dest) in config.destination.iter().filter(|(id, _)| *id != target) {
        match destination(paths, id, dest)?.state() {
            State::Ready => {
                let repo = open(paths, config, id, secrets).map_err(|f| Failure {
                    message: format!("can't open `{id}` to reuse its chunker settings"),
                    causes: f.causes,
                })?;
                return Ok((Some(id.clone()), Some(repo)));
            }
            State::Empty => {}
            State::Unreachable(_) => unchecked.push(format!("`{id}`")),
        }
    }
    if !unchecked.is_empty() && !new_params {
        return Err(Failure::new(format!(
            "can't reach {} to reuse its chunker settings; connect it and try again, or pass \
             --new-chunker-params if it holds no repository",
            unchecked.join(", ")
        )));
    }
    Ok((None, None))
}

pub fn snapshots(
    paths: &Paths,
    secrets: &Resolver,
    plan: Option<&PlanId>,
    dest: Option<&DestinationId>,
) -> Result<Response, Failure> {
    let config = loaded(paths)?.config;
    let dests: Vec<DestinationId> = match (dest, plan) {
        (Some(dest), _) => vec![dest.clone()],
        (None, Some(plan)) => vec![
            config
                .plan
                .get(plan)
                .ok_or_else(|| unknown_plan(&config, plan))?
                .destination
                .clone(),
        ],
        (None, None) => config.destination.keys().cloned().collect(),
    };
    let mut snapshots = Vec::new();
    let mut problems = Vec::new();
    for id in &dests {
        let listed = open(paths, &config, id, secrets).and_then(|repo| {
            repo.snapshots(plan)
                .map_err(|err| crate::failure(format!("can't list snapshots in `{id}`"), &err))
        });
        match listed {
            Ok(found) => snapshots.extend(found.into_iter().map(|snapshot| ListedSnapshot {
                destination: id.clone(),
                snapshot,
            })),
            // With several destinations, one that's away doesn't hide the
            // others' snapshots.
            Err(failure) if dests.len() > 1 => problems.push(failure),
            Err(failure) => return Err(failure),
        }
    }
    snapshots.sort_by_key(|entry| entry.snapshot.time);
    Ok(Response::Snapshots {
        snapshots,
        problems,
    })
}

/// Writes `new` to `path` if the config, with it, is still valid.
fn edit(paths: &Paths, path: &Path, new: &str) -> Result<Response, Failure> {
    let files = read_sources(&paths.config_dir, &paths.home)?;
    load(&paths.config_dir, &paths.home, &files, Some((path, new))).map_err(|f| Failure {
        message: "the change would break the config, so it wasn't made".to_owned(),
        causes: f.causes,
    })?;
    write_atomic(path, new, &paths.home)?;
    Ok(Response::ConfigChanged {
        file: name(&paths.config_dir, path, &paths.home),
    })
}

fn edit_failed(err: sietch_config::EditError) -> Failure {
    Failure::new(err.to_string())
}

pub fn dest_add(
    paths: &Paths,
    id: &DestinationId,
    path: &str,
    password: &SecretRef,
) -> Result<Response, Failure> {
    let files = read_sources(&paths.config_dir, &paths.home)?;
    if files
        .iter()
        .any(|(_, text)| sietch_config::defines_destination(text, id.as_str()))
    {
        return Err(Failure::new(format!(
            "destination `{id}` already exists; nothing changed"
        )));
    }
    let (main, text) = &files[0];
    let new = sietch_config::add_destination(
        text,
        id.as_str(),
        "local",
        &[("path", path)],
        password.as_str(),
    )
    .map_err(edit_failed)?;
    edit(paths, main, &new)
}

pub fn dest_remove(paths: &Paths, id: &DestinationId) -> Result<Response, Failure> {
    let files = read_sources(&paths.config_dir, &paths.home)?;
    let config = load(&paths.config_dir, &paths.home, &files, None)?.config;
    let users: Vec<String> = config
        .plan
        .iter()
        .filter(|(_, plan)| &plan.destination == id)
        .map(|(plan, _)| format!("`{plan}`"))
        .collect();
    if !users.is_empty() {
        return Err(Failure::new(format!(
            "destination `{id}` is used by {} {}; change or remove {} first",
            if users.len() == 1 { "plan" } else { "plans" },
            users.join(", "),
            if users.len() == 1 { "it" } else { "them" },
        )));
    }
    let (path, text) = files
        .iter()
        .find(|(_, text)| sietch_config::defines_destination(text, id.as_str()))
        .ok_or_else(|| unknown_destination(&config, id))?;
    let new = sietch_config::remove_destination(text, id.as_str()).map_err(edit_failed)?;
    edit(paths, path, &new)
}
