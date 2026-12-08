//! `sietch receive`: copies of another device's files, kept up to date
//! here; and `sietch copy`, a copy taken once.

use std::process::ExitCode;

use clap::{Args, Subcommand};
use exn::Exn;
use sietch_proto::{ReceiveView, Request, Response};
use sietch_rules::{MatcherSpec, tilde};
use sietch_sched::JobKind;
use sietch_types::DeviceId;

use crate::client::{answer, unexpected};
use crate::status_cmd::relative;
use crate::table::Table;
use crate::{CliError, Env, count};

#[derive(Debug, Args)]
pub struct ReceiveArgs {
    #[command(subcommand)]
    pub command: Option<ReceiveCommand>,
}

#[derive(Debug, Subcommand)]
pub enum ReceiveCommand {
    /// List receives: where their copies come from and go, and how they
    /// are.
    Ls(LsArgs),
    /// Keep copies of a folder of another device's here, up to date with
    /// its backups, even while it's off.
    Add(AddArgs),
    /// Stop receiving: the copies are deleted, unless `--keep`.
    Rm(RmArgs),
    /// Bring a receive's copies up to date now, or every receive's.
    Run(RunArgs),
}

#[derive(Debug, Args)]
pub struct LsArgs {
    /// Print JSON instead of text.
    #[arg(long)]
    pub json: bool,
}

#[derive(Debug, Args)]
pub struct AddArgs {
    /// The device and its folder, in full: `desk:/home/anna/Pictures`.
    pub source: Source,
    /// The folder here the copies go in, like `~/Pictures from desk`.
    pub into: String,
    /// What to call it [default: the folder's name]
    #[arg(long)]
    pub name: Option<String>,
    /// Only the files this matcher picks too, like `name:*.jpg`.
    #[arg(long = "match")]
    pub matcher: Option<String>,
    /// Print JSON instead of text.
    #[arg(long)]
    pub json: bool,
}

#[derive(Debug, Args)]
pub struct RmArgs {
    pub name: String,
    /// Leave the copies as ordinary files instead of deleting them.
    #[arg(long)]
    pub keep: bool,
    /// Print JSON instead of text.
    #[arg(long)]
    pub json: bool,
}

#[derive(Debug, Args)]
pub struct RunArgs {
    /// Every receive if not given.
    pub name: Option<String>,
    /// Follow it until it ends.
    #[arg(long)]
    pub wait: bool,
    /// Print JSON instead of text.
    #[arg(long)]
    pub json: bool,
}

#[derive(Debug, Args)]
pub struct CopyArgs {
    /// The device and the file or folder, in full: `desk:/home/anna/a.pdf`.
    pub source: Source,
    /// The folder here it goes in, under its own name.
    pub to: String,
    /// Follow it until it ends.
    #[arg(long)]
    pub wait: bool,
    /// Print JSON instead of text.
    #[arg(long)]
    pub json: bool,
}

/// A device's path, as `device:/path`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Source {
    pub device: DeviceId,
    pub path: String,
}

impl std::str::FromStr for Source {
    type Err = String;

    fn from_str(text: &str) -> Result<Self, Self::Err> {
        let (device, path) = text
            .split_once(':')
            .ok_or_else(|| format!("write it as `device:/path`, not `{text}`"))?;
        let device = DeviceId::new(device).map_err(|err| err.to_string())?;
        if path.starts_with('~') {
            return Err(format!(
                "`~` would be this computer's home; write `{device}`'s path in full, like \
                 `/home/anna/Pictures`"
            ));
        }
        let path = sietch_rules::normalize(path)
            .filter(|path| path != "/")
            .ok_or_else(|| format!("`{path}` must be a folder of `{device}`'s, in full"))?;
        Ok(Self { device, path })
    }
}

impl AddArgs {
    fn request(&self, home: &str) -> Result<Request, Exn<CliError>> {
        if self.source.path.contains(GLOB_CHARS) {
            return Err(Exn::new(CliError::new(format!(
                "`{}` has a character globs use; write its receive in the config instead, \
                 as `sietch config show` explains",
                self.source.path
            ))));
        }
        let folder = format!("glob:{}/**", self.source.path);
        let matcher = match &self.matcher {
            None => MatcherSpec::Expr(folder),
            Some(extra) => MatcherSpec::All {
                all: vec![MatcherSpec::Expr(folder), MatcherSpec::Expr(extra.clone())],
            },
        };
        let name = self.name.clone().unwrap_or_else(|| {
            self.source
                .path
                .rsplit('/')
                .next()
                .unwrap_or_default()
                .to_owned()
        });
        Ok(Request::ReceiveAdd {
            name,
            from: self.source.device.clone(),
            matcher,
            into: crate::explain_cmd::absolute(&self.into, home)?,
        })
    }
}

/// What a glob reads as more than itself.
const GLOB_CHARS: [char; 7] = ['*', '?', '[', ']', '{', '}', '\\'];

impl ReceiveArgs {
    /// What this command asks the daemon. `run` without a name lists the
    /// receives first, then queues each.
    #[cfg(test)]
    pub fn request(&self, home: &str) -> Result<Request, Exn<CliError>> {
        Ok(match &self.command {
            None | Some(ReceiveCommand::Ls(_)) => Request::ReceiveList,
            Some(ReceiveCommand::Add(args)) => args.request(home)?,
            Some(ReceiveCommand::Rm(args)) => Request::ReceiveRemove {
                name: args.name.clone(),
                keep: args.keep,
            },
            Some(ReceiveCommand::Run(args)) => match &args.name {
                Some(name) => run_one(name, args.wait),
                None => Request::ReceiveList,
            },
        })
    }
}

fn run_one(name: &str, wait: bool) -> Request {
    crate::jobs::enqueue(
        JobKind::Receive {
            receive: name.to_owned(),
            destination: None,
        },
        None,
        wait,
    )
}

pub fn run(env: &Env, args: &ReceiveArgs) -> Result<ExitCode, Exn<CliError>> {
    match &args.command {
        None => list(env, false),
        Some(ReceiveCommand::Ls(ls)) => list(env, ls.json),
        Some(ReceiveCommand::Run(run)) => match &run.name {
            Some(name) => crate::jobs::queue(env, run_one(name, run.wait), run.json),
            None => {
                let receives = receives(env)?;
                if receives.is_empty() {
                    println!("No receives yet: `sietch receive add` adds one.");
                    return Ok(ExitCode::SUCCESS);
                }
                let mut code = ExitCode::SUCCESS;
                for receive in receives {
                    let done = crate::jobs::queue(env, run_one(&receive.name, run.wait), run.json)?;
                    if done != ExitCode::SUCCESS {
                        code = done;
                    }
                }
                Ok(code)
            }
        },
        Some(ReceiveCommand::Add(add)) => {
            let request = add.request(&env.home)?;
            let Request::ReceiveAdd { name, .. } = &request else {
                unreachable!("add asks to add");
            };
            let name = name.clone();
            let response = answer(env, request)?;
            if add.json {
                crate::print_json(&response)?;
            } else if let Response::ConfigChanged { file } = &response {
                println!(
                    "Receiving `{name}` from `{}`, as written in {file}: copies go in {} once \
                     the daemon has fetched them; `sietch receive ls` shows how far it got.",
                    add.source.device, add.into
                );
            } else {
                return Err(unexpected(&response));
            }
            Ok(ExitCode::SUCCESS)
        }
        Some(ReceiveCommand::Rm(rm)) => {
            let response = answer(
                env,
                Request::ReceiveRemove {
                    name: rm.name.clone(),
                    keep: rm.keep,
                },
            )?;
            if rm.json {
                crate::print_json(&response)?;
            } else if let Response::ConfigChanged { file } = &response {
                if rm.keep {
                    println!(
                        "Stopped receiving `{}` ({file}); its copies stay, as ordinary files.",
                        rm.name
                    );
                } else {
                    println!(
                        "Stopped receiving `{}` ({file}); the daemon deletes its copies next.",
                        rm.name
                    );
                }
            } else {
                return Err(unexpected(&response));
            }
            Ok(ExitCode::SUCCESS)
        }
    }
}

fn receives(env: &Env) -> Result<Vec<ReceiveView>, Exn<CliError>> {
    match answer(env, Request::ReceiveList)? {
        Response::Receives(view) => Ok(view.receives),
        other => Err(unexpected(&other)),
    }
}

fn list(env: &Env, json: bool) -> Result<ExitCode, Exn<CliError>> {
    let view = match answer(env, Request::ReceiveList)? {
        Response::Receives(view) => view,
        other => return Err(unexpected(&other)),
    };
    if json {
        crate::print_json(&view)?;
        return Ok(ExitCode::SUCCESS);
    }
    let (now, receives) = (view.now, view.receives);
    if receives.is_empty() {
        println!(
            "No receives yet: `sietch receive add desk:/home/anna/Pictures ~/Pictures` adds one."
        );
        return Ok(ExitCode::SUCCESS);
    }
    let mut table = Table::new(["NAME", "FROM", "INTO", "COPIES", "SIZE", "LAST"]);
    for receive in &receives {
        let last = match (&receive.error, receive.last_at) {
            _ if !receive.enabled => "off".to_owned(),
            (Some(error), _) => format!("failed: {}", error.one_line()),
            (None, Some(at)) => relative(at, now),
            (None, None) => "not yet".to_owned(),
        };
        table.row([
            receive.name.clone(),
            format!("{}:{}", receive.from, receive.folder),
            tilde(&receive.into, &env.home),
            receive.copies.to_string(),
            receive.bytes.human(),
            last,
        ]);
    }
    print!("{}", table.render());
    for receive in &receives {
        let Some(last) = &receive.last else { continue };
        if !last.in_the_way.is_empty() {
            println!(
                "`{}` left {} alone; `sietch inbox` lists them.",
                receive.name,
                count(last.in_the_way.len() as u64, "file")
            );
        }
    }
    Ok(ExitCode::SUCCESS)
}

impl CopyArgs {
    /// The restore that copies it: of the latest run of the plan that has
    /// it now, which `run` looks up first.
    fn request(
        &self,
        home: &str,
        from: Option<(String, sietch_types::DestinationId)>,
    ) -> Result<Request, Exn<CliError>> {
        let (snapshot, destination) = match from {
            Some((snapshot, destination)) => (snapshot, Some(destination)),
            None => ("latest".to_owned(), None),
        };
        let job = JobKind::Restore {
            snapshot,
            device: Some(self.source.device.clone()),
            plan: None,
            destination,
            paths: vec![self.source.path.clone()],
            to: crate::explain_cmd::absolute(&self.to, home)?,
            overwrite: false,
            flat: true,
        };
        Ok(crate::jobs::enqueue(job, None, self.wait))
    }

    #[cfg(test)]
    pub fn test_request(&self, home: &str) -> Result<Request, Exn<CliError>> {
        self.request(home, None)
    }
}

/// The snapshot that holds `path` as it is now: the latest run of the plan
/// whose catalog has it.
fn holding(
    env: &Env,
    source: &Source,
) -> Result<(String, sietch_types::DestinationId), Exn<CliError>> {
    let not_backed_up = || {
        Exn::new(CliError::new(format!(
            "`{}` has no backup of {}; `sietch ls {} --device {}` shows what it has",
            source.device, source.path, source.path, source.device
        )))
    };
    let response = answer(
        env,
        Request::History {
            path: source.path.clone(),
            plan: None,
            device: Some(source.device.clone()),
        },
    )?;
    let Response::History { versions, .. } = response else {
        return Err(unexpected(&response));
    };
    let plan = versions
        .into_iter()
        .filter(|version| version.until_run.is_none())
        .max_by_key(|version| version.since_run)
        .map(|version| version.plan)
        .ok_or_else(not_backed_up)?;
    let response = answer(
        env,
        Request::Runs {
            plan: Some(plan),
            device: Some(source.device.clone()),
        },
    )?;
    let Response::Runs { runs, .. } = response else {
        return Err(unexpected(&response));
    };
    let run = runs.into_iter().next().ok_or_else(not_backed_up)?;
    Ok((run.snapshot, run.destination))
}

pub fn copy(env: &Env, args: &CopyArgs) -> Result<ExitCode, Exn<CliError>> {
    let from = holding(env, &args.source)?;
    let request = args.request(&env.home, Some(from))?;
    crate::jobs::queue(env, request, args.json)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sources_are_a_device_and_its_path_in_full() {
        let source: Source = "desk:/home/anna/Pictures/".parse().unwrap();
        assert_eq!(source.device.as_str(), "desk");
        assert_eq!(source.path, "/home/anna/Pictures");
        assert!(
            "desk:~/Pictures"
                .parse::<Source>()
                .unwrap_err()
                .contains("in full")
        );
        assert!("desk".parse::<Source>().is_err());
        assert!("desk:/".parse::<Source>().is_err());
        assert!("desk:Pictures".parse::<Source>().is_err());
    }

    #[test]
    fn folders_become_globs_that_match_only_them() {
        let add = AddArgs {
            source: "desk:/home/anna/Pictures".parse().unwrap(),
            into: "~/Pictures from desk".into(),
            name: None,
            matcher: Some("name:*.jpg".into()),
            json: false,
        };
        let Request::ReceiveAdd {
            name,
            from,
            matcher,
            into,
        } = add.request("/home/u").unwrap()
        else {
            panic!();
        };
        assert_eq!(name, "Pictures");
        assert_eq!(from.as_str(), "desk");
        assert_eq!(
            matcher.to_string(),
            "all(glob:/home/anna/Pictures/**, name:*.jpg)"
        );
        assert_eq!(into, "/home/u/Pictures from desk");
        let odd = AddArgs {
            source: "desk:/home/anna/b[1]".parse().unwrap(),
            ..add
        };
        assert!(odd.request("/home/u").is_err());
    }
}
