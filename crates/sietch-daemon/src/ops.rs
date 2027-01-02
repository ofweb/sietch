//! Requests about destinations and the config, answered off the core: they
//! read disks and password managers, which can be slow.

pub(crate) mod local;

use std::collections::BTreeMap;
use std::path::Path;

use sietch_catalog::DeviceKey;
use sietch_config::{Config, Loaded};
use sietch_proto::{
    ConfigText, DestinationView, DumpFormat, DumpSummary, ExplainView, Failure, ListedSnapshot,
    Response,
};
use sietch_repo::{Dumping, Repo, State};
use sietch_rules::EvalContext;
use sietch_secrets::Resolver;
use sietch_types::{DestinationId, DeviceId, PlanId, SecretRef};
use sietch_walk::Walker;

use crate::Paths;
use crate::access::{Access, place, repository, resolving};
use crate::config::{load, name, read_sources};
use sietch_types::UnixTime;

fn loaded(paths: &Paths) -> Result<Loaded, Failure> {
    let files = read_sources(&paths.config_dir, &paths.home)?;
    load(&paths.config_dir, &paths.home, &files, None)
}

/// This device's id and key, for opening repositories.
fn this(paths: &Paths, config: &Config) -> Result<(DeviceId, DeviceKey), Failure> {
    Ok((
        crate::device_id(config),
        crate::device_key(&paths.config_dir)?,
    ))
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

fn open(
    access: &Access<'_>,
    config: &Config,
    id: &DestinationId,
    owner: Option<&DeviceId>,
) -> Result<Repo, Failure> {
    let dest = config
        .destination
        .get(id)
        .ok_or_else(|| unknown_destination(config, id))?;
    access.open(id, dest, owner)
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

pub fn dest_list(paths: &Paths, secrets: &Resolver) -> Result<Response, Failure> {
    let config = loaded(paths)?.config;
    let device = crate::device_id(&config);
    let secret = resolving(secrets);
    let mut destinations = Vec::new();
    for (id, dest) in &config.destination {
        // One that can't be reached, signed in or not, is still listed.
        let placed = place(id, dest, &config, &paths.home, &paths.data_dir, &secret);
        let (location, state, problem, add_only, add_only_warning) = match placed {
            Err(_) if dest.volume.as_ref().is_some_and(crate::volume::absent) => (
                dest.volume
                    .as_ref()
                    .map(|v| v.mount.clone())
                    .unwrap_or_default(),
                "disconnected",
                None,
                None,
                None,
            ),
            Err(failure) => (
                dest.plugin.to_string(),
                "unreachable",
                Some(failure.one_line()),
                None,
                None,
            ),
            Ok(placed) => {
                let (add_only, add_only_warning) =
                    if !matches!(dest.plugin.as_str(), "local" | "gdrive") {
                        match placed.storage().info() {
                            Ok(info) => (info.add_only, info.add_only_warning),
                            Err(_) => (None, None),
                        }
                    } else {
                        (None, None)
                    };
                match repository(id, &placed, &device) {
                    Err(failure) => (
                        placed.location(),
                        "unreachable",
                        Some(failure.one_line()),
                        add_only,
                        add_only_warning,
                    ),
                    Ok(target) => {
                        let (state, problem) = match target.state() {
                            State::Ready => ("ready", None),
                            State::Empty => ("empty", None),
                            State::Unreachable(err) => ("unreachable", Some(one_line(&err))),
                        };
                        (
                            target.location(),
                            state,
                            problem,
                            add_only,
                            add_only_warning,
                        )
                    }
                }
            }
        };
        destinations.push(DestinationView {
            name: id.clone(),
            plugin: dest.plugin.to_string(),
            settings: settings_json(&dest.settings),
            location,
            state: state.to_owned(),
            problem,
            add_only,
            add_only_warning,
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
    let (device, key) = this(paths, &config)?;
    let access = Access {
        device: &device,
        key: &key,
        secrets,
        home: &paths.home,
        data_dir: &paths.data_dir,
        config: &config,
    };
    let dest = config
        .destination
        .get(id)
        .ok_or_else(|| unknown_destination(&config, id))?;
    let target = repository(
        id,
        &place(
            id,
            dest,
            &config,
            &paths.home,
            &paths.data_dir,
            &resolving(secrets),
        )?,
        &device,
    )?;
    if let State::Ready = target.state() {
        return Err(Failure::new(format!(
            "destination `{id}` already holds a repository ({}); nothing changed",
            target.location()
        )));
    }
    let (like_name, like) = chunker_source(&access, &config, id, new_chunker_params)?;
    let failed = || format!("can't initialise destination `{id}`");
    let password = access.own_password(id, dest).map_err(|f| Failure {
        message: failed(),
        causes: f.causes,
    })?;
    let repo = target
        .init(password.expose_secret(), like.as_ref())
        .map_err(|err| crate::failure(failed(), &err))?;
    Ok(Response::Initialised {
        destination: id.clone(),
        location: repo.location().to_owned(),
        version: repo.version(),
        chunker_polynomial: repo.chunker_params().polynomial,
        chunker_params_from: like_name,
    })
}

/// A device's repositories share chunker settings (ADR 0005): the first
/// other destination that already holds one of this device's lends its own.
/// If one can't be checked, guessing could split the setup in two, so that
/// needs `new_params`.
fn chunker_source(
    access: &Access<'_>,
    config: &Config,
    target: &DestinationId,
    new_params: bool,
) -> Result<(Option<DestinationId>, Option<Repo>), Failure> {
    let mut unchecked = Vec::new();
    for (id, dest) in config.destination.iter().filter(|(id, _)| *id != target) {
        let Ok(own) = place(
            id,
            dest,
            access.config,
            access.home,
            access.data_dir,
            &resolving(access.secrets),
        )
        .and_then(|place| repository(id, &place, access.device)) else {
            unchecked.push(format!("`{id}`"));
            continue;
        };
        match own.state() {
            State::Ready => {
                let repo = open(access, config, id, None).map_err(|f| Failure {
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
    owner: Option<&DeviceId>,
) -> Result<Response, Failure> {
    let config = loaded(paths)?.config;
    let (device, key) = this(paths, &config)?;
    let access = Access {
        device: &device,
        key: &key,
        secrets,
        home: &paths.home,
        data_dir: &paths.data_dir,
        config: &config,
    };
    let owner = owner.filter(|owner| **owner != device);
    let dests: Vec<DestinationId> = match (dest, plan) {
        (Some(dest), _) => vec![dest.clone()],
        // Another device's plans aren't this device's config.
        (None, Some(_)) if owner.is_some() => config.destination.keys().cloned().collect(),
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
        let listed = open(&access, &config, id, owner).and_then(|repo| {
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

/// Writes `new` to `path` if the config, with it, is still valid, and
/// keeps the change in the config history.
fn edit(
    paths: &Paths,
    path: &Path,
    new: &str,
    summary: String,
    now: UnixTime,
) -> Result<Response, Failure> {
    let files = read_sources(&paths.config_dir, &paths.home)?;
    load(&paths.config_dir, &paths.home, &files, Some((path, new))).map_err(|f| Failure {
        message: "the change would break the config, so it wasn't made".to_owned(),
        causes: f.causes,
    })?;
    let file = name(&paths.config_dir, path, &paths.home);
    crate::history::save(
        &paths.config_dir,
        &paths.home,
        vec![(file.clone(), Some(new.to_owned()))],
        summary,
        now,
    )?;
    Ok(Response::ConfigChanged { file })
}

fn edit_failed(err: sietch_config::EditError) -> Failure {
    Failure::new(err.to_string())
}

pub fn dest_add(
    paths: &Paths,
    id: &DestinationId,
    plugin: &str,
    settings: &BTreeMap<String, String>,
    password: Option<&SecretRef>,
    now: UnixTime,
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
        plugin,
        &settings
            .iter()
            .map(|(key, value)| (key.as_str(), value.as_str()))
            .collect::<Vec<_>>(),
        password.map(SecretRef::as_str),
    )
    .map_err(edit_failed)?;
    edit(paths, main, &new, format!("Added destination `{id}`"), now)
}

pub fn plan_add(
    paths: &Paths,
    plan: &PlanId,
    destination: &DestinationId,
    schedule: &str,
    folders: &[String],
    now: UnixTime,
) -> Result<Response, Failure> {
    let files = read_sources(&paths.config_dir, &paths.home)?;
    if files
        .iter()
        .any(|(_, text)| sietch_config::defines_plan(text, plan.as_str()))
    {
        return Err(Failure::new(format!(
            "plan `{plan}` already exists; nothing changed"
        )));
    }
    let (main, text) = &files[0];
    let folders: Vec<&str> = folders.iter().map(String::as_str).collect();
    let new = sietch_config::add_plan(
        text,
        plan.as_str(),
        destination.as_str(),
        schedule,
        &folders,
    )
    .map_err(edit_failed)?;
    edit(paths, main, &new, format!("Added plan `{plan}`"), now)
}

/// Adds `receive` to the main config file; the config load checks it, and
/// that it doesn't share a folder with another.
pub fn receive_add(
    paths: &Paths,
    receive: &sietch_config::ReceiveSpec,
    now: UnixTime,
) -> Result<Response, Failure> {
    let files = read_sources(&paths.config_dir, &paths.home)?;
    if files
        .iter()
        .any(|(_, text)| sietch_config::defines_receive(text, &receive.name))
    {
        return Err(Failure::new(format!(
            "receive `{}` already exists; nothing changed",
            receive.name
        )));
    }
    let (main, text) = &files[0];
    let new = sietch_config::add_receive(text, receive).map_err(edit_failed)?;
    edit(
        paths,
        main,
        &new,
        format!("Receiving `{}` from `{}`", receive.name, receive.from),
        now,
    )
}

pub fn receive_remove(paths: &Paths, name: &str, now: UnixTime) -> Result<Response, Failure> {
    let files = read_sources(&paths.config_dir, &paths.home)?;
    let (path, text) = files
        .iter()
        .find(|(_, text)| sietch_config::defines_receive(text, name))
        .ok_or_else(|| {
            Failure::new(format!(
                "there is no receive `{name}`; `sietch receive ls` lists them"
            ))
        })?;
    let new = sietch_config::remove_receive(text, name).map_err(edit_failed)?;
    edit(
        paths,
        path,
        &new,
        format!("Stopped receiving `{name}`"),
        now,
    )
}

pub fn dest_remove(paths: &Paths, id: &DestinationId, now: UnixTime) -> Result<Response, Failure> {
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
    edit(
        paths,
        path,
        &new,
        format!("Removed destination `{id}`"),
        now,
    )
}

/// The password to a device's repository in a destination, and where the
/// repository is, for plain restic.
pub fn dest_password(
    paths: &Paths,
    secrets: &Resolver,
    id: &DestinationId,
    owner: Option<&DeviceId>,
) -> Result<Response, Failure> {
    let config = loaded(paths)?.config;
    let (device, key) = this(paths, &config)?;
    let access = Access {
        device: &device,
        key: &key,
        secrets,
        home: &paths.home,
        data_dir: &paths.data_dir,
        config: &config,
    };
    let dest = config
        .destination
        .get(id)
        .ok_or_else(|| unknown_destination(&config, id))?;
    let owner = owner.unwrap_or(&device);
    let place = place(
        id,
        dest,
        &config,
        &paths.home,
        &paths.data_dir,
        &resolving(secrets),
    )?;
    let password = access.password(id, dest, &place, owner)?;
    Ok(Response::Password {
        destination: id.clone(),
        device: owner.clone(),
        location: repository(id, &place, owner)?.location(),
        password: password.expose_secret().to_owned(),
    })
}

/// What `dump` is asked for.
#[derive(Debug, Clone)]
pub struct DumpOf {
    pub snapshot: String,
    pub path: String,
    pub format: DumpFormat,
    /// Whose snapshot; this device's if `None`.
    pub owner: Option<DeviceId>,
    pub destination: Option<DestinationId>,
}

/// Finds what to dump: the snapshot, in this device's repository or
/// `owner`'s, and the path in it.
pub fn dumping(paths: &Paths, secrets: &Resolver, of: &DumpOf) -> Result<Dumping, Failure> {
    let config = loaded(paths)?.config;
    let (device, key) = this(paths, &config)?;
    let access = Access {
        device: &device,
        key: &key,
        secrets,
        home: &paths.home,
        data_dir: &paths.data_dir,
        config: &config,
    };
    let dest = match &of.destination {
        Some(dest) => dest.clone(),
        None if config.destination.len() == 1 => {
            config.destination.keys().next().cloned().expect("one")
        }
        None => {
            return Err(Failure::new(
                "say which destination the snapshot is in, with --dest",
            ));
        }
    };
    let owner = of.owner.as_ref().filter(|owner| **owner != device);
    open(&access, &config, &dest, owner)?
        .dumping(&of.snapshot, &of.path, of.format)
        .map_err(|err| crate::failure(format!("can't dump `{}`", of.path), &err))
}

/// Dumps to the file `to`: written beside it first, so a dump that fails
/// leaves nothing behind.
pub fn dump(paths: &Paths, secrets: &Resolver, of: &DumpOf, to: &str) -> Result<Response, Failure> {
    let to = match to.strip_prefix("~/") {
        Some(below) => format!("{}/{below}", paths.home),
        None => to.to_owned(),
    };
    let target = Path::new(&to);
    if !target.is_absolute() {
        return Err(Failure::new(format!(
            "the file to dump into must be absolute, not `{to}`"
        )));
    }
    if target.is_dir() {
        return Err(Failure::new(format!(
            "{to} is a folder; name the file to write"
        )));
    }
    let dumping = dumping(paths, secrets, of)?;
    let partial = target.with_file_name(format!(
        ".{}.sietch-partial",
        target
            .file_name()
            .map_or_else(|| "dump".into(), |n| n.to_string_lossy())
    ));
    let written = std::fs::File::create(&partial)
        .map_err(|err| crate::failure(format!("can't write {}", partial.display()), &err))
        .and_then(|file| {
            dumping
                .write_to(std::io::BufWriter::new(file))
                .map_err(|err| crate::failure(format!("can't dump `{}`", of.path), &err))
        })
        .and_then(|dumped| {
            std::fs::rename(&partial, target)
                .map_err(|err| crate::failure(format!("can't write {to}"), &err))?;
            Ok(dumped)
        });
    let dumped = written.inspect_err(|_| {
        let _ = std::fs::remove_file(&partial);
    })?;
    Ok(Response::Dumped(DumpSummary {
        snapshot: dumped.snapshot,
        to,
        format: dumped.format,
        files: dumped.files,
        size: dumped.size,
    }))
}

/// This device's config, with `staged` standing in for the files they
/// name: what the Rules page previews before an edit is saved.
fn staged(paths: &Paths, staged: &[ConfigText]) -> Result<Loaded, Failure> {
    let mut files = crate::settings::local_files(&paths.config_dir, &paths.home)?;
    for file in staged {
        if !crate::settings::is_config_path(&file.path) {
            return Err(Failure::new(format!(
                "`{}` isn't a config file: use sietch.toml or conf.d/<name>.toml",
                file.path
            )));
        }
        files.insert(file.path.clone(), file.text.clone());
    }
    crate::settings::load_files(&files, &paths.home)
}

/// A path the daemon can look at: absolute, or below `~/`.
pub(crate) fn absolute(path: &str, home: &str) -> Result<String, Failure> {
    sietch_rules::normalize(&sietch_rules::expand_home(path, home))
        .filter(|path| path.starts_with('/'))
        .ok_or_else(|| Failure::new(format!("`{path}` isn't a path; start it with `/` or `~/`")))
}

pub fn preview(
    paths: &Paths,
    files: &[ConfigText],
    roots: &[String],
    plan: Option<&PlanId>,
    ctx: &EvalContext,
) -> Result<Response, Failure> {
    let loaded = staged(paths, files)?;
    let engine = &loaded.engine;
    let plan = plan
        .map(|plan| {
            engine
                .plan_index(plan)
                .ok_or_else(|| unknown_plan(&loaded.config, plan))
        })
        .transpose()?;
    let roots = if roots.is_empty() {
        engine.roots().paths
    } else {
        let mut given = roots
            .iter()
            .map(|path| absolute(path, &paths.home))
            .collect::<Result<Vec<_>, _>>()?;
        given.sort();
        given.dedup();
        // A path inside another is already in its tree.
        let mut outer: Vec<String> = Vec::new();
        for path in given {
            if !outer.iter().any(|o| sietch_rules::is_within(&path, o)) {
                outer.push(path);
            }
        }
        outer
    };
    let skipped = crate::volume::unavailable_sources(&loaded.config);
    let preview = Walker::new(engine, *ctx, plan)
        .skipping(&skipped)
        .preview(&roots);
    Ok(Response::Preview(preview.view(engine)))
}

pub fn explain(
    paths: &Paths,
    files: &[ConfigText],
    path: &str,
    ctx: &EvalContext,
) -> Result<Response, Failure> {
    let loaded = staged(paths, files)?;
    let path = absolute(path, &paths.home)?;
    let chain = Walker::new(&loaded.engine, *ctx, None).chain(&path);
    let metas: Vec<_> = chain.iter().map(sietch_walk::PathInfo::meta).collect();
    Ok(Response::Explained(ExplainView {
        explanation: loaded.engine.explain(&metas, ctx),
        exists: chain.last().is_some_and(|info| info.exists),
    }))
}
