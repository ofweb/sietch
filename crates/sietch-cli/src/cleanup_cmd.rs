//! `sietch cleanup <plan>`: remove the snapshots the plan's retention
//! doesn't keep.

use std::process::ExitCode;

use clap::Args;
use exn::Exn;
use sietch_proto::Request;
use sietch_sched::JobKind;
use sietch_types::{DeviceId, PlanId};

use crate::{CliError, Env};

#[derive(Debug, Args)]
pub struct CleanupArgs {
    /// The plan to clean up, as named in the config.
    pub plan: PlanId,
    /// Another device's plan, on the setup's administrator: by that
    /// device's retention, among its snapshots.
    #[arg(long)]
    pub device: Option<DeviceId>,
    /// Only show what would be removed.
    #[arg(long)]
    pub dry_run: bool,
    /// Follow the cleanup to the end.
    #[arg(long)]
    pub wait: bool,
    /// Print JSON instead of text.
    #[arg(long)]
    pub json: bool,
}

impl CleanupArgs {
    pub fn request(&self) -> Request {
        let job = JobKind::Cleanup {
            plan: self.plan.clone(),
            device: self.device.clone(),
            destination: None,
            dry_run: self.dry_run,
        };
        crate::jobs::enqueue(job, None, self.wait)
    }
}

pub fn run(env: &Env, args: &CleanupArgs) -> Result<ExitCode, Exn<CliError>> {
    crate::jobs::queue(env, args.request(), args.json)
}
