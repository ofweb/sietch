//! `sietch run <plan>`: back up what a plan's rules select, now.

use std::process::ExitCode;

use clap::Args;
use exn::Exn;
use sietch_proto::Request;
use sietch_sched::JobKind;
use sietch_types::{JobPriority, PlanId};

use crate::{CliError, Env};

#[derive(Debug, Args)]
pub struct RunArgs {
    /// The plan to run, as named in the config.
    pub plan: PlanId,
    /// Follow the run to the end. Exits 3 if some paths couldn't be read.
    #[arg(long)]
    pub wait: bool,
    /// Instead of the plan's own priority, for this run only.
    #[arg(long)]
    pub priority: Option<JobPriority>,
    /// Print JSON; with --wait, JSON lines: events, then the result.
    #[arg(long)]
    pub json: bool,
}

impl RunArgs {
    pub fn request(&self) -> Request {
        let job = JobKind::Run {
            plan: self.plan.clone(),
        };
        crate::jobs::enqueue(job, self.priority, self.wait)
    }
}

pub fn run(env: &Env, args: &RunArgs) -> Result<ExitCode, Exn<CliError>> {
    crate::jobs::queue(env, args.request(), args.json)
}
