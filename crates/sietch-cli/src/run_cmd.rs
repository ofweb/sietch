//! `sietch run <plan>`: back up what a plan's rules select, now.

use std::io::{IsTerminal, Write};
use std::process::ExitCode;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Duration;

use clap::Args;
use exn::{Exn, ResultExt};
use serde::Serialize;
use sietch_repo::{BackupRequest, BackupSummary, Destination, Progress};
use sietch_rules::tilde;
use sietch_secrets::{Env as SecretEnv, Resolver};
use sietch_types::PlanId;
use sietch_walk::Walker;

use crate::{CliError, Env};

/// Some paths couldn't be read: the snapshot was made without them.
const INCOMPLETE: u8 = 3;

#[derive(Debug, Args)]
pub struct RunArgs {
    /// The plan to run, as named in the config.
    plan: PlanId,
    /// Print JSON lines: progress events, then the result.
    #[arg(long)]
    json: bool,
}

#[derive(Serialize)]
#[serde(tag = "event", rename_all = "snake_case")]
enum Event<'a> {
    Progress {
        files_read: u64,
        bytes_read: u64,
        current: String,
    },
    Done {
        plan: &'a PlanId,
        destination: String,
        #[serde(flatten)]
        summary: &'a BackupSummary,
        unreadable: Vec<Unreadable>,
    },
}

#[derive(Serialize)]
struct Unreadable {
    path: String,
    error: String,
}

pub fn run(env: &Env, args: &RunArgs) -> Result<ExitCode, Exn<CliError>> {
    let loaded = env.read_config()?.load()?;
    let plan = &args.plan;
    let Some(plan_config) = loaded.config.plan.get(plan) else {
        let known: Vec<String> = loaded.config.plan.keys().map(ToString::to_string).collect();
        exn::bail!(CliError::new(format!(
            "there is no plan `{plan}`; plans: {}",
            if known.is_empty() {
                "none yet".to_owned()
            } else {
                known.join(", ")
            }
        )));
    };
    let dest_id = &plan_config.destination;
    let dest_config = &loaded.config.destination[dest_id];
    let engine = &loaded.engine;
    let index = engine
        .plan_index(plan)
        .expect("every configured plan is known to the engine");

    let roots = engine.roots().paths;
    let selection = Walker::new(engine, env.eval_context(), None).select(&roots, index);
    if selection.paths.is_empty() {
        exn::bail!(CliError::new(format!(
            "plan `{plan}` selects nothing to back up; `sietch preview --plan {plan}` shows why"
        )));
    }

    let storage = dest_config.storage(&env.home).map_err(|problem| {
        Exn::new(CliError::new(format!("destination `{dest_id}`: {problem}")))
    })?;
    let destination = Destination::from_config(&storage);
    let failed = || CliError::new(format!("can't back up plan `{plan}` to `{dest_id}`"));
    let password = Resolver::new(SecretEnv::process())
        .resolve(&dest_config.password)
        .or_raise(failed)?;
    let repo = destination.open(password.expose()).or_raise(failed)?;

    let progress = Arc::new(Progress::default());
    let request = BackupRequest {
        plan: plan.clone(),
        roots: selection.roots.clone(),
        paths: selection.paths,
        time: None,
    };
    let summary = with_progress(&progress, args.json, &env.home, || {
        repo.backup(&request, &progress)
    })
    .or_raise(failed)?;

    let unreadable: Vec<Unreadable> = selection
        .unreadable
        .into_iter()
        .map(|(path, error)| Unreadable { path, error })
        .collect();
    let incomplete = summary.errors > 0 || !unreadable.is_empty();
    if args.json {
        print_event(&Event::Done {
            plan,
            destination: dest_id.to_string(),
            summary: &summary,
            unreadable,
        });
    } else {
        print_summary(env, plan, dest_id.as_str(), &summary, &unreadable);
    }
    Ok(if incomplete {
        ExitCode::from(INCOMPLETE)
    } else {
        ExitCode::SUCCESS
    })
}

/// Runs `work` while reporting progress: a status line on a terminal, or
/// JSON events.
fn with_progress<T>(progress: &Progress, json: bool, home: &str, work: impl FnOnce() -> T) -> T {
    let terminal = std::io::stderr().is_terminal();
    if !json && !terminal {
        return work();
    }
    let done = AtomicBool::new(false);
    std::thread::scope(|scope| {
        scope.spawn(|| {
            while !done.load(Ordering::Relaxed) {
                std::thread::sleep(Duration::from_millis(if json { 1000 } else { 200 }));
                if done.load(Ordering::Relaxed) {
                    break;
                }
                if json {
                    print_event(&Event::Progress {
                        files_read: progress.files_read(),
                        bytes_read: progress.bytes_read().as_bytes(),
                        current: progress.current(),
                    });
                } else {
                    let line = format!(
                        "{} files read, {}  {}",
                        progress.files_read(),
                        progress.bytes_read().human(),
                        tilde(&progress.current(), home)
                    );
                    let line: String = line.chars().take(100).collect();
                    eprint!("\r\x1b[2K{line}");
                    let _ = std::io::stderr().flush();
                }
            }
            if !json {
                eprint!("\r\x1b[2K");
            }
        });
        let result = work();
        done.store(true, Ordering::Relaxed);
        result
    })
}

fn print_event(event: &Event<'_>) {
    if let Ok(line) = serde_json::to_string(event) {
        println!("{line}");
    }
}

fn print_summary(
    env: &Env,
    plan: &PlanId,
    dest: &str,
    summary: &BackupSummary,
    unreadable: &[Unreadable],
) {
    let short: String = summary.snapshot.chars().take(8).collect();
    println!("Backed up plan `{plan}` to `{dest}`: snapshot {short}");
    println!(
        "  files: {} new, {} changed, {} unchanged",
        summary.files_new, summary.files_changed, summary.files_unmodified
    );
    println!(
        "  read {} ({}), stored {} more",
        count(summary.files_read, "file"),
        summary.bytes_read.human(),
        summary.data_added.human()
    );
    if summary.vanished > 0 {
        println!(
            "  {} disappeared during the backup and were skipped",
            count(summary.vanished, "path")
        );
    }
    if summary.errors > 0 {
        println!(
            "  {} couldn't be read and are missing from the snapshot",
            count(summary.errors, "file")
        );
    }
    for entry in unreadable {
        println!(
            "  couldn't read {}: {}",
            tilde(&entry.path, &env.home),
            entry.error
        );
    }
}

fn count(n: u64, noun: &str) -> String {
    if n == 1 {
        format!("1 {noun}")
    } else {
        format!("{n} {noun}s")
    }
}
