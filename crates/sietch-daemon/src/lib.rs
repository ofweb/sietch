//! The daemon: one core that owns the queue, the schedules and `local.db`,
//! the socket clients reach it through, and the worker processes that do
//! the jobs.

mod config;
mod core;
mod host;
mod ops;
mod paths;
mod runner;
mod server;
mod service;
mod work;
mod worker;

pub use config::{load, read_sources};
pub use core::{Core, CoreMsg, CoreSender, Replier};
pub use host::{Host, SystemHost, TestHost};
pub use paths::Paths;
pub use runner::{ProcessRunner, Runner, WorkOrder};
pub use server::{Client, ClientError};
pub use service::run;
pub use work::{WorkerInput, WorkerOutput, execute};
pub use worker::main as worker_main;

use sietch_proto::Failure;

/// A failure from an error and its sources.
pub fn failure(message: impl Into<String>, err: &dyn std::error::Error) -> Failure {
    let mut causes = vec![err.to_string()];
    let mut source = err.source();
    while let Some(cause) = source {
        causes.push(cause.to_string());
        source = cause.source();
    }
    Failure {
        message: message.into(),
        causes,
    }
}
