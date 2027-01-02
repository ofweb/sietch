//! `sietch status`: each plan's last run, next run, and what it waits for.

use clap::Args;
use er::*;
use sietch_proto::{JobState, JobView, Request, Response};
use sietch_sched::{Blocked, Next};
use sietch_types::UnixTime;

use crate::client::{answer, unexpected};
use crate::snapshots_cmd::local_time;
use crate::table::Table;
use crate::{CliError, Env};

#[derive(Debug, Args)]
pub struct StatusArgs {
    /// Another device's status, as its records say, even while it's off.
    #[arg(long)]
    pub device: Option<sietch_types::DeviceId>,
    /// Print JSON instead of text.
    #[arg(long)]
    pub json: bool,
}

/// `in 2h`, `5m ago`: a time relative to `now`.
pub fn relative(time: UnixTime, now: UnixTime) -> String {
    let secs = time.as_secs() - now.as_secs();
    let span = secs.unsigned_abs();
    let amount = if span < 60 {
        return if secs.abs() < 5 {
            "now".to_owned()
        } else if secs > 0 {
            "in under a minute".to_owned()
        } else {
            "under a minute ago".to_owned()
        };
    } else if span < 3_600 {
        format!("{}m", span / 60)
    } else if span < 2 * 86_400 {
        format!("{}h", span / 3_600)
    } else {
        format!("{}d", span / 86_400)
    };
    if secs > 0 {
        format!("in {amount}")
    } else {
        format!("{amount} ago")
    }
}

/// Why a waiting job hasn't started, for people.
pub fn waiting_because(job: &JobView) -> String {
    match &job.blocked {
        Some(Blocked::Paused) => "waiting: the queue is paused".to_owned(),
        Some(Blocked::Limit) => "waiting: other jobs are running".to_owned(),
        Some(Blocked::DestinationBusy { destination }) => {
            format!("waiting: another job is using `{destination}`")
        }
        Some(Blocked::Unmet { unmet }) => unmet.to_string(),
        Some(Blocked::Behind) | None => "waiting".to_owned(),
    }
}

impl StatusArgs {
    pub fn request(&self) -> Request {
        Request::Status {
            device: self.device.clone(),
        }
    }
}

pub fn run(env: &Env, args: &StatusArgs) -> ErResult<(), CliError> {
    let response = answer(env, args.request())?;
    let Response::Status(status) = response else {
        return Err(unexpected(&response));
    };
    if args.json {
        return crate::print_json(&status);
    }
    if let Some(problem) = &status.config_problem {
        eprintln!("warning: {}", problem.message);
        for cause in &problem.causes {
            eprintln!("  {cause}");
        }
    }
    if status.other_device {
        match status.seen_at {
            Some(seen) if status.stale => println!(
                "Device `{}` was last heard from {}: it may be off, or broken.",
                status.device,
                relative(seen, status.now)
            ),
            Some(seen) => println!(
                "Device `{}`, as of its record from {}.",
                status.device,
                relative(seen, status.now)
            ),
            None => println!(
                "Nothing has been heard from device `{}` yet.",
                status.device
            ),
        }
    }
    if status.paused {
        println!("The queue is paused: `sietch queue resume` starts it again.");
    }
    if status.reading_own_records {
        println!(
            "Jobs wait until device `{}` has read its own records from a destination; \
             `sietch sync` shows what stops it.",
            status.device
        );
    }
    if status.plans.is_empty() {
        println!("No plans yet: add a [plan.<name>] to the config.");
        return Ok(());
    }
    let now = status.now;
    let mut table = Table::new(["PLAN", "DEST", "SCHEDULE", "LAST RUN", "NEXT", "NOW"]);
    for plan in &status.plans {
        let last = match (plan.last_attempt, plan.last_success) {
            (None, _) => "never".to_owned(),
            (Some(attempt), Some(success)) if attempt == success => {
                format!("{} ({})", local_time(success), relative(success, now))
            }
            (Some(attempt), _) => format!(
                "failed {} ({})",
                local_time(attempt),
                relative(attempt, now)
            ),
        };
        let next = match plan.next {
            Next::Manual => "manual".to_owned(),
            Next::Now => "now".to_owned(),
            Next::At(at) if at <= now => "now".to_owned(),
            Next::At(at) => format!("{} ({})", local_time(at), relative(at, now)),
        };
        let doing = match &plan.job {
            Some(job) if job.state == JobState::Running => match &job.progress {
                Some(progress) => format!(
                    "running: {} read, {}",
                    crate::count(progress.files_read, "file"),
                    progress.bytes_read.human()
                ),
                None => "running".to_owned(),
            },
            Some(job) => waiting_because(job),
            None if plan.disconnected && plan.last_error.is_none() => {
                "drive disconnected".to_owned()
            }
            None if plan.stale && plan.last_error.is_none() => {
                "stale: no backup for over a day past due".to_owned()
            }
            None => match &plan.last_error {
                Some(error) => format!(
                    "failed {} time{}: {}",
                    plan.failures,
                    if plan.failures == 1 { "" } else { "s" },
                    error.one_line()
                ),
                None => String::new(),
            },
        };
        table.row([
            plan.plan.to_string(),
            plan.destination.to_string(),
            plan.schedule.clone(),
            last,
            next,
            doing,
        ]);
    }
    print!("{}", table.render());
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn relative_times_read_naturally() {
        let now = UnixTime::from_secs(1_000_000);
        let at = |secs: i64| relative(UnixTime::from_secs(1_000_000 + secs), now);
        assert_eq!(at(0), "now");
        assert_eq!(at(30), "in under a minute");
        assert_eq!(at(-30), "under a minute ago");
        assert_eq!(at(90 * 60), "in 1h");
        assert_eq!(at(-5 * 60), "5m ago");
        assert_eq!(at(3 * 86_400), "in 3d");
    }
}
