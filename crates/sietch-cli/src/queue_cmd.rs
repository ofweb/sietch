//! `sietch queue`: what runs, what waits, and in which order.

use std::process::ExitCode;

use clap::{Args, Subcommand, ValueEnum};
use exn::Exn;
use sietch_proto::{JobView, QueueView, Request, Response};
use sietch_sched::Move;
use sietch_types::{JobId, JobPriority};

use crate::client::{answer, unexpected};
use crate::jobs::describe;
use crate::snapshots_cmd::local_time;
use crate::status_cmd::waiting_because;
use crate::table::Table;
use crate::{CliError, Env};

#[derive(Debug, Args)]
pub struct QueueArgs {
    #[command(subcommand)]
    pub command: Option<QueueCommand>,
    /// Print JSON instead of text.
    #[arg(long, global = true)]
    pub json: bool,
}

#[derive(Debug, Subcommand)]
pub enum QueueCommand {
    /// List running and waiting jobs, and the last ones that finished.
    Ls,
    /// Move a waiting job within its priority.
    Move {
        job: JobId,
        to: Position,
    },
    /// Change one job's priority, not its plan's.
    Prio {
        job: JobId,
        priority: JobPriority,
    },
    /// Cancel a waiting job, or stop a running one.
    Cancel {
        job: JobId,
    },
    /// Queue a finished job's work again.
    Retry {
        job: JobId,
    },
    /// Start no more jobs until `resume`.
    Pause,
    Resume,
    /// Follow a job until it ends.
    Wait {
        job: JobId,
    },
}

#[derive(Debug, Clone, Copy, ValueEnum)]
pub enum Position {
    Up,
    Down,
    /// First in its priority: it runs next.
    Next,
    /// Last in its priority.
    End,
}

impl From<Position> for Move {
    fn from(position: Position) -> Self {
        match position {
            Position::Up => Self::Up,
            Position::Down => Self::Down,
            Position::Next => Self::Next,
            Position::End => Self::End,
        }
    }
}

impl QueueArgs {
    pub fn request(&self) -> Request {
        match self.command.as_ref().unwrap_or(&QueueCommand::Ls) {
            QueueCommand::Ls => Request::Queue,
            QueueCommand::Move { job, to } => Request::Move {
                job: *job,
                to: (*to).into(),
            },
            QueueCommand::Prio { job, priority } => Request::Prioritize {
                job: *job,
                priority: *priority,
            },
            QueueCommand::Cancel { job } => Request::Cancel { job: *job },
            QueueCommand::Retry { job } => Request::Retry { job: *job },
            QueueCommand::Pause => Request::Pause,
            QueueCommand::Resume => Request::Resume,
            QueueCommand::Wait { job } => Request::Wait { job: *job },
        }
    }
}

pub fn run(env: &Env, args: &QueueArgs) -> Result<ExitCode, Exn<CliError>> {
    let request = args.request();
    if let Request::Wait { .. } = request {
        return crate::jobs::follow(env, request, args.json);
    }
    let response = answer(env, request)?;
    if args.json {
        crate::print_json(&response)?;
        return Ok(ExitCode::SUCCESS);
    }
    match &response {
        Response::Queue(queue) => show(queue),
        Response::Queued {
            job,
            already_waiting,
        } if *already_waiting => {
            println!("Job {} already waits to {}.", job.id, describe(&job.kind))
        }
        Response::Queued { job, .. } => {
            println!("Queued job {} to {}.", job.id, describe(&job.kind));
        }
        _ => return Err(unexpected(&response)),
    }
    Ok(ExitCode::SUCCESS)
}

fn priority_note(job: &JobView) -> String {
    if job.priority == job.queued_as {
        job.priority.to_string()
    } else if job.priority < job.queued_as {
        format!("{} (raised from {})", job.priority, job.queued_as)
    } else {
        format!("{} (lowered from {})", job.priority, job.queued_as)
    }
}

fn show(queue: &QueueView) {
    if queue.paused {
        println!("The queue is paused: `sietch queue resume` starts it again.");
    }
    if queue.running.is_empty() && queue.waiting.is_empty() {
        println!("Nothing is running or waiting.");
    } else {
        let mut table = Table::new(["JOB", "POSITION", "PRIORITY", "WHAT", "STATE"]);
        for job in &queue.running {
            let state = match (&job.progress, job.cancelling) {
                (_, true) => "stopping".to_owned(),
                (Some(progress), false) => format!(
                    "running: {} read, {}",
                    crate::count(progress.files_read, "file"),
                    progress.bytes_read.human()
                ),
                (None, false) => "running".to_owned(),
            };
            table.row([
                job.id.to_string(),
                String::new(),
                priority_note(job),
                describe(&job.kind),
                state,
            ]);
        }
        for job in &queue.waiting {
            let mut state = waiting_because(job);
            if job.interrupted {
                state.push_str(" (interrupted; starts again)");
            }
            table.row([
                job.id.to_string(),
                job.position.map(|p| p.to_string()).unwrap_or_default(),
                priority_note(job),
                describe(&job.kind),
                state,
            ]);
        }
        print!("{}", table.render());
    }
    if !queue.finished.is_empty() {
        println!("\nFinished:");
        let mut table = Table::new(["JOB", "WHAT", "STATE", "ENDED"]);
        for job in queue.finished.iter().take(10) {
            table.row([
                job.id.to_string(),
                describe(&job.kind),
                match &job.error {
                    Some(error) => format!("{}: {}", job.state, error.one_line()),
                    None => job.state.to_string(),
                },
                job.finished_at.map(local_time).unwrap_or_default(),
            ]);
        }
        print!("{}", table.render());
    }
}
