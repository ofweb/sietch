//! Queueing jobs, following them, and showing how they went.

use std::io::{IsTerminal, Write};
use std::process::ExitCode;

use er::*;
use serde::Serialize;
use sietch_proto::{
    Event, InTheWayReason, JobResult, JobState, JobView, PlanCleanup, ReceiveSummary, Request,
    Response, RestoreSummary, RunSummary,
};
use sietch_rules::tilde;
use sietch_sched::JobKind;
use sietch_types::JobPriority;

use crate::client::{ask, unexpected};
use crate::{CliError, Env, count};

/// Some paths couldn't be read: the snapshot was made without them.
const INCOMPLETE: u8 = 3;

/// What a job does, in a few words.
pub fn describe(kind: &JobKind) -> String {
    match kind {
        JobKind::Run { plan } => format!("run plan `{plan}`"),
        JobKind::Cleanup {
            plan,
            dry_run: false,
        } => format!("clean up plan `{plan}`"),
        JobKind::Cleanup {
            plan,
            dry_run: true,
        } => format!("check what cleaning up plan `{plan}` would remove"),
        JobKind::Restore {
            device: Some(device),
            paths,
            flat: true,
            ..
        } => format!("copy {} from `{device}`", paths.join(", ")),
        JobKind::Restore {
            snapshot,
            device: Some(device),
            ..
        } => format!("restore from `{device}`'s snapshot `{snapshot}`"),
        JobKind::Restore { snapshot, .. } => format!("restore from snapshot `{snapshot}`"),
        JobKind::Receive { receive, .. } => format!("receive `{receive}`"),
        JobKind::Check {
            destination,
            read_data: false,
        } => format!("check `{destination}`"),
        JobKind::Check {
            destination,
            read_data: true,
        } => format!("check `{destination}`, reading everything back"),
    }
}

#[derive(Serialize)]
#[serde(tag = "event", rename_all = "snake_case")]
enum Finished<'a> {
    Finished { job: &'a JobView },
}

fn print_line<T: Serialize>(value: &T) {
    if let Ok(line) = serde_json::to_string(value) {
        println!("{line}");
    }
}

/// The request that queues `job`.
pub const fn enqueue(job: JobKind, priority: Option<JobPriority>, wait: bool) -> Request {
    Request::Enqueue {
        job,
        priority,
        wait,
    }
}

/// Sends an [`Request::Enqueue`]; when it waits, follows the job to the end
/// and shows how it went.
pub fn queue(env: &Env, request: Request, json: bool) -> ErResult<ExitCode, CliError> {
    if let Request::Enqueue { wait: true, .. } = request {
        return follow(env, request, json);
    }
    let response = ask(env, request, |_| {})?;
    let Response::Queued {
        job,
        already_waiting,
    } = &response
    else {
        return Err(unexpected(&response));
    };
    if json {
        crate::print_json(&response)?;
    } else if *already_waiting {
        println!(
            "Job {} already waits to {}; `sietch queue` shows it.",
            job.id,
            describe(&job.kind)
        );
    } else {
        println!(
            "Queued job {} to {}; `sietch queue wait {}` follows it.",
            job.id,
            describe(&job.kind),
            job.id
        );
    }
    Ok(ExitCode::SUCCESS)
}

/// Sends a request that follows a job, shows its progress, and then how it
/// went.
pub fn follow(env: &Env, request: Request, json: bool) -> ErResult<ExitCode, CliError> {
    let terminal = !json && std::io::stderr().is_terminal();
    let response = ask(env, request, |event| {
        if json {
            print_line(&event);
            return;
        }
        match event {
            Event::Queued {
                job,
                already_waiting: true,
            } => eprintln!("Job {job} already waits to do this; following it."),
            Event::Progress { progress, .. } if terminal => {
                let line = format!(
                    "{} read, {}  {}",
                    count(progress.files_read, "file"),
                    progress.bytes_read.human(),
                    tilde(&progress.current, &env.home)
                );
                let line: String = line.chars().take(100).collect();
                eprint!("\r\x1b[2K{line}");
                let _ = std::io::stderr().flush();
            }
            _ => {}
        }
    })?;
    if terminal {
        eprint!("\r\x1b[2K");
    }
    let Response::Finished { job } = &response else {
        return Err(unexpected(&response));
    };
    if json {
        print_line(&Finished::Finished { job });
    } else {
        show_finished(env, job);
    }
    Ok(match job.state {
        JobState::Succeeded => ExitCode::SUCCESS,
        JobState::Incomplete => ExitCode::from(INCOMPLETE),
        _ => ExitCode::FAILURE,
    })
}

fn show_finished(env: &Env, job: &JobView) {
    match (&job.result, &job.error) {
        (Some(JobResult::Run(run)), _) => show_run(env, run),
        (Some(JobResult::Cleanup(cleanup)), _) => show_cleanup(cleanup),
        (Some(JobResult::Restore(restore)), _) => show_restore(env, job, restore),
        (Some(JobResult::Receive(receive)), _) => show_receive(env, receive),
        (Some(JobResult::Check(check)), _) => {
            println!(
                "Checked this device's repository in `{}`: {} whole{}.",
                check.destination,
                count(check.snapshots, "snapshot"),
                if check.read_data {
                    ", every pack read back"
                } else {
                    ""
                }
            );
            if check.add_only == Some(true) {
                println!("  protection: Add-only (protected against ransomware)");
            }
            for warning in &check.warnings {
                println!("  note: {warning}");
            }
        }
        (None, Some(failure)) => {
            eprintln!("error: job {} couldn't {}", job.id, describe(&job.kind));
            eprintln!("  caused by: {}", failure.message);
            for cause in &failure.causes {
                eprintln!("  caused by: {cause}");
            }
        }
        (None, None) => eprintln!("Job {} was {}.", job.id, job.state),
    }
}

fn show_run(env: &Env, run: &RunSummary) {
    let summary = &run.backup;
    let short: String = summary.snapshot.chars().take(8).collect();
    println!(
        "Backed up plan `{}` to `{}`: snapshot {short}",
        run.plan, run.destination
    );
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
    for entry in &run.unreadable {
        println!(
            "  couldn't read {}: {}",
            tilde(&entry.path, &env.home),
            entry.error
        );
    }
    if let Some(held) = &run.held {
        println!(
            "  held: {} of the plan's {} files changed or went ({}%), so cleanup keeps every \
             snapshot before this one until `sietch runs release {}`",
            held.changed + held.removed,
            held.before,
            held.percent(),
            run.run.unwrap_or_default()
        );
    }
}

fn show_receive(env: &Env, summary: &ReceiveSummary) {
    println!(
        "Received `{}` from `{}`: {} fetched ({}), {} already here, {} removed.",
        summary.receive,
        summary.from,
        count(summary.fetched, "file"),
        summary.fetched_bytes.human(),
        count(summary.adopted, "file"),
        count(summary.removed, "file"),
    );
    for entry in &summary.in_the_way {
        println!(
            "  left {} alone: {}",
            tilde(&entry.path, &env.home),
            in_the_way(entry.why)
        );
    }
    for entry in &summary.failed {
        println!(
            "  couldn't receive {}: {}",
            tilde(&entry.path, &env.home),
            entry.error
        );
    }
}

/// Why a receive left a file where it is, in a few words.
pub const fn in_the_way(why: InTheWayReason) -> &'static str {
    match why {
        InTheWayReason::NotOurs => "a file this receive didn't put there is in the way",
        InTheWayReason::Changed => "it was changed here, so it is no longer a copy",
    }
}

fn show_cleanup(report: &PlanCleanup) {
    let summary = &report.cleanup;
    let short = |id: &str| id.chars().take(8).collect::<String>();
    let verb = if summary.dry_run {
        "Would remove"
    } else {
        "Removed"
    };
    println!(
        "{verb} {} of plan `{}` in `{}`, keeping {} ({}).",
        count(summary.removed.len() as u64, "snapshot"),
        report.plan,
        report.destination,
        count(summary.kept.len() as u64, "snapshot"),
        report.retention,
    );
    for snap in &summary.removed {
        println!(
            "  {} {}",
            short(&snap.id),
            crate::snapshots_cmd::local_time(snap.time)
        );
    }
    if !summary.held.is_empty() {
        println!(
            "Kept {} more from before a held run, until it's released.",
            count(summary.held.len() as u64, "snapshot")
        );
    }
    if !summary.dry_run {
        println!(
            "Marked {} no snapshot uses for deletion by a later cleanup; deleted {} marked earlier.",
            summary.marked.human(),
            summary.deleted.human()
        );
    }
}

fn show_restore(env: &Env, job: &JobView, summary: &RestoreSummary) {
    let JobKind::Restore { to, .. } = &job.kind else {
        return;
    };
    let short: String = summary.snapshot.chars().take(8).collect();
    println!(
        "Restored {} and {} ({}) from snapshot {short} into {}",
        count(summary.files, "file"),
        count(summary.dirs, "folder"),
        summary.size.human(),
        tilde(to, &env.home)
    );
}
